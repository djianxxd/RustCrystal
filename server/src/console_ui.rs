//! 服务端控制台 / 设置窗体的 egui 绘制。
//!
//! 视觉对齐 `Crystal/Server.MirForms/UiTheme.cs`：浅色底、白色面板、蓝色强调、
//! 顶部菜单 + 紧凑工具栏 + 底部状态栏 + 分页主区域。

use crate::settings_ui::{ServerSettingsForm, SettingsTab};
use crate::state::{GuildView, OnlinePlayerView};
use eframe::egui::{
    self, Align, Button, Color32, ComboBox, FontId, Frame, Label, Layout, Margin, RichText,
    ScrollArea, Stroke, TextEdit, TextStyle, Ui,
};

pub const BACKGROUND: Color32 = Color32::from_rgb(244, 246, 249);
pub const SURFACE: Color32 = Color32::WHITE;
pub const SURFACE_ALT: Color32 = Color32::from_rgb(248, 250, 253);
pub const ACCENT: Color32 = Color32::from_rgb(45, 108, 223);
pub const ACCENT_DARK: Color32 = Color32::from_rgb(32, 82, 176);
pub const TEXT: Color32 = Color32::from_rgb(33, 37, 41);
pub const MUTED: Color32 = Color32::from_rgb(108, 117, 125);
pub const BORDER: Color32 = Color32::from_rgb(214, 221, 230);
pub const SUCCESS: Color32 = Color32::from_rgb(32, 145, 92);
pub const WARNING: Color32 = Color32::from_rgb(166, 106, 0);
pub const DANGER: Color32 = Color32::from_rgb(199, 48, 48);

pub fn install_console_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::light();
    visuals.override_text_color = Some(TEXT);
    visuals.panel_fill = BACKGROUND;
    visuals.window_fill = SURFACE;
    visuals.extreme_bg_color = SURFACE;
    visuals.faint_bg_color = SURFACE_ALT;
    visuals.code_bg_color = SURFACE_ALT;
    visuals.hyperlink_color = ACCENT;
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.window_corner_radius = egui::CornerRadius::same(6);
    visuals.menu_corner_radius = egui::CornerRadius::same(4);
    visuals.window_shadow = egui::epaint::Shadow {
        offset: [0, 3],
        blur: 12,
        spread: 0,
        color: Color32::from_black_alpha(36),
    };
    visuals.popup_shadow = visuals.window_shadow;

    visuals.widgets.noninteractive.bg_fill = SURFACE;
    visuals.widgets.noninteractive.weak_bg_fill = SURFACE;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT);

    visuals.widgets.inactive.bg_fill = SURFACE;
    visuals.widgets.inactive.weak_bg_fill = SURFACE;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT);

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(235, 242, 255);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(235, 242, 255);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.5_f32, ACCENT_DARK);

    visuals.widgets.active.bg_fill = ACCENT;
    visuals.widgets.active.weak_bg_fill = ACCENT;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT_DARK);
    visuals.widgets.active.fg_stroke = Stroke::new(1.5_f32, Color32::WHITE);

    visuals.widgets.open = visuals.widgets.hovered;
    visuals.selection.bg_fill = ACCENT;
    visuals.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);
    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(11.0, 5.0);
    style.spacing.interact_size = egui::vec2(40.0, 26.0);
    style.spacing.indent = 16.0;
    style.spacing.scroll = egui::style::ScrollStyle::solid();
    style.text_styles.insert(TextStyle::Body, FontId::proportional(14.0));
    style.text_styles.insert(TextStyle::Button, FontId::proportional(14.0));
    style.text_styles.insert(TextStyle::Heading, FontId::proportional(18.0));
    style.text_styles.insert(TextStyle::Monospace, FontId::monospace(13.0));
    style.text_styles.insert(TextStyle::Small, FontId::proportional(12.5));
    ctx.set_style(style);
}

/// 顶部横向分页栏：选中页为蓝底白字，未选中为白底细边框。
pub fn tab_bar(ui: &mut Ui, labels: &[&str], selected: &mut usize, widths: &[f32]) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (index, label) in labels.iter().enumerate() {
            let active = *selected == index;
            let button = Button::new(
                RichText::new(*label)
                    .color(if active { Color32::WHITE } else { TEXT })
                    .strong(),
            )
            .fill(if active { ACCENT } else { SURFACE })
            .stroke(Stroke::new(1.0_f32, if active { ACCENT } else { BORDER }))
            .corner_radius(egui::CornerRadius::same(3));
            let width = widths.get(index).copied().unwrap_or(110.0);
            if ui.add_sized([width, 30.0], button).clicked() {
                *selected = index;
            }
        }
    });
}

pub fn primary_button(text: &str) -> Button<'static> {
    Button::new(RichText::new(text.to_owned()).color(Color32::WHITE).strong())
        .fill(ACCENT)
        .stroke(Stroke::new(1.0_f32, ACCENT))
}

pub fn card<R>(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::NONE
        .fill(SURFACE)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .corner_radius(egui::CornerRadius::same(4))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui)
        })
        .inner
}

fn group_box<R>(
    ui: &mut Ui,
    title: &str,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> R {
    Frame::NONE
        .fill(SURFACE)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .corner_radius(egui::CornerRadius::same(4))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).color(ACCENT_DARK).strong().size(14.0));
            ui.add_space(2.0);
            add_contents(ui)
        })
        .inner
}

fn muted(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).color(MUTED).size(12.5));
}

fn form_text(
    ui: &mut Ui,
    label: &str,
    label_width: f32,
    value: &mut String,
    width: f32,
) -> egui::Response {
    let mut response = None;
    ui.horizontal(|ui| {
        ui.add_sized([label_width, 24.0], Label::new(label));
        response = Some(ui.add(TextEdit::singleline(value).desired_width(width)));
    });
    response.expect("text row always renders a response")
}

fn form_password(
    ui: &mut Ui,
    label: &str,
    label_width: f32,
    value: &mut String,
    width: f32,
) -> egui::Response {
    let mut response = None;
    ui.horizontal(|ui| {
        ui.add_sized([label_width, 24.0], Label::new(label));
        response = Some(
            ui.add(TextEdit::singleline(value).password(true).desired_width(width)),
        );
    });
    response.expect("password row always renders a response")
}

fn suffix_row(
    ui: &mut Ui,
    label: &str,
    label_width: f32,
    value: &mut String,
    width: f32,
    suffix: &str,
) {
    ui.horizontal(|ui| {
        ui.add_sized([label_width, 24.0], Label::new(label));
        ui.add(TextEdit::singleline(value).desired_width(width));
        ui.label(suffix);
    });
}

/// 设置分页内容。
pub fn settings_content(ui: &mut Ui, form: &mut ServerSettingsForm) {
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            match form.active_tab {
                SettingsTab::Version => settings_version(ui, form),
                SettingsTab::Network => settings_network(ui, form),
                SettingsTab::Permission => settings_permission(ui, form),
                SettingsTab::Rates => settings_rates(ui, form),
                SettingsTab::Features => settings_features(ui, form),
            }
            ui.add_space(10.0);
        });
}

fn settings_version(ui: &mut Ui, form: &mut ServerSettingsForm) {
    let label_width = 120.0;
    group_box(ui, "数据库", |ui| {
        ui.horizontal(|ui| {
            ui.add_sized([label_width, 24.0], Label::new("类型："));
            ComboBox::from_id_salt("settings_db_provider")
                .selected_text(if form.database_provider == 1 { "Mysql" } else { "Sqlite" })
                .width(170.0)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut form.database_provider, 0, "Sqlite");
                    ui.selectable_value(&mut form.database_provider, 1, "Mysql");
                });
        });
        form_text(ui, "路径：", label_width, &mut form.sqlite_folder, 330.0);
        muted(ui, "SQLite 目录（GameData.db 所在目录，也可直接填 .db 完整路径）");
        ui.add_space(4.0);
        let mysql_enabled = form.database_provider == 1;
        ui.add_enabled_ui(mysql_enabled, |ui| {
            form_text(ui, "地址：", label_width, &mut form.mysql_host, 190.0);
            ui.horizontal(|ui| {
                ui.add_sized([label_width, 24.0], Label::new("端口："));
                ui.add(TextEdit::singleline(&mut form.mysql_port).desired_width(70.0));
            });
            form_text(ui, "用户名：", label_width, &mut form.mysql_user, 190.0);
            form_password(ui, "密码：", label_width, &mut form.mysql_password, 190.0);
            form_text(ui, "数据库名称：", label_width, &mut form.mysql_database, 190.0);
        });
        muted(ui, "Rust 服务端当前从 Envir/GameData.db 读取数据；MySQL 参数按原版 Setup.ini 保存。");
    });
    ui.add_space(10.0);
    group_box(ui, "版本信息", |ui| {
        egui::Grid::new("settings_version_info")
            .num_columns(2)
            .spacing([24.0, 6.0])
            .show(ui, |ui| {
                ui.label("服务器");
                ui.label(format!("RustCrystal 服务端 {}", env!("CARGO_PKG_VERSION")));
                ui.end_row();
                ui.label("配置文件");
                ui.label(form.path.display().to_string());
                ui.end_row();
                ui.label("数据库");
                ui.label(if form.database_provider == 1 {
                    "MySQL（仅保存配置）"
                } else {
                    "SQLite · Envir/GameData.db"
                });
                ui.end_row();
            });
    });
    ui.add_space(10.0);
    group_box(ui, "客户端版本", |ui| {
        form_text(ui, "版本路径：", label_width, &mut form.version_path, 330.0);
        ui.checkbox(&mut form.check_version, "检查客户端版本");
        muted(ui, "版本路径对应 Setup.ini [General] VersionPath，多个文件用逗号分隔。");
    });
}

fn settings_network(ui: &mut Ui, form: &mut ServerSettingsForm) {
    let label_width = 150.0;
    group_box(ui, "服务器连接", |ui| {
        form_text(ui, "IP 地址：", label_width, &mut form.ip_address, 190.0);
        ui.horizontal(|ui| {
            ui.add_sized([label_width, 24.0], Label::new("端口："));
            ui.add(TextEdit::singleline(&mut form.port).desired_width(80.0));
        });
        muted(ui, "修改后保存到 Setup.ini；服务运行中需停止并重新启动才会切换监听地址。");
    });
    ui.add_space(10.0);
    group_box(ui, "连接设置", |ui| {
        ui.horizontal(|ui| {
            ui.add_sized([label_width, 24.0], Label::new("超时："));
            ui.add(TextEdit::singleline(&mut form.timeout).desired_width(80.0));
            ui.label("毫秒");
        });
        ui.horizontal(|ui| {
            ui.add_sized([label_width, 24.0], Label::new("最大用户数："));
            ui.add(TextEdit::singleline(&mut form.max_user).desired_width(80.0));
        });
        ui.horizontal(|ui| {
            ui.add_sized([label_width, 24.0], Label::new("每个 IP 的最大连接数："));
            ui.add(TextEdit::singleline(&mut form.max_ip).desired_width(80.0));
        });
        ui.horizontal(|ui| {
            ui.add_sized([label_width, 24.0], Label::new("每 5 秒最大包数："));
            ui.add(TextEdit::singleline(&mut form.max_packet).desired_width(80.0));
        });
        ui.horizontal(|ui| {
            ui.add_sized([label_width, 24.0], Label::new("重登延迟："));
            ui.add(TextEdit::singleline(&mut form.relog_delay).desired_width(80.0));
            ui.label("秒");
        });
    });
    ui.add_space(10.0);
    group_box(ui, "数据库设置", |ui| {
        ui.horizontal(|ui| {
            ui.add_sized([label_width, 24.0], Label::new("保存延迟："));
            ui.add(TextEdit::singleline(&mut form.save_delay).desired_width(80.0));
            ui.label("分钟");
        });
        ui.checkbox(&mut form.auto_backup_data, "自动备份数据与配置");
        ui.horizontal(|ui| {
            ui.add_sized([label_width, 24.0], Label::new("保留份数："));
            ui.add(TextEdit::singleline(&mut form.backup_keep_count).desired_width(80.0));
        });
    });
    ui.add_space(10.0);
    group_box(ui, "HTTP 服务（访问控制）", |ui| {
        ui.checkbox(&mut form.start_http_service, "启用登录器 HTTP 服务");
        form_text(ui, "监听地址：", label_width, &mut form.http_ip_address, 300.0);
        form_text(
            ui,
            "HTTP 可信 IP 地址：",
            label_width,
            &mut form.http_trusted_ip_address,
            230.0,
        );
        form_text(ui, "新闻地址：", label_width, &mut form.news_url, 300.0);
        muted(ui, "HTTP 地址以 http:// 或 https:// 开头并以 / 结尾；可信 IP 多个用逗号分隔。");
        muted(ui, "Rust 服务端当前不启动登录器 HTTP 监听，本页参数按原版格式保存。");
    });
}

fn settings_permission(ui: &mut Ui, form: &mut ServerSettingsForm) {
    let label_width = 150.0;
    group_box(ui, "登录界面", |ui| {
        ui.columns(2, |cols| {
            cols[0].checkbox(&mut form.allow_new_account, "账号注册");
            cols[1].checkbox(&mut form.allow_change_password, "密码修改");
            cols[0].checkbox(&mut form.allow_login, "账号登录");
        });
        muted(ui, "「账号注册」即时控制新账号注册；关闭后登录框注册返回失败。");
    });
    ui.add_space(10.0);
    group_box(ui, "角色选择界面", |ui| {
        ui.columns(2, |cols| {
            cols[0].checkbox(&mut form.allow_start_game, "世界访问权限");
            cols[1].checkbox(&mut form.allow_new_character, "角色创建");
            cols[0].checkbox(&mut form.allow_delete_character, "角色删除");
            cols[1].checkbox(&mut form.allow_create_assassin, "刺客职业");
            cols[0].checkbox(&mut form.allow_create_archer, "弓箭手职业");
        });
    });
    ui.add_space(10.0);
    group_box(ui, "游戏世界", |ui| {
        ui.columns(2, |cols| {
            cols[0].checkbox(&mut form.safe_zone_healing, "安全区自动恢复");
            cols[1].checkbox(&mut form.safe_zone_border, "安全区边界");
            cols[0].checkbox(&mut form.allow_observe, "观察模式");
            cols[1].checkbox(&mut form.require_storage_password, "仓库密码");
            cols[0].checkbox(&mut form.auto_loot_to_bag, "怪物掉落自动入包");
            cols[1].checkbox(&mut form.acc_quit_game, "战斗中不可退出");
            cols[0].checkbox(&mut form.game_shop_items_to_bag, "商城购买发送到背包");
            cols[1].checkbox(&mut form.right_click_hero_bag, "右键人物/英雄背包切换物品");
            cols[0].checkbox(&mut form.enable_assist, "启用辅助（挂机）");
            cols[1].checkbox(&mut form.game_master_effect, "游戏管理员特效");
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add_sized([label_width, 24.0], Label::new("允许的最大分辨率："));
            ui.add(TextEdit::singleline(&mut form.max_resolution).desired_width(90.0));
        });
        ui.horizontal(|ui| {
            ui.add_sized([label_width, 24.0], Label::new("滚动消息频率："));
            ui.add(TextEdit::singleline(&mut form.line_message_timer).desired_width(90.0));
            ui.label("分钟");
        });
    });
}

fn settings_rates(ui: &mut Ui, form: &mut ServerSettingsForm) {
    let label_width = 130.0;
    group_box(ui, "全局设置", |ui| {
        suffix_row(ui, "经验倍率：", label_width, &mut form.exp_rate, 90.0, "×");
        suffix_row(ui, "掉落倍率：", label_width, &mut form.drop_rate, 90.0, "×");
        suffix_row(ui, "刷怪倍率：", label_width, &mut form.spawn_multiplier, 90.0, "×");
        muted(ui, "刷怪倍率保存后即时应用（四舍五入，至少为 1）；其余倍率按原版格式保存，重载数据后使用。");
    });
    ui.add_space(10.0);
    group_box(ui, "休息经验", |ui| {
        suffix_row(ui, "周期：", label_width, &mut form.rested_period, 90.0, "分钟");
        suffix_row(ui, "增益持续时间：", label_width, &mut form.rested_buff_length, 90.0, "分钟");
        suffix_row(ui, "经验加成：", label_width, &mut form.rested_exp_bonus, 90.0, "%");
        suffix_row(ui, "最大加成：", label_width, &mut form.rested_max_bonus, 90.0, "%");
    });
}

fn settings_features(ui: &mut Ui, form: &mut ServerSettingsForm) {
    let label_width = 145.0;
    group_box(ui, "启动与调试", |ui| {
        ui.checkbox(&mut form.auto_start_server, "加载数据后自动启动服务器（[Server] AutoStartServer）");
        ui.checkbox(&mut form.debug_mode, "记录调试日志（[General] DebugMode）");
        muted(ui, "自动启动只在控制台首次加载数据时生效；调试日志显示在「调试日志」页。");
    });
    ui.add_space(10.0);
    group_box(ui, "游戏规则", |ui| {
        ui.horizontal(|ui| {
            ui.add_sized([label_width, 24.0], Label::new("PK 点衰减间隔："));
            ui.add(TextEdit::singleline(&mut form.pk_delay).desired_width(90.0));
            ui.label("秒");
        });
        muted(ui, "PK 点衰减间隔保存后即时更新运行中的世界配置。");
        ui.add_space(4.0);
        ui.checkbox(&mut form.lua_enabled, "启用 Lua 脚本（[Lua] Enabled）");
        muted(ui, "Lua 开关按原版 Setup.ini 保存；Rust 服务端当前没有接入 Lua 运行时，不会启动脚本。");
    });
    ui.add_space(10.0);
    group_box(ui, "说明", |ui| {
        muted(ui, "• 本窗体打开时自动读取 Configs/Setup.ini，关闭时自动保存。");
        muted(ui, "• 「保存」只写盘不关闭；「重新加载」放弃未保存修改并重新读取。");
        muted(ui, "• 未安装 / 未接入的原版功能只保留配置兼容，不会改变 Rust 服务端行为。");
    });
}

pub fn online_players_table(ui: &mut Ui, players: &[OnlinePlayerView]) {
    if players.is_empty() {
        ui.vertical_centered(|ui| {
            ui.add_space(48.0);
            ui.label(RichText::new("当前没有在线玩家").color(MUTED));
            ui.add_space(6.0);
            ui.label(RichText::new("玩家登录并进入游戏世界后，会实时显示在这里。").color(MUTED).size(12.5));
        });
        return;
    }
    ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
        egui::Grid::new("online_players_grid")
            .num_columns(6)
            .striped(true)
            .spacing([28.0, 8.0])
            .min_col_width(60.0)
            .show(ui, |ui| {
                for header in ["索引", "名称", "等级", "职业", "性别", "当前地图"] {
                    ui.label(RichText::new(header).strong().color(TEXT));
                }
                ui.end_row();
                for player in players {
                    ui.monospace(player.index.to_string());
                    ui.label(&player.name);
                    ui.monospace(player.level.to_string());
                    ui.label(class_name(player.class_id));
                    ui.label(gender_name(player.gender));
                    ui.label(&player.map);
                    ui.end_row();
                }
            });
    });
}

pub fn guild_table(ui: &mut Ui, guilds: &[GuildView]) {
    if guilds.is_empty() {
        ui.vertical_centered(|ui| {
            ui.add_space(48.0);
            ui.label(RichText::new("当前没有行会").color(MUTED));
            ui.add_space(6.0);
            ui.label(RichText::new("玩家创建行会后，会显示会长、成员、等级、金币与攻城信息。").color(MUTED).size(12.5));
        });
        return;
    }
    ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
        egui::Grid::new("guilds_grid")
            .num_columns(7)
            .striped(true)
            .spacing([26.0, 8.0])
            .min_col_width(58.0)
            .show(ui, |ui| {
                for header in ["索引", "名称", "会长", "成员", "等级", "金币", "攻城"] {
                    ui.label(RichText::new(header).strong().color(TEXT));
                }
                ui.end_row();
                for guild in guilds {
                    ui.monospace(guild.index.to_string());
                    ui.label(&guild.name);
                    ui.label(&guild.leader);
                    ui.monospace(guild.members.to_string());
                    ui.monospace(guild.level.to_string());
                    ui.monospace(guild.gold.to_string());
                    ui.label(&guild.sieges);
                    ui.end_row();
                }
            });
    });
}

pub fn log_panel(ui: &mut Ui, lines: &[String], empty_hint: &str) {
    if lines.is_empty() {
        card(ui, |ui| {
            ui.set_min_height(ui.available_height());
            ui.centered_and_justified(|ui| {
                ui.label(RichText::new(empty_hint).color(MUTED));
            });
        });
        return;
    }
    card(ui, |ui| {
        ui.set_min_height(ui.available_height());
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                for line in lines {
                    ui.add(Label::new(RichText::new(line).monospace().color(log_color(line))).wrap());
                }
            });
    });
}

fn log_color(line: &str) -> Color32 {
    if line.contains("[错误]") || line.contains("失败") || line.contains("错误") {
        DANGER
    } else if line.contains("警告") {
        WARNING
    } else {
        TEXT
    }
}

pub fn class_name(class_id: u8) -> &'static str {
    match class_id {
        0 => "战士",
        1 => "法师",
        2 => "道士",
        3 => "刺客",
        4 => "弓箭手",
        _ => "未知",
    }
}

fn gender_name(gender: u8) -> &'static str {
    match gender {
        1 => "男",
        2 => "女",
        _ => "-",
    }
}

/// 主控制台的底部状态栏。用单独函数避免把大段绘制挤进 `ServerApp::update`。
pub fn status_bar(
    ui: &mut Ui,
    running: bool,
    players: usize,
    monsters: usize,
    connections: usize,
    uptime: &str,
    data_loaded: bool,
    cycle_delay_ms: u128,
) {
    ui.horizontal(|ui| {
        let (label, color) = if running {
            ("● 服务器运行中", SUCCESS)
        } else {
            ("● 服务器已停止", MUTED)
        };
        ui.label(RichText::new(label).color(color).strong());
        ui.separator();
        ui.label(format!("玩家：{players}"));
        ui.label(format!("怪物：{monsters}"));
        ui.label(format!("连接数：{connections}"));
        ui.label("已阻止 IP：0");
        ui.label(format!("循环延迟：{cycle_delay_ms} ms"));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(format!("运行时间  {uptime}")).color(MUTED));
            ui.separator();
            ui.label(
                RichText::new(if data_loaded { "数据：已加载" } else { "数据：未加载" })
                    .color(if data_loaded { SUCCESS } else { WARNING }),
            );
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn run_frame(
        size: [f32; 2],
        mut draw: impl FnMut(&mut egui::Ui),
    ) -> egui::FullOutput {
        let ctx = egui::Context::default();
        install_console_theme(&ctx);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(size[0], size[1]))),
            ..Default::default()
        };
        ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| draw(ui));
        })
    }

    fn form_for_tab(tab: SettingsTab) -> ServerSettingsForm {
        let root = std::env::temp_dir().join(format!(
            "rustcrystal_console_ui_{}_{}.ini",
            std::process::id(),
            tab.title()
        ));
        fs::write(&root, "[General]\r\nVersionPath=.\\Mir2.Exe\r\n[Network]\r\nIPAddress=127.0.0.1\r\nPort=7000\r\n").unwrap();
        let mut form = ServerSettingsForm::load(&root).unwrap();
        form.active_tab = tab;
        let _ = fs::remove_file(&root);
        form
    }

    #[test]
    fn every_settings_tab_draws_without_panicking() {
        for tab in SettingsTab::ALL {
            let mut form = form_for_tab(tab);
            let output = run_frame([590.0, 660.0], |ui| settings_content(ui, &mut form));
            assert!(!output.shapes.is_empty(), "设置页 {:?} 应产生绘制内容", tab);
        }
    }

    #[test]
    fn main_tables_logs_and_status_bar_draw_with_sample_data() {
        let players = vec![
            OnlinePlayerView {
                index: 1, name: "测试战士".into(), level: 35, class_id: 0, gender: 1,
                map: "比奇省".into(),
            },
            OnlinePlayerView {
                index: 2, name: "测试法师".into(), level: 28, class_id: 1, gender: 2,
                map: "盟重省".into(),
            },
        ];
        let guilds = vec![GuildView {
            index: 0, name: "测试行会".into(), leader: "测试战士".into(), members: 2,
            level: 3, gold: 12000, sieges: "沙巴克".into(),
        }];
        let logs = vec![
            "[网络] 已监听 127.0.0.1:7000".to_string(),
            "[数据警告] 示例警告".to_string(),
            "[聊天] 测试战士: 你好".to_string(),
        ];
        for step in 0..4 {
            let output = run_frame([1060.0, 700.0], |ui| {
                match step {
                    0 => status_bar(ui, true, 2, 180, 3, "0天 00:01:02", true, 4),
                    1 => online_players_table(ui, &players),
                    2 => guild_table(ui, &guilds),
                    3 => log_panel(ui, &logs, "暂无日志"),
                    _ => {}
                }
            });
            assert!(!output.shapes.is_empty(), "控件组 {step} 应产生绘制内容");
        }
    }
}
