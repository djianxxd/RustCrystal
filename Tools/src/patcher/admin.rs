//! `AutoPatcherAdminV2` 的 Rust 重写（现代化 eframe/egui 窗体）。
//!
//! 保留 C# 版核心流程：比较预览 → 暂存区上传 → 尺寸验证 → 原子提升 → 旧文件清理，
//! 以及仅更新 PList、下载远端数据、清空远端、连接测试与安全路径校验。

use super::plist::{
    build_integrity_manifest, build_release_manifest, compare, parse_plist, release_manifest_to_files,
    safe_client_path, scan_local_files, sha256_bytes, sha256_file, validate_manifest_paths,
    verify_and_attach_integrity, verify_release_bundle, write_plist, FileInformation,
    IntegrityManifest, PatchCompareResult, ReleasePointer, Settings, CONTENT_OBJECTS_DIR,
    INTEGRITY_FILE_NAME, PATCH_FILE_NAME, RELEASE_MANIFEST_DIR, RELEASE_POINTER_FILE,
    RELEASE_VERSION, STAGING_DIRECTORY_NAME,
};
use super::transport::{combine_remote, create_transport, normalize_remote, remote_dir, Transport};
use crate::theme::{self, color};
use crate::ui as tool_ui;
use eframe::egui;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MAX_DECOMPRESS_BYTES: u64 = 512 * 1024 * 1024;
const TEMP_UPLOAD: &str = "Out";
const TEMP_DOWNLOAD: &str = "In";

#[derive(Clone, Debug)]
pub struct PreviewRow {
    pub action: String,
    pub path: String,
    pub size: String,
    pub progress: u8,
}

#[derive(Clone, Debug)]
pub struct PublishSummary {
    pub uploaded: usize,
    pub added: usize,
    pub changed: usize,
    pub removed: usize,
    pub original_bytes: i64,
    pub compressed_bytes: i64,
    pub elapsed: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TaskKind {
    TestConnection,
    Compare,
    Publish,
    Download,
    UpdatePList,
    ClearRepository,
}

impl TaskKind {
    fn name(self) -> &'static str {
        match self {
            TaskKind::TestConnection => "测试连接",
            TaskKind::Compare => "比较文件",
            TaskKind::Publish => "发布更改",
            TaskKind::Download => "下载远端数据",
            TaskKind::UpdatePList => "仅上传 PList 清单",
            TaskKind::ClearRepository => "清空远端仓库",
        }
    }
}

/// 后台线程向 UI 发出的确认请求。
struct ConfirmRequest {
    message: String,
    respond: mpsc::Sender<bool>,
}

/// 从远端取得的一份补丁清单（PList + 完整性清单的原始字节用于并发变更检测）。
#[derive(Clone, Copy, PartialEq, Eq)]
enum ManifestSource {
    Legacy,
    Versioned,
}

struct FetchedManifest {
    list: Vec<FileInformation>,
    plist_raw: Option<Vec<u8>>,
    integrity_raw: Option<Vec<u8>>,
    source: ManifestSource,
    release_sequence: Option<u64>,
    release_manifest_sha256: Option<String>,
}

/// 本地已安装的版本化发布序号，用于防止服务端把客户端回滚到旧签名版本。
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
struct InstalledRelease {
    sequence: u64,
    manifest_sha256: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
struct RollbackState {
    #[serde(default)]
    clients: std::collections::BTreeMap<String, InstalledRelease>,
}

fn rollback_state_path() -> PathBuf {
    if let Some(path) = std::env::var_os("RUSTCRYSTAL_PATCHER_STATE") {
        if !path.is_empty() {
            return PathBuf::from(path);
        }
    }
    if let Some(dir) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(dir).join("RustCrystal").join("patcher-state.json");
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join(".rustcrystal").join("patcher-state.json");
    }
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(".rustcrystal-patch-state.json")
}

fn rollback_key(settings: &Settings, root_path: &str) -> String {
    format!(
        "{}\n{}\n{}",
        settings.host.trim().to_ascii_lowercase(),
        normalize_remote(root_path),
        settings.client.trim().replace('\\', "/").to_ascii_lowercase()
    )
}

fn load_rollback_state(path: &Path) -> RollbackState {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<RollbackState>(&bytes).ok())
        .unwrap_or_default()
}

fn save_rollback_state(path: &Path, state: &RollbackState) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("创建补丁状态目录 {} 失败：{e}", parent.display()))?;
    }
    let bytes = serde_json::to_vec_pretty(state)
        .map_err(|e| format!("序列化补丁状态失败：{e}"))?;
    let tmp = path.with_extension("json.tmp");
    let mut file = std::fs::OpenOptions::new()
        .create(true).truncate(true).write(true).open(&tmp)
        .map_err(|e| format!("写入补丁状态 {} 失败：{e}", tmp.display()))?;
    file.write_all(&bytes)
        .map_err(|e| format!("写入补丁状态 {} 失败：{e}", tmp.display()))?;
    file.sync_all()
        .map_err(|e| format!("同步补丁状态 {} 失败：{e}", tmp.display()))?;
    drop(file);
    std::fs::rename(&tmp, path)
        .map_err(|e| format!("替换补丁状态 {} 失败：{e}", path.display()))
}

/// 序号变小 = 回滚；序号相同但清单不同 = 同序号分叉，两者都拒绝。
fn enforce_no_rollback(
    state_path: &Path,
    key: &str,
    sequence: u64,
    manifest_sha256: &str,
) -> Result<(), String> {
    let state = load_rollback_state(state_path);
    if let Some(installed) = state.clients.get(key) {
        if sequence < installed.sequence {
            return Err(format!(
                "拒绝回滚：远端发布序号 {sequence} 小于本机已安装序号 {}",
                installed.sequence
            ));
        }
        if sequence == installed.sequence
            && !installed.manifest_sha256.eq_ignore_ascii_case(manifest_sha256)
        {
            return Err(format!(
                "拒绝可疑发布：同一序号 {sequence} 对应了不同清单，可能发生分叉或替换攻击"
            ));
        }
    }
    Ok(())
}

fn record_installed_release(
    state_path: &Path,
    key: &str,
    sequence: u64,
    manifest_sha256: &str,
) -> Result<(), String> {
    let mut state = load_rollback_state(state_path);
    if let Some(installed) = state.clients.get(key) {
        if sequence < installed.sequence {
            return Err("内部错误：尝试记录比已安装更旧的发布序号".into());
        }
    }
    state.clients.insert(key.to_string(), InstalledRelease {
        sequence,
        manifest_sha256: manifest_sha256.to_ascii_lowercase(),
    });
    save_rollback_state(state_path, &state)
}

#[derive(Default)]
pub struct PatcherState {
    pub busy: bool,
    pub operation: String,
    pub action: String,
    pub file: String,
    pub speed: String,
    pub overall: f32,
    pub connections: (usize, usize),
    pub rows: Vec<PreviewRow>,
    pub added: usize,
    pub changed: usize,
    pub unchanged: usize,
    pub deleted: usize,
    pub upload_bytes: i64,
    pub ready_to_publish: bool,
    pub message: String,
    pub tone: egui::Color32,
    pub filter: String,
    pub dialog: Option<(String, String, bool)>,
    pub publish_result: Option<PublishSummary>,
    /// 比较阶段记录的远端 PList 字节，用于发布前检测并发变更。
    baseline_plist: Option<Vec<u8>>,
    /// 比较阶段记录的远端完整性清单原始字节；签名/哈希更新同样算并发变更。
    baseline_integrity: Option<Vec<u8>>,
}

pub struct PatcherApp {
    settings: Settings,
    state: Arc<Mutex<PatcherState>>,
    cancel: Arc<AtomicBool>,
    confirm: Arc<Mutex<Option<ConfirmRequest>>>,
    confirm_clear: bool,
}

impl PatcherApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::setup(&cc.egui_ctx, "自动补丁管理工具 · Rust");
        let settings = Settings::load();
        let state = PatcherState {
            tone: color::TEXT_MUTED,
            message: "就绪。请先设置客户端目录与主机地址，再运行「比较」。".into(),
            filter: "全部".into(),
            ..Default::default()
        };
        Self {
            settings,
            state: Arc::new(Mutex::new(state)),
            cancel: Arc::new(AtomicBool::new(false)),
            confirm: Arc::new(Mutex::new(None)),
            confirm_clear: false,
        }
    }

    fn report(&self, f: impl FnOnce(&mut PatcherState)) {
        if let Ok(mut s) = self.state.lock() {
            f(&mut s);
        }
    }

    fn start_task(&mut self, kind: TaskKind) {
        if self.state.lock().map(|s| s.busy).unwrap_or(false) {
            return;
        }
        let mut settings = self.settings.clone();
        settings.normalize_host();
        if let Err(e) = settings.save() {
            self.report(|s| {
                s.message = format!("保存配置失败：{e}");
                s.tone = color::WARNING;
            });
        }
        self.settings = settings.clone();

        if kind == TaskKind::ClearRepository {
            self.confirm_clear = true;
            return;
        }
        self.launch(kind, settings);
    }

    fn launch(&mut self, kind: TaskKind, settings: Settings) {
        self.cancel.store(false, Ordering::Relaxed);
        self.report(|s| {
            s.busy = true;
            s.operation = kind.name().into();
            s.action = format!("{}…", kind.name());
            s.file.clear();
            s.speed.clear();
            s.overall = 0.0;
            s.connections = (0, 0);
            s.tone = color::CYAN;
            s.message = format!("正在{}…", kind.name());
        });
        *self.confirm.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let state = self.state.clone();
        let cancel = self.cancel.clone();
        let confirm = self.confirm.clone();
        std::thread::spawn(move || {
            let start = Instant::now();
            let result = run_worker(kind, &settings, &state, &cancel, &confirm);
            let elapsed = format_elapsed(start.elapsed());
            if let Ok(mut s) = state.lock() {
                s.busy = false;
                s.connections = (0, 0);
                match result {
                    Ok(msg) => {
                        s.action = msg.clone();
                        s.message = msg;
                        s.tone = color::SUCCESS;
                        if kind == TaskKind::Publish {
                            if let Some(sum) = s.publish_result.as_mut() {
                                sum.elapsed = elapsed;
                            }
                            s.dialog = Some(("发布完成".into(), "".into(), false));
                        }
                    }
                    Err(e) if e == "操作已取消" || e == "已取消" => {
                        s.action = "已取消。".into();
                        s.message = "已取消，所有未完成的操作均已清理。".into();
                        s.tone = color::WARNING;
                        s.ready_to_publish = false;
                    }
                    Err(e) => {
                        s.action = "错误。".into();
                        s.message = e.clone();
                        s.tone = color::DANGER;
                        s.dialog = Some(("操作失败".into(), e, false));
                    }
                }
            }
        });
    }

    fn ui_connection(&mut self, ui: &mut egui::Ui) {
        theme::section_title(ui, "连接设置");
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("客户端目录")
                    .size(12.0)
                    .color(color::TEXT_MUTED),
            );
            ui.add(
                egui::TextEdit::singleline(&mut self.settings.client)
                    .desired_width((ui.available_width() - 70.0).max(120.0))
                    .hint_text(r"例如 S:\Patch\"),
            );
            if ui.button("…").clicked() {
                if let Some(p) = tool_ui::pick_folder("选择客户端目录") {
                    self.settings.client = format!("{}\\", p.display());
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("主机地址")
                    .size(12.0)
                    .color(color::TEXT_MUTED),
            );
            ui.add(
                egui::TextEdit::singleline(&mut self.settings.host)
                    .desired_width(ui.available_width() - 10.0)
                    .hint_text("ftp://127.0.0.1/"),
            );
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("协议");
            egui::ComboBox::from_id_salt("protocol")
                .selected_text(self.settings.protocol.clone())
                .width(90.0)
                .show_ui(ui, |ui| {
                    for p in ["Ftp", "Sftp", "Http", "Https"] {
                        ui.selectable_value(&mut self.settings.protocol, p.to_string(), p);
                    }
                });
            ui.label("端口");
            ui.add(
                egui::DragValue::new(&mut self.settings.port)
                    .range(0..=65535)
                    .prefix("0=默认"),
            );
            ui.label("登录");
            ui.add(egui::TextEdit::singleline(&mut self.settings.login).desired_width(110.0));
            ui.label("密码");
            ui.add(
                egui::TextEdit::singleline(&mut self.settings.password)
                    .password(true)
                    .desired_width(120.0),
            );
        });
        ui.horizontal(|ui| {
            ui.label("验签公钥");
            ui.add(
                egui::TextEdit::singleline(&mut self.settings.public_key)
                    .hint_text("32 字节 Ed25519 公钥 Base64/hex；留空只校验哈希")
                    .desired_width(240.0),
            );
            ui.label("签名私钥文件");
            ui.add(
                egui::TextEdit::singleline(&mut self.settings.signing_key_file)
                    .hint_text("32 字节种子文件；发布时用于签名")
                    .desired_width((ui.available_width() - 20.0).max(120.0)),
            );
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.settings.allow_clean_up, "允许清理")
                .on_hover_text("每次发布后删除旧固定路径文件，以及不再被当前/上一版本引用的旧内容对象");
            ui.checkbox(&mut self.settings.compress_files, "压缩文件")
                .on_hover_text("上传前使用 GZip 压缩，可节省 40–70%");
            ui.checkbox(&mut self.settings.versioned_release, "版本化发布")
                .on_hover_text("同时发布 PList.release.json + releases/清单 + objects/内容寻址对象；新客户端按指针原子切换");
        });
    }

    fn ui_actions(&mut self, ui: &mut egui::Ui) {
        let busy = self.state.lock().map(|s| s.busy).unwrap_or(false);
        let ready = self
            .state
            .lock()
            .map(|s| s.ready_to_publish)
            .unwrap_or(false);
        ui.add_enabled_ui(!busy, |ui| {
            ui.horizontal_wrapped(|ui| {
                if theme::primary_button(ui, "比较") {
                    self.start_task(TaskKind::Compare);
                }
                if theme::ghost_button(ui, "测试连接") {
                    self.start_task(TaskKind::TestConnection);
                }
                if theme::ghost_button(ui, "发布更改") {
                    if ready {
                        self.start_task(TaskKind::Publish);
                    } else {
                        self.report(|s| {
                            s.message = "请先运行「比较」，查看发布计划。".into();
                            s.tone = color::WARNING;
                        });
                    }
                }
                if theme::ghost_button(ui, "仅 PList 清单") {
                    self.start_task(TaskKind::UpdatePList);
                }
                if theme::ghost_button(ui, "下载远端数据") {
                    self.start_task(TaskKind::Download);
                }
                if theme::danger_button(ui, "清空远端") {
                    self.confirm_clear = true;
                }
            });
        });
        if busy && theme::danger_button(ui, "取消") {
            self.cancel.store(true, Ordering::Relaxed);
        }
    }

    fn ui_summary(&self, ui: &mut egui::Ui) {
        let s = self.state.lock().unwrap();
        let up = s.added + s.changed;
        ui.columns(5, |cols| {
            theme::metric(&mut cols[0], "新增", &s.added.to_string(), color::SUCCESS);
            theme::metric(&mut cols[1], "已更改", &s.changed.to_string(), color::WARNING);
            theme::metric(
                &mut cols[2],
                "未更改",
                &s.unchanged.to_string(),
                color::TEXT_MUTED,
            );
            theme::metric(&mut cols[3], "已删除", &s.deleted.to_string(), color::DANGER);
            theme::metric(
                &mut cols[4],
                "待上传",
                &format!("{up} / {}", tool_ui::format_bytes(s.upload_bytes as u64)),
                color::CYAN,
            );
        });
    }

    fn ui_progress(&self, ui: &mut egui::Ui) {
        let s = self.state.lock().unwrap();
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(&s.action).size(12.5).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if s.connections.0 > 0 {
                    theme::pill(
                        ui,
                        &format!("连接数 {}/{}", s.connections.0, s.connections.1),
                        color::ACCENT_DIM,
                        color::CYAN,
                    );
                }
                if !s.speed.is_empty() {
                    ui.label(egui::RichText::new(&s.speed).size(12.0).color(color::CYAN));
                }
            });
        });
        if !s.file.is_empty() {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(&s.file)
                        .size(11.5)
                        .color(color::TEXT_MUTED),
                )
                .truncate(),
            );
        }
        ui.add(
            egui::ProgressBar::new(s.overall)
                .show_percentage()
                .animate(s.busy),
        );
    }

    fn ui_rows(&mut self, ui: &mut egui::Ui) {
        let mut s = self.state.lock().unwrap();
        ui.horizontal(|ui| {
            theme::section_title(ui, &format!("文件列表（{} 项）", s.rows.len()));
            ui.add_space((ui.available_width() - 130.0).max(0.0));
            egui::ComboBox::from_id_salt("row_filter")
                .selected_text(s.filter.clone())
                .width(110.0)
                .show_ui(ui, |ui| {
                    for f in ["全部", "新增", "更改", "删除", "未更改"] {
                        ui.selectable_value(&mut s.filter, f.to_string(), f);
                    }
                });
        });
        ui.add_space(4.0);
        let filter = s.filter.clone();
        let rows: Vec<PreviewRow> = s
            .rows
            .iter()
            .filter(|r| filter == "全部" || r.action == filter)
            .cloned()
            .collect();
        use egui_extras::{Column, TableBuilder};
        egui::ScrollArea::vertical()
            .id_salt("patcher_rows")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                TableBuilder::new(ui)
                    .striped(true)
                    .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                    .column(Column::initial(110.0).at_least(90.0))
                    .column(Column::remainder().at_least(220.0))
                    .column(Column::initial(90.0).at_least(70.0))
                    .column(Column::initial(120.0).at_least(90.0))
                    .resizable(true)
                    .header(24.0, |mut header| {
                        for title in ["操作", "文件", "大小", "进度"] {
                            header.col(|ui| {
                                ui.label(egui::RichText::new(title).size(11.5).strong());
                            });
                        }
                    })
                    .body(|mut body| {
                        for row in &rows {
                            body.row(24.0, |mut row_ui| {
                                let tone = match row.action.as_str() {
                                    "新增" => color::SUCCESS,
                                    "更改" => color::WARNING,
                                    "删除" => color::DANGER,
                                    "未更改" => color::TEXT_DIM,
                                    _ => color::CYAN,
                                };
                                row_ui.col(|ui| {
                                    ui.label(
                                        egui::RichText::new(&row.action).color(tone).size(12.0),
                                    );
                                });
                                row_ui.col(|ui| {
                                    ui.add(
                                        egui::Label::new(egui::RichText::new(&row.path).size(12.0))
                                            .truncate(),
                                    );
                                });
                                row_ui.col(|ui| {
                                    ui.label(
                                        egui::RichText::new(&row.size)
                                            .size(11.5)
                                            .color(color::TEXT_MUTED),
                                    );
                                });
                                row_ui.col(|ui| {
                                    ui.add(
                                        egui::ProgressBar::new(row.progress as f32 / 100.0)
                                            .show_percentage()
                                            .animate(false),
                                    );
                                });
                            });
                        }
                    });
            });
    }

    fn ui_dialogs(&mut self, ctx: &egui::Context) {
        // 后台线程发出的确认请求（例如远端尚未存在 PList）。
        let pending = self.confirm.lock().ok().and_then(|mut c| c.take());
        if let Some(req) = pending {
            if let Some(answer) = theme::confirm_modal(
                ctx,
                "patcher_confirm",
                "远端未找到 PList",
                &req.message,
                false,
            ) {
                let _ = req.respond.send(answer);
            } else {
                *self.confirm.lock().unwrap_or_else(|e| e.into_inner()) = Some(req);
            }
        }

        if self.confirm_clear {
            let mut yes = false;
            let mut no = false;
            egui::Modal::new(egui::Id::new("confirm_clear")).show(ctx, |ui| {
                ui.set_width(420.0);
                ui.label(egui::RichText::new("清空远端仓库").size(17.0).strong());
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(
                        "警告：此操作将永久删除远端仓库中的全部文件，包括 PList 和所有客户端文件。此操作无法撤销，确定要继续吗？",
                    )
                    .size(13.0)
                    .color(color::TEXT_MUTED),
                );
                ui.add_space(16.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::danger_button(ui, "确定清空") {
                        yes = true;
                    }
                    if theme::ghost_button(ui, "取消") {
                        no = true;
                    }
                });
            });
            self.confirm_clear = false;
            if yes {
                let settings = self.settings.clone();
                self.launch(TaskKind::ClearRepository, settings);
            } else if !no {
                self.confirm_clear = true;
            }
        }

        // 发布完成 / 错误提示弹窗
        let dialog = self.state.lock().ok().and_then(|mut s| s.dialog.take());
        if let Some((title, message, _danger)) = dialog {
            if title == "发布完成" {
                let summary = self
                    .state
                    .lock()
                    .ok()
                    .and_then(|s| s.publish_result.clone());
                let mut closed = false;
                egui::Modal::new(egui::Id::new("publish_complete")).show(ctx, |ui| {
                    ui.set_width(380.0);
                    ui.label(
                        egui::RichText::new("发布完成")
                            .size(18.0)
                            .strong()
                            .color(color::SUCCESS),
                    );
                    ui.add_space(10.0);
                    if let Some(sum) = summary {
                        for (label, value, tone) in [
                            ("已上传文件", format!("{}", sum.uploaded), color::SUCCESS),
                            ("  新增", format!("{}", sum.added), color::TEXT),
                            ("  更改", format!("{}", sum.changed), color::TEXT),
                            ("  已移除", format!("{}", sum.removed), color::TEXT),
                            (
                                "原始大小",
                                tool_ui::format_bytes(sum.original_bytes as u64),
                                color::TEXT,
                            ),
                            (
                                "压缩后大小",
                                tool_ui::format_bytes(sum.compressed_bytes as u64),
                                color::TEXT,
                            ),
                            ("耗时", sum.elapsed.clone(), color::CYAN),
                        ] {
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(label)
                                        .size(13.0)
                                        .color(color::TEXT_MUTED),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(
                                            egui::RichText::new(value)
                                                .size(13.0)
                                                .strong()
                                                .color(tone),
                                        );
                                    },
                                );
                            });
                        }
                    }
                    ui.add_space(16.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if theme::primary_button(ui, "确定") {
                            closed = true;
                        }
                    });
                });
                if !closed {
                    self.report(|s| s.dialog = Some((title, message, _danger)));
                }
            } else {
                theme::info_modal(ctx, "patcher_info", &title, &message);
            }
        }
    }
}

impl eframe::App for PatcherApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let busy = self.state.lock().map(|s| s.busy).unwrap_or(false);
        if busy {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        let (status_msg, status_tone) = {
            let s = self.state.lock().unwrap();
            (s.message.clone(), s.tone)
        };
        // 状态条固定在窗口底部；中间内容整体可滚动，保证任何窗口尺寸/缩放下全部控件都能看到。
        egui::TopBottomPanel::bottom("patcher_status")
            .frame(theme::bottom_bar_frame())
            .show(ctx, |ui| {
                theme::status_bar(ui, &status_msg, status_tone);
            });
        egui::CentralPanel::default()
            .frame(theme::canvas_frame())
            .show(ctx, |ui| {
                let viewport_h = ui.available_height();
                egui::ScrollArea::vertical()
                    .id_salt("patcher_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.vertical(|ui| {
                            let start_y = ui.cursor().top();
                            theme::app_header(
                                ui,
                                "▲",
                                "自动补丁管理工具",
                                "AutoPatcherAdminV2 · Rust 重写版",
                                if busy { "运行中" } else { "空闲" },
                            );
                            theme::card(ui, |ui| {
                                self.ui_connection(ui);
                                theme::separator(ui);
                                self.ui_actions(ui);
                            });
                            ui.add_space(8.0);
                            theme::card(ui, |ui| self.ui_summary(ui));
                            ui.add_space(8.0);
                            theme::card(ui, |ui| self.ui_progress(ui));
                            ui.add_space(8.0);
                            // 文件列表卡片吃掉剩余高度；窗口过矮时保底 180 并允许外层滚动。
                            let used = ui.cursor().top() - start_y;
                            let rows_h = (viewport_h - used - 8.0).max(180.0);
                            let full_w = ui.available_width();
                            ui.allocate_ui_with_layout(
                                egui::vec2(full_w, rows_h),
                                egui::Layout::top_down(egui::Align::LEFT),
                                |ui| theme::card(ui, |ui| self.ui_rows(ui)),
                            );
                        });
                    });
            });
        self.ui_dialogs(ctx);
    }
}

// ============================================================
// 后台工作线程
// ============================================================

fn run_worker(
    kind: TaskKind,
    settings: &Settings,
    state: &Arc<Mutex<PatcherState>>,
    cancel: &Arc<AtomicBool>,
    confirm: &Arc<Mutex<Option<ConfirmRequest>>>,
) -> Result<String, String> {
    check_cancel(cancel)?;
    if !Path::new(&settings.client).is_dir() {
        return Err(format!(
            "找不到客户端目录：\n{}\n请更新客户端目录设置后重试。",
            settings.client
        ));
    }
    let parsed = url::Url::parse(&settings.host)
        .map_err(|e| format!("主机地址不是有效的 URL：{} ({e})", settings.host))?;
    let root_path = normalize_remote(parsed.path());
    let _ = std::fs::remove_dir_all(TEMP_UPLOAD);
    let _ = std::fs::remove_dir_all(TEMP_DOWNLOAD);

    match kind {
        TaskKind::TestConnection => {
            let mut t = create_transport(settings)?;
            let has_plist = t.file_exists(&combine_remote(&root_path, PATCH_FILE_NAME))?;
            if has_plist {
                Ok("连接正常——已找到 PList。".into())
            } else {
                Ok("连接正常——尚未找到 PList（新仓库）。".into())
            }
        }
        TaskKind::Compare => {
            report(state, |s| {
                s.action = "正在验证连接…".into();
                s.rows.clear();
                s.ready_to_publish = false;
                s.added = 0;
                s.changed = 0;
                s.unchanged = 0;
                s.deleted = 0;
            });
            {
                let mut probe = create_transport(settings)?;
                probe.directory_exists(&root_path)?;
            }
            let fetched = fetch_plist(settings, &root_path, state, cancel)?;
            let old = fetched.list;
            if old.is_empty() {
                confirm_modal_sync(
                    confirm,
                    cancel,
                    "主机上未找到现有 PList。现在发布会上传全部文件。是否继续比较？",
                )?;
            }
            check_cancel(cancel)?;
            report(state, |s| s.action = "正在比较文件…".into());
            let new = scan_local_files(Path::new(&settings.client))?;
            check_cancel(cancel)?;
            let result = compare(&old, &new);
            publish_preview(state, &result, settings);
            report(state, |s| {
                s.baseline_plist = fetched.plist_raw;
                s.baseline_integrity = fetched.integrity_raw;
            });
            let ready = result.upload_count() > 0 || !result.deleted.is_empty();
            report(state, |s| {
                s.ready_to_publish = ready;
                s.action = if ready {
                    format!(
                        "准备就绪：待上传 {} 个文件，待移除 {} 个文件。",
                        result.upload_count(),
                        result.deleted.len()
                    )
                } else {
                    "已是最新状态——所有文件均与远端一致。".into()
                };
            });
            Ok("比较完成".into())
        }
        TaskKind::Publish => {
            let state_snapshot = state
                .lock()
                .map(|s| (s.ready_to_publish, s.rows.clone()))
                .unwrap_or((false, Vec::new()));
            if !state_snapshot.0 {
                return Err("请先运行「比较」，以便查看发布计划。".into());
            }
            do_publish(settings, &root_path, state, cancel)
        }
        TaskKind::Download => {
            let fetched = fetch_plist(settings, &root_path, state, cancel)?;
            let installed_release = fetched.release_sequence
                .zip(fetched.release_manifest_sha256.clone());
            do_download(settings, &root_path, &fetched, state, cancel)?;
            if let Some((sequence, manifest_sha256)) = installed_release {
                record_installed_release(
                    &rollback_state_path(),
                    &rollback_key(settings, &root_path),
                    sequence,
                    &manifest_sha256,
                )?;
            }
            Ok("已完成下载并复制到客户端目录".into())
        }
        TaskKind::UpdatePList => {
            let fetched = fetch_plist(settings, &root_path, state, cancel)?;
            let next_sequence = fetched.release_sequence.unwrap_or(0).saturating_add(1);
            let old = fetched.list;
            let mut new = scan_local_files(Path::new(&settings.client))?;
            for info in &mut new {
                if info.compressed == 0 {
                    if let Some(prev) = old.iter().find(|o| o.file_name == info.file_name) {
                        info.compressed = prev.compressed;
                    }
                }
                if info.compressed == 0 {
                    info.compressed = info.length;
                }
            }
            let (plist_bytes, integrity_bytes) = build_manifest_bytes(settings, &new)?;
            let plist_file = write_temp_upload(PATCH_FILE_NAME, &plist_bytes)?;
            let integrity_file = write_temp_upload(INTEGRITY_FILE_NAME, &integrity_bytes)?;
            let publish_id = timestamp_id();
            let staging = combine_remote(
                &root_path,
                &format!("{STAGING_DIRECTORY_NAME}/{publish_id}"),
            );
            {
                let mut t = create_transport(settings)?;
                t.ensure_directory(&root_path)?;
                let both = [plist_file.clone(), integrity_file.clone()];
                ensure_remote_dirs(&mut t, &both, &staging)?;
                report(state, |s| s.action = "正在上传 PList / 完整性清单…".into());
                for file in &both {
                    let local = Path::new(TEMP_UPLOAD).join(file);
                    t.upload_file(&local, &combine_remote(&staging, file), &mut |_| {})?;
                }
                // 先提升完整性清单，再提升 PList 作为“版本切换完成”的标志。
                t.move_file(
                    &combine_remote(&staging, &integrity_file),
                    &combine_remote(&root_path, &integrity_file),
                )?;
                t.move_file(
                    &combine_remote(&staging, &plist_file),
                    &combine_remote(&root_path, &plist_file),
                )?;
                let _ = t.delete_empty_directory(&staging);
                let _ =
                    t.delete_empty_directory(&combine_remote(&root_path, STAGING_DIRECTORY_NAME));
            }
            if settings.versioned_release {
                publish_versioned_release(settings, &root_path, &new, &old, next_sequence, state, cancel)?;
            }
            let _ = std::fs::remove_dir_all(TEMP_UPLOAD);
            Ok("PList 已更新。".into())
        }
        TaskKind::ClearRepository => do_clear_repository(settings, &root_path, state, cancel),
    }
}

fn report(state: &Arc<Mutex<PatcherState>>, f: impl FnOnce(&mut PatcherState)) {
    if let Ok(mut s) = state.lock() {
        f(&mut s);
    }
}

fn check_cancel(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        Err("操作已取消".into())
    } else {
        Ok(())
    }
}

/// 在 UI 线程真正展示确认框并等待用户选择；取消按钮可随时中止等待。
fn confirm_modal_sync(
    confirm: &Arc<Mutex<Option<ConfirmRequest>>>,
    cancel: &Arc<AtomicBool>,
    message: &str,
) -> Result<(), String> {
    let (tx, rx) = mpsc::channel();
    {
        let mut slot = confirm.lock().unwrap_or_else(|e| e.into_inner());
        *slot = Some(ConfirmRequest {
            message: message.to_string(),
            respond: tx,
        });
    }
    loop {
        check_cancel(cancel)?;
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(true) => return Ok(()),
            Ok(false) => return Err("已取消".into()),
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err("已取消".into()),
        }
    }
}

/// 下载并解析远端 PList 与完整性清单；同时返回两份原始字节用于发布前的并发变更检测。
/// 配置了验签公钥时强制要求签名有效；未配置时至少验证 PList 哈希与逐文件 SHA-256。
fn fetch_plist(
    settings: &Settings,
    root_path: &str,
    state: &Arc<Mutex<PatcherState>>,
    cancel: &Arc<AtomicBool>,
) -> Result<FetchedManifest, String> {
    report(state, |s| s.action = "正在下载 PList…".into());
    retry_on_disconnect(cancel, || {
        let mut t = create_transport(settings)?;
        let public_key = if settings.public_key.trim().is_empty() {
            None
        } else {
            Some(settings.public_key.as_str())
        };
        // 新协议优先：先读一个很小的指针文件，再按其中清单哈希读取不可变清单。
        // 任何一步不匹配都直接拒绝，不降级到可能被篡改/交错的旧 PList。
        let pointer_path = combine_remote(root_path, RELEASE_POINTER_FILE);
        if settings.versioned_release && t.file_exists(&pointer_path)? {
            let pointer_raw = t.download_file(&pointer_path)?;
            let pointer: ReleasePointer = serde_json::from_slice(&pointer_raw)
                .map_err(|e| format!("解析发布指针 {RELEASE_POINTER_FILE} 失败：{e}"))?;
            let manifest_sha = pointer.manifest_sha256.to_ascii_lowercase();
            if manifest_sha.len() != 64 || !manifest_sha.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err("发布指针的 manifestSha256 格式无效".into());
            }
            let manifest_path = combine_remote(
                root_path,
                &format!("{RELEASE_MANIFEST_DIR}/{manifest_sha}.json"),
            );
            if !t.file_exists(&manifest_path)? {
                return Err(format!("发布指针引用的清单不存在：{manifest_path}"));
            }
            let manifest_raw = t.download_file(&manifest_path)?;
            let (manifest, _) = verify_release_bundle(&pointer_raw, &manifest_raw, public_key)?;
            let manifest_sha_actual = sha256_bytes(&manifest_raw);
            enforce_no_rollback(
                &rollback_state_path(),
                &rollback_key(settings, root_path),
                manifest.sequence,
                &manifest_sha_actual,
            )?;
            let list = release_manifest_to_files(&manifest);
            validate_manifest_paths(&list)?;
            return Ok(FetchedManifest {
                list,
                plist_raw: Some(pointer_raw),
                integrity_raw: Some(manifest_raw),
                source: ManifestSource::Versioned,
                release_sequence: Some(manifest.sequence),
                release_manifest_sha256: Some(manifest_sha_actual),
            });
        }
        let path = combine_remote(root_path, PATCH_FILE_NAME);
        if !t.file_exists(&path)? {
            return Ok(FetchedManifest {
                list: Vec::new(), plist_raw: None, integrity_raw: None,
                source: ManifestSource::Legacy,
                release_sequence: None, release_manifest_sha256: None,
            });
        }
        let bytes = t.download_file(&path)?;
        let mut list = parse_plist(&bytes)?;
        // 下载、发布、旧文件清理都以这份清单为输入；在任何文件系统副作用前整份拒绝
        // 绝对路径、`..`、盘符/ADS、控制字符等恶意条目。
        validate_manifest_paths(&list)?;
        let integrity_path = combine_remote(root_path, INTEGRITY_FILE_NAME);
        let integrity_raw = if t.file_exists(&integrity_path)? {
            Some(t.download_file(&integrity_path)?)
        } else {
            None
        };
        if let Some(raw) = &integrity_raw {
            let manifest: IntegrityManifest = serde_json::from_slice(raw)
                .map_err(|e| format!("解析 {INTEGRITY_FILE_NAME} 失败：{e}"))?;
            verify_and_attach_integrity(&mut list, &bytes, &manifest, public_key)?;
        } else if !settings.public_key.trim().is_empty() {
            return Err(format!(
                "远端缺少 {INTEGRITY_FILE_NAME}，无法使用已配置的验签公钥校验补丁来源"
            ));
        }
        Ok(FetchedManifest {
            list, plist_raw: Some(bytes), integrity_raw, source: ManifestSource::Legacy,
            release_sequence: None, release_manifest_sha256: None,
        })
    })
}

fn read_signing_key(settings: &Settings) -> Result<Option<String>, String> {
    if !settings.signing_key_file.trim().is_empty() {
        let key_text = std::fs::read_to_string(settings.signing_key_file.trim())
            .map_err(|e| format!("读取签名私钥 {} 失败：{e}", settings.signing_key_file))?;
        Ok(Some(key_text))
    } else if !settings.public_key.trim().is_empty() {
        Err("已配置验签公钥但未配置签名私钥文件：拒绝发布未签名的清单".into())
    } else {
        Ok(None)
    }
}

/// 根据最终 PList 生成配套的 SHA-256 清单，并在配置了私钥时完成 Ed25519 签名。
fn build_manifest_bytes(
    settings: &Settings,
    list: &[FileInformation],
) -> Result<(Vec<u8>, Vec<u8>), String> {
    let plist_bytes = write_plist(list);
    let mut integrity = build_integrity_manifest(list, &plist_bytes)?;
    if let Some(key_text) = read_signing_key(settings)? {
        integrity.sign(&key_text)?;
    }
    let integrity_bytes = serde_json::to_vec_pretty(&integrity)
        .map_err(|e| format!("序列化完整性清单失败：{e}"))?;
    Ok((plist_bytes, integrity_bytes))
}

fn publish_preview(
    state: &Arc<Mutex<PatcherState>>,
    result: &PatchCompareResult,
    settings: &Settings,
) {
    let mut rows = Vec::new();
    let mut push = |action: &str, list: &[super::plist::PListFile]| {
        for f in list {
            rows.push(PreviewRow {
                action: action.into(),
                path: f.path.clone(),
                size: tool_ui::format_bytes(f.length.max(0) as u64),
                progress: 0,
            });
        }
    };
    push("新增", &result.added);
    push("更改", &result.changed);
    push("删除", &result.deleted);
    push("未更改", &result.unchanged);
    report(state, |s| {
        s.rows = rows;
        s.added = result.added.len();
        s.changed = result.changed.len();
        s.unchanged = result.unchanged.len();
        s.deleted = result.deleted.len();
        let note = if settings.compress_files && result.upload_count() > 0 {
            "（将压缩后上传）"
        } else {
            ""
        };
        s.file = format!(
            "上传：{} 个文件 / {}{}",
            result.upload_count(),
            tool_ui::format_bytes(result.upload_bytes().max(0) as u64),
            note
        );
        s.overall = 0.0;
    });
}

fn retry_on_disconnect<T>(
    cancel: &AtomicBool,
    mut op: impl FnMut() -> Result<T, String>,
) -> Result<T, String> {
    let mut attempt = 0;
    loop {
        check_cancel(cancel)?;
        match op() {
            Ok(v) => return Ok(v),
            Err(e) if is_disconnect(&e) && attempt < 3 => {
                attempt += 1;
                for _ in 0..3 {
                    check_cancel(cancel)?;
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
            Err(e) => return Err(e),
        }
    }
}

fn is_disconnect(e: &str) -> bool {
    let lower = e.to_ascii_lowercase();
    [
        "连接",
        "timeout",
        "timed out",
        "reset",
        "closed",
        "broken pipe",
        "ssh",
        "421",
        "too many",
        "connection limit",
    ]
    .iter()
    .any(|k| lower.contains(k))
}

fn write_temp_upload(relative: &str, bytes: &[u8]) -> Result<String, String> {
    let relative = relative.replace('\\', "/");
    let path = Path::new(TEMP_UPLOAD).join(&relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("无法创建临时目录 {}：{e}", parent.display()))?;
    }
    std::fs::write(&path, bytes)
        .map_err(|e| format!("无法写入临时文件 {}：{e}", path.display()))?;
    Ok(relative)
}

/// 把客户端源文件流式写入暂存目录 `Out/<out_name>`（可选 gzip 压缩），不把整文件读入内存。
/// 返回 `(原始字节数, 暂存文件字节数)`。
fn stage_upload_file(local_path: &Path, out_name: &str, compress: bool) -> Result<(u64, u64), String> {
    const CHUNK: usize = 256 * 1024;
    let relative = out_name.replace('\\', "/");
    let dest = Path::new(TEMP_UPLOAD).join(&relative);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("无法创建临时目录 {}：{e}", parent.display()))?;
    }
    let mut src = std::fs::File::open(local_path)
        .map_err(|e| format!("读取本地文件 {} 失败：{e}", local_path.display()))?;
    let original_len = src
        .metadata()
        .map(|meta| meta.len())
        .map_err(|e| format!("读取本地文件 {} 元数据失败：{e}", local_path.display()))?;
    let mut buffer = vec![0u8; CHUNK];
    if compress {
        let dst = std::fs::File::create(&dest)
            .map_err(|e| format!("无法写入临时文件 {}：{e}", dest.display()))?;
        let mut encoder = GzEncoder::new(std::io::BufWriter::new(dst), Compression::default());
        loop {
            let n = src
                .read(&mut buffer)
                .map_err(|e| format!("读取本地文件 {} 失败：{e}", local_path.display()))?;
            if n == 0 {
                break;
            }
            encoder
                .write_all(&buffer[..n])
                .map_err(|e| format!("压缩 {} 失败：{e}", local_path.display()))?;
        }
        let mut writer = encoder
            .finish()
            .map_err(|e| format!("压缩 {} 失败：{e}", local_path.display()))?;
        writer
            .flush()
            .map_err(|e| format!("写入临时文件 {} 失败：{e}", dest.display()))?;
        drop(writer);
    } else {
        let mut dst = std::fs::File::create(&dest)
            .map_err(|e| format!("无法写入临时文件 {}：{e}", dest.display()))?;
        loop {
            let n = src
                .read(&mut buffer)
                .map_err(|e| format!("读取本地文件 {} 失败：{e}", local_path.display()))?;
            if n == 0 {
                break;
            }
            dst.write_all(&buffer[..n])
                .map_err(|e| format!("写入临时文件 {} 失败：{e}", dest.display()))?;
        }
        dst.flush()
            .map_err(|e| format!("写入临时文件 {} 失败：{e}", dest.display()))?;
    }
    let stored_len = std::fs::metadata(&dest)
        .map(|meta| meta.len())
        .map_err(|e| format!("读取暂存文件 {} 元数据失败：{e}", dest.display()))?;
    Ok((original_len, stored_len))
}

fn timestamp_id() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // 格式近似 yyyyMMddHHmmss（UTC+8）
    let t = secs + 8 * 3600;
    let days = t / 86400;
    let rem = t % 86400;
    let (y, m, d) = civil_from_days(days as i64);
    format!(
        "{y:04}{m:02}{d:02}{:02}{:02}{:02}",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m as u32, d as u32)
}

fn format_elapsed(d: Duration) -> String {
    let mins = d.as_secs() / 60;
    let secs = d.as_secs() % 60;
    if mins >= 1 {
        format!("{mins}m {secs}s")
    } else {
        format!("{secs}s")
    }
}

fn ensure_remote_dirs(
    t: &mut Box<dyn Transport>,
    files: &[String],
    remote_root: &str,
) -> Result<(), String> {
    let mut dirs: Vec<String> = files
        .iter()
        .map(|f| remote_dir(&combine_remote(remote_root, f)))
        .collect();
    dirs.sort_by_key(|d| d.len());
    dirs.dedup();
    for d in dirs {
        t.ensure_directory(&d)?;
    }
    Ok(())
}

fn object_hash_in_path(path: &str, objects_root: &str) -> Option<String> {
    let normalized = path.replace('\\', "/");
    let prefix = format!("{}/", normalize_remote(objects_root).trim_end_matches('/'));
    let relative = normalized.strip_prefix(&prefix)?;
    if relative.len() != 64 || !relative.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(relative.to_ascii_lowercase())
}

/// 计算可删除的孤儿对象：当前发布与上一发布引用的哈希集合之外的对象。
fn orphan_object_paths(
    remote_files: &[String],
    objects_root: &str,
    keep_hashes: &std::collections::HashSet<String>,
) -> Vec<String> {
    let mut orphans = Vec::new();
    for path in remote_files {
        let Some(hash) = object_hash_in_path(path, objects_root) else { continue };
        if !keep_hashes.contains(&hash) {
            orphans.push(path.clone());
        }
    }
    orphans
}

/// 发布版本化清单：内容按 SHA-256 上传到不可变 `objects/<sha256>`，清单上传到
/// `releases/<manifest_sha256>.json`，最后只切换根目录的 `PList.release.json` 指针。
/// 旧指针客户端看到的所有对象在切换前已上传完成，不会读到半新半旧的数据。
fn publish_versioned_release(
    settings: &Settings,
    root_path: &str,
    list: &[FileInformation],
    previous: &[FileInformation],
    sequence: u64,
    state: &Arc<Mutex<PatcherState>>,
    cancel: &Arc<AtomicBool>,
) -> Result<(), String> {
    // 旧指针可能仍被正在下载的客户端持有，因此保留“当前 + 上一发布”引用的对象，
    // 只清理更早发布已经不再引用的内容，避免切换后立即删除在途下载所需对象。
    let keep_hashes: std::collections::HashSet<String> = list.iter().chain(previous.iter())
        .map(|info| info.sha256.to_ascii_lowercase())
        .filter(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .collect();
    let key = read_signing_key(settings)?;
    let mut manifest = build_release_manifest(list, sequence)?;
    if let Some(key) = &key {
        manifest.sign(key)?;
    }
    let manifest_bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|e| format!("序列化版本化发布清单失败：{e}"))?;
    let manifest_sha = sha256_bytes(&manifest_bytes);
    let mut pointer = ReleasePointer {
        version: RELEASE_VERSION,
        sequence,
        manifest_sha256: manifest_sha.clone(),
        signature: None,
    };
    if let Some(key) = &key {
        pointer.sign(key)?;
    }
    let pointer_bytes = serde_json::to_vec_pretty(&pointer)
        .map_err(|e| format!("序列化发布指针失败：{e}"))?;
    let manifest_local = write_temp_upload("_release/manifest.json", &manifest_bytes)?;
    let pointer_local = write_temp_upload("_release/pointer.json", &pointer_bytes)?;

    retry_on_disconnect(cancel, || {
        let mut t = create_transport(settings)?;
        t.ensure_directory(root_path)?;

        // 1. 上传/复用不可变内容对象。对象名就是内容哈希，已存在且长度一致就跳过。
        for (i, info) in list.iter().enumerate() {
            check_cancel(cancel)?;
            let sha = info.sha256.to_ascii_lowercase();
            if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(format!("文件 {} 缺少有效 SHA-256，无法发布版本化对象", info.file_name));
            }
            let remote = combine_remote(root_path, &format!("{CONTENT_OBJECTS_DIR}/{sha}"));
            let expected_len = info.length.max(0) as u64;
            let already_ok = t.get_file_length(&remote).map(|len| len == expected_len).unwrap_or(false);
            if !already_ok {
                let local = safe_client_path(&settings.client, &info.file_name)
                    .ok_or_else(|| format!("客户端文件路径无效：{}", info.file_name))?;
                t.ensure_directory(&remote_dir(&remote))?;
                report(state, |s| {
                    s.action = format!("正在上传版本化对象 {}/{}…", i + 1, list.len());
                    s.file = info.file_name.clone();
                });
                t.upload_file(&local, &remote, &mut |_| {})?;
                let remote_len = t.get_file_length(&remote)?;
                if remote_len != expected_len {
                    return Err(format!(
                        "版本化对象 {sha} 校验失败：本地 {expected_len} 字节，远端 {remote_len} 字节"
                    ));
                }
            }
        }

        // 2. 上传不可变清单（按内容哈希命名），已存在同长度则复用。
        let manifest_remote = combine_remote(
            root_path,
            &format!("{RELEASE_MANIFEST_DIR}/{manifest_sha}.json"),
        );
        let manifest_len = manifest_bytes.len() as u64;
        if !t.get_file_length(&manifest_remote).map(|len| len == manifest_len).unwrap_or(false) {
            t.ensure_directory(&remote_dir(&manifest_remote))?;
            let local = Path::new(TEMP_UPLOAD).join(&manifest_local);
            t.upload_file(&local, &manifest_remote, &mut |_| {})?;
            if t.get_file_length(&manifest_remote)? != manifest_len {
                return Err("版本化发布清单上传后长度校验失败".into());
            }
        }

        // 3. 暂存并最后切换唯一指针文件，先完成暂存长度验证再替换。
        report(state, |s| s.action = "正在切换版本发布指针…".into());
        let staging = combine_remote(
            root_path,
            &format!("{STAGING_DIRECTORY_NAME}/release_{}_{}", timestamp_id(), std::process::id()),
        );
        t.ensure_directory(&staging)?;
        let staged_pointer = combine_remote(&staging, RELEASE_POINTER_FILE);
        let pointer_local_path = Path::new(TEMP_UPLOAD).join(&pointer_local);
        t.upload_file(&pointer_local_path, &staged_pointer, &mut |_| {})?;
        if t.get_file_length(&staged_pointer)? != pointer_bytes.len() as u64 {
            return Err("发布指针暂存长度校验失败".into());
        }
        t.move_file(
            &staged_pointer,
            &combine_remote(root_path, RELEASE_POINTER_FILE),
        )?;
        let _ = t.delete_directory(&staging);
        let _ = t.delete_empty_directory(&combine_remote(root_path, STAGING_DIRECTORY_NAME));
        // 指针切换成功后再做孤儿对象清理；枚举/删除失败不影响已完成的发布，
        // 留待下一次发布重试。
        if settings.allow_clean_up {
            let objects_root = combine_remote(root_path, CONTENT_OBJECTS_DIR);
            if let Ok(remote_files) = t.enumerate_files(&objects_root, cancel) {
                for path in orphan_object_paths(&remote_files, &objects_root, &keep_hashes) {
                    let _ = t.delete_file(&path);
                }
            }
        }
        Ok::<(), String>(())
    })
}

fn do_publish(
    settings: &Settings,
    root_path: &str,
    state: &Arc<Mutex<PatcherState>>,
    cancel: &Arc<AtomicBool>,
) -> Result<String, String> {
    // 发布前检查远端 PList / 完整性清单是否自「比较」后发生变更，避免覆盖他人发布。
    // 远程原为“无 PList”时也要检测到新出现的并发发布，因此比较 Option 的全等值。
    let fetched = fetch_plist(settings, root_path, state, cancel)?;
    let (baseline_plist, baseline_integrity) = state.lock()
        .map(|s| (s.baseline_plist.clone(), s.baseline_integrity.clone()))
        .unwrap_or((None, None));
    if baseline_plist != fetched.plist_raw || baseline_integrity != fetched.integrity_raw {
        return Err("远端 PList 或完整性清单自上次比较后已变更，请重新运行「比较」确认发布计划。".into());
    }
    let next_sequence = fetched.release_sequence.unwrap_or(0).saturating_add(1);
    let old = fetched.list;
    let new = scan_local_files(Path::new(&settings.client))?;
    let result = compare(&old, &new);
    let mut upload_infos: Vec<FileInformation> = Vec::new();
    for info in &new {
        let path = info.file_name.replace('\\', "/");
        if result.added.iter().any(|f| f.path == path)
            || result.changed.iter().any(|f| f.path == path)
        {
            upload_infos.push(info.clone());
        }
    }
    let total = upload_infos.len();
    let mut original_bytes = 0i64;
    let mut compressed_bytes = 0i64;
    let mut content_files: Vec<String> = Vec::new();

    for (i, info) in upload_infos.iter().enumerate() {
        check_cancel(cancel)?;
        let rel = info.file_name.replace('\\', "/");
        report_row(state, &rel, "正在压缩", (i * 100 / total.max(1)) as u8);
        report(state, |s| {
            s.action = format!(
                "{} {}/{} 个文件…",
                if settings.compress_files {
                    "正在压缩"
                } else {
                    "正在准备"
                },
                i + 1,
                total
            );
            s.file = rel.clone();
            s.overall = (i as f32 / total.max(1) as f32) * 0.2;
        });
        let local = Path::new(&settings.client).join(&info.file_name);
        let compress = settings.compress_files && rel != PATCH_FILE_NAME;
        let out_name = if compress { format!("{rel}.gz") } else { rel.clone() };
        let (original_len, stored_len) = stage_upload_file(&local, &out_name, compress)?;
        original_bytes += original_len as i64;
        compressed_bytes += stored_len as i64;
        content_files.push(out_name);
        report_row(
            state,
            &rel,
            if settings.compress_files {
                "已压缩"
            } else {
                "已准备"
            },
            100,
        );
    }

    let mut new_list = new;
    if settings.compress_files {
        for info in &mut new_list {
            let rel = info.file_name.replace('\\', "/");
            if content_files.iter().any(|f| f == &format!("{rel}.gz")) {
                let local = Path::new(TEMP_UPLOAD).join(format!("{rel}.gz"));
                info.compressed = std::fs::metadata(&local)
                    .map(|m| m.len() as i32)
                    .unwrap_or(info.length);
            } else {
                info.compressed = info.length;
            }
        }
    } else {
        for info in &mut new_list {
            info.compressed = info.length;
        }
    }
    let (plist_bytes, integrity_bytes) = build_manifest_bytes(settings, &new_list)?;
    let plist_file = write_temp_upload(PATCH_FILE_NAME, &plist_bytes)?;
    let integrity_file = write_temp_upload(INTEGRITY_FILE_NAME, &integrity_bytes)?;
    let publish_id = timestamp_id();
    let staging_root = combine_remote(root_path, STAGING_DIRECTORY_NAME);
    let staging = combine_remote(&staging_root, &publish_id);
    let all_files: Vec<String> = content_files
        .iter()
        .chain([&integrity_file, &plist_file])
        .cloned()
        .collect();

    retry_on_disconnect(cancel, || {
        let mut t = create_transport(settings)?;
        t.ensure_directory(root_path)?;
        ensure_remote_dirs(&mut t, &all_files, &staging)?;

        // 1. 并行暂存内容文件
        let degree = std::thread::available_parallelism()
            .map(|n| n.get().clamp(2, 6))
            .unwrap_or(3);
        let queue = Arc::new(Mutex::new(std::collections::VecDeque::from(
            content_files.clone(),
        )));
        let mut handles = Vec::new();
        for _ in 0..degree {
            let queue = queue.clone();
            let settings = settings.clone();
            let staging = staging.clone();
            let state = state.clone();
            let cancel = Arc::clone(cancel);
            handles.push(std::thread::spawn(move || -> Result<(), String> {
                loop {
                    let file = {
                        let mut q = queue.lock().unwrap();
                        q.pop_front()
                    };
                    let Some(file) = file else { break };
                    check_cancel(&cancel)?;
                    let key = file.strip_suffix(".gz").unwrap_or(&file).to_string();
                    report_row(&state, &key, "正在暂存", 0);
                    let mut t = create_transport(&settings)?;
                    let local = Path::new(TEMP_UPLOAD).join(&file);
                    let remote = combine_remote(&staging, &file);
                    {
                        let state = state.clone();
                        let key2 = key.clone();
                        t.upload_file(&local, &remote, &mut |p| {
                            report_row(&state, &key2, "正在暂存", (p * 100.0) as u8);
                        })?;
                    }
                    let local_len = std::fs::metadata(&local).map(|m| m.len()).unwrap_or(0);
                    let remote_len = t.get_file_length(&remote)?;
                    if local_len != remote_len {
                        return Err(format!(
                            "暂存验证失败：{file}；本地 {local_len} 字节，远端 {remote_len} 字节"
                        ));
                    }
                    report_row(&state, &key, "已暂存", 100);
                    report(&state, |s| s.action = "正在暂存…".into());
                }
                Ok(())
            }));
        }
        for h in handles {
            h.join().map_err(|_| "暂存线程异常退出".to_string())??;
        }

        // 2. 暂存完整性清单与 PList 并验证
        let mut t = create_transport(settings)?;
        for file in [&integrity_file, &plist_file] {
            let local = Path::new(TEMP_UPLOAD).join(file);
            let staged = combine_remote(&staging, file);
            t.upload_file(&local, &staged, &mut |_| {})?;
            if std::fs::metadata(&local).map(|m| m.len()).unwrap_or(0)
                != t.get_file_length(&staged)?
            {
                return Err(format!("{file} 暂存验证失败"));
            }
        }

        // 3. 提升内容文件
        ensure_remote_dirs(&mut t, &content_files, root_path)?;
        for (i, file) in content_files.iter().enumerate() {
            check_cancel(cancel)?;
            let key = file.strip_suffix(".gz").unwrap_or(file).to_string();
            report_row(state, &key, "正在上传", 100);
            t.move_file(
                &combine_remote(&staging, file),
                &combine_remote(root_path, file),
            )?;
            report_row(state, &key, "完成", 100);
            report(state, |s| {
                s.action = format!("正在提升——已完成 {}/{}", i + 1, content_files.len());
                s.file = file.clone();
                s.overall = 0.2 + 0.65 * ((i + 1) as f32 / content_files.len().max(1) as f32);
            });
        }

        // 4. 先提升完整性清单，再提升 PList 作为发布完成标志。
        // 两者切换之间存在短暂交错窗口，但客户端会因 PList 哈希/文件数不匹配而
        // 安全失败并重试，不会接受错误版本。
        report(state, |s| s.action = "正在发布 PList 与完整性清单…".into());
        t.move_file(
            &combine_remote(&staging, &integrity_file),
            &combine_remote(root_path, &integrity_file),
        )?;
        t.move_file(
            &combine_remote(&staging, &plist_file),
            &combine_remote(root_path, &plist_file),
        )?;

        // 5. 清理暂存区
        let _ = t.delete_directory(&staging);
        let _ = t.delete_empty_directory(&staging_root);
        Ok::<(), String>(())
    })?;

    // 5b. 版本化指针：对象与清单已落盘后再切换指针，供新版客户端原子读取。
    if settings.versioned_release {
        report(state, |s| s.action = "正在发布版本化清单…".into());
        publish_versioned_release(settings, root_path, &new_list, &old, next_sequence, state, cancel)?;
    }

    // 6. 清理旧文件
    if settings.allow_clean_up {
        report(state, |s| s.action = "正在清理旧文件…".into());
        if let Err(e) = clean_up(settings, &old, &new_list, root_path, state, cancel) {
            return Err(format!("发布已完成，但旧文件清理失败：{e}"));
        }
    }
    let _ = std::fs::remove_dir_all(TEMP_UPLOAD);
    let summary = PublishSummary {
        uploaded: total,
        added: result.added.len(),
        changed: result.changed.len(),
        removed: if settings.allow_clean_up {
            result.deleted.len()
        } else {
            0
        },
        original_bytes,
        compressed_bytes,
        elapsed: String::new(),
    };
    report(state, |s| {
        s.publish_result = Some(summary);
        s.ready_to_publish = false;
        s.rows.clear();
        s.added = 0;
        s.changed = 0;
        s.unchanged = 0;
        s.deleted = 0;
        s.upload_bytes = 0;
        s.overall = 1.0;
    });
    Ok("发布完成".into())
}

fn report_row(state: &Arc<Mutex<PatcherState>>, key: &str, action: &str, progress: u8) {
    report(state, |s| {
        if let Some(row) = s.rows.iter_mut().find(|r| r.path.eq_ignore_ascii_case(key)) {
            row.action = action.into();
            row.progress = progress;
        }
    });
}

fn clean_up(
    settings: &Settings,
    old: &[FileInformation],
    new_list: &[FileInformation],
    root_path: &str,
    state: &Arc<Mutex<PatcherState>>,
    cancel: &Arc<AtomicBool>,
) -> Result<(), String> {
    validate_manifest_paths(old)?;
    let mut t = create_transport(settings)?;
    let fresh: Vec<String> = new_list
        .iter()
        .map(|n| n.file_name.replace('\\', "/").to_lowercase())
        .collect();
    let stale: Vec<_> = old
        .iter()
        .filter(|entry| !fresh.contains(&entry.file_name.replace('\\', "/").to_lowercase()))
        .collect();
    for (i, entry) in stale.iter().enumerate() {
        check_cancel(cancel)?;
        let name = if entry.length != entry.compressed {
            format!("{}.gz", entry.file_name)
        } else {
            entry.file_name.clone()
        };
        let key = entry.file_name.replace('\\', "/");
        report(state, |s| {
            s.action = format!("正在清理旧文件 {}/{}…", i + 1, stale.len());
            s.file = key.clone();
            s.overall = 0.9 + 0.1 * ((i + 1) as f32 / stale.len().max(1) as f32);
        });
        report_row(state, &key, "已移除", 100);
        let remote = combine_remote(root_path, &name);
        if t.file_exists(&remote).unwrap_or(false) {
            t.delete_file(&remote)?;
        }
    }
    Ok(())
}

/// 对已下载到磁盘的文件做长度与 SHA-256 校验（不读入内存）。
fn verify_downloaded_file(info: &FileInformation, path: &Path) -> Result<(), String> {
    if info.sha256.is_empty() {
        return Ok(());
    }
    let actual_len = std::fs::metadata(path)
        .map_err(|e| format!("读取已下载文件 {} 元数据失败：{e}", path.display()))?
        .len();
    if actual_len as i64 != info.length as i64 {
        return Err(format!(
            "文件 {} 长度不一致：清单 {} 字节，实际 {} 字节",
            info.file_name, info.length, actual_len
        ));
    }
    let actual = sha256_file(path)?;
    if !actual.eq_ignore_ascii_case(&info.sha256) {
        return Err(format!(
            "文件 {} SHA-256 校验失败：清单 {}，实际 {}",
            info.file_name, info.sha256, actual
        ));
    }
    Ok(())
}

/// 流式写入客户端临时文件并同步计算长度/SHA-256；校验通过才原子替换正式文件。
/// `max_bytes` 用于解压上限保护（原始文件可直接传 `u64::MAX`）。
fn stream_to_client_file(
    tmp_dest: &Path,
    dest: &Path,
    reader: &mut dyn Read,
    info: &FileInformation,
    max_bytes: u64,
) -> Result<(), String> {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(tmp_dest)
        .map_err(|e| format!("打开临时文件 {} 失败：{e}", tmp_dest.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 256 * 1024];
    let mut total: u64 = 0;
    let result = (|| -> Result<(), String> {
        loop {
            let n = reader
                .read(&mut buffer)
                .map_err(|e| format!("读取下载数据失败：{e}"))?;
            if n == 0 {
                break;
            }
            total += n as u64;
            if total > max_bytes {
                return Err(format!(
                    "解压结果超过 {} MB（疑似压缩炸弹或文件损坏），已中止",
                    max_bytes / (1024 * 1024)
                ));
            }
            file.write_all(&buffer[..n])
                .map_err(|e| format!("写入临时文件 {} 失败：{e}", tmp_dest.display()))?;
            hasher.update(&buffer[..n]);
        }
        file.sync_all()
            .map_err(|e| format!("同步临时文件 {} 失败：{e}", tmp_dest.display()))?;
        Ok(())
    })();
    drop(file);
    if let Err(error) = result {
        let _ = std::fs::remove_file(tmp_dest);
        return Err(error);
    }
    if !info.sha256.is_empty() {
        if total as i64 != info.length as i64 {
            let _ = std::fs::remove_file(tmp_dest);
            return Err(format!(
                "文件 {} 长度不一致：清单 {} 字节，实际 {} 字节",
                info.file_name, info.length, total
            ));
        }
        let digest = hasher.finalize();
        let actual: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        if !actual.eq_ignore_ascii_case(&info.sha256) {
            let _ = std::fs::remove_file(tmp_dest);
            return Err(format!(
                "文件 {} SHA-256 校验失败：清单 {}，实际 {}",
                info.file_name, info.sha256, actual
            ));
        }
    }
    finalize_replace(tmp_dest, dest)
}

/// 原子替换：优先 rename 覆盖；个别 Windows 文件系统不允许时退回删除再改名。
fn finalize_replace(tmp_dest: &Path, dest: &Path) -> Result<(), String> {
    match std::fs::rename(tmp_dest, dest) {
        Ok(()) => Ok(()),
        Err(first) => {
            if dest.exists() {
                std::fs::remove_file(dest)
                    .map_err(|e| format!("替换客户端文件 {} 失败：{first}；删除旧文件失败：{e}", dest.display()))?;
                std::fs::rename(tmp_dest, dest)
                    .map_err(|e| format!("替换客户端文件 {} 失败：{e}", dest.display()))
            } else {
                Err(format!("替换客户端文件 {} 失败：{first}", dest.display()))
            }
        }
    }
}

fn do_download_versioned(
    settings: &Settings,
    root_path: &str,
    list: &[FileInformation],
    state: &Arc<Mutex<PatcherState>>,
    cancel: &Arc<AtomicBool>,
) -> Result<(), String> {
    validate_manifest_paths(list)?;
    if list.is_empty() {
        return Err("版本化清单为空，无法下载。".into());
    }
    let _ = std::fs::remove_dir_all(TEMP_DOWNLOAD);
    std::fs::create_dir_all(TEMP_DOWNLOAD).map_err(|e| format!("无法创建下载临时目录：{e}"))?;

    retry_on_disconnect(cancel, || {
        let mut t = create_transport(settings)?;
        for (i, info) in list.iter().enumerate() {
            check_cancel(cancel)?;
            let sha = info.sha256.to_ascii_lowercase();
            if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(format!("文件 {} 缺少有效 SHA-256，无法按版本化对象下载", info.file_name));
            }
            report(state, |s| {
                s.action = format!("正在下载对象… {} / {}", i + 1, list.len());
                s.file = info.file_name.clone();
                s.overall = (i as f32 / list.len().max(1) as f32) * 0.8;
            });
            let remote = combine_remote(root_path, &format!("{CONTENT_OBJECTS_DIR}/{sha}"));
            let local = Path::new(TEMP_DOWNLOAD).join(&sha);
            // 流式下载到临时对象文件（分块写盘），不再把整个内容对象读成 Vec。
            t.download_to_file(&remote, &local, &mut |_| {})?;
            verify_downloaded_file(info, &local)?;
        }
        Ok::<(), String>(())
    })?;

    for (i, info) in list.iter().enumerate() {
        check_cancel(cancel)?;
        let sha = info.sha256.to_ascii_lowercase();
        let downloaded = Path::new(TEMP_DOWNLOAD).join(&sha);
        let Some(dest) = safe_client_path(&settings.client, &info.file_name) else {
            return Err(format!("清单路径不安全，拒绝写入客户端目录：{}", info.file_name));
        };
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        let tmp_name = format!("{}.tmp", info.file_name);
        let Some(tmp_dest) = safe_client_path(&settings.client, &tmp_name) else {
            return Err(format!("清单路径不安全，拒绝写入客户端临时文件：{}", info.file_name));
        };
        // 流式复制到客户端临时文件并在复制过程中再次做长度/SHA-256 校验，校验通过才替换。
        let mut source = std::fs::File::open(&downloaded)
            .map_err(|e| format!("读取下载对象 {} 失败：{e}", downloaded.display()))?;
        stream_to_client_file(&tmp_dest, &dest, &mut source, info, u64::MAX)?;
        report(state, |s| {
            s.overall = 0.8 + 0.2 * ((i + 1) as f32 / list.len().max(1) as f32);
        });
    }
    let _ = std::fs::remove_dir_all(TEMP_DOWNLOAD);
    Ok(())
}

fn do_download(
    settings: &Settings,
    root_path: &str,
    fetched: &FetchedManifest,
    state: &Arc<Mutex<PatcherState>>,
    cancel: &Arc<AtomicBool>,
) -> Result<(), String> {
    if fetched.source == ManifestSource::Versioned {
        return do_download_versioned(settings, root_path, &fetched.list, state, cancel);
    }
    let old = &fetched.list;
    // 纵深防御：即便调用方绕过了 fetch_plist，也不能用未校验的清单写临时文件。
    validate_manifest_paths(old)?;
    if old.is_empty() {
        return Err("远端没有 PList，无法下载。".into());
    }
    std::fs::create_dir_all(TEMP_DOWNLOAD).map_err(|e| format!("无法创建下载临时目录：{e}"))?;
    retry_on_disconnect(cancel, || {
        let mut t = create_transport(settings)?;
        for (i, info) in old.iter().enumerate() {
            check_cancel(cancel)?;
            let remote_name = if info.length != info.compressed {
                format!("{}.gz", info.file_name)
            } else {
                info.file_name.clone()
            };
            let remote = combine_remote(root_path, &remote_name);
            report(state, |s| {
                s.action = format!("正在下载… {} / {}", i + 1, old.len());
                s.file = remote_name.clone();
                s.overall = (i as f32 / old.len().max(1) as f32) * 0.8;
            });
            let local = safe_client_path(TEMP_DOWNLOAD, &remote_name)
                .ok_or_else(|| format!("PList 路径不安全，拒绝写入临时目录：{}", info.file_name))?;
            if let Some(parent) = local.parent() {
                std::fs::create_dir_all(parent).ok();
            }
            // 流式下载到临时文件（.gz 或原始文件），避免整文件 Vec 与随后的整读。
            t.download_to_file(&remote, &local, &mut |_| {})?;
        }
        Ok::<(), String>(())
    })?;

    for (i, info) in old.iter().enumerate() {
        check_cancel(cancel)?;
        let Some(dest) = safe_client_path(&settings.client, &info.file_name) else {
            continue;
        };
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        let temp_name = if info.length != info.compressed {
            format!("{}.gz", info.file_name)
        } else {
            info.file_name.clone()
        };
        let Some(downloaded) = safe_client_path(TEMP_DOWNLOAD, &temp_name) else {
            return Err(format!("PList 路径不安全，拒绝读取临时文件：{}", info.file_name));
        };
        let tmp_name = format!("{}.tmp", info.file_name);
        let Some(tmp_dest) = safe_client_path(&settings.client, &tmp_name) else {
            return Err(format!("PList 路径不安全，拒绝写入客户端目录：{}", info.file_name));
        };
        if info.length != info.compressed {
            // 流式解压到客户端临时文件，同时计算哈希；不把 .gz 或解压结果整块读入内存。
            let gz = std::fs::File::open(&downloaded)
                .map_err(|e| format!("读取下载文件 {} 失败：{e}", downloaded.display()))?;
            let mut decoder = GzDecoder::new(std::io::BufReader::new(gz));
            stream_to_client_file(
                &tmp_dest, &dest, &mut decoder, info, MAX_DECOMPRESS_BYTES,
            )?;
        } else {
            let mut source = std::fs::File::open(&downloaded)
                .map_err(|e| format!("读取下载文件 {} 失败：{e}", downloaded.display()))?;
            stream_to_client_file(&tmp_dest, &dest, &mut source, info, u64::MAX)?;
        }
        report(state, |s| {
            s.overall = 0.8 + 0.2 * ((i + 1) as f32 / old.len().max(1) as f32);
        });
    }
    let _ = std::fs::remove_dir_all(TEMP_DOWNLOAD);
    Ok(())
}

fn do_clear_repository(
    settings: &Settings,
    root_path: &str,
    state: &Arc<Mutex<PatcherState>>,
    cancel: &Arc<AtomicBool>,
) -> Result<String, String> {
    let mut t = create_transport(settings)?;
    report(state, |s| s.action = "正在获取远端文件列表…".into());
    let files = t.enumerate_files(root_path, cancel)?;
    let root = normalize_remote(root_path);
    let root = root.trim_end_matches('/');
    let mut files: Vec<String> = files
        .into_iter()
        .filter(|f| f.trim_end_matches('/') != root)
        .collect();
    files.sort_by(|a, b| {
        let a_plist = a
            .rsplit('/')
            .next()
            .unwrap_or("")
            .eq_ignore_ascii_case(PATCH_FILE_NAME);
        let b_plist = b
            .rsplit('/')
            .next()
            .unwrap_or("")
            .eq_ignore_ascii_case(PATCH_FILE_NAME);
        a_plist
            .cmp(&b_plist)
            .then_with(|| a.to_lowercase().cmp(&b.to_lowercase()))
    });
    for (i, f) in files.iter().enumerate() {
        check_cancel(cancel)?;
        report(state, |s| {
            s.action = format!("正在删除文件 {}/{}…", i + 1, files.len());
            s.file = f.clone();
            s.overall = (i as f32 / files.len().max(1) as f32) * 0.7;
        });
        t.delete_file(f)?;
    }
    report(state, |s| s.action = "正在获取远端目录列表…".into());
    let mut dirs = t.enumerate_directories(root_path, cancel)?;
    dirs.sort_by(|a, b| b.len().cmp(&a.len()));
    for (i, d) in dirs.iter().enumerate() {
        check_cancel(cancel)?;
        report(state, |s| {
            s.action = format!("正在移除目录 {}/{}…", i + 1, dirs.len());
            s.file = d.clone();
            s.overall = 0.7 + 0.3 * ((i + 1) as f32 / dirs.len().max(1) as f32);
        });
        t.delete_empty_directory(d)?;
    }
    report(state, |s| {
        s.rows.clear();
        s.ready_to_publish = false;
    });
    Ok(format!(
        "远端仓库已清空——移除了 {} 个文件和 {} 个目录。",
        files.len(),
        dirs.len()
    ))
}

#[cfg(test)]
mod rollback_tests {
    use super::*;

    #[test]
    fn installed_sequence_rejects_rollback_and_same_sequence_fork() {
        let path = std::env::temp_dir().join(format!(
            "rustcrystal-patcher-state-{}.json", std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let key = "example.test\n/patch\nc:/game";
        let hash_a = "a".repeat(64);
        let hash_b = "b".repeat(64);

        enforce_no_rollback(&path, key, 5, &hash_a).unwrap();
        record_installed_release(&path, key, 5, &hash_a).unwrap();
        enforce_no_rollback(&path, key, 5, &hash_a).unwrap();
        assert!(enforce_no_rollback(&path, key, 4, &hash_a).is_err(), "更小序号必须判为回滚");
        assert!(enforce_no_rollback(&path, key, 5, &hash_b).is_err(), "同序号不同清单必须拒绝");
        enforce_no_rollback(&path, key, 6, &hash_b).unwrap();
        record_installed_release(&path, key, 6, &hash_b).unwrap();
        assert!(record_installed_release(&path, key, 5, &hash_a).is_err(), "不能把本机状态降级");
        enforce_no_rollback(&path, key, 6, &hash_b).unwrap();
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn orphan_object_gc_keeps_current_and_previous_hashes() {
        let current = "a".repeat(64);
        let previous = "b".repeat(64);
        let orphan = "c".repeat(64);
        let objects_root = "/patch/objects";
        let files = vec![
            format!("{objects_root}/{current}"),
            format!("{objects_root}/{previous}"),
            format!("{objects_root}/{orphan}"),
            format!("{objects_root}/not-a-hash"),
            "/patch/PList.gz".to_string(),
            format!("/patch/other/{orphan}"),
        ];
        let keep: std::collections::HashSet<String> =
            [current, previous].into_iter().collect();
        let orphans = orphan_object_paths(&files, objects_root, &keep);
        assert_eq!(orphans, vec![format!("{objects_root}/{orphan}")],
            "只删除 objects 目录下既不被当前版本也不被上一版本引用的哈希对象");
    }
}
