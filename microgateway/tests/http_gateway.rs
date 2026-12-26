use flate2::write::GzEncoder;
use flate2::Compression;
use rustcrystal_microgateway::config::{GatewayConfig, DEFAULT_MAX_BATCH_FRAMES};
use rustcrystal_microgateway::library::system_time_to_dotnet_ticks;
use rustcrystal_microgateway::runtime::GatewayRuntime;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant, SystemTime};
use tempfile::TempDir;

struct RawResponse {
    status: u16,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

impl RawResponse {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

struct TestServer {
    runtime: GatewayRuntime,
    base: PathBuf,
    root: PathBuf,
    port: u16,
    _dir: TempDir,
}

impl TestServer {
    fn addr(&self) -> SocketAddr {
        format!("127.0.0.1:{}", self.port).parse().unwrap()
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{}", self.port, path)
    }

    fn raw(&self, request: &str) -> RawResponse {
        raw_request(self.port, request)
    }

    fn get(&self, path: &str, headers: &[(&str, &str)]) -> RawResponse {
        let mut request =
            format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n");
        for (name, value) in headers {
            request.push_str(&format!("{name}: {value}\r\n"));
        }
        request.push_str("\r\n");
        self.raw(&request)
    }

    fn head(&self, path: &str, headers: &[(&str, &str)]) -> RawResponse {
        let mut request =
            format!("HEAD {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n");
        for (name, value) in headers {
            request.push_str(&format!("{name}: {value}\r\n"));
        }
        request.push_str("\r\n");
        self.raw(&request)
    }

    fn post(&self, path: &str, content_type: &str, body: &[u8]) -> RawResponse {
        let mut request = format!(
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        request.extend_from_slice(body);
        let mut stream = TcpStream::connect(self.addr()).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(15)))
            .unwrap();
        stream.write_all(&request).unwrap();
        stream.flush().unwrap();
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).unwrap();
        parse_raw_response(&raw)
    }

    fn log_text(&self) -> String {
        let logs = self.base.join("Logs");
        let mut text = String::new();
        if let Ok(entries) = fs::read_dir(&logs) {
            for entry in entries.flatten() {
                if let Ok(content) = fs::read_to_string(entry.path()) {
                    text.push_str(&content);
                }
            }
        }
        text
    }

    /// 日志写线程是异步的：轮询等待任意一个期望片段出现（或 3 秒超时后返回当前内容）。
    fn wait_log_text(&self, needles: &[&str]) -> String {
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        loop {
            let text = self.log_text();
            if needles.iter().any(|needle| text.contains(needle))
                || std::time::Instant::now() >= deadline
            {
                return text;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

fn raw_request(port: u16, request: &str) -> RawResponse {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(15)))
        .unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    stream.flush().unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).unwrap();
    parse_raw_response(&raw)
}

fn parse_raw_response(raw: &[u8]) -> RawResponse {
    let split = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .unwrap_or_else(|| {
            panic!(
                "no header terminator in response: {:?}",
                String::from_utf8_lossy(raw)
            )
        });
    let head = String::from_utf8_lossy(&raw[..split]);
    let mut lines = head.split("\r\n");
    let status_line = lines.next().expect("status line");
    let status = status_line
        .split_whitespace()
        .nth(1)
        .expect("status code")
        .parse::<u16>()
        .unwrap();
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            let key = name.trim().to_ascii_lowercase();
            headers
                .entry(key)
                .and_modify(|existing: &mut String| {
                    existing.push_str(", ");
                    existing.push_str(value.trim());
                })
                .or_insert_with(|| value.trim().to_string());
        }
    }
    RawResponse {
        status,
        headers,
        body: raw[split + 4..].to_vec(),
    }
}

fn start_server(extra: &[&str], fixture: impl FnOnce(&Path)) -> TestServer {
    start_server_with_path("", extra, fixture)
}

fn start_server_with_path(
    url_path: &str,
    extra: &[&str],
    fixture: impl FnOnce(&Path),
) -> TestServer {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().to_path_buf();
    let root = base.join("root");
    fs::create_dir_all(&root).unwrap();
    fixture(&root);
    let port = free_port();
    let mut args = vec![
        "--url".to_string(),
        format!("http://127.0.0.1:{port}{url_path}"),
        "--root".to_string(),
        root.to_string_lossy().into_owned(),
    ];
    args.extend(extra.iter().map(|value| value.to_string()));
    let config = GatewayConfig::load_with_base(&base.join("test.ini"), &args, &base);
    let runtime = GatewayRuntime::new(base.join("Logs"), false, None);
    runtime.start(&config).unwrap();
    TestServer {
        runtime,
        base,
        root,
        port,
        _dir: dir,
    }
}

fn gzip(payload: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(payload).unwrap();
    encoder.finish().unwrap()
}

fn image_header(shadow: u8, data_length: i32) -> Vec<u8> {
    let mut header = Vec::new();
    for value in [10i16, 20, 1, 2, 3, 4] {
        header.extend_from_slice(&value.to_le_bytes());
    }
    header.push(shadow);
    header.extend_from_slice(&data_length.to_le_bytes());
    header
}

/// v3 library with frame 0 (plain), frame 1 (image + mask), frame 2 (empty).
fn synthetic_library() -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let data0 = b"ABCD";
    let data1 = *b"XYZ";
    let mask1 = *b"MN";
    let header_length = 12 + 3 * 4;
    let offset0 = header_length;
    let block0 = image_header(0, data0.len() as i32).len() + data0.len();
    let offset1 = offset0 + block0;
    let block1 = image_header(0x81, data1.len() as i32).len() + data1.len() + 12 + mask1.len();
    let mut file = Vec::new();
    file.extend_from_slice(&3i32.to_le_bytes());
    file.extend_from_slice(&3i32.to_le_bytes());
    file.extend_from_slice(&0i32.to_le_bytes()); // frameSeek (unused by gateway)
    file.extend_from_slice(&(offset0 as i32).to_le_bytes());
    file.extend_from_slice(&(offset1 as i32).to_le_bytes());
    file.extend_from_slice(&0i32.to_le_bytes());
    assert_eq!(file.len(), header_length);
    let mut block0_bytes = image_header(0, data0.len() as i32);
    block0_bytes.extend_from_slice(data0);
    file.extend_from_slice(&block0_bytes);
    let mut block1_bytes = image_header(0x81, data1.len() as i32);
    block1_bytes.extend_from_slice(&data1);
    for value in [30i16, 40, 5, 6] {
        block1_bytes.extend_from_slice(&value.to_le_bytes());
    }
    block1_bytes.extend_from_slice(&(mask1.len() as i32).to_le_bytes());
    block1_bytes.extend_from_slice(&mask1);
    assert_eq!(block1_bytes.len(), block1);
    file.extend_from_slice(&block1_bytes);
    (file, block0_bytes, block1_bytes)
}

#[test]
fn health_root_options_head_and_auth_headers() {
    let server = start_server(&["--code", "s3cret"], |_| {});
    let health = server.get("/api/health", &[]);
    assert_eq!(health.status, 200);
    assert_eq!(health.text(), "ok");
    assert_eq!(
        health.header("content-type"),
        Some("text/plain; charset=UTF-8")
    );
    assert_eq!(health.header("access-control-allow-origin"), Some("*"));
    assert!(health
        .header("access-control-allow-methods")
        .unwrap()
        .contains("POST"));

    let head = server.head("/api/health", &[]);
    assert_eq!(head.status, 200);
    assert_eq!(head.header("content-length"), Some("2"));
    assert!(head.body.is_empty());

    let root = server.get("/", &[]);
    assert_eq!(root.status, 200);
    assert!(root.text().contains("/api/libimages/"));

    let preflight = server.raw(
        "OPTIONS /anything HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nOrigin: http://x\r\n\r\n",
    );
    assert_eq!(preflight.status, 204);
    assert!(preflight.body.is_empty());
    assert_eq!(preflight.header("access-control-allow-origin"), Some("*"));
    assert!(preflight.header("content-length").is_none());

    // Authentication applies to /api/* except /api/health, not to the root page.
    let unauthorized = server.get("/api/file/Data/x.txt", &[]);
    assert_eq!(unauthorized.status, 401);
    assert_eq!(unauthorized.text(), "unauthorized");
    let unknown_unauthorized = server.get("/api/nope", &[]);
    assert_eq!(unknown_unauthorized.status, 401);
    let unknown_authorized = server.get("/api/nope", &[("Code", "s3cret")]);
    assert_eq!(unknown_authorized.status, 404);
    assert_eq!(unknown_authorized.text(), "not found");

    // Method check happens before authentication.
    let post_root = server.post("/", "text/plain", b"x");
    assert_eq!(post_root.status, 405);
    assert_eq!(post_root.text(), "method not allowed");
    let get_batch = server.get("/api/libimages/Data/x.Lib", &[("Code", "s3cret")]);
    assert_eq!(get_batch.status, 404);
    let post_health = server.post("/api/health", "text/plain", b"x");
    assert_eq!(post_health.status, 405);

    // All supported credential locations work; a wrong code does not.
    fs::create_dir_all(server.root.join("Data")).unwrap();
    fs::write(server.root.join("Data/x.txt"), b"ok").unwrap();
    assert_eq!(
        server
            .get("/api/file/Data/x.txt", &[("Code", "s3cret")])
            .status,
        200
    );
    assert_eq!(
        server
            .get("/api/file/Data/x.txt", &[("X-Access-Code", "s3cret")])
            .status,
        200
    );
    assert_eq!(
        server.get("/api/file/Data/x.txt?code=s3cret", &[]).status,
        200
    );
    assert_eq!(
        server.get("/api/file/Data/x.txt?code=wrong", &[]).status,
        401
    );
    assert_eq!(server.get("/api/health?code=wrong", &[]).status, 200);

    let logs = server.wait_log_text(&["code=*** -> 200", "第一个请求"]);
    // 再等待一条，确保同一批异步日志都已写出后再做反向检查。
    std::thread::sleep(Duration::from_millis(50));
    let logs = format!("{logs}{}", server.log_text());
    assert!(logs.contains("/api/file/Data/x.txt?code=*** -> 200"));
    assert!(
        !logs.contains("code=s3cret"),
        "access code leaked into logs"
    );
    assert!(logs.contains("first") || logs.contains("第一个请求"));
}

#[test]
fn file_download_range_conditional_gzip_and_traversal() {
    let server = start_server(&[], |root| {
        fs::create_dir_all(root.join("Data")).unwrap();
        fs::write(root.join("Data/hello.txt"), b"0123456789").unwrap();
        fs::write(root.join("Data/a b.txt"), b"space").unwrap();
        fs::write(root.join("Data/info.json"), b"{\"plain\":true}").unwrap();
        fs::write(root.join("Data/info.json.gz"), gzip(b"{\"plain\":true}")).unwrap();
        fs::write(root.join("Data/stale.json"), b"{\"fresh\":1}").unwrap();
        fs::write(root.join("Data/stale.json.gz"), gzip(b"{\"fresh\":1}")).unwrap();
        let stale_gz = File::options()
            .write(true)
            .open(root.join("Data/stale.json.gz"))
            .unwrap();
        stale_gz
            .set_modified(SystemTime::now() - Duration::from_secs(30))
            .unwrap();
        fs::write(root.parent().unwrap().join("secret.txt"), b"top-secret").unwrap();
    });

    let full = server.get("/api/file/Data/hello.txt", &[]);
    assert_eq!(full.status, 200);
    assert_eq!(full.body, b"0123456789");
    assert_eq!(
        full.header("content-type"),
        Some("application/octet-stream")
    );
    assert_eq!(full.header("accept-ranges"), Some("bytes"));
    assert_eq!(full.header("content-length"), Some("10"));

    let head = server.head("/api/file/Data/hello.txt", &[]);
    assert_eq!(head.status, 200);
    assert_eq!(head.header("content-length"), Some("10"));
    assert!(head.body.is_empty());

    let range = server.get("/api/file/Data/hello.txt", &[("Range", "bytes=2-5")]);
    assert_eq!(range.status, 206);
    assert_eq!(range.body, b"2345");
    assert_eq!(range.header("content-range"), Some("bytes 2-5/10"));
    assert_eq!(range.header("content-length"), Some("4"));
    let open_end = server.get("/api/file/Data/hello.txt", &[("Range", "bytes=5-")]);
    assert_eq!(open_end.status, 206);
    assert_eq!(open_end.body, b"56789");
    let suffix = server.get("/api/file/Data/hello.txt", &[("Range", "bytes=-3")]);
    assert_eq!(suffix.status, 206);
    assert_eq!(suffix.body, b"789");
    let clamped = server.get("/api/file/Data/hello.txt", &[("Range", "bytes=7-999")]);
    assert_eq!(clamped.status, 206);
    assert_eq!(clamped.body, b"789");
    assert_eq!(clamped.header("content-range"), Some("bytes 7-9/10"));

    for bad_range in [
        "bytes=20-",
        "bytes=5-4",
        "bytes=0-1,2-3",
        "items=0-1",
        "bytes=-0",
    ] {
        let response = server.get("/api/file/Data/hello.txt", &[("Range", bad_range)]);
        assert_eq!(response.status, 416, "range {bad_range}");
        assert_eq!(response.header("content-range"), Some("bytes */10"));
        assert_eq!(response.header("content-length"), Some("0"));
        assert!(response.body.is_empty());
    }
    let head_range = server.head("/api/file/Data/hello.txt", &[("Range", "bytes=0-1")]);
    assert_eq!(head_range.status, 206);
    assert_eq!(head_range.header("content-length"), Some("2"));
    assert!(head_range.body.is_empty());

    // Encoded segments and '+' -> space follow WebUtility.UrlDecode.
    assert_eq!(
        server.get("/api/file/Data/hello%2Etxt", &[]).body,
        b"0123456789"
    );
    assert_eq!(server.get("/api/file/Data/a+b.txt", &[]).body, b"space");
    assert_eq!(server.get("/api/file/Data/hello.txt/", &[]).status, 200);

    // Precompressed JSON is only used when gzip is accepted, no Range is present,
    // and the .gz is not older than the plain JSON.
    let gz = server.get("/api/file/Data/info.json", &[("Accept-Encoding", "gzip")]);
    assert_eq!(gz.status, 200);
    assert_eq!(gz.header("content-encoding"), Some("gzip"));
    assert_eq!(gz.header("vary"), Some("Accept-Encoding"));
    assert_eq!(
        gz.header("content-type"),
        Some("application/json; charset=UTF-8")
    );
    assert_eq!(gz.body, gzip(b"{\"plain\":true}"));
    assert!(gz.header("accept-ranges").is_none());
    let plain = server.get("/api/file/Data/info.json", &[]);
    assert_eq!(plain.status, 200);
    assert_eq!(plain.body, b"{\"plain\":true}");
    assert_eq!(
        plain.header("content-type"),
        Some("application/octet-stream")
    );
    assert!(plain.header("content-encoding").is_none());
    for encoding in ["gzip;q=0", "deflate", "*", "gzip;q=abc"] {
        let response = server.get("/api/file/Data/info.json", &[("Accept-Encoding", encoding)]);
        assert_eq!(response.status, 200);
        assert!(response.header("content-encoding").is_none(), "{encoding}");
        assert_eq!(response.body, b"{\"plain\":true}");
    }
    let range_gzip = server.get(
        "/api/file/Data/info.json",
        &[("Accept-Encoding", "gzip"), ("Range", "bytes=0-3")],
    );
    assert_eq!(range_gzip.status, 206);
    assert!(range_gzip.header("content-encoding").is_none());
    assert_eq!(range_gzip.body, b"{\"pl");
    let stale = server.get("/api/file/Data/stale.json", &[("Accept-Encoding", "gzip")]);
    assert_eq!(stale.status, 200);
    assert!(stale.header("content-encoding").is_none());
    assert_eq!(stale.body, b"{\"fresh\":1}");

    // Traversal, illegal segments, directories and missing files.
    let traversal_requests = [
        "GET /api/file/../secret.txt HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
        "GET /api/file/%2e%2e/secret.txt HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
        "GET /api/file/..%5csecret.txt HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
        "GET /api/file/Data/../hello.txt HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    ];
    for request in traversal_requests {
        let response = server.raw(request);
        assert_eq!(response.status, 400, "{request}");
        assert_eq!(response.text(), "bad request: parent traversal denied");
        assert!(!response.text().contains("top-secret"));
    }
    let dot = server.get("/api/file/Data/./hello.txt", &[]);
    assert_eq!(dot.status, 400);
    let encoded_slash = server.get("/api/file/Data%2fhello.txt", &[]);
    assert_eq!(encoded_slash.status, 400);
    assert_eq!(encoded_slash.text(), "bad request: illegal path segment");
    let missing = server.get("/api/file/Data/missing.txt", &[]);
    assert_eq!(missing.status, 404);
    let directory = server.get("/api/file/Data", &[]);
    assert_eq!(directory.status, 404);
    let empty = server.get("/api/file/", &[]);
    assert_eq!(empty.status, 404);
    let post_file = server.post("/api/file/Data/hello.txt", "text/plain", b"x");
    assert_eq!(post_file.status, 405);
    let query_dots = server.get("/api/health?x=..", &[]);
    assert_eq!(query_dots.status, 200);
}

#[test]
fn lib_header_single_frame_batch_and_path_forms() {
    let (library, block0, block1) = synthetic_library();
    let library_for_fixture = library.clone();
    let server = start_server(&["--max-batch-frames", "6"], move |root| {
        fs::create_dir_all(root.join("Data/Map/WemadeMir2")).unwrap();
        fs::write(
            root.join("Data/Map/WemadeMir2/Objects.Lib"),
            &library_for_fixture,
        )
        .unwrap();
        fs::create_dir_all(root.join("Data/Some_Dir")).unwrap();
        fs::write(root.join("Data/Some_Dir/Real.Lib"), &library_for_fixture).unwrap();
    });
    let lib_path = server.root.join("Data/Map/WemadeMir2/Objects.Lib");
    let file_len = library.len() as i64;
    let mtime = fs::metadata(&lib_path).unwrap().modified().unwrap();
    let fingerprint = system_time_to_dotnet_ticks(mtime);

    let header = server.get("/api/libheader/Data/Map/WemadeMir2/Objects.Lib", &[]);
    assert_eq!(header.status, 200);
    assert_eq!(
        header.header("content-type"),
        Some("application/octet-stream")
    );
    assert_eq!(
        i64::from_le_bytes(header.body[0..8].try_into().unwrap()),
        file_len
    );
    assert_eq!(
        i32::from_le_bytes(header.body[8..12].try_into().unwrap()),
        24
    );
    assert_eq!(&header.body[12..36], &library[..24]);
    assert_eq!(
        i64::from_le_bytes(header.body[36..44].try_into().unwrap()),
        fingerprint
    );
    assert_eq!(header.body.len(), 44);

    // Lom style underscore-encoded directory and a literal directory containing '_'.
    let underscore = server.get("/api/libheader/Data_Map_WemadeMir2/Objects.Lib", &[]);
    assert_eq!(underscore.status, 200);
    assert_eq!(underscore.body, header.body);
    let literal_underscore = server.get("/api/libheader/Data/Some_Dir/Real.Lib", &[]);
    assert_eq!(literal_underscore.status, 200);
    assert_eq!(&literal_underscore.body[..36], &header.body[..36]);
    let real_mtime = fs::metadata(server.root.join("Data/Some_Dir/Real.Lib"))
        .unwrap()
        .modified()
        .unwrap();
    assert_eq!(
        i64::from_le_bytes(literal_underscore.body[36..44].try_into().unwrap()),
        system_time_to_dotnet_ticks(real_mtime)
    );
    let head = server.head("/api/libheader/Data/Map/WemadeMir2/Objects.Lib", &[]);
    assert_eq!(head.status, 200);
    assert_eq!(head.header("content-length"), Some("44"));
    assert!(head.body.is_empty());

    let image0 = server.get("/api/libimage/Data/Map/WemadeMir2/Objects.Lib/0", &[]);
    assert_eq!(image0.status, 200);
    assert_eq!(
        i32::from_le_bytes(image0.body[0..4].try_into().unwrap()),
        24
    );
    assert_eq!(
        i32::from_le_bytes(image0.body[4..8].try_into().unwrap()) as usize,
        block0.len()
    );
    assert_eq!(&image0.body[8..], block0.as_slice());
    let image1 = server.get("/api/libimage/Data_Map_WemadeMir2/Objects.Lib/1", &[]);
    assert_eq!(image1.status, 200);
    assert_eq!(&image1.body[8..], block1.as_slice());
    let image_head = server.head("/api/libimage/Data/Map/WemadeMir2/Objects.Lib/0", &[]);
    assert_eq!(image_head.status, 200);
    let expected_image_head_length = (8 + block0.len()).to_string();
    assert_eq!(
        image_head.header("content-length"),
        Some(expected_image_head_length.as_str())
    );
    assert!(image_head.body.is_empty());

    for bad in [
        "/api/libimage/Data/Map/WemadeMir2/Objects.Lib/2",
        "/api/libimage/Data/Map/WemadeMir2/Objects.Lib/3",
        "/api/libimage/Data/Map/WemadeMir2/Objects.Lib/-1",
        "/api/libimage/Data/Map/WemadeMir2/Objects.Lib/nope",
        "/api/libimage/Data/Map/WemadeMir2/Objects.Lib",
        "/api/libimage/Data/NoSuch.Lib/0",
        "/api/libheader/Data/NoSuch.Lib",
        "/api/libheader/",
    ] {
        let response = server.get(bad, &[]);
        assert_eq!(response.status, 404, "{bad}");
        assert_eq!(response.text(), "not found");
    }
    for bad in [
        "/api/libheader/../secret.Lib",
        "/api/libheader/%2e%2e/secret.Lib",
        "/api/libheader/..%5csecret.Lib",
        "/api/libimage/Data/Map/WemadeMir2/%2e%2e/Objects.Lib/0",
    ] {
        let response = server.get(bad, &[]);
        assert_eq!(response.status, 400, "{bad}");
        assert_eq!(response.text(), "bad request: parent traversal denied");
    }
    let encoded_slash = server.get("/api/libheader/Data%2fObjects.Lib", &[]);
    assert_eq!(encoded_slash.status, 400);
    assert_eq!(encoded_slash.text(), "bad request: illegal path segment");
    assert_eq!(
        server
            .get(
                "/api/libheader/Data_Map_WemadeMir2/Objects.Lib",
                &[("Range", "bytes=0-9")]
            )
            .status,
        200
    );

    // Batch: valid entries are kept in request order, invalid/empty frames are skipped.
    let batch = server.post(
        "/api/libimages/Data_Map_WemadeMir2/Objects.Lib",
        "application/json",
        b"[1, -1, 2, 99, 0, 1]",
    );
    assert_eq!(batch.status, 200);
    assert_eq!(
        batch.header("content-type"),
        Some("application/octet-stream")
    );
    let count = i32::from_le_bytes(batch.body[0..4].try_into().unwrap());
    assert_eq!(count, 3);
    let mut cursor = 4usize;
    let mut entries = Vec::new();
    for _ in 0..count {
        let index = i32::from_le_bytes(batch.body[cursor..cursor + 4].try_into().unwrap());
        let position = i32::from_le_bytes(batch.body[cursor + 4..cursor + 8].try_into().unwrap());
        let length =
            i32::from_le_bytes(batch.body[cursor + 8..cursor + 12].try_into().unwrap()) as usize;
        let block = batch.body[cursor + 12..cursor + 12 + length].to_vec();
        entries.push((index, position, block));
        cursor += 12 + length;
    }
    assert_eq!(cursor, batch.body.len());
    assert_eq!(
        entries.iter().map(|entry| entry.0).collect::<Vec<_>>(),
        vec![1, 0, 1]
    );
    assert_eq!(entries[0].2, block1);
    assert_eq!(entries[1].2, block0);
    assert_eq!(entries[2].2, block1);
    assert_eq!(entries[0].1, 45);

    let empty = server.post(
        "/api/libimages/Data/Map/WemadeMir2/Objects.Lib",
        "application/json",
        b"[]",
    );
    assert_eq!(empty.status, 200);
    assert_eq!(empty.body, vec![0, 0, 0, 0]);
    let all_invalid = server.post(
        "/api/libimages/Data/Map/WemadeMir2/Objects.Lib",
        "application/json",
        b"[-1, 2, 999]",
    );
    assert_eq!(all_invalid.status, 200);
    assert_eq!(all_invalid.body, vec![0, 0, 0, 0]);
    let plus_and_trailing = server.post(
        "/api/libimages/Data/Map/WemadeMir2/Objects.Lib",
        "application/json",
        b" [ +0, 1, ] ",
    );
    assert_eq!(plus_and_trailing.status, 200);
    assert_eq!(
        i32::from_le_bytes(plus_and_trailing.body[0..4].try_into().unwrap()),
        2
    );

    let cases: &[(&[u8], &str)] = &[
        (b"{}", "bad request: body is not a JSON array"),
        (b"[", "bad request: unterminated JSON array"),
        (b"[1", "bad request: malformed JSON array"),
        (b"[2147483648]", "bad request: frame index out of range"),
        (b"[1.5]", "bad request: malformed JSON array"),
        (b"[\"1\"]", "bad request: frame index is not an integer"),
        (
            b"[1] trailing",
            "bad request: trailing data after JSON array",
        ),
    ];
    for (body, expected) in cases {
        let response = server.post(
            "/api/libimages/Data/Map/WemadeMir2/Objects.Lib",
            "application/json",
            body,
        );
        assert_eq!(response.status, 400, "{body:?}");
        assert_eq!(response.text(), *expected, "{body:?}");
    }
    let too_many = server.post(
        "/api/libimages/Data/Map/WemadeMir2/Objects.Lib",
        "application/json",
        b"[0,0,0,0,0,0,0]",
    );
    assert_eq!(too_many.status, 400);
    assert_eq!(too_many.text(), "bad request: too many frames (max=6)");
    assert!(server
        .wait_log_text(&["批量帧请求超过上限（7 > MaxBatchFrames=6）"])
        .contains("批量帧请求超过上限（7 > MaxBatchFrames=6）"));

    let unreadable = server.post(
        "/api/libimages/Data/Map/WemadeMir2/Objects.Lib",
        "application/json",
        b"",
    );
    assert_eq!(unreadable.status, 400);
    assert!(unreadable.text().contains("unreadable body"));
    let too_large = server.post(
        "/api/libimages/Data/Map/WemadeMir2/Objects.Lib",
        "application/json",
        &vec![b' '; 70 * 1024],
    );
    assert_eq!(too_large.status, 400);
    assert!(too_large.text().contains("unreadable body"));

    let missing = server.post("/api/libimages/Data/NoSuch.Lib", "application/json", b"[0]");
    assert_eq!(missing.status, 404);
    let traversal = server.raw(
        "POST /api/libimages/%2e%2e/secret.Lib HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Length: 3\r\n\r\n[0]",
    );
    assert_eq!(traversal.status, 400);
    let get_batch = server.get("/api/libimages/Data/Map/WemadeMir2/Objects.Lib", &[]);
    assert_eq!(get_batch.status, 404);
}

#[test]
fn base_path_prefix_is_supported_and_does_not_bypass_traversal_checks() {
    let server = start_server_with_path("/gw/", &[], |_| {});
    let health = server.get("/gw/api/health", &[]);
    assert_eq!(health.status, 200);
    assert_eq!(health.text(), "ok");
    assert_eq!(server.get("/api/health", &[]).status, 404);
    let traversal = server.raw(
        "GET /gw/api/file/../secret.txt HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(traversal.status, 400);
    let health_head = server.head("/gw/api/health", &[]);
    assert_eq!(health_head.status, 200);
}

#[test]
fn artificial_delay_is_concurrent_and_backlog_overflow_returns_503() {
    let server = start_server(&["--delay", "300", "--max-concurrent", "1"], |root| {
        fs::create_dir_all(root.join("Data")).unwrap();
        fs::write(root.join("Data/slow.bin"), vec![7u8; 32 * 1024]).unwrap();
    });
    let single_start = Instant::now();
    let single = server.get("/api/health", &[]);
    assert_eq!(single.status, 200);
    let single_elapsed = single_start.elapsed();
    assert!(
        single_elapsed >= Duration::from_millis(270),
        "{single_elapsed:?}"
    );
    assert!(
        single_elapsed < Duration::from_millis(1200),
        "{single_elapsed:?}"
    );

    // Six simultaneous requests: one runs, three queue (4 including active), the
    // remaining two hit the hard pending limit and get 503 immediately.
    let barrier = Arc::new(Barrier::new(6));
    let port = server.port;
    let mut handles = Vec::new();
    for index in 0..6 {
        let barrier = barrier.clone();
        handles.push(std::thread::spawn(move || {
            let path = if index % 2 == 0 {
                "/api/health"
            } else {
                "/api/file/Data/slow.bin"
            };
            let request =
                format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
            barrier.wait();
            let started = Instant::now();
            let response = raw_request(port, &request);
            (response.status, started.elapsed())
        }));
    }
    let outcomes: Vec<(u16, Duration)> = handles
        .into_iter()
        .map(|handle| handle.join().unwrap())
        .collect();
    let ok = outcomes.iter().filter(|(status, _)| *status == 200).count();
    let unavailable: Vec<_> = outcomes
        .iter()
        .filter(|(status, _)| *status == 503)
        .collect();
    assert_eq!(ok, 4, "{outcomes:?}");
    assert_eq!(unavailable.len(), 2, "{outcomes:?}");
    assert_eq!(server.runtime.total_requests(), 5);
    let logs = server.wait_log_text(&["积压已满", "并发已满"]);
    assert!(
        logs.contains("积压已满") || logs.contains("并发已满"),
        "expected backlog warning in logs"
    );
    // All accepted requests hold the single permit through full body streaming.
    let accepted_max = outcomes
        .iter()
        .filter(|(status, _)| *status == 200)
        .map(|(_, elapsed)| *elapsed)
        .max()
        .unwrap();
    assert!(accepted_max >= Duration::from_millis(1100), "{outcomes:?}");
    assert!(
        unavailable
            .iter()
            .all(|(_, elapsed)| *elapsed < Duration::from_millis(250)),
        "{outcomes:?}"
    );
    assert_eq!(DEFAULT_MAX_BATCH_FRAMES, 128);
    let _ = server.url("/");
}

#[test]
fn stop_is_bounded_when_a_slow_client_holds_a_download_open() {
    let server = start_server(&[], |root| {
        fs::create_dir_all(root.join("Data")).unwrap();
        // 16MB 文件远大于本机回环 socket 缓冲：慢客户端只读响应头不读正文时，
        // 服务器端会阻塞在流式响应上，用于验证停止超时强制收尾。
        fs::write(root.join("Data/big.bin"), vec![7u8; 16 * 1024 * 1024]).unwrap();
    });
    let mut stream = TcpStream::connect(server.addr()).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream
        .write_all(
            b"GET /api/file/Data/big.bin HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: keep-alive\r\n\r\n",
        )
        .unwrap();
    let mut header_prefix = [0u8; 16];
    let _ = stream.read(&mut header_prefix).unwrap();
    let started = std::time::Instant::now();
    server.runtime.stop();
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(6),
        "停止应在优雅超时后强制收尾，实际耗时 {elapsed:?}"
    );
    drop(stream);
}
