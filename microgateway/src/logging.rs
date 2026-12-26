//! Access/system logging and the bounded in-memory buffer used by the GUI.
//!
//! 日志写入采用「调用线程只入队 + 专用写线程落盘」：请求线程不会因为控制台输出、
//! 打开/写入日志文件或磁盘抖动而被阻塞。文件句柄由写线程长期持有，按日期切换时才重开。

use chrono::{DateTime, Local};
use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

const MAX_PENDING_ENTRIES: usize = 20_000;
const MAX_RECENT_ENTRIES: usize = 5_000;
/// 写线程队列容量：磁盘长期跟不上时丢弃文件/控制台日志（不阻塞请求线程），
/// 计数通过 `dropped_file_entries()` 暴露；GUI 内存日志缓冲不受此队列影响。
const LOG_QUEUE_CAPACITY: usize = 8_192;

#[derive(Debug, Clone)]
pub struct LogEntry {
    pub timestamp: DateTime<Local>,
    pub level: String,
    pub message: String,
    pub client_ip: String,
    pub method: String,
    pub path: String,
    pub status_code: i32,
    pub bytes: i64,
    pub elapsed_ms: i64,
}

impl LogEntry {
    pub fn system(level: &str, message: impl Into<String>) -> Self {
        Self {
            timestamp: Local::now(),
            level: if level.trim().is_empty() {
                "INFO".to_string()
            } else {
                level.trim().to_string()
            },
            message: message.into(),
            client_ip: String::new(),
            method: String::new(),
            path: String::new(),
            status_code: 0,
            bytes: 0,
            elapsed_ms: 0,
        }
    }

    pub fn is_access(&self) -> bool {
        self.level.eq_ignore_ascii_case("ACCESS")
    }

    pub fn text_line(&self) -> String {
        format!(
            "[{}] [{}] {}",
            self.timestamp.format("%Y-%m-%d %H:%M:%S%.3f"),
            self.level,
            self.message
        )
    }

    /// Tab-separated row used by “另存为”.
    pub fn tsv_line(&self) -> String {
        if self.is_access() {
            format!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                self.timestamp.format("%Y-%m-%d %H:%M:%S%.3f"),
                self.level,
                self.client_ip,
                self.method,
                self.path,
                self.status_code,
                self.bytes,
                self.elapsed_ms
            )
        } else {
            format!(
                "{}\t{}\t\t\t{}\t\t\t",
                self.timestamp.format("%Y-%m-%d %H:%M:%S%.3f"),
                self.level,
                self.message.replace('\t', " ")
            )
        }
    }
}

#[derive(Debug, Default)]
struct BufferInner {
    pending: VecDeque<LogEntry>,
    recent: VecDeque<LogEntry>,
    dropped: u64,
}

#[derive(Debug, Default)]
pub struct LogBuffer {
    inner: Mutex<BufferInner>,
}

impl LogBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&self, entry: LogEntry) {
        let Ok(mut inner) = self.inner.lock() else {
            return;
        };
        inner.pending.push_back(entry.clone());
        inner.recent.push_back(entry);
        while inner.recent.len() > MAX_RECENT_ENTRIES {
            inner.recent.pop_front();
        }
        while inner.pending.len() > MAX_PENDING_ENTRIES {
            inner.pending.pop_front();
            inner.dropped = inner.dropped.saturating_add(1);
        }
    }

    pub fn take_pending(&self, max: usize) -> Vec<LogEntry> {
        if max == 0 {
            return Vec::new();
        }
        let Ok(mut inner) = self.inner.lock() else {
            return Vec::new();
        };
        let count = max.min(inner.pending.len());
        inner.pending.drain(..count).collect()
    }

    pub fn snapshot_recent(&self) -> Vec<LogEntry> {
        self.inner
            .lock()
            .map(|inner| inner.recent.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn clear(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.pending.clear();
            inner.recent.clear();
            inner.dropped = 0;
        }
    }

    pub fn dropped(&self) -> u64 {
        self.inner.lock().map(|inner| inner.dropped).unwrap_or(0)
    }
}

enum LogJob {
    Entry(LogEntry),
    /// 刷新并确认此前排队的日志都已写出（测试/关闭时使用）。
    Flush(mpsc::Sender<()>),
}

struct WriterState {
    log_directory: Option<PathBuf>,
    console_enabled: bool,
    current_date: String,
    file: Option<File>,
}

impl WriterState {
    fn write_line(&mut self, date: &str, line: &str) {
        if self.console_enabled {
            println!("{line}");
        }
        let Some(directory) = &self.log_directory else {
            return;
        };
        if self.file.is_none() || self.current_date != date {
            let path = directory.join(format!("MicroGateway-{date}.log"));
            self.file = OpenOptions::new().create(true).append(true).open(path).ok();
            self.current_date = date.to_string();
        }
        if let Some(file) = self.file.as_mut() {
            if writeln!(file, "{line}").is_err() {
                // 写失败（磁盘满/句柄失效）时丢弃句柄，下一条日志会重新尝试打开。
                self.file = None;
            }
        }
    }
}

fn log_writer_loop(rx: Receiver<LogJob>, mut state: WriterState) {
    while let Ok(job) = rx.recv() {
        match job {
            LogJob::Entry(entry) => {
                let line = entry.text_line();
                let date = entry.timestamp.format("%Y%m%d").to_string();
                state.write_line(&date, &line);
            }
            LogJob::Flush(ack) => {
                if let Some(file) = state.file.as_mut() {
                    let _ = file.flush();
                }
                let _ = ack.send(());
            }
        }
    }
    if let Some(file) = state.file.as_mut() {
        let _ = file.flush();
    }
}

/// Console/file/in-memory logger. File failures never affect request handling.
pub struct RequestLogger {
    log_directory: Option<PathBuf>,
    buffer: Option<Arc<LogBuffer>>,
    sender: Option<SyncSender<LogJob>>,
    writer: Mutex<Option<JoinHandle<()>>>,
    dropped_file_entries: AtomicU64,
    access_count: AtomicU64,
    access_bytes: AtomicU64,
}

impl RequestLogger {
    pub fn new(
        log_directory: Option<PathBuf>,
        console_enabled: bool,
        buffer: Option<Arc<LogBuffer>>,
    ) -> Self {
        let log_directory = log_directory.filter(|path| {
            if path.as_os_str().is_empty() {
                return false;
            }
            fs::create_dir_all(path).is_ok()
        });
        let writer_enabled = log_directory.is_some() || console_enabled;
        let (sender, writer) = if writer_enabled {
            let (tx, rx) = mpsc::sync_channel::<LogJob>(LOG_QUEUE_CAPACITY);
            let state = WriterState {
                log_directory: log_directory.clone(),
                console_enabled,
                current_date: String::new(),
                file: None,
            };
            match thread::Builder::new()
                .name("MicroGateway.Log".to_string())
                .spawn(move || log_writer_loop(rx, state))
            {
                Ok(handle) => (Some(tx), Some(handle)),
                Err(error) => {
                    eprintln!("[日志] 创建日志写线程失败，文件/控制台日志将不可用：{error}");
                    (None, None)
                }
            }
        } else {
            (None, None)
        };
        Self {
            log_directory,
            buffer,
            sender,
            writer: Mutex::new(writer),
            dropped_file_entries: AtomicU64::new(0),
            access_count: AtomicU64::new(0),
            access_bytes: AtomicU64::new(0),
        }
    }

    pub fn log_directory(&self) -> Option<&Path> {
        self.log_directory.as_deref()
    }

    pub fn access_count(&self) -> u64 {
        self.access_count.load(Ordering::Relaxed)
    }

    pub fn access_bytes(&self) -> u64 {
        self.access_bytes.load(Ordering::Relaxed)
    }

    /// 写线程队列已满/不可用而被丢弃的文件或控制台日志条数（不影响 GUI 内存缓冲）。
    pub fn dropped_file_entries(&self) -> u64 {
        self.dropped_file_entries.load(Ordering::Relaxed)
    }

    pub fn info(&self, message: impl Into<String>) {
        self.write_entry(LogEntry::system("INFO", message));
    }

    pub fn warn(&self, message: impl Into<String>) {
        self.write_entry(LogEntry::system("WARN", message));
    }

    pub fn error(&self, message: impl Into<String>) {
        self.write_entry(LogEntry::system("ERROR", message));
    }

    pub fn access(
        &self,
        client_ip: &str,
        method: &str,
        path: &str,
        status_code: i32,
        bytes_sent: i64,
        elapsed_ms: i64,
    ) {
        self.access_count.fetch_add(1, Ordering::Relaxed);
        self.access_bytes
            .fetch_add(bytes_sent.max(0) as u64, Ordering::Relaxed);
        let client = if client_ip.trim().is_empty() {
            "-"
        } else {
            client_ip
        };
        let method = if method.trim().is_empty() {
            "-"
        } else {
            method
        };
        let path = if path.trim().is_empty() { "/" } else { path };
        let message = format!(
            "{} {} {} -> {} {}B ({}ms)",
            client, method, path, status_code, bytes_sent, elapsed_ms
        );
        self.write_entry(LogEntry {
            timestamp: Local::now(),
            level: "ACCESS".to_string(),
            message,
            client_ip: client.to_string(),
            method: method.to_string(),
            path: path.to_string(),
            status_code,
            bytes: bytes_sent,
            elapsed_ms,
        });
    }

    /// 等待写线程处理完此前排队的所有日志（不阻塞常规请求路径，仅测试/关闭/诊断使用）。
    pub fn flush(&self) {
        let Some(sender) = &self.sender else { return };
        let (done_tx, done_rx) = mpsc::channel();
        if sender.send(LogJob::Flush(done_tx)).is_ok() {
            let _ = done_rx.recv();
        }
    }

    fn write_entry(&self, entry: LogEntry) {
        // GUI 内存日志缓冲是纯内存操作，保持同步以便界面即时可见。
        if let Some(buffer) = &self.buffer {
            buffer.add(entry.clone());
        }
        let Some(sender) = &self.sender else { return };
        match sender.try_send(LogJob::Entry(entry)) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => {
                self.dropped_file_entries.fetch_add(1, Ordering::Relaxed);
            }
            Err(TrySendError::Disconnected(_)) => {
                self.dropped_file_entries.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

impl Drop for RequestLogger {
    fn drop(&mut self) {
        // 关闭队列后写线程会把剩余日志写完再退出。
        self.sender.take();
        if let Ok(mut writer) = self.writer.lock() {
            if let Some(handle) = writer.take() {
                let _ = handle.join();
            }
        }
    }
}

/// Convenience helper used by tests and GUI export.
pub fn save_logs_tsv(path: &Path, entries: &[LogEntry]) -> io::Result<()> {
    let mut text = String::new();
    for entry in entries {
        text.push_str(&entry.tsv_line());
        text.push_str("\r\n");
    }
    fs::write(path, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffer_is_bounded_and_drops_oldest_pending() {
        let buffer = LogBuffer::new();
        for index in 0..(MAX_PENDING_ENTRIES + 5) {
            buffer.add(LogEntry::system("INFO", format!("line-{index}")));
        }
        assert_eq!(buffer.dropped(), 5);
        assert_eq!(buffer.snapshot_recent().len(), MAX_RECENT_ENTRIES);
        assert_eq!(buffer.snapshot_recent()[0].message, "line-15005");
        let pending = buffer.take_pending(MAX_PENDING_ENTRIES + 10);
        assert_eq!(pending.len(), MAX_PENDING_ENTRIES);
        assert_eq!(pending[0].message, "line-5");
        assert!(buffer.take_pending(10).is_empty());
    }

    #[test]
    fn logger_writes_access_line_and_counts_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let buffer = Arc::new(LogBuffer::new());
        let logger =
            RequestLogger::new(Some(dir.path().to_path_buf()), false, Some(buffer.clone()));
        logger.access("127.0.0.1", "GET", "/api/health", 200, 2, 1);
        assert_eq!(logger.access_count(), 1);
        assert_eq!(logger.access_bytes(), 2);
        let recent = buffer.snapshot_recent();
        assert_eq!(recent.len(), 1);
        assert!(recent[0].is_access());
        assert_eq!(recent[0].status_code, 200);
        // 写线程异步落盘：flush 保证此前日志已写出后再检查文件。
        logger.flush();
        assert_eq!(logger.dropped_file_entries(), 0);
        let files: Vec<_> = fs::read_dir(dir.path()).unwrap().collect();
        assert_eq!(files.len(), 1);
        let text = fs::read_to_string(files[0].as_ref().unwrap().path()).unwrap();
        assert!(text.contains("[ACCESS] 127.0.0.1 GET /api/health -> 200 2B (1ms)"));

        // Drop 时队列中剩余日志也必须写完。
        logger.info("shutdown-marker");
        drop(logger);
        let text = fs::read_to_string(files[0].as_ref().unwrap().path()).unwrap();
        assert!(text.contains("shutdown-marker"), "Drop 应把排队的日志写完");
    }
}
