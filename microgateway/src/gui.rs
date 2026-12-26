//! egui desktop shell for MicroGateway: editable INI settings, service controls,
//! live logs, directory shortcuts, clipboard URL and background index rebuild.

use crate::config::{
    default_ini, normalize_listen_url, GatewayConfig, GatewaySettings, GATEWAY_VERSION,
};
use crate::logging::{save_logs_tsv, LogBuffer, LogEntry, RequestLogger};
use crate::package::{self, IndexProgress};
use crate::runtime::GatewayRuntime;
use eframe::egui;
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

mod color {
    use eframe::egui::Color32;

    pub const BG_DEEP: Color32 = Color32::from_rgb(10, 15, 29);
    pub const BG_PANEL: Color32 = Color32::from_rgb(16, 24, 43);
    pub const BG_CARD: Color32 = Color32::from_rgb(23, 33, 57);
    pub const BG_ELEVATED: Color32 = Color32::from_rgb(31, 44, 74);
    pub const BORDER: Color32 = Color32::from_rgb(43, 60, 96);
    pub const BORDER_SOFT: Color32 = Color32::from_rgb(33, 47, 77);
    pub const ACCENT: Color32 = Color32::from_rgb(79, 140, 255);
    pub const ACCENT_DIM: Color32 = Color32::from_rgb(35, 63, 118);
    pub const CYAN: Color32 = Color32::from_rgb(34, 211, 238);
    pub const TEXT: Color32 = Color32::from_rgb(232, 238, 249);
    pub const TEXT_MUTED: Color32 = Color32::from_rgb(148, 163, 184);
    pub const TEXT_DIM: Color32 = Color32::from_rgb(104, 120, 148);
    pub const SUCCESS: Color32 = Color32::from_rgb(52, 211, 153);
    pub const WARNING: Color32 = Color32::from_rgb(251, 191, 36);
    pub const DANGER: Color32 = Color32::from_rgb(248, 113, 113);
    pub const INFO: Color32 = Color32::from_rgb(96, 165, 250);
}

fn setup_theme(ctx: &egui::Context) {
    rustcrystal_common::ui::install_chinese_font(ctx);
    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(4.0, 3.0);
    style.spacing.button_padding = egui::vec2(6.0, 2.5);
    style.spacing.window_margin = 8.0.into();
    style.spacing.interact_size = egui::vec2(18.0, 19.0);
    style.spacing.icon_width = 14.0;
    style.spacing.icon_width_inner = 6.5;
    style.spacing.icon_spacing = 4.0;
    style
        .text_styles
        .insert(egui::TextStyle::Heading, egui::FontId::proportional(14.0));
    style
        .text_styles
        .insert(egui::TextStyle::Body, egui::FontId::proportional(11.0));
    style
        .text_styles
        .insert(egui::TextStyle::Button, egui::FontId::proportional(10.5));
    style
        .text_styles
        .insert(egui::TextStyle::Small, egui::FontId::proportional(9.5));
    style
        .text_styles
        .insert(egui::TextStyle::Monospace, egui::FontId::proportional(10.0));
    ctx.set_style(style);

    let mut visuals = egui::Visuals::dark();
    visuals.override_text_color = Some(color::TEXT);
    visuals.panel_fill = color::BG_DEEP;
    visuals.window_fill = color::BG_DEEP;
    visuals.extreme_bg_color = color::BG_DEEP;
    visuals.faint_bg_color = color::BG_CARD;
    visuals.code_bg_color = color::BG_DEEP;
    visuals.window_stroke = egui::Stroke::new(1.0_f32, color::BORDER);
    visuals.window_corner_radius = egui::CornerRadius::same(6);
    visuals.widgets.inactive.bg_fill = color::BG_ELEVATED;
    visuals.widgets.inactive.weak_bg_fill = color::BG_ELEVATED;
    visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, color::BORDER);
    visuals.widgets.hovered.bg_fill = color::ACCENT_DIM;
    visuals.widgets.hovered.weak_bg_fill = color::ACCENT_DIM;
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, color::ACCENT);
    visuals.widgets.active.bg_fill = color::ACCENT;
    visuals.widgets.active.weak_bg_fill = color::ACCENT;
    visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(4);
    visuals.widgets.hovered.corner_radius = egui::CornerRadius::same(4);
    visuals.widgets.active.corner_radius = egui::CornerRadius::same(4);
    visuals.widgets.open.corner_radius = egui::CornerRadius::same(4);
    visuals.selection.bg_fill = color::ACCENT_DIM;
    visuals.selection.stroke = egui::Stroke::new(1.0_f32, color::ACCENT);
    ctx.set_visuals(visuals);
}

fn card(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::NONE
        .fill(color::BG_PANEL)
        .stroke(egui::Stroke::new(1.0_f32, color::BORDER_SOFT))
        .corner_radius(egui::CornerRadius::same(5))
        .inner_margin(egui::Margin::symmetric(7, 5))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add_contents(ui);
        });
}

fn pill(ui: &mut egui::Ui, text: &str, bg: egui::Color32, fg: egui::Color32) {
    egui::Frame::NONE
        .fill(bg)
        .corner_radius(egui::CornerRadius::same(4))
        .inner_margin(egui::Margin::symmetric(5, 1))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).size(9.5).strong().color(fg));
        });
}

fn button(ui: &mut egui::Ui, label: &str, primary: bool, enabled: bool) -> bool {
    let text = if primary {
        egui::RichText::new(label)
            .strong()
            .size(10.5)
            .color(egui::Color32::WHITE)
    } else {
        egui::RichText::new(label).size(10.5).color(color::TEXT)
    };
    let mut widget = egui::Button::new(text)
        .fill(if primary {
            color::ACCENT
        } else {
            color::BG_ELEVATED
        })
        .stroke(egui::Stroke::new(
            1.0_f32,
            if primary {
                color::ACCENT
            } else {
                color::BORDER
            },
        ))
        .corner_radius(egui::CornerRadius::same(4))
        .min_size(egui::vec2(0.0, 20.0));
    if !enabled {
        widget = widget
            .fill(color::BG_CARD)
            .stroke(egui::Stroke::new(1.0_f32, color::BORDER_SOFT));
    }
    let response = ui.add_enabled(enabled, widget);
    if enabled {
        response.clicked()
    } else {
        false
    }
}

fn section_title(ui: &mut egui::Ui, title: &str) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(2.0, 10.0), egui::Sense::hover());
        ui.painter().rect_filled(rect, 1.0, color::CYAN);
        ui.label(egui::RichText::new(title).size(11.0).strong());
    });
}

fn field_label(ui: &mut egui::Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .size(10.0)
            .color(color::TEXT_MUTED),
    );
}

fn compact_input(ui: &mut egui::Ui, value: &mut String, width: f32, hint: &str) {
    ui.add(
        egui::TextEdit::singleline(value)
            .font(egui::FontId::proportional(10.5))
            .margin(egui::Margin::symmetric(4, 1))
            .hint_text(egui::RichText::new(hint).size(10.0))
            .desired_width(width),
    );
}

fn compact_drag(
    ui: &mut egui::Ui,
    value: &mut i32,
    range: std::ops::RangeInclusive<i32>,
    speed: f64,
) {
    ui.add_sized(
        [44.0, 18.0],
        egui::DragValue::new(value).range(range).speed(speed),
    );
}

struct GuiIndexProgress {
    logger: Arc<RequestLogger>,
    stage: Arc<Mutex<String>>,
    percent: Arc<AtomicI32>,
}

impl IndexProgress for GuiIndexProgress {
    fn line(&self, message: &str) {
        self.logger.info(message.to_string());
    }

    fn stage(&self, stage: &str) {
        if let Ok(mut current) = self.stage.lock() {
            *current = stage.to_string();
        }
        self.percent
            .store(if stage == "完成" { 100 } else { 0 }, Ordering::Relaxed);
    }

    fn percent(&self, percent: i32) {
        self.percent.store(percent.clamp(0, 100), Ordering::Relaxed);
    }
}

struct IndexJob {
    stage: Arc<Mutex<String>>,
    percent: Arc<AtomicI32>,
    done: Arc<AtomicBool>,
    exit_code: Arc<AtomicI32>,
    handle: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct Actions {
    start: bool,
    stop: bool,
    restart: bool,
    save: bool,
    save_restart: bool,
    reload: bool,
    copy_url: bool,
    open_root: bool,
    open_packages: bool,
    open_logs: bool,
    open_config: bool,
    open_readme: bool,
    rebuild_index: bool,
    clear_logs: bool,
    save_logs: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    Network,
    Packages,
}

enum Modal {
    None,
    Info { title: String, message: String },
    ConfirmRebuildDirty,
    ConfirmExit,
}

pub fn run(config_path: PathBuf, base_dir: PathBuf) -> Result<(), String> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([820.0, 480.0])
            .with_min_inner_size([680.0, 400.0])
            .with_title(format!("MicroGateway {GATEWAY_VERSION}")),
        ..Default::default()
    };
    eframe::run_native(
        "MicroGateway",
        options,
        Box::new(move |cc| {
            Ok(Box::new(GatewayApp::new(
                cc,
                config_path.clone(),
                base_dir.clone(),
            )))
        }),
    )
    .map_err(|error| error.to_string())
}

struct GatewayApp {
    config_path: PathBuf,
    base_dir: PathBuf,
    runtime: GatewayRuntime,
    buffer: Arc<LogBuffer>,
    saved: GatewaySettings,
    form: GatewaySettings,
    need_restart: bool,
    settings_tab: SettingsTab,
    settings_open: bool,
    logs: VecDeque<LogEntry>,
    log_paused: bool,
    index_job: Option<IndexJob>,
    modal: Modal,
    allow_close: bool,
    hint: String,
    hint_tone: egui::Color32,
}

impl GatewayApp {
    fn new(cc: &eframe::CreationContext<'_>, config_path: PathBuf, base_dir: PathBuf) -> Self {
        setup_theme(&cc.egui_ctx);
        let buffer = Arc::new(LogBuffer::new());
        let runtime = GatewayRuntime::new(base_dir.join("Logs"), false, Some(buffer.clone()));
        let mut startup = Vec::new();
        if !config_path.exists() {
            if let Some(parent) = config_path.parent() {
                if !parent.as_os_str().is_empty() {
                    let _ = fs::create_dir_all(parent);
                }
            }
            match fs::write(&config_path, default_ini()) {
                Ok(()) => startup.push(format!("已生成默认配置文件：{}", config_path.display())),
                Err(error) => startup.push(format!(
                    "生成默认配置文件失败：{}（{}）",
                    config_path.display(),
                    error
                )),
            }
        }
        let saved = GatewaySettings::load(&config_path);
        let form = saved.clone();
        let app = Self {
            config_path,
            base_dir,
            runtime,
            buffer,
            saved,
            form,
            need_restart: false,
            settings_tab: SettingsTab::Network,
            settings_open: false,
            logs: VecDeque::new(),
            log_paused: false,
            index_job: None,
            modal: Modal::None,
            allow_close: false,
            hint: "就绪".to_string(),
            hint_tone: color::TEXT_MUTED,
        };
        for message in startup {
            app.app_log("INFO", message);
        }
        app.app_log(
            "INFO",
            format!(
                "已加载配置：{}，监听={}，并发上限={}",
                app.config_path.display(),
                app.saved.listen_url,
                app.saved.max_concurrent
            ),
        );
        app
    }

    fn app_log(&self, level: &str, message: impl Into<String>) {
        let message = message.into();
        if let Some(logger) = self.runtime.last_logger() {
            if level.eq_ignore_ascii_case("ERROR") {
                logger.error(message);
            } else if level.eq_ignore_ascii_case("WARN") {
                logger.warn(message);
            } else {
                logger.info(message);
            }
        } else {
            self.buffer.add(LogEntry::system(level, message));
        }
    }

    fn set_hint(&mut self, text: impl Into<String>, tone: egui::Color32) {
        self.hint = text.into();
        self.hint_tone = tone;
    }

    fn is_dirty(&self) -> bool {
        self.form.is_dirty(&self.saved)
    }

    fn effective_hint(&self) -> (String, egui::Color32) {
        if self.is_dirty() {
            (
                if self.runtime.is_running() {
                    "设置有未保存的修改；保存后需要重启服务才会生效".to_string()
                } else {
                    "设置有未保存的修改，尚未写入配置文件".to_string()
                },
                color::WARNING,
            )
        } else if self.need_restart {
            ("配置已更新，重启服务后生效".to_string(), color::WARNING)
        } else {
            (self.hint.clone(), self.hint_tone)
        }
    }

    fn start_gateway(&mut self) {
        if self.runtime.is_running() {
            self.set_hint(
                format!("网关已在运行：{}", self.runtime.active_prefix()),
                color::INFO,
            );
            return;
        }
        let config = GatewayConfig::load_with_base(&self.config_path, &[], &self.base_dir);
        match self.runtime.start(&config) {
            Ok(prefix) => {
                self.need_restart = false;
                self.app_log(
                    "INFO",
                    format!(
                        "服务已启动：{}，资源根={}，最大并发={}，批量帧上限={}",
                        prefix,
                        config.resource_root_full_path.display(),
                        config.max_concurrent,
                        config.max_batch_frames
                    ),
                );
                self.set_hint(format!("服务已启动：{prefix}"), color::SUCCESS);
            }
            Err(error) => {
                self.set_hint(format!("启动失败：{error}"), color::DANGER);
                self.modal = Modal::Info {
                    title: "启动失败".to_string(),
                    message: error,
                };
            }
        }
    }

    fn stop_gateway(&mut self) {
        if !self.runtime.is_running() {
            self.set_hint("网关未运行", color::TEXT_MUTED);
            return;
        }
        self.runtime.stop();
        self.need_restart = false;
        self.set_hint(
            format!(
                "服务已停止；本次共处理 {} 个请求",
                self.runtime.total_requests()
            ),
            color::TEXT_MUTED,
        );
    }

    fn restart_gateway(&mut self) {
        if self.runtime.is_running() {
            self.runtime.stop();
        }
        self.start_gateway();
    }

    fn save_settings(&mut self, restart_running: bool) -> bool {
        let candidate = self.form.clone();
        let errors = candidate.validate();
        if !errors.is_empty() {
            self.set_hint("配置校验失败，未保存", color::DANGER);
            self.modal = Modal::Info {
                title: "配置校验失败".to_string(),
                message: errors.join("\n"),
            };
            return false;
        }
        if let Err(error) = candidate.save(&self.config_path) {
            self.set_hint("保存配置失败", color::DANGER);
            self.modal = Modal::Info {
                title: "保存配置失败".to_string(),
                message: error,
            };
            return false;
        }

        let previous = std::mem::replace(&mut self.saved, candidate.clone());
        self.form = candidate;
        let service_changes = self.saved.service_change_names(&previous);
        let package_changes = self.saved.package_change_names(&previous);
        let mut message = format!("配置已保存到 {}", self.config_path.display());
        if !service_changes.is_empty() {
            message.push_str(&format!("；需重启服务生效：{}", service_changes.join("、")));
        }
        if !package_changes.is_empty() {
            message.push_str(&format!(
                "；下次重建索引生效：{}",
                package_changes.join("、")
            ));
        }
        self.app_log("INFO", message);
        self.set_hint("配置已保存", color::SUCCESS);

        if restart_running && self.runtime.is_running() {
            self.restart_gateway();
            return true;
        }
        if self.runtime.is_running() && !service_changes.is_empty() {
            self.need_restart = true;
            self.set_hint(
                format!(
                    "配置已保存；{} 需重启服务后生效",
                    service_changes.join("、")
                ),
                color::WARNING,
            );
        } else {
            self.need_restart = false;
        }
        true
    }

    fn reload_settings(&mut self) {
        self.saved = GatewaySettings::load(&self.config_path);
        self.form = self.saved.clone();
        if self.runtime.is_running() {
            self.need_restart = true;
            self.set_hint("配置已重新加载；运行中的服务需重启后生效", color::WARNING);
        } else {
            self.need_restart = false;
            self.set_hint("配置已重新加载", color::SUCCESS);
        }
        self.app_log("INFO", "已重新加载配置文件");
    }

    fn start_index_job(&mut self, save_first: bool) {
        if save_first && !self.save_settings(false) {
            return;
        }
        if self.index_job.is_some() {
            self.set_hint("资源包索引已在重建", color::WARNING);
            return;
        }
        let config_path = self.config_path.clone();
        let base_dir = self.base_dir.clone();
        let logger = Arc::new(RequestLogger::new(
            Some(self.base_dir.join("Logs")),
            false,
            Some(self.buffer.clone()),
        ));
        let stage = Arc::new(Mutex::new("准备中".to_string()));
        let percent = Arc::new(AtomicI32::new(0));
        let done = Arc::new(AtomicBool::new(false));
        let exit_code = Arc::new(AtomicI32::new(-1));
        let progress = GuiIndexProgress {
            logger: logger.clone(),
            stage: stage.clone(),
            percent: percent.clone(),
        };
        logger.info("开始重建资源包索引……");
        let thread_done = done.clone();
        let thread_exit = exit_code.clone();
        let spawned = std::thread::Builder::new()
            .name("MicroGateway.Index".to_string())
            .spawn(move || {
                let config = GatewayConfig::load_with_base(&config_path, &[], &base_dir);
                let code = package::run(&config, &logger, &progress);
                thread_exit.store(code, Ordering::Release);
                thread_done.store(true, Ordering::Release);
            });
        match spawned {
            Ok(handle) => {
                self.index_job = Some(IndexJob {
                    stage,
                    percent,
                    done,
                    exit_code,
                    handle: Some(handle),
                });
                self.set_hint("正在重建资源包索引……", color::INFO);
            }
            Err(error) => {
                self.app_log("ERROR", format!("启动索引线程失败：{error}"));
                self.set_hint(format!("启动索引线程失败：{error}"), color::DANGER);
            }
        }
    }

    fn poll_index_job(&mut self) {
        let finished = self
            .index_job
            .as_ref()
            .map(|job| job.done.load(Ordering::Acquire))
            .unwrap_or(false);
        if !finished {
            return;
        }
        let Some(mut job) = self.index_job.take() else {
            return;
        };
        if let Some(handle) = job.handle.take() {
            let _ = handle.join();
        }
        let exit = job.exit_code.load(Ordering::Acquire);
        if exit == 0 {
            self.app_log("INFO", "资源包索引重建完成");
            self.set_hint("资源包索引重建完成", color::SUCCESS);
        } else {
            self.app_log("ERROR", format!("资源包索引重建失败，退出码 {exit}"));
            self.set_hint("资源包索引重建失败，详见日志", color::DANGER);
        }
    }

    fn drain_logs(&mut self) {
        let pending = self.buffer.take_pending(500);
        for entry in pending {
            self.logs.push_back(entry);
        }
        while self.logs.len() > 5000 {
            self.logs.pop_front();
        }
    }

    fn handle_actions(&mut self, ctx: &egui::Context, actions: Actions) {
        if actions.save {
            self.save_settings(false);
        }
        if actions.save_restart && self.save_settings(false) {
            self.restart_gateway();
        }
        if actions.start {
            self.start_gateway();
        }
        if actions.stop {
            self.stop_gateway();
        }
        if actions.restart {
            self.restart_gateway();
        }
        if actions.reload {
            self.reload_settings();
        }
        if actions.copy_url {
            let raw = if self.runtime.is_running() {
                self.runtime.active_prefix()
            } else {
                normalize_listen_url(&self.form.listen_url)
            };
            let url = browser_url(&raw);
            ctx.copy_text(url.clone());
            self.app_log("INFO", format!("已复制访问地址：{url}"));
            self.set_hint(format!("已复制访问地址：{url}"), color::SUCCESS);
        }
        if actions.open_root {
            self.open_path_from_config(true, false);
        }
        if actions.open_packages {
            self.open_path_from_config(false, true);
        }
        if actions.open_logs {
            let directory = self.runtime.log_directory().to_path_buf();
            self.open_path(&directory, "日志目录", false);
        }
        if actions.open_config {
            self.open_path(&self.config_path.clone(), "配置文件", true);
        }
        if actions.open_readme {
            let readme = self.base_dir.join("README.md");
            self.open_path(&readme, "说明文档", false);
        }
        if actions.rebuild_index {
            if self.index_job.is_some() {
                self.set_hint("资源包索引已在重建", color::WARNING);
            } else if self.is_dirty() {
                self.modal = Modal::ConfirmRebuildDirty;
            } else {
                self.start_index_job(false);
            }
        }
        if actions.clear_logs {
            self.buffer.clear();
            self.logs.clear();
            self.app_log("INFO", "已清空日志显示（日志文件不受影响）");
        }
        if actions.save_logs {
            self.save_logs_dialog();
        }
    }

    fn open_path_from_config(&mut self, resource: bool, packages: bool) {
        let config = GatewayConfig::load_with_base(&self.config_path, &[], &self.base_dir);
        if resource {
            let path = config.resource_root_full_path.clone();
            self.open_path(&path, "资源根目录", false);
        }
        if packages {
            let path = config.packages_root_full_path.clone();
            self.open_path(&path, "资源包目录", false);
        }
    }

    fn open_path(&mut self, path: &Path, caption: &str, notepad: bool) {
        if !path.exists() {
            self.set_hint(
                format!("{caption}不存在：{}", path.display()),
                color::WARNING,
            );
            return;
        }
        match open_with_os(path, notepad) {
            Ok(()) => self.set_hint(
                format!("已打开{caption}：{}", path.display()),
                color::TEXT_MUTED,
            ),
            Err(error) => self.set_hint(format!("打开{caption}失败：{error}"), color::DANGER),
        }
    }

    fn save_logs_dialog(&mut self) {
        let file_name = format!(
            "MicroGateway-logs-{}.tsv",
            chrono::Local::now().format("%Y%m%d-%H%M%S")
        );
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(&file_name)
            .add_filter("Tab 分隔日志", &["tsv", "log", "txt"])
            .save_file()
        else {
            return;
        };
        let entries: Vec<LogEntry> = self.logs.iter().cloned().collect();
        match save_logs_tsv(&path, &entries) {
            Ok(()) => self.set_hint(format!("日志已另存为：{}", path.display()), color::SUCCESS),
            Err(error) => self.set_hint(format!("日志另存失败：{error}"), color::DANGER),
        }
    }

    fn handle_close_request(&mut self, ctx: &egui::Context) {
        if ctx.input(|input| input.viewport().close_requested()) && !self.allow_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.modal = Modal::ConfirmExit;
        }
    }

    fn ui_modals(&mut self, ctx: &egui::Context) {
        let modal = std::mem::replace(&mut self.modal, Modal::None);
        match modal {
            Modal::None => {}
            Modal::Info { title, message } => {
                let mut close = false;
                egui::Modal::new(egui::Id::new("microgateway_info_modal")).show(ctx, |ui| {
                    ui.set_width(340.0);
                    ui.label(egui::RichText::new(&title).size(14.0).strong());
                    ui.add_space(5.0);
                    ui.label(
                        egui::RichText::new(&message)
                            .size(13.0)
                            .color(color::TEXT_MUTED),
                    );
                    ui.add_space(10.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if button(ui, "确定", true, true) {
                            close = true;
                        }
                    });
                });
                if !close && matches!(self.modal, Modal::None) {
                    self.modal = Modal::Info { title, message };
                }
            }
            Modal::ConfirmRebuildDirty => {
                let mut choice = 0u8;
                egui::Modal::new(egui::Id::new("microgateway_rebuild_modal")).show(ctx, |ui| {
                    ui.set_width(390.0);
                    ui.label(egui::RichText::new("重建资源包索引").size(14.0).strong());
                    ui.add_space(5.0);
                    ui.label(
                        egui::RichText::new("设置有未保存的修改。重建索引使用已保存的配置。")
                            .size(13.0)
                            .color(color::TEXT_MUTED),
                    );
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if button(ui, "保存并重建", true, true) {
                            choice = 1;
                        }
                        if button(ui, "用已保存配置重建", false, true) {
                            choice = 2;
                        }
                        if button(ui, "取消", false, true) {
                            choice = 3;
                        }
                    });
                });
                match choice {
                    1 => self.start_index_job(true),
                    2 => self.start_index_job(false),
                    3 => {}
                    _ => {
                        if let Modal::None = self.modal {
                            self.modal = Modal::ConfirmRebuildDirty;
                        }
                    }
                }
            }
            Modal::ConfirmExit => {
                let mut exit = false;
                let mut cancel = false;
                egui::Modal::new(egui::Id::new("microgateway_exit_modal")).show(ctx, |ui| {
                    ui.set_width(340.0);
                    ui.label(egui::RichText::new("退出 MicroGateway").size(14.0).strong());
                    ui.add_space(5.0);
                    let message = if self.runtime.is_running() {
                        "网关正在运行，退出将停止服务。确定退出吗？"
                    } else if self.index_job.is_some() {
                        "资源包索引正在重建，退出会中止构建。确定退出吗？"
                    } else {
                        "确定退出 MicroGateway 吗？"
                    };
                    ui.label(
                        egui::RichText::new(message)
                            .size(13.0)
                            .color(color::TEXT_MUTED),
                    );
                    ui.add_space(10.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if button(ui, "退出", true, true) {
                            exit = true;
                        }
                        if button(ui, "取消", false, true) {
                            cancel = true;
                        }
                    });
                });
                if exit {
                    self.allow_close = true;
                    self.runtime.stop();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                } else if cancel {
                    self.modal = Modal::None;
                } else {
                    self.modal = Modal::ConfirmExit;
                }
            }
        }
    }
}

fn open_with_os(path: &Path, notepad: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        let program = if notepad {
            "notepad.exe"
        } else {
            "explorer.exe"
        };
        Command::new(program)
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
    #[cfg(target_os = "macos")]
    {
        let _ = notepad;
        Command::new("open")
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = notepad;
        Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}

fn browser_url(raw: &str) -> String {
    let normalized = normalize_listen_url(raw);
    let Some(scheme_end) = normalized.find("://") else {
        return normalized;
    };
    let rest = &normalized[scheme_end + 3..];
    let authority_end = rest.find('/').unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let path = &rest[authority_end..];
    let Some(colon) = authority.rfind(':') else {
        return normalized;
    };
    let host = &authority[..colon];
    let port = &authority[colon + 1..];
    let replacement = if host == "+"
        || host == "*"
        || host == "0.0.0.0"
        || host.eq_ignore_ascii_case("localhost")
    {
        "127.0.0.1"
    } else {
        host
    };
    format!(
        "{}://{}:{}{}",
        &normalized[..scheme_end],
        replacement,
        port,
        if path.is_empty() { "/" } else { path }
    )
}

fn format_count(value: u64) -> String {
    let digits = value.to_string();
    let mut output = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            output.push(',');
        }
        output.push(ch);
    }
    output
}

fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0usize;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn format_duration(seconds: u64) -> String {
    let days = seconds / 86_400;
    let hours = (seconds % 86_400) / 3_600;
    let minutes = (seconds % 3_600) / 60;
    let secs = seconds % 60;
    if days > 0 {
        format!("{days}天 {hours:02}:{minutes:02}:{secs:02}")
    } else {
        format!("{hours:02}:{minutes:02}:{secs:02}")
    }
}

fn truncate_chars(value: &str, max_chars: usize) -> String {
    if value.chars().count() <= max_chars {
        value.to_string()
    } else {
        let mut shortened: String = value.chars().take(max_chars.saturating_sub(1)).collect();
        shortened.push('…');
        shortened
    }
}

impl GatewayApp {
    fn ui_header(&self, ui: &mut egui::Ui) {
        let running = self.runtime.is_running();
        let active_prefix = if running {
            self.runtime.active_prefix()
        } else {
            normalize_listen_url(&self.form.listen_url)
        };
        let concurrent = if running {
            format!(
                "{} / {}",
                self.runtime.active_requests(),
                self.runtime.max_concurrent()
            )
        } else {
            "-".to_string()
        };
        let requests = if running {
            format_count(self.runtime.total_requests())
        } else {
            "-".to_string()
        };
        let bytes = if running {
            format_bytes(self.runtime.total_bytes())
        } else {
            "-".to_string()
        };
        let uptime = if running {
            self.runtime
                .started_at()
                .map(|started| format_duration(started.elapsed().as_secs()))
                .unwrap_or_else(|| "-".to_string())
        } else {
            "-".to_string()
        };

        egui::Frame::NONE
            .fill(color::BG_PANEL)
            .stroke(egui::Stroke::new(1.0_f32, color::BORDER_SOFT))
            .corner_radius(egui::CornerRadius::same(5))
            .inner_margin(egui::Margin::symmetric(7, 4))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    if running {
                        pill(
                            ui,
                            "● 运行中",
                            color::SUCCESS.gamma_multiply(0.16),
                            color::SUCCESS,
                        );
                    } else {
                        pill(
                            ui,
                            "● 已停止",
                            color::DANGER.gamma_multiply(0.14),
                            color::DANGER,
                        );
                    };
                    ui.label(
                        egui::RichText::new("MicroGateway")
                            .size(12.5)
                            .strong()
                            .color(color::TEXT),
                    );
                    ui.separator();
                    ui.label(
                        egui::RichText::new(truncate_chars(&active_prefix, 34))
                            .monospace()
                            .size(10.5)
                            .color(color::TEXT),
                    )
                    .on_hover_text(&active_prefix);
                    ui.separator();
                    ui.label(
                        egui::RichText::new(format!(
                            "并发 {concurrent}  │  请求 {requests}  │  {bytes}  │  {uptime}"
                        ))
                        .monospace()
                        .size(10.0)
                        .color(color::TEXT_MUTED),
                    );
                });
            });
    }

    fn ui_controls(&mut self, ui: &mut egui::Ui, actions: &mut Actions) {
        let running = self.runtime.is_running();
        let index_running = self.index_job.is_some();
        let settings_open = self.settings_open;
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                actions.start |= button(ui, "▶ 启动", true, !running);
                actions.stop |= button(ui, "■ 停止", false, running);
                actions.restart |= button(ui, "⟳ 重启", false, running);
                ui.separator();
                actions.save |= button(ui, "保存", false, true);
                actions.save_restart |= button(ui, "存并重启", false, true);
                actions.reload |= button(ui, "重载", false, true);
                ui.separator();
                actions.rebuild_index |= button(ui, "重建索引", false, !index_running);
                actions.copy_url |= button(ui, "复制地址", false, true);
                ui.separator();
                if button(ui, "设置", settings_open, true) {
                    self.settings_open = !self.settings_open;
                }
                ui.menu_button(egui::RichText::new("目录").size(10.5), |ui| {
                    ui.set_min_width(116.0);
                    if ui.button("打开资源目录").clicked() {
                        actions.open_root = true;
                        ui.close_menu();
                    }
                    if ui.button("打开资源包目录").clicked() {
                        actions.open_packages = true;
                        ui.close_menu();
                    }
                    if ui.button("打开日志目录").clicked() {
                        actions.open_logs = true;
                        ui.close_menu();
                    }
                    if ui.button("打开配置文件").clicked() {
                        actions.open_config = true;
                        ui.close_menu();
                    }
                    if ui.button("查看说明").clicked() {
                        actions.open_readme = true;
                        ui.close_menu();
                    }
                });
            });
            if let Some(job) = &self.index_job {
                let percent = job.percent.load(Ordering::Relaxed).clamp(0, 100) as f32 / 100.0;
                let stage = job
                    .stage
                    .lock()
                    .map(|stage| stage.clone())
                    .unwrap_or_else(|_| "重建中".to_string());
                ui.add_space(2.0);
                ui.add(
                    egui::ProgressBar::new(percent)
                        .desired_height(10.0)
                        .text(
                            egui::RichText::new(format!("{stage} · {:.0}%", percent * 100.0))
                                .size(9.0),
                        )
                        .animate(true),
                );
            }
        });
    }

    fn ui_settings(&mut self, ui: &mut egui::Ui) {
        if !self.settings_open {
            return;
        }
        let dirty = self.is_dirty();
        card(ui, |ui| {
            ui.horizontal(|ui| {
                section_title(ui, "设置");
                ui.selectable_value(&mut self.settings_tab, SettingsTab::Network, "网络");
                ui.selectable_value(&mut self.settings_tab, SettingsTab::Packages, "资源包");
                if dirty {
                    pill(
                        ui,
                        "未保存",
                        color::WARNING.gamma_multiply(0.16),
                        color::WARNING,
                    );
                } else {
                    pill(
                        ui,
                        "已保存",
                        color::SUCCESS.gamma_multiply(0.12),
                        color::SUCCESS,
                    );
                }
                let scope_hint = if self.runtime.is_running() {
                    match self.settings_tab {
                        SettingsTab::Network => "网络设置保存后需重启生效",
                        SettingsTab::Packages => "资源包设置下次重建索引生效",
                    }
                } else {
                    "保存后生效"
                };
                ui.label(
                    egui::RichText::new(scope_hint)
                        .size(9.5)
                        .color(color::TEXT_DIM),
                );
            });
            ui.separator();
            match self.settings_tab {
                SettingsTab::Network => self.ui_network_settings(ui),
                SettingsTab::Packages => self.ui_package_settings(ui),
            }
        });
    }

    fn ui_network_settings(&mut self, ui: &mut egui::Ui) {
        let base_dir = self.base_dir.clone();
        ui.horizontal_wrapped(|ui| {
            field_label(ui, "监听");
            compact_input(ui, &mut self.form.listen_url, 260.0, "http://0.0.0.0:7777/");
            field_label(ui, "并发");
            compact_drag(ui, &mut self.form.max_concurrent, 1..=1024, 1.0);
            field_label(ui, "延迟ms");
            compact_drag(ui, &mut self.form.artificial_delay_ms, 0..=60_000, 10.0);
            field_label(ui, "批量帧");
            compact_drag(ui, &mut self.form.max_batch_frames, 1..=4096, 1.0);
        });
        ui.horizontal_wrapped(|ui| {
            field_label(ui, "资源根");
            compact_input(ui, &mut self.form.resource_root, 320.0, "..\\ClientData");
            if button(ui, "浏览", false, true) {
                let initial = resolve_for_browse(
                    &self.form.resource_root,
                    &base_dir,
                    &self.form.packages_root,
                );
                if let Some(directory) = rfd::FileDialog::new().set_directory(initial).pick_folder()
                {
                    self.form.resource_root = directory.to_string_lossy().into_owned();
                }
            }
            field_label(ui, "访问码");
            compact_input(ui, &mut self.form.access_code, 120.0, "留空不鉴权");
        });
        ui.horizontal_wrapped(|ui| {
            field_label(ui, "跨域");
            compact_input(ui, &mut self.form.allow_origin, 120.0, "* 或留空");
            ui.label(
                egui::RichText::new("并发排队 30s · 待处理上限 并发×4 · 延迟作用于所有路由")
                    .size(9.5)
                    .color(color::TEXT_DIM),
            );
        });
    }

    fn ui_package_settings(&mut self, ui: &mut egui::Ui) {
        let base_dir = self.base_dir.clone();
        ui.horizontal_wrapped(|ui| {
            field_label(ui, "资源包");
            compact_input(ui, &mut self.form.packages_root, 260.0, "Packages");
            if button(ui, "浏览", false, true) {
                let initial = resolve_for_browse(
                    &self.form.packages_root,
                    &base_dir,
                    &self.form.resource_root,
                );
                if let Some(directory) = rfd::FileDialog::new().set_directory(initial).pick_folder()
                {
                    self.form.packages_root = directory.to_string_lossy().into_owned();
                }
            }
            field_label(ui, "忽略");
            compact_input(ui, &mut self.form.ignore_dirs, 150.0, "Map/Unused");
        });
        ui.horizontal_wrapped(|ui| {
            field_label(ui, "单包MB");
            compact_drag(ui, &mut self.form.max_package_mb, 1..=65_536, 8.0);
            ui.checkbox(&mut self.form.build_zip, "zip");
            ui.checkbox(&mut self.form.hash_assets, "单文件SHA256");
            ui.checkbox(&mut self.form.incremental_hash, "增量哈希");
            ui.checkbox(&mut self.form.shard_manifest, "分片清单");
            ui.label(
                egui::RichText::new("下次重建索引生效；忽略目录用逗号/分号/竖线分隔")
                    .size(9.5)
                    .color(color::TEXT_DIM),
            );
        });
    }

    fn ui_logs(&mut self, ui: &mut egui::Ui, actions: &mut Actions) {
        let paused = self.log_paused;
        let dropped = self.buffer.dropped();
        let log_count = self.logs.len();
        card(ui, |ui| {
            ui.horizontal(|ui| {
                section_title(ui, "日志");
                pill(
                    ui,
                    &format!("{log_count} 条"),
                    color::BG_CARD,
                    color::TEXT_MUTED,
                );
                if dropped > 0 {
                    pill(
                        ui,
                        &format!("队列溢出丢弃 {dropped}"),
                        color::WARNING.gamma_multiply(0.16),
                        color::WARNING,
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    actions.save_logs |= button(ui, "另存", false, true);
                    actions.clear_logs |= button(ui, "清空", false, true);
                    ui.checkbox(&mut self.log_paused, egui::RichText::new("暂停").size(10.0));
                });
            });
            ui.separator();
            let available_height = (ui.available_height() - 4.0).max(80.0);
            egui::ScrollArea::vertical()
                .id_salt("microgateway_log_scroll")
                .auto_shrink([false, false])
                .max_height(available_height)
                .stick_to_bottom(!paused)
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 1.0;
                    if self.logs.is_empty() {
                        ui.add_space(14.0);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                egui::RichText::new("暂无日志")
                                    .size(11.5)
                                    .color(color::TEXT_MUTED),
                            );
                            ui.label(
                                egui::RichText::new(
                                    "启动服务或重建索引后，访问与构建日志会显示在这里",
                                )
                                .size(10.0)
                                .color(color::TEXT_DIM),
                            );
                        });
                    }
                    for entry in &self.logs {
                        let tone = log_entry_color(entry);
                        let line = entry.text_line();
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&line)
                                    .monospace()
                                    .size(10.0)
                                    .color(tone),
                            )
                            .truncate(),
                        )
                        .on_hover_text(entry.message.as_str());
                    }
                });
        });
    }
}

impl eframe::App for GatewayApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_close_request(ctx);
        self.poll_index_job();
        self.drain_logs();

        let mut actions = Actions::default();
        egui::TopBottomPanel::top("microgateway_top")
            .frame(
                egui::Frame::NONE
                    .fill(color::BG_DEEP)
                    .inner_margin(egui::Margin::symmetric(6, 4)),
            )
            .show(ctx, |ui| {
                self.ui_header(ui);
            });

        let (hint, tone) = self.effective_hint();
        egui::TopBottomPanel::bottom("microgateway_bottom")
            .frame(
                egui::Frame::NONE
                    .fill(color::BG_DEEP)
                    .inner_margin(egui::Margin::symmetric(6, 4)),
            )
            .show(ctx, |ui| {
                egui::Frame::NONE
                    .fill(color::BG_PANEL)
                    .stroke(egui::Stroke::new(1.0_f32, color::BORDER_SOFT))
                    .corner_radius(egui::CornerRadius::same(5))
                    .inner_margin(egui::Margin::symmetric(7, 3))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("●").size(8.0).color(tone));
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&hint)
                                        .size(10.0)
                                        .color(color::TEXT_MUTED),
                                )
                                .truncate(),
                            )
                            .on_hover_text(&hint);
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        egui::RichText::new(format!("v{GATEWAY_VERSION}"))
                                            .size(9.5)
                                            .color(color::TEXT_DIM),
                                    );
                                    if self.is_dirty() {
                                        ui.label(
                                            egui::RichText::new("● 未保存")
                                                .size(9.5)
                                                .color(color::WARNING),
                                        );
                                    }
                                },
                            );
                        });
                    });
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(color::BG_DEEP)
                    .inner_margin(egui::Margin::symmetric(6, 3)),
            )
            .show(ctx, |ui| {
                self.ui_controls(ui, &mut actions);
                if self.settings_open {
                    ui.add_space(3.0);
                    self.ui_settings(ui);
                }
                ui.add_space(3.0);
                self.ui_logs(ui, &mut actions);
            });

        self.handle_actions(ctx, actions);
        self.ui_modals(ctx);

        let active = self.runtime.is_running() || self.index_job.is_some();
        ctx.request_repaint_after(if active {
            Duration::from_millis(250)
        } else {
            Duration::from_millis(500)
        });
    }
}

impl Drop for GatewayApp {
    fn drop(&mut self) {
        self.runtime.stop();
    }
}

fn resolve_for_browse(value: &str, base_dir: &Path, fallback: &str) -> PathBuf {
    let path = Path::new(value.trim());
    let candidate = if path.is_absolute() {
        path.to_path_buf()
    } else {
        base_dir.join(path)
    };
    if candidate.is_dir() {
        return candidate;
    }
    // Default config (`..\ClientData` / `Packages`) is relative to the exe or
    // resource root. Try a few nearby roots so the dialog opens sensibly.
    let fallback_path = Path::new(fallback.trim());
    let fallback_candidate = if fallback_path.is_absolute() {
        fallback_path.to_path_buf()
    } else {
        base_dir.join(fallback_path)
    };
    if fallback_candidate.is_dir() {
        return fallback_candidate;
    }
    let mut current = Some(base_dir);
    for _ in 0..4 {
        let Some(directory) = current else { break };
        let leaf = path.file_name().map(Path::new);
        if let Some(leaf) = leaf {
            let candidate = directory.join(leaf);
            if candidate.is_dir() {
                return candidate;
            }
        }
        current = directory.parent();
    }
    base_dir.to_path_buf()
}

fn log_entry_color(entry: &LogEntry) -> egui::Color32 {
    if entry.is_access() {
        if entry.status_code >= 500 {
            color::DANGER
        } else if entry.status_code >= 400 {
            color::WARNING
        } else {
            color::TEXT_MUTED
        }
    } else if entry.level.eq_ignore_ascii_case("ERROR") {
        color::DANGER
    } else if entry.level.eq_ignore_ascii_case("WARN") {
        color::WARNING
    } else {
        color::TEXT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_url_replaces_wildcard_hosts_and_keeps_base_path() {
        assert_eq!(browser_url("http://0.0.0.0:7777"), "http://127.0.0.1:7777/");
        assert_eq!(
            browser_url("http://+:7780/gw/"),
            "http://127.0.0.1:7780/gw/"
        );
        assert_eq!(
            browser_url("http://localhost:7777/"),
            "http://127.0.0.1:7777/"
        );
        assert_eq!(
            browser_url("http://192.168.1.5:7777/"),
            "http://192.168.1.5:7777/"
        );
    }

    #[test]
    fn formatting_helpers_are_stable() {
        assert_eq!(format_count(0), "0");
        assert_eq!(format_count(999), "999");
        assert_eq!(format_count(1000), "1,000");
        assert_eq!(format_count(1234567), "1,234,567");
        assert_eq!(format_bytes(1024), "1.0 KB");
        assert_eq!(format_duration(65), "00:01:05");
        assert_eq!(format_duration(90_000), "1天 01:00:00");
    }
}
