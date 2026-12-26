//! `std::sync::Mutex` 的毒化恢复扩展。
//!
//! 某个线程持锁 panic 后，std Mutex 会永久进入 poison 状态；若后续代码继续
//! `.lock().unwrap()`，每个连接线程、AI 线程和 UI 线程都会连锁 panic，表现为整服逐步掉线。
//! 这里统一恢复内部数据（panic 已由线程的 unwind 处理，锁内数据通常仍可用），
//! 让服务端可以记录/继续运行而不是二次崩溃。

use std::sync::{Mutex, MutexGuard};

pub(crate) trait LockExt<T> {
    /// 获取锁；若此前持锁线程 panic 导致毒化，则取出内部数据继续使用。
    fn lock_recover(&self) -> MutexGuard<'_, T>;
}

impl<T> LockExt<T> for Mutex<T> {
    fn lock_recover(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn poisoned_mutex_still_returns_inner_data() {
        let mutex = Arc::new(Mutex::new(41u32));
        let worker = Arc::clone(&mutex);
        // 持锁线程 panic：std Mutex 进入 poison 状态。
        let panicked = std::thread::spawn(move || {
            let mut guard = worker.lock().unwrap();
            *guard += 1;
            panic!("模拟持锁线程崩溃");
        })
        .join();
        assert!(panicked.is_err());
        assert!(mutex.is_poisoned());
        // 普通 lock().unwrap() 会再次 panic；lock_recover 应取回已写入的内部数据。
        assert_eq!(*mutex.lock_recover(), 42);
    }
}
