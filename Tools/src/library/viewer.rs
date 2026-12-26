//! `LibraryViewer` 的 Rust 重写（现代化 eframe/egui 窗体）。
//!
//! 批量读取目录下的编号 .Lib 文件，按目录规则抽取代表性帧预览并可一键导出。

use super::codec::LibFile;
use crate::theme::{self, color};
use crate::ui as tool_ui;
use eframe::egui;
use image::RgbaImage;
use std::collections::HashMap;
use std::path::PathBuf;

struct ViewerEntry {
    name: String,
    path: PathBuf,
    count: usize,
    frame_index: usize,
    preview: Option<RgbaImage>,
}

pub struct ViewerApp {
    folder: Option<PathBuf>,
    entries: Vec<ViewerEntry>,
    /// 仅缓存当前选中资源库的代表帧原图，避免大目录常驻大量 RGBA 图像。
    full_preview: Option<(usize, usize, RgbaImage)>,
    selected: Option<usize>,
    manual_prefix: bool,
    prefix: String,
    show_front_side: bool,
    white_bg: bool,
    center: bool,
    frame_override: Option<usize>,
    thumb_textures: HashMap<usize, egui::TextureHandle>,
    preview_texture: Option<(String, egui::TextureHandle)>,
    status: String,
    status_tone: egui::Color32,
    info: Option<String>,
}

impl Default for ViewerApp {
    fn default() -> Self {
        Self {
            folder: None,
            entries: Vec::new(),
            full_preview: None,
            selected: None,
            manual_prefix: false,
            prefix: "00".into(),
            show_front_side: false,
            white_bg: false,
            center: true,
            frame_override: None,
            thumb_textures: HashMap::new(),
            preview_texture: None,
            status: "点击「选择文件夹」载入编号 .Lib 资源库目录。".into(),
            status_tone: color::TEXT_MUTED,
            info: None,
        }
    }
}

impl ViewerApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        Self::new_with_folder(cc, None)
    }

    /// 支持启动时直接载入指定目录（可选）。
    pub fn new_with_folder(cc: &eframe::CreationContext<'_>, folder: Option<PathBuf>) -> Self {
        theme::setup(&cc.egui_ctx, "Legend of Mir 资源库查看器 · Rust");
        let mut app = Self::default();
        if let Some(folder) = folder {
            if folder.is_dir() {
                app.load_folder(folder);
            }
        }
        app
    }

    fn set_status(&mut self, msg: impl Into<String>, tone: egui::Color32) {
        self.status = msg.into();
        self.status_tone = tone;
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.full_preview = None;
        self.selected = None;
        self.thumb_textures.clear();
        self.preview_texture = None;
        self.frame_override = None;
    }

    /// 按需从磁盘读取指定条目的指定帧原图。
    fn load_full_image(&self, idx: usize, frame: usize) -> Option<RgbaImage> {
        let entry = self.entries.get(idx)?;
        let mut lib = LibFile::open_lib(&entry.path).ok()?;
        let frame = frame.min(lib.frames.len().saturating_sub(1));
        lib.frame_rgba(frame, true)
    }

    /// 按 C# `PreviewListView_RetrieveVirtualItem` 的目录规则选取代表帧索引。
    fn chosen_frame(dir_name: &str, item_index: usize, front_side: bool, count: usize) -> usize {
        let mut idx = if front_side { 16 } else { 0 };
        match dir_name {
            "Monster" => {
                if item_index == 79 {
                    idx = if front_side { 49 } else { 9 };
                }
            }
            "Pet" => {
                if item_index == 1 || item_index == 3 || item_index == 5 {
                    idx = if front_side { 16 } else { 0 };
                } else {
                    idx = if front_side { 24 } else { 0 };
                }
            }
            _ => {}
        }
        if count == 0 {
            0
        } else {
            idx.min(count - 1)
        }
    }

    fn load_folder(&mut self, folder: PathBuf) {
        self.clear();
        self.folder = Some(folder.clone());
        let dir_name = folder
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut files: Vec<PathBuf> = std::fs::read_dir(&folder)
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .map(|e| e.path())
                    .filter(|p| {
                        p.extension()
                            .and_then(|s| s.to_str())
                            .map(|s| s.eq_ignore_ascii_case("lib"))
                            .unwrap_or(false)
                    })
                    .collect()
            })
            .unwrap_or_default();
        files.sort_by(|a, b| {
            natural_cmp(
                &a.file_stem().unwrap_or_default().to_string_lossy(),
                &b.file_stem().unwrap_or_default().to_string_lossy(),
            )
        });
        if files.is_empty() {
            self.set_status("目录中没有找到 .Lib 文件", color::WARNING);
            return;
        }

        let prefix = if self.manual_prefix {
            self.prefix.clone()
        } else {
            files[0]
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "00".into())
        };
        // 模仿 C# 的 i.ToString(Prefix)：数字按前缀宽度补零
        let count = files.len();
        let mut loaded = 0usize;
        let mut errors = Vec::new();
        for i in 0..count {
            let name = format_number(i, &prefix);
            let path = folder.join(format!("{name}.lib"));
            if !path.exists() {
                continue;
            }
            match LibFile::open_lib(&path) {
                Ok(mut lib) => {
                    let frame_count = lib.frames.len();
                    let idx = Self::chosen_frame(&dir_name, i, self.show_front_side, frame_count);
                    let preview = lib
                        .frame_rgba(idx, true)
                        .map(|img| tool_ui::resize_nearest(&img, 64, 64));
                    self.entries.push(ViewerEntry {
                        name: format!("{name}.lib"),
                        path,
                        count: frame_count,
                        frame_index: idx,
                        preview,
                    });
                    loaded += 1;
                }
                Err(e) => errors.push(format!("{}: {e}", path.display())),
            }
        }
        self.selected = if self.entries.is_empty() {
            None
        } else {
            Some(0)
        };
        if loaded > 0 {
            self.set_status(
                format!("已载入 {loaded} 个资源库（目录：{dir_name}，前缀：{prefix}）"),
                color::SUCCESS,
            );
        } else {
            self.set_status("未找到图像，请检查前缀设置", color::WARNING);
        }
        if !errors.is_empty() {
            self.info = Some(format!("部分文件读取失败：\n{}", errors.join("\n")));
        }
    }

    fn export_all(&mut self) {
        if self.entries.is_empty() {
            return;
        }
        let Some(folder) = tool_ui::pick_folder("选择导出目录") else {
            return;
        };
        let out_dir = folder.join("Exported");
        if std::fs::create_dir_all(&out_dir).is_err() {
            self.set_status("无法创建导出目录", color::DANGER);
            return;
        }
        let mut count = 0usize;
        for i in 0..self.entries.len() {
            let name = self.entries[i]
                .name
                .replace(".lib", ".png")
                .replace(".Lib", ".png");
            let img = if self
                .full_preview
                .as_ref()
                .map(|(ei, _, _)| *ei == i)
                .unwrap_or(false)
            {
                self.full_preview
                    .as_ref()
                    .and_then(|(_, _, img)| Some(img.clone()))
            } else {
                let frame = self.entries[i].frame_index;
                self.load_full_image(i, frame)
            };
            if let Some(img) = img {
                if tool_ui::save_rgba_image(&out_dir.join(name), &img).is_ok() {
                    count += 1;
                }
            }
        }
        self.set_status(
            format!("已导出 {count} 张图像到 {}", out_dir.display()),
            color::SUCCESS,
        );
    }

    fn ui_settings(&mut self, ui: &mut egui::Ui) {
        theme::section_title(ui, "加载设置");
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if theme::primary_button(ui, "选择文件夹") {
                if let Some(folder) = tool_ui::pick_folder("选择资源库文件夹") {
                    self.load_folder(folder);
                }
            }
            ui.checkbox(&mut self.show_front_side, "正面视图")
                .on_hover_text("优先选取正面帧（索引 16 / 24 / 49）");
            ui.checkbox(&mut self.manual_prefix, "手动前缀");
            if self.manual_prefix {
                ui.add(egui::TextEdit::singleline(&mut self.prefix).desired_width(70.0));
            }
            if theme::ghost_button(ui, "重新加载") {
                if let Some(folder) = self.folder.clone() {
                    self.load_folder(folder);
                }
            }
            if theme::ghost_button(ui, "导出图像") {
                self.export_all();
            }
        });
    }

    fn ui_grid(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        theme::section_title(ui, &format!("资源库文件（{} 个）", self.entries.len()));
        ui.add_space(4.0);
        if self.entries.is_empty() {
            theme::empty_state(
                ui,
                "▤",
                "尚未加载目录",
                "选择包含编号 .Lib 文件的文件夹，例如 Monster / NPC / AArmour",
            );
            return;
        }
        let cols = ((ui.available_width() - 8.0) / 96.0).max(1.0) as usize;
        let total_rows = self.entries.len().div_ceil(cols);
        // 只构建可视行，目录有数百个资源库时也能保持流畅滚动。
        egui::ScrollArea::vertical()
            .id_salt("viewer_grid")
            .auto_shrink([false, false])
            .show_rows(ui, 86.0, total_rows, |ui, row_range| {
                for row in row_range {
                    ui.horizontal(|ui| {
                        for i in (row * cols)..(row * cols + cols).min(self.entries.len()) {
                            let selected = self.selected == Some(i);
                            let tex = self.thumb_textures.entry(i).or_insert_with(|| {
                                let img = self.entries[i]
                                    .preview
                                    .clone()
                                    .unwrap_or_else(|| RgbaImage::new(1, 1));
                                tool_ui::rgba_to_texture(ctx, &format!("viewer_thumb_{i}"), &img)
                            });
                            let btn = egui::Button::image(
                                egui::Image::from_texture(&*tex)
                                    .fit_to_exact_size(egui::vec2(64.0, 64.0)),
                            )
                            .fill(if selected {
                                color::ACCENT_DIM
                            } else {
                                color::BG_CARD
                            })
                            .stroke(egui::Stroke::new(
                                if selected { 2.0_f32 } else { 1.0_f32 },
                                if selected {
                                    color::CYAN
                                } else {
                                    color::BORDER_SOFT
                                },
                            ))
                            .corner_radius(egui::CornerRadius::same(7))
                            .min_size(egui::vec2(82.0, 86.0));
                            let resp = ui.add(btn);
                            if resp.clicked() {
                                self.selected = Some(i);
                                self.frame_override = None;
                            }
                            let entry = &self.entries[i];
                            resp.on_hover_ui(|ui| {
                                ui.label(format!(
                                    "{} · {} 帧 · 代表帧 #{}",
                                    entry.name, entry.count, entry.frame_index
                                ));
                            });
                        }
                    });
                }
            });
    }

    fn ui_preview(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let panel_h = ui.available_height();
        egui::ScrollArea::vertical()
            .id_salt("viewer_preview_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
        let top_y = ui.cursor().top();
        theme::section_title(ui, "预览");
        ui.add_space(4.0);
        let Some(idx) = self.selected else {
            theme::empty_state(ui, "◇", "未选择资源库", "点击左侧缩略图查看大图");
            return;
        };

        // 仅当选中项或帧索引变化时按需从磁盘读取原图，避免每帧重开文件。
        let desired_frame = self.frame_override;
        let need_load = match (&self.full_preview, desired_frame) {
            (Some((ei, fi, _)), Some(want)) => *ei != idx || *fi != want,
            (Some((ei, _, _)), None) => *ei != idx,
            (None, _) => true,
        };
        if need_load {
            let frame = desired_frame.unwrap_or(self.entries[idx].frame_index);
            if let Some(img) = self.load_full_image(idx, frame) {
                let thumb = tool_ui::resize_nearest(&img, 64, 64);
                let entry = &mut self.entries[idx];
                entry.preview = Some(thumb);
                entry.frame_index = frame;
                self.thumb_textures.remove(&idx);
                self.full_preview = Some((idx, frame, img));
            }
        }
        let frame_index = self.entries[idx].frame_index;
        let count = self.entries[idx].count;
        let name = self.entries[idx].name.clone();
        self.frame_override = Some(frame_index);

        theme::metric(ui, "资源库", &name, color::CYAN);
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let (w, h) = self
                .full_preview
                .as_ref()
                .filter(|(ei, _, _)| *ei == idx)
                .map(|(_, _, i)| (i.width(), i.height()))
                .unwrap_or((0, 0));
            theme::metric(ui, "尺寸", &format!("{w} × {h}"), color::TEXT);
            theme::metric(ui, "帧数", &count.to_string(), color::TEXT);
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.white_bg, "白色背景");
            ui.checkbox(&mut self.center, "居中");
        });
        ui.horizontal(|ui| {
            ui.label("帧索引");
            let mut frame = frame_index;
            if ui
                .add(egui::Slider::new(&mut frame, 0..=count.saturating_sub(1).max(0)).step_by(1.0))
                .changed()
            {
                self.frame_override = Some(frame);
            }
        });

        let top_h = ui.cursor().top() - top_y;
        let canvas_h = (panel_h - top_h).clamp(120.0, 420.0);
        let avail_w = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(avail_w.max(1.0), canvas_h),
            egui::Sense::hover(),
        );
        let painter = ui.painter().with_clip_rect(rect);
        painter.rect_filled(
            rect,
            8.0,
            if self.white_bg {
                egui::Color32::WHITE
            } else {
                color::BG_INPUT
            },
        );
        painter.rect(
            rect,
            8.0,
            egui::Color32::TRANSPARENT,
            egui::Stroke::new(1.0_f32, color::BORDER),
            egui::epaint::StrokeKind::Inside,
        );
        let key = format!(
            "viewer_{}_{}_{}",
            idx,
            frame_index,
            self.full_preview
                .as_ref()
                .filter(|(ei, _, _)| *ei == idx)
                .map(|(_, _, i)| i.width())
                .unwrap_or(0)
        );
        if self
            .full_preview
            .as_ref()
            .map(|(ei, _, _)| *ei == idx)
            .unwrap_or(false)
        {
            if self.preview_texture.as_ref().map(|(k, _)| k) != Some(&key) {
                let img = &self.full_preview.as_ref().unwrap().2;
                let tex = tool_ui::rgba_to_texture(ctx, &key, img);
                self.preview_texture = Some((key.clone(), tex));
            }
            if let Some((_, tex)) = &self.preview_texture {
                // 等比缩放并限制在画布内，避免窄窗口下图像被拉伸变形或溢出画布。
                let img_size = tex.size_vec2();
                let scale = (rect.width() / img_size.x.max(1.0))
                    .min(rect.height() / img_size.y.max(1.0))
                    .min(1.0);
                let size = img_size * scale;
                let img_rect = if self.center {
                    egui::Rect::from_center_size(rect.center(), size)
                } else {
                    egui::Rect::from_min_size(rect.min, size)
                };
                painter.image(
                    tex.id(),
                    img_rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            }
        }
            });
    }
}

impl eframe::App for ViewerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let status = self.status.clone();
        let status_tone = self.status_tone;
        egui::TopBottomPanel::bottom("viewer_status")
            .frame(theme::bottom_bar_frame())
            .show(ctx, |ui| {
                theme::status_bar(ui, &status, status_tone);
            });

        egui::CentralPanel::default()
            .frame(theme::canvas_frame())
            .show(ctx, |ui| {
                ui.vertical(|ui| {
                    theme::app_header(
                        ui,
                        "◉",
                        "Legend of Mir 资源库查看器",
                        "LibraryViewer · Rust 重写版",
                        &format!("{} 个资源库", self.entries.len()),
                    );
                    theme::card(ui, |ui| self.ui_settings(ui));
                    ui.add_space(8.0);
                    let h = ui.available_height().max(140.0);
                    let full_w = ui.available_width();
                    let total_w = full_w;
                    let gap = 8.0;
                    let usable = (total_w - gap).max(0.0);
                    let left_w = (usable * 0.62).max(360.0).min((usable - 300.0).max(0.0));
                    let right_w = (usable - left_w).max(240.0);
                    let layout = egui::Layout::top_down(egui::Align::LEFT);
                    ui.allocate_ui_with_layout(egui::vec2(full_w, h), layout, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            ui.allocate_ui_with_layout(egui::vec2(left_w, h), layout, |ui| {
                                theme::card(ui, |ui| self.ui_grid(ui, ctx))
                            });
                            ui.allocate_ui_with_layout(egui::vec2(right_w, h), layout, |ui| {
                                theme::card(ui, |ui| self.ui_preview(ui, ctx))
                            });
                        });
                    });
                });
            });
        if self.info.is_some() {
            let msg = self.info.take().unwrap();
            theme::info_modal(ctx, "viewer_info", "加载提示", &msg);
        }
    }
}

fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let na: Option<u64> = a.parse().ok();
    let nb: Option<u64> = b.parse().ok();
    match (na, nb) {
        (Some(x), Some(y)) => x.cmp(&y),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => a.to_lowercase().cmp(&b.to_lowercase()),
    }
}

/// C# `i.ToString(Prefix)` 的简化实现：数字按前缀长度补零。
fn format_number(i: usize, prefix: &str) -> String {
    let digits = prefix.chars().filter(|c| c.is_ascii_digit()).count().max(2);
    let numeric = format!("{i:0width$}", width = digits);
    if prefix.chars().all(|c| c.is_ascii_digit()) || prefix.is_empty() {
        numeric
    } else {
        // 例如 "abc00" -> "abc01"
        let head: String = prefix.chars().take_while(|c| !c.is_ascii_digit()).collect();
        format!("{head}{numeric}")
    }
}
