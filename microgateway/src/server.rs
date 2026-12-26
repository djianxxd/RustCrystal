//! Axum/Tokio HTTP server implementing the MicroGateway routes, authentication,
//! CORS, path-traversal defences, Range downloads and the batch frame API.

use crate::config::{parse_listen_url, GatewayConfig, ListenEndpoint, DEFAULT_MAX_BATCH_FRAMES};
use crate::library::LibraryReader;
use crate::logging::RequestLogger;
use axum::body::{to_bytes, Body};
use axum::extract::{ConnectInfo, OriginalUri, State};
use axum::http::header::{
    ACCEPT_ENCODING, ACCEPT_RANGES, ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_METHODS,
    ACCESS_CONTROL_ALLOW_ORIGIN, ACCESS_CONTROL_EXPOSE_HEADERS, CONTENT_ENCODING, CONTENT_LENGTH,
    CONTENT_RANGE, CONTENT_TYPE, RANGE, VARY,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri};
use axum::response::Response;
use axum::Router;
use bytes::Bytes as AxumBytes;
use futures_util::{stream, Stream, StreamExt};
use std::fs;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::net::TcpListener as TokioTcpListener;
use tokio::sync::{oneshot, OwnedSemaphorePermit, Semaphore};
use tokio_util::io::ReaderStream;

const FILE_ROUTE_PREFIX: &str = "/api/file/";
const LIBRARY_HEADER_ROUTE_PREFIX: &str = "/api/libheader/";
const LIBRARY_IMAGE_ROUTE_PREFIX: &str = "/api/libimage/";
const LIBRARY_IMAGES_ROUTE_PREFIX: &str = "/api/libimages/";
const HEALTH_ROUTE: &str = "/api/health";
const TEXT_CONTENT_TYPE: &str = "text/plain; charset=UTF-8";
const BINARY_CONTENT_TYPE: &str = "application/octet-stream";
const JSON_CONTENT_TYPE: &str = "application/json; charset=UTF-8";
const MAX_BATCH_BODY_BYTES: usize = 64 * 1024;
const CONCURRENCY_WAIT_SECONDS: u64 = 30;
/// 收到停止信号后等待在途下载自行结束的最长时间；超时由 runtime 丢弃连接强制收尾。
const GRACEFUL_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone)]
pub struct ServerStats {
    pub active_requests: Arc<AtomicUsize>,
    pub total_requests: Arc<AtomicU64>,
}

impl Default for ServerStats {
    fn default() -> Self {
        Self::new()
    }
}

impl ServerStats {
    pub fn new() -> Self {
        Self {
            active_requests: Arc::new(AtomicUsize::new(0)),
            total_requests: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn active(&self) -> usize {
        self.active_requests.load(Ordering::Relaxed)
    }

    pub fn total(&self) -> u64 {
        self.total_requests.load(Ordering::Relaxed)
    }
}

struct ServerState {
    config: Arc<GatewayConfig>,
    logger: Arc<RequestLogger>,
    /// 库读取器会被移入 `spawn_blocking` 任务，因此用 Arc 共享。
    library: Arc<LibraryReader>,
    endpoint: ListenEndpoint,
    semaphore: Arc<Semaphore>,
    pending: Arc<AtomicUsize>,
    stats: ServerStats,
    max_concurrent: usize,
    common_headers: Vec<(HeaderName, HeaderValue)>,
}

struct PendingGuard(Option<Arc<AtomicUsize>>);

impl PendingGuard {
    fn disarm(mut self) -> Arc<AtomicUsize> {
        self.0.take().expect("pending guard armed")
    }
}

impl Drop for PendingGuard {
    fn drop(&mut self) {
        if let Some(counter) = self.0.take() {
            counter.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

/// 访问日志在响应体真正结束（发送完毕/客户端断开）时记录：耗时包含流式传输，
/// 字节数为实际写出的响应体字节数（HEAD/空响应为 0）。
struct AccessLog {
    logger: Arc<RequestLogger>,
    meta: RequestMeta,
    started: Instant,
    status: i32,
    body_bytes: i64,
    logged: bool,
}

struct RequestGuard {
    _permit: OwnedSemaphorePermit,
    pending: Arc<AtomicUsize>,
    active: Arc<AtomicUsize>,
    access: Option<AccessLog>,
}

impl RequestGuard {
    fn finish(&mut self) {
        let Some(access) = self.access.as_mut() else { return };
        if access.logged {
            return;
        }
        access.logged = true;
        let elapsed_ms = access.started.elapsed().as_millis() as i64;
        access.logger.access(
            &access.meta.client_ip,
            &access.meta.method,
            &redact_sensitive_query(&access.meta.raw_url),
            access.status,
            access.body_bytes,
            elapsed_ms,
        );
    }
}

impl Drop for RequestGuard {
    fn drop(&mut self) {
        // 先补记访问日志，再释放配额。
        self.finish();
        self.pending.fetch_sub(1, Ordering::AcqRel);
        self.active.fetch_sub(1, Ordering::AcqRel);
    }
}

struct RequestMeta {
    method: String,
    raw_url: String,
    raw_path: String,
    client_ip: String,
}

/// Synchronously bind the configured listen address. The returned listener is
/// already non-blocking and can be moved into [`serve`] on a Tokio runtime.
pub fn bind_listener(
    config: &GatewayConfig,
) -> Result<(std::net::TcpListener, ListenEndpoint), String> {
    let endpoint = parse_listen_url(&config.listen_url)?;
    let address = format!("{}:{}", endpoint.bind_host(), endpoint.port);
    let listener = std::net::TcpListener::bind(&address).map_err(|error| {
        format!(
            "无法绑定 {}（{}）：{}",
            endpoint.normalized_url, address, error
        )
    })?;
    listener
        .set_nonblocking(true)
        .map_err(|error| format!("设置非阻塞监听失败：{error}"))?;
    Ok((listener, endpoint))
}

/// Serve HTTP requests until `shutdown` resolves. The listener should come from
/// [`bind_listener`].
pub async fn serve(
    listener: std::net::TcpListener,
    endpoint: ListenEndpoint,
    config: Arc<GatewayConfig>,
    logger: Arc<RequestLogger>,
    stats: ServerStats,
    shutdown: oneshot::Receiver<()>,
) -> Result<(), String> {
    let listener = TokioTcpListener::from_std(listener)
        .map_err(|error| format!("启动异步监听失败：{error}"))?;

    let max_concurrent = config.max_concurrent.max(1) as usize;
    let mut common_headers = Vec::new();
    let allow_origin = config.allow_origin.trim();
    if !allow_origin.is_empty() {
        if let Ok(value) = HeaderValue::from_str(allow_origin) {
            common_headers.push((ACCESS_CONTROL_ALLOW_ORIGIN, value));
            common_headers.push((
                ACCESS_CONTROL_ALLOW_METHODS,
                HeaderValue::from_static("GET, HEAD, POST, OPTIONS"),
            ));
            common_headers.push((
                ACCESS_CONTROL_ALLOW_HEADERS,
                HeaderValue::from_static("Code, X-Access-Code, Range, Content-Type"),
            ));
            common_headers.push((
                ACCESS_CONTROL_EXPOSE_HEADERS,
                HeaderValue::from_static("Content-Range, Content-Length, Accept-Ranges"),
            ));
        }
    }

    let state = Arc::new(ServerState {
        config,
        logger,
        library: Arc::new(LibraryReader::new()),
        endpoint,
        semaphore: Arc::new(Semaphore::new(max_concurrent)),
        pending: Arc::new(AtomicUsize::new(0)),
        stats,
        max_concurrent,
        common_headers,
    });
    let app = Router::new()
        .fallback(handle_request)
        .with_state(state.clone());
    // 收到停止信号后先优雅等待在途响应；超过 GRACEFUL_SHUTDOWN_TIMEOUT 仍未结束则返回，
    // 由调用方（runtime 线程）丢弃 Tokio runtime 强制关闭剩余连接，避免 GUI “停止”长时间卡死。
    let (stopping_tx, stopping_rx) = oneshot::channel::<()>();
    let graceful = async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(async move {
            let _ = shutdown.await;
            let _ = stopping_tx.send(());
        })
        .await
    };
    tokio::pin!(graceful);
    let force_stop = async move {
        if stopping_rx.await.is_ok() {
            tokio::time::sleep(GRACEFUL_SHUTDOWN_TIMEOUT).await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    tokio::select! {
        result = &mut graceful => result.map_err(|error| format!("HTTP 服务异常退出：{error}")),
        _ = force_stop => Ok(()),
    }
}

async fn handle_request(
    State(state): State<Arc<ServerState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    OriginalUri(uri): OriginalUri,
    method: Method,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let raw_path = uri.path().to_string();
    let raw_url = uri
        .path_and_query()
        .map(|value| value.as_str().to_string())
        .unwrap_or_else(|| "/".to_string());
    let meta = RequestMeta {
        method: method.as_str().to_string(),
        raw_url,
        raw_path,
        client_ip: peer.ip().to_string(),
    };

    let pending_limit = state.max_concurrent.saturating_mul(4).max(1);
    let Some(pending_guard) = try_enter_pending(state.pending.clone(), pending_limit) else {
        state.logger.warn(format!(
            "待处理请求积压已满（MaxConcurrent={}），直接拒绝：{}",
            state.max_concurrent, meta.raw_path
        ));
        return empty_status(StatusCode::SERVICE_UNAVAILABLE);
    };

    let permit = match tokio::time::timeout(
        Duration::from_secs(CONCURRENCY_WAIT_SECONDS),
        state.semaphore.clone().acquire_owned(),
    )
    .await
    {
        Ok(Ok(permit)) => permit,
        _ => {
            state.logger.warn(format!(
                "并发已满（MaxConcurrent={}），拒绝请求：{}",
                state.max_concurrent, meta.raw_url
            ));
            return empty_status(StatusCode::SERVICE_UNAVAILABLE);
        }
    };

    let pending = pending_guard.disarm();
    state.stats.active_requests.fetch_add(1, Ordering::AcqRel);
    let total = state.stats.total_requests.fetch_add(1, Ordering::AcqRel) + 1;
    if total == 1 {
        state.logger.info("已收到第一个请求，网关工作正常");
    }
    let mut guard = RequestGuard {
        _permit: permit,
        pending,
        active: state.stats.active_requests.clone(),
        access: None,
    };

    if state.config.artificial_delay_ms > 0 {
        tokio::time::sleep(Duration::from_millis(
            state.config.artificial_delay_ms as u64,
        ))
        .await;
    }

    let started = Instant::now();
    let (mut response, _planned_bytes) =
        process_request(&state, &meta, &method, &headers, &uri, body).await;
    for (name, value) in &state.common_headers {
        response.headers_mut().insert(name.clone(), value.clone());
    }
    // 访问日志推迟到响应体发送完毕/连接结束时写入（见 RequestGuard::finish），
    // 这样流式下载的真实耗时与实际写出字节数才能被记录。
    guard.access = Some(AccessLog {
        logger: state.logger.clone(),
        status: response.status().as_u16() as i32,
        meta,
        started,
        body_bytes: 0,
        logged: false,
    });
    attach_guard(response, guard)
}

fn try_enter_pending(counter: Arc<AtomicUsize>, limit: usize) -> Option<PendingGuard> {
    let mut current = counter.load(Ordering::Acquire);
    loop {
        if current >= limit {
            return None;
        }
        match counter.compare_exchange_weak(
            current,
            current + 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => return Some(PendingGuard(Some(counter))),
            Err(actual) => current = actual,
        }
    }
}

/// Keep the concurrency permit and queue slot alive until the response body has
/// been fully consumed by Hyper (or the connection is dropped).
fn attach_guard(response: Response, guard: RequestGuard) -> Response {
    let (parts, body) = response.into_parts();
    let data_stream: Pin<Box<dyn Stream<Item = Result<AxumBytes, axum::Error>> + Send>> =
        Box::pin(body.into_data_stream());
    let guarded = stream::unfold(
        (data_stream, Some(guard)),
        |(mut data_stream, mut guard)| async move {
            match data_stream.next().await {
                Some(item) => {
                    if let Ok(bytes) = &item {
                        if let Some(access) = guard.as_mut().and_then(|g| g.access.as_mut()) {
                            access.body_bytes += bytes.len() as i64;
                        }
                    }
                    let item = item.map_err(io::Error::other);
                    Some((item, (data_stream, guard)))
                }
                None => {
                    // drop 会调用 RequestGuard::finish：记录真实耗时与已发送字节数。
                    drop(guard);
                    None
                }
            }
        },
    );
    Response::from_parts(parts, Body::from_stream(guarded))
}

fn empty_status(status: StatusCode) -> Response {
    Response::builder()
        .status(status)
        .body(Body::empty())
        .expect("static status response")
}

fn payload_response(
    status: StatusCode,
    payload: impl Into<AxumBytes>,
    content_type: Option<&'static str>,
    head_only: bool,
) -> (Response, i64) {
    let payload = payload.into();
    let length = payload.len();
    let body = if head_only || length == 0 {
        Body::empty()
    } else {
        Body::from(payload)
    };
    let mut response = Response::builder()
        .status(status)
        .body(body)
        .expect("static payload response");
    if let Some(content_type) = content_type {
        response
            .headers_mut()
            .insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
    }
    if status != StatusCode::NO_CONTENT {
        response.headers_mut().insert(
            CONTENT_LENGTH,
            HeaderValue::from_str(&length.to_string()).expect("content length"),
        );
    }
    let sent = if head_only { 0 } else { length as i64 };
    (response, sent)
}

fn text_response(status: StatusCode, text: &str, head_only: bool) -> (Response, i64) {
    payload_response(
        status,
        AxumBytes::copy_from_slice(text.as_bytes()),
        Some(TEXT_CONTENT_TYPE),
        head_only,
    )
}

fn binary_response(status: StatusCode, payload: Vec<u8>, head_only: bool) -> (Response, i64) {
    payload_response(
        status,
        AxumBytes::from(payload),
        Some(BINARY_CONTENT_TYPE),
        head_only,
    )
}

async fn process_request(
    state: &Arc<ServerState>,
    meta: &RequestMeta,
    method: &Method,
    headers: &HeaderMap,
    uri: &Uri,
    body: Body,
) -> (Response, i64) {
    let head_only = *method == Method::HEAD;

    if *method == Method::OPTIONS {
        return (
            Response::builder()
                .status(StatusCode::NO_CONTENT)
                .body(Body::empty())
                .expect("options response"),
            0,
        );
    }

    let (route_path, in_base) = strip_base_path(&state.endpoint.base_path, &meta.raw_path);
    if contains_parent_traversal(&meta.raw_path) || contains_parent_traversal(&route_path) {
        return text_response(
            StatusCode::BAD_REQUEST,
            "bad request: parent traversal denied",
            head_only,
        );
    }

    let is_get = *method == Method::GET;
    let is_head = *method == Method::HEAD;
    let is_post = *method == Method::POST;
    let is_batch_images_path = starts_with_ci(&route_path, LIBRARY_IMAGES_ROUTE_PREFIX);
    if !is_get && !is_head && !(is_post && is_batch_images_path) {
        return text_response(
            StatusCode::METHOD_NOT_ALLOWED,
            "method not allowed",
            head_only,
        );
    }
    if !in_base {
        return text_response(StatusCode::NOT_FOUND, "not found", head_only);
    }

    if route_path.is_empty() || route_path == "/" {
        return text_response(StatusCode::OK, &build_banner(state), head_only);
    }
    if route_path.eq_ignore_ascii_case(HEALTH_ROUTE) {
        return text_response(StatusCode::OK, "ok", head_only);
    }
    if starts_with_ci(&route_path, "/api/") && !authorize(state, headers, uri) {
        return text_response(StatusCode::UNAUTHORIZED, "unauthorized", head_only);
    }

    if let Some(relative) = strip_prefix_ci(&route_path, FILE_ROUTE_PREFIX) {
        return serve_resource_file(state, relative, headers, head_only).await;
    }
    if let Some(relative) = strip_prefix_ci(&route_path, LIBRARY_HEADER_ROUTE_PREFIX) {
        return serve_library_header(state, relative, head_only).await;
    }
    if let Some(relative) = strip_prefix_ci(&route_path, LIBRARY_IMAGE_ROUTE_PREFIX) {
        return serve_library_image(state, relative, head_only).await;
    }
    if is_post && is_batch_images_path {
        if let Some(relative) = strip_prefix_ci(&route_path, LIBRARY_IMAGES_ROUTE_PREFIX) {
            return serve_library_images(state, relative, &meta.raw_url, headers, body).await;
        }
    }
    text_response(StatusCode::NOT_FOUND, "not found", head_only)
}

fn build_banner(state: &ServerState) -> String {
    let max_batch = if state.config.max_batch_frames > 0 {
        state.config.max_batch_frames
    } else {
        DEFAULT_MAX_BATCH_FRAMES
    };
    let newline = if cfg!(windows) { "\r\n" } else { "\n" };
    [
        format!("MicroGateway {} —— 微端资源分发网关（Rust）", crate::config::GATEWAY_VERSION),
        "  文件下载 : /api/file/<相对路径>    例如 /api/file/Data/Title.Lib".to_string(),
        "  库头部   : /api/libheader/<相对路径>           例如 /api/libheader/Data/Title.Lib".to_string(),
        "  库图块   : /api/libimage/<相对路径>/<帧号>     例如 /api/libimage/Data/Title.Lib/0".to_string(),
        format!("  批量帧   : POST /api/libimages/<相对路径>      请求体 JSON 帧号数组，例如 [1,2,3]（上限 {max_batch} 帧）"),
        "  包索引   : /api/file/Packages/bootstrap-package-index.json".to_string(),
        "  健康检查 : /api/health".to_string(),
        format!("  鉴权     : {}", if state.config.access_code_enabled() { "开启（需要 Code / X-Access-Code / ?code=）" } else { "关闭" }),
    ]
    .join(newline)
}

fn strip_base_path(base_path: &str, raw_path: &str) -> (String, bool) {
    if base_path == "/" {
        return (raw_path.to_string(), true);
    }
    let base_without_trailing = base_path.trim_end_matches('/');
    if raw_path.eq_ignore_ascii_case(base_without_trailing) {
        return ("/".to_string(), true);
    }
    if let Some(rest) = strip_prefix_ci(raw_path, base_without_trailing) {
        if rest.is_empty() {
            return ("/".to_string(), true);
        }
        if rest.starts_with('/') {
            return (rest.to_string(), true);
        }
        return (raw_path.to_string(), false);
    }
    (raw_path.to_string(), false)
}

fn starts_with_ci(value: &str, prefix: &str) -> bool {
    value
        .get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

fn strip_prefix_ci<'a>(value: &'a str, prefix: &str) -> Option<&'a str> {
    if starts_with_ci(value, prefix) {
        value.get(prefix.len()..)
    } else {
        None
    }
}

fn contains_parent_traversal(value: &str) -> bool {
    let path = value.split('?').next().unwrap_or(value);
    let decoded = urldecode(path);
    decoded
        .replace('\\', "/")
        .split('/')
        .any(|segment| segment == "..")
}

/// Decode like `WebUtility.UrlDecode`: `+` becomes a space, `%XX` is decoded.
fn urldecode(value: &str) -> String {
    let plus_decoded = value.replace('+', " ");
    percent_encoding::percent_decode_str(&plus_decoded)
        .decode_utf8_lossy()
        .into_owned()
}

fn invalid_segment_char(ch: char) -> bool {
    matches!(
        ch,
        '\0' | ':' | '/' | '\\' | '"' | '<' | '>' | '|' | '*' | '?'
    )
}

fn header_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(ToString::to_string)
}

fn header_joined(headers: &HeaderMap, name: &str) -> String {
    headers
        .get_all(name)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .collect::<Vec<_>>()
        .join(", ")
}

fn query_parameter(uri: &Uri, name: &str) -> Option<String> {
    let query = uri.query()?;
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if urldecode(key).eq_ignore_ascii_case(name) {
            return Some(urldecode(value));
        }
    }
    None
}

fn authorize(state: &ServerState, headers: &HeaderMap, uri: &Uri) -> bool {
    let expected = state.config.access_code.as_str();
    if expected.trim().is_empty() {
        return true;
    }
    let supplied = header_value(headers, "Code")
        .filter(|value| !value.is_empty())
        .or_else(|| header_value(headers, "X-Access-Code").filter(|value| !value.is_empty()))
        .or_else(|| query_parameter(uri, "code"));
    supplied
        .as_deref()
        .is_some_and(|supplied| fixed_time_equals(supplied, expected))
}

fn fixed_time_equals(supplied: &str, expected: &str) -> bool {
    if supplied.is_empty() || expected.is_empty() {
        return false;
    }
    let left = supplied.as_bytes();
    let right = expected.as_bytes();
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for index in 0..left.len() {
        difference |= left[index] ^ right[index];
    }
    difference == 0
}

enum PreparedResource {
    Ready {
        path: PathBuf,
        content_type: &'static str,
        encoding: Option<&'static str>,
    },
    RootMissing,
    Denied,
    NotFound,
}

async fn serve_resource_file(
    state: &Arc<ServerState>,
    relative_path: &str,
    headers: &HeaderMap,
    head_only: bool,
) -> (Response, i64) {
    if relative_path.trim().is_empty() {
        return text_response(StatusCode::NOT_FOUND, "not found", head_only);
    }
    let raw_segments: Vec<&str> = relative_path
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    if raw_segments.is_empty() {
        return text_response(StatusCode::NOT_FOUND, "not found", head_only);
    }
    let mut safe_segments = Vec::with_capacity(raw_segments.len());
    for raw in raw_segments {
        let segment = urldecode(raw).trim().to_string();
        if segment.is_empty() {
            continue;
        }
        if segment == ".." || segment == "." {
            return text_response(
                StatusCode::BAD_REQUEST,
                "bad request: parent traversal denied",
                head_only,
            );
        }
        if segment.chars().any(invalid_segment_char) {
            return text_response(
                StatusCode::BAD_REQUEST,
                "bad request: illegal path segment",
                head_only,
            );
        }
        safe_segments.push(segment);
    }
    if safe_segments.is_empty() {
        return text_response(StatusCode::NOT_FOUND, "not found", head_only);
    }
    let range_header = header_joined(headers, RANGE.as_str());
    let accept_encoding = header_joined(headers, ACCEPT_ENCODING.as_str());
    let root = state.config.resource_root_full_path.clone();
    let blocking_range = range_header.clone();
    // 路径归属/符号链接规范化、metadata、预压缩旁文件探测都是阻塞文件系统调用，
    // 放进 spawn_blocking，避免占用 Tokio 异步工作线程。
    let prepared = tokio::task::spawn_blocking(move || -> PreparedResource {
        if root.as_os_str().is_empty() {
            return PreparedResource::RootMissing;
        }
        let Some(full_path) = join_inside_root(&root, &safe_segments) else {
            return PreparedResource::Denied;
        };
        match fs::metadata(&full_path) {
            Ok(metadata) if metadata.is_file() => {}
            _ => return PreparedResource::NotFound,
        }
        let gzip_path =
            try_get_precompressed_path(&full_path, &blocking_range, &accept_encoding);
        match gzip_path {
            Some(path) => PreparedResource::Ready {
                path,
                content_type: JSON_CONTENT_TYPE,
                encoding: Some("gzip"),
            },
            None => PreparedResource::Ready {
                path: full_path,
                content_type: BINARY_CONTENT_TYPE,
                encoding: None,
            },
        }
    })
    .await;
    let prepared = match prepared {
        Ok(prepared) => prepared,
        Err(error) => {
            state
                .logger
                .error(format!("资源文件定位任务异常退出：{error}"));
            return text_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "request error",
                head_only,
            );
        }
    };
    let (path, content_type, encoding) = match prepared {
        PreparedResource::Ready {
            path,
            content_type,
            encoding,
        } => (path, content_type, encoding),
        PreparedResource::RootMissing => {
            return text_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "resource root not configured",
                head_only,
            )
        }
        PreparedResource::Denied => {
            return text_response(
                StatusCode::BAD_REQUEST,
                "bad request: parent traversal denied",
                head_only,
            )
        }
        PreparedResource::NotFound => {
            return text_response(StatusCode::NOT_FOUND, "not found", head_only)
        }
    };
    match serve_file_body(&path, content_type, encoding, &range_header, head_only).await {
        Ok(result) => result,
        Err(error) => {
            state
                .logger
                .error(format!("下发文件失败：{} 原因：{}", path.display(), error));
            text_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "request error",
                head_only,
            )
        }
    }
}

fn join_inside_root(root: &Path, segments: &[String]) -> Option<PathBuf> {
    let relative = segments.join(std::path::MAIN_SEPARATOR_STR);
    let candidate = root.join(relative);
    if !candidate.starts_with(root) {
        return None;
    }
    // Resolve symlinks when the target exists: a link inside the resource root
    // must not expose files outside it.
    if candidate.exists() {
        let canonical_root = fs::canonicalize(root).ok()?;
        let canonical_candidate = fs::canonicalize(&candidate).ok()?;
        if !canonical_candidate.starts_with(&canonical_root) {
            return None;
        }
    }
    Some(candidate)
}

fn try_get_precompressed_path(
    full_path: &Path,
    range_header: &str,
    accept_encoding: &str,
) -> Option<PathBuf> {
    let file_name = full_path.file_name()?.to_string_lossy();
    if !file_name.to_lowercase().ends_with(".json") {
        return None;
    }
    if !range_header.trim().is_empty() {
        return None;
    }
    if accept_encoding.trim().is_empty() || !accept_encoding_contains(accept_encoding, "gzip") {
        return None;
    }
    let gzip_path = PathBuf::from(format!("{}.gz", full_path.display()));
    let gzip_info = fs::metadata(&gzip_path)
        .ok()
        .filter(|metadata| metadata.is_file())?;
    let source_info = fs::metadata(full_path).ok()?;
    let gzip_modified = gzip_info.modified().ok()?;
    let source_modified = source_info.modified().ok()?;
    if gzip_modified < source_modified {
        return None;
    }
    Some(gzip_path)
}

fn accept_encoding_contains(header_value: &str, token: &str) -> bool {
    for part in header_value
        .split(',')
        .filter(|part| !part.trim().is_empty())
    {
        let mut value = part.trim();
        let mut quality = 1.0f64;
        if let Some(semicolon) = value.find(';') {
            let parameter = value[semicolon + 1..].trim();
            if parameter.to_ascii_lowercase().starts_with("q=") {
                quality = parameter[2..].trim().parse::<f64>().unwrap_or(0.0);
            }
            value = value[..semicolon].trim();
        }
        if quality > 0.0 && value.eq_ignore_ascii_case(token) {
            return true;
        }
    }
    false
}

async fn serve_file_body(
    full_path: &Path,
    content_type: &'static str,
    content_encoding: Option<&'static str>,
    range_header: &str,
    head_only: bool,
) -> Result<(Response, i64), io::Error> {
    let file = tokio::fs::File::open(full_path).await?;
    let total_length = file.metadata().await?.len();

    let mut response_headers = HeaderMap::new();
    match content_encoding {
        Some(encoding) => {
            response_headers.insert(CONTENT_ENCODING, HeaderValue::from_static(encoding));
            response_headers.insert(VARY, HeaderValue::from_static("Accept-Encoding"));
        }
        None => {
            response_headers.insert(ACCEPT_RANGES, HeaderValue::from_static("bytes"));
        }
    }

    if !range_header.trim().is_empty() {
        match parse_single_byte_range(range_header, total_length) {
            Some((start, end)) => {
                let range_length = end - start + 1;
                response_headers.insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
                response_headers.insert(
                    CONTENT_LENGTH,
                    HeaderValue::from_str(&range_length.to_string()).expect("range length"),
                );
                response_headers.insert(
                    CONTENT_RANGE,
                    HeaderValue::from_str(&format!("bytes {start}-{end}/{total_length}"))
                        .expect("content range"),
                );
                if head_only {
                    let mut response = Response::new(Body::empty());
                    *response.status_mut() = StatusCode::PARTIAL_CONTENT;
                    *response.headers_mut() = response_headers;
                    return Ok((response, 0));
                }
                let mut file = file;
                file.seek(std::io::SeekFrom::Start(start)).await?;
                let limited = file.take(range_length);
                let body = Body::from_stream(ReaderStream::new(limited));
                let mut response = Response::new(body);
                *response.status_mut() = StatusCode::PARTIAL_CONTENT;
                *response.headers_mut() = response_headers;
                return Ok((response, range_length as i64));
            }
            None => {
                response_headers.insert(CONTENT_TYPE, HeaderValue::from_static(TEXT_CONTENT_TYPE));
                response_headers.insert(CONTENT_LENGTH, HeaderValue::from_static("0"));
                response_headers.insert(
                    CONTENT_RANGE,
                    HeaderValue::from_str(&format!("bytes */{total_length}"))
                        .expect("unsatisfiable content range"),
                );
                let mut response = Response::new(Body::empty());
                *response.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
                *response.headers_mut() = response_headers;
                return Ok((response, 0));
            }
        }
    }

    response_headers.insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
    response_headers.insert(
        CONTENT_LENGTH,
        HeaderValue::from_str(&total_length.to_string()).expect("file content length"),
    );
    if head_only {
        let mut response = Response::new(Body::empty());
        *response.status_mut() = StatusCode::OK;
        *response.headers_mut() = response_headers;
        return Ok((response, 0));
    }
    let limited = file.take(total_length);
    let body = Body::from_stream(ReaderStream::new(limited));
    let mut response = Response::new(body);
    *response.status_mut() = StatusCode::OK;
    *response.headers_mut() = response_headers;
    Ok((response, total_length as i64))
}

/// Parse `bytes=a-b`, `bytes=a-` or `bytes=-n`. Any invalid/multi-range header
/// returns `None`, which the caller maps to 416.
fn parse_single_byte_range(range_header: &str, total_length: u64) -> Option<(u64, u64)> {
    if range_header.trim().is_empty() || total_length == 0 {
        return None;
    }
    let header = range_header.trim();
    let rest = strip_prefix_ci(header, "bytes=")?;
    let spec = rest.trim();
    if spec.is_empty() || spec.contains(',') {
        return None;
    }
    let (start_part, end_part) = spec.split_once('-')?;
    let start_part = start_part.trim();
    let end_part = end_part.trim();
    if start_part.is_empty() {
        let suffix_length = end_part.parse::<u64>().ok()?;
        if suffix_length == 0 {
            return None;
        }
        let suffix_length = suffix_length.min(total_length);
        return Some((total_length - suffix_length, total_length - 1));
    }
    let start = start_part.parse::<u64>().ok()?;
    if start >= total_length {
        return None;
    }
    if end_part.is_empty() {
        return Some((start, total_length - 1));
    }
    let end = end_part.parse::<u64>().ok()?;
    if end < start {
        return None;
    }
    Some((start, end.min(total_length - 1)))
}

enum LibraryPathStatus {
    Ok(PathBuf),
    BadRequest,
    NotFound,
}

fn resolve_library_file(root: &Path, raw_segments: &[&str]) -> LibraryPathStatus {
    if raw_segments.is_empty() {
        return LibraryPathStatus::NotFound;
    }
    let mut segments = Vec::with_capacity(raw_segments.len());
    for raw in raw_segments {
        let segment = urldecode(raw).trim().to_string();
        if segment.is_empty() {
            continue;
        }
        if segment == ".." || segment == "." {
            return LibraryPathStatus::BadRequest;
        }
        if segment.chars().any(invalid_segment_char) {
            return LibraryPathStatus::BadRequest;
        }
        segments.push(segment);
    }
    if segments.is_empty() {
        return LibraryPathStatus::NotFound;
    }
    if let Some(path) = try_resolve_library_candidate(root, &segments) {
        return LibraryPathStatus::Ok(path);
    }
    if segments.len() > 1 {
        let mut expanded = Vec::with_capacity(segments.len() + 2);
        for segment in &segments[..segments.len() - 1] {
            for part in segment.split('_').filter(|part| !part.is_empty()) {
                expanded.push(part.to_string());
            }
        }
        expanded.push(segments[segments.len() - 1].clone());
        if let Some(path) = try_resolve_library_candidate(root, &expanded) {
            return LibraryPathStatus::Ok(path);
        }
    }
    LibraryPathStatus::NotFound
}

fn try_resolve_library_candidate(root: &Path, segments: &[String]) -> Option<PathBuf> {
    if root.as_os_str().is_empty() {
        return None;
    }
    let candidate = join_inside_root(root, segments)?;
    if candidate.is_file() {
        Some(candidate)
    } else {
        None
    }
}

fn library_segments(relative_part: &str) -> Vec<&str> {
    relative_part
        .split('/')
        .filter(|part| !part.is_empty())
        .collect()
}

async fn serve_library_header(
    state: &Arc<ServerState>,
    relative_part: &str,
    head_only: bool,
) -> (Response, i64) {
    let root = state.config.resource_root_full_path.clone();
    let relative = relative_part.to_string();
    let library = Arc::clone(&state.library);
    // LibraryReader 使用同步 std::fs 读取/缓存头部；放到阻塞线程池，避免卡住 Tokio worker。
    let result = tokio::task::spawn_blocking(
        move || -> Result<Option<Vec<u8>>, LibraryPathStatus> {
            let raw_segments = library_segments(&relative);
            if raw_segments.is_empty() {
                return Ok(None);
            }
            let full_path = match resolve_library_file(&root, &raw_segments) {
                LibraryPathStatus::Ok(path) => path,
                LibraryPathStatus::BadRequest => return Err(LibraryPathStatus::BadRequest),
                LibraryPathStatus::NotFound => return Ok(None),
            };
            Ok(library.header_payload(&full_path))
        },
    )
    .await;
    match result {
        Ok(Ok(Some(payload))) => binary_response(StatusCode::OK, payload, head_only),
        Ok(Ok(None)) => text_response(StatusCode::NOT_FOUND, "not found", head_only),
        Ok(Err(LibraryPathStatus::BadRequest)) => text_response(
            StatusCode::BAD_REQUEST,
            "bad request: illegal path segment",
            head_only,
        ),
        Ok(Err(LibraryPathStatus::NotFound)) => {
            text_response(StatusCode::NOT_FOUND, "not found", head_only)
        }
        Ok(Err(LibraryPathStatus::Ok(_))) => {
            text_response(StatusCode::NOT_FOUND, "not found", head_only)
        }
        Err(error) => {
            state
                .logger
                .error(format!("库头部读取任务异常退出：{error}"));
            text_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "request error",
                head_only,
            )
        }
    }
}

async fn serve_library_image(
    state: &Arc<ServerState>,
    relative_part: &str,
    head_only: bool,
) -> (Response, i64) {
    let raw_segments: Vec<String> = library_segments(relative_part)
        .into_iter()
        .map(str::to_string)
        .collect();
    if raw_segments.len() < 2 {
        return text_response(StatusCode::NOT_FOUND, "not found", head_only);
    }
    let index_text = urldecode(&raw_segments[raw_segments.len() - 1]);
    let frame_index = match index_text.trim().parse::<i32>() {
        Ok(index) if index >= 0 => index,
        _ => return text_response(StatusCode::NOT_FOUND, "not found", head_only),
    };
    let root = state.config.resource_root_full_path.clone();
    let library = Arc::clone(&state.library);
    let result = tokio::task::spawn_blocking(
        move || -> Result<Option<Vec<u8>>, LibraryPathStatus> {
            let library_segments = &raw_segments[..raw_segments.len() - 1];
            let refs: Vec<&str> = library_segments.iter().map(String::as_str).collect();
            let full_path = match resolve_library_file(&root, &refs) {
                LibraryPathStatus::Ok(path) => path,
                LibraryPathStatus::BadRequest => return Err(LibraryPathStatus::BadRequest),
                LibraryPathStatus::NotFound => return Ok(None),
            };
            Ok(library.image_payload(&full_path, frame_index))
        },
    )
    .await;
    match result {
        Ok(Ok(Some(payload))) => binary_response(StatusCode::OK, payload, head_only),
        Ok(Ok(None)) => text_response(StatusCode::NOT_FOUND, "not found", head_only),
        Ok(Err(LibraryPathStatus::BadRequest)) => text_response(
            StatusCode::BAD_REQUEST,
            "bad request: illegal path segment",
            head_only,
        ),
        Ok(Err(LibraryPathStatus::NotFound)) => {
            text_response(StatusCode::NOT_FOUND, "not found", head_only)
        }
        Ok(Err(LibraryPathStatus::Ok(_))) => {
            text_response(StatusCode::NOT_FOUND, "not found", head_only)
        }
        Err(error) => {
            state
                .logger
                .error(format!("库图块读取任务异常退出：{error}"));
            text_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "request error",
                head_only,
            )
        }
    }
}

async fn serve_library_images(
    state: &Arc<ServerState>,
    relative_part: &str,
    raw_url: &str,
    headers: &HeaderMap,
    body: Body,
) -> (Response, i64) {
    if library_segments(relative_part).is_empty() {
        return text_response(StatusCode::NOT_FOUND, "not found", false);
    }

    let declared = header_value(headers, CONTENT_LENGTH.as_str())
        .and_then(|value| value.trim().parse::<u64>().ok());
    if declared.is_some_and(|length| length > MAX_BATCH_BODY_BYTES as u64) {
        return text_response(
            StatusCode::BAD_REQUEST,
            &format!(
                "bad request: unreadable body (max {} bytes)",
                MAX_BATCH_BODY_BYTES
            ),
            false,
        );
    }
    let body_bytes = match to_bytes(body, MAX_BATCH_BODY_BYTES).await {
        Ok(bytes) if !bytes.is_empty() => bytes,
        _ => {
            return text_response(
                StatusCode::BAD_REQUEST,
                &format!(
                    "bad request: unreadable body (max {} bytes)",
                    MAX_BATCH_BODY_BYTES
                ),
                false,
            )
        }
    };
    let frames = match parse_frame_list(&body_bytes) {
        Ok(frames) => frames,
        Err(error) => {
            return text_response(
                StatusCode::BAD_REQUEST,
                &format!("bad request: {error}"),
                false,
            )
        }
    };
    let max_frames = if state.config.max_batch_frames > 0 {
        state.config.max_batch_frames
    } else {
        DEFAULT_MAX_BATCH_FRAMES
    };
    if frames.len() > max_frames as usize {
        state.logger.warn(format!(
            "批量帧请求超过上限（{} > MaxBatchFrames={}）：{}",
            frames.len(),
            max_frames,
            raw_url
        ));
        return text_response(
            StatusCode::BAD_REQUEST,
            &format!("bad request: too many frames (max={max_frames})"),
            false,
        );
    }
    let root = state.config.resource_root_full_path.clone();
    let relative = relative_part.to_string();
    let library = Arc::clone(&state.library);
    // 批量帧读取可能逐帧 seek/read，同步 std::fs 调用放到阻塞线程池执行。
    let result = tokio::task::spawn_blocking(
        move || -> Result<Option<Vec<u8>>, LibraryPathStatus> {
            let raw_segments = library_segments(&relative);
            let full_path = match resolve_library_file(&root, &raw_segments) {
                LibraryPathStatus::Ok(path) => path,
                LibraryPathStatus::BadRequest => return Err(LibraryPathStatus::BadRequest),
                LibraryPathStatus::NotFound => return Ok(None),
            };
            Ok(library.images_batch_payload(&full_path, &frames))
        },
    )
    .await;
    match result {
        Ok(Ok(Some(payload))) => binary_response(StatusCode::OK, payload, false),
        Ok(Ok(None)) => text_response(StatusCode::NOT_FOUND, "not found", false),
        Ok(Err(LibraryPathStatus::BadRequest)) => text_response(
            StatusCode::BAD_REQUEST,
            "bad request: illegal path segment",
            false,
        ),
        Ok(Err(LibraryPathStatus::NotFound)) => {
            text_response(StatusCode::NOT_FOUND, "not found", false)
        }
        Ok(Err(LibraryPathStatus::Ok(_))) => {
            text_response(StatusCode::NOT_FOUND, "not found", false)
        }
        Err(error) => {
            state
                .logger
                .error(format!("批量帧读取任务异常退出：{error}"));
            text_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "request error",
                false,
            )
        }
    }
}

fn is_json_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r' | b'\n')
}

/// Hand-written JSON integer-array parser with the same acceptance rules as the
/// original gateway (including leading '+' and trailing comma, skipping
/// negative/out-of-range frames per entry).
fn parse_frame_list(body: &[u8]) -> Result<Vec<i32>, &'static str> {
    let mut frames = Vec::new();
    let length = body.len();
    let mut index = 0usize;
    while index < length && is_json_space(body[index]) {
        index += 1;
    }
    if index >= length || body[index] != b'[' {
        return Err("body is not a JSON array");
    }
    index += 1;

    loop {
        while index < length && is_json_space(body[index]) {
            index += 1;
        }
        if index >= length {
            return Err("unterminated JSON array");
        }
        if body[index] == b']' {
            index += 1;
            break;
        }
        let negative;
        if body[index] == b'-' {
            negative = true;
            index += 1;
        } else {
            negative = false;
            if body[index] == b'+' {
                index += 1;
            }
        }
        let mut value: i64 = 0;
        let mut digits = 0usize;
        while index < length && body[index].is_ascii_digit() {
            value = value * 10 + (body[index] - b'0') as i64;
            if value > i32::MAX as i64 {
                return Err("frame index out of range");
            }
            index += 1;
            digits += 1;
        }
        if digits == 0 {
            return Err("frame index is not an integer");
        }
        frames.push(if negative {
            -(value as i32)
        } else {
            value as i32
        });
        while index < length && is_json_space(body[index]) {
            index += 1;
        }
        if index < length && body[index] == b',' {
            index += 1;
            continue;
        }
        if index < length && body[index] == b']' {
            index += 1;
            break;
        }
        return Err("malformed JSON array");
    }

    while index < length && is_json_space(body[index]) {
        index += 1;
    }
    if index != length {
        return Err("trailing data after JSON array");
    }
    Ok(frames)
}

fn redact_sensitive_query(raw_url: &str) -> String {
    let Some(query_start) = raw_url.find('?') else {
        return raw_url.to_string();
    };
    let head = &raw_url[..query_start];
    let query = &raw_url[query_start + 1..];
    let mut redacted = false;
    let parts: Vec<String> = query
        .split('&')
        .map(|part| {
            let name = part.split('=').next().unwrap_or(part);
            if name.eq_ignore_ascii_case("code") || name.eq_ignore_ascii_case("token") {
                redacted = true;
                format!("{name}=***")
            } else {
                part.to_string()
            }
        })
        .collect();
    if redacted {
        format!("{head}?{}", parts.join("&"))
    } else {
        raw_url.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_list_parser_matches_original_quirks() {
        assert_eq!(parse_frame_list(b"[]"), Ok(vec![]));
        assert_eq!(parse_frame_list(b" [ 1, -2, +3 ] "), Ok(vec![1, -2, 3]));
        assert_eq!(parse_frame_list(b"[1,]"), Ok(vec![1]));
        assert_eq!(
            parse_frame_list(b"[-1, 2147483647]"),
            Ok(vec![-1, i32::MAX])
        );
        assert_eq!(
            parse_frame_list(b"[2147483648]"),
            Err("frame index out of range")
        );
        assert_eq!(
            parse_frame_list(b"[-2147483648]"),
            Err("frame index out of range")
        );
        assert_eq!(parse_frame_list(b"{}"), Err("body is not a JSON array"));
        assert_eq!(parse_frame_list(b"["), Err("unterminated JSON array"));
        assert_eq!(parse_frame_list(b"[1"), Err("malformed JSON array"));
        assert_eq!(parse_frame_list(b"[1,"), Err("unterminated JSON array"));
        assert_eq!(parse_frame_list(b"[1.0]"), Err("malformed JSON array"));
        assert_eq!(
            parse_frame_list(b"[\"1\"]"),
            Err("frame index is not an integer")
        );
        assert_eq!(
            parse_frame_list(b"[,]"),
            Err("frame index is not an integer")
        );
        assert_eq!(
            parse_frame_list(b"[1] trailing"),
            Err("trailing data after JSON array")
        );
        assert_eq!(parse_frame_list(b"[1 2]"), Err("malformed JSON array"));
    }

    #[test]
    fn range_parser_matches_original_rules() {
        assert_eq!(parse_single_byte_range("bytes=0-99", 1000), Some((0, 99)));
        assert_eq!(
            parse_single_byte_range("bytes=100-", 1000),
            Some((100, 999))
        );
        assert_eq!(
            parse_single_byte_range("bytes=-100", 1000),
            Some((900, 999))
        );
        assert_eq!(parse_single_byte_range("bytes=-5000", 1000), Some((0, 999)));
        assert_eq!(
            parse_single_byte_range("bytes=500-5000", 1000),
            Some((500, 999))
        );
        assert_eq!(parse_single_byte_range("bytes=99-100", 100), Some((99, 99)));
        assert_eq!(parse_single_byte_range("bytes=100-100", 100), None);
        assert_eq!(parse_single_byte_range("bytes=5-4", 100), None);
        assert_eq!(parse_single_byte_range("bytes=0-1,2-3", 100), None);
        assert_eq!(parse_single_byte_range("items=0-1", 100), None);
        assert_eq!(parse_single_byte_range("bytes=-0", 100), None);
        assert_eq!(parse_single_byte_range("bytes=0-", 0), None);
        assert_eq!(parse_single_byte_range(" BYTES=0-0 ", 1), Some((0, 0)));
    }

    #[test]
    fn accept_encoding_respects_q_values() {
        assert!(accept_encoding_contains("gzip, deflate", "gzip"));
        assert!(accept_encoding_contains("br;q=0.8, GZIP ; q=0.2", "gzip"));
        assert!(!accept_encoding_contains("gzip;q=0", "gzip"));
        assert!(!accept_encoding_contains("gzip;q=0.0, deflate", "gzip"));
        assert!(!accept_encoding_contains("gzip;q=abc", "gzip"));
        assert!(!accept_encoding_contains("*", "gzip"));
    }

    #[test]
    fn redacts_access_code_and_token_query_values() {
        assert_eq!(
            redact_sensitive_query("/api/file/A?Code=secret&x=1&token=t"),
            "/api/file/A?Code=***&x=1&token=***"
        );
        assert_eq!(redact_sensitive_query("/api/health"), "/api/health");
    }

    #[test]
    fn traversal_detection_handles_encoded_and_backslash_forms() {
        assert!(contains_parent_traversal("/api/file/../../x"));
        assert!(contains_parent_traversal("/api/file/%2e%2e/x"));
        assert!(contains_parent_traversal("/api/file/..%5c..%5cx"));
        assert!(!contains_parent_traversal("/api/file/a..b/x"));
        assert!(!contains_parent_traversal("/api/file/x?value=.."));
    }
}
