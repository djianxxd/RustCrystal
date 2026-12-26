//! 服务端持久化执行层：后台单写线程、脏账号增量快照、单槽合并与去抖写盘。
//!
//! 领域对象（账号、角色、邮件、刷怪进度）的编码仍在 `state`；本模块只负责
//! 线程调度和磁盘 I/O，避免把网络/世界线程阻塞在全量写盘上。

use crate::state::{Account, RespawnSaveEntry};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub(crate) type RespawnSnapshot = HashMap<(String, i32), RespawnSaveEntry>;
/// 持久化失败上报回调：服务端 GUI 注入后会把错误写入界面日志，测试/无界面调用可退回 stderr。
pub(crate) type ErrorReporter = Arc<dyn Fn(String) + Send + Sync>;

/// 连续写入的静默窗口：距上次入队不足该时间时不写盘，等待更多改动合并。
const PERSIST_DEBOUNCE: Duration = Duration::from_millis(150);
/// 最长延迟：即使写入持续不断，也不让改动在内存里等待超过该时间。
const PERSIST_MAX_DELAY: Duration = Duration::from_millis(1000);

/// 交给持久化线程的增量快照：`accounts` 只包含变化过的账号（按账号名 upsert），
/// `respawns` 为 `Some` 时表示刷怪进度也有变化（整表快照，体积小）。
#[derive(Default)]
pub(crate) struct PersistSnapshot {
    pub accounts: HashMap<String, Account>,
    pub respawns: Option<RespawnSnapshot>,
}

/// 单槽待写状态：后来的增量按账号覆盖/合并进同一个槽，不再无限排队。
#[derive(Default)]
struct PendingWrite {
    accounts: HashMap<String, Account>,
    respawns: Option<RespawnSnapshot>,
    first_pending_at: Option<Instant>,
    last_enqueue_at: Option<Instant>,
    flush_requested: bool,
    in_flight: bool,
    closing: bool,
}

impl PendingWrite {
    fn has_pending(&self) -> bool {
        !self.accounts.is_empty() || self.respawns.is_some()
    }
}

struct WorkerShared {
    state: Mutex<PendingWrite>,
    ready: Condvar,
}

impl WorkerShared {
    fn lock_state(&self) -> std::sync::MutexGuard<'_, PendingWrite> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// 单后台线程的顺序写入器。
///
/// - 入队只把增量并入唯一的待写槽（同一账号后来者覆盖前者），内存占用有界；
/// - 写线程按 `PERSIST_DEBOUNCE` 去抖，持续写入时最长 `PERSIST_MAX_DELAY` 也会落盘；
/// - `flush()` 立即落盘并等待此前所有入队内容写完，停服与测试因此有确定结果。
pub(crate) struct PersistWorker {
    shared: Arc<WorkerShared>,
    join: Option<JoinHandle<()>>,
    reporter: ErrorReporter,
}

impl PersistWorker {
    /// 不带上报回调的构造（测试/工具使用）：错误只写 stderr。
    pub(crate) fn spawn(accounts_path: PathBuf, respawn_path: PathBuf) -> Self {
        Self::spawn_with_reporter(
            accounts_path,
            respawn_path,
            Arc::new(|message| eprintln!("{message}")),
        )
    }

    /// 带错误上报回调的构造：错误会同时交给回调（服务端用于写入界面日志）。
    pub(crate) fn spawn_with_reporter(
        accounts_path: PathBuf,
        respawn_path: PathBuf,
        reporter: ErrorReporter,
    ) -> Self {
        let shared = Arc::new(WorkerShared {
            state: Mutex::new(PendingWrite::default()),
            ready: Condvar::new(),
        });
        let loop_shared = Arc::clone(&shared);
        let loop_reporter = reporter.clone();
        let spawned = thread::Builder::new()
            .name("RustCrystal.Persist".to_string())
            .spawn(move || persist_loop(loop_shared, accounts_path, respawn_path, loop_reporter));
        let join = match spawned {
            Ok(handle) => handle,
            Err(error) => {
                reporter(format!("[持久化] 创建后台写盘线程失败：{error}"));
                thread::spawn(|| {})
            }
        };
        Self { shared, join: Some(join), reporter }
    }

    /// 入队一批增量。调用方持有全局状态锁时也只会做短暂的内存合并，不做磁盘 I/O。
    pub(crate) fn enqueue(&self, snapshot: PersistSnapshot) {
        let mut state = self.shared.lock_state();
        if state.closing {
            (self.reporter)("[持久化] 持久化线程正在关闭，保存请求被丢弃".to_string());
            return;
        }
        let now = Instant::now();
        state.accounts.extend(snapshot.accounts);
        if let Some(respawns) = snapshot.respawns {
            state.respawns = Some(respawns);
        }
        if !state.has_pending() {
            return;
        }
        if state.first_pending_at.is_none() {
            state.first_pending_at = Some(now);
        }
        state.last_enqueue_at = Some(now);
        self.shared.ready.notify_all();
    }

    /// 等待此前所有入队内容真正写盘（跳过去抖延迟）。写盘失败已通过 reporter 上报，不阻塞。
    pub(crate) fn flush(&self) {
        let mut state = self.shared.lock_state();
        if state.closing {
            return;
        }
        state.flush_requested = true;
        self.shared.ready.notify_all();
        while state.in_flight || state.has_pending() || state.flush_requested {
            if state.closing {
                break;
            }
            state = self
                .shared
                .ready
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }
}

impl Drop for PersistWorker {
    fn drop(&mut self) {
        // 通知写线程关闭：它会先把槽里待写内容全部处理完再退出。
        {
            let mut state = self.shared.lock_state();
            state.closing = true;
            self.shared.ready.notify_all();
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn persist_loop(
    shared: Arc<WorkerShared>,
    accounts_path: PathBuf,
    respawn_path: PathBuf,
    reporter: ErrorReporter,
) {
    // 增量快照只含脏账号，写盘时与上次已写内容合并成完整账号库。
    let mut written_accounts = crate::state::load_accounts(&accounts_path);
    let mut state = shared.lock_state();
    loop {
        if state.closing && !state.has_pending() && !state.in_flight {
            break;
        }
        if !state.has_pending() {
            if state.flush_requested {
                // 没有待写数据：直接确认 flush，唤醒等待者。
                state.flush_requested = false;
                shared.ready.notify_all();
            }
            state = shared
                .ready
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            continue;
        }
        if state.in_flight {
            // 单写线程下不会出现；防御性等待 in_flight 被清除。
            state = shared
                .ready
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            continue;
        }

        let now = Instant::now();
        let since_last = state
            .last_enqueue_at
            .map(|at| now.saturating_duration_since(at))
            .unwrap_or(PERSIST_DEBOUNCE);
        let since_first = state
            .first_pending_at
            .map(|at| now.saturating_duration_since(at))
            .unwrap_or(PERSIST_MAX_DELAY);
        let urgent = state.flush_requested || state.closing;
        if !urgent && since_last < PERSIST_DEBOUNCE && since_first < PERSIST_MAX_DELAY {
            let wait = PERSIST_DEBOUNCE
                .saturating_sub(since_last)
                .min(PERSIST_MAX_DELAY.saturating_sub(since_first));
            let (guard, _) = shared
                .ready
                .wait_timeout(state, wait)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state = guard;
            continue;
        }

        // 取走本批待写内容；写盘期间新到的增量继续进入同一个待写槽。
        let accounts = std::mem::take(&mut state.accounts);
        let respawns = state.respawns.take();
        state.first_pending_at = None;
        state.last_enqueue_at = None;
        state.in_flight = true;
        drop(state);

        if !accounts.is_empty() {
            for (name, account) in accounts {
                written_accounts.insert(name, account);
            }
            if let Err(e) = crate::state::save_accounts(&accounts_path, &written_accounts) {
                reporter(format!("[持久化] 保存账号库失败：{e}"));
            }
        }
        if let Some(respawns) = respawns {
            if let Err(e) = crate::state::write_respawn_saves(&respawn_path, &respawns) {
                reporter(format!("[持久化] 保存刷怪进度失败：{e}"));
            }
        }

        state = shared.lock_state();
        state.in_flight = false;
        if state.flush_requested && !state.has_pending() {
            state.flush_requested = false;
        }
        shared.ready.notify_all();
    }
}

static ATOMIC_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// 同目录临时文件写完 + fsync 后原子替换目标；崩溃时目标要么是旧完整文件，要么是新完整文件。
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    if let Some(parent) = parent {
        fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{e}"))?;
    }
    let name = path
        .file_name()
        .ok_or_else(|| format!("保存路径没有文件名：{}", path.display()))?
        .to_string_lossy();
    let seq = ATOMIC_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!(".{name}.{}.{seq}.tmp", std::process::id());
    let tmp = match parent {
        Some(parent) => parent.join(&tmp_name),
        None => PathBuf::from(&tmp_name),
    };
    let result = (|| -> Result<(), String> {
        let mut file = fs::File::create(&tmp)
            .map_err(|e| format!("创建临时文件 {} 失败：{e}", tmp.display()))?;
        file.write_all(bytes)
            .map_err(|e| format!("写入临时文件 {} 失败：{e}", tmp.display()))?;
        file.sync_all()
            .map_err(|e| format!("同步临时文件 {} 失败：{e}", tmp.display()))?;
        drop(file);
        fs::rename(&tmp, path).map_err(|e| format!("替换 {} 失败：{e}", path.display()))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn persistence_failures_are_reported_to_injected_log() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let base = std::env::temp_dir().join(format!(
            "rustcrystal-persist-report-{}-{stamp}",
            std::process::id()
        ));
        fs::create_dir_all(&base).unwrap();
        // 让账号库目标路径是一个目录：原子替换必然失败，用于验证错误回调被调用。
        let accounts_path = base.join("accounts.txt");
        fs::create_dir_all(&accounts_path).unwrap();
        let respawn_path = base.join("RespawnSaves.txt");
        let messages: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let sink = messages.clone();
        let reporter: ErrorReporter = Arc::new(move |message| {
            if let Ok(mut messages) = sink.lock() {
                messages.push(message);
            }
        });
        let worker = PersistWorker::spawn_with_reporter(accounts_path, respawn_path, reporter);
        let mut snapshot = PersistSnapshot::default();
        snapshot.accounts.insert("probe".to_string(), Account::default());
        worker.enqueue(snapshot);
        worker.flush();
        drop(worker);
        let messages = messages.lock().unwrap();
        assert!(
            messages.iter().any(|message| message.contains("保存账号库失败")),
            "应上报账号库写盘失败：{messages:?}"
        );
        drop(messages);
        let _ = fs::remove_dir_all(&base);
    }
}
