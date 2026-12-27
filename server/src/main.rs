mod console_ui;
mod gamedata;
mod inventory;
mod lock_ext;
mod items;
mod magic;
mod mapinfo;
mod net;
mod npc;
mod persistence;
mod pk;
mod rarity;
mod settings_ui;
mod social;
mod state;
mod trade;
mod world;

use crate::lock_ext::LockExt;
use crate::settings_ui::{AppliedSettings, ServerSettingsForm, SettingsTab};
use eframe::egui::{self, Align, Align2, Frame, Label, Layout, Margin, RichText, Stroke};
use rustcrystal_common::data::{query_game_data_table, DataTableView, LoadedData, DATA_TABLES};
use rustcrystal_common::ui::install_chinese_font;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use net::{push_log, Runtime, SharedLog, SharedState};
use state::{GuildView, OnlinePlayerView, RuntimeState};

const MAIN_TAB_LABELS: [&str; 5] = ["日志", "调试日志", "聊天日志", "在线玩家", "行会"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MainTab {
    Logs = 0,
    DebugLogs = 1,
    ChatLogs = 2,
    OnlinePlayers = 3,
    Guilds = 4,
}

impl MainTab {
    fn from_index(index: usize) -> Self {
        match index {
            1 => Self::DebugLogs,
            2 => Self::ChatLogs,
            3 => Self::OnlinePlayers,
            4 => Self::Guilds,
            _ => Self::Logs,
        }
    }
}

struct ServerApp {
    root_text: String,
    accounts_path: PathBuf,
    ip: String,
    port: u16,
    ip_from_cli: bool,
    port_from_cli: bool,
    loaded: Option<LoadedData>,
    runtime: Runtime,
    logs: SharedLog,
    shared_state: SharedState,
    status: String,
    debug_enabled: bool,
    active_tab: MainTab,
    announcement: String,
    window_title: String,
    /// 「数据」菜单打开的数据表预览窗口。
    data_view: Option<DataTableView>,
    data_search: String,
    data_window_open: bool,
    /// 「账号」菜单打开的账号/角色列表窗口。
    accounts_open: bool,
    about_open: bool,
    /// 单独的操作系统级设置窗体；为 None 时不渲染该视口。
    settings: Option<ServerSettingsForm>,
    started_at: Option<Instant>,
}

impl ServerApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        root: PathBuf,
        accounts_path: PathBuf,
        ip_override: Option<String>,
        port_override: Option<u16>,
    ) -> Self {
        install_chinese_font(&cc.egui_ctx);
        console_ui::install_console_theme(&cc.egui_ctx);

        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        // 原版登录不会替不存在的账号自动建号；需要在登录框点 Account 注册。
        // 服务端控制台仍可勾选“首次登录自动建号（演示）”显式开启。
        let allow_new_account = false;
        // 持久化写盘失败要进入界面日志（用户可见），而不是只写到看不到的 stderr。
        let report_logs = logs.clone();
        let persistence_reporter: crate::persistence::ErrorReporter = Arc::new(move |message| {
            push_log(&report_logs, message);
        });
        let shared_state = Arc::new(Mutex::new(RuntimeState::new_with_reporter(
            &root,
            accounts_path.clone(),
            allow_new_account,
            Some(persistence_reporter),
        )));
        let runtime = Runtime::new(shared_state.clone(), logs.clone(), Vec::new());
        push_log(&logs, "[界面] RustCrystal 服务端控制台已启动，正在自动读取配置并加载数据...");
        let ip = ip_override.clone().unwrap_or_else(|| "127.0.0.1".to_string());
        let port = port_override.unwrap_or(7000);
        let mut app = Self {
            root_text: root.to_string_lossy().into_owned(),
            accounts_path,
            ip,
            port,
            ip_from_cli: ip_override.is_some(),
            port_from_cli: port_override.is_some(),
            loaded: None,
            runtime,
            logs,
            shared_state,
            status: "尚未加载数据".into(),
            debug_enabled: false,
            active_tab: MainTab::Logs,
            announcement: String::new(),
            window_title: "RustCrystal 服务端控制台".into(),
            data_view: None,
            data_search: String::new(),
            data_window_open: false,
            accounts_open: false,
            about_open: false,
            settings: None,
            started_at: None,
        };
        // 对齐 C# SMain 初始化：窗体打开即加载数据；[Server] AutoStartServer=True 时自动开服。
        app.load_data();
        let auto_start = app
            .loaded
            .as_ref()
            .map(|data| data.config.bool("Server", "AutoStartServer", false))
            .unwrap_or(false);
        if auto_start {
            push_log(&app.logs, "[服务] Setup.ini [Server] AutoStartServer=True，自动启动服务器");
            app.start_server();
        }
        app
    }

    fn config_path(&self) -> PathBuf {
        PathBuf::from(&self.root_text)
            .join("Configs")
            .join("Setup.ini")
    }

    fn push_debug(&self, message: impl AsRef<str>) {
        if self.debug_enabled {
            push_log(&self.logs, format!("[调试] {}", message.as_ref()));
        }
    }

    fn start_server(&mut self) {
        if self.runtime.running() {
            return;
        }
        if self.loaded.is_none() {
            self.status = "请先加载数据".into();
            push_log(&self.logs, "[网络] 无法启动：数据尚未加载成功");
            return;
        }
        match self.runtime.start(&self.ip, self.port) {
            Ok(address) => {
                self.status = format!("服务运行中：{address}");
                self.started_at = Some(Instant::now());
                self.push_debug(format!("server started at {address}"));
            }
            Err(e) => {
                push_log(&self.logs, format!("[网络] {e}"));
                self.status = e;
            }
        }
    }

    fn stop_server(&mut self) {
        if self.runtime.running() {
            self.runtime.stop();
            self.status = "服务已停止".into();
            self.started_at = None;
            self.push_debug("server stopped");
        }
    }

    fn restart_server(&mut self) {
        self.stop_server();
        self.start_server();
    }

    fn reload_with_note(&mut self, label: &str) {
        self.push_debug(format!("reload requested: {label}"));
        self.load_data();
    }

    fn clear_logs(&mut self) {
        self.logs.lock_recover().clear();
        push_log(&self.logs, "[界面] 日志已清空");
    }

    fn open_data_window(&mut self, table: &str) {
        self.data_search.clear();
        let root = PathBuf::from(&self.root_text);
        self.data_view = Some(query_game_data_table(&root, table, "", 500));
        self.data_window_open = true;
    }

    fn refresh_data_view(&mut self) {
        let (table, search) = match &self.data_view {
            Some(view) => (view.table.clone(), self.data_search.clone()),
            None => return,
        };
        let root = PathBuf::from(&self.root_text);
        self.data_view = Some(query_game_data_table(&root, &table, &search, 500));
    }

    fn load_data(&mut self) {
        if self.runtime.running() {
            self.status = "请先停止服务再重新加载数据".into();
            push_log(&self.logs, "[数据] 请先停止服务再重新加载数据");
            return;
        }
        // 在重新读取前先清空旧数据视图，避免界面继续展示过期内容。
        self.data_view = None;
        self.data_window_open = false;
        let root = PathBuf::from(&self.root_text);
        match rustcrystal_common::data::load_all(&root) {
            Ok(data) => {
                let stats = &data.stats;
                let summary = format!(
                    "加载完成：物品 {}、怪物 {}、技能 {}、NPC {}、任务 {}、地图条目 {} / .map 文件 {}",
                    stats.count("Items"), stats.count("Monsters"), stats.count("Magics"),
                    stats.count("NPCs"), stats.count("Quests"), stats.map_entries, stats.map_files,
                );
                if !self.ip_from_cli {
                    self.ip = data.config.get_or("Network", "IPAddress", &self.ip).to_string();
                }
                if !self.port_from_cli {
                    self.port = data.config.u16("Network", "Port", self.port);
                }
                self.debug_enabled = data.config.bool("General", "DebugMode", false);
                push_log(&self.logs, format!("[数据] {summary}"));
                for error in &stats.errors {
                    push_log(&self.logs, format!("[数据警告] {error}"));
                }
                if let Some(map) = data.maps.iter().find(|m| m.start.is_some()) {
                    let mut guard = self.shared_state.lock_recover();
                    guard.start_map = map.file.clone();
                    guard.start_pos = map.start.unwrap();
                }
                {
                    let mut guard = self.shared_state.lock_recover();
                    guard.maps_dir = root.join("Maps");
                    guard.routes_dir = root.join("Envir").join("Routes");
                    guard.respawn_tick = state::RespawnTimer::load(&root);
                    guard.monster_rarity = rarity::MonsterRarity::load(&root);
                    guard.spawn_multiplier = rarity::load_spawn_multiplier(&root);
                    guard.respawn_saves_path = root.join("Configs").join("RespawnSaves.txt");
                    guard.respawn_saves = state::load_respawn_saves(&guard.respawn_saves_path);
                    guard.pk_config = pk::PkConfig::load(&root);
                    guard.allow_registration = data.config.bool("Permission", "AllowNewAccount", true);
                    guard.gm_password = data.config.get_or("General", "GMPassword", "").trim().to_string();
                    match rustcrystal_common::data::load_game_entities(&root) {
                        Ok(entities) => {
                            push_log(&self.logs, format!(
                                "[数据] 战斗实体表：怪物 {}、NPC {}、物品 {}、技能 {}、掉落配置 {}",
                                entities.monsters.len(), entities.npcs.len(),
                                entities.items.len(), entities.magics.len(), entities.drops.len()
                            ));
                            guard.entities = Arc::new(entities);
                        }
                        Err(e) => push_log(&self.logs, format!("[数据警告] 战斗实体表：{e}")),
                    }
                    guard.world = state::GameWorld::default();
                    guard.worlds.clear();
                    guard.grids.clear();
                    guard.grid = None;
                }
                self.runtime.maps = Arc::new(data.maps.clone());
                self.status = summary;
                self.loaded = Some(data);
                self.push_debug(format!(
                    "load_all completed: root={}, ip={}, port={}, tables={}",
                    root.display(), self.ip, self.port, DATA_TABLES.len()
                ));
            }
            Err(e) => {
                push_log(&self.logs, format!("[数据] 加载失败：{e}"));
                self.status = format!("加载失败：{e}");
            }
        }
    }

    fn open_settings(&mut self, ctx: &egui::Context) {
        if self.settings.is_some() {
            ctx.send_viewport_cmd_to(settings_viewport_id(), egui::ViewportCommand::Focus);
            return;
        }
        let path = self.config_path();
        match ServerSettingsForm::load(&path) {
            Ok(form) => {
                push_log(&self.logs, format!("[配置] 打开设置窗体，已自动读取 {}", path.display()));
                self.push_debug(format!("settings loaded from {}", path.display()));
                self.settings = Some(form);
            }
            Err(e) => {
                push_log(&self.logs, format!("[配置] 打开设置窗体失败：{e}"));
                self.status = e;
            }
        }
    }

    fn apply_saved_settings(&mut self, applied: AppliedSettings) {
        let running = self.runtime.running();
        self.ip = applied.ip.clone();
        self.port = applied.port;
        self.ip_from_cli = false;
        self.port_from_cli = false;
        self.debug_enabled = applied.debug_mode;
        {
            let mut guard = self.shared_state.lock_recover();
            guard.allow_registration = applied.allow_registration;
            guard.spawn_multiplier = applied.spawn_multiplier;
            guard.pk_config.pk_delay_ms = applied.pk_delay_seconds.saturating_mul(1000);
        }
        push_log(
            &self.logs,
            format!(
                "[配置] 设置已保存：监听 {}:{}，账号注册={}，刷怪倍率={}，PK 衰减={} 秒，总自动启动={}",
                self.ip, self.port, applied.allow_registration, applied.spawn_multiplier,
                applied.pk_delay_seconds, applied.auto_start_server
            ),
        );
        self.push_debug("saved settings applied to in-memory runtime state");
        if running {
            push_log(
                &self.logs,
                "[配置] 运行中已即时应用：账号注册 / 刷怪倍率 / PK 衰减；监听地址、数据目录与其他权限请在停服重启或重载数据后生效",
            );
        } else {
            push_log(&self.logs, "[配置] 正在按新配置重新加载数据...");
            self.load_data();
        }
    }

    fn send_global_announcement(&mut self) {
        let text = self.announcement.trim().to_string();
        if text.is_empty() {
            return;
        }
        let sent = net::send_announcement(&self.shared_state, &self.logs, &text);
        self.announcement.clear();
        self.push_debug(format!("global announcement sent to {sent} in-game sessions"));
        if sent == 0 {
            push_log(&self.logs, "[网络] 全服公告已记录到聊天日志；当前没有在线玩家可接收");
        }
    }

    fn uptime_text(&self) -> String {
        match self.started_at {
            Some(started) => format_uptime(started.elapsed()),
            None => "未启动".to_string(),
        }
    }

    fn sync_window_title(&mut self, ctx: &egui::Context) {
        let state = if self.runtime.running() { "运行中" } else { "已停止" };
        let desired = format!("RustCrystal 服务端控制台 [{state}]");
        if desired != self.window_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(desired.clone()));
            self.window_title = desired;
        }
    }

    fn menu_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("menu_bar")
            .frame(Frame::NONE.fill(console_ui::SURFACE).inner_margin(Margin::symmetric(8, 3)))
            .show(ctx, |ui| {
                egui::menu::bar(ui, |ui| {
                    let running = self.runtime.running();

                    ui.menu_button("控制", |ui| {
                        if ui.add_enabled(!running, egui::Button::new("启动服务器")).clicked() {
                            ui.close_menu();
                            self.start_server();
                        }
                        if ui.add_enabled(running, egui::Button::new("停止服务器")).clicked() {
                            ui.close_menu();
                            self.stop_server();
                        }
                        if ui.add_enabled(self.loaded.is_some(), egui::Button::new("重启服务器")).clicked() {
                            ui.close_menu();
                            self.restart_server();
                        }
                        ui.separator();
                        if ui.button("清除日志").clicked() {
                            ui.close_menu();
                            self.clear_logs();
                        }
                        ui.separator();
                        if ui.add_enabled(running, egui::Button::new("关闭服务器")).clicked() {
                            ui.close_menu();
                            self.stop_server();
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });

                    ui.menu_button("重载", |ui| {
                        let can_reload = !running;
                        if ui.add_enabled(can_reload, egui::Button::new("重载全部数据")).clicked() {
                            ui.close_menu();
                            self.reload_with_note("全部数据");
                        }
                        ui.separator();
                        for label in [
                            "NPC", "物品数据库", "怪物数据库", "技能数据库", "任务", "掉落",
                            "地图（MapInfo.txt）",
                        ] {
                            if ui.add_enabled(can_reload, egui::Button::new(label)).clicked() {
                                ui.close_menu();
                                self.reload_with_note(label);
                            }
                        }
                    });

                    ui.menu_button("账号", |ui| {
                        if ui.button("账号 / 角色").clicked() {
                            ui.close_menu();
                            self.accounts_open = true;
                        }
                        ui.separator();
                        let mut guard = self.shared_state.lock_recover();
                        ui.checkbox(&mut guard.allow_new_account, "首次登录自动建号（演示）");
                    });

                    ui.menu_button("数据", |ui| {
                        for (table, _) in DATA_TABLES {
                            if ui.button(data_menu_label(table)).clicked() {
                                ui.close_menu();
                                self.open_data_window(table);
                            }
                        }
                    });

                    ui.menu_button("配置", |ui| {
                        if ui.button("服务器").clicked() {
                            ui.close_menu();
                            self.open_settings(ctx);
                        }
                    });

                    ui.menu_button("关于", |ui| {
                        if ui.button("关于 RustCrystal 服务端").clicked() {
                            ui.close_menu();
                            self.about_open = true;
                        }
                    });
                });
            });
    }

    fn toolbar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("toolbar")
            .frame(
                Frame::NONE
                    .fill(console_ui::SURFACE)
                    .inner_margin(Margin::symmetric(8, 5))
                    .stroke(Stroke::NONE),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let running = self.runtime.running();
                    if ui
                        .add_enabled(!running && self.loaded.is_some(), console_ui::primary_button("▶ 启动"))
                        .clicked()
                    {
                        self.start_server();
                    }
                    if ui.add_enabled(running, egui::Button::new("■ 停止")).clicked() {
                        self.stop_server();
                    }
                    ui.separator();
                    if ui.add_enabled(!running, egui::Button::new("重载数据")).clicked() {
                        self.reload_with_note("工具栏");
                    }
                    if ui.button("设置").clicked() {
                        self.open_settings(ctx);
                    }
                    ui.separator();
                    let loaded_summary = if let Some(data) = &self.loaded {
                        let stats = &data.stats;
                        format!(
                            "数据已加载 · 物品 {} · 怪物 {} · 技能 {} · NPC {}",
                            stats.count("Items"), stats.count("Monsters"),
                            stats.count("Magics"), stats.count("NPCs")
                        )
                    } else {
                        self.status.clone()
                    };
                    ui.label(RichText::new(loaded_summary).color(console_ui::MUTED).size(12.5));
                });
            });
    }

    fn central_panel(
        &mut self,
        ctx: &egui::Context,
        players: &[OnlinePlayerView],
        guilds: &[GuildView],
    ) {
        egui::CentralPanel::default()
            .frame(Frame::NONE.fill(console_ui::BACKGROUND).inner_margin(Margin::same(10)))
            .show(ctx, |ui| {
                let mut tab_index = self.active_tab as usize;
                ui.horizontal(|ui| {
                    console_ui::tab_bar(ui, &MAIN_TAB_LABELS, &mut tab_index, &[108.0; 5]);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        match self.active_tab {
                            MainTab::Logs | MainTab::DebugLogs => {
                                if ui.button("清空日志").clicked() {
                                    self.clear_logs();
                                }
                            }
                            MainTab::ChatLogs => {
                                ui.label(RichText::new(format!("在线玩家：{}", players.len())).color(console_ui::MUTED));
                            }
                            MainTab::OnlinePlayers => {
                                ui.label(RichText::new(format!("在线玩家：{} 人", players.len())).color(console_ui::MUTED));
                            }
                            MainTab::Guilds => {
                                ui.label(RichText::new(format!("行会：{} 个", guilds.len())).color(console_ui::MUTED));
                            }
                        }
                    });
                });
                self.active_tab = MainTab::from_index(tab_index);
                ui.add_space(6.0);

                match self.active_tab {
                    MainTab::Logs => {
                        let lines: Vec<String> = {
                            let logs = self.logs.lock_recover();
                            logs.iter()
                                .filter(|line| !line.starts_with("[聊天] ") && !line.starts_with("[调试] "))
                                .cloned()
                                .collect()
                        };
                        console_ui::log_panel(ui, &lines, "暂无日志");
                    }
                    MainTab::DebugLogs => {
                        let lines: Vec<String> = {
                            let logs = self.logs.lock_recover();
                            logs.iter()
                                .filter_map(|line| line.strip_prefix("[调试] ").map(str::to_owned))
                                .collect()
                        };
                        let hint = if self.debug_enabled {
                            "暂无调试日志；加载数据、启停服务与配置保存会记录在这里"
                        } else {
                            "调试日志未开启，请在「配置 → 服务器 → 游戏功能」勾选「记录调试日志」"
                        };
                        console_ui::log_panel(ui, &lines, hint);
                    }
                    MainTab::ChatLogs => self.chat_tab(ui, players.len()),
                    MainTab::OnlinePlayers => {
                        let available_height = ui.available_height();
                        console_ui::card(ui, |ui| {
                            ui.set_min_height(available_height);
                            console_ui::online_players_table(ui, players);
                        });
                    }
                    MainTab::Guilds => {
                        let available_height = ui.available_height();
                        console_ui::card(ui, |ui| {
                            ui.set_min_height(available_height);
                            console_ui::guild_table(ui, guilds);
                        });
                    }
                }
            });
    }

    fn chat_tab(&mut self, ui: &mut egui::Ui, online_count: usize) {
        let chat_height = (ui.available_height() - 88.0).max(120.0);
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), chat_height),
            Layout::top_down(Align::Min),
            |ui| {
                let lines: Vec<String> = {
                    let logs = self.logs.lock_recover();
                    logs.iter()
                        .filter_map(|line| line.strip_prefix("[聊天] ").map(str::to_owned))
                        .collect()
                };
                let hint = if online_count == 0 {
                    "暂无聊天记录；可在下方发送全服公告"
                } else {
                    "暂无聊天记录"
                };
                console_ui::log_panel(ui, &lines, hint);
            },
        );
        ui.add_space(8.0);
        console_ui::card(ui, |ui| {
            ui.label(RichText::new("全服公告").color(console_ui::ACCENT_DARK).strong());
            ui.add_space(2.0);
            let mut send = false;
            ui.horizontal(|ui| {
                let input_width = (ui.available_width() - 108.0).max(180.0);
                let response = ui.add(
                    egui::TextEdit::singleline(&mut self.announcement)
                        .hint_text("输入全服公告内容，发送给所有在线玩家")
                        .desired_width(input_width),
                );
                send |= ui.add_sized([92.0, 28.0], console_ui::primary_button("发送")).clicked();
                send |= response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if send {
                    response.request_focus();
                }
            });
            if send {
                self.send_global_announcement();
            }
        });
    }

    fn accounts_window(&mut self, ctx: &egui::Context) {
        if !self.accounts_open {
            return;
        }
        let accounts: Vec<(String, Vec<(i32, String, u8, u8, u16, String)>)> = {
            let guard = self.shared_state.lock_recover();
            guard.accounts.iter().map(|(name, account)| {
                (name.clone(), account.characters.iter().map(|c| {
                    (c.index, c.name.clone(), c.gender, c.class_id, c.level, c.map.clone())
                }).collect())
            }).collect()
        };
        let total_characters: usize = accounts.iter().map(|(_, chars)| chars.len()).sum();
        egui::Window::new("账号 / 角色")
            .open(&mut self.accounts_open)
            .default_size((760.0, 460.0))
            .min_size((520.0, 300.0))
            .resizable(true)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("账号：{} 个", accounts.len())).strong());
                    ui.separator();
                    ui.label(format!("角色：{} 个", total_characters));
                    ui.separator();
                    ui.label(RichText::new(format!("账号库：{}", self.accounts_path.display())).color(console_ui::MUTED).size(12.5));
                });
                ui.separator();
                egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                    egui::Grid::new("accounts_view").striped(true).spacing([18.0, 7.0]).show(ui, |ui| {
                        for header in ["账号", "角色索引", "名称", "性别", "职业", "等级", "地图"] {
                            ui.label(RichText::new(header).strong());
                        }
                        ui.end_row();
                        for (name, characters) in &accounts {
                            if characters.is_empty() {
                                ui.label(name); ui.label("-"); ui.label("-");
                                ui.label("-"); ui.label("-"); ui.label("-"); ui.label("-");
                                ui.end_row();
                                continue;
                            }
                            for (index, char_name, gender, class_id, level, map) in characters {
                                ui.label(name);
                                ui.monospace(index.to_string());
                                ui.label(char_name);
                                ui.label(if *gender == 1 { "男" } else if *gender == 2 { "女" } else { "-" });
                                ui.label(console_ui::class_name(*class_id));
                                ui.monospace(level.to_string());
                                ui.label(map);
                                ui.end_row();
                            }
                        }
                    });
                });
            });
    }

    fn data_window(&mut self, ctx: &egui::Context) {
        if !self.data_window_open {
            return;
        }
        let mut refresh = false;
        if let Some(view) = self.data_view.clone() {
            let shown = preferred_columns(&view.table, &view.columns);
            let shown = if shown.is_empty() {
                (0..view.columns.len().min(14)).collect::<Vec<_>>()
            } else {
                shown
            };
            egui::Window::new(format!("{}（{}）", view.title, view.table))
                .open(&mut self.data_window_open)
                .default_size((1000.0, 580.0))
                .min_size((560.0, 320.0))
                .resizable(true)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("搜索");
                        if ui.text_edit_singleline(&mut self.data_search).changed() {
                            refresh = true;
                        }
                        if ui.button("刷新").clicked() {
                            refresh = true;
                        }
                        ui.label(RichText::new(format!(
                            "共 {} 条，预览 {} 条；显示 {} / {} 列",
                            view.total, view.rows.len(), shown.len(), view.columns.len()
                        )).color(console_ui::MUTED));
                    });
                    if let Some(error) = &view.error {
                        ui.colored_label(console_ui::DANGER, error);
                    }
                    ui.separator();
                    egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                        egui::Grid::new("database_preview").striped(true).spacing([16.0, 6.0]).show(ui, |ui| {
                            for &index in &shown {
                                ui.label(RichText::new(&view.columns[index]).strong());
                            }
                            ui.end_row();
                            for record in &view.rows {
                                for &index in &shown {
                                    ui.label(record.get(index).map(String::as_str).unwrap_or(""));
                                }
                                ui.end_row();
                            }
                        });
                    });
                });
        }
        if refresh {
            self.refresh_data_view();
        }
    }

    fn about_window(&mut self, ctx: &egui::Context) {
        if !self.about_open {
            return;
        }
        let mut open = self.about_open;
        let mut close = false;
        egui::Window::new("关于 RustCrystal 服务端")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .default_width(420.0)
            .show(ctx, |ui| {
                ui.heading("RustCrystal 服务端控制台");
                ui.add_space(6.0);
                ui.label(format!("版本：{}", env!("CARGO_PKG_VERSION")));
                ui.label("布局对齐 Crystal C# 服务端：菜单 / 工具栏 / 分页 / 状态栏");
                ui.label("独立设置窗体 · 打开自动读取 · 关闭自动保存");
                ui.label("日志 / 调试日志 / 聊天日志 / 在线玩家 / 行会");
                ui.add_space(8.0);
                ui.label(RichText::new(format!("配置文件：{}", self.config_path().display())).color(console_ui::MUTED).size(12.5));
                ui.label(RichText::new(format!("数据目录：{}", self.root_text)).color(console_ui::MUTED).size(12.5));
                ui.add_space(10.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add_sized([84.0, 28.0], console_ui::primary_button("确定")).clicked() {
                        close = true;
                    }
                });
            });
        if close {
            open = false;
        }
        self.about_open = open;
    }

    fn settings_viewport(&mut self, ctx: &egui::Context) {
        let Some(form) = self.settings.as_mut() else {
            return;
        };

        let mut clicked_close = false;
        let mut clicked_save = false;
        let mut clicked_reload = false;
        let mut x_close = false;
        let mut x_saved_ok = false;

        let builder = egui::ViewportBuilder::default()
            .with_title("服务端设置 - RustCrystal")
            .with_inner_size([590.0, 660.0])
            .with_min_inner_size([540.0, 520.0])
            .with_resizable(true);

        ctx.show_viewport_immediate(settings_viewport_id(), builder, |ctx, _class| {
            egui::TopBottomPanel::top("settings_tabs_panel")
                .frame(Frame::NONE.fill(console_ui::SURFACE).inner_margin(Margin::symmetric(10, 8)))
                .show(ctx, |ui| {
                    let mut tab_index = SettingsTab::ALL
                        .iter()
                        .position(|tab| *tab == form.active_tab)
                        .unwrap_or(0);
                    let labels: Vec<&str> = SettingsTab::ALL.iter().map(|tab| tab.title()).collect();
                    console_ui::tab_bar(ui, &labels, &mut tab_index, &[88.0; 5]);
                    form.active_tab = SettingsTab::ALL[tab_index];
                });

            egui::TopBottomPanel::bottom("settings_actions_panel")
                .frame(Frame::NONE.fill(console_ui::SURFACE).inner_margin(Margin::symmetric(10, 8)))
                .show(ctx, |ui| {
                    ui.separator();
                    ui.add_space(4.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add_sized([86.0, 29.0], egui::Button::new("关闭")).clicked() {
                            clicked_close = true;
                        }
                        if ui.add_sized([86.0, 29.0], console_ui::primary_button("保存")).clicked() {
                            clicked_save = true;
                        }
                        if ui.add_sized([86.0, 29.0], egui::Button::new("重新加载")).clicked() {
                            clicked_reload = true;
                        }
                        ui.separator();
                        if form.is_dirty() {
                            ui.label(RichText::new("● 有未保存修改").color(console_ui::WARNING).size(12.5));
                        }
                        ui.separator();
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            let color = if form.status_is_error {
                                console_ui::DANGER
                            } else {
                                console_ui::MUTED
                            };
                            let text = if form.status.is_empty() {
                                "设置打开后自动读取，关闭时自动保存。"
                            } else {
                                form.status.as_str()
                            };
                            ui.add(Label::new(RichText::new(text).color(color).size(12.5)).truncate());
                        });
                    });
                });

            egui::CentralPanel::default()
                .frame(Frame::NONE.fill(console_ui::BACKGROUND).inner_margin(Margin::same(10)))
                .show(ctx, |ui| {
                    console_ui::settings_content(ui, form);
                });

            if ctx.input(|i| i.viewport().close_requested()) {
                x_close = true;
                // 与 C# ConfigForm 关闭时保存一致；校验失败则取消关闭，保留编辑内容。
                if form.save_to_disk().is_ok() {
                    x_saved_ok = true;
                } else {
                    ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                }
            }
        });

        if x_close && x_saved_ok {
            let applied = self.settings.as_ref().map(ServerSettingsForm::applied_settings);
            if let Some(applied) = applied {
                self.apply_saved_settings(applied);
            }
            self.settings = None;
            return;
        }

        if clicked_reload {
            if let Some(form) = self.settings.as_mut() {
                match form.reload_from_disk() {
                    Ok(()) => push_log(&self.logs, format!("[配置] {}", form.status)),
                    Err(e) => {
                        form.status = format!("重新加载失败：{e}");
                        form.status_is_error = true;
                        push_log(&self.logs, format!("[配置] {}", form.status));
                    }
                }
            }
        }

        if clicked_save {
            if let Some(form) = self.settings.as_mut() {
                match form.save_to_disk() {
                    Ok(applied) => self.apply_saved_settings(applied),
                    Err(e) => push_log(&self.logs, format!("[配置] {e}")),
                }
            }
        }

        if clicked_close {
            let saved = self.settings.as_mut().map(ServerSettingsForm::save_to_disk);
            match saved {
                Some(Ok(applied)) => {
                    self.apply_saved_settings(applied);
                    self.settings = None;
                }
                Some(Err(e)) => push_log(&self.logs, format!("[配置] {e}")),
                None => {}
            }
        }
    }
}

impl Drop for ServerApp {
    fn drop(&mut self) {
        // 主窗体直接关闭时：设置窗体里未保存的合法修改自动落盘，然后有序停服。
        if let Some(form) = self.settings.as_mut() {
            if form.is_dirty() {
                let _ = form.save_to_disk();
            }
        }
        if self.runtime.running() {
            self.runtime.stop();
        }
    }
}

impl eframe::App for ServerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // 服务运行时定期重绘，日志 / 在线玩家 / 状态栏无需移动鼠标也能实时刷新。
        if self.runtime.running() || self.settings.is_some() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }

        // 主窗体关闭时先停服并保存设置窗体里的未保存修改（Drop 兜底）。
        if ctx.input(|i| i.viewport().close_requested()) {
            if self.runtime.running() {
                self.stop_server();
            }
            if let Some(form) = self.settings.as_mut() {
                if form.is_dirty() {
                    if let Err(e) = form.save_to_disk() {
                        push_log(&self.logs, format!("[配置] 主窗体关闭时保存设置失败：{e}"));
                    }
                }
            }
        }

        self.menu_bar(ctx);
        self.toolbar(ctx);
        self.sync_window_title(ctx);

        // 顶部菜单可能刚切换了启停 / 重载，这里统一抓取一帧快照供状态栏与分页使用。
        let (players, guilds, connections, monsters) = {
            let guard = self.shared_state.lock_recover();
            (
                guard.online_player_views(),
                guard.guild_views(),
                guard.sessions.len(),
                guard.world.monsters.len(),
            )
        };

        let running = self.runtime.running();
        let uptime = self.uptime_text();
        let cycle_delay_ms = self.runtime.last_tick_ms.load(Ordering::Relaxed) as u128;
        egui::TopBottomPanel::bottom("status_bar")
            .frame(
                Frame::NONE
                    .fill(console_ui::SURFACE)
                    .inner_margin(Margin::symmetric(10, 4))
                    .stroke(Stroke::new(1.0_f32, console_ui::BORDER)),
            )
            .show(ctx, |ui| {
                console_ui::status_bar(
                    ui,
                    running,
                    players.len(),
                    monsters,
                    connections,
                    &uptime,
                    self.loaded.is_some(),
                    cycle_delay_ms,
                );
            });

        self.central_panel(ctx, &players, &guilds);
        self.accounts_window(ctx);
        self.data_window(ctx);
        self.about_window(ctx);
        self.settings_viewport(ctx);
    }
}

fn settings_viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("rustcrystal_server_settings_window_v1")
}

fn format_uptime(elapsed: Duration) -> String {
    let total = elapsed.as_secs();
    let days = total / 86_400;
    let hours = (total % 86_400) / 3600;
    let minutes = (total % 3600) / 60;
    let seconds = total % 60;
    format!("{days}天 {hours:02}:{minutes:02}:{seconds:02}")
}

fn data_menu_label(table: &str) -> &'static str {
    match table {
        "Items" => "物品",
        "Monsters" => "怪物",
        "Magics" => "技能",
        "NPCs" => "NPC",
        "Quests" => "任务",
        _ => "数据",
    }
}

/// 仿原版编辑器的数据列表优先列：只显示有代表性的字段，避免 119 列同时建控件。
fn preferred_columns(table: &str, headers: &[String]) -> Vec<usize> {
    let names: &[&str] = match table {
        "Items" => &["物品编号", "物品名称", "分类", "品级", "图像编号", "外观", "效果",
            "堆叠上限", "持久", "价格", "属性_最小攻击", "属性_最大攻击"],
        "Monsters" => &["怪物编号", "怪物名称", "外观", "AI", "等级", "攻击速度", "移动速度",
            "视野", "经验", "属性_最小攻击", "属性_最大攻击", "属性_生命上限"],
        "Magics" => &["名称", "技能", "基础消耗", "每级消耗", "图标", "1级需求", "1级等级",
            "2级需求", "2级等级", "基础延迟", "威力下限", "射程"],
        "NPCs" => &["编号", "名称", "脚本文件", "地图文件名", "X坐标", "Y坐标", "外观",
            "大地图显示", "可传送至"],
        "Quests" => &["编号", "名称", "分组", "类型", "脚本文件", "最低等级", "最高等级",
            "前置任务", "金币奖励", "经验奖励"],
        _ => &[],
    };
    names.iter().filter_map(|name| headers.iter().position(|h| h == name)).collect()
}

struct CliArgs {
    root: PathBuf,
    accounts: PathBuf,
    ip: Option<String>,
    port: Option<u16>,
}

fn parse_args() -> CliArgs {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
        .join("Crystal").join("Build").join("Server").join("Release");
    // 独立发布的 dist/server 自带 Envir/GameData.db 与 NPCs 脚本，运行时优先用 exe 所在目录；
    // 没带数据时仍回退到原版服务端目录，--root 参数始终优先。
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if dir.join("Envir").join("GameData.db").exists() {
                root = dir.to_path_buf();
            }
        }
    }
    let mut accounts = PathBuf::from("data").join("accounts.txt");
    let mut ip = None;
    let mut port = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--root" if i + 1 < args.len() => { root = PathBuf::from(&args[i + 1]); i += 2; }
            "--accounts" if i + 1 < args.len() => { accounts = PathBuf::from(&args[i + 1]); i += 2; }
            "--ip" if i + 1 < args.len() => { ip = Some(args[i + 1].clone()); i += 2; }
            "--port" if i + 1 < args.len() => {
                port = args[i + 1].parse().ok();
                i += 2;
            }
            _ => i += 1,
        }
    }
    CliArgs { root, accounts, ip, port }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = parse_args();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("RustCrystal 服务端控制台")
            .with_inner_size([1060.0, 700.0])
            .with_min_inner_size([860.0, 540.0]),
        ..Default::default()
    };
    eframe::run_native(
        "RustCrystal 服务端控制台",
        options,
        Box::new(move |cc| {
            Ok(Box::new(ServerApp::new(
                cc,
                cli.root,
                cli.accounts,
                cli.ip,
                cli.port,
            )))
        }),
    )?;
    Ok(())
}
