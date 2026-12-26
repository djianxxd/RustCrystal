//! Gateway configuration and editable settings, ported from `GatewayConfig.cs`
//! and `GatewaySettings.cs`.

use crate::ini::{update_ini_file, IniDocument, IniEntry};
use std::fs;
use std::path::{Component, Path, PathBuf};

pub const GATEWAY_VERSION: &str = "1.2.0-rust";
pub const DEFAULT_LISTEN_URL: &str = "http://0.0.0.0:7777/";
pub const DEFAULT_RESOURCE_ROOT: &str = "..\\ClientData";
pub const DEFAULT_PACKAGES_ROOT: &str = "Packages";
pub const MAX_ARTIFICIAL_DELAY_MS: i32 = 60_000;
pub const DEFAULT_MAX_BATCH_FRAMES: i32 = 128;
pub const HARD_MAX_BATCH_FRAMES: i32 = 4096;
pub const DEFAULT_MAX_CONCURRENT: i32 = 16;
pub const DEFAULT_MAX_PACKAGE_MB: i64 = 512;

pub fn default_ini() -> &'static str {
    include_str!("../MicroGateway.ini")
}

pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Resolve `--config <path>` / `--config=<path>` relative to the executable
/// directory, defaulting to `MicroGateway.ini` beside the executable.
pub fn resolve_config_path(args: &[String], base_dir: &Path) -> PathBuf {
    let default = base_dir.join("MicroGateway.ini");
    let mut index = 0;
    while index < args.len() {
        let token = args[index].trim();
        if token
            .get(.."--config=".len())
            .is_some_and(|head| head.eq_ignore_ascii_case("--config="))
        {
            let value = token["--config=".len()..].trim();
            if !value.is_empty() {
                return make_absolute(Path::new(value), base_dir);
            }
        } else if token.eq_ignore_ascii_case("--config") && index + 1 < args.len() {
            let value = args[index + 1].trim();
            if !value.is_empty() {
                return make_absolute(Path::new(value), base_dir);
            }
        }
        index += 1;
    }
    default
}

pub fn make_absolute(path: &Path, base_dir: &Path) -> PathBuf {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        base_dir.join(path)
    };
    normalize_lexical(&joined)
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut output = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => output.push(prefix.as_os_str()),
            Component::RootDir => output.push(std::path::MAIN_SEPARATOR_STR),
            Component::CurDir => {}
            Component::ParentDir => {
                output.pop();
            }
            Component::Normal(part) => output.push(part),
        }
    }
    output
}

pub fn normalize_listen_url(value: &str) -> String {
    let mut text = value.trim().to_string();
    if !text.is_empty() && !text.ends_with('/') {
        text.push('/');
    }
    text
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListenEndpoint {
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub base_path: String,
    pub normalized_url: String,
}

impl ListenEndpoint {
    /// Host used for binding a TCP socket. Wildcards map to all IPv4 interfaces.
    pub fn bind_host(&self) -> String {
        match self.host.as_str() {
            "+" | "*" | "0.0.0.0" => "0.0.0.0".to_string(),
            "localhost" => "127.0.0.1".to_string(),
            host if host.starts_with('[') && host.ends_with(']') => {
                host[1..host.len() - 1].to_string()
            }
            host => host.to_string(),
        }
    }
}

/// Parse and validate `http://host:port[/base/]`.
pub fn parse_listen_url(value: &str) -> Result<ListenEndpoint, String> {
    let text = normalize_listen_url(value);
    if text.is_empty() {
        return Err("不能为空，例如 http://0.0.0.0:7777/".to_string());
    }
    let lower = text.to_ascii_lowercase();
    let (scheme, rest) = if lower.starts_with("http://") {
        ("http", &text["http://".len()..])
    } else if lower.starts_with("https://") {
        return Err("Rust 版当前只支持 http://（HTTPS 可由反向代理终止）".to_string());
    } else {
        return Err("必须以 http:// 开头".to_string());
    };
    let path_index = rest.find('/');
    let authority = path_index.map_or(rest, |index| &rest[..index]);
    if authority.is_empty() {
        return Err("缺少主机名与端口".to_string());
    }
    let Some(colon) = authority.rfind(':') else {
        return Err("缺少端口号，例如 :7777".to_string());
    };
    if colon == 0 {
        return Err("缺少端口号，例如 :7777".to_string());
    }
    let host = authority[..colon].trim();
    let port_text = authority[colon + 1..].trim();
    if host.is_empty() {
        return Err("缺少主机名".to_string());
    }
    let port = port_text
        .parse::<u16>()
        .ok()
        .filter(|port| *port >= 1)
        .ok_or_else(|| "端口号必须是 1 - 65535 的整数".to_string())?;
    let mut base_path = path_index.map_or("/", |index| &rest[index..]).to_string();
    if !base_path.starts_with('/') {
        base_path.insert(0, '/');
    }
    if !base_path.ends_with('/') {
        base_path.push('/');
    }
    Ok(ListenEndpoint {
        scheme: scheme.to_string(),
        host: host.to_string(),
        port,
        base_path,
        normalized_url: text,
    })
}

/// Split comma/semicolon/pipe-separated configuration lists.
pub fn split_list(value: &str) -> Vec<String> {
    value
        .split([',', ';', '|'])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(ToString::to_string)
        .collect()
}

#[derive(Debug, Clone)]
pub struct GatewayConfig {
    pub listen_url: String,
    pub resource_root: String,
    pub resource_root_full_path: PathBuf,
    pub resource_root_notice: String,
    pub allow_origin: String,
    pub access_code: String,
    pub max_concurrent: i32,
    pub artificial_delay_ms: i32,
    pub max_batch_frames: i32,
    pub packages_root: String,
    pub packages_root_full_path: PathBuf,
    pub index_ignore_dirs: Vec<String>,
    pub index_max_package_bytes: i64,
    pub index_build_zip: bool,
    pub index_hash_assets: bool,
    pub index_incremental_hash: bool,
    pub index_shard_manifest: bool,
    pub build_index: bool,
    pub index_only: Vec<String>,
    pub index_out_dir: String,
    pub index_out_dir_full_path: PathBuf,
    pub config_file_path: PathBuf,
    pub show_help: bool,
    pub warnings: Vec<String>,
}

impl Default for GatewayConfig {
    fn default() -> Self {
        Self {
            listen_url: DEFAULT_LISTEN_URL.to_string(),
            resource_root: DEFAULT_RESOURCE_ROOT.to_string(),
            resource_root_full_path: PathBuf::new(),
            resource_root_notice: String::new(),
            allow_origin: "*".to_string(),
            access_code: String::new(),
            max_concurrent: DEFAULT_MAX_CONCURRENT,
            artificial_delay_ms: 0,
            max_batch_frames: DEFAULT_MAX_BATCH_FRAMES,
            packages_root: DEFAULT_PACKAGES_ROOT.to_string(),
            packages_root_full_path: PathBuf::new(),
            index_ignore_dirs: Vec::new(),
            index_max_package_bytes: DEFAULT_MAX_PACKAGE_MB * 1024 * 1024,
            index_build_zip: false,
            index_hash_assets: true,
            index_incremental_hash: true,
            index_shard_manifest: true,
            build_index: false,
            index_only: Vec::new(),
            index_out_dir: String::new(),
            index_out_dir_full_path: PathBuf::new(),
            config_file_path: PathBuf::new(),
            show_help: false,
            warnings: Vec::new(),
        }
    }
}

impl GatewayConfig {
    pub fn default_ini() -> &'static str {
        default_ini()
    }

    pub fn access_code_enabled(&self) -> bool {
        !self.access_code.trim().is_empty()
    }

    pub fn load(config_path: &Path, args: &[String]) -> Self {
        Self::load_with_base(config_path, args, &exe_dir())
    }

    pub fn load_with_base(config_path: &Path, args: &[String], base_dir: &Path) -> Self {
        let mut config = Self {
            config_file_path: config_path.to_path_buf(),
            ..Self::default()
        };

        let ini = IniDocument::load(config_path);
        config.listen_url = ini.get_string("Gateway", "ListenUrl", &config.listen_url);
        config.resource_root = ini.get_string("Gateway", "ResourceRoot", &config.resource_root);
        config.allow_origin = ini.get_string("Gateway", "AllowOrigin", &config.allow_origin);
        config.access_code = ini.get_string("Gateway", "AccessCode", &config.access_code);
        config.max_concurrent = ini.get_i32("Gateway", "MaxConcurrent", config.max_concurrent);
        config.artificial_delay_ms =
            ini.get_i32("Gateway", "ArtificialDelayMs", config.artificial_delay_ms);
        config.max_batch_frames = ini.get_i32("Gateway", "MaxBatchFrames", config.max_batch_frames);
        config.packages_root = ini.get_string("Packages", "PackagesRoot", &config.packages_root);
        let max_package_mb = ini.get_i64("Packages", "MaxPackageMB", DEFAULT_MAX_PACKAGE_MB);
        config.index_max_package_bytes = max_package_mb.saturating_mul(1024 * 1024);
        config.index_build_zip = ini.get_bool("Packages", "BuildZip", false);
        config.index_hash_assets = ini.get_bool("Packages", "HashAssets", true);
        config.index_incremental_hash = ini.get_bool("Packages", "IncrementalHash", true);
        config.index_shard_manifest = ini.get_bool("Packages", "ShardedManifest", true);
        config.index_ignore_dirs = split_list(&ini.get_string("Packages", "IgnoreDirs", ""));

        if config.max_concurrent <= 0 {
            config.max_concurrent = DEFAULT_MAX_CONCURRENT;
        }
        if config.artificial_delay_ms < 0 {
            config.artificial_delay_ms = 0;
        } else if config.artificial_delay_ms > MAX_ARTIFICIAL_DELAY_MS {
            config.warnings.push(format!(
                "ArtificialDelayMs={} 超过上限，已按 {} ms 处理",
                config.artificial_delay_ms, MAX_ARTIFICIAL_DELAY_MS
            ));
            config.artificial_delay_ms = MAX_ARTIFICIAL_DELAY_MS;
        }
        if config.max_batch_frames <= 0 {
            config.max_batch_frames = DEFAULT_MAX_BATCH_FRAMES;
        } else if config.max_batch_frames > HARD_MAX_BATCH_FRAMES {
            config.warnings.push(format!(
                "MaxBatchFrames={} 超过上限，已按 {} 处理",
                config.max_batch_frames, HARD_MAX_BATCH_FRAMES
            ));
            config.max_batch_frames = HARD_MAX_BATCH_FRAMES;
        }
        if config.packages_root.trim().is_empty() {
            config.packages_root = DEFAULT_PACKAGES_ROOT.to_string();
        }

        config.apply_command_line(args);
        config.resolve_paths(base_dir);
        config
    }

    pub fn apply_command_line(&mut self, args: &[String]) {
        let mut index = 0;
        while index < args.len() {
            let token = &args[index];
            if token.is_empty() {
                index += 1;
                continue;
            }
            if token.eq_ignore_ascii_case("--help")
                || token.eq_ignore_ascii_case("-h")
                || token == "/?"
            {
                self.show_help = true;
                index += 1;
                continue;
            }

            let mut name = token.as_str();
            let mut value: Option<&str> = None;
            if token.starts_with("--") {
                if let Some(equal) = token.find('=') {
                    if equal > 2 {
                        name = &token[..equal];
                        value = Some(&token[equal + 1..]);
                    }
                }
            }
            let is_value_option = [
                "--url",
                "--root",
                "--code",
                "--origin",
                "--max-concurrent",
                "--delay",
                "--max-batch-frames",
                "--config",
                "--packages-root",
                "--index-out",
                "--index-only",
            ]
            .iter()
            .any(|option| name.eq_ignore_ascii_case(option));
            if value.is_none() && is_value_option && index + 1 < args.len() {
                value = Some(args[index + 1].as_str());
                index += 1;
            }

            if name.eq_ignore_ascii_case("--url") {
                if let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) {
                    self.listen_url = value.to_string();
                }
            } else if name.eq_ignore_ascii_case("--root") {
                if let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) {
                    self.resource_root = value.to_string();
                }
            } else if name.eq_ignore_ascii_case("--code") {
                self.access_code = value.unwrap_or("").trim().to_string();
            } else if name.eq_ignore_ascii_case("--origin") {
                self.allow_origin = value.unwrap_or("").trim().to_string();
            } else if name.eq_ignore_ascii_case("--max-concurrent") {
                match value.and_then(|value| value.trim().parse::<i32>().ok()) {
                    Some(parsed) if parsed > 0 => self.max_concurrent = parsed,
                    _ => self.warnings.push(format!(
                        "命令行参数 --max-concurrent 的值无效：{}",
                        value.unwrap_or("(空)")
                    )),
                }
            } else if name.eq_ignore_ascii_case("--delay") {
                match value.and_then(|value| value.trim().parse::<i32>().ok()) {
                    Some(parsed) if parsed >= 0 => {
                        self.artificial_delay_ms = parsed.min(MAX_ARTIFICIAL_DELAY_MS);
                    }
                    _ => self.warnings.push(format!(
                        "命令行参数 --delay 的值无效：{}",
                        value.unwrap_or("(空)")
                    )),
                }
            } else if name.eq_ignore_ascii_case("--max-batch-frames") {
                match value.and_then(|value| value.trim().parse::<i32>().ok()) {
                    Some(parsed) if parsed > 0 => {
                        self.max_batch_frames = parsed.min(HARD_MAX_BATCH_FRAMES);
                    }
                    _ => self.warnings.push(format!(
                        "命令行参数 --max-batch-frames 的值无效：{}",
                        value.unwrap_or("(空)")
                    )),
                }
            } else if name.eq_ignore_ascii_case("--config")
                || name.eq_ignore_ascii_case("--console")
                || name.eq_ignore_ascii_case("--headless")
                || name.eq_ignore_ascii_case("--gui")
            {
                // Handled by the entry point / config path resolution.
            } else if name.eq_ignore_ascii_case("--packages-root") {
                if let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) {
                    self.packages_root = value.to_string();
                }
            } else if name.eq_ignore_ascii_case("--build-index") {
                self.build_index = true;
            } else if name.eq_ignore_ascii_case("--index-zip") {
                self.index_build_zip = true;
            } else if name.eq_ignore_ascii_case("--index-out") {
                self.index_out_dir = value.unwrap_or("").trim().to_string();
            } else if name.eq_ignore_ascii_case("--index-only") {
                self.index_only = split_list(value.unwrap_or(""));
            } else {
                self.warnings.push(format!("忽略未知命令行参数：{}", token));
            }
            index += 1;
        }
    }

    fn resolve_paths(&mut self, base_dir: &Path) {
        self.resource_root_full_path = self.resolve_resource_root(base_dir);
        self.resolve_packages_paths(base_dir);
    }

    fn resolve_resource_root(&mut self, base_dir: &Path) -> PathBuf {
        let configured = if self.resource_root.trim().is_empty() {
            DEFAULT_RESOURCE_ROOT
        } else {
            self.resource_root.trim()
        };
        let mut resolved = make_absolute(Path::new(configured), base_dir);
        self.resource_root_notice.clear();

        if !resolved.is_dir() {
            let leaf = last_segment(configured);
            if !leaf.is_empty() {
                let mut current = base_dir.to_path_buf();
                for _ in 0..4 {
                    let Some(parent) = current.parent() else {
                        break;
                    };
                    current = parent.to_path_buf();
                    let candidate = make_absolute(&current.join(&leaf), base_dir);
                    if candidate.is_dir() {
                        self.resource_root_notice = format!(
                            "配置的资源目录 {} 不存在，已改用上级目录中的同名目录：{}",
                            resolved.display(),
                            candidate.display()
                        );
                        resolved = candidate;
                        break;
                    }
                }
            }
        }
        if !resolved.is_dir() {
            self.resource_root_notice = format!(
                "资源目录不存在：{}（所有 /api/file/ 请求都会返回 404，请检查 ResourceRoot 或 --root）",
                resolved.display()
            );
        }
        resolved
    }

    fn resolve_packages_paths(&mut self, base_dir: &Path) {
        let configured = if self.packages_root.trim().is_empty() {
            DEFAULT_PACKAGES_ROOT
        } else {
            self.packages_root.trim()
        };
        let root = if self.resource_root_full_path.as_os_str().is_empty() {
            base_dir.to_path_buf()
        } else {
            self.resource_root_full_path.clone()
        };
        self.packages_root_full_path = make_absolute(Path::new(configured), &root);

        if self.index_out_dir.trim().is_empty() {
            self.index_out_dir_full_path = self.packages_root_full_path.clone();
        } else {
            self.index_out_dir_full_path =
                make_absolute(Path::new(self.index_out_dir.trim()), base_dir);
        }
    }
}

fn last_segment(value: &str) -> String {
    let trimmed = value.trim().trim_end_matches(['\\', '/']);
    let segment = trimmed
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    if segment == "." || segment == ".." || segment.contains(':') {
        String::new()
    } else {
        segment
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct GatewaySettings {
    pub listen_url: String,
    pub resource_root: String,
    pub allow_origin: String,
    pub access_code: String,
    pub max_concurrent: i32,
    pub artificial_delay_ms: i32,
    pub max_batch_frames: i32,
    pub packages_root: String,
    pub ignore_dirs: String,
    pub max_package_mb: i32,
    pub build_zip: bool,
    pub hash_assets: bool,
    pub incremental_hash: bool,
    pub shard_manifest: bool,
}

impl Default for GatewaySettings {
    fn default() -> Self {
        Self {
            listen_url: DEFAULT_LISTEN_URL.to_string(),
            resource_root: DEFAULT_RESOURCE_ROOT.to_string(),
            allow_origin: "*".to_string(),
            access_code: String::new(),
            max_concurrent: DEFAULT_MAX_CONCURRENT,
            artificial_delay_ms: 0,
            max_batch_frames: DEFAULT_MAX_BATCH_FRAMES,
            packages_root: DEFAULT_PACKAGES_ROOT.to_string(),
            ignore_dirs: String::new(),
            max_package_mb: DEFAULT_MAX_PACKAGE_MB as i32,
            build_zip: false,
            hash_assets: true,
            incremental_hash: true,
            shard_manifest: true,
        }
    }
}

impl GatewaySettings {
    pub fn load(path: &Path) -> Self {
        let mut settings = Self::default();
        let ini = IniDocument::load(path);
        settings.listen_url = ini.get_string("Gateway", "ListenUrl", &settings.listen_url);
        settings.resource_root = ini.get_string("Gateway", "ResourceRoot", &settings.resource_root);
        settings.allow_origin = ini.get_string("Gateway", "AllowOrigin", &settings.allow_origin);
        settings.access_code = ini.get_string("Gateway", "AccessCode", &settings.access_code);
        settings.max_concurrent = ini.get_i32("Gateway", "MaxConcurrent", settings.max_concurrent);
        settings.artificial_delay_ms =
            ini.get_i32("Gateway", "ArtificialDelayMs", settings.artificial_delay_ms);
        settings.max_batch_frames =
            ini.get_i32("Gateway", "MaxBatchFrames", settings.max_batch_frames);
        settings.packages_root =
            ini.get_string("Packages", "PackagesRoot", &settings.packages_root);
        settings.max_package_mb = ini
            .get_i64("Packages", "MaxPackageMB", settings.max_package_mb as i64)
            .clamp(1, 65_536) as i32;
        settings.build_zip = ini.get_bool("Packages", "BuildZip", settings.build_zip);
        settings.hash_assets = ini.get_bool("Packages", "HashAssets", settings.hash_assets);
        settings.incremental_hash =
            ini.get_bool("Packages", "IncrementalHash", settings.incremental_hash);
        settings.shard_manifest =
            ini.get_bool("Packages", "ShardedManifest", settings.shard_manifest);
        settings.ignore_dirs = ini.get_string("Packages", "IgnoreDirs", &settings.ignore_dirs);
        settings
    }

    fn trim_all(&self) -> Self {
        let mut copy = self.clone();
        copy.listen_url = copy.listen_url.trim().to_string();
        copy.resource_root = copy.resource_root.trim().to_string();
        copy.allow_origin = copy.allow_origin.trim().to_string();
        copy.access_code = copy.access_code.trim().to_string();
        copy.packages_root = copy.packages_root.trim().to_string();
        copy.ignore_dirs = copy.ignore_dirs.trim().to_string();
        copy
    }

    pub fn is_dirty(&self, saved: &Self) -> bool {
        self.trim_all() != saved.trim_all()
    }

    pub fn validate(&self) -> Vec<String> {
        let mut errors = Vec::new();
        if let Err(error) = parse_listen_url(&self.listen_url) {
            errors.push(format!("监听地址无效：{error}"));
        }
        if self.resource_root.trim().is_empty() {
            errors.push("资源根目录不能为空（例：..\\ClientData）。".to_string());
        }
        if self.packages_root.trim().is_empty() {
            errors.push("资源包目录不能为空（例：Packages）。".to_string());
        }
        if !(1..=1024).contains(&self.max_concurrent) {
            errors.push("最大并发必须在 1 - 1024 之间。".to_string());
        }
        if !(0..=MAX_ARTIFICIAL_DELAY_MS).contains(&self.artificial_delay_ms) {
            errors.push("人工延迟必须在 0 - 60000 毫秒之间。".to_string());
        }
        if !(1..=HARD_MAX_BATCH_FRAMES).contains(&self.max_batch_frames) {
            errors.push("批量帧上限必须在 1 - 4096 之间。".to_string());
        }
        if !(1..=65_536).contains(&self.max_package_mb) {
            errors.push("单包上限必须在 1 - 65536 MB 之间。".to_string());
        }
        errors
    }

    pub fn service_change_names(&self, other: &Self) -> Vec<&'static str> {
        let mut names = Vec::new();
        if self.listen_url.trim() != other.listen_url.trim() {
            names.push("监听地址");
        }
        if self.resource_root.trim() != other.resource_root.trim() {
            names.push("资源根目录");
        }
        if self.allow_origin.trim() != other.allow_origin.trim() {
            names.push("允许来源");
        }
        if self.access_code.trim() != other.access_code.trim() {
            names.push("访问码");
        }
        if self.max_concurrent != other.max_concurrent {
            names.push("最大并发");
        }
        if self.artificial_delay_ms != other.artificial_delay_ms {
            names.push("人工延迟");
        }
        if self.max_batch_frames != other.max_batch_frames {
            names.push("批量帧上限");
        }
        names
    }

    pub fn package_change_names(&self, other: &Self) -> Vec<&'static str> {
        let mut names = Vec::new();
        if self.packages_root.trim() != other.packages_root.trim() {
            names.push("资源包目录");
        }
        if self.ignore_dirs.trim() != other.ignore_dirs.trim() {
            names.push("忽略目录");
        }
        if self.max_package_mb != other.max_package_mb {
            names.push("单包上限");
        }
        if self.build_zip != other.build_zip {
            names.push("打包 zip");
        }
        if self.hash_assets != other.hash_assets {
            names.push("内容哈希");
        }
        if self.incremental_hash != other.incremental_hash {
            names.push("增量哈希");
        }
        if self.shard_manifest != other.shard_manifest {
            names.push("分片清单");
        }
        names
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let errors = self.validate();
        if !errors.is_empty() {
            return Err(errors.join("\n"));
        }
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
        }
        if !path.exists() {
            fs::write(path, default_ini()).map_err(|error| error.to_string())?;
        }
        let entries = vec![
            IniEntry::new(
                "Gateway",
                "ListenUrl",
                normalize_listen_url(&self.listen_url),
            ),
            IniEntry::new("Gateway", "ResourceRoot", self.resource_root.trim()),
            IniEntry::new("Gateway", "AllowOrigin", self.allow_origin.trim()),
            IniEntry::new("Gateway", "AccessCode", self.access_code.trim()),
            IniEntry::new("Gateway", "MaxConcurrent", self.max_concurrent.to_string()),
            IniEntry::new(
                "Gateway",
                "ArtificialDelayMs",
                self.artificial_delay_ms.to_string(),
            ),
            IniEntry::new(
                "Gateway",
                "MaxBatchFrames",
                self.max_batch_frames.to_string(),
            ),
            IniEntry::new("Packages", "PackagesRoot", self.packages_root.trim()),
            IniEntry::new("Packages", "IgnoreDirs", self.ignore_dirs.trim()),
            IniEntry::new("Packages", "MaxPackageMB", self.max_package_mb.to_string()),
            IniEntry::new(
                "Packages",
                "BuildZip",
                if self.build_zip { "1" } else { "0" },
            ),
            IniEntry::new(
                "Packages",
                "HashAssets",
                if self.hash_assets { "1" } else { "0" },
            ),
            IniEntry::new(
                "Packages",
                "IncrementalHash",
                if self.incremental_hash { "1" } else { "0" },
            ),
            IniEntry::new(
                "Packages",
                "ShardedManifest",
                if self.shard_manifest { "1" } else { "0" },
            ),
        ];
        update_ini_file(path, &entries).map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listen_url_validation_and_normalization() {
        assert_eq!(
            normalize_listen_url("http://127.0.0.1:7777"),
            "http://127.0.0.1:7777/"
        );
        let endpoint = parse_listen_url("http://0.0.0.0:7777/").unwrap();
        assert_eq!(endpoint.bind_host(), "0.0.0.0");
        assert_eq!(endpoint.port, 7777);
        assert!(parse_listen_url("https://127.0.0.1:7777/").is_err());
        assert!(parse_listen_url("http://127.0.0.1/").is_err());
        assert!(parse_listen_url("http://+:7780/gw/").is_ok());
        assert_eq!(
            parse_listen_url("http://+:7780/gw/").unwrap().base_path,
            "/gw/"
        );
    }

    #[test]
    fn command_line_overrides_ini_and_clamps() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        fs::write(
            base.join("x.ini"),
            "[Gateway]\nListenUrl=http://127.0.0.1:7000/\nMaxConcurrent=2\nArtificialDelayMs=-1\n[Packages]\nHashAssets=0\n",
        )
        .unwrap();
        fs::create_dir_all(base.join("res")).unwrap();
        let args: Vec<String> = [
            "--root=res",
            "--code",
            "secret",
            "--delay",
            "999999",
            "--max-batch-frames",
            "999999",
            "--max-concurrent=8",
            "--packages-root",
            "pkgs",
        ]
        .iter()
        .map(|value| value.to_string())
        .collect();
        let config = GatewayConfig::load_with_base(&base.join("x.ini"), &args, base);
        assert_eq!(config.listen_url, "http://127.0.0.1:7000/");
        assert_eq!(config.access_code, "secret");
        assert_eq!(config.max_concurrent, 8);
        assert_eq!(config.artificial_delay_ms, MAX_ARTIFICIAL_DELAY_MS);
        assert_eq!(config.max_batch_frames, HARD_MAX_BATCH_FRAMES);
        assert!(!config.index_hash_assets);
        assert_eq!(config.resource_root_full_path, base.join("res"));
        assert_eq!(config.packages_root_full_path, base.join("res/pkgs"));
        assert_eq!(config.index_out_dir_full_path, base.join("res/pkgs"));
    }

    #[test]
    fn resource_root_falls_back_to_named_parent_directory() {
        let dir = tempfile::tempdir().unwrap();
        let build = dir.path().join("Build");
        let exe_dir = build.join("MicroGateway/Debug");
        fs::create_dir_all(&exe_dir).unwrap();
        fs::create_dir_all(build.join("ClientData")).unwrap();
        let config = GatewayConfig::load_with_base(&exe_dir.join("missing.ini"), &[], &exe_dir);
        assert_eq!(config.resource_root_full_path, build.join("ClientData"));
        assert!(config.resource_root_notice.contains("同名目录"));
    }

    #[test]
    fn settings_save_preserves_comments_and_roundtrips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("MicroGateway.ini");
        let settings = GatewaySettings {
            listen_url: "http://127.0.0.1:7001".to_string(),
            max_concurrent: 32,
            max_package_mb: 64,
            build_zip: true,
            ..GatewaySettings::default()
        };
        settings.save(&path).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("ListenUrl=http://127.0.0.1:7001/"));
        assert!(text.contains("; 监听地址"));
        let loaded = GatewaySettings::load(&path);
        assert_eq!(loaded.listen_url, "http://127.0.0.1:7001/");
        assert_eq!(loaded.max_concurrent, 32);
        assert!(loaded.build_zip);
    }
}
