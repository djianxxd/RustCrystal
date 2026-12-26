//! Shared start/stop runtime used by both the headless CLI and the egui shell.

use crate::config::GatewayConfig;
use crate::logging::{LogBuffer, RequestLogger};
use crate::server::{self, ServerStats};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;
use tokio::sync::oneshot;

struct RunningGateway {
    active_prefix: String,
    shutdown: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
    stats: ServerStats,
    max_concurrent: usize,
}

pub struct GatewayRuntime {
    log_directory: PathBuf,
    console_enabled: bool,
    log_buffer: Option<Arc<LogBuffer>>,
    running: Mutex<Option<RunningGateway>>,
    last_logger: Mutex<Option<Arc<RequestLogger>>>,
    started_at: Mutex<Option<Instant>>,
}

impl GatewayRuntime {
    pub fn new(
        log_directory: PathBuf,
        console_enabled: bool,
        log_buffer: Option<Arc<LogBuffer>>,
    ) -> Self {
        Self {
            log_directory,
            console_enabled,
            log_buffer,
            running: Mutex::new(None),
            last_logger: Mutex::new(None),
            started_at: Mutex::new(None),
        }
    }

    pub fn is_running(&self) -> bool {
        self.running
            .lock()
            .map(|guard| guard.is_some())
            .unwrap_or(false)
    }

    pub fn active_prefix(&self) -> String {
        self.running
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(|running| running.active_prefix.clone()))
            .unwrap_or_default()
    }

    pub fn active_requests(&self) -> usize {
        self.running
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(|running| running.stats.active()))
            .unwrap_or(0)
    }

    pub fn total_requests(&self) -> u64 {
        self.running
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(|running| running.stats.total()))
            .unwrap_or(0)
    }

    pub fn total_bytes(&self) -> u64 {
        self.last_logger
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(|logger| logger.access_bytes()))
            .unwrap_or(0)
    }

    pub fn max_concurrent(&self) -> usize {
        self.running
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(|running| running.max_concurrent))
            .unwrap_or(0)
    }

    pub fn started_at(&self) -> Option<Instant> {
        self.started_at.lock().ok().and_then(|guard| *guard)
    }

    pub fn log_directory(&self) -> &Path {
        &self.log_directory
    }

    pub fn last_logger(&self) -> Option<Arc<RequestLogger>> {
        self.last_logger.lock().ok().and_then(|guard| guard.clone())
    }

    /// Start the HTTP gateway. Returns the active listen URL on success.
    pub fn start(&self, config: &GatewayConfig) -> Result<String, String> {
        let mut running_guard = self
            .running
            .lock()
            .map_err(|_| "网关运行状态锁已损坏".to_string())?;
        if running_guard.is_some() {
            return Err("网关已在运行，请先停止".to_string());
        }

        let logger = Arc::new(RequestLogger::new(
            Some(self.log_directory.clone()),
            self.console_enabled,
            self.log_buffer.clone(),
        ));
        for warning in &config.warnings {
            logger.warn(warning.clone());
        }
        logger.info(format!("配置文件：{}", config.config_file_path.display()));
        logger.info(format!(
            "资源根目录：{}",
            config.resource_root_full_path.display()
        ));
        logger.info(format!(
            "资源包目录：{}",
            config.packages_root_full_path.display()
        ));
        logger.info(format!(
            "鉴权：{}",
            if config.access_code_enabled() {
                "开启（Code / X-Access-Code / ?code=）"
            } else {
                "关闭（AccessCode 为空）"
            }
        ));
        if !config.resource_root_notice.trim().is_empty() {
            logger.warn(config.resource_root_notice.clone());
        }

        let (listener, endpoint) = match server::bind_listener(config) {
            Ok(bound) => bound,
            Err(error) => {
                logger.error(format!("网关启动失败：{error}"));
                return Err(error);
            }
        };
        let active_prefix = endpoint.normalized_url.clone();
        let max_concurrent = config.max_concurrent.max(1) as usize;
        let stats = ServerStats::new();
        let (shutdown_sender, shutdown_receiver) = oneshot::channel();
        let thread_config = Arc::new(config.clone());
        let thread_logger = logger.clone();
        let thread_stats = stats.clone();
        let thread = std::thread::Builder::new()
            .name("MicroGateway.HTTP".to_string())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .thread_name("microgateway-http")
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        thread_logger.error(format!("创建 HTTP 运行时失败：{error}"));
                        return;
                    }
                };
                if let Err(error) = runtime.block_on(server::serve(
                    listener,
                    endpoint,
                    thread_config,
                    thread_logger.clone(),
                    thread_stats,
                    shutdown_receiver,
                )) {
                    thread_logger.error(error);
                }
            })
            .map_err(|error| {
                let message = format!("启动 HTTP 线程失败：{error}");
                logger.error(format!("网关启动失败：{message}"));
                message
            })?;

        logger.info(format!("监听成功：{active_prefix}"));
        logger.info(format!(
            "并发上限：{}，人工延迟：{} ms，批量帧上限：{}",
            config.max_concurrent, config.artificial_delay_ms, config.max_batch_frames
        ));

        *self
            .last_logger
            .lock()
            .map_err(|_| "日志状态锁已损坏".to_string())? = Some(logger);
        *self
            .started_at
            .lock()
            .map_err(|_| "启动时间锁已损坏".to_string())? = Some(Instant::now());
        *running_guard = Some(RunningGateway {
            active_prefix: active_prefix.clone(),
            shutdown: Some(shutdown_sender),
            thread: Some(thread),
            stats,
            max_concurrent,
        });
        Ok(active_prefix)
    }

    /// Stop the gateway and wait for the HTTP thread to exit. Idempotent.
    pub fn stop(&self) {
        let running = match self.running.lock() {
            Ok(mut guard) => guard.take(),
            Err(_) => None,
        };
        let Some(mut running) = running else {
            return;
        };
        let logger = self.last_logger();
        if let Some(logger) = &logger {
            logger.info("正在停止网关……");
        }
        if let Some(shutdown) = running.shutdown.take() {
            let _ = shutdown.send(());
        }
        if let Some(thread) = running.thread.take() {
            let _ = thread.join();
        }
        if let Some(logger) = &logger {
            logger.info(format!(
                "网关已停止，本次共处理 {} 个请求，发送 {} 字节",
                running.stats.total(),
                logger.access_bytes()
            ));
        }
        if let Ok(mut started_at) = self.started_at.lock() {
            *started_at = None;
        }
    }
}

impl Drop for GatewayRuntime {
    fn drop(&mut self) {
        self.stop();
    }
}
