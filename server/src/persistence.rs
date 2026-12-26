//! 服务端持久化执行层：后台单写线程、快照合并与原子文件替换。
//!
//! 领域对象（账号、角色、邮件、刷怪进度）的编码仍在 `state`；本模块只负责
//! 线程调度和磁盘 I/O，避免把网络/世界线程阻塞在全量写盘上。

use crate::state::{Account, RespawnSaveEntry};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

pub(crate) type RespawnSnapshot = HashMap<(String, i32), RespawnSaveEntry>;

/// 交给后台持久化线程的快照。`RuntimeState::save` 只在全局锁内克隆内存状态，
/// 文本序列化、文件写入和 fsync 都在锁外由单写线程完成。
#[derive(Default)]
pub(crate) struct PersistSnapshot {
    pub accounts: HashMap<String, Account>,
    pub respawns: RespawnSnapshot,
}

enum PersistMessage {
    Save(PersistSnapshot),
    Flush(Sender<()>),
}

/// 单后台线程的顺序写入器。多个 save 连续到达时只落盘最新快照；Flush 保证此前
/// 所有 save 已写完，停服和测试可借此得到确定结果。
pub(crate) struct PersistWorker {
    tx: Option<Sender<PersistMessage>>,
    join: Option<JoinHandle<()>>,
}

impl PersistWorker {
    pub(crate) fn spawn(accounts_path: PathBuf, respawn_path: PathBuf) -> Self {
        let (tx, rx) = mpsc::channel();
        let join = thread::spawn(move || persist_loop(rx, accounts_path, respawn_path));
        Self { tx: Some(tx), join: Some(join) }
    }

    pub(crate) fn enqueue(&self, snapshot: PersistSnapshot) {
        let Some(tx) = &self.tx else {
            eprintln!("持久化线程已停止，无法保存");
            return;
        };
        if tx.send(PersistMessage::Save(snapshot)).is_err() {
            eprintln!("持久化线程已退出，保存请求被丢弃");
        }
    }

    pub(crate) fn flush(&self) {
        let Some(tx) = &self.tx else { return };
        let (done_tx, done_rx) = mpsc::channel();
        if tx.send(PersistMessage::Flush(done_tx)).is_ok() {
            // 写入线程退出时 sender 会被丢弃，recv 返回 Err，不会永久阻塞。
            let _ = done_rx.recv();
        }
    }
}

impl Drop for PersistWorker {
    fn drop(&mut self) {
        // 关闭通道后写线程会先把队列中已有快照全部处理完再退出。
        self.tx.take();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn persist_loop(
    rx: Receiver<PersistMessage>,
    accounts_path: PathBuf,
    respawn_path: PathBuf,
) {
    loop {
        let Ok(mut message) = rx.recv() else { break };
        let mut latest: Option<PersistSnapshot> = None;
        loop {
            match message {
                PersistMessage::Save(snapshot) => latest = Some(snapshot),
                PersistMessage::Flush(done) => {
                    if let Some(snapshot) = latest.take() {
                        persist_snapshot(&accounts_path, &respawn_path, &snapshot);
                    }
                    let _ = done.send(());
                }
            }
            match rx.try_recv() {
                Ok(next) => message = next,
                Err(_) => break,
            }
        }
        if let Some(snapshot) = latest.take() {
            persist_snapshot(&accounts_path, &respawn_path, &snapshot);
        }
    }
}

fn persist_snapshot(accounts_path: &Path, respawn_path: &Path, snapshot: &PersistSnapshot) {
    if let Err(e) = crate::state::save_accounts(accounts_path, &snapshot.accounts) {
        eprintln!("保存账号库失败：{e}");
    }
    if let Err(e) = crate::state::write_respawn_saves(respawn_path, &snapshot.respawns) {
        eprintln!("保存刷怪进度失败：{e}");
    }
}

static ATOMIC_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// 同目录临时文件写完 + fsync 后原子替换目标；崩溃时目标要么是旧完整文件，要么是新完整文件。
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    if let Some(parent) = parent {
        fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{e}"))?;
    }
    let name = path.file_name()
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
        fs::rename(&tmp, path)
            .map_err(|e| format!("替换 {} 失败：{e}", path.display()))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}
