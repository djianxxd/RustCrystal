//! 三个工具共用的现代化 egui 主题与组件。
//!
//! 视觉风格：深蓝夜色底 + 玻璃质感卡片 + 靛蓝/青色强调色，圆角、留白与语义色统一。

use egui::{Color32, CornerRadius, Frame, Shadow, Stroke, Vec2};

pub mod color {
    use super::Color32;

    pub const BG_DEEP: Color32 = Color32::from_rgb(10, 15, 29);
    pub const BG_PANEL: Color32 = Color32::from_rgb(16, 24, 43);
    pub const BG_CARD: Color32 = Color32::from_rgb(23, 33, 57);
    pub const BG_ELEVATED: Color32 = Color32::from_rgb(31, 44, 74);
    pub const BG_INPUT: Color32 = Color32::from_rgb(13, 20, 36);
    pub const BORDER: Color32 = Color32::from_rgb(43, 60, 96);
    pub const BORDER_SOFT: Color32 = Color32::from_rgb(33, 47, 77);

    pub const ACCENT: Color32 = Color32::from_rgb(79, 140, 255);
    pub const ACCENT_HOVER: Color32 = Color32::from_rgb(104, 160, 255);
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

/// 安装中文字体并应用统一主题；在所有工具启动时调用一次。
pub fn setup(ctx: &egui::Context, _title: &str) {
    rustcrystal_common::ui::install_chinese_font(ctx);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    style.spacing.button_padding = Vec2::new(12.0, 7.0);
    style.spacing.window_margin = 16.0.into();
    style.spacing.indent = 18.0;
    style
        .text_styles
        .insert(egui::TextStyle::Heading, egui::FontId::proportional(19.0));
    style
        .text_styles
        .insert(egui::TextStyle::Body, egui::FontId::proportional(13.5));
    style
        .text_styles
        .insert(egui::TextStyle::Button, egui::FontId::proportional(13.0));
    style
        .text_styles
        .insert(egui::TextStyle::Small, egui::FontId::proportional(11.5));
    style
        .text_styles
        .insert(egui::TextStyle::Monospace, egui::FontId::monospace(12.0));
    ctx.set_style(style);

    let mut visuals = egui::Visuals::dark();
    visuals.dark_mode = true;
    visuals.override_text_color = Some(color::TEXT);
    visuals.faint_bg_color = color::BG_CARD;
    visuals.extreme_bg_color = color::BG_INPUT;
    visuals.code_bg_color = color::BG_INPUT;
    visuals.warn_fg_color = color::WARNING;
    visuals.error_fg_color = color::DANGER;
    visuals.window_corner_radius = CornerRadius::same(12);
    visuals.window_fill = color::BG_DEEP;
    visuals.panel_fill = color::BG_DEEP;
    visuals.window_stroke = Stroke::new(1.0_f32, color::BORDER);
    visuals.window_shadow = Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_black_alpha(110),
    };
    visuals.menu_corner_radius = CornerRadius::same(10);
    visuals.popup_shadow = Shadow {
        offset: [0, 6],
        blur: 16,
        spread: 0,
        color: Color32::from_black_alpha(90),
    };
    visuals.button_frame = true;
    visuals.collapsing_header_frame = true;
    visuals.slider_trailing_fill = true;
    visuals.widgets.inactive = widget(color::BG_ELEVATED, color::TEXT, color::BORDER, 7);
    visuals.widgets.hovered = widget(color::ACCENT_DIM, color::TEXT, color::ACCENT, 7);
    visuals.widgets.active = widget(color::ACCENT, Color32::WHITE, color::ACCENT_HOVER, 7);
    visuals.widgets.open = widget(color::ACCENT_DIM, color::TEXT, color::ACCENT, 7);
    visuals.widgets.noninteractive =
        widget(color::BG_CARD, color::TEXT_MUTED, color::BORDER_SOFT, 7);
    visuals.selection.bg_fill = color::ACCENT_DIM;
    visuals.selection.stroke = Stroke::new(1.0_f32, color::ACCENT);
    ctx.set_visuals(visuals);
}

fn widget(
    bg: Color32,
    fg: Color32,
    border: Color32,
    corner_radius: u8,
) -> egui::style::WidgetVisuals {
    egui::style::WidgetVisuals {
        bg_fill: bg,
        weak_bg_fill: bg,
        bg_stroke: Stroke::new(1.0_f32, border),
        corner_radius: CornerRadius::same(corner_radius),
        fg_stroke: Stroke::new(1.2_f32, fg),
        expansion: 1.0,
    }
}

/// 中央画布背景。
pub fn canvas_frame() -> Frame {
    Frame::NONE.fill(color::BG_DEEP).inner_margin(0)
}

/// 固定在窗口底部的状态栏容器。
pub fn bottom_bar_frame() -> Frame {
    Frame::NONE
        .fill(color::BG_DEEP)
        .inner_margin(egui::Margin::symmetric(8, 4))
}

/// 圆角卡片容器（始终撑满可用宽度，避免窄窗口/高缩放下卡片被内容宽度撑出裁剪）。
pub fn card(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    Frame::NONE
        .fill(color::BG_PANEL)
        .stroke(Stroke::new(1.0_f32, color::BORDER_SOFT))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add_contents(ui);
        });
}

/// 次级卡片（用于工具栏 / 信息区）。
pub fn sub_card(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    Frame::NONE
        .fill(color::BG_CARD)
        .stroke(Stroke::new(1.0_f32, color::BORDER_SOFT))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add_contents(ui);
        });
}

/// 顶部品牌栏：强调竖条 + 图标 + 标题 + 副标题 + 右侧徽标。
pub fn app_header(ui: &mut egui::Ui, icon: &str, title: &str, subtitle: &str, badge: &str) {
    Frame::NONE
        .fill(color::BG_PANEL)
        .stroke(Stroke::new(1.0_f32, color::BORDER_SOFT))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::new(3.0, 26.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, 2.0, color::ACCENT);
                ui.add_space(8.0);

                ui.label(egui::RichText::new(icon).size(20.0).color(color::CYAN));
                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new(title)
                            .size(16.0)
                            .strong()
                            .color(color::TEXT),
                    );
                    if !subtitle.is_empty() {
                        ui.label(
                            egui::RichText::new(subtitle)
                                .size(11.0)
                                .color(color::TEXT_MUTED),
                        );
                    }
                });
                if !badge.is_empty() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        pill(ui, badge, color::ACCENT_DIM, color::CYAN);
                    });
                }
            });
        });
    ui.add_space(8.0);
}

/// 区块标题（带左侧小色块）。
pub fn section_title(ui: &mut egui::Ui, title: &str) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(3.0, 13.0), egui::Sense::hover());
        ui.painter().rect_filled(rect, 1.5, color::CYAN);
        ui.add_space(3.0);
        ui.label(egui::RichText::new(title).size(13.0).strong());
    });
}

/// 主操作按钮（填充强调色）。
pub fn primary_button(ui: &mut egui::Ui, label: &str) -> bool {
    let btn = egui::Button::new(egui::RichText::new(label).strong().color(Color32::WHITE))
        .fill(color::ACCENT)
        .stroke(Stroke::new(1.0_f32, color::ACCENT_HOVER))
        .corner_radius(CornerRadius::same(7))
        .min_size(Vec2::new(0.0, 30.0));
    ui.add(btn).clicked()
}

/// 次要按钮（暗色描边）。
pub fn ghost_button(ui: &mut egui::Ui, label: &str) -> bool {
    let btn = egui::Button::new(egui::RichText::new(label).color(color::TEXT))
        .fill(color::BG_ELEVATED)
        .stroke(Stroke::new(1.0_f32, color::BORDER))
        .corner_radius(CornerRadius::same(7))
        .min_size(Vec2::new(0.0, 30.0));
    ui.add(btn).clicked()
}

/// 危险按钮。
pub fn danger_button(ui: &mut egui::Ui, label: &str) -> bool {
    let btn = egui::Button::new(egui::RichText::new(label).strong().color(Color32::WHITE))
        .fill(Color32::from_rgb(153, 45, 55))
        .stroke(Stroke::new(1.0_f32, color::DANGER))
        .corner_radius(CornerRadius::same(7))
        .min_size(Vec2::new(0.0, 30.0));
    ui.add(btn).clicked()
}

/// 小徽标。
pub fn pill(ui: &mut egui::Ui, text: &str, bg: Color32, fg: Color32) {
    Frame::NONE
        .fill(bg)
        .corner_radius(CornerRadius::same(99))
        .inner_margin(egui::Margin::symmetric(9, 3))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).size(11.5).strong().color(fg));
        });
}

/// 指标卡（大数字 + 说明）。
pub fn metric(ui: &mut egui::Ui, label: &str, value: &str, tone: Color32) {
    Frame::NONE
        .fill(color::BG_CARD)
        .stroke(Stroke::new(1.0_f32, color::BORDER_SOFT))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.label(
                    egui::RichText::new(label)
                        .size(11.0)
                        .color(color::TEXT_MUTED),
                );
                ui.label(egui::RichText::new(value).size(16.0).strong().color(tone));
            });
        });
}

/// 底部状态条。
pub fn status_bar(ui: &mut egui::Ui, message: &str, tone: Color32) {
    Frame::NONE
        .fill(color::BG_PANEL)
        .stroke(Stroke::new(1.0_f32, color::BORDER_SOFT))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(12, 6))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("●").size(10.0).color(tone));
                ui.add_space(2.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(message)
                            .size(12.0)
                            .color(color::TEXT_MUTED),
                    )
                    .truncate(),
                )
                .on_hover_text(message);
            });
        });
}

/// 空状态提示。
pub fn empty_state(ui: &mut egui::Ui, icon: &str, title: &str, hint: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space(36.0);
        ui.label(egui::RichText::new(icon).size(40.0).color(color::TEXT_DIM));
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(title)
                .size(15.0)
                .strong()
                .color(color::TEXT_MUTED),
        );
        ui.label(egui::RichText::new(hint).size(12.0).color(color::TEXT_DIM));
    });
}

/// 区块之间的分隔线。
pub fn separator(ui: &mut egui::Ui) {
    ui.add_space(4.0);
    ui.separator();
    ui.add_space(4.0);
}

/// 模态确认框（在帧末调用）。
pub fn confirm_modal(
    ctx: &egui::Context,
    id: &'static str,
    title: &str,
    message: &str,
    danger: bool,
) -> Option<bool> {
    let mut result = None;
    egui::Modal::new(egui::Id::new(id)).show(ctx, |ui| {
        ui.set_width(380.0);
        ui.vertical(|ui| {
            ui.label(egui::RichText::new(title).size(17.0).strong());
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(message)
                    .size(13.0)
                    .color(color::TEXT_MUTED),
            );
            ui.add_space(16.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if danger {
                    if danger_button(ui, "确定") {
                        result = Some(true);
                    }
                    if ghost_button(ui, "取消") {
                        result = Some(false);
                    }
                } else if primary_button(ui, "确定") {
                    result = Some(true);
                } else if ghost_button(ui, "取消") {
                    result = Some(false);
                }
            });
        });
    });
    result
}

/// 信息提示模态框。
pub fn info_modal(ctx: &egui::Context, id: &'static str, title: &str, message: &str) -> bool {
    let mut closed = false;
    egui::Modal::new(egui::Id::new(id)).show(ctx, |ui| {
        ui.set_width(400.0);
        ui.vertical(|ui| {
            ui.label(egui::RichText::new(title).size(17.0).strong());
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(message)
                    .size(13.0)
                    .color(color::TEXT_MUTED),
            );
            ui.add_space(16.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if primary_button(ui, "确定") {
                    closed = true;
                }
            });
        });
    });
    closed
}

/// 行内通知条（成功/警告/错误）。
pub fn notice(ui: &mut egui::Ui, text: &str, tone: Color32) {
    Frame::NONE
        .fill(tone.gamma_multiply(0.14))
        .stroke(Stroke::new(1.0_f32, tone.gamma_multiply(0.55)))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(egui::Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).size(12.5).color(tone));
        });
}
