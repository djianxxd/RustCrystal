//! Resource package index builder ported from `PackageIndexBuilder.cs` and
//! `PackageHashCache.cs`: package planning, incremental SHA-256 hashing,
//! gzip sidecars, optional sharded manifests and zip archives.

use crate::config::GatewayConfig;
use crate::library::system_time_to_dotnet_ticks;
use crate::logging::RequestLogger;
use chrono::Utc;
use flate2::write::GzEncoder;
use flate2::Compression;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const INDEX_FILE_NAME: &str = "bootstrap-package-index.json";
const MANIFEST_FILE_NAME: &str = "bootstrap-packages.json";
const MANIFEST_DIRECTORY_NAME: &str = "manifests";
const CORE_PACK_NAME: &str = "core-startup";
const MAX_HASH_PARALLELISM: usize = 8;
const HASH_PROGRESS_STEP_BYTES: i64 = 2 * 1024 * 1024 * 1024;

const KIND_CORE: &str = "core";
const KIND_DATA_LIBRARY: &str = "data-library";
const KIND_MAP_LIBRARY: &str = "map-library";
const KIND_OBJECT_LIBRARY: &str = "object-library";
const KIND_MAP_SAMPLES: &str = "map-samples";
const KIND_SOUND: &str = "sound";
const KIND_MISC: &str = "misc";

const CORE_RELATIVE_PATHS: &[&str] = &[
    "Language.ini",
    "Mir2Config.ini",
    "Data/Title.Lib",
    "Data/Prguse.Lib",
    "Data/Prguse2.Lib",
    "Data/Prguse3.Lib",
    "Data/ChrSel.Lib",
    "Data/Background.Lib",
    "Data/BuffIcon.Lib",
    "Data/MagIcon.Lib",
    "Data/MagIcon2.Lib",
    "Data/MMap.Lib",
    "Data/Items.Lib",
];
const SCAN_ROOTS: &[&str] = &["Data", "Map", "Sound"];

/// Progress callback used by both the CLI and the egui index dialog.
pub trait IndexProgress: Send + Sync {
    fn line(&self, message: &str) {
        println!("{message}");
    }
    fn stage(&self, _stage: &str) {}
    fn percent(&self, _percent: i32) {}
}

#[derive(Debug, Default)]
pub struct StdoutProgress;

impl IndexProgress for StdoutProgress {}

pub struct LoggerProgress {
    logger: Arc<RequestLogger>,
}

impl LoggerProgress {
    pub fn new(logger: Arc<RequestLogger>) -> Self {
        Self { logger }
    }
}

impl IndexProgress for LoggerProgress {
    fn line(&self, message: &str) {
        self.logger.info(message.to_string());
    }

    fn stage(&self, stage: &str) {
        self.logger.info(format!("[索引阶段] {stage}"));
    }

    fn percent(&self, percent: i32) {
        self.logger.info(format!("[索引进度] {percent}%"));
    }
}

#[derive(Debug, Clone, Default)]
pub struct PackageAsset {
    pub relative_path: String,
    pub size: i64,
    pub mtime_utc_ticks: i64,
    pub sha256: String,
}

#[derive(Debug, Clone, Default)]
struct PackageGroup {
    name: String,
    kind: String,
    description: String,
    assets: Vec<PackageAsset>,
    total_bytes: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "PascalCase")]
struct ManifestPack {
    name: String,
    kind: String,
    description: String,
    asset_count: i32,
    total_bytes: i64,
    manifest_path: String,
    install_root_hint: String,
    assets: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    asset_hashes: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "PascalCase")]
struct ManifestDocument {
    generated_at_utc: String,
    resource_version: String,
    pack_count: i32,
    total_assets: i32,
    total_bytes: i64,
    packs: Vec<ManifestPack>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "PascalCase")]
struct IndexEntry {
    name: String,
    sha256: String,
    size: i64,
    asset_count: i32,
    total_bytes: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    manifest_path: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "PascalCase")]
struct IndexDocument {
    generated_at_utc: String,
    resource_version: String,
    size_mode: String,
    packages: Vec<IndexEntry>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase")]
struct HashCacheEntry {
    size: i64,
    #[serde(rename = "MTimeUtcTicks")]
    mtime_utc_ticks: i64,
    sha256: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct HashCacheDocument {
    version: i32,
    root: String,
    entries: BTreeMap<String, HashCacheEntry>,
}

#[derive(Debug, Clone, Default)]
struct HashCacheItem {
    original_path: String,
    entry: HashCacheEntry,
}

#[derive(Debug, Default)]
struct LoadedHashCache {
    items: HashMap<String, HashCacheItem>,
    usable: bool,
    notice: String,
}

impl LoadedHashCache {
    fn matches(
        &self,
        relative_path: &str,
        size: i64,
        mtime_utc_ticks: i64,
    ) -> Option<&HashCacheEntry> {
        if !self.usable {
            return None;
        }
        let item = self.items.get(&relative_path.to_lowercase())?;
        if item.entry.sha256.len() == 64
            && item.entry.size == size
            && item.entry.mtime_utc_ticks == mtime_utc_ticks
        {
            Some(&item.entry)
        } else {
            None
        }
    }
}

/// Run `--build-index`. Returns 0 on success, 2 for root/output errors,
/// 3 for empty scans/filters, 4 for zip failures and 5 for manifest write failures.
pub fn run(config: &GatewayConfig, logger: &RequestLogger, progress: &dyn IndexProgress) -> i32 {
    let root = &config.resource_root_full_path;
    if root.as_os_str().is_empty() || !root.is_dir() {
        logger.error(format!(
            "资源根目录不存在：{}",
            if root.as_os_str().is_empty() {
                "(空)".to_string()
            } else {
                root.display().to_string()
            }
        ));
        return 2;
    }
    let output_directory = if !config.index_out_dir_full_path.as_os_str().is_empty() {
        config.index_out_dir_full_path.clone()
    } else {
        config.packages_root_full_path.clone()
    };
    if output_directory.as_os_str().is_empty() {
        logger.error("索引输出目录为空，无法生成索引");
        return 2;
    }
    if let Err(error) = fs::create_dir_all(&output_directory) {
        logger.error(format!(
            "创建索引输出目录失败：{} 原因：{}",
            output_directory.display(),
            error
        ));
        return 2;
    }

    let started_at = Instant::now();
    let hash_cache_path = output_directory.join(".hash-cache.json");

    progress.stage("扫描资源");
    progress.line(&format!(
        "MicroGateway {} —— 资源包索引生成（Rust）",
        crate::config::GATEWAY_VERSION
    ));
    progress.line(&format!("  资源根   : {}", root.display()));
    progress.line(&format!("  输出目录 : {}", output_directory.display()));
    progress.line(&format!(
        "  忽略目录 : {}",
        if config.index_ignore_dirs.is_empty() {
            "(无)".to_string()
        } else {
            config.index_ignore_dirs.join(", ")
        }
    ));
    progress.line(&format!(
        "  单包上限 : {} MB",
        config.index_max_package_bytes / (1024 * 1024)
    ));
    progress.line(&format!(
        "  打包 zip : {}",
        if config.index_build_zip {
            "是"
        } else {
            "否（只写清单与索引）"
        }
    ));
    progress.line(&format!(
        "  内容哈希 : {}",
        if config.index_hash_assets {
            "是（清单里写单文件 sha256）"
        } else {
            "否（ini [Packages] HashAssets=0）"
        }
    ));
    progress.line(&format!(
        "  增量哈希 : {}",
        if config.index_incremental_hash {
            "是（大小 + 修改时间都没变的文件复用上次哈希，不读盘；ini [Packages] IncrementalHash=0 可强制全量）"
        } else {
            "否（ini [Packages] IncrementalHash=0，本次全部重算）"
        }
    ));
    progress.line(&format!("  哈希缓存 : {}", hash_cache_path.display()));
    progress.line(&format!(
        "  清单分片 : {}",
        if config.index_shard_manifest {
            "是（每包一个 manifests/<包名>.json，客户端只拉 core-startup；整份清单仍然照写）"
        } else {
            "否（ini [Packages] ShardedManifest=0，只写整份清单）"
        }
    ));
    progress
        .line("  清单 gzip: 是（同时写 <文件>.gz，客户端带 Accept-Encoding: gzip 时网关直接下发）");
    progress.line("");

    let assets = scan_assets(config, logger);
    if assets.is_empty() {
        logger.error("没有扫描到任何资源文件，请检查 --root 是否指向 ClientData");
        return 3;
    }

    let mut groups = build_groups(assets, config.index_max_package_bytes);
    groups = filter_groups(groups, &config.index_only);
    if groups.is_empty() {
        logger.error(format!(
            "--index-only 没有匹配到任何包：{}",
            config.index_only.join(", ")
        ));
        return 3;
    }

    let mut total_asset_bytes: i64 = 0;
    let mut total_asset_count: i32 = 0;
    for group in &mut groups {
        group
            .assets
            .sort_by(|left, right| compare_ci(&left.relative_path, &right.relative_path));
        group.total_bytes = group.assets.iter().map(|asset| asset.size).sum();
        total_asset_bytes += group.total_bytes;
        total_asset_count += group.assets.len() as i32;
    }

    progress.line(&format!(
        "扫描完成：{} 个资源文件，{}，分为 {} 个包",
        total_asset_count,
        format_megabytes(total_asset_bytes),
        groups.len()
    ));
    progress.line("");

    if config.index_hash_assets {
        progress.stage("计算内容哈希");
        let cache = load_hash_cache(&hash_cache_path, root);
        progress.line(&format!(
            "哈希缓存：{}（{}）",
            cache.notice,
            hash_cache_path.display()
        ));
        let hash_started = Instant::now();

        let stats = compute_asset_hashes(
            root,
            &mut groups,
            logger,
            progress,
            &cache,
            config.index_incremental_hash,
        );
        let elapsed = hash_started.elapsed().as_secs_f64();
        progress.line(&format!(
            "内容哈希完成：{} 个文件，用时 {:.1} 秒（复用 {} 个 / 重算 {} 个{}；并行 {} 路）{}",
            total_asset_count,
            elapsed,
            stats.reused_count,
            stats.computed_count,
            if stats.reused_count > 0 {
                format!("，复用省掉 {} 读盘", format_megabytes(stats.reused_bytes))
            } else {
                String::new()
            },
            hash_parallelism(),
            if stats.failed > 0 {
                format!(
                    "，其中 {} 个读不到（该文件客户端退回大小比对）",
                    stats.failed
                )
            } else {
                String::new()
            }
        ));

        let carry_over = if config.index_only.is_empty() {
            None
        } else {
            Some(&cache)
        };
        let cache_entries = build_hash_cache_entries(&groups, carry_over);
        if save_hash_cache(&hash_cache_path, root, &cache_entries) {
            progress.line(&format!(
                "哈希缓存已更新：{}（{} 条）",
                hash_cache_path.display(),
                cache_entries.len()
            ));
        } else {
            logger.warn(format!(
                "哈希缓存写入失败（下次构建会全量重算）：{}",
                hash_cache_path.display()
            ));
        }
        progress.line("");
    }

    let mut zip_sha256: HashMap<String, String> = HashMap::new();
    let mut zip_sizes: HashMap<String, i64> = HashMap::new();

    progress.stage("打包资源包");
    for (group_index, group) in groups.iter().enumerate() {
        progress.percent(((group_index + 1) as i64 * 100 / groups.len() as i64) as i32);
        if config.index_build_zip {
            match build_zip_package(root, &output_directory, group, logger) {
                Ok((zip_path, sha256, zip_size)) => {
                    zip_sha256.insert(group.name.clone(), sha256.clone());
                    zip_sizes.insert(group.name.clone(), zip_size);
                    progress.line(&format!(
                        "[ZIP] {} -> {} {} sha256={}",
                        group.name,
                        zip_path
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                        format_megabytes(zip_size),
                        shorten(&sha256)
                    ));
                }
                Err(()) => return 4,
            }
            continue;
        }

        let existing_zip = output_directory.join(format!("{}.zip", group.name));
        if let Ok(metadata) = fs::metadata(&existing_zip) {
            if metadata.is_file() {
                let zip_size = metadata.len() as i64;
                let sha256 = read_or_compute_zip_sha256(&existing_zip);
                zip_sizes.insert(group.name.clone(), zip_size);
                zip_sha256.insert(group.name.clone(), sha256);
                progress.line(&format!(
                    "[KEEP] {} 复用已有 {} {}",
                    group.name,
                    existing_zip
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    format_megabytes(zip_size)
                ));
            }
        }
    }

    let all_zipped = zip_sizes.len() == groups.len();
    let size_mode = if all_zipped { "zip" } else { "assets" };

    progress.stage("写入清单与索引");
    progress.percent(100);

    let now = Utc::now();
    let generated_at_utc = format!(
        "{}.{:07}Z",
        now.format("%Y-%m-%dT%H:%M:%S"),
        now.timestamp_subsec_nanos() / 100
    );
    let resource_version = now.format("%Y%m%d-%H%M%S").to_string();
    let manifest = build_manifest_document(
        &groups,
        &generated_at_utc,
        &resource_version,
        config.index_shard_manifest,
    );
    let manifest_path = output_directory.join(MANIFEST_FILE_NAME);

    if config.index_shard_manifest {
        if !write_manifest_shards(&output_directory, &manifest, logger) {
            return 5;
        }
        progress.line(&format!(
            "分片清单：已写 {} 个（{}）",
            manifest.packs.len(),
            output_directory.join(MANIFEST_DIRECTORY_NAME).display()
        ));
    }

    if !write_json_file(&manifest_path, &manifest, logger) {
        return 5;
    }
    write_gzip_sidecar(&manifest_path, logger);

    let index = build_index_document(
        &groups,
        &generated_at_utc,
        &resource_version,
        size_mode,
        &zip_sha256,
        &zip_sizes,
        config.index_shard_manifest,
    );
    let index_path = output_directory.join(INDEX_FILE_NAME);
    if !write_json_file(&index_path, &index, logger) {
        return 5;
    }
    write_gzip_sidecar(&index_path, logger);

    let elapsed = started_at.elapsed().as_secs_f64();
    progress.line("");
    progress.line(&format!("包索引生成完成（用时 {:.1} 秒）", elapsed));
    progress.line(&format!("  包数量   : {}", groups.len()));
    progress.line(&format!(
        "  资源总量 : {}",
        format_megabytes(total_asset_bytes)
    ));
    progress.line(&format!(
        "  SizeMode : {}{}",
        size_mode,
        if all_zipped {
            "（索引里的 Sha256/Size 是 <包名>.zip 的真实摘要与字节数）"
        } else {
            "（未全部打 zip，Sha256 为包清单摘要，Size 为资源总字节）"
        }
    ));
    let core_shard_path = output_directory
        .join(MANIFEST_DIRECTORY_NAME)
        .join(format!("{CORE_PACK_NAME}.json"));
    progress.line(&format!(
        "  清单体积 : 明文 {} / gzip {}{}",
        format_json_size(file_length_quietly(&manifest_path)),
        format_json_size(file_length_quietly(
            &manifest_path.with_extension("json.gz")
        )),
        if config.index_shard_manifest {
            format!(
                "；{} 分片 {} / gzip {}",
                CORE_PACK_NAME,
                format_json_size(file_length_quietly(&core_shard_path)),
                format_json_size(file_length_quietly(
                    &core_shard_path.with_extension("json.gz")
                ))
            )
        } else {
            String::new()
        }
    ));
    progress.line(&format!("  清单文件 : {}", manifest_path.display()));
    progress.line(&format!("  索引文件 : {}", index_path.display()));
    progress.line("");

    let mut kind_counts: HashMap<&str, i32> = HashMap::new();
    let mut kind_bytes: HashMap<&str, i64> = HashMap::new();
    for group in &groups {
        *kind_counts.entry(group.kind.as_str()).or_insert(0) += 1;
        *kind_bytes.entry(group.kind.as_str()).or_insert(0) += group.total_bytes;
    }
    progress.line("分包情况：");
    for kind in [
        KIND_CORE,
        KIND_DATA_LIBRARY,
        KIND_MAP_LIBRARY,
        KIND_OBJECT_LIBRARY,
        KIND_MAP_SAMPLES,
        KIND_SOUND,
        KIND_MISC,
    ] {
        let count = kind_counts.get(kind).copied().unwrap_or(0);
        if count <= 0 {
            continue;
        }
        let bytes = kind_bytes.get(kind).copied().unwrap_or(0);
        progress.line(&format!(
            "  {:<16} 包={:>4}  字节={}",
            kind,
            count,
            format_megabytes(bytes)
        ));
    }

    progress.stage("完成");
    0
}

fn scan_assets(config: &GatewayConfig, logger: &RequestLogger) -> Vec<PackageAsset> {
    let root = &config.resource_root_full_path;
    let ignored: Vec<String> = config
        .index_ignore_dirs
        .iter()
        .map(|item| {
            item.replace('\\', "/")
                .trim()
                .trim_matches('/')
                .to_lowercase()
        })
        .filter(|item| !item.is_empty())
        .collect();
    let mut assets = Vec::new();

    for scan_root in SCAN_ROOTS {
        let directory = root.join(scan_root);
        if !directory.is_dir() {
            logger.warn(format!("资源目录不存在，跳过：{}", directory.display()));
            continue;
        }
        for entry in WalkDir::new(&directory).follow_links(false) {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    logger.warn(format!(
                        "枚举资源目录失败（已跳过部分条目）：{} 原因：{}",
                        directory.display(),
                        error
                    ));
                    break;
                }
            };
            if !entry.file_type().is_file() {
                continue;
            }
            let Ok(relative) = entry.path().strip_prefix(root) else {
                continue;
            };
            let relative_path = relative.to_string_lossy().replace('\\', "/");
            if relative_path.is_empty() || is_ignored_path(&relative_path, &ignored) {
                continue;
            }
            let mut asset = PackageAsset {
                relative_path,
                ..Default::default()
            };
            fill_file_stamp(&mut asset, entry.path());
            assets.push(asset);
        }
    }

    for relative_path in CORE_RELATIVE_PATHS
        .iter()
        .filter(|path| !path.contains('/'))
    {
        let full_path = root.join(relative_path);
        if !full_path.is_file() {
            continue;
        }
        let mut asset = PackageAsset {
            relative_path: (*relative_path).to_string(),
            ..Default::default()
        };
        fill_file_stamp(&mut asset, &full_path);
        assets.push(asset);
    }

    assets.sort_by(|left, right| compare_ci(&left.relative_path, &right.relative_path));
    assets
}

fn fill_file_stamp(asset: &mut PackageAsset, full_path: &Path) {
    match fs::metadata(full_path) {
        Ok(metadata) => {
            asset.size = metadata.len() as i64;
            asset.mtime_utc_ticks = metadata
                .modified()
                .map(system_time_to_dotnet_ticks)
                .unwrap_or(0);
        }
        Err(_) => {
            asset.size = 0;
            asset.mtime_utc_ticks = 0;
        }
    }
}

fn is_ignored_path(relative_path: &str, ignored: &[String]) -> bool {
    let relative = relative_path.to_lowercase();
    ignored.iter().any(|candidate| {
        relative == *candidate
            || relative
                .strip_prefix(candidate.as_str())
                .is_some_and(|rest| rest.starts_with('/'))
    })
}

struct GroupBuilder {
    named: HashMap<String, usize>,
    groups: Vec<PackageGroup>,
    object_buckets: BTreeMap<String, Vec<PackageAsset>>,
    object_descriptions: HashMap<String, String>,
    sound_assets: Vec<PackageAsset>,
    misc_buckets: BTreeMap<String, Vec<PackageAsset>>,
}

impl GroupBuilder {
    fn new() -> Self {
        Self {
            named: HashMap::new(),
            groups: Vec::new(),
            object_buckets: BTreeMap::new(),
            object_descriptions: HashMap::new(),
            sound_assets: Vec::new(),
            misc_buckets: BTreeMap::new(),
        }
    }

    fn get_or_create_named(&mut self, name: &str, kind: &str, description: &str) -> usize {
        let key = name.to_lowercase();
        if let Some(&index) = self.named.get(&key) {
            return index;
        }
        let index = self.groups.len();
        self.groups.push(PackageGroup {
            name: name.to_string(),
            kind: kind.to_string(),
            description: description.to_string(),
            assets: Vec::new(),
            total_bytes: 0,
        });
        self.named.insert(key, index);
        index
    }

    fn unique_name(&mut self, base_name: &str) -> String {
        let mut name = base_name.to_string();
        let mut suffix = 2;
        while self.named.contains_key(&name.to_lowercase()) {
            name = format!("{base_name}{suffix}");
            suffix += 1;
        }
        name
    }

    fn add_chunked_groups(
        &mut self,
        base_name: &str,
        kind: &str,
        description: &str,
        mut bucket_assets: Vec<PackageAsset>,
        max_package_bytes: i64,
    ) {
        if bucket_assets.is_empty() {
            return;
        }
        bucket_assets.sort_by(|left, right| compare_ci(&left.relative_path, &right.relative_path));
        let mut chunk_index = 0;
        let mut current_bytes: i64 = 0;
        let mut current: Option<usize> = None;

        for asset in bucket_assets {
            let need_new = current.is_none()
                || (current_bytes > 0
                    && current_bytes.saturating_add(asset.size) > max_package_bytes);
            if need_new {
                chunk_index += 1;
                let raw_name = if chunk_index == 1 {
                    base_name.to_string()
                } else {
                    format!("{base_name}{chunk_index}")
                };
                let unique = self.unique_name(&raw_name);
                let index = self.groups.len();
                self.named.insert(unique.to_lowercase(), index);
                self.groups.push(PackageGroup {
                    name: unique,
                    kind: kind.to_string(),
                    description: description.to_string(),
                    assets: Vec::new(),
                    total_bytes: 0,
                });
                current = Some(index);
                current_bytes = 0;
            }
            let group = &mut self.groups[current.expect("chunk group exists")];
            current_bytes = current_bytes.saturating_add(asset.size);
            group.assets.push(asset);
        }
    }
}

fn build_groups(assets: Vec<PackageAsset>, max_package_bytes: i64) -> Vec<PackageGroup> {
    let max_package_bytes = if max_package_bytes <= 0 {
        crate::config::DEFAULT_MAX_PACKAGE_MB * 1024 * 1024
    } else {
        max_package_bytes
    };
    let mut builder = GroupBuilder::new();
    let core_paths: Vec<String> = CORE_RELATIVE_PATHS
        .iter()
        .map(|path| path.to_lowercase())
        .collect();

    for asset in assets {
        let relative = asset.relative_path.clone();
        let file_name = get_file_name(&relative).to_string();
        let stem = get_file_name_without_extension(&relative).to_string();
        let directory_part = get_directory_part(&relative).to_string();

        if core_paths.contains(&relative.to_lowercase()) {
            let index =
                builder.get_or_create_named(CORE_PACK_NAME, KIND_CORE, "启动核心资源与基础图库");
            builder.groups[index].assets.push(asset);
            continue;
        }
        if directory_part.eq_ignore_ascii_case("Data") && has_library_extension(&file_name) {
            let name = format!("data-{}", sanitize_pack_name(&stem));
            let index = builder.get_or_create_named(&name, KIND_DATA_LIBRARY, &relative);
            builder.groups[index].assets.push(asset);
            continue;
        }
        if is_under_directory(&relative, "Data/Map") && has_library_extension(&file_name) {
            let base = format!("lib-{}", sanitize_pack_name(&stem));
            let name = builder.unique_name(&base);
            let index = builder.groups.len();
            builder.named.insert(name.to_lowercase(), index);
            builder.groups.push(PackageGroup {
                name,
                kind: KIND_MAP_LIBRARY.to_string(),
                description: relative,
                assets: vec![asset],
                total_bytes: 0,
            });
            continue;
        }
        if is_under_directory(&relative, "Data") {
            let mut sub_directory = get_second_segment(&relative).to_string();
            if sub_directory.is_empty() {
                sub_directory = "misc".to_string();
            }
            let bucket_key = format!("obj-{}", sanitize_pack_name(&sub_directory));
            builder.object_descriptions.insert(
                bucket_key.clone(),
                format!("Data/{sub_directory} 下的图库（按包大小上限分片）"),
            );
            builder
                .object_buckets
                .entry(bucket_key)
                .or_default()
                .push(asset);
            continue;
        }
        if is_under_directory(&relative, "Map") && has_map_extension(&file_name) {
            let map_key = sanitize_pack_name(&build_map_pack_key(&stem));
            let name = format!("maps-{map_key}");
            let description = format!("地图样本组：{map_key}");
            let index = builder.get_or_create_named(&name, KIND_MAP_SAMPLES, &description);
            builder.groups[index].assets.push(asset);
            continue;
        }
        if is_under_directory(&relative, "Sound") {
            builder.sound_assets.push(asset);
            continue;
        }
        let mut top_segment = get_first_segment(&relative).to_string();
        if top_segment.is_empty() {
            top_segment = "misc".to_string();
        }
        let bucket = format!("misc-{}", sanitize_pack_name(&top_segment));
        builder.misc_buckets.entry(bucket).or_default().push(asset);
    }

    let object_keys: Vec<String> = builder.object_buckets.keys().cloned().collect();
    for key in object_keys {
        let description = builder
            .object_descriptions
            .get(&key)
            .cloned()
            .unwrap_or_else(|| key.clone());
        let bucket = builder.object_buckets.remove(&key).unwrap_or_default();
        builder.add_chunked_groups(
            &key,
            KIND_OBJECT_LIBRARY,
            &description,
            bucket,
            max_package_bytes,
        );
    }
    let sound_assets = std::mem::take(&mut builder.sound_assets);
    builder.add_chunked_groups(
        "sound",
        KIND_SOUND,
        "Sound 音频（按包大小上限分片）",
        sound_assets,
        max_package_bytes,
    );
    let misc_keys: Vec<String> = builder.misc_buckets.keys().cloned().collect();
    for key in misc_keys {
        let bucket = builder.misc_buckets.remove(&key).unwrap_or_default();
        let description = key.clone();
        builder.add_chunked_groups(&key, KIND_MISC, &description, bucket, max_package_bytes);
    }

    // Matches the original ordering at this stage: kind, then name. Total bytes
    // are computed afterwards when assets are finalized.
    builder.groups.sort_by(|left, right| {
        let left_order = pack_kind_order(&left.kind);
        let right_order = pack_kind_order(&right.kind);
        left_order
            .cmp(&right_order)
            .then_with(|| compare_ci(&left.name, &right.name))
    });
    builder.groups
}

fn filter_groups(groups: Vec<PackageGroup>, only_names: &[String]) -> Vec<PackageGroup> {
    if only_names.is_empty() {
        return groups;
    }
    let allowed: Vec<String> = only_names.iter().map(|name| name.to_lowercase()).collect();
    groups
        .into_iter()
        .filter(|group| allowed.contains(&group.name.to_lowercase()))
        .collect()
}

fn build_manifest_document(
    groups: &[PackageGroup],
    generated_at_utc: &str,
    resource_version: &str,
    shard_manifest: bool,
) -> ManifestDocument {
    let mut packs = Vec::with_capacity(groups.len());
    let mut total_assets = 0;
    let mut total_bytes = 0;
    for group in groups {
        let assets: Vec<String> = group
            .assets
            .iter()
            .map(|asset| asset.relative_path.clone())
            .collect();
        let mut hashes: Option<BTreeMap<String, String>> = None;
        for asset in &group.assets {
            if asset.sha256.is_empty() {
                continue;
            }
            hashes
                .get_or_insert_with(BTreeMap::new)
                .insert(asset.relative_path.clone(), asset.sha256.clone());
        }
        let pack = ManifestPack {
            name: group.name.clone(),
            kind: group.kind.clone(),
            description: group.description.clone(),
            asset_count: group.assets.len() as i32,
            total_bytes: group.total_bytes,
            manifest_path: if shard_manifest {
                build_shard_relative_path(&group.name)
            } else {
                String::new()
            },
            install_root_hint: String::new(),
            assets,
            asset_hashes: hashes,
        };
        total_assets += pack.asset_count;
        total_bytes += pack.total_bytes;
        packs.push(pack);
    }
    ManifestDocument {
        generated_at_utc: generated_at_utc.to_string(),
        resource_version: resource_version.to_string(),
        pack_count: packs.len() as i32,
        total_assets,
        total_bytes,
        packs,
    }
}

fn build_index_document(
    groups: &[PackageGroup],
    generated_at_utc: &str,
    resource_version: &str,
    size_mode: &str,
    zip_sha256: &HashMap<String, String>,
    zip_sizes: &HashMap<String, i64>,
    shard_manifest: bool,
) -> IndexDocument {
    let mut sorted: Vec<&PackageGroup> = groups.iter().collect();
    sorted.sort_by(|left, right| compare_ci(&left.name, &right.name));
    let packages = sorted
        .into_iter()
        .map(|group| {
            let (sha256, size) = match (zip_sha256.get(&group.name), zip_sizes.get(&group.name)) {
                (Some(sha256), Some(size)) => (sha256.clone(), *size),
                _ => (compute_asset_digest(group), group.total_bytes),
            };
            IndexEntry {
                name: group.name.clone(),
                sha256,
                size,
                asset_count: group.assets.len() as i32,
                total_bytes: group.total_bytes,
                manifest_path: if shard_manifest {
                    Some(build_shard_relative_path(&group.name))
                } else {
                    None
                },
            }
        })
        .collect();
    IndexDocument {
        generated_at_utc: generated_at_utc.to_string(),
        resource_version: resource_version.to_string(),
        size_mode: size_mode.to_string(),
        packages,
    }
}

fn build_shard_relative_path(pack_name: &str) -> String {
    format!("{MANIFEST_DIRECTORY_NAME}/{pack_name}.json")
}

fn write_manifest_shards(
    output_directory: &Path,
    manifest: &ManifestDocument,
    logger: &RequestLogger,
) -> bool {
    let directory = output_directory.join(MANIFEST_DIRECTORY_NAME);
    if let Err(error) = fs::create_dir_all(&directory) {
        logger.error(format!(
            "创建分片清单目录失败：{} 原因：{}",
            directory.display(),
            error
        ));
        return false;
    }
    for pack in &manifest.packs {
        let shard = ManifestDocument {
            generated_at_utc: manifest.generated_at_utc.clone(),
            resource_version: manifest.resource_version.clone(),
            pack_count: 1,
            total_assets: pack.asset_count,
            total_bytes: pack.total_bytes,
            packs: vec![pack.clone()],
        };
        let shard_path = directory.join(format!("{}.json", pack.name));
        if !write_json_file(&shard_path, &shard, logger) {
            return false;
        }
        write_gzip_sidecar(&shard_path, logger);
    }
    true
}

fn write_json_file<T: Serialize>(file_path: &Path, document: &T, logger: &RequestLogger) -> bool {
    let json = match serde_json::to_string_pretty(document) {
        Ok(json) => json,
        Err(error) => {
            logger.error(format!(
                "序列化失败：{} 原因：{}",
                file_path.display(),
                error
            ));
            return false;
        }
    };
    let json = json + "\n";
    if let Err(error) = fs::write(file_path, json) {
        logger.error(format!(
            "写文件失败：{} 原因：{}",
            file_path.display(),
            error
        ));
        return false;
    }
    true
}

fn write_gzip_sidecar(file_path: &Path, logger: &RequestLogger) {
    let gzip_path = gzip_sidecar_path(file_path);
    let result = (|| -> io::Result<()> {
        let payload = fs::read(file_path)?;
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&payload)?;
        let compressed = encoder.finish()?;
        fs::write(&gzip_path, compressed)
    })();
    if let Err(error) = result {
        logger.warn(format!(
            "写 gzip 旁文件失败（客户端将拿明文 JSON）：{} 原因：{}",
            gzip_path.display(),
            error
        ));
        let _ = fs::remove_file(&gzip_path);
    }
}

fn gzip_sidecar_path(file_path: &Path) -> PathBuf {
    let mut name = file_path.as_os_str().to_os_string();
    name.push(".gz");
    PathBuf::from(name)
}

fn build_zip_package(
    root: &Path,
    output_directory: &Path,
    group: &PackageGroup,
    logger: &RequestLogger,
) -> Result<(PathBuf, String, i64), ()> {
    if let Err(error) = fs::create_dir_all(output_directory) {
        logger.error(format!(
            "打包失败：{} 原因：创建输出目录失败：{}",
            group.name, error
        ));
        return Err(());
    }
    let zip_path = output_directory.join(format!("{}.zip", group.name));
    let result = (|| -> Result<(String, i64), String> {
        let file = File::create(&zip_path).map_err(|error| error.to_string())?;
        let mut writer = ZipWriter::new(file);
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .compression_level(Some(6));
        for asset in &group.assets {
            let source_path = root.join(
                asset
                    .relative_path
                    .replace('/', std::path::MAIN_SEPARATOR_STR),
            );
            if !source_path.is_file() {
                logger.warn(format!(
                    "打包时源文件已消失，已跳过：{}",
                    asset.relative_path
                ));
                continue;
            }
            let entry_name = format!("Packages/{}/{}", group.name, asset.relative_path);
            let mut source = File::open(&source_path).map_err(|error| error.to_string())?;
            let source_length = source
                .metadata()
                .map(|metadata| metadata.len())
                .unwrap_or(asset.size.max(0) as u64);
            writer
                .start_file(
                    entry_name,
                    options.large_file(source_length > u32::MAX as u64),
                )
                .map_err(|error| error.to_string())?;
            io::copy(&mut source, &mut writer).map_err(|error| error.to_string())?;
        }
        writer.finish().map_err(|error| error.to_string())?;
        let zip_size = fs::metadata(&zip_path)
            .map_err(|error| error.to_string())?
            .len() as i64;
        let sha256 = compute_file_sha256(&zip_path).map_err(|error| error.to_string())?;
        let sha_path = PathBuf::from(format!("{}.sha256", zip_path.display()));
        fs::write(sha_path, sha256.as_bytes()).map_err(|error| error.to_string())?;
        Ok((sha256, zip_size))
    })();

    match result {
        Ok((sha256, zip_size)) => Ok((zip_path, sha256, zip_size)),
        Err(error) => {
            logger.error(format!("打包失败：{} 原因：{}", group.name, error));
            let _ = fs::remove_file(&zip_path);
            Err(())
        }
    }
}

fn read_or_compute_zip_sha256(zip_path: &Path) -> String {
    let sha_path = PathBuf::from(format!("{}.sha256", zip_path.display()));
    if let Ok(existing) = fs::read_to_string(&sha_path) {
        let existing = existing.trim();
        if existing.len() == 64 {
            return existing.to_lowercase();
        }
    }
    compute_file_sha256(zip_path)
        .map(|sha| sha.to_lowercase())
        .unwrap_or_default()
}

struct HashStats {
    reused_count: i32,
    computed_count: i32,
    reused_bytes: i64,
    failed: i32,
}

fn compute_asset_hashes(
    root: &Path,
    groups: &mut [PackageGroup],
    logger: &RequestLogger,
    progress: &dyn IndexProgress,
    cache: &LoadedHashCache,
    incremental: bool,
) -> HashStats {
    let mut total_count = 0i32;
    let mut reused_count = 0i32;
    let mut reused_bytes = 0i64;
    let mut pending: Vec<(usize, usize, PathBuf, i64)> = Vec::new();
    let mut pending_bytes = 0i64;

    for (group_index, group) in groups.iter_mut().enumerate() {
        for (asset_index, asset) in group.assets.iter_mut().enumerate() {
            total_count += 1;
            if incremental {
                if let Some(entry) =
                    cache.matches(&asset.relative_path, asset.size, asset.mtime_utc_ticks)
                {
                    asset.sha256 = entry.sha256.clone();
                    reused_count += 1;
                    reused_bytes += asset.size;
                    continue;
                }
            }
            let full_path = root.join(
                asset
                    .relative_path
                    .replace('/', std::path::MAIN_SEPARATOR_STR),
            );
            pending.push((group_index, asset_index, full_path, asset.size));
            pending_bytes += asset.size;
        }
    }

    progress.line(&format!(
        "增量哈希：复用 {} 个 / 重算 {} 个（共 {} 个{}）",
        reused_count,
        pending.len(),
        total_count,
        if reused_count > 0 {
            format!("，复用省掉 {} 读盘", format_megabytes(reused_bytes))
        } else {
            String::new()
        }
    ));
    progress.stage(&format!(
        "计算内容哈希（复用 {} 个 / 重算 {} 个）",
        reused_count,
        pending.len()
    ));

    if pending.is_empty() {
        progress.percent(100);
        return HashStats {
            reused_count,
            computed_count: 0,
            reused_bytes,
            failed: 0,
        };
    }

    let worker_count = hash_parallelism().min(pending.len());
    let next_index = AtomicUsize::new(0);
    let done_bytes = AtomicI64::new(0);
    let reported_bytes = AtomicI64::new(0);
    let reported_percent = AtomicI32::new(0);
    let failed = AtomicI32::new(0);
    let computed = AtomicI32::new(0);
    let results: Vec<Mutex<Option<String>>> = pending.iter().map(|_| Mutex::new(None)).collect();

    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for _ in 0..worker_count {
            let next_index = &next_index;
            let done_bytes = &done_bytes;
            let reported_bytes = &reported_bytes;
            let reported_percent = &reported_percent;
            let failed = &failed;
            let computed = &computed;
            let pending = &pending;
            let results = &results;
            handles.push(scope.spawn(move || loop {
                let index = next_index.fetch_add(1, Ordering::Relaxed);
                let Some((_, _, full_path, size)) = pending.get(index) else {
                    break;
                };
                let sha256 = try_compute_file_sha256(full_path);
                if sha256.is_empty() {
                    failed.fetch_add(1, Ordering::Relaxed);
                } else {
                    computed.fetch_add(1, Ordering::Relaxed);
                }
                if let Ok(mut slot) = results[index].lock() {
                    *slot = Some(sha256);
                }
                let total = done_bytes.fetch_add(*size, Ordering::Relaxed) + *size;
                let reported = reported_bytes.load(Ordering::Relaxed);
                if total - reported >= HASH_PROGRESS_STEP_BYTES
                    && reported_bytes
                        .compare_exchange(reported, total, Ordering::Relaxed, Ordering::Relaxed)
                        .is_ok()
                {
                    progress.line(&format!(
                        "  哈希进行中：已读 {}（本批 {} 个文件）",
                        format_megabytes(total),
                        pending.len()
                    ));
                }
                if pending_bytes > 0 {
                    let percent = ((total as i128 * 100) / pending_bytes as i128).min(100) as i32;
                    let mut current = reported_percent.load(Ordering::Relaxed);
                    while percent > current {
                        match reported_percent.compare_exchange(
                            current,
                            percent,
                            Ordering::Relaxed,
                            Ordering::Relaxed,
                        ) {
                            Ok(_) => {
                                progress.percent(percent);
                                break;
                            }
                            Err(actual) => current = actual,
                        }
                    }
                }
            }));
        }
        for handle in handles {
            if handle.join().is_err() {
                logger.warn("并行计算内容哈希中断：工作线程异常退出");
            }
        }
    });

    for (index, (group_index, asset_index, _, _)) in pending.iter().enumerate() {
        if let Ok(Some(sha256)) = results[index].lock().map(|slot| slot.clone()) {
            groups[*group_index].assets[*asset_index].sha256 = sha256;
        }
    }

    HashStats {
        reused_count,
        computed_count: computed.load(Ordering::Relaxed),
        reused_bytes,
        failed: failed.load(Ordering::Relaxed),
    }
}

fn hash_parallelism() -> usize {
    std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(1)
        .clamp(1, MAX_HASH_PARALLELISM)
}

fn try_compute_file_sha256(file_path: &Path) -> String {
    compute_file_sha256(file_path).unwrap_or_default()
}

fn compute_file_sha256(file_path: &Path) -> io::Result<String> {
    let mut file = File::open(file_path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 256 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(lower_hex(&hasher.finalize()))
}

fn lower_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    output
}

fn compute_asset_digest(group: &PackageGroup) -> String {
    let mut payload = String::new();
    for asset in &group.assets {
        payload.push_str(&asset.relative_path);
        payload.push('\n');
        payload.push_str(&asset.size.to_string());
        payload.push('\n');
    }
    let digest = Sha256::digest(payload.as_bytes());
    lower_hex(&digest)
}

fn normalize_root(value: &str) -> String {
    let trimmed = value.trim().trim_end_matches(['\\', '/']);
    if cfg!(windows) {
        trimmed.replace('/', "\\").to_lowercase()
    } else {
        trimmed.to_lowercase()
    }
}

fn load_hash_cache(cache_path: &Path, root: &Path) -> LoadedHashCache {
    let mut loaded = LoadedHashCache::default();
    if cache_path.as_os_str().is_empty() {
        loaded.notice = "缓存路径为空".to_string();
        return loaded;
    }
    if !cache_path.is_file() {
        loaded.notice = "缓存文件不存在（首次构建，需要全量算一遍）".to_string();
        return loaded;
    }
    let text = match fs::read_to_string(cache_path) {
        Ok(text) => text,
        Err(error) => {
            loaded.notice = format!("缓存读取失败（按全量处理）：{error}");
            return loaded;
        }
    };
    if text.trim().is_empty() {
        loaded.notice = "缓存文件是空的".to_string();
        return loaded;
    }
    let value: serde_json::Value = match serde_json::from_str(&text) {
        Ok(value) => value,
        Err(error) => {
            loaded.notice = format!("缓存读取失败（按全量处理）：{error}");
            return loaded;
        }
    };
    let Some(object) = value.as_object() else {
        loaded.notice = "缓存内容无法解析".to_string();
        return loaded;
    };
    let version = get_ci(object, "Version").and_then(|value| value.as_i64());
    let Some(version) = version else {
        loaded.notice = "缓存内容无法解析：缺少 Version".to_string();
        return loaded;
    };
    if version != 1 {
        loaded.notice = format!("缓存版本是 {version}，当前需要 1（旧格式已作废）");
        return loaded;
    }
    let document_root = get_ci(object, "Root").and_then(|value| value.as_str());
    if normalize_root(document_root.unwrap_or("")) != normalize_root(&root.to_string_lossy()) {
        loaded.notice = format!(
            "缓存属于另一个资源根（{}），与本次 {} 不符",
            document_root.unwrap_or("(空)"),
            root.display()
        );
        return loaded;
    }
    let Some(entries_value) = get_ci(object, "Entries") else {
        loaded.notice = "缓存里没有 Entries".to_string();
        return loaded;
    };
    if entries_value.is_null() {
        loaded.notice = "缓存里没有 Entries".to_string();
        return loaded;
    }
    let Some(entries) = entries_value.as_object() else {
        loaded.notice = "缓存内容无法解析：Entries 不是对象".to_string();
        return loaded;
    };
    let mut count = 0usize;
    for (key, value) in entries {
        if key.trim().is_empty() {
            continue;
        }
        let Some(entry_object) = value.as_object() else {
            loaded.notice = "缓存内容无法解析：条目不是对象".to_string();
            loaded.items.clear();
            return loaded;
        };
        let size = get_ci(entry_object, "Size").and_then(|value| value.as_i64());
        let mtime = get_ci(entry_object, "MTimeUtcTicks").and_then(|value| value.as_i64());
        let sha = get_ci(entry_object, "Sha256").and_then(|value| value.as_str());
        let (Some(size), Some(mtime), Some(sha)) = (size, mtime, sha) else {
            loaded.notice = "缓存内容无法解析：条目字段不完整".to_string();
            loaded.items.clear();
            return loaded;
        };
        if sha.len() != 64 {
            continue;
        }
        count += 1;
        loaded.items.insert(
            key.to_lowercase(),
            HashCacheItem {
                original_path: key.clone(),
                entry: HashCacheEntry {
                    size,
                    mtime_utc_ticks: mtime,
                    sha256: sha.to_string(),
                },
            },
        );
    }
    loaded.usable = true;
    loaded.notice = format!("命中已有缓存，共 {count} 条记录");
    loaded
}

fn get_ci<'a>(
    object: &'a serde_json::Map<String, serde_json::Value>,
    name: &str,
) -> Option<&'a serde_json::Value> {
    object
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value)
}

fn build_hash_cache_entries(
    groups: &[PackageGroup],
    carry_over: Option<&LoadedHashCache>,
) -> HashMap<String, HashCacheItem> {
    let mut entries: HashMap<String, HashCacheItem> = HashMap::new();
    if let Some(cache) = carry_over {
        for (key, item) in &cache.items {
            entries.insert(key.clone(), item.clone());
        }
    }
    for group in groups {
        for asset in &group.assets {
            if asset.sha256.is_empty() {
                continue;
            }
            entries.insert(
                asset.relative_path.to_lowercase(),
                HashCacheItem {
                    original_path: asset.relative_path.clone(),
                    entry: HashCacheEntry {
                        size: asset.size,
                        mtime_utc_ticks: asset.mtime_utc_ticks,
                        sha256: asset.sha256.to_lowercase(),
                    },
                },
            );
        }
    }
    entries
}

fn save_hash_cache(
    cache_path: &Path,
    root: &Path,
    entries: &HashMap<String, HashCacheItem>,
) -> bool {
    if cache_path.as_os_str().is_empty() {
        return false;
    }
    let Ok(()) = fs::create_dir_all(cache_path.parent().unwrap_or_else(|| Path::new("."))) else {
        return false;
    };
    let mut keys: Vec<&String> = entries.keys().collect();
    keys.sort_by(|left, right| {
        compare_ci(
            &entries[*left].original_path,
            &entries[*right].original_path,
        )
    });
    let mut serialized_entries = BTreeMap::new();
    for key in keys {
        let item = &entries[key];
        if item.entry.sha256.is_empty() {
            continue;
        }
        serialized_entries.insert(item.original_path.clone(), item.entry.clone());
    }
    let document = HashCacheDocument {
        version: 1,
        root: root.to_string_lossy().to_string(),
        entries: serialized_entries,
    };
    let Ok(text) = serde_json::to_string(&document) else {
        return false;
    };
    let temporary = PathBuf::from(format!("{}.tmp", cache_path.display()));
    if fs::write(&temporary, text).is_err() {
        let _ = fs::remove_file(&temporary);
        return false;
    }
    if fs::rename(&temporary, cache_path).is_err() {
        let _ = fs::remove_file(cache_path);
        if fs::rename(&temporary, cache_path).is_err() {
            let _ = fs::remove_file(&temporary);
            return false;
        }
    }
    true
}

fn compare_ci(left: &str, right: &str) -> std::cmp::Ordering {
    left.to_lowercase().cmp(&right.to_lowercase())
}

fn pack_kind_order(kind: &str) -> i32 {
    if kind.eq_ignore_ascii_case(KIND_CORE) {
        0
    } else if kind.eq_ignore_ascii_case(KIND_DATA_LIBRARY) {
        2
    } else if kind.eq_ignore_ascii_case(KIND_MAP_LIBRARY) {
        3
    } else if kind.eq_ignore_ascii_case(KIND_OBJECT_LIBRARY) {
        4
    } else if kind.eq_ignore_ascii_case(KIND_MAP_SAMPLES) {
        5
    } else if kind.eq_ignore_ascii_case(KIND_SOUND) {
        6
    } else {
        7
    }
}

fn sanitize_pack_name(value: &str) -> String {
    if value.trim().is_empty() {
        return "misc".to_string();
    }
    let mut sanitized = String::with_capacity(value.len());
    for ch in value.chars() {
        if ch.is_alphanumeric() {
            sanitized.extend(ch.to_lowercase());
        } else {
            sanitized.push('-');
        }
    }
    let sanitized = sanitized.trim_matches('-').to_string();
    if sanitized.is_empty() {
        "misc".to_string()
    } else {
        sanitized
    }
}

fn build_map_pack_key(file_name_without_extension: &str) -> String {
    if file_name_without_extension.trim().is_empty() {
        return "misc".to_string();
    }
    let trimmed_end = file_name_without_extension
        .trim_end_matches(|ch: char| ch.is_numeric())
        .trim_end_matches(['_', '-', ' ']);
    if trimmed_end.trim().is_empty() {
        "numeric".to_string()
    } else {
        trimmed_end.to_string()
    }
}

fn has_library_extension(file_name: &str) -> bool {
    let lower = file_name.to_lowercase();
    lower.ends_with(".lib")
}

fn has_map_extension(file_name: &str) -> bool {
    file_name.to_lowercase().ends_with(".map")
}

fn is_under_directory(relative_path: &str, directory: &str) -> bool {
    relative_path
        .get(..directory.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(directory))
        && relative_path
            .as_bytes()
            .get(directory.len())
            .is_some_and(|byte| *byte == b'/')
}

fn get_file_name(relative_path: &str) -> &str {
    relative_path
        .rsplit_once('/')
        .map_or(relative_path, |(_, name)| name)
}

fn get_file_name_without_extension(relative_path: &str) -> &str {
    let file_name = get_file_name(relative_path);
    match file_name.rfind('.') {
        Some(index) if index > 0 => &file_name[..index],
        _ => file_name,
    }
}

fn get_directory_part(relative_path: &str) -> &str {
    relative_path
        .rsplit_once('/')
        .map_or("", |(directory, _)| directory)
}

fn get_first_segment(relative_path: &str) -> &str {
    relative_path.split_once('/').map_or("", |(first, _)| first)
}

fn get_second_segment(relative_path: &str) -> &str {
    let Some((_, rest)) = relative_path.split_once('/') else {
        return "";
    };
    rest.split_once('/').map_or("", |(second, _)| second)
}

fn file_length_quietly(path: &Path) -> i64 {
    fs::metadata(path)
        .ok()
        .filter(|metadata| metadata.is_file())
        .map(|metadata| metadata.len() as i64)
        .unwrap_or(0)
}

fn format_megabytes(bytes: i64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

fn format_json_size(bytes: i64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format_megabytes(bytes)
    }
}

fn shorten(value: &str) -> String {
    if value.is_empty() {
        "(空)".to_string()
    } else {
        let prefix: String = value.chars().take(12).collect();
        if value.chars().count() <= 12 {
            prefix
        } else {
            format!("{prefix}…")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;

    #[derive(Default)]
    struct MemoryProgress {
        lines: StdMutex<Vec<String>>,
    }

    impl IndexProgress for MemoryProgress {
        fn line(&self, message: &str) {
            self.lines.lock().unwrap().push(message.to_string());
        }
    }

    fn fixture() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        fs::create_dir_all(root.join("Data/Map/WemadeMir2")).unwrap();
        fs::create_dir_all(root.join("Data/Monster")).unwrap();
        fs::create_dir_all(root.join("Map")).unwrap();
        fs::create_dir_all(root.join("Sound")).unwrap();
        fs::write(root.join("Data/Title.Lib"), b"title").unwrap();
        fs::write(root.join("Data/Magic.Lib"), b"magic").unwrap();
        fs::write(root.join("Data/Map/WemadeMir2/Objects.Lib"), b"objects").unwrap();
        fs::write(root.join("Data/Monster/000.Lib"), b"monster").unwrap();
        fs::write(root.join("Map/0100.map"), b"map0").unwrap();
        fs::write(root.join("Map/hy01-hell.map"), b"map1").unwrap();
        fs::write(root.join("Sound/1.wav"), b"sound").unwrap();
        fs::write(root.join("Language.ini"), b"lang").unwrap();
        dir
    }

    fn config_for(root: &Path, out: &Path) -> GatewayConfig {
        let base = root.parent().unwrap();
        let args = vec![
            "--root".to_string(),
            root.to_string_lossy().into_owned(),
            "--index-out".to_string(),
            out.to_string_lossy().into_owned(),
        ];
        GatewayConfig::load_with_base(&base.join("none.ini"), &args, base)
    }

    #[test]
    fn builder_writes_manifest_index_shards_and_hashes() {
        let dir = fixture();
        let root = dir.path().join("root");
        let out = dir.path().join("out");
        let config = config_for(&root, &out);
        let logger = RequestLogger::new(None, false, None);
        let progress = MemoryProgress::default();
        assert_eq!(run(&config, &logger, &progress), 0);

        let index: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(out.join(INDEX_FILE_NAME)).unwrap()).unwrap();
        assert_eq!(index["SizeMode"], "assets");
        let names: Vec<&str> = index["Packages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["Name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            vec![
                "core-startup",
                "data-magic",
                "lib-objects",
                "maps-hy01-hell",
                "maps-numeric",
                "obj-monster",
                "sound"
            ]
        );
        let core = &index["Packages"][0];
        assert_eq!(core["AssetCount"], 2);
        assert_eq!(core["TotalBytes"], 9);
        assert_eq!(core["ManifestPath"], "manifests/core-startup.json");
        let manifest: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(out.join(MANIFEST_FILE_NAME)).unwrap())
                .unwrap();
        assert_eq!(manifest["PackCount"], 7);
        assert_eq!(manifest["TotalAssets"], 8);
        assert_eq!(manifest["TotalBytes"], 41);
        assert_eq!(manifest["Packs"][0]["Name"], "core-startup");
        assert_eq!(
            manifest["Packs"][0]["Assets"]
                .as_array()
                .unwrap()
                .iter()
                .map(|value| value.as_str().unwrap())
                .collect::<Vec<_>>(),
            vec!["Data/Title.Lib", "Language.ini"]
        );
        assert_eq!(
            manifest["Packs"][0]["AssetHashes"]["Language.ini"],
            lower_hex(&Sha256::digest(b"lang"))
        );
        for line in progress.lines.lock().unwrap().iter() {
            assert!(!line.contains("\\u542f"), "unexpected escaped text");
        }
        let shard: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(out.join("manifests/core-startup.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(shard["PackCount"], 1);
        assert_eq!(shard["Packs"][0]["Name"], "core-startup");
        assert!(out.join("bootstrap-package-index.json.gz").is_file());
        assert!(out.join("manifests/core-startup.json.gz").is_file());
        let cache: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(out.join(".hash-cache.json")).unwrap())
                .unwrap();
        assert_eq!(cache["Version"], 1);
        assert_eq!(cache["Entries"].as_object().unwrap().len(), 8);
        // Digest must match the original "<path>\n<size>\n" format.
        let expected_digest = {
            let mut hasher = Sha256::new();
            hasher.update(b"Data/Title.Lib\n5\nLanguage.ini\n4\n");
            lower_hex(&hasher.finalize())
        };
        assert_eq!(index["Packages"][0]["Sha256"], expected_digest);
    }

    #[test]
    fn incremental_hash_reuses_unchanged_and_recomputes_changed() {
        let dir = fixture();
        let root = dir.path().join("root");
        let out = dir.path().join("out");
        let config = config_for(&root, &out);
        let logger = RequestLogger::new(None, false, None);
        assert_eq!(run(&config, &logger, &MemoryProgress::default()), 0);
        let first: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(out.join(MANIFEST_FILE_NAME)).unwrap())
                .unwrap();
        let first_hash = first["Packs"][1]["AssetHashes"]["Data/Magic.Lib"]
            .as_str()
            .unwrap()
            .to_string();
        let progress = MemoryProgress::default();
        assert_eq!(run(&config, &logger, &progress), 0);
        assert!(progress
            .lines
            .lock()
            .unwrap()
            .iter()
            .any(|line| line.contains("复用 8 个 / 重算 0 个")));

        // Same length, changed content and mtime: the content hash must change.
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(root.join("Data/Magic.Lib"), b"MAGIC").unwrap();
        let progress = MemoryProgress::default();
        assert_eq!(run(&config, &logger, &progress), 0);
        assert!(progress
            .lines
            .lock()
            .unwrap()
            .iter()
            .any(|line| line.contains("复用 7 个 / 重算 1 个")));
        let second: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(out.join(MANIFEST_FILE_NAME)).unwrap())
                .unwrap();
        let second_hash = second["Packs"][1]["AssetHashes"]["Data/Magic.Lib"]
            .as_str()
            .unwrap();
        assert_ne!(first_hash, second_hash);
        assert_eq!(second_hash, lower_hex(&Sha256::digest(b"MAGIC")));
    }

    #[test]
    fn corrupted_cache_falls_back_to_full_rehash() {
        let dir = fixture();
        let root = dir.path().join("root");
        let out = dir.path().join("out");
        let config = config_for(&root, &out);
        fs::create_dir_all(&out).unwrap();
        fs::write(out.join(".hash-cache.json"), "{not-json").unwrap();
        let logger = RequestLogger::new(None, false, None);
        let progress = MemoryProgress::default();
        assert_eq!(run(&config, &logger, &progress), 0);
        assert!(progress
            .lines
            .lock()
            .unwrap()
            .iter()
            .any(|line| line.contains("复用 0 个 / 重算 8 个")));
        let cache: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(out.join(".hash-cache.json")).unwrap())
                .unwrap();
        assert_eq!(cache["Entries"].as_object().unwrap().len(), 8);
    }

    #[test]
    fn filters_packages_and_carries_other_hash_cache_entries() {
        let dir = fixture();
        let root = dir.path().join("root");
        let out = dir.path().join("out");
        let base = root.parent().unwrap();
        let args = vec![
            "--root".to_string(),
            root.to_string_lossy().into_owned(),
            "--index-out".to_string(),
            out.to_string_lossy().into_owned(),
        ];
        let all = GatewayConfig::load_with_base(&base.join("none.ini"), &args, base);
        let logger = RequestLogger::new(None, false, None);
        assert_eq!(run(&all, &logger, &MemoryProgress::default()), 0);

        let mut args = args;
        args.push("--index-only=data-magic".to_string());
        let only = GatewayConfig::load_with_base(&base.join("none.ini"), &args, base);
        let progress = MemoryProgress::default();
        assert_eq!(run(&only, &logger, &progress), 0);
        let index: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(out.join(INDEX_FILE_NAME)).unwrap()).unwrap();
        let packages = index["Packages"].as_array().unwrap();
        assert_eq!(packages.len(), 1);
        assert_eq!(packages[0]["Name"], "data-magic");
        let cache: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(out.join(".hash-cache.json")).unwrap())
                .unwrap();
        assert_eq!(cache["Entries"].as_object().unwrap().len(), 8);
        assert!(progress
            .lines
            .lock()
            .unwrap()
            .iter()
            .any(|line| line.contains("复用 1 个 / 重算 0 个")));
    }

    #[test]
    fn zip_mode_uses_real_zip_digest_and_sha_sidecar() {
        let dir = fixture();
        let root = dir.path().join("root");
        let out = dir.path().join("out");
        let base = root.parent().unwrap();
        let args = vec![
            "--root".to_string(),
            root.to_string_lossy().into_owned(),
            "--index-out".to_string(),
            out.to_string_lossy().into_owned(),
            "--index-zip".to_string(),
        ];
        let config = GatewayConfig::load_with_base(&base.join("none.ini"), &args, base);
        let logger = RequestLogger::new(None, false, None);
        assert_eq!(run(&config, &logger, &MemoryProgress::default()), 0);
        let index: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(out.join(INDEX_FILE_NAME)).unwrap()).unwrap();
        assert_eq!(index["SizeMode"], "zip");
        let core = &index["Packages"][0];
        let zip_path = out.join("core-startup.zip");
        let sidecar = fs::read_to_string(out.join("core-startup.zip.sha256")).unwrap();
        assert_eq!(sidecar.len(), 64);
        assert!(!sidecar.contains('\n'));
        assert_eq!(core["Sha256"], sidecar.as_str());
        assert_eq!(core["Size"], fs::metadata(&zip_path).unwrap().len());
        let file = File::open(&zip_path).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        let names: Vec<String> = (0..archive.len())
            .map(|index| archive.by_index(index).unwrap().name().to_string())
            .collect();
        assert!(names.contains(&"Packages/core-startup/Data/Title.Lib".to_string()));
        assert!(names.contains(&"Packages/core-startup/Language.ini".to_string()));
        let mut contents = String::new();
        archive
            .by_name("Packages/core-startup/Language.ini")
            .unwrap()
            .read_to_string(&mut contents)
            .unwrap();
        assert_eq!(contents, "lang");
    }

    #[test]
    fn index_only_miss_and_empty_root_return_original_exit_codes() {
        let dir = fixture();
        let root = dir.path().join("root");
        let out = dir.path().join("out");
        let base = root.parent().unwrap();
        let logger = RequestLogger::new(None, false, None);
        let args = vec![
            "--root".to_string(),
            root.to_string_lossy().into_owned(),
            "--index-out".to_string(),
            out.to_string_lossy().into_owned(),
            "--index-only=missing-pack".to_string(),
        ];
        let config = GatewayConfig::load_with_base(&base.join("none.ini"), &args, base);
        assert_eq!(run(&config, &logger, &MemoryProgress::default()), 3);

        let empty = dir.path().join("empty");
        fs::create_dir_all(&empty).unwrap();
        let args = vec!["--root".to_string(), empty.to_string_lossy().into_owned()];
        let config = GatewayConfig::load_with_base(&base.join("none.ini"), &args, base);
        assert_eq!(run(&config, &logger, &MemoryProgress::default()), 3);
    }
}
