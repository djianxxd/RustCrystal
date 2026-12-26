//! Access/system logging and the bounded in-memory buffer used by the GUI.

use chrono::{DateTime, Local};
use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

const MAX_PENDING_ENTRIES: usize = 20_000;
const MAX_RECENT_ENTRIES: usize = 5_000;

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

/// Console/file/in-memory logger. File failures never affect request handling.
pub struct RequestLogger {
    log_directory: Option<PathBuf>,
    console_enabled: bool,
    buffer: Option<Arc<LogBuffer>>,
    write_lock: Mutex<()>,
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
        Self {
            log_directory,
            console_enabled,
            buffer,
            write_lock: Mutex::new(()),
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

    fn write_entry(&self, entry: LogEntry) {
        let line = entry.text_line();
        if let Ok(_guard) = self.write_lock.lock() {
            if self.console_enabled {
                println!("{line}");
            }
            if let Some(directory) = &self.log_directory {
                let file_name = format!("MicroGateway-{}.log", entry.timestamp.format("%Y%m%d"));
                let path = directory.join(file_name);
                if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
                    let _ = writeln!(file, "{line}");
                }
            }
        }
        if let Some(buffer) = &self.buffer {
            buffer.add(entry);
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
        let files: Vec<_> = fs::read_dir(dir.path()).unwrap().collect();
        assert_eq!(files.len(), 1);
        let text = fs::read_to_string(files[0].as_ref().unwrap().path()).unwrap();
        assert!(text.contains("[ACCESS] 127.0.0.1 GET /api/health -> 200 2B (1ms)"));
    }
}
