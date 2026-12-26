//! PList 清单格式、路径安全校验、配置持久化与差异比较。

use base64::Engine;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

pub const PATCH_FILE_NAME: &str = "PList.gz";
pub const INTEGRITY_FILE_NAME: &str = "PList.integrity.json";
pub const RELEASE_POINTER_FILE: &str = "PList.release.json";
pub const RELEASE_MANIFEST_DIR: &str = "releases";
pub const CONTENT_OBJECTS_DIR: &str = "objects";
pub const STAGING_DIRECTORY_NAME: &str = "_staging";
pub const EXCLUDE_LIST: &[&str] = &["Thumbs.db"];
pub const INTEGRITY_VERSION: u32 = 1;
pub const RELEASE_VERSION: u32 = 2;

/// 对应 C# `FileInformation`（PList 中每条记录）。
#[derive(Clone, Debug, Default)]
pub struct FileInformation {
    pub file_name: String,
    pub length: i32,
    pub compressed: i32,
    /// .NET `DateTime.ToBinary()` 值。
    pub creation: i64,
    /// 未压缩文件内容的 SHA-256（小写十六进制）。旧版二进制 PList 不保存该字段，
    /// 由同目录的 `PList.integrity.json` 附加；没有附带清单时为空串并按旧格式兼容。
    pub sha256: String,
}

impl FileInformation {
    pub fn read(r: &mut Cursor) -> Result<Self, String> {
        let file_name = r.read_cs_string()?;
        let length = r.read_i32()?;
        let compressed = r.read_i32()?;
        let creation = r.read_i64()?;
        Ok(Self {
            file_name,
            length,
            compressed,
            creation,
            sha256: String::new(),
        })
    }

    pub fn write(&self, w: &mut Vec<u8>) {
        write_cs_string(w, &self.file_name);
        w.extend_from_slice(&self.length.to_le_bytes());
        w.extend_from_slice(&self.compressed.to_le_bytes());
        w.extend_from_slice(&self.creation.to_le_bytes());
    }
}

#[derive(Clone, Debug)]
pub struct PListFile {
    pub path: String,
    pub length: i64,
}

#[derive(Clone, Debug, Default)]
pub struct PatchCompareResult {
    pub added: Vec<PListFile>,
    pub changed: Vec<PListFile>,
    pub unchanged: Vec<PListFile>,
    pub deleted: Vec<PListFile>,
}

impl PatchCompareResult {
    pub fn upload_count(&self) -> usize {
        self.added.len() + self.changed.len()
    }
    pub fn upload_bytes(&self) -> i64 {
        self.added.iter().map(|f| f.length).sum::<i64>()
            + self.changed.iter().map(|f| f.length).sum::<i64>()
    }
}

/// 解析 PList.gz（实际为未压缩的 C# BinaryWriter 流）。
pub fn parse_plist(bytes: &[u8]) -> Result<Vec<FileInformation>, String> {
    let mut r = Cursor::new(bytes);
    let count = r.read_i32()?;
    if !(0..=5_000_000).contains(&count) {
        return Err(format!("PList 条目数异常：{count}"));
    }
    let mut list = Vec::with_capacity(count as usize);
    for _ in 0..count {
        list.push(FileInformation::read(&mut r)?);
    }
    Ok(list)
}

/// 序列化 PList 字节。
pub fn write_plist(list: &[FileInformation]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(list.len() as i32).to_le_bytes());
    for item in list {
        item.write(&mut out);
    }
    out
}

/// 扫描本地客户端目录生成文件清单（排除 ExcludeList）。
pub fn scan_local_files(client_root: &Path) -> Result<Vec<FileInformation>, String> {
    let mut list = Vec::new();
    walk_dir(client_root, client_root, &mut list)?;
    Ok(list)
}

fn walk_dir(root: &Path, dir: &Path, out: &mut Vec<FileInformation>) -> Result<(), String> {
    let entries =
        std::fs::read_dir(dir).map_err(|e| format!("无法读取目录 {}：{e}", dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk_dir(root, &path, out)?;
        } else if path.is_file() {
            let relative = path
                .strip_prefix(root)
                .map_err(|e| format!("相对路径失败：{e}"))?
                .to_string_lossy()
                .replace('\\', "/");
            if in_exclude_list(&relative) {
                continue;
            }
            let meta = entry.metadata().ok();
            let length = meta.as_ref().map(|m| m.len() as i32).unwrap_or(0);
            let creation = meta
                .and_then(|m| m.modified().ok())
                .map(dotnet_ticks_from_system_time)
                .unwrap_or(0);
            let sha256 = sha256_file(&path)?;
            out.push(FileInformation {
                file_name: relative,
                length,
                compressed: 0,
                creation,
                sha256,
            });
        }
    }
    Ok(())
}

/// 对文件内容计算 SHA-256（小写十六进制）。大文件按 64KB 分块读取，避免整文件进内存。
pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = File::open(path)
        .map_err(|e| format!("读取文件 {} 计算哈希失败：{e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)
            .map_err(|e| format!("读取文件 {} 计算哈希失败：{e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex_lower(&hasher.finalize()))
}

/// 对内存字节计算 SHA-256（小写十六进制）。
pub fn sha256_bytes(bytes: &[u8]) -> String {
    hex_lower(&Sha256::digest(bytes))
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// 把系统时间转成 .NET DateTime.ToBinary()（UTC ticks，100ns 自 0001-01-01）。
pub fn dotnet_ticks_from_system_time(t: std::time::SystemTime) -> i64 {
    const TICKS_PER_SEC: i64 = 10_000_000;
    const UNIX_EPOCH_TICKS: i64 = 621_355_968_000_000_000;
    match t.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => {
            UNIX_EPOCH_TICKS
                + (d.as_secs() as i64) * TICKS_PER_SEC
                + (d.subsec_nanos() as i64) / 100
        }
        Err(_) => UNIX_EPOCH_TICKS,
    }
}

pub fn in_exclude_list(file_name: &str) -> bool {
    let normalized = file_name.replace('\\', "/");
    EXCLUDE_LIST
        .iter()
        .any(|item| normalized.to_lowercase().ends_with(&item.to_lowercase()))
}

/// 比较本地清单与远端旧清单，生成上传/删除/未变计划。
pub fn compare(old: &[FileInformation], new: &[FileInformation]) -> PatchCompareResult {
    let mut result = PatchCompareResult::default();
    let old_by_name: HashMap<String, &FileInformation> = old
        .iter()
        .map(|f| (f.file_name.replace('\\', "/").to_lowercase(), f))
        .collect();
    let mut new_names = std::collections::HashSet::new();
    for info in new {
        if in_exclude_list(&info.file_name) {
            continue;
        }
        let path = info.file_name.replace('\\', "/");
        new_names.insert(path.to_lowercase());
        let item = PListFile {
            path: path.clone(),
            length: info.length as i64,
        };
        match old_by_name.get(&path.to_lowercase()) {
            None => result.added.push(item),
            Some(prev) if !same_file_content(prev, info) => {
                result.changed.push(item)
            }
            Some(_) => result.unchanged.push(item),
        }
    }
    for info in old {
        let path = info.file_name.replace('\\', "/");
        if !new_names.contains(&path.to_lowercase()) && !in_exclude_list(&path) {
            result.deleted.push(PListFile {
                path,
                length: info.length as i64,
            });
        }
    }
    result
}

/// 新旧清单是否表示相同内容。新清单来自本地扫描时总带 SHA-256，因此与旧格式
/// （无哈希）比较会判为 changed，迫使远端完成一次升级；两端都没有哈希时才退回
/// 旧版“长度 + 修改时间”语义，以保持旧 PList 格式和既有单测兼容。
fn same_file_content(old: &FileInformation, new: &FileInformation) -> bool {
    if !new.sha256.is_empty() {
        return !old.sha256.is_empty() && old.sha256.eq_ignore_ascii_case(&new.sha256);
    }
    old.length == new.length && old.creation == new.creation
}

fn is_reserved_windows_device_name(segment: &str) -> bool {
    let stem = segment.split('.').next().unwrap_or("").trim_end_matches([' ', '.']);
    let upper = stem.to_ascii_uppercase();
    matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || upper.strip_prefix("COM").map(|n| n.len() == 1 && matches!(n.as_bytes()[0], b'1'..=b'9')).unwrap_or(false)
        || upper.strip_prefix("LPT").map(|n| n.len() == 1 && matches!(n.as_bytes()[0], b'1'..=b'9')).unwrap_or(false)
}

/// 规范化并校验清单/临时文件相对路径。拒绝空路径、绝对路径、盘符/ADS、`..`、
/// 控制字符、通配符、Windows 保留设备名以及结尾空格/点；合法时统一为 `/` 分隔。
pub fn safe_relative_path(raw: &str) -> Option<String> {
    if raw.trim().is_empty() || raw.contains('\0') {
        return None;
    }
    let normalized = raw.replace('\\', "/");
    if normalized.starts_with('/') || Path::new(&normalized).is_absolute() {
        return None;
    }
    let mut segments = Vec::new();
    for segment in normalized.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            return None;
        }
        if segment
            .chars()
            .any(|c| matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') || (c as u32) < 32)
        {
            return None;
        }
        if segment.ends_with(' ') || segment.ends_with('.') || is_reserved_windows_device_name(segment) {
            return None;
        }
        segments.push(segment);
    }
    if segments.is_empty() {
        return None;
    }
    Some(segments.join("/"))
}

/// 在下载、发布、清理任何远端文件前校验整份 PList，避免一个恶意条目触发副作用。
pub fn validate_manifest_paths(list: &[FileInformation]) -> Result<(), String> {
    for info in list {
        if safe_relative_path(&info.file_name).is_none() {
            return Err(format!("PList 包含不安全的文件路径：{:?}", info.file_name));
        }
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct IntegrityFile {
    pub sha256: String,
    pub length: i64,
}

/// 与旧版二进制 `PList.gz` 并列发布的 SHA-256 清单。旧客户端可忽略它；
/// 新版管理工具用它校验内容、绑定 PList 版本，并按配置验证 Ed25519 签名。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IntegrityManifest {
    pub version: u32,
    pub plist_sha256: String,
    pub files: BTreeMap<String, IntegrityFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
}

fn is_valid_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn integrity_key(info: &FileInformation) -> Result<String, String> {
    safe_relative_path(&info.file_name)
        .map(|path| path.to_lowercase())
        .ok_or_else(|| format!("PList 文件路径不能写入完整性清单：{:?}", info.file_name))
}

pub fn build_integrity_manifest(
    list: &[FileInformation],
    plist_bytes: &[u8],
) -> Result<IntegrityManifest, String> {
    let mut files = BTreeMap::new();
    for info in list {
        let key = integrity_key(info)?;
        if !is_valid_sha256(&info.sha256) {
            return Err(format!("文件 {} 缺少有效的 SHA-256，无法生成完整性清单", info.file_name));
        }
        if files.insert(key.clone(), IntegrityFile {
            sha256: info.sha256.to_ascii_lowercase(),
            length: info.length as i64,
        }).is_some() {
            return Err(format!("完整性清单存在大小写冲突或重复路径：{key}"));
        }
    }
    Ok(IntegrityManifest {
        version: INTEGRITY_VERSION,
        plist_sha256: sha256_bytes(plist_bytes),
        files,
        signature: None,
    })
}

impl IntegrityManifest {
    /// 签名/验签使用的确定性字节串；不包含 signature 本身。
    pub fn signing_payload(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"RUSTCRYSTAL-PATCH-MANIFEST-V1\n");
        out.extend_from_slice(self.plist_sha256.to_ascii_lowercase().as_bytes());
        out.push(b'\n');
        for (path, entry) in &self.files {
            out.extend_from_slice(path.as_bytes());
            out.push(b'\t');
            out.extend_from_slice(entry.sha256.to_ascii_lowercase().as_bytes());
            out.push(b'\t');
            out.extend_from_slice(entry.length.to_string().as_bytes());
            out.push(b'\n');
        }
        out
    }

    /// 用 32 字节 Ed25519 私钥种子签名；文本可为 64 位十六进制或 Base64。
    pub fn sign(&mut self, private_key: &str) -> Result<(), String> {
        let seed = decode_key_32(private_key)?;
        let key = SigningKey::from_bytes(&seed);
        let signature: Signature = key.sign(&self.signing_payload());
        self.signature = Some(base64::engine::general_purpose::STANDARD.encode(signature.to_bytes()));
        Ok(())
    }

    /// 用 32 字节 Ed25519 公钥验签；公钥缺少、签名缺失或被篡改都返回错误。
    pub fn verify_signature(&self, public_key: &str) -> Result<(), String> {
        let bytes = decode_key_32(public_key)?;
        let key = VerifyingKey::from_bytes(&bytes)
            .map_err(|e| format!("验签公钥格式无效：{e}"))?;
        let signature_text = self.signature.as_deref()
            .ok_or_else(|| "完整性清单未签名，但已配置验签公钥".to_string())?;
        let signature_bytes = base64::engine::general_purpose::STANDARD
            .decode(signature_text)
            .map_err(|e| format!("签名不是有效的 Base64：{e}"))?;
        let signature = Signature::from_slice(&signature_bytes)
            .map_err(|e| format!("签名长度无效：{e}"))?;
        key.verify(&self.signing_payload(), &signature)
            .map_err(|_| "完整性清单签名校验失败：内容或签名已被篡改".to_string())
    }
}

fn decode_key_32(raw: &str) -> Result<[u8; 32], String> {
    let text = raw.trim();
    let bytes = if text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit()) {
        let mut bytes = Vec::with_capacity(32);
        for pair in text.as_bytes().chunks(2) {
            let hex = std::str::from_utf8(pair).map_err(|_| "密钥含非法字符".to_string())?;
            bytes.push(u8::from_str_radix(hex, 16).map_err(|_| "密钥十六进制格式无效".to_string())?);
        }
        bytes
    } else {
        base64::engine::general_purpose::STANDARD
            .decode(text)
            .map_err(|_| "密钥必须是 32 字节 Ed25519 密钥的 Base64 或 64 位十六进制文本".to_string())?
    };
    bytes.try_into().map_err(|_| "密钥长度必须为 32 字节".to_string())
}

/// 从私钥推导 Base64 公钥，供配置管理/测试使用。
pub fn derive_public_key(private_key: &str) -> Result<String, String> {
    let seed = decode_key_32(private_key)?;
    let key = SigningKey::from_bytes(&seed);
    Ok(base64::engine::general_purpose::STANDARD.encode(key.verifying_key().to_bytes()))
}

fn sign_bytes(payload: &[u8], private_key: &str) -> Result<String, String> {
    let seed = decode_key_32(private_key)?;
    let key = SigningKey::from_bytes(&seed);
    let signature: Signature = key.sign(payload);
    Ok(base64::engine::general_purpose::STANDARD.encode(signature.to_bytes()))
}

fn verify_bytes(payload: &[u8], signature_text: Option<&str>, public_key: &str) -> Result<(), String> {
    let bytes = decode_key_32(public_key)?;
    let key = VerifyingKey::from_bytes(&bytes)
        .map_err(|e| format!("验签公钥格式无效：{e}"))?;
    let signature_text = signature_text
        .ok_or_else(|| "发布文件未签名，但已配置验签公钥".to_string())?;
    let signature_bytes = base64::engine::general_purpose::STANDARD
        .decode(signature_text)
        .map_err(|e| format!("签名不是有效的 Base64：{e}"))?;
    let signature = Signature::from_slice(&signature_bytes)
        .map_err(|e| format!("签名长度无效：{e}"))?;
    key.verify(payload, &signature)
        .map_err(|_| "签名校验失败：内容或签名已被篡改".to_string())
}

/// 版本化发布清单：每个文件路径映射到不可变对象的 SHA-256 与长度。
/// 与旧版 `IntegrityManifest` 不同，它不绑定固定名 PList，而是由 Pointer 按
/// 清单字节哈希引用，发布时先上传对象/清单，最后只切换一个指针文件。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseManifest {
    pub version: u32,
    /// 单调递增的发布序号，用于客户端拒绝回滚到旧签名版本。
    #[serde(default)]
    pub sequence: u64,
    pub files: BTreeMap<String, IntegrityFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
}

impl ReleaseManifest {
    pub fn signing_payload(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"RUSTCRYSTAL-PATCH-RELEASE-V2\n");
        out.extend_from_slice(self.sequence.to_string().as_bytes());
        out.push(b'\n');
        for (path, entry) in &self.files {
            out.extend_from_slice(path.as_bytes());
            out.push(b'\t');
            out.extend_from_slice(entry.sha256.to_ascii_lowercase().as_bytes());
            out.push(b'\t');
            out.extend_from_slice(entry.length.to_string().as_bytes());
            out.push(b'\n');
        }
        out
    }

    pub fn sign(&mut self, private_key: &str) -> Result<(), String> {
        self.signature = Some(sign_bytes(&self.signing_payload(), private_key)?);
        Ok(())
    }

    pub fn verify_signature(&self, public_key: &str) -> Result<(), String> {
        verify_bytes(&self.signing_payload(), self.signature.as_deref(), public_key)
    }
}

/// 原子切换指针：只包含清单字节哈希（及可选签名），本身不变大。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleasePointer {
    pub version: u32,
    #[serde(default)]
    pub sequence: u64,
    pub manifest_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
}

impl ReleasePointer {
    pub fn signing_payload(&self) -> Vec<u8> {
        format!(
            "RUSTCRYSTAL-PATCH-POINTER-V2\n{}\n{}\n{}",
            self.sequence,
            self.manifest_sha256.to_ascii_lowercase(),
            self.version
        ).into_bytes()
    }

    pub fn sign(&mut self, private_key: &str) -> Result<(), String> {
        self.signature = Some(sign_bytes(&self.signing_payload(), private_key)?);
        Ok(())
    }

    pub fn verify_signature(&self, public_key: &str) -> Result<(), String> {
        verify_bytes(&self.signing_payload(), self.signature.as_deref(), public_key)
    }
}

pub fn build_release_manifest(list: &[FileInformation], sequence: u64) -> Result<ReleaseManifest, String> {
    if sequence == 0 {
        return Err("版本化发布序号必须从 1 开始".into());
    }
    let mut files = BTreeMap::new();
    let mut lower_names = std::collections::HashSet::new();
    for info in list {
        let path = safe_relative_path(&info.file_name)
            .ok_or_else(|| format!("PList 文件路径不能写入发布清单：{:?}", info.file_name))?;
        if !lower_names.insert(path.to_lowercase()) {
            return Err(format!("发布清单存在大小写冲突或重复路径：{path}"));
        }
        if !is_valid_sha256(&info.sha256) {
            return Err(format!("文件 {} 缺少有效的 SHA-256，无法生成发布清单", info.file_name));
        }
        files.insert(path, IntegrityFile {
            sha256: info.sha256.to_ascii_lowercase(),
            length: info.length as i64,
        });
    }
    Ok(ReleaseManifest {
        version: RELEASE_VERSION,
        sequence,
        files,
        signature: None,
    })
}

pub fn release_manifest_to_files(manifest: &ReleaseManifest) -> Vec<FileInformation> {
    manifest.files.iter().map(|(path, entry)| FileInformation {
        file_name: path.clone(),
        length: entry.length as i32,
        compressed: entry.length as i32,
        creation: 0,
        sha256: entry.sha256.clone(),
    }).collect()
}

pub fn validate_release_manifest(
    manifest: &ReleaseManifest,
    public_key: Option<&str>,
) -> Result<(), String> {
    if manifest.version != RELEASE_VERSION {
        return Err(format!("不支持的发布清单版本：{}", manifest.version));
    }
    if manifest.sequence == 0 {
        return Err("发布清单缺少有效的单调递增序号".into());
    }
    if let Some(public_key) = public_key.filter(|key| !key.trim().is_empty()) {
        manifest.verify_signature(public_key)?;
    }
    let mut lower_names = std::collections::HashSet::new();
    for (path, entry) in &manifest.files {
        let normalized = safe_relative_path(path)
            .ok_or_else(|| format!("发布清单包含不安全路径：{path:?}"))?;
        if normalized != *path {
            return Err(format!("发布清单路径未规范化：{path}"));
        }
        if !lower_names.insert(path.to_lowercase()) {
            return Err(format!("发布清单存在大小写冲突路径：{path}"));
        }
        if !is_valid_sha256(&entry.sha256) || entry.length < 0 {
            return Err(format!("发布清单文件 {path} 的哈希或长度无效"));
        }
    }
    Ok(())
}

/// 校验 Pointer 与 Manifest 的绑定：清单内容哈希必须匹配，配置公钥时两层的
/// 签名都必须有效。返回解析后的清单与指针。
pub fn verify_release_bundle(
    pointer_raw: &[u8],
    manifest_raw: &[u8],
    public_key: Option<&str>,
) -> Result<(ReleaseManifest, ReleasePointer), String> {
    let pointer: ReleasePointer = serde_json::from_slice(pointer_raw)
        .map_err(|e| format!("解析发布指针 {RELEASE_POINTER_FILE} 失败：{e}"))?;
    let manifest: ReleaseManifest = serde_json::from_slice(manifest_raw)
        .map_err(|e| format!("解析版本化发布清单失败：{e}"))?;
    if pointer.version != RELEASE_VERSION {
        return Err(format!("不支持的发布指针版本：{}", pointer.version));
    }
    if pointer.sequence != manifest.sequence {
        return Err("发布指针与清单的发布序号不一致".into());
    }
    let actual_manifest_hash = sha256_bytes(manifest_raw);
    if !pointer.manifest_sha256.eq_ignore_ascii_case(&actual_manifest_hash) {
        return Err("发布指针的清单哈希与下载到的清单不一致（可能是交错发布或篡改）".into());
    }
    validate_release_manifest(&manifest, public_key)?;
    if let Some(public_key) = public_key.filter(|key| !key.trim().is_empty()) {
        pointer.verify_signature(public_key)?;
    }
    Ok((manifest, pointer))
}

/// 校验 `plist_bytes` 与完整性清单：PList 哈希、文件集合、每文件长度/哈希格式，
/// 并在提供了公钥时强制验证 Ed25519 签名；全部通过后把文件哈希附加到 `list`。
pub fn verify_and_attach_integrity(
    list: &mut [FileInformation],
    plist_bytes: &[u8],
    manifest: &IntegrityManifest,
    public_key: Option<&str>,
) -> Result<(), String> {
    if manifest.version != INTEGRITY_VERSION {
        return Err(format!("不支持的完整性清单版本：{}", manifest.version));
    }
    if !manifest.plist_sha256.eq_ignore_ascii_case(&sha256_bytes(plist_bytes)) {
        return Err("完整性清单的 PList 哈希与下载到的 PList 不一致（可能是交错发布或传输损坏）".into());
    }
    if let Some(public_key) = public_key.filter(|key| !key.trim().is_empty()) {
        manifest.verify_signature(public_key)?;
    }
    let mut expected: BTreeMap<String, (usize, i64)> = BTreeMap::new();
    for (index, info) in list.iter().enumerate() {
        let key = integrity_key(info)?;
        if expected.insert(key.clone(), (index, info.length as i64)).is_some() {
            return Err(format!("PList 存在大小写冲突或重复路径：{key}"));
        }
    }
    if manifest.files.len() != expected.len() {
        return Err(format!(
            "完整性清单文件数 {} 与 PList 文件数 {} 不一致",
            manifest.files.len(), expected.len()
        ));
    }
    let mut hashes: Vec<(usize, String)> = Vec::with_capacity(expected.len());
    for (key, (index, length)) in &expected {
        let Some(entry) = manifest.files.get(key) else {
            return Err(format!("完整性清单缺少 PList 中的文件：{key}"));
        };
        if entry.length != *length {
            return Err(format!("文件 {key} 的长度与完整性清单不一致"));
        }
        if !is_valid_sha256(&entry.sha256) {
            return Err(format!("文件 {key} 的 SHA-256 格式无效"));
        }
        hashes.push((*index, entry.sha256.to_ascii_lowercase()));
    }
    for key in manifest.files.keys() {
        if !expected.contains_key(key) {
            return Err(format!("完整性清单包含 PList 中不存在的文件：{key}"));
        }
    }
    for (index, hash) in hashes {
        list[index].sha256 = hash;
    }
    Ok(())
}

/// 安全解析清单中的相对路径，拒绝绝对路径、盘符、`..` 与非法字符。
pub fn safe_client_path(root: &str, relative_path: &str) -> Option<PathBuf> {
    if root.trim().is_empty() {
        return None;
    }
    let relative = safe_relative_path(relative_path)?;
    let root_full = std::fs::canonicalize(root).unwrap_or_else(|_| PathBuf::from(root));
    let mut full = root_full.clone();
    for seg in relative.split('/') {
        full.push(seg);
    }
    if full == root_full || !full.starts_with(&root_full) {
        return None;
    }
    Some(full)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Settings {
    pub client: String,
    pub host: String,
    pub login: String,
    #[serde(default)]
    pub password: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encrypted_password: Option<String>,
    /// 验签公钥（32 字节 Ed25519 公钥，Base64 或 64 位十六进制）；为空则只校验哈希不验签。
    #[serde(default)]
    pub public_key: String,
    /// 发布签名私钥文件路径（文件内容为 32 字节 Ed25519 种子，Base64 或十六进制）。
    #[serde(default)]
    pub signing_key_file: String,
    pub protocol: String,
    pub port: i32,
    pub allow_clean_up: bool,
    pub compress_files: bool,
    /// 是否同时发布/优先读取版本化清单（Pointer + 内容寻址对象）。
    #[serde(default = "default_true")]
    pub versioned_release: bool,
}

fn default_true() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            client: r"S:\Patch\".into(),
            host: "ftp://127.0.0.1/".into(),
            login: String::new(),
            password: String::new(),
            encrypted_password: None,
            public_key: String::new(),
            signing_key_file: String::new(),
            protocol: "Ftp".into(),
            port: 0,
            allow_clean_up: true,
            compress_files: false,
            versioned_release: true,
        }
    }
}

impl Settings {
    pub fn file_path() -> PathBuf {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join("PatchAdmin.json")
    }

    pub fn load() -> Self {
        let path = Self::file_path();
        if path.exists() {
            if let Ok(text) = std::fs::read_to_string(&path) {
                if let Ok(mut settings) = serde_json::from_str::<Settings>(&text) {
                    if let Some(enc) = &settings.encrypted_password {
                        if !enc.is_empty() {
                            settings.password = dpapi_unprotect(enc).unwrap_or_default();
                        }
                    }
                    return settings;
                }
            }
        }
        let legacy = std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join("PatchAdmin.ini");
        let mut settings = Self::default();
        if legacy.exists() {
            settings.import_ini(&legacy);
        }
        let _ = settings.save();
        settings
    }

    pub fn save(&mut self) -> Result<(), String> {
        let mut copy = self.clone();
        copy.password.clear();
        copy.encrypted_password = if self.password.is_empty() {
            None
        } else {
            dpapi_protect(&self.password)
        };
        let text =
            serde_json::to_string_pretty(&copy).map_err(|e| format!("序列化配置失败：{e}"))?;
        std::fs::write(Self::file_path(), text).map_err(|e| format!("保存配置失败：{e}"))
    }

    fn import_ini(&mut self, path: &Path) {
        let Ok(text) = std::fs::read_to_string(path) else {
            return;
        };
        let mut in_section = false;
        let mut values = HashMap::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                in_section = line
                    .trim_matches(|c| c == '[' || c == ']')
                    .eq_ignore_ascii_case("AutoPatcher");
                continue;
            }
            if !in_section {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                values.insert(k.trim().to_lowercase(), v.trim().to_string());
            }
        }
        if let Some(v) = values.get("client") {
            self.client = v.clone();
        }
        if let Some(v) = values.get("host") {
            self.host = v.clone();
        }
        if let Some(v) = values.get("login") {
            self.login = v.clone();
        }
        if let Some(v) = values.get("password") {
            self.password = v.clone();
        }
        if let Some(v) = values.get("publickey") {
            self.public_key = v.clone();
        }
        if let Some(v) = values.get("signingkeyfile") {
            self.signing_key_file = v.clone();
        }
        if let Some(v) = values.get("protocol") {
            self.protocol = v.clone();
        }
        if let Some(v) = values.get("port").and_then(|s| s.parse().ok()) {
            self.port = v;
        }
        if let Some(v) = values.get("allowcleanup").and_then(|s| s.parse().ok()) {
            self.allow_clean_up = v;
        }
        if let Some(v) = values.get("compressfiles").and_then(|s| s.parse().ok()) {
            self.compress_files = v;
        }
        if let Some(v) = values.get("versionedrelease").and_then(|s| s.parse().ok()) {
            self.versioned_release = v;
        }
    }

    pub fn normalize_host(&mut self) {
        if !self.host.trim().is_empty() && !self.host.contains("://") {
            let scheme = match self.protocol.to_ascii_lowercase().as_str() {
                "sftp" => "sftp://",
                "http" => "http://",
                "https" => "https://",
                _ => "ftp://",
            };
            self.host = format!("{}{}", scheme, self.host.trim());
        }
    }
}

/// Windows DPAPI（与 C# `ProtectedData.Protect(..., CurrentUser)` 二进制兼容）。
#[cfg(windows)]
fn dpapi_protect(plain: &str) -> Option<String> {
    use std::ptr;
    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }
    extern "system" {
        fn CryptProtectData(
            p_data_in: *const DataBlob,
            sz_data_descr: *const u16,
            p_optional_entropy: *const DataBlob,
            p_reserved: *mut u8,
            p_prompt_struct: *mut u8,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;
        fn LocalFree(h_mem: *mut u8) -> *mut u8;
    }
    let input = DataBlob {
        cb_data: plain.len() as u32,
        pb_data: plain.as_ptr() as *mut u8,
    };
    let mut output = DataBlob {
        cb_data: 0,
        pb_data: ptr::null_mut(),
    };
    let ok = unsafe {
        CryptProtectData(
            &input,
            ptr::null(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
            0,
            &mut output,
        )
    };
    if ok == 0 || output.pb_data.is_null() {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(output.pb_data, output.cb_data as usize) };
    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    unsafe {
        LocalFree(output.pb_data);
    }
    Some(encoded)
}

#[cfg(windows)]
fn dpapi_unprotect(encoded: &str) -> Option<String> {
    use std::ptr;
    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }
    extern "system" {
        fn CryptUnprotectData(
            p_data_in: *const DataBlob,
            p_sz_data_descr: *mut *const u16,
            p_optional_entropy: *const DataBlob,
            p_reserved: *mut u8,
            p_prompt_struct: *mut u8,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;
        fn LocalFree(h_mem: *mut u8) -> *mut u8;
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()?;
    let input = DataBlob {
        cb_data: bytes.len() as u32,
        pb_data: bytes.as_ptr() as *mut u8,
    };
    let mut output = DataBlob {
        cb_data: 0,
        pb_data: ptr::null_mut(),
    };
    let ok = unsafe {
        CryptUnprotectData(
            &input,
            ptr::null_mut(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
            0,
            &mut output,
        )
    };
    if ok == 0 || output.pb_data.is_null() {
        return None;
    }
    let plain = unsafe { std::slice::from_raw_parts(output.pb_data, output.cb_data as usize) };
    let s = String::from_utf8(plain.to_vec()).ok();
    unsafe {
        LocalFree(output.pb_data);
    }
    s
}

#[cfg(not(windows))]
fn dpapi_protect(plain: &str) -> Option<String> {
    Some(base64::engine::general_purpose::STANDARD.encode(plain.as_bytes()))
}

#[cfg(not(windows))]
fn dpapi_unprotect(encoded: &str) -> Option<String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()?;
    String::from_utf8(bytes).ok()
}

/// 简单游标读取器（支持 C# BinaryReader 的 7 位长度字符串）。
pub struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }
    pub fn read_u8(&mut self) -> Result<u8, String> {
        let b = *self.data.get(self.pos).ok_or("PList 读取越界")?;
        self.pos += 1;
        Ok(b)
    }
    pub fn read_i32(&mut self) -> Result<i32, String> {
        let b = self.read_bytes(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    pub fn read_i64(&mut self) -> Result<i64, String> {
        let b = self.read_bytes(8)?;
        Ok(i64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }
    pub fn read_bytes(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.pos + n;
        let slice = self
            .data
            .get(self.pos..end)
            .ok_or_else(|| format!("PList 读取越界：位置 {}，长度 {}", self.pos, n))?;
        self.pos = end;
        Ok(slice)
    }
    pub fn read_cs_string(&mut self) -> Result<String, String> {
        let mut len = 0usize;
        let mut shift = 0u32;
        for _ in 0..5 {
            let b = self.read_u8()?;
            len |= ((b & 0x7F) as usize) << shift;
            if b & 0x80 == 0 {
                break;
            }
            shift += 7;
        }
        let bytes = self.read_bytes(len)?;
        String::from_utf8(bytes.to_vec()).map_err(|e| format!("PList 文件名不是有效 UTF-8：{e}"))
    }
}

pub fn write_cs_string(out: &mut Vec<u8>, s: &str) {
    let bytes = s.as_bytes();
    let mut len = bytes.len();
    while len >= 0x80 {
        out.push((len as u8) | 0x80);
        len >>= 7;
    }
    out.push(len as u8);
    out.extend_from_slice(bytes);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plist_roundtrip() {
        let list = vec![FileInformation {
            file_name: "Data/ChrSel.Lib".into(),
            length: 12345,
            compressed: 6789,
            creation: 638000000000000000,
            sha256: String::new(),
        }];
        let bytes = write_plist(&list);
        let parsed = parse_plist(&bytes).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].file_name, "Data/ChrSel.Lib");
        assert_eq!(parsed[0].length, 12345);
        assert_eq!(parsed[0].creation, 638000000000000000);
    }

    #[test]
    fn safe_path_rejects_traversal() {
        assert!(safe_client_path(r"C:\Patch", "Data\\00.Lib").is_some());
        assert!(safe_client_path(r"C:\Patch", "../evil.txt").is_none());
        assert!(safe_client_path(r"C:\Patch", "C:\\Windows\\system.ini").is_none());
        assert!(safe_client_path(r"C:\Patch", "a/../b.txt").is_none());
        assert!(safe_client_path(r"C:\Patch", "C:foo.txt").is_none());
        assert_eq!(safe_relative_path("Data/./00.Lib").as_deref(), Some("Data/00.Lib"));
        assert!(safe_relative_path("/etc/passwd").is_none());
        assert!(safe_relative_path("\\\\server\\share\\x").is_none());
        assert!(safe_relative_path("Data/CON.txt").is_none());
        assert!(safe_relative_path("Data/trailing.").is_none());
        assert!(safe_relative_path("Data/bad\r\npath").is_none());
        let manifest = vec![FileInformation {
            file_name: "../../outside.txt".into(), length: 1, compressed: 1, creation: 0,
            sha256: String::new(),
        }];
        assert!(validate_manifest_paths(&manifest).is_err());
    }

    #[test]
    fn compare_detects_added_changed_unchanged_and_deleted() {
        let old = vec![
            FileInformation {
                file_name: "Data/A.Lib".into(),
                length: 100,
                compressed: 100,
                creation: 1,
                sha256: String::new(),
            },
            FileInformation {
                file_name: "Data/B.Lib".into(),
                length: 200,
                compressed: 200,
                creation: 1,
                sha256: String::new(),
            },
            FileInformation {
                file_name: "Data/Old.Lib".into(),
                length: 50,
                compressed: 50,
                creation: 1,
                sha256: String::new(),
            },
        ];
        let new = vec![
            FileInformation {
                file_name: "Data/A.Lib".into(),
                length: 100,
                compressed: 100,
                creation: 1,
                sha256: String::new(),
            },
            FileInformation {
                file_name: "Data/B.Lib".into(),
                length: 210,
                compressed: 210,
                creation: 1,
                sha256: String::new(),
            },
            FileInformation {
                file_name: "Data/New.Lib".into(),
                length: 300,
                compressed: 300,
                creation: 1,
                sha256: String::new(),
            },
        ];
        let result = compare(&old, &new);
        assert_eq!(result.added.len(), 1);
        assert_eq!(result.added[0].path, "Data/New.Lib");
        assert_eq!(result.changed.len(), 1);
        assert_eq!(result.changed[0].path, "Data/B.Lib");
        assert_eq!(result.unchanged.len(), 1);
        assert_eq!(result.deleted.len(), 1);
        assert_eq!(result.deleted[0].path, "Data/Old.Lib");
        assert_eq!(result.upload_count(), 2);
        assert_eq!(result.upload_bytes(), 510);
    }

    fn entry(name: &str, length: i32, creation: i64, sha256: &str) -> FileInformation {
        FileInformation {
            file_name: name.into(),
            length,
            compressed: length,
            creation,
            sha256: sha256.into(),
        }
    }

    #[test]
    fn compare_uses_sha256_instead_of_length_and_mtime_when_hashes_exist() {
        let h1 = "a".repeat(64);
        let h2 = "b".repeat(64);
        let old = vec![
            entry("Data/A.Lib", 100, 1, &h1),
            entry("Data/B.Lib", 100, 1, &h2),
            entry("Data/C.Lib", 100, 1, ""),
        ];
        let new = vec![
            // 同内容、不同修改时间：不重传。
            entry("Data/A.Lib", 100, 999, &h1),
            // 同长度、同时间但内容不同：必须识别为 changed。
            entry("Data/B.Lib", 100, 1, &h1),
            // 旧远端条目无哈希、本地有哈希：首次升级强制上传。
            entry("Data/C.Lib", 100, 1, &h1),
        ];
        let result = compare(&old, &new);
        assert_eq!(result.unchanged.len(), 1);
        assert_eq!(result.unchanged[0].path, "Data/A.Lib");
        assert_eq!(result.changed.len(), 2);
        assert!(result.changed.iter().any(|f| f.path == "Data/B.Lib"));
        assert!(result.changed.iter().any(|f| f.path == "Data/C.Lib"));
    }

    #[test]
    fn scan_local_files_hashes_content() {
        let dir = std::env::temp_dir().join(format!(
            "rustcrystal-patch-hash-{}", std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Data")).unwrap();
        let file = dir.join("Data").join("hello.txt");
        std::fs::write(&file, b"hello").unwrap();
        let list = scan_local_files(&dir).unwrap();
        let info = list.iter().find(|i| i.file_name == "Data/hello.txt").unwrap();
        assert_eq!(info.length, 5);
        assert_eq!(info.sha256, "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn integrity_manifest_signs_and_detects_tamper() {
        let seed = base64::engine::general_purpose::STANDARD.encode([7u8; 32]);
        let public_key = derive_public_key(&seed).unwrap();
        let infos = vec![
            entry("Data/A.Lib", 123, 1, &"a".repeat(64)),
            entry("Data/B.Lib", 456, 2, &"b".repeat(64)),
        ];
        let plist_bytes = write_plist(&infos);
        let mut manifest = build_integrity_manifest(&infos, &plist_bytes).unwrap();
        assert!(manifest.verify_signature(&public_key).is_err(), "未签名清单不能通过验签");
        manifest.sign(&seed).unwrap();
        manifest.verify_signature(&public_key).unwrap();

        let mut attached = infos.clone();
        verify_and_attach_integrity(&mut attached, &plist_bytes, &manifest, Some(&public_key)).unwrap();
        assert_eq!(attached[0].sha256, "a".repeat(64));
        assert_eq!(attached[1].sha256, "b".repeat(64));
        assert!(verify_and_attach_integrity(&mut attached, b"different plist", &manifest, Some(&public_key)).is_err(),
            "PList 与完整性清单不匹配时必须拒绝");

        // 篡改任一文件哈希而不更新签名：配置公钥时必须失败。
        let mut tampered = manifest.clone();
        tampered.files.get_mut("data/a.lib").unwrap().sha256 = "c".repeat(64);
        assert!(verify_and_attach_integrity(&mut attached, &plist_bytes, &tampered, Some(&public_key)).is_err(),
            "签名后的文件哈希被篡改必须失败");

        // JSON 往返后签名仍应可验证，且缺公钥时只做哈希/集合校验。
        let json = serde_json::to_vec(&manifest).unwrap();
        let decoded: IntegrityManifest = serde_json::from_slice(&json).unwrap();
        decoded.verify_signature(&public_key).unwrap();
        assert!(verify_and_attach_integrity(&mut attached, &plist_bytes, &manifest, None).is_ok());
    }

    #[test]
    fn versioned_pointer_binds_immutable_manifest_and_signatures() {
        let seed = base64::engine::general_purpose::STANDARD.encode([9u8; 32]);
        let public_key = derive_public_key(&seed).unwrap();
        let infos = vec![
            entry("Data/A.Lib", 111, 1, &"a".repeat(64)),
            entry("Data/B.Lib", 222, 2, &"b".repeat(64)),
        ];
        let mut manifest = build_release_manifest(&infos, 7).unwrap();
        manifest.sign(&seed).unwrap();
        let manifest_bytes = serde_json::to_vec_pretty(&manifest).unwrap();
        let mut pointer = ReleasePointer {
            version: RELEASE_VERSION,
            sequence: 7,
            manifest_sha256: sha256_bytes(&manifest_bytes),
            signature: None,
        };
        let unsigned_pointer = serde_json::to_vec(&pointer).unwrap();
        assert!(verify_release_bundle(&unsigned_pointer, &manifest_bytes, Some(&public_key)).is_err(),
            "配置公钥时发布指针也必须签名");
        pointer.sign(&seed).unwrap();
        let pointer_bytes = serde_json::to_vec(&pointer).unwrap();
        let (parsed, _) = verify_release_bundle(&pointer_bytes, &manifest_bytes, Some(&public_key)).unwrap();
        assert_eq!(parsed.files.len(), 2);
        assert_eq!(release_manifest_to_files(&parsed)[0].sha256, "a".repeat(64));

        // 清单内容被替换但指针未变：清单字节哈希绑定失败。
        let mut bad_manifest = manifest.clone();
        bad_manifest.files.get_mut("Data/A.Lib").unwrap().sha256 = "c".repeat(64);
        let bad_bytes = serde_json::to_vec_pretty(&bad_manifest).unwrap();
        assert!(verify_release_bundle(&pointer_bytes, &bad_bytes, Some(&public_key)).is_err());

        // 连指针也重新签名、指向篡改后的清单：清单自身签名仍应拦下。
        let mut bad_pointer = ReleasePointer {
            version: RELEASE_VERSION,
            sequence: 7,
            manifest_sha256: sha256_bytes(&bad_bytes),
            signature: None,
        };
        bad_pointer.sign(&seed).unwrap();
        let bad_pointer_bytes = serde_json::to_vec(&bad_pointer).unwrap();
        assert!(verify_release_bundle(&bad_pointer_bytes, &bad_bytes, Some(&public_key)).is_err(),
            "清单签名应阻止同时重签指针的篡改");

        // 指针序号与清单序号不一致也必须拒绝（防止替换成另一份合法签名清单）。
        let mut wrong_sequence = pointer.clone();
        wrong_sequence.sequence = 6;
        wrong_sequence.sign(&seed).unwrap();
        let wrong_bytes = serde_json::to_vec(&wrong_sequence).unwrap();
        assert!(verify_release_bundle(&wrong_bytes, &manifest_bytes, Some(&public_key)).is_err());

        // 未配置公钥时只校验清单哈希绑定和清单结构。
        assert!(verify_release_bundle(&pointer_bytes, &manifest_bytes, None).is_ok());
        let mut bad_path = manifest.clone();
        bad_path.files.insert("../evil.txt".into(), IntegrityFile {
            sha256: "d".repeat(64), length: 1,
        });
        assert!(validate_release_manifest(&bad_path, None).is_err());
    }

    #[test]
    fn password_encryption_roundtrip() {
        let enc = dpapi_protect("patch-secret-123").expect("加密应成功");
        assert_ne!(enc, "patch-secret-123");
        assert_eq!(dpapi_unprotect(&enc).as_deref(), Some("patch-secret-123"));
    }
}
