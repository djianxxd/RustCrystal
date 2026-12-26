//! 图库资源编辑器（图像、遮罩与动作帧）。

use super::codec::{
    action_name, default_monster_frames, default_npc_frames, LibFile, ACTION_STANDING,
};
use crate::theme::{self, color};
use crate::ui as tool_ui;
use eframe::egui;
use image::RgbaImage;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 缩略图缓存上限，避免翻遍大图库后占用过多内存/纹理。
const MAX_THUMB_CACHE: usize = 600;
/// 每帧最多新解码的缩略图数量，保证大图库翻页时界面不卡顿。
const THUMB_BUDGET_PER_FRAME: usize = 24;

#[derive(Clone, Copy, PartialEq, Eq)]
enum EditorTab {
    Images,
    Mask,
    Frames,
}

#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum ViewMode {
    Image,
    Overlay,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PreviewBg {
    Checker,
    Black,
    White,
}

enum DialogState {
    None,
    Info(String),
    Confirm {
        title: &'static str,
        message: String,
        action: ConfirmAction,
        danger: bool,
    },
    BulkOffset {
        dx: i32,
        dy: i32,
    },
}

#[allow(dead_code)]
#[derive(Clone, Copy)]
enum ConfirmAction {
    DeleteSelected,
    RemoveBlanks(bool),
    ImportShadows,
    ClearLibrary,
}

#[derive(Clone, Debug)]
struct FrameEditRow {
    action: u8,
    start: i32,
    count: i32,
    skip: i32,
    interval: i32,
    effect_start: i32,
    effect_count: i32,
    effect_skip: i32,
    effect_interval: i32,
    reverse: bool,
    blend: bool,
}

impl From<super::codec::FrameDef> for FrameEditRow {
    fn from(d: super::codec::FrameDef) -> Self {
        Self {
            action: d.action,
            start: d.start,
            count: d.count,
            skip: d.skip,
            interval: d.interval,
            effect_start: d.effect_start,
            effect_count: d.effect_count,
            effect_skip: d.effect_skip,
            effect_interval: d.effect_interval,
            reverse: d.reverse,
            blend: d.blend,
        }
    }
}

#[derive(Default)]
struct ConvertProgress {
    total: usize,
    done: usize,
    current: String,
    errors: Vec<String>,
    running: bool,
}

/// 双击缩略图后弹出的独立预览窗口状态。
///
/// 预览的是双击瞬间的图像快照，不依赖主窗口的选中帧、遮罩页签、参考图或偏移，
/// 因此主界面右侧的预览面板仍保持原有行为。
struct ImagePreviewWindow {
    frame_index: usize,
    library_name: String,
    library_path: String,
    image_size: [usize; 2],
    texture: egui::TextureHandle,
    checker: egui::TextureHandle,
    background: PreviewBg,
    zoom: f32,
    fit: bool,
    pan: egui::Vec2,
    fit_zoom: f32,
}

impl ImagePreviewWindow {
    const MIN_ZOOM: f32 = 0.05;
    const MAX_ZOOM: f32 = 16.0;

    fn title(&self) -> String {
        format!(
            "图片预览 · 帧 #{} · {}",
            self.frame_index, self.library_name
        )
    }

    fn display_zoom(&self) -> f32 {
        if self.fit {
            self.fit_zoom
        } else {
            self.zoom
        }
    }

    /// 原生立即视口：一个可以独立移动、缩放和关闭的顶层窗口。
    fn ui_native(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("standalone_preview_toolbar")
            .frame(
                egui::Frame::NONE
                    .fill(color::BG_DEEP)
                    .inner_margin(egui::Margin::symmetric(10, 8)),
            )
            .show(ctx, |ui| self.ui_toolbar(ui));
        egui::TopBottomPanel::bottom("standalone_preview_status")
            .frame(theme::bottom_bar_frame())
            .show(ctx, |ui| self.ui_status(ui));
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(color::BG_DEEP)
                    .inner_margin(egui::Margin::same(10)),
            )
            .show(ctx, |ui| self.ui_canvas(ui));
    }

    /// 后端不支持多视口时退化为模态窗口，保证功能仍然可用。
    fn ui_embedded(&mut self, ctx: &egui::Context, open: &mut bool) {
        egui::Window::new(self.title())
            .id(egui::Id::new("standalone_preview_embedded"))
            .open(open)
            .default_size([920.0, 660.0])
            .min_width(520.0)
            .min_height(420.0)
            .collapsible(false)
            .show(ctx, |ui| {
                self.ui_toolbar(ui);
                ui.separator();
                let canvas_h = (ui.available_height() - 34.0).max(160.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), canvas_h),
                    egui::Layout::top_down(egui::Align::LEFT),
                    |ui| self.ui_canvas(ui),
                );
                ui.separator();
                self.ui_status(ui);
            });
    }

    fn ui_toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new(format!("帧 #{}", self.frame_index))
                    .strong()
                    .color(color::CYAN),
            );
            ui.label(egui::RichText::new(&self.library_name).strong());
            ui.separator();
            ui.label("背景");
            for (bg, name) in [
                (PreviewBg::Checker, "棋盘"),
                (PreviewBg::Black, "黑色"),
                (PreviewBg::White, "白色"),
            ] {
                let selected = self.background == bg;
                if ui
                    .selectable_label(selected, name)
                    .on_hover_text("切换预览背景")
                    .clicked()
                {
                    self.background = bg;
                }
            }
            ui.separator();
            if ui
                .selectable_label(self.fit, "适应窗口")
                .on_hover_text("完整显示整张图片")
                .clicked()
            {
                self.fit = true;
                self.pan = egui::Vec2::ZERO;
            }
            if ui
                .button("100%")
                .on_hover_text("按原始像素尺寸显示")
                .clicked()
            {
                self.fit = false;
                self.zoom = 1.0;
                self.pan = egui::Vec2::ZERO;
            }
            ui.separator();
            ui.label("缩放");
            let mut zoom = self.display_zoom();
            if ui
                .add(
                    egui::Slider::new(
                        &mut zoom,
                        Self::MIN_ZOOM..=Self::MAX_ZOOM,
                    )
                    .logarithmic(true)
                    .show_value(false),
                )
                .changed()
            {
                self.fit = false;
                self.zoom = zoom.clamp(Self::MIN_ZOOM, Self::MAX_ZOOM);
            }
            ui.label(format!("{:.0}%", self.display_zoom() * 100.0));
        });
    }

    fn ui_status(&self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!(
                    "{} × {} 像素",
                    self.image_size[0], self.image_size[1]
                ))
                .size(12.0)
                .color(color::TEXT_MUTED),
            );
            ui.separator();
            ui.label(
                egui::RichText::new(format!("缩放 {:.0}%", self.display_zoom() * 100.0))
                    .size(12.0)
                    .color(color::CYAN),
            );
            ui.separator();
            ui.add(
                egui::Label::new(
                    egui::RichText::new(&self.library_path)
                        .size(12.0)
                        .color(color::TEXT_DIM),
                )
                .truncate(),
            )
            .on_hover_text(&self.library_path);
        });
    }

    fn ui_canvas(&mut self, ui: &mut egui::Ui) {
        let (rect, resp) = ui.allocate_exact_size(
            ui.available_size().max(egui::vec2(1.0, 1.0)),
            egui::Sense::click_and_drag(),
        );
        if rect.width() <= 1.0 || rect.height() <= 1.0 {
            return;
        }

        let tex_size = self.texture.size_vec2();
        let fit_zoom = ((rect.width() - 24.0).max(1.0) / tex_size.x.max(1.0))
            .min((rect.height() - 24.0).max(1.0) / tex_size.y.max(1.0))
            .clamp(Self::MIN_ZOOM, Self::MAX_ZOOM);
        self.fit_zoom = fit_zoom;

        let old_zoom = self.display_zoom();
        let (pointer_pos, scroll_y, zoom_delta) = ui.input(|i| {
            (
                i.pointer.hover_pos(),
                i.smooth_scroll_delta.y,
                i.zoom_delta(),
            )
        });
        if resp.hovered() && (zoom_delta != 1.0 || scroll_y.abs() > 0.0) {
            let factor = if zoom_delta != 1.0 {
                zoom_delta
            } else {
                (scroll_y * 0.002).exp()
            };
            let new_zoom = (old_zoom * factor).clamp(Self::MIN_ZOOM, Self::MAX_ZOOM);
            if (new_zoom - old_zoom).abs() > 1e-4 {
                // 以鼠标所在位置为锚点缩放，避免放大后目标跑出视野。
                let pointer = pointer_pos.unwrap_or(rect.center());
                let old_center = rect.center() + self.pan;
                let rel = (pointer - old_center) / old_zoom.max(1e-4);
                self.pan = pointer - rect.center() - rel * new_zoom;
                self.zoom = new_zoom;
                self.fit = false;
            }
        }
        if resp.dragged_by(egui::PointerButton::Primary) {
            self.pan += resp.drag_delta();
        }
        if resp.double_clicked() {
            self.pan = egui::Vec2::ZERO;
            if self.fit {
                self.fit = false;
                self.zoom = 1.0;
            } else {
                self.fit = true;
            }
        }
        if resp.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }

        let zoom = self.display_zoom();
        let painter = ui.painter().with_clip_rect(rect);
        painter.rect_filled(rect, 8.0, color::BG_INPUT);
        match self.background {
            PreviewBg::Checker => {
                let mut x = rect.left();
                while x < rect.right() {
                    let mut y = rect.top();
                    while y < rect.bottom() {
                        let w = 32.0f32.min(rect.right() - x);
                        let h = 32.0f32.min(rect.bottom() - y);
                        painter.image(
                            self.checker.id(),
                            egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h)),
                            egui::Rect::from_min_max(
                                egui::pos2(0.0, 0.0),
                                egui::pos2(w / 32.0, h / 32.0),
                            ),
                            egui::Color32::WHITE,
                        );
                        y += 32.0;
                    }
                    x += 32.0;
                }
            }
            PreviewBg::Black => {
                painter.rect_filled(rect, 8.0, egui::Color32::BLACK);
            }
            PreviewBg::White => {
                painter.rect_filled(rect, 8.0, egui::Color32::WHITE);
            }
        }
        let image_rect =
            egui::Rect::from_center_size(rect.center() + self.pan, tex_size * zoom);
        painter.image(
            self.texture.id(),
            image_rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
        painter.rect(
            rect,
            8.0,
            egui::Color32::TRANSPARENT,
            egui::Stroke::new(1.0_f32, color::BORDER),
            egui::epaint::StrokeKind::Inside,
        );
    }
}

pub struct EditorApp {
    lib: Option<LibFile>,
    reference_lib: Option<LibFile>,
    reference_image: Option<RgbaImage>,
    shadow_lib: Option<LibFile>,
    selected: Option<usize>,
    multi_selected: Vec<usize>,
    tab: EditorTab,
    view_mode: ViewMode,
    background: PreviewBg,
    zoom: f32,
    apply_offsets: bool,
    remove_black: bool,
    x_offset: i16,
    y_offset: i16,
    jump_to: usize,
    page: usize,
    page_size: usize,
    thumb_cache: HashMap<usize, egui::TextureHandle>,
    thumb_order: VecDeque<usize>,
    thumb_gen: u64,
    checker_tex: Option<egui::TextureHandle>,
    preview_tex: Option<egui::TextureHandle>,
    preview_key: String,
    status: String,
    status_tone: egui::Color32,
    dialog: DialogState,
    frame_rows: Vec<FrameEditRow>,
    selected_frame_row: Option<usize>,
    anim_active: bool,
    anim_dir: usize,
    anim_frame: usize,
    anim_last: Instant,
    convert_progress: Arc<Mutex<ConvertProgress>>,
    image_preview: Option<ImagePreviewWindow>,
    preview_window_seq: u64,
}

impl Default for EditorApp {
    fn default() -> Self {
        Self {
            lib: None,
            reference_lib: None,
            reference_image: None,
            shadow_lib: None,
            selected: None,
            multi_selected: Vec::new(),
            tab: EditorTab::Images,
            view_mode: ViewMode::Image,
            background: PreviewBg::Checker,
            zoom: 1.0,
            apply_offsets: false,
            remove_black: true,
            x_offset: 0,
            y_offset: 0,
            jump_to: 0,
            page: 0,
            page_size: 96,
            thumb_cache: HashMap::new(),
            thumb_order: VecDeque::new(),
            thumb_gen: 0,
            checker_tex: None,
            preview_tex: None,
            preview_key: String::new(),
            status: "就绪。打开 .Lib 文件，或拖入 WTL/WIL/WZL/MIZ 文件进行转换。".into(),
            status_tone: color::TEXT_MUTED,
            dialog: DialogState::None,
            frame_rows: Vec::new(),
            selected_frame_row: None,
            anim_active: false,
            anim_dir: 0,
            anim_frame: 0,
            anim_last: Instant::now(),
            convert_progress: Arc::new(Mutex::new(ConvertProgress::default())),
            image_preview: None,
            preview_window_seq: 0,
        }
    }
}

impl EditorApp {
    pub fn new(cc: &eframe::CreationContext<'_>, open_file: Option<PathBuf>) -> Self {
        theme::setup(&cc.egui_ctx, "Legend of Mir 资源库编辑器");
        let mut app = Self::default();
        if let Some(path) = open_file {
            app.open_library(path);
        }
        app
    }

    fn set_status(&mut self, msg: impl Into<String>, tone: egui::Color32) {
        self.status = msg.into();
        self.status_tone = tone;
    }

    fn ok(&mut self, msg: impl Into<String>) {
        self.set_status(msg, color::SUCCESS);
    }

    fn err(&mut self, msg: impl Into<String>) {
        self.set_status(msg, color::DANGER);
    }

    fn invalidate(&mut self) {
        self.thumb_cache.clear();
        self.thumb_order.clear();
        self.thumb_gen = self.thumb_gen.wrapping_add(1);
        self.preview_tex = None;
        self.preview_key.clear();
    }

    /// 将指定帧的完整合成图（含遮罩）放入独立预览窗口；主界面预览状态不变。
    fn open_image_preview(&mut self, ctx: &egui::Context, index: usize) {
        let Some(lib) = self.lib.as_mut() else { return };
        let Some(image) = lib.frame_rgba(index, true) else {
            self.err(format!("无法预览第 {index} 帧"));
            return;
        };
        let library_name = lib
            .path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "未命名.Lib".into());
        let library_path = lib.path.display().to_string();
        let serial = self.preview_window_seq;
        self.preview_window_seq = self.preview_window_seq.wrapping_add(1);
        let texture = tool_ui::rgba_to_texture(
            ctx,
            &format!("editor_image_preview_{serial}"),
            &image,
        );
        let checker = make_checker_texture(ctx, &format!("editor_image_preview_checker_{serial}"));
        self.image_preview = Some(ImagePreviewWindow {
            frame_index: index,
            library_name,
            library_path,
            image_size: [image.width() as usize, image.height() as usize],
            texture,
            checker,
            background: self.background,
            zoom: 1.0,
            fit: true,
            pan: egui::Vec2::ZERO,
            fit_zoom: 1.0,
        });
    }

    /// 绘制独立图片预览窗口，并响应窗口关闭请求。
    fn show_image_preview(&mut self, ctx: &egui::Context) {
        let Some(preview) = self.image_preview.as_mut() else {
            return;
        };
        let viewport_id = egui::ViewportId::from_hash_of("library_editor_image_preview");
        let builder = egui::ViewportBuilder::default()
            .with_title(preview.title())
            .with_inner_size([960.0, 720.0])
            .with_min_inner_size([560.0, 440.0]);
        let mut keep_open = true;
        ctx.show_viewport_immediate(viewport_id, builder, |view_ctx, class| {
            if view_ctx.input(|i| i.viewport().close_requested()) {
                keep_open = false;
            }
            match class {
                egui::ViewportClass::Embedded => {
                    let mut embedded_open = true;
                    preview.ui_embedded(view_ctx, &mut embedded_open);
                    if !embedded_open {
                        keep_open = false;
                    }
                }
                _ => preview.ui_native(view_ctx),
            }
        });
        if !keep_open {
            ctx.send_viewport_cmd_to(viewport_id, egui::ViewportCommand::Close);
            self.image_preview = None;
        }
    }

    /// 窗口底部信息条：固定显示当前打开的文件名、完整路径与操作状态。
    fn ui_bottom_status(&self, ui: &mut egui::Ui, status: &str, tone: egui::Color32) {
        let (file_name, file_path) = match &self.lib {
            Some(lib) => (
                lib.path
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "未命名.Lib".into()),
                lib.path.display().to_string(),
            ),
            None => ("未打开文件".to_string(), "—".to_string()),
        };
        egui::Frame::NONE
            .fill(color::BG_PANEL)
            .stroke(egui::Stroke::new(1.0_f32, color::BORDER_SOFT))
            .corner_radius(egui::CornerRadius::same(8))
            .inner_margin(egui::Margin::symmetric(12, 6))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("当前文件")
                            .size(12.0)
                            .color(color::TEXT_MUTED),
                    );
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(&file_name)
                                .size(12.5)
                                .strong()
                                .color(color::CYAN),
                        )
                        .truncate(),
                    )
                    .on_hover_text(&file_name);
                    ui.separator();
                    ui.label(
                        egui::RichText::new("路径")
                            .size(12.0)
                            .color(color::TEXT_MUTED),
                    );
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(&file_path)
                                .monospace()
                                .size(11.5)
                                .color(color::TEXT_MUTED),
                        )
                        .truncate(),
                    )
                    .on_hover_text(&file_path);
                });
                ui.add_space(3.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("●").size(10.0).color(tone));
                    ui.add_space(2.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(status)
                                .size(12.0)
                                .color(color::TEXT_MUTED),
                        )
                        .truncate(),
                    )
                    .on_hover_text(status);
                });
            });
    }

    fn open_library(&mut self, path: PathBuf) {
        match LibFile::open_lib(&path) {
            Ok(lib) => {
                let count = lib.frames.len();
                self.frame_rows = lib
                    .frame_defs
                    .iter()
                    .copied()
                    .map(FrameEditRow::from)
                    .collect();
                self.lib = Some(lib);
                self.selected = if count > 0 { Some(0) } else { None };
                self.multi_selected.clear();
                self.page = 0;
                self.jump_to = 0;
                self.invalidate();
                self.ok(format!("已打开 {}（{count} 帧）", path.display()));
            }
            Err(e) => self.err(format!("打开失败：{e}")),
        }
    }

    fn new_library(&mut self, path: PathBuf) {
        let mut lib = LibFile::new(path.clone());
        match lib.save() {
            Ok(()) => {
                self.lib = Some(lib);
                self.frame_rows.clear();
                self.selected = None;
                self.multi_selected.clear();
                self.page = 0;
                self.invalidate();
                self.ok(format!("已新建空图库：{}", path.display()));
            }
            Err(e) => self.err(format!("新建失败：{e}")),
        }
    }

    fn save_library(&mut self) {
        self.sync_frame_rows_to_lib();
        let Some(lib) = self.lib.as_mut() else { return };
        let path = lib.path.display().to_string();
        if let Err(e) = lib.save() {
            self.err(format!("保存失败：{e}"));
        } else {
            self.ok(format!("已保存：{path}"));
        }
    }

    fn save_as(&mut self, path: PathBuf) {
        self.sync_frame_rows_to_lib();
        let Some(lib) = self.lib.as_mut() else { return };
        if let Err(e) = lib.save_to(&path) {
            self.err(format!("另存为失败：{e}"));
        } else {
            self.ok(format!("已另存为：{}", path.display()));
        }
    }

    fn sync_frame_rows_to_lib(&mut self) {
        if let Some(lib) = self.lib.as_mut() {
            lib.frame_defs = self
                .frame_rows
                .iter()
                .map(|r| super::codec::FrameDef {
                    action: r.action,
                    start: r.start,
                    count: r.count,
                    skip: r.skip,
                    interval: r.interval,
                    effect_start: r.effect_start,
                    effect_count: r.effect_count,
                    effect_skip: r.effect_skip,
                    effect_interval: r.effect_interval,
                    reverse: r.reverse,
                    blend: r.blend,
                })
                .collect();
        }
    }

    fn import_images(&mut self, files: Vec<PathBuf>, insert: bool) {
        let Some(lib) = self.lib.as_mut() else {
            self.err("请先打开或新建一个 .Lib 图库");
            return;
        };
        let mut count = 0usize;
        let mut errors = Vec::new();
        for path in files {
            let rgba = match tool_ui::load_rgba_image(&path) {
                Ok(v) => v,
                Err(e) => {
                    errors.push(e);
                    continue;
                }
            };
            // 读取同目录 Placements/<文件名>.txt 中的 X/Y 偏移
            let (mut x, mut y) = read_placement(&path);
            if x == 0 && y == 0 {
                x = self.x_offset;
                y = self.y_offset;
            }
            let res = if insert {
                let idx = self.selected.unwrap_or(lib.frames.len());
                lib.insert_frame(idx, rgba, x, y, self.remove_black, None)
            } else {
                lib.add_frame(rgba, x, y, self.remove_black, None)
                    .map(|_| ())
            };
            match res {
                Ok(()) => count += 1,
                Err(e) => errors.push(e),
            }
        }
        if count > 0 {
            self.invalidate();
            let total = self.lib.as_ref().map(|l| l.frames.len()).unwrap_or(0);
            self.page = (total.saturating_sub(1)) / self.page_size;
            self.selected = Some(total.saturating_sub(1));
            self.ok(format!(
                "已{} {count} 张图像（当前共 {total} 帧）",
                if insert { "插入" } else { "导入" }
            ));
        }
        if !errors.is_empty() {
            self.dialog = DialogState::Info(format!("部分图像处理失败：\n{}", errors.join("\n")));
        }
    }

    fn export_selected(&mut self) {
        let Some(lib) = self.lib.as_mut() else { return };
        let stem = lib
            .path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "export".into());
        let Some(folder) = tool_ui::pick_folder(&format!("选择导出目录（将创建 {stem} 子目录）"))
        else {
            return;
        };
        let folder = folder.join(stem);
        if std::fs::create_dir_all(folder.join("Placements")).is_err() {
            self.err("无法创建导出目录");
            return;
        }
        let indices = if self.multi_selected.len() > 1 {
            self.multi_selected.clone()
        } else {
            self.selected.map(|i| vec![i]).unwrap_or_default()
        };
        let mut count = 0;
        for i in indices {
            if let Some(img) = lib.export_frame(i) {
                let out = folder.join(format!("{i}.png"));
                if tool_ui::save_rgba_image(&out, &img).is_ok() {
                    let (x, y) = {
                        let f = &lib.frames[i];
                        (f.image.x, f.image.y)
                    };
                    let _ = std::fs::write(
                        folder.join("Placements").join(format!("{i}.txt")),
                        format!("{x}\n{y}\n"),
                    );
                    count += 1;
                }
            }
        }
        self.ok(format!("已导出 {count} 帧到 {}", folder.display()));
    }

    fn start_conversion(&mut self, files: Vec<PathBuf>) {
        if files.is_empty() {
            return;
        }
        // 检查与置位在同一次加锁内完成：转换运行期间禁止再次启动，
        // 否则多个线程会共享 ConvertProgress 并同时写同一批输出 .Lib。
        let busy = {
            let mut p = self.convert_progress.lock().unwrap();
            if p.running {
                true
            } else {
                *p = ConvertProgress {
                    total: files.len(),
                    done: 0,
                    current: String::new(),
                    errors: Vec::new(),
                    running: true,
                };
                false
            }
        };
        if busy {
            self.err("已有格式转换任务在运行，请等待完成");
            return;
        }
        let n = files.len();
        let progress = self.convert_progress.clone();
        std::thread::spawn(move || {
            for path in &files {
                {
                    let mut p = progress.lock().unwrap();
                    p.current = path.display().to_string();
                }
                match LibFile::open_any(path) {
                    Ok(mut lib) => {
                        let out = path.with_extension("Lib");
                        if let Err(e) = lib.save_to(&out) {
                            progress
                                .lock()
                                .unwrap()
                                .errors
                                .push(format!("{}: {e}", path.display()));
                        }
                    }
                    Err(e) => progress
                        .lock()
                        .unwrap()
                        .errors
                        .push(format!("{}: {e}", path.display())),
                }
                progress.lock().unwrap().done += 1;
            }
            progress.lock().unwrap().running = false;
        });
        self.ok(format!("已开始转换 {n} 个资源库"));
    }

    fn poll_conversion(&mut self) {
        let finished = {
            let p = self.convert_progress.lock().unwrap();
            if !p.running {
                Some((p.done, p.errors.clone()))
            } else {
                None
            }
        };
        if let Some((done, errors)) = finished {
            if errors.is_empty() {
                self.ok(format!("转换完成：成功 {done} 个资源库"));
            } else {
                self.err(format!("转换完成 {done} 个，{} 个失败", errors.len()));
                self.dialog = DialogState::Info(errors.join("\n"));
            }
            *self.convert_progress.lock().unwrap() = ConvertProgress::default();
        }
    }

    fn step_frame(&mut self, delta: isize) {
        let Some(lib) = self.lib.as_ref() else { return };
        if lib.frames.is_empty() {
            return;
        }
        let cur = self.selected.unwrap_or(0) as isize;
        let mut next = (cur + delta).rem_euclid(lib.frames.len() as isize) as usize;
        // 跳过 1x1 空白占位帧（与 C# 上一张/下一张一致）
        for _ in 0..lib.frames.len() {
            let f = &lib.frames[next];
            if f.image.width > 1 || f.image.height > 1 {
                break;
            }
            next = (next as isize + delta).rem_euclid(lib.frames.len() as isize) as usize;
        }
        self.selected = Some(next);
        self.page = next / self.page_size;
        self.jump_to = next;
    }

    /// 生成当前选中帧的预览图像（含参考图/参考库/偏移叠加）。
    fn build_preview(&mut self) -> Option<RgbaImage> {
        let idx = self.selected?;
        let show_mask = self.tab == EditorTab::Mask;
        let lib = self.lib.as_mut()?;
        let mut base = if show_mask {
            lib.frames
                .get_mut(idx)?
                .mask
                .as_mut()
                .and_then(|m| super::codec::decode_layer(m, lib.version))
                .cloned()
        } else {
            lib.frame_rgba(idx, true)
        }?;
        let (fx, fy) = (lib.frames[idx].image.x, lib.frames[idx].image.y);
        let mut canvas_w = base.width() as i32;
        let mut canvas_h = base.height() as i32;
        let mut ox = 0i32;
        let mut oy = 0i32;

        let ref_frame = self
            .reference_lib
            .as_mut()
            .and_then(|l| l.frame_rgba(idx, true));
        let ref_pos = self
            .reference_lib
            .as_ref()
            .and_then(|l| l.frames.get(idx))
            .map(|f| (f.image.x, f.image.y));

        if self.apply_offsets {
            if let (Some(ref_img), Some((rx, ry))) = (&ref_frame, ref_pos) {
                ox = -(fx as i32) + rx as i32;
                oy = -(fy as i32) + ry as i32;
                canvas_w = canvas_w.max(ref_img.width() as i32 + ox.abs());
                canvas_h = canvas_h.max(ref_img.height() as i32 + oy.abs());
            }
        } else {
            canvas_w = canvas_w.max(ref_frame.as_ref().map(|i| i.width() as i32).unwrap_or(0));
            canvas_h = canvas_h.max(ref_frame.as_ref().map(|i| i.height() as i32).unwrap_or(0));
        }
        if let Some(ref_img) = &self.reference_image {
            canvas_w = canvas_w.max(ref_img.width() as i32);
            canvas_h = canvas_h.max(ref_img.height() as i32);
        }
        let mut out = RgbaImage::new(canvas_w.max(1) as u32, canvas_h.max(1) as u32);
        if let Some(ref_img) = &self.reference_image {
            image::imageops::overlay(&mut out, ref_img, 0, 0);
        }
        if self.apply_offsets {
            if let Some(ref_img) = &ref_frame {
                let px = ox.max(0);
                let py = oy.max(0);
                image::imageops::overlay(&mut out, ref_img, px as i64, py as i64);
            }
            image::imageops::overlay(&mut out, &base, (-ox).max(0) as i64, (-oy).max(0) as i64);
        } else {
            if let Some(ref_img) = &ref_frame {
                image::imageops::overlay(&mut out, ref_img, 0, 0);
            }
            image::imageops::overlay(&mut out, &base, 0, 0);
        }
        let _ = &mut base;
        Some(out)
    }

    fn ui_toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if theme::primary_button(ui, "新建") {
                if let Some(p) = tool_ui::save_file("新建 .Lib 资源库", "New.Lib", &["Lib"]) {
                    self.new_library(p);
                }
            }
            if theme::ghost_button(ui, "打开") {
                if let Some(p) = tool_ui::pick_file("打开 .Lib 资源库", &["Lib"]) {
                    self.open_library(p);
                }
            }
            if theme::ghost_button(ui, "保存") {
                self.save_library();
            }
            if theme::ghost_button(ui, "另存为") {
                if let Some(p) = tool_ui::save_file("另存为", "Library.Lib", &["Lib"]) {
                    self.save_as(p);
                }
            }
            ui.separator();
            if theme::ghost_button(ui, "添加图像") {
                if let Some(files) = tool_ui::pick_files(
                    "选择要添加的图像",
                    &["png", "bmp", "jpg", "jpeg", "gif", "webp"],
                ) {
                    self.import_images(files, false);
                }
            }
            if theme::ghost_button(ui, "插入图像") {
                if let Some(files) = tool_ui::pick_files(
                    "选择要在当前帧前插入的图像",
                    &["png", "bmp", "jpg", "jpeg", "gif", "webp"],
                ) {
                    self.import_images(files, true);
                }
            }
            if theme::ghost_button(ui, "替换图像")
                && self.selected.is_some() {
                    if let Some(p) = tool_ui::pick_file(
                        "选择替换图像",
                        &["png", "bmp", "jpg", "jpeg", "gif", "webp"],
                    ) {
                        if let Ok(rgba) = tool_ui::load_rgba_image(&p) {
                            if let Some(lib) = self.lib.as_mut() {
                                let idx = self.selected.unwrap();
                                let (x, y) = {
                                    let f = &lib.frames[idx];
                                    (f.image.x, f.image.y)
                                };
                                if let Err(e) =
                                    lib.replace_frame(idx, rgba, x, y, self.remove_black, None)
                                {
                                    self.err(format!("替换失败：{e}"));
                                } else {
                                    self.invalidate();
                                    self.ok(format!("已替换第 {idx} 帧"));
                                }
                            }
                        } else {
                            self.err("无法读取替换图像");
                        }
                    }
                }
            if theme::ghost_button(ui, "删除")
                && self.selected.is_some() {
                    self.dialog = DialogState::Confirm {
                        title: "删除选中项",
                        message: "确定要删除选中的图像帧吗？".into(),
                        action: ConfirmAction::DeleteSelected,
                        danger: true,
                    };
                }
            ui.separator();
            if theme::ghost_button(ui, "批量偏移") {
                self.dialog = DialogState::BulkOffset { dx: 0, dy: 0 };
            }
            if theme::ghost_button(ui, "导出图像") {
                self.export_selected();
            }
            let converting = self.convert_progress.lock().map(|p| p.running).unwrap_or(false);
            ui.add_enabled_ui(!converting, |ui| {
                if theme::ghost_button(ui, "格式转换") {
                    if let Some(files) = tool_ui::pick_files(
                        "选择 WTL / WIL / WZL / MIZ / V1 .Lib 文件",
                        &["wtl", "wil", "wzl", "miz", "Lib"],
                    ) {
                        self.start_conversion(files);
                    }
                }
            });
        });
    }

    fn ui_thumbnails(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let Some(lib) = self.lib.as_ref() else {
            theme::empty_state(
                ui,
                "▦",
                "尚未打开图库",
                "点击「打开」载入 .Lib，或拖入旧格式文件进行转换",
            );
            return;
        };
        let total = lib.frames.len();
        let pages = total.div_ceil(self.page_size).max(1);
        self.page = self.page.min(pages - 1);
        let start = self.page * self.page_size;
        let end = (start + self.page_size).min(total);

        ui.horizontal(|ui| {
            theme::section_title(ui, &format!("帧列表  {total} 帧"));
            let narrow = ui.available_width() < 330.0;
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(if narrow { "▶" } else { "▶ 下一页" }).clicked() {
                    self.page = (self.page + 1) % pages;
                }
                ui.label(format!("第 {}/{} 页", self.page + 1, pages));
                if ui.button(if narrow { "◀" } else { "◀ 上一页" }).clicked() {
                    self.page = (self.page + pages - 1) % pages;
                }
                if !narrow {
                    ui.add(
                        egui::DragValue::new(&mut self.page_size)
                            .range(24..=200)
                            .speed(24),
                    );
                    ui.label("每页");
                }
            });
        });
        ui.add_space(4.0);

        let available = ui.available_width();
        let cell = 90.0f32;
        let cols = ((available - 8.0) / cell).max(1.0) as usize;
        let gen = self.thumb_gen;

        // 分帧预算解码当前页缩略图：优先靠近当前选中帧，避免一次性解压整页造成卡顿。
        let mut missing: Vec<usize> = (start..end)
            .filter(|i| !self.thumb_cache.contains_key(i))
            .collect();
        let focus = self.selected.unwrap_or(start);
        missing.sort_by_key(|i| i.abs_diff(focus));
        let budget = missing.len().min(THUMB_BUDGET_PER_FRAME);
        for i in &missing[..budget] {
            let img = self
                .lib
                .as_mut()
                .and_then(|l| l.preview(*i))
                .unwrap_or_else(|| RgbaImage::new(1, 1));
            let tex = tool_ui::rgba_to_texture(ctx, &format!("thumb_{gen}_{i}"), &img);
            self.thumb_cache.insert(*i, tex);
            self.thumb_order.push_back(*i);
        }
        while self.thumb_cache.len() > MAX_THUMB_CACHE {
            if let Some(old) = self.thumb_order.pop_front() {
                self.thumb_cache.remove(&old);
            } else {
                self.thumb_cache.clear();
                break;
            }
        }
        if self.thumb_order.len() > MAX_THUMB_CACHE * 2 {
            let excess = self.thumb_order.len() - MAX_THUMB_CACHE;
            self.thumb_order.drain(..excess);
        }
        if missing.len() > budget {
            ctx.request_repaint_after(Duration::from_millis(16));
        }

        let mut clicked_frame: Option<usize> = None;
        let mut preview_frame: Option<usize> = None;
        egui::ScrollArea::vertical()
            .id_salt("thumb_grid")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for row in 0..end.div_ceil(cols).saturating_sub(start.div_ceil(cols)) {
                    let row_start = start + row * cols;
                    ui.horizontal(|ui| {
                        for i in row_start..(row_start + cols).min(end) {
                            let selected =
                                self.selected == Some(i) || self.multi_selected.contains(&i);
                            let border_color = if selected {
                                color::CYAN
                            } else {
                                color::BORDER_SOFT
                            };
                            let image = self.thumb_cache.get(&i).map(|tex| {
                                egui::Image::from_texture(tex)
                                    .fit_to_exact_size(egui::vec2(64.0, 64.0))
                            });
                            let btn = egui::Button::opt_image_and_text(image, None)
                                .fill(if selected {
                                    color::ACCENT_DIM
                                } else {
                                    color::BG_CARD
                                })
                                .stroke(egui::Stroke::new(
                                    if selected { 2.0_f32 } else { 1.0_f32 },
                                    border_color,
                                ))
                                .corner_radius(egui::CornerRadius::same(7))
                                .min_size(egui::vec2(80.0, 80.0));
                            let resp = ui.add(btn);
                            if resp.clicked() {
                                clicked_frame = Some(i);
                            }
                            if resp.double_clicked() {
                                preview_frame = Some(i);
                            }
                            resp.on_hover_ui(|ui| {
                                ui.label(format!("帧 #{i}"));
                                ui.label(
                                    egui::RichText::new("双击在独立窗口预览")
                                        .size(11.0)
                                        .color(color::TEXT_MUTED),
                                );
                            });
                        }
                    });
                }
            });

        if let Some(i) = clicked_frame {
            self.selected = Some(i);
            self.jump_to = i;
            self.multi_selected.clear();
        }
        if let Some(i) = preview_frame {
            self.open_image_preview(ctx, i);
        }
    }

    fn ui_preview_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        // 面板高度固定（由上层分配），内容超高时改为在面板内部滚动，避免撑开布局把底部标签区挤出窗口。
        let panel_h = ui.available_height();
        egui::ScrollArea::vertical()
            .id_salt("preview_panel_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
        let top_y = ui.cursor().top();
        theme::section_title(ui, "预览");
        ui.add_space(4.0);
        let (w, h, x, y, mask_info) = self
            .lib
            .as_ref()
            .and_then(|l| {
                let i = self.selected?;
                let f = l.frames.get(i)?;
                let m = f
                    .mask
                    .as_ref()
                    .map(|m| format!("{}×{}", m.width, m.height))
                    .unwrap_or_else(|| "无".into());
                Some((f.image.width, f.image.height, f.image.x, f.image.y, m))
            })
            .unwrap_or((0, 0, 0, 0, "无".into()));

        ui.horizontal(|ui| {
            theme::metric(ui, "尺寸", &format!("{w} × {h}"), color::CYAN);
            theme::metric(ui, "遮罩", &mask_info, color::TEXT);
        });
        ui.add_space(8.0);

        // 背景选择
        ui.horizontal(|ui| {
            ui.label("背景");
            for (bg, name) in [
                (PreviewBg::Checker, "棋盘"),
                (PreviewBg::Black, "黑色"),
                (PreviewBg::White, "白色"),
            ] {
                let selected = self.background == bg;
                if ui
                    .selectable_label(selected, name)
                    .on_hover_text("切换预览画布背景")
                    .clicked()
                {
                    self.background = bg;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(format!("缩放 {:.0}%", self.zoom * 100.0));
            });
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("缩放");
            ui.add(
                egui::Slider::new(&mut self.zoom, 0.25..=8.0)
                    .logarithmic(true)
                    .show_value(false),
            );
        });
        ui.add_space(6.0);
        let top_h = ui.cursor().top() - top_y;
        // 画布随面板高度伸缩：默认窗口下尽量大，窗口变矮或界面放大时保底 140 并让面板滚动。
        let canvas_h = (panel_h - top_h - 236.0).clamp(140.0, 340.0);

        // 仅当预览内容的参数变化时才重新解码/上传纹理，避免鼠标悬停等重绘反复解压帧。
        let key = format!(
            "preview_{}_{}_{}_{}_{}_{}",
            self.thumb_gen,
            self.selected.unwrap_or(usize::MAX),
            self.tab as u8,
            self.view_mode as u8,
            self.apply_offsets,
            self.reference_lib.is_some() || self.reference_image.is_some()
        );
        if self.preview_key != key {
            self.preview_tex = None;
            if let Some(img) = self.build_preview() {
                self.preview_tex = Some(tool_ui::rgba_to_texture(ctx, &key, &img));
            }
            self.preview_key = key;
        }

        if self.checker_tex.is_none() {
            let mut tile = RgbaImage::new(32, 32);
            for y in 0..32 {
                for x in 0..32 {
                    let even = ((x / 8) + (y / 8)) % 2 == 0;
                    let px = if even {
                        image::Rgba([28, 38, 60, 255])
                    } else {
                        image::Rgba([38, 50, 76, 255])
                    };
                    tile.put_pixel(x, y, px);
                }
            }
            self.checker_tex = Some(tool_ui::rgba_to_texture(ctx, "editor_checker_tile", &tile));
        }

        let avail_w = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(avail_w.max(1.0), canvas_h),
            egui::Sense::hover(),
        );
        // 关键：绘制裁剪到画布矩形内，放大后的预览图不会溢出覆盖其它控件。
        let painter = ui.painter().with_clip_rect(rect);
        painter.rect_filled(rect, 8.0, color::BG_INPUT);
        painter.rect(
            rect,
            8.0,
            egui::Color32::TRANSPARENT,
            egui::Stroke::new(1.0_f32, color::BORDER),
            egui::epaint::StrokeKind::Inside,
        );
        match self.background {
            PreviewBg::Checker => {
                if let Some(tex) = &self.checker_tex {
                    let mut x = rect.left();
                    while x < rect.right() {
                        let mut y = rect.top();
                        while y < rect.bottom() {
                            let w = 32.0f32.min(rect.right() - x);
                            let h = 32.0f32.min(rect.bottom() - y);
                            painter.image(
                                tex.id(),
                                egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h)),
                                egui::Rect::from_min_max(
                                    egui::pos2(0.0, 0.0),
                                    egui::pos2(w / 32.0, h / 32.0),
                                ),
                                egui::Color32::WHITE,
                            );
                            y += 32.0;
                        }
                        x += 32.0;
                    }
                }
            }
            PreviewBg::Black => {
                painter.rect_filled(rect, 8.0, egui::Color32::BLACK);
            }
            PreviewBg::White => {
                painter.rect_filled(rect, 8.0, egui::Color32::WHITE);
            }
        }
        if let Some(tex) = &self.preview_tex {
            let size = tex.size_vec2() * self.zoom;
            let img_rect = egui::Rect::from_center_size(rect.center(), size);
            painter.image(
                tex.id(),
                img_rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        } else {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "无图像",
                egui::FontId::proportional(14.0),
                color::TEXT_DIM,
            );
        }

        ui.add_space(8.0);
        theme::sub_card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("X 偏移");
                let mut x = x;
                let prev = x;
                if ui.add(egui::DragValue::new(&mut x).speed(1)).changed() {
                    if let Some(lib) = self.lib.as_mut() {
                        if let Some(i) = self.selected {
                            lib.set_offset(i, x, y);
                        }
                    }
                }
                let _ = prev;
                ui.label("Y 偏移");
                let mut y = y;
                if ui.add(egui::DragValue::new(&mut y).speed(1)).changed() {
                    if let Some(lib) = self.lib.as_mut() {
                        if let Some(i) = self.selected {
                            lib.set_offset(i, x, y);
                        }
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.apply_offsets, "应用偏移");
                ui.checkbox(&mut self.remove_black, "导入时移除黑色");
            });
            ui.horizontal(|ui| {
                if ui.button("◀ 上一帧").clicked() {
                    self.step_frame(-1);
                }
                ui.add(egui::DragValue::new(&mut self.jump_to).prefix("#").speed(1));
                if ui.button("跳转").clicked() {
                    if let Some(lib) = self.lib.as_ref() {
                        self.jump_to = self.jump_to.min(lib.frames.len().saturating_sub(1));
                        self.selected = Some(self.jump_to);
                        self.page = self.jump_to / self.page_size;
                    }
                }
                if ui.button("下一帧 ▶").clicked() {
                    self.step_frame(1);
                }
            });
        });
        ui.add_space(6.0);
        theme::sub_card(ui, |ui| {
            ui.label(egui::RichText::new("参考 / 工具").strong().size(12.0));
            ui.horizontal_wrapped(|ui| {
                if ui.button("打开参考库").clicked() {
                    if let Some(p) = tool_ui::pick_file("打开参考 .Lib", &["Lib"]) {
                        match LibFile::open_lib(&p) {
                            Ok(l) => {
                                self.reference_lib = Some(l);
                                self.invalidate();
                                self.ok("已加载参考图库");
                            }
                            Err(e) => self.err(format!("参考库加载失败：{e}")),
                        }
                    }
                }
                if ui.button("打开参考图").clicked() {
                    if let Some(p) =
                        tool_ui::pick_file("打开参考图片", &["png", "bmp", "jpg", "jpeg"])
                    {
                        match tool_ui::load_rgba_image(&p) {
                            Ok(img) => {
                                self.reference_image = Some(img);
                                self.invalidate();
                                self.ok("已加载参考图片");
                            }
                            Err(e) => self.err(e),
                        }
                    }
                }
                if ui.button("导入阴影").clicked() {
                    self.dialog = DialogState::Confirm {
                        title: "导入阴影",
                        message:
                            "选择阴影 .Lib 库，将同索引的阴影图层合并到当前图库的所有帧。是否继续？"
                                .into(),
                        action: ConfirmAction::ImportShadows,
                        danger: false,
                    };
                }
                if ui.button("清除参考").clicked() {
                    self.reference_lib = None;
                    self.reference_image = None;
                    self.invalidate();
                }
            });
            ui.horizontal_wrapped(|ui| {
                if ui.button("移除空白项").clicked() {
                    self.dialog = DialogState::Confirm {
                        title: "移除空白项",
                        message: "确定要移除所有空白图像吗？".into(),
                        action: ConfirmAction::RemoveBlanks(false),
                        danger: true,
                    };
                }
                if ui.button("安全移除空白").clicked() {
                    self.dialog = DialogState::Confirm {
                        title: "安全移除空白项",
                        message: "仅移除空白且 X/Y 偏移均为 0 的帧，是否继续？".into(),
                        action: ConfirmAction::RemoveBlanks(true),
                        danger: true,
                    };
                }
                if ui.button("统计空白项").clicked() {
                    if let Some(lib) = self.lib.as_ref() {
                        let n = lib.count_blanks();
                        self.dialog = DialogState::Info(format!("空白帧数量：{n}"));
                    }
                }
            });
        });
            });
    }

    fn ui_frames_tab(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if theme::ghost_button(ui, "默认怪物帧") {
                self.frame_rows = default_monster_frames()
                    .into_iter()
                    .map(FrameEditRow::from)
                    .collect();
                self.ok("已填充默认怪物帧");
            }
            if theme::ghost_button(ui, "默认 NPC 帧") {
                self.frame_rows = default_npc_frames()
                    .into_iter()
                    .map(FrameEditRow::from)
                    .collect();
                self.ok("已填充默认 NPC 帧");
            }
            if theme::ghost_button(ui, "添加动作") {
                self.frame_rows.push(FrameEditRow {
                    action: ACTION_STANDING,
                    start: 0,
                    count: 0,
                    skip: 0,
                    interval: 0,
                    effect_start: 0,
                    effect_count: 0,
                    effect_skip: 0,
                    effect_interval: 0,
                    reverse: false,
                    blend: false,
                });
            }
            if let Some(i) = self.selected_frame_row {
                if theme::ghost_button(ui, "删除所选动作") {
                    self.frame_rows.remove(i);
                    self.selected_frame_row = None;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.anim_active {
                    if theme::ghost_button(ui, "■ 停止动画") {
                        self.anim_active = false;
                    }
                } else if theme::primary_button(ui, "▶ 播放动画") {
                    self.anim_active = true;
                    self.anim_frame = 0;
                    self.anim_last = Instant::now();
                }
            });
        });
        ui.add_space(6.0);

        // 动画预览
        if self.anim_active {
            if let Some(row_idx) = self.selected_frame_row {
                if let Some(row) = self.frame_rows.get(row_idx).cloned() {
                    let interval = (row.interval.max(30) as f64) / 1000.0;
                    if self.anim_last.elapsed().as_secs_f64() >= interval {
                        self.anim_last = Instant::now();
                        let dirs = 8usize;
                        let offset = (row.count + row.skip).max(1);
                        let frame_idx =
                            row.start + (offset * self.anim_dir as i32) + self.anim_frame as i32;
                        if frame_idx >= 0 {
                            self.selected = Some(frame_idx as usize);
                            self.page = (frame_idx as usize) / self.page_size;
                        }
                        self.anim_frame += 1;
                        if self.anim_frame >= row.count.max(1) as usize {
                            self.anim_frame = 0;
                            self.anim_dir = (self.anim_dir + 1) % dirs;
                        }
                    }
                    ui.label(format!(
                        "正在播放：{} | 方向 {}/8 | 帧 {}/{}",
                        action_name(row.action),
                        self.anim_dir + 1,
                        self.anim_frame + 1,
                        row.count.max(1)
                    ));
                }
            } else {
                ui.label("请先选中一行动作以播放动画");
            }
        }

        use egui_extras::{Column, TableBuilder};
        TableBuilder::new(ui)
            .id_salt("frame_table")
            .striped(true)
                    .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                    .column(Column::initial(150.0).at_least(120.0))
                    .columns(Column::initial(64.0).at_least(48.0), 8)
                    .columns(Column::initial(48.0).at_least(40.0), 2)
                    .column(Column::remainder())
                    .resizable(true)
                    .header(24.0, |mut header| {
                        for title in [
                            "动作",
                            "起始",
                            "数量",
                            "跳过",
                            "间隔",
                            "效果起始",
                            "效果数量",
                            "效果跳过",
                            "效果间隔",
                            "反转",
                            "混合",
                            "操作",
                        ] {
                            header.col(|ui| {
                                ui.label(egui::RichText::new(title).size(11.5).strong());
                            });
                        }
                    })
                    .body(|mut body| {
                        for idx in 0..self.frame_rows.len() {
                            let mut remove = false;
                            let mut row = self.frame_rows[idx].clone();
                            body.row(26.0, |mut row_ui| {
                                row_ui.col(|ui| {
                                    let name = action_name(row.action);
                                    egui::ComboBox::from_id_salt(format!("action_{idx}"))
                                        .selected_text(name)
                                        .width(138.0)
                                        .show_ui(ui, |ui| {
                                            for (a, n) in super::codec::MIR_ACTION_NAMES {
                                                ui.selectable_value(&mut row.action, *a, *n);
                                            }
                                        });
                                });
                                macro_rules! num {
                                    ($field:ident) => {
                                        row_ui.col(|ui| {
                                            ui.add(
                                                egui::DragValue::new(&mut row.$field)
                                                    .speed(1)
                                                    .range(-100000..=1000000),
                                            );
                                        });
                                    };
                                }
                                num!(start);
                                num!(count);
                                num!(skip);
                                num!(interval);
                                num!(effect_start);
                                num!(effect_count);
                                num!(effect_skip);
                                num!(effect_interval);
                                row_ui.col(|ui| {
                                    ui.checkbox(&mut row.reverse, "");
                                });
                                row_ui.col(|ui| {
                                    ui.checkbox(&mut row.blend, "");
                                });
                                row_ui.col(|ui| {
                                    if ui.small_button("✕").clicked() {
                                        remove = true;
                                    }
                                });
                            });
                            if row.action != self.frame_rows[idx].action
                                && self.frame_rows.iter().any(|r| r.action == row.action)
                            {
                                self.err(format!(
                                    "动作 {} 已存在，不能重复",
                                    action_name(row.action)
                                ));
                            } else {
                                self.frame_rows[idx] = row;
                            }
                            if remove {
                                self.frame_rows.remove(idx);
                                break;
                            }
                        }
                    });
        // 点击行以选中（通过鼠标位置近似）
        if ui.input(|i| i.pointer.primary_clicked()) {
            if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                if ui.available_rect_before_wrap().contains(pos) {
                    let rel = (pos.y - ui.available_rect_before_wrap().top() - 24.0) / 26.0;
                    if rel >= 0.0 {
                        let r = rel as usize;
                        if r < self.frame_rows.len() {
                            self.selected_frame_row = Some(r);
                            self.anim_frame = 0;
                        }
                    }
                }
            }
        }
    }

    fn handle_confirm(&mut self, action: ConfirmAction) {
        match action {
            ConfirmAction::DeleteSelected => {
                let indices = if self.multi_selected.len() > 1 {
                    let mut v = self.multi_selected.clone();
                    v.sort_unstable_by(|a, b| b.cmp(a));
                    v
                } else {
                    self.selected.into_iter().collect()
                };
                let remaining = if let Some(lib) = self.lib.as_mut() {
                    for i in indices {
                        lib.remove_frame(i);
                    }
                    lib.frames.len()
                } else {
                    return;
                };
                self.invalidate();
                self.selected = None;
                self.multi_selected.clear();
                self.ok(format!("已删除选中帧，剩余 {remaining} 帧"));
            }
            ConfirmAction::RemoveBlanks(safe) => {
                let n = if let Some(lib) = self.lib.as_mut() {
                    lib.remove_blanks(safe)
                } else {
                    return;
                };
                self.invalidate();
                self.ok(format!("已移除 {n} 个空白帧"));
            }
            ConfirmAction::ImportShadows => {
                if self.lib.is_none() {
                    return;
                }
                let Some(path) = tool_ui::pick_file("选择阴影 .Lib", &["Lib"]) else {
                    return;
                };
                let Ok(shadow) = LibFile::open_lib(&path) else {
                    self.err("无法打开阴影库");
                    return;
                };
                let mut shadow = shadow;
                let mut count = 0usize;
                let remove_black = self.remove_black;
                if let Some(lib) = self.lib.as_mut() {
                    let len = lib.frames.len().min(shadow.frames.len());
                    for i in 0..len {
                        let Some(main_img) = lib.frame_rgba(i, false) else {
                            continue;
                        };
                        let Some(shadow_img) = shadow.frame_rgba(i, false) else {
                            continue;
                        };
                        let (mx, my) = (lib.frames[i].image.x, lib.frames[i].image.y);
                        let (sx, sy) = (shadow.frames[i].image.x, shadow.frames[i].image.y);
                        let dx = -mx as i32 + sx as i32;
                        let dy = -my as i32 + sy as i32;
                        let w = (main_img.width() as i32).max(shadow_img.width() as i32 + dx.abs());
                        let h =
                            (main_img.height() as i32).max(shadow_img.height() as i32 + dy.abs());
                        let mut merged = RgbaImage::new(w.max(1) as u32, h.max(1) as u32);
                        image::imageops::overlay(
                            &mut merged,
                            &main_img,
                            (if dx < 0 { -dx } else { 0 }) as i64,
                            (if dy < 0 { -dy } else { 0 }) as i64,
                        );
                        image::imageops::overlay(
                            &mut merged,
                            &shadow_img,
                            (if dx > 0 { dx } else { 0 }) as i64,
                            (if dy > 0 { dy } else { 0 }) as i64,
                        );
                        if lib
                            .replace_frame(i, merged, mx, my, remove_black, None)
                            .is_ok()
                        {
                            count += 1;
                        }
                    }
                }
                self.shadow_lib = Some(shadow);
                self.invalidate();
                self.ok(format!("已合并 {count} 帧阴影"));
            }
            ConfirmAction::ClearLibrary => {
                if let Some(lib) = self.lib.as_mut() {
                    lib.frames.clear();
                    self.invalidate();
                    self.selected = None;
                    self.ok("已清空当前图库");
                }
            }
        }
    }

    fn ui_dialogs(&mut self, ctx: &egui::Context) {
        match std::mem::replace(&mut self.dialog, DialogState::None) {
            DialogState::None => {}
            DialogState::Info(msg) => {
                if theme::info_modal(ctx, "editor_info", "提示", &msg) {
                    // closed
                }
            }
            DialogState::BulkOffset { mut dx, mut dy } => {
                let mut submit = false;
                let mut cancel = false;
                egui::Modal::new(egui::Id::new("bulk_offset")).show(ctx, |ui| {
                    ui.set_width(300.0);
                    ui.label(egui::RichText::new("批量偏移选中帧").size(16.0).strong());
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label("ΔX");
                        ui.add(egui::DragValue::new(&mut dx).speed(1));
                        ui.label("ΔY");
                        ui.add(egui::DragValue::new(&mut dy).speed(1));
                    });
                    ui.add_space(14.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if theme::primary_button(ui, "应用") {
                            submit = true;
                        }
                        if theme::ghost_button(ui, "取消") {
                            cancel = true;
                        }
                    });
                });
                if submit {
                    if let Some(lib) = self.lib.as_mut() {
                        let indices = if self.multi_selected.len() > 1 {
                            self.multi_selected.clone()
                        } else {
                            self.selected.into_iter().collect()
                        };
                        let n = indices.len();
                        for i in indices {
                            lib.shift_offset(i, dx as i16, dy as i16);
                        }
                        self.ok(format!("已对 {n} 帧应用偏移 ({dx}, {dy})"));
                    }
                } else if !cancel {
                    self.dialog = DialogState::BulkOffset { dx, dy };
                }
            }
            DialogState::Confirm {
                title,
                message,
                action,
                danger,
            } => match theme::confirm_modal(ctx, "editor_confirm", title, &message, danger) {
                Some(true) => self.handle_confirm(action),
                Some(false) => {}
                None => {
                    self.dialog = DialogState::Confirm {
                        title,
                        message,
                        action,
                        danger,
                    };
                }
            },
        }
    }
}

impl eframe::App for EditorApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_conversion();
        let converting = self.convert_progress.lock().unwrap().running;
        if converting {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        if self.anim_active {
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
        }

        // 键盘方向键切帧
        if self.tab != EditorTab::Frames {
            let left = ctx.input(|i| i.key_pressed(egui::Key::ArrowLeft));
            let right = ctx.input(|i| i.key_pressed(egui::Key::ArrowRight));
            if left {
                self.step_frame(-1);
            }
            if right {
                self.step_frame(1);
            }
        }

        let status = if converting {
            let p = self.convert_progress.lock().unwrap();
            format!("正在转换 {}/{}：{}", p.done, p.total, p.current)
        } else {
            self.status.clone()
        };
        let status_tone = self.status_tone;

        // 状态条固定在窗口底部，避免最大化时内容挤出可视区域。
        egui::TopBottomPanel::bottom("editor_status")
            .frame(theme::bottom_bar_frame())
            .show(ctx, |ui| {
                self.ui_bottom_status(ui, &status, status_tone);
            });

        // 底部标签区固定为可拖动高度的面板：无论窗口多小或界面缩放多大，标签与内容始终可见。
        egui::TopBottomPanel::bottom("editor_tabs")
            .resizable(true)
            .default_height(128.0)
            .min_height(96.0)
            .max_height(340.0)
            .frame(
                egui::Frame::NONE
                    .fill(color::BG_DEEP)
                    .inner_margin(egui::Margin::symmetric(0, 6)),
            )
            .show(ctx, |ui| {
                theme::card(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("editor_tabs_scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                for (tab, name) in [
                                    (EditorTab::Images, "图像"),
                                    (EditorTab::Mask, "遮罩"),
                                    (EditorTab::Frames, "动作帧"),
                                ] {
                                    if ui.selectable_label(self.tab == tab, name).clicked() {
                                        self.tab = tab;
                                        if tab != EditorTab::Frames {
                                            self.anim_active = false;
                                        }
                                    }
                                }
                            });
                            theme::separator(ui);
                            match self.tab {
                                EditorTab::Frames => self.ui_frames_tab(ui),
                                _ => {
                                    ui.label(
                                        egui::RichText::new(
                                            "使用上方「图像 / 遮罩」切换预览层；「动作帧」可编辑并预览 v3 内嵌动画帧表。",
                                        )
                                        .size(12.0)
                                        .color(color::TEXT_MUTED),
                                    );
                                }
                            }
                        });
                });
            });

        egui::CentralPanel::default().frame(theme::canvas_frame()).show(ctx, |ui| {
            ui.vertical(|ui| {
                let badge = if converting {
                    "转换中…".into()
                } else if let Some(lib) = &self.lib {
                    format!("{} 帧 · v{}", lib.frames.len(), lib.version)
                } else {
                    "未打开图库".into()
                };
                theme::app_header(
                    ui,
                    "◈",
                    "Legend of Mir 资源库编辑器",
                    "",
                    &badge,
                );
                theme::card(ui, |ui| self.ui_toolbar(ui));
                ui.add_space(8.0);

                // 中间区域精确占用剩余高度；左右两栏内容各自在固定高度内滚动，绝不撑高布局挤出其它控件。
                let full_w = ui.available_width();
                let middle_h = ui.available_height().max(140.0);
                let layout = egui::Layout::top_down(egui::Align::LEFT);
                ui.allocate_ui_with_layout(egui::vec2(full_w, middle_h), layout, |ui| {
                    let total_w = ui.available_width();
                    let gap = 8.0;
                    let usable = (total_w - gap).max(0.0);
                    let left_w = (usable * 0.62).max(360.0).min((usable - 300.0).max(0.0));
                    let right_w = (usable - left_w).max(240.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        ui.allocate_ui_with_layout(
                            egui::vec2(left_w, middle_h),
                            layout,
                            |ui| theme::card(ui, |ui| self.ui_thumbnails(ui, ctx)),
                        );
                        ui.allocate_ui_with_layout(
                            egui::vec2(right_w, middle_h),
                            layout,
                            |ui| theme::card(ui, |ui| self.ui_preview_panel(ui, ctx)),
                        );
                    });
                });
            });
        });
        self.show_image_preview(ctx);
        self.ui_dialogs(ctx);
    }
}

fn make_checker_texture(ctx: &egui::Context, name: &str) -> egui::TextureHandle {
    let mut tile = RgbaImage::new(32, 32);
    for y in 0..32 {
        for x in 0..32 {
            let even = ((x / 8) + (y / 8)) % 2 == 0;
            let px = if even {
                image::Rgba([28, 38, 60, 255])
            } else {
                image::Rgba([38, 50, 76, 255])
            };
            tile.put_pixel(x, y, px);
        }
    }
    tool_ui::rgba_to_texture(ctx, name, &tile)
}

fn read_placement(image_path: &PathBuf) -> (i16, i16) {
    let Some(parent) = image_path.parent() else {
        return (0, 0);
    };
    let stem = image_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let path = parent.join("Placements").join(format!("{stem}.txt"));
    let Ok(text) = std::fs::read_to_string(path) else {
        return (0, 0);
    };
    let mut lines = text.lines();
    let x = lines
        .next()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0);
    let y = lines
        .next()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0);
    (x, y)
}
