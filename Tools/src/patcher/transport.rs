//! 补丁远端传输层：FTP / HTTP(WebDAV) / SFTP 三种协议。

use super::plist::Settings;
use base64::Engine;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// `download_file` 只用于 PList/清单等小文件；大文件（内容对象/补丁包）必须走 `download_to_file` 流式落盘。
const MAX_INLINE_DOWNLOAD_BYTES: u64 = 32 * 1024 * 1024;
const STREAM_CHUNK_BYTES: usize = 256 * 1024;

pub trait Transport: Send {
    fn file_exists(&mut self, remote_path: &str) -> Result<bool, String>;
    fn directory_exists(&mut self, remote_path: &str) -> Result<bool, String>;
    fn enumerate_files(
        &mut self,
        remote_dir: &str,
        cancel: &AtomicBool,
    ) -> Result<Vec<String>, String>;
    fn enumerate_directories(
        &mut self,
        remote_dir: &str,
        cancel: &AtomicBool,
    ) -> Result<Vec<String>, String>;
    fn get_file_length(&mut self, remote_path: &str) -> Result<u64, String>;
    /// 只用于 PList/清单等小文件（实现方应限制在 [`MAX_INLINE_DOWNLOAD_BYTES`] 内）。
    fn download_file(&mut self, remote_path: &str) -> Result<Vec<u8>, String>;
    /// 流式下载到本地文件（分块读写，不把整个文件读进内存），返回写入字节数。
    fn download_to_file(
        &mut self,
        remote_path: &str,
        local_path: &Path,
        progress: &mut dyn FnMut(f64),
    ) -> Result<u64, String> {
        let bytes = self.download_file(remote_path)?;
        if let Some(parent) = local_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("创建目录 {} 失败：{e}", parent.display()))?;
        }
        std::fs::write(local_path, &bytes)
            .map_err(|e| format!("写入本地文件 {} 失败：{e}", local_path.display()))?;
        progress(1.0);
        Ok(bytes.len() as u64)
    }
    fn upload_file(
        &mut self,
        local_path: &Path,
        remote_path: &str,
        progress: &mut dyn FnMut(f64),
    ) -> Result<(), String>;
    fn ensure_directory(&mut self, remote_dir: &str) -> Result<(), String>;
    fn move_file(&mut self, source: &str, destination: &str) -> Result<(), String>;
    fn delete_file(&mut self, remote_path: &str) -> Result<(), String>;
    fn delete_directory(&mut self, remote_dir: &str) -> Result<(), String>;
    fn delete_empty_directory(&mut self, remote_dir: &str) -> Result<(), String>;
}

pub fn create_transport(settings: &Settings) -> Result<Box<dyn Transport>, String> {
    let uri = url::Url::parse(&settings.host)
        .map_err(|e| format!("主机地址不是有效的 URL：{} ({e})", settings.host))?;
    let scheme = uri.scheme().to_ascii_lowercase();
    let protocol = settings.protocol.trim().to_ascii_lowercase();
    // 选定的协议必须与 URL scheme 一致，避免界面选 Https 但地址仍是 http:// 时
    // 静默把 Basic 凭据和补丁内容以明文发出（Ftp/Sftp 同理）。
    let selected = if protocol.is_empty() { scheme.as_str() } else { protocol.as_str() };
    if selected != scheme {
        return Err(format!(
            "协议 {} 与主机地址 scheme {} 不一致，请改为 {}:// 或修正协议选项",
            settings.protocol, scheme, selected
        ));
    }
    let port = if settings.port > 0 {
        settings.port as u16
    } else {
        uri.port().unwrap_or(match scheme.as_str() {
            "sftp" => 22,
            "http" => 80,
            "https" => 443,
            _ => 21,
        })
    };
    let host = uri
        .host_str()
        .ok_or_else(|| format!("主机地址缺少主机名：{}", settings.host))?
        .to_string();
    if selected == "sftp" {
        Ok(Box::new(SftpTransport::new(
            host,
            port,
            settings.login.clone(),
            settings.password.clone(),
        )?))
    } else if selected == "http" || selected == "https" {
        Ok(Box::new(HttpTransport::new(
            settings.host.clone(),
            settings.login.clone(),
            settings.password.clone(),
            settings.port,
        )?))
    } else if selected == "ftp" {
        Ok(Box::new(FtpTransport::new(
            host,
            port,
            settings.login.clone(),
            settings.password.clone(),
        )?))
    } else {
        Err(format!("不支持的传输协议：{}", settings.protocol))
    }
}

pub fn normalize_remote(path: &str) -> String {
    let p = path.replace('\\', "/");
    if p.starts_with('/') {
        p
    } else {
        format!("/{p}")
    }
}

pub fn combine_remote(root: &str, file: &str) -> String {
    let root = root.replace('\\', "/").trim_end_matches('/').to_string();
    let file = file.replace('\\', "/").trim_start_matches('/').to_string();
    if root.is_empty() {
        format!("/{file}")
    } else {
        format!("{root}/{file}")
    }
}

pub fn remote_dir(path: &str) -> String {
    let p = normalize_remote(path);
    match p.rfind('/') {
        Some(0) => "/".into(),
        Some(i) => p[..i].to_string(),
        None => "/".into(),
    }
}

fn check_cancel(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        Err("操作已取消".into())
    } else {
        Ok(())
    }
}

// ============================================================
// FTP 实现（占据控制通道 + 按需 PASV/EPSV 数据通道）
// ============================================================

pub struct FtpTransport {
    host: String,
    user: String,
    pass: String,
    reader: Option<BufReader<TcpStream>>,
    last_code: u16,
}

impl FtpTransport {
    pub fn new(host: String, port: u16, user: String, pass: String) -> Result<Self, String> {
        let stream = TcpStream::connect((host.as_str(), port))
            .map_err(|e| format!("无法连接 FTP {host}:{port}：{e}"))?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(45)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(45)));
        let mut reader = BufReader::new(stream);
        let (code, greeting) = Self::read_response(&mut reader)?;
        if code != 220 {
            return Err(format!("FTP 服务器拒绝连接：{code} {greeting}"));
        }
        let mut t = Self {
            host,
            user,
            pass,
            reader: Some(reader),
            last_code: 0,
        };
        if !t.user.is_empty() {
            t.send(&format!("USER {}", t.user.clone()), &[230, 331])?;
            if t.last_code == 331 {
                t.send(&format!("PASS {}", t.pass.clone()), &[230])?;
            }
        }
        let _ = t.send("OPTS UTF8 ON", &[200, 202]);
        t.send("TYPE I", &[200])?;
        Ok(t)
    }

    fn reader(&mut self) -> Result<&mut BufReader<TcpStream>, String> {
        self.reader.as_mut().ok_or_else(|| "FTP 已断开".into())
    }

    fn read_response(r: &mut BufReader<TcpStream>) -> Result<(u16, String), String> {
        let mut code = 0u16;
        let mut lines = Vec::new();
        loop {
            let mut line = String::new();
            let n = r
                .read_line(&mut line)
                .map_err(|e| format!("读取 FTP 响应失败：{e}"))?;
            if n == 0 {
                return Err("FTP 连接意外关闭".into());
            }
            let trimmed = line.trim_end_matches(['\r', '\n']);
            if trimmed.len() >= 3 {
                if let Ok(c) = trimmed[..3].parse::<u16>() {
                    if code == 0 {
                        code = c;
                    }
                    let is_multiline = trimmed.as_bytes().get(3) == Some(&b'-');
                    let text = if trimmed.len() > 3 { &trimmed[4..] } else { "" };
                    lines.push(text.to_string());
                    if !is_multiline {
                        break;
                    }
                    continue;
                }
            }
            lines.push(trimmed.to_string());
        }
        Ok((code, lines.join(" ")))
    }

    fn send(&mut self, cmd: &str, expect: &[u16]) -> Result<String, String> {
        let reader = self.reader()?;
        reader
            .get_mut()
            .write_all(format!("{cmd}\r\n").as_bytes())
            .map_err(|e| format!("发送 FTP 命令失败：{e}"))?;
        let (code, text) = Self::read_response(reader)?;
        self.last_code = code;
        if !expect.contains(&code) {
            return Err(format!("FTP 命令 {cmd} 失败：{code} {text}"));
        }
        Ok(text)
    }

    fn pasv(&mut self) -> Result<TcpStream, String> {
        if let Ok(resp) = self.send("EPSV", &[229]) {
            if let Some(start) = resp.find("(|||") {
                let rest = &resp[start + 4..];
                if let Some(end) = rest.find('|') {
                    if let Ok(port) = rest[..end].parse::<u16>() {
                        return TcpStream::connect((self.host.as_str(), port))
                            .map_err(|e| format!("连接 FTP 数据端口 {port} 失败：{e}"));
                    }
                }
            }
        }
        let resp = self.send("PASV", &[227])?;
        let nums: Vec<u16> = resp
            .chars()
            .filter(|c| c.is_ascii_digit() || *c == ',')
            .collect::<String>()
            .split(',')
            .filter_map(|s| s.trim().parse().ok())
            .collect();
        if nums.len() < 6 {
            return Err(format!("无法解析 PASV 响应：{resp}"));
        }
        let addr = format!(
            "{}.{}.{}.{}:{}",
            nums[0],
            nums[1],
            nums[2],
            nums[3],
            nums[4] * 256 + nums[5]
        );
        TcpStream::connect(&addr).map_err(|e| format!("连接 FTP 数据地址 {addr} 失败：{e}"))
    }

    fn list_raw(&mut self, remote_dir: &str) -> Result<Vec<String>, String> {
        let path = normalize_remote(remote_dir);
        let mut data = self.pasv()?;
        let _ = data.set_read_timeout(Some(Duration::from_secs(45)));
        let _ = self.send(&format!("LIST {path}"), &[150, 125]);
        let mut text = String::new();
        data.read_to_string(&mut text)
            .map_err(|e| format!("读取 FTP 目录失败：{e}"))?;
        self.expect_transfer_complete()?;
        Ok(text
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect())
    }

    fn expect_transfer_complete(&mut self) -> Result<(), String> {
        let reader = self.reader()?;
        let (code, text) = Self::read_response(reader)?;
        self.last_code = code;
        if code != 226 && code != 250 {
            return Err(format!("FTP 传输未完成：{code} {text}"));
        }
        Ok(())
    }
}

impl Transport for FtpTransport {
    fn file_exists(&mut self, remote_path: &str) -> Result<bool, String> {
        let path = normalize_remote(remote_path);
        match self.send(&format!("SIZE {path}"), &[213, 550]) {
            Ok(_) => Ok(self.last_code == 213),
            Err(e) if e.contains("550") => Ok(false),
            Err(e) => Err(e),
        }
    }

    fn directory_exists(&mut self, remote_path: &str) -> Result<bool, String> {
        match self.list_raw(remote_path) {
            Ok(_) => Ok(true),
            Err(e) if e.contains("550") || e.contains("450") => Ok(false),
            Err(e) => Err(e),
        }
    }

    fn enumerate_files(
        &mut self,
        remote_dir: &str,
        cancel: &AtomicBool,
    ) -> Result<Vec<String>, String> {
        let mut files = Vec::new();
        let mut dirs = vec![normalize_remote(remote_dir)];
        while let Some(dir) = dirs.pop() {
            check_cancel(cancel)?;
            for (name, is_dir) in self
                .list_raw(&dir)?
                .iter()
                .filter_map(|l| parse_list_line(l.as_str()))
            {
                let child = combine_remote(&dir, &name);
                if is_dir {
                    dirs.push(child);
                } else {
                    files.push(child);
                }
            }
        }
        Ok(files)
    }

    fn enumerate_directories(
        &mut self,
        remote_dir: &str,
        cancel: &AtomicBool,
    ) -> Result<Vec<String>, String> {
        let mut all = Vec::new();
        let mut dirs = vec![normalize_remote(remote_dir)];
        while let Some(dir) = dirs.pop() {
            check_cancel(cancel)?;
            for (name, is_dir) in self
                .list_raw(&dir)?
                .iter()
                .filter_map(|l| parse_list_line(l.as_str()))
            {
                if is_dir {
                    let child = combine_remote(&dir, &name);
                    dirs.push(child.clone());
                    all.push(child);
                }
            }
        }
        Ok(all)
    }

    fn get_file_length(&mut self, remote_path: &str) -> Result<u64, String> {
        let path = normalize_remote(remote_path);
        let resp = self.send(&format!("SIZE {path}"), &[213, 550])?;
        resp.split_whitespace()
            .last()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| format!("无法解析 SIZE 响应：{resp}"))
    }

    fn download_file(&mut self, remote_path: &str) -> Result<Vec<u8>, String> {
        let path = normalize_remote(remote_path);
        let mut data = self.pasv()?;
        let _ = data.set_read_timeout(Some(Duration::from_secs(120)));
        let _ = self.send(&format!("RETR {path}"), &[150, 125]);
        let mut bytes = Vec::new();
        {
            let mut limited = (&mut data).take(MAX_INLINE_DOWNLOAD_BYTES + 1);
            limited
                .read_to_end(&mut bytes)
                .map_err(|e| format!("FTP 下载失败：{e}"))?;
        }
        if bytes.len() as u64 > MAX_INLINE_DOWNLOAD_BYTES {
            let _ = data.shutdown(std::net::Shutdown::Both);
            let _ = self.expect_transfer_complete();
            return Err(format!(
                "FTP 小文件接口拒绝下载超过 {} MB 的文件 {path}，请改用流式下载",
                MAX_INLINE_DOWNLOAD_BYTES / (1024 * 1024)
            ));
        }
        drop(data);
        self.expect_transfer_complete()?;
        Ok(bytes)
    }

    fn download_to_file(
        &mut self,
        remote_path: &str,
        local_path: &Path,
        progress: &mut dyn FnMut(f64),
    ) -> Result<u64, String> {
        let path = normalize_remote(remote_path);
        let total = self.get_file_length(remote_path).unwrap_or(0).max(1);
        let mut data = self.pasv()?;
        let _ = data.set_read_timeout(Some(Duration::from_secs(120)));
        let _ = self.send(&format!("RETR {path}"), &[150, 125]);
        if let Some(parent) = local_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("创建目录 {} 失败：{e}", parent.display()))?;
        }
        let mut local = std::fs::File::create(local_path)
            .map_err(|e| format!("写入本地文件 {} 失败：{e}", local_path.display()))?;
        let mut buffer = vec![0u8; STREAM_CHUNK_BYTES];
        let mut written = 0u64;
        loop {
            let n = data
                .read(&mut buffer)
                .map_err(|e| format!("FTP 下载失败：{e}"))?;
            if n == 0 {
                break;
            }
            local
                .write_all(&buffer[..n])
                .map_err(|e| format!("写入本地文件 {} 失败：{e}", local_path.display()))?;
            written += n as u64;
            progress((written as f64 / total as f64).min(1.0));
        }
        local
            .flush()
            .map_err(|e| format!("写入本地文件 {} 失败：{e}", local_path.display()))?;
        drop(local);
        drop(data);
        self.expect_transfer_complete()?;
        progress(1.0);
        Ok(written)
    }

    fn upload_file(
        &mut self,
        local_path: &Path,
        remote_path: &str,
        progress: &mut dyn FnMut(f64),
    ) -> Result<(), String> {
        let path = normalize_remote(remote_path);
        let mut local = std::fs::File::open(local_path)
            .map_err(|e| format!("读取本地文件 {} 失败：{e}", local_path.display()))?;
        let total = local.metadata().map(|m| m.len()).unwrap_or(0).max(1);
        let mut data = self.pasv()?;
        let _ = data.set_write_timeout(Some(Duration::from_secs(120)));
        let _ = self.send(&format!("STOR {path}"), &[150, 125]);
        let mut buffer = vec![0u8; STREAM_CHUNK_BYTES];
        let mut sent = 0u64;
        loop {
            let n = local
                .read(&mut buffer)
                .map_err(|e| format!("读取本地文件 {} 失败：{e}", local_path.display()))?;
            if n == 0 {
                break;
            }
            data.write_all(&buffer[..n])
                .map_err(|e| format!("FTP 上传失败：{e}"))?;
            sent += n as u64;
            progress((sent as f64 / total as f64).min(1.0));
        }
        drop(data);
        self.expect_transfer_complete()?;
        progress(1.0);
        Ok(())
    }

    fn ensure_directory(&mut self, remote_dir: &str) -> Result<(), String> {
        let path = normalize_remote(remote_dir)
            .trim_end_matches('/')
            .to_string();
        if path.is_empty() || path == "/" {
            return Ok(());
        }
        let mut current = String::new();
        for part in path.split('/').filter(|s| !s.is_empty()) {
            current.push('/');
            current.push_str(part);
            let _ = self.send(&format!("MKD {current}"), &[257, 550]);
        }
        Ok(())
    }

    fn move_file(&mut self, source: &str, destination: &str) -> Result<(), String> {
        let _ = self.delete_file(destination);
        self.send(&format!("RNFR {}", normalize_remote(source)), &[350])?;
        self.send(&format!("RNTO {}", normalize_remote(destination)), &[250])?;
        Ok(())
    }

    fn delete_file(&mut self, remote_path: &str) -> Result<(), String> {
        let _ = self.send(
            &format!("DELE {}", normalize_remote(remote_path)),
            &[250, 550],
        );
        Ok(())
    }

    fn delete_directory(&mut self, remote_dir: &str) -> Result<(), String> {
        let dir = normalize_remote(remote_dir);
        for (name, is_dir) in self
            .list_raw(&dir)?
            .iter()
            .filter_map(|l| parse_list_line(l.as_str()))
        {
            if name == "." || name == ".." {
                continue;
            }
            let child = combine_remote(&dir, &name);
            if is_dir {
                self.delete_directory(&child)?;
            } else {
                self.delete_file(&child)?;
            }
        }
        self.send(&format!("RMD {dir}"), &[250, 550])?;
        Ok(())
    }

    fn delete_empty_directory(&mut self, remote_dir: &str) -> Result<(), String> {
        let _ = self.send(
            &format!("RMD {}", normalize_remote(remote_dir)),
            &[250, 550],
        );
        Ok(())
    }
}

fn parse_list_line(line: &str) -> Option<(String, bool)> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." || trimmed.starts_with("total ") {
        return None;
    }
    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    if parts.is_empty() {
        return None;
    }
    // Unix 风格
    if parts[0].starts_with('d') || parts[0].starts_with('-') || parts[0].starts_with('l') {
        let is_dir = parts[0].starts_with('d');
        let name = if parts[0].starts_with('l') {
            if let Some(pos) = trimmed.find(" -> ") {
                trimmed[..pos].split_whitespace().last()?.to_string()
            } else {
                parts.last()?.to_string()
            }
        } else {
            parts[8..].join(" ")
        };
        if name.is_empty() {
            return None;
        }
        return Some((name, is_dir));
    }
    // Windows DOS 风格: "12-31-24  01:22PM       <DIR>          name"
    if parts.len() >= 4 && parts[2].eq_ignore_ascii_case("<DIR>") {
        return Some((parts[3..].join(" "), true));
    }
    if parts.len() >= 4 && parts[2].parse::<u64>().is_ok() {
        return Some((parts[3..].join(" "), false));
    }
    if parts.len() == 1 {
        return Some((parts[0].to_string(), false));
    }
    None
}

// ============================================================
// HTTP / WebDAV 实现
// ============================================================

pub struct HttpTransport {
    base: String,
    agent: ureq::Agent,
    auth: Option<String>,
    port_override: i32,
}

impl HttpTransport {
    pub fn new(
        base: String,
        login: String,
        password: String,
        port_override: i32,
    ) -> Result<Self, String> {
        let agent = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(120))
            .build();
        let auth = if login.is_empty() {
            None
        } else {
            let token =
                base64::engine::general_purpose::STANDARD.encode(format!("{login}:{password}"));
            Some(format!("Basic {token}"))
        };
        Ok(Self {
            base,
            agent,
            auth,
            port_override,
        })
    }

    fn url(&self, remote_path: &str) -> Result<String, String> {
        let mut parsed = url::Url::parse(&self.base).map_err(|e| format!("主机地址无效：{e}"))?;
        if self.port_override > 0 {
            parsed
                .set_port(Some(self.port_override as u16))
                .map_err(|_| "端口无效".to_string())?;
        }
        parsed.set_path(&normalize_remote(remote_path));
        Ok(parsed.to_string())
    }

    fn request(&self, method: &str, remote_path: &str) -> Result<ureq::Request, String> {
        let url = self.url(remote_path)?;
        let mut req = self.agent.request(method, &url);
        if let Some(auth) = &self.auth {
            req = req.set("Authorization", auth);
        }
        Ok(req)
    }

    fn is_not_found(err: &ureq::Error) -> bool {
        matches!(err, ureq::Error::Status(404, _))
    }

    fn propfind_hrefs(
        &self,
        remote_dir: &str,
        depth: &str,
        cancel: &AtomicBool,
    ) -> Result<Vec<String>, String> {
        check_cancel(cancel)?;
        let xml = self
            .request("PROPFIND", remote_dir)?
            .set("Depth", depth)
            .call()
            .map_err(|e| format!("PROPFIND 失败：{e}"))?
            .into_string()
            .map_err(|e| format!("读取 PROPFIND 响应失败：{e}"))?;
        let path = url::Url::parse(&self.url(remote_dir)?)
            .map_err(|e| e.to_string())?
            .path()
            .trim_end_matches('/')
            .to_string();
        let mut hrefs = Vec::new();
        for raw in extract_hrefs(&xml) {
            let mut value = raw.trim().to_string();
            if let Ok(absolute) = url::Url::parse(&value) {
                value = absolute.path().to_string();
            }
            let value = value.trim_end_matches('/');
            if value.is_empty() {
                continue;
            }
            if !value.starts_with(&format!("{path}/")) && value != path {
                continue;
            }
            let normalized = normalize_remote(value);
            if !hrefs.contains(&normalized) {
                hrefs.push(normalized);
            }
        }
        Ok(hrefs)
    }
}

impl Transport for HttpTransport {
    fn file_exists(&mut self, remote_path: &str) -> Result<bool, String> {
        match self.request("HEAD", remote_path)?.call() {
            Ok(_) => Ok(true),
            Err(e) if Self::is_not_found(&e) => Ok(false),
            Err(e) => Err(format!("HEAD 失败：{e}")),
        }
    }

    fn directory_exists(&mut self, remote_path: &str) -> Result<bool, String> {
        Ok(self
            .request("PROPFIND", remote_path)?
            .set("Depth", "0")
            .call()
            .is_ok())
    }

    fn enumerate_files(
        &mut self,
        remote_dir: &str,
        cancel: &AtomicBool,
    ) -> Result<Vec<String>, String> {
        let hrefs = self.propfind_hrefs(remote_dir, "infinity", cancel)?;
        let root = normalize_remote(remote_dir)
            .trim_end_matches('/')
            .to_string();
        Ok(hrefs.into_iter().filter(|h| h != &root).collect())
    }

    fn enumerate_directories(
        &mut self,
        remote_dir: &str,
        cancel: &AtomicBool,
    ) -> Result<Vec<String>, String> {
        let hrefs = self.propfind_hrefs(remote_dir, "infinity", cancel)?;
        let root = normalize_remote(remote_dir)
            .trim_end_matches('/')
            .to_string();
        let mut dirs: Vec<String> = hrefs
            .into_iter()
            .filter(|h| h != &root)
            .filter(|h| {
                // PROPFIND infinity 中目录条目通常带尾斜杠；这里以路径层级近似判断
                self.directory_exists(h).unwrap_or(false)
            })
            .collect();
        dirs.sort_by(|a, b| b.len().cmp(&a.len())); // 最深的在前
        Ok(dirs)
    }

    fn get_file_length(&mut self, remote_path: &str) -> Result<u64, String> {
        let resp = self
            .request("HEAD", remote_path)?
            .call()
            .map_err(|e| format!("HEAD 失败：{e}"))?;
        Ok(resp
            .header("Content-Length")
            .and_then(|s| s.parse().ok())
            .unwrap_or(0))
    }

    fn download_file(&mut self, remote_path: &str) -> Result<Vec<u8>, String> {
        let resp = self
            .request("GET", remote_path)?
            .call()
            .map_err(|e| format!("GET 失败：{e}"))?;
        if let Some(length) = resp
            .header("Content-Length")
            .and_then(|value| value.trim().parse::<u64>().ok())
        {
            if length > MAX_INLINE_DOWNLOAD_BYTES {
                return Err(format!(
                    "HTTP 小文件接口拒绝下载超过 {} MB 的文件 {remote_path}，请改用流式下载",
                    MAX_INLINE_DOWNLOAD_BYTES / (1024 * 1024)
                ));
            }
        }
        let mut bytes = Vec::new();
        resp.into_reader()
            .take(MAX_INLINE_DOWNLOAD_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("读取 HTTP 响应失败：{e}"))?;
        if bytes.len() as u64 > MAX_INLINE_DOWNLOAD_BYTES {
            return Err(format!(
                "HTTP 响应超过 {} MB 的小文件上限：{remote_path}，请改用流式下载",
                MAX_INLINE_DOWNLOAD_BYTES / (1024 * 1024)
            ));
        }
        Ok(bytes)
    }

    fn download_to_file(
        &mut self,
        remote_path: &str,
        local_path: &Path,
        progress: &mut dyn FnMut(f64),
    ) -> Result<u64, String> {
        let resp = self
            .request("GET", remote_path)?
            .call()
            .map_err(|e| format!("GET 失败：{e}"))?;
        let total = resp
            .header("Content-Length")
            .and_then(|value| value.trim().parse::<u64>().ok())
            .unwrap_or(0)
            .max(1);
        if let Some(parent) = local_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("创建目录 {} 失败：{e}", parent.display()))?;
        }
        let mut reader = resp.into_reader();
        let mut local = std::fs::File::create(local_path)
            .map_err(|e| format!("写入本地文件 {} 失败：{e}", local_path.display()))?;
        let mut buffer = vec![0u8; STREAM_CHUNK_BYTES];
        let mut written = 0u64;
        loop {
            let n = reader
                .read(&mut buffer)
                .map_err(|e| format!("读取 HTTP 响应失败：{e}"))?;
            if n == 0 {
                break;
            }
            local
                .write_all(&buffer[..n])
                .map_err(|e| format!("写入本地文件 {} 失败：{e}", local_path.display()))?;
            written += n as u64;
            progress((written as f64 / total as f64).min(1.0));
        }
        local
            .flush()
            .map_err(|e| format!("写入本地文件 {} 失败：{e}", local_path.display()))?;
        progress(1.0);
        Ok(written)
    }

    fn upload_file(
        &mut self,
        local_path: &Path,
        remote_path: &str,
        progress: &mut dyn FnMut(f64),
    ) -> Result<(), String> {
        // ureq 的 send(Read) 会分块读取（16KB 缓冲）；显式 Content-Length 保持定长 PUT，
        // 不把整文件读入内存，也不依赖服务端支持 chunked 请求体。
        let mut local = std::fs::File::open(local_path)
            .map_err(|e| format!("读取本地文件 {} 失败：{e}", local_path.display()))?;
        let total = local
            .metadata()
            .map(|meta| meta.len())
            .map_err(|e| format!("读取本地文件 {} 元数据失败：{e}", local_path.display()))?;
        let url = self.url(remote_path)?;
        let mut req = self.agent.request("PUT", &url);
        if let Some(auth) = &self.auth {
            req = req.set("Authorization", auth);
        }
        req = req.set("Content-Length", &total.to_string());
        progress(0.0);
        req.send(&mut local)
            .map_err(|e| format!("PUT 失败：{e}"))?;
        progress(1.0);
        Ok(())
    }

    fn ensure_directory(&mut self, remote_dir: &str) -> Result<(), String> {
        let path = normalize_remote(remote_dir)
            .trim_end_matches('/')
            .to_string();
        if path.is_empty() || path == "/" {
            return Ok(());
        }
        let mut current = String::new();
        for part in path.split('/').filter(|s| !s.is_empty()) {
            current.push('/');
            current.push_str(part);
            let _ = self.request("MKCOL", &current)?.call();
        }
        Ok(())
    }

    fn move_file(&mut self, source: &str, destination: &str) -> Result<(), String> {
        let dst = self.url(destination)?;
        self.request("MOVE", source)?
            .set("Destination", &dst)
            .call()
            .map_err(|e| format!("MOVE 失败：{e}"))?;
        Ok(())
    }

    fn delete_file(&mut self, remote_path: &str) -> Result<(), String> {
        match self.request("DELETE", remote_path)?.call() {
            Ok(_) => Ok(()),
            Err(e) if Self::is_not_found(&e) => Ok(()),
            Err(e) => Err(format!("DELETE 失败：{e}")),
        }
    }

    fn delete_directory(&mut self, remote_dir: &str) -> Result<(), String> {
        self.delete_file(remote_dir)
    }

    fn delete_empty_directory(&mut self, remote_dir: &str) -> Result<(), String> {
        self.delete_file(remote_dir)
    }
}

fn extract_hrefs(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<href") {
        rest = &rest[start + 5..];
        let Some(gt) = rest.find('>') else { break };
        rest = &rest[gt + 1..];
        let Some(end) = rest.find("</href>") else {
            break;
        };
        let value = &rest[..end];
        out.push(
            value
                .replace("&amp;", "&")
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&quot;", "\"")
                .replace("&#39;", "'"),
        );
        rest = &rest[end + 7..];
    }
    out
}

// ============================================================
// SFTP 实现（russh + russh-sftp，纯 Rust）
// ============================================================

struct SftpHandler {
    host: String,
    port: u16,
    known_hosts: std::path::PathBuf,
}

impl russh::client::Handler for SftpHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        key: &russh::keys::PublicKey,
    ) -> Result<bool, Self::Error> {
        // 只接受已记录在 OpenSSH known_hosts 中的主机密钥；未知或变化的主机一律拒绝，
        // 防止 SFTP 密码和补丁内容被中间人截获/篡改。
        match russh::keys::check_known_hosts_path(&self.host, self.port, key, &self.known_hosts) {
            Ok(trusted) => Ok(trusted),
            Err(e) => {
                eprintln!("[SFTP] 校验 known_hosts {} 失败：{e}", self.known_hosts.display());
                Ok(false)
            }
        }
    }
}

fn known_hosts_path() -> std::path::PathBuf {
    if let Some(path) = std::env::var_os("RUSTCRYSTAL_KNOWN_HOSTS") {
        if !path.is_empty() {
            return std::path::PathBuf::from(path);
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(home) = std::env::var_os("USERPROFILE") {
            return std::path::PathBuf::from(home).join("ssh").join("known_hosts");
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        return std::path::PathBuf::from(home).join(".ssh").join("known_hosts");
    }
    std::path::PathBuf::from("known_hosts")
}

pub struct SftpTransport {
    rt: tokio::runtime::Runtime,
    session: russh_sftp::client::SftpSession,
}

impl SftpTransport {
    pub fn new(host: String, port: u16, user: String, pass: String) -> Result<Self, String> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("创建异步运行时失败：{e}"))?;
        let known_hosts = known_hosts_path();
        let handler = SftpHandler {
            host: host.clone(),
            port,
            known_hosts: known_hosts.clone(),
        };
        let (session, _) = rt.block_on(async {
            let config = russh::client::Config::default();
            let mut ssh = russh::client::connect(
                std::sync::Arc::new(config),
                (host.as_str(), port),
                handler,
            )
            .await
            .map_err(|e| format!(
                "SSH 连接失败：{e}。请先确认主机密钥并写入 known_hosts（{}），或用环境变量 RUSTCRYSTAL_KNOWN_HOSTS 指定文件",
                known_hosts.display()
            ))?;
            let authed = ssh
                .authenticate_password(user, pass)
                .await
                .map_err(|e| format!("SSH 认证失败：{e}"))?;
            if !authed.success() {
                return Err("SFTP 用户名或密码错误".to_string());
            }
            let channel = ssh
                .channel_open_session()
                .await
                .map_err(|e| format!("打开 SSH 会话失败：{e}"))?;
            channel
                .request_subsystem(true, "sftp")
                .await
                .map_err(|e| format!("启动 SFTP 子系统失败：{e}"))?;
            let sftp = russh_sftp::client::SftpSession::new(channel.into_stream())
                .await
                .map_err(|e| format!("初始化 SFTP 失败：{e}"))?;
            Ok::<_, String>((sftp, ssh))
        })?;
        Ok(Self { rt, session })
    }

    fn enumerate_recursive(
        &self,
        dir: &str,
        files: &mut Vec<String>,
        dirs: &mut Vec<String>,
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        check_cancel(cancel)?;
        let path = normalize_remote(dir);
        let entries = self
            .rt
            .block_on(self.session.read_dir(path.clone()))
            .map_err(|e| format!("读取 SFTP 目录 {path} 失败：{e}"))?;
        for entry in entries {
            let name = entry.file_name();
            if name == "." || name == ".." {
                continue;
            }
            let child = combine_remote(&path, &name);
            if entry.file_type().is_dir() {
                dirs.push(child.clone());
                self.enumerate_recursive(&child, files, dirs, cancel)?;
            } else {
                files.push(child);
            }
        }
        Ok(())
    }
}

impl Transport for SftpTransport {
    fn file_exists(&mut self, remote_path: &str) -> Result<bool, String> {
        let path = normalize_remote(remote_path);
        Ok(self
            .rt
            .block_on(self.session.try_exists(path))
            .unwrap_or(false))
    }

    fn directory_exists(&mut self, remote_path: &str) -> Result<bool, String> {
        let path = normalize_remote(remote_path);
        Ok(self
            .rt
            .block_on(self.session.metadata(path))
            .map(|m| m.is_dir())
            .unwrap_or(false))
    }

    fn enumerate_files(
        &mut self,
        remote_dir: &str,
        cancel: &AtomicBool,
    ) -> Result<Vec<String>, String> {
        let mut files = Vec::new();
        let mut dirs = Vec::new();
        self.enumerate_recursive(remote_dir, &mut files, &mut dirs, cancel)?;
        Ok(files)
    }

    fn enumerate_directories(
        &mut self,
        remote_dir: &str,
        cancel: &AtomicBool,
    ) -> Result<Vec<String>, String> {
        let mut files = Vec::new();
        let mut dirs = Vec::new();
        self.enumerate_recursive(remote_dir, &mut files, &mut dirs, cancel)?;
        dirs.sort_by(|a, b| b.len().cmp(&a.len()));
        Ok(dirs)
    }

    fn get_file_length(&mut self, remote_path: &str) -> Result<u64, String> {
        let path = normalize_remote(remote_path);
        let meta = self
            .rt
            .block_on(self.session.metadata(path))
            .map_err(|e| format!("SFTP 获取文件信息失败：{e}"))?;
        Ok(meta.len())
    }

    fn download_file(&mut self, remote_path: &str) -> Result<Vec<u8>, String> {
        let path = normalize_remote(remote_path);
        let size = self
            .rt
            .block_on(self.session.metadata(path.clone()))
            .map_err(|e| format!("SFTP 获取文件信息失败：{e}"))?
            .len();
        if size > MAX_INLINE_DOWNLOAD_BYTES {
            return Err(format!(
                "SFTP 小文件接口拒绝下载超过 {} MB 的文件 {remote_path}，请改用流式下载",
                MAX_INLINE_DOWNLOAD_BYTES / (1024 * 1024)
            ));
        }
        self.rt
            .block_on(self.session.read(path))
            .map_err(|e| format!("SFTP 下载失败：{e}"))
    }

    fn download_to_file(
        &mut self,
        remote_path: &str,
        local_path: &Path,
        progress: &mut dyn FnMut(f64),
    ) -> Result<u64, String> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let path = normalize_remote(remote_path);
        let total = self
            .rt
            .block_on(self.session.metadata(path.clone()))
            .map_err(|e| format!("SFTP 获取文件信息失败：{e}"))?
            .len()
            .max(1);
        if let Some(parent) = local_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("创建目录 {} 失败：{e}", parent.display()))?;
        }
        let written = self.rt.block_on(async {
            let mut remote = self
                .session
                .open(path)
                .await
                .map_err(|e| format!("SFTP 打开远端文件失败：{e}"))?;
            let mut local = tokio::fs::File::create(local_path)
                .await
                .map_err(|e| format!("写入本地文件 {} 失败：{e}", local_path.display()))?;
            let mut buffer = vec![0u8; STREAM_CHUNK_BYTES];
            let mut written = 0u64;
            loop {
                let n = remote
                    .read(&mut buffer)
                    .await
                    .map_err(|e| format!("SFTP 下载失败：{e}"))?;
                if n == 0 {
                    break;
                }
                local
                    .write_all(&buffer[..n])
                    .await
                    .map_err(|e| format!("写入本地文件 {} 失败：{e}", local_path.display()))?;
                written += n as u64;
                progress((written as f64 / total as f64).min(1.0));
            }
            local
                .flush()
                .await
                .map_err(|e| format!("写入本地文件 {} 失败：{e}", local_path.display()))?;
            Ok::<u64, String>(written)
        })?;
        progress(1.0);
        Ok(written)
    }

    fn upload_file(
        &mut self,
        local_path: &Path,
        remote_path: &str,
        progress: &mut dyn FnMut(f64),
    ) -> Result<(), String> {
        use tokio::io::AsyncWriteExt;
        let mut local = std::fs::File::open(local_path)
            .map_err(|e| format!("读取本地文件 {} 失败：{e}", local_path.display()))?;
        let total = local.metadata().map(|m| m.len()).unwrap_or(0).max(1);
        let path = normalize_remote(remote_path);
        self.rt.block_on(async {
            // create = CREATE | TRUNCATE | WRITE：不必等远端文件已存在，也避免旧内容残留。
            let mut remote = self
                .session
                .create(path)
                .await
                .map_err(|e| format!("SFTP 创建远端文件失败：{e}"))?;
            let mut buffer = vec![0u8; STREAM_CHUNK_BYTES];
            let mut sent = 0u64;
            loop {
                let n = local
                    .read(&mut buffer)
                    .map_err(|e| format!("读取本地文件 {} 失败：{e}", local_path.display()))?;
                if n == 0 {
                    break;
                }
                remote
                    .write_all(&buffer[..n])
                    .await
                    .map_err(|e| format!("SFTP 上传失败：{e}"))?;
                sent += n as u64;
                progress((sent as f64 / total as f64).min(1.0));
            }
            remote
                .flush()
                .await
                .map_err(|e| format!("SFTP 上传刷新失败：{e}"))?;
            remote
                .shutdown()
                .await
                .map_err(|e| format!("SFTP 上传关闭失败：{e}"))?;
            Ok::<(), String>(())
        })?;
        progress(1.0);
        Ok(())
    }

    fn ensure_directory(&mut self, remote_dir: &str) -> Result<(), String> {
        let path = normalize_remote(remote_dir)
            .trim_end_matches('/')
            .to_string();
        if path.is_empty() || path == "/" {
            return Ok(());
        }
        let mut current = String::new();
        for part in path.split('/').filter(|s| !s.is_empty()) {
            current.push('/');
            current.push_str(part);
            if !self.directory_exists(&current).unwrap_or(false) {
                let _ = self.rt.block_on(self.session.create_dir(current.clone()));
            }
        }
        Ok(())
    }

    fn move_file(&mut self, source: &str, destination: &str) -> Result<(), String> {
        let source = normalize_remote(source);
        let destination = normalize_remote(destination);
        // 优先直接 rename（POSIX/OpenSSH 通常原子覆盖已有目标）；只有服务端拒绝
        // 覆盖时才退回删除旧文件再 rename，尽量缩短发布指针缺失窗口。
        match self.rt.block_on(self.session.rename(source.clone(), destination.clone())) {
            Ok(()) => Ok(()),
            Err(first) => {
                let _ = self.delete_file(&destination);
                self.rt.block_on(self.session.rename(source, destination))
                    .map_err(|e| format!("SFTP 移动失败：{first}；覆盖重试：{e}"))
            }
        }
    }

    fn delete_file(&mut self, remote_path: &str) -> Result<(), String> {
        let _ = self
            .rt
            .block_on(self.session.remove_file(normalize_remote(remote_path)));
        Ok(())
    }

    fn delete_directory(&mut self, remote_dir: &str) -> Result<(), String> {
        let path = normalize_remote(remote_dir);
        let mut files = Vec::new();
        let mut dirs = Vec::new();
        let cancel = AtomicBool::new(false);
        self.enumerate_recursive(&path, &mut files, &mut dirs, &cancel)?;
        for f in files {
            let _ = self.rt.block_on(self.session.remove_file(f));
        }
        dirs.sort_by(|a, b| b.len().cmp(&a.len()));
        for d in dirs {
            let _ = self.rt.block_on(self.session.remove_dir(d));
        }
        let _ = self.rt.block_on(self.session.remove_dir(path));
        Ok(())
    }

    fn delete_empty_directory(&mut self, remote_dir: &str) -> Result<(), String> {
        let _ = self
            .rt
            .block_on(self.session.remove_dir(normalize_remote(remote_dir)));
        Ok(())
    }
}

// 需要一个 URL 解析依赖；用标准库简易包装避免额外 crate？这里直接依赖 url crate。

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn https_selection_rejects_plain_http_host() {
        let settings = Settings {
            host: "http://127.0.0.1/".into(),
            protocol: "Https".into(),
            ..Default::default()
        };
        let error = match create_transport(&settings) {
            Ok(_) => panic!("HTTPS 选项配 http:// 地址必须拒绝，不能明文发送 Basic 凭据"),
            Err(error) => error,
        };
        assert!(error.contains("不一致"), "错误信息应说明协议与 scheme 不一致：{error}");
    }

    #[test]
    fn http_streaming_upload_and_download_roundtrip() {
        use std::io::{BufRead, BufReader};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let payload: Vec<u8> = (0..(300 * 1024)).map(|i| (i % 251) as u8).collect();
        let expected = payload.clone();
        let server = std::thread::spawn(move || {
            // PUT：按 Content-Length 读取请求体并核对内容（300KB > 16KB ureq 分块，覆盖多块流式上传）。
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert!(line.starts_with("PUT "), "首请求应为 PUT：{line}");
            let mut content_length = 0usize;
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).unwrap();
                if header == "\r\n" || header.is_empty() {
                    break;
                }
                if header.to_ascii_lowercase().starts_with("content-length:") {
                    content_length = header
                        .split(':')
                        .nth(1)
                        .unwrap()
                        .trim()
                        .parse()
                        .unwrap();
                }
            }
            assert_eq!(content_length, expected.len());
            let mut received = vec![0u8; content_length];
            reader.read_exact(&mut received).unwrap();
            assert_eq!(received, expected);
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .unwrap();
            drop(stream);

            // GET：返回同样大小的响应体，验证 download_to_file 分块落盘。
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert!(line.starts_with("GET "), "第二请求应为 GET：{line}");
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).unwrap();
                if header == "\r\n" || header.is_empty() {
                    break;
                }
            }
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                expected.len()
            );
            stream.write_all(header.as_bytes()).unwrap();
            stream.write_all(&expected).unwrap();
        });

        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "rustcrystal-stream-test-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let upload_src = dir.join("upload.bin");
        std::fs::write(&upload_src, &payload).unwrap();

        let mut transport =
            HttpTransport::new(format!("http://{addr}"), String::new(), String::new(), 0).unwrap();
        let mut upload_progress = 0.0f64;
        transport
            .upload_file(&upload_src, "/up.bin", &mut |p| upload_progress = p)
            .unwrap();
        assert_eq!(upload_progress, 1.0);

        let download_dst = dir.join("download.bin");
        let mut download_progress = 0.0f64;
        let written = transport
            .download_to_file("/up.bin", &download_dst, &mut |p| download_progress = p)
            .unwrap();
        assert_eq!(written as usize, payload.len());
        assert_eq!(std::fs::read(&download_dst).unwrap(), payload);
        assert_eq!(download_progress, 1.0);
        server.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
