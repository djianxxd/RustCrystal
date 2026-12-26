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
mod social;
mod state;
mod trade;
mod world;

use crate::lock_ext::LockExt;
use eframe::egui;
use rustcrystal_common::data::{query_game_data_table, DataTableView, LoadedData, DATA_TABLES};
use rustcrystal_common::ui::install_chinese_font;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use net::{push_log, Runtime, SharedLog, SharedState};
use state::RuntimeState;

struct ServerApp {
    root_text: String,
    accounts_path: PathBuf,
    ip: String,
    port: u16,
    loaded: Option<LoadedData>,
    runtime: Runtime,
    logs: SharedLog,
    shared_state: SharedState,
    status: String,
    /// 「数据库」菜单打开的数据表预览窗口。
    data_view: Option<DataTableView>,
    data_search: String,
    data_window_open: bool,
    /// 「账号」菜单打开的账号/角色列表窗口。
    accounts_open: bool,
}

impl ServerApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        root: PathBuf,
        accounts_path: PathBuf,
        ip: String,
        port: u16,
    ) -> Self {
        install_chinese_font(&cc.egui_ctx);
        cc.egui_ctx.set_visuals(egui::Visuals::dark());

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
        push_log(&logs, "RustCrystal 服务端已启动，点「加载数据」读取现有 Crystal 数据");
        Self {
            root_text: root.to_string_lossy().into_owned(),
            accounts_path,
            ip,
            port,
            loaded: None,
            runtime,
            logs,
            shared_state,
            status: "尚未加载数据".into(),
            data_view: None,
            data_search: String::new(),
            data_window_open: false,
            accounts_open: false,
        }
    }

    fn start_server(&mut self) {
        if self.runtime.running() { return; }
        if self.loaded.is_none() {
            self.status = "请先加载数据".into();
            return;
        }
        match self.runtime.start(&self.ip, self.port) {
            Ok(address) => self.status = format!("服务运行中：{address}"),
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
        }
    }

    fn restart_server(&mut self) {
        self.stop_server();
        self.start_server();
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
            return;
        }
        let root = PathBuf::from(&self.root_text);
        match rustcrystal_common::data::load_all(&root) {
            Ok(data) => {
                let stats = &data.stats;
                let summary = format!(
                    "加载完成：物品 {}、怪物 {}、技能 {}、NPC {}、任务 {}、地图条目 {} / .map 文件 {}",
                    stats.count("Items"), stats.count("Monsters"), stats.count("Magics"),
                    stats.count("NPCs"), stats.count("Quests"), stats.map_entries, stats.map_files,
                );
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
                }
                self.runtime.maps = Arc::new(data.maps.clone());
                self.status = summary;
                self.loaded = Some(data);
            }
            Err(e) => {
                push_log(&self.logs, format!("[数据] 加载失败：{e}"));
                self.status = format!("加载失败：{e}");
            }
        }
    }

    fn toggle_server(&mut self) {
        if self.runtime.running() {
            self.stop_server();
        } else {
            self.start_server();
        }
    }
}

impl eframe::App for ServerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // 原版 SMain 的顶部菜单：文件 / 控制 / 账号 / 数据库。
        egui::TopBottomPanel::top("menu_bar").show(ctx, |ui| {
            egui::menu::bar(ui, |ui| {
                ui.menu_button("文件", |ui| {
                    if ui.button("加载数据").clicked() {
                        ui.close_menu();
                        self.load_data();
                    }
                    if ui.button("退出").clicked() {
                        ui.close_menu();
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
                ui.menu_button("控制", |ui| {
                    let running = self.runtime.running();
                    if ui.add_enabled(!running, egui::Button::new("启动服务器")).clicked() {
                        ui.close_menu();
                        self.start_server();
                    }
                    if ui.add_enabled(running, egui::Button::new("停止服务器")).clicked() {
                        ui.close_menu();
                        self.stop_server();
                    }
                    if ui.button("重启服务器").clicked() {
                        ui.close_menu();
                        self.restart_server();
                    }
                    if ui.button("清除日志").clicked() {
                        ui.close_menu();
                        self.logs.lock_recover().clear();
                        push_log(&self.logs, "日志已清空");
                    }
                });
                ui.menu_button("账号", |ui| {
                    if ui.button("账号 / 角色列表").clicked() {
                        ui.close_menu();
                        self.accounts_open = true;
                    }
                    ui.separator();
                    let mut guard = self.shared_state.lock_recover();
                    ui.checkbox(&mut guard.allow_new_account, "允许首次登录自动建号");
                });
                ui.menu_button("数据库", |ui| {
                    for (table, title) in DATA_TABLES {
                        if ui.button(*title).clicked() {
                            ui.close_menu();
                            self.open_data_window(table);
                        }
                    }
                });
            });
        });

        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.heading("RustCrystal 服务端");
                ui.separator();
                ui.label("目录");
                ui.add(egui::TextEdit::singleline(&mut self.root_text).desired_width(420.0));
                if ui.button("加载数据").clicked() {
                    self.load_data();
                }
                let running = self.runtime.running();
                let label = if running { "■ 停止服务" } else { "▶ 启动服务" };
                if ui.button(label).clicked() {
                    self.toggle_server();
                }
                ui.label(&self.status);
            });
        });

        egui::SidePanel::left("config_panel")
            .default_width(360.0)
            .show(ctx, |ui| {
                ui.heading("配置 / Setup.ini");
                ui.separator();
                if let Some(data) = &self.loaded {
                    let config = &data.config;
                    egui::Grid::new("cfg_grid").striped(true).show(ui, |ui| {
                        row(ui, "监听地址", config.get_or("Network", "IPAddress", "127.0.0.1"));
                        row(ui, "端口", config.get_or("Network", "Port", "7000"));
                        row(ui, "最大人数", config.get_or("Network", "MaxUser", "50"));
                        row(ui, "SQLite 目录", config.get_or("Database", "SqliteFolder", ".\\Envir"));
                        row(ui, "版本校验", config.get_or("General", "CheckVersion", "True"));
                        row(ui, "原配置允许进游戏", config.get_or("Permission", "AllowStartGame", "False"));
                    });
                    ui.add_space(8.0);
                    ui.label("Rust 服务端默认允许进游戏，且不校验客户端版本。");
                } else {
                    ui.label("尚未读取 Configs/Setup.ini");
                }

                ui.add_space(12.0);
                ui.heading("监听设置");
                ui.horizontal(|ui| {
                    ui.label("IP");
                    ui.add(egui::TextEdit::singleline(&mut self.ip).desired_width(120.0));
                    ui.label("端口");
                    ui.add(egui::DragValue::new(&mut self.port).speed(1.0));
                });

                ui.add_space(12.0);
                ui.heading("账号");
                {
                    let mut guard = self.shared_state.lock_recover();
                    ui.checkbox(&mut guard.allow_new_account, "首次登录自动建号（演示）");
                    ui.label(format!("账号库：{}", self.accounts_path.display()));
                    ui.label(format!("已登记账号：{}", guard.accounts.len()));
                }
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("数据加载状态");
            if let Some(data) = &self.loaded {
                let stats = &data.stats;
                egui::Grid::new("stats_grid").striped(true).show(ui, |ui| {
                    stat(ui, "物品", stats.count("Items"));
                    stat(ui, "怪物", stats.count("Monsters"));
                    ui.end_row();
                    stat(ui, "技能", stats.count("Magics"));
                    stat(ui, "NPC", stats.count("NPCs"));
                    ui.end_row();
                    stat(ui, "任务", stats.count("Quests"));
                    stat(ui, "商城", stats.count("GameShop"));
                    ui.end_row();
                    stat(ui, "地图条目", stats.map_entries as i64);
                    stat(ui, ".map 文件", stats.map_files as i64);
                    ui.end_row();
                });
                ui.add_space(6.0);
                {
                    let guard = self.shared_state.lock_recover();
                    ui.label(format!(
                        "当前世界：地图 {}，怪物 {}，NPC {}，刷怪点 {}（已激活 {}）",
                        guard.world.map_file,
                        guard.world.monsters.len(),
                        guard.world.npcs.len(),
                        data.maps.iter().find(|m| m.file == guard.world.map_file)
                            .map(|m| m.spawns.len()).unwrap_or(0),
                        guard.world.respawns.len(),
                    ));
                }
                ui.label(format!("物品示例：{}", stats.sample_items.join("、")));
                ui.label(format!("已解析地图：{} 张（例：{}）", data.maps.len(),
                    data.maps.iter().take(5)
                        .map(|m| format!("{} {}", m.file, m.title))
                        .collect::<Vec<_>>().join("、")));
            } else {
                ui.label("点击上方「加载数据」读取 GameData.db、MapInfo.txt 与 Maps 目录。");
            }

            ui.add_space(10.0);
            ui.heading("当前连接");
            let sessions = {
                let guard = self.shared_state.lock_recover();
                guard.session_views()
            };
            egui::Grid::new("sessions_grid").striped(true).show(ui, |ui| {
                ui.strong("ID"); ui.strong("地址"); ui.strong("账号"); ui.strong("阶段"); ui.end_row();
                for session in sessions {
                    ui.label(session.id.to_string());
                    ui.label(session.ip);
                    ui.label(session.account);
                    ui.label(session.stage);
                    ui.end_row();
                }
            });

            ui.add_space(10.0);
            ui.heading("日志");
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                let logs = self.logs.lock_recover();
                for line in logs.iter() {
                    ui.monospace(line);
                }
            });
        });

        if self.accounts_open {
            let accounts: Vec<(String, Vec<(i32, String, u8, u8, u16, String)>)> = {
                let guard = self.shared_state.lock_recover();
                guard.accounts.iter().map(|(name, account)| {
                    (name.clone(), account.characters.iter().map(|c| {
                        (c.index, c.name.clone(), c.gender, c.class_id, c.level, c.map.clone())
                    }).collect())
                }).collect()
            };
            egui::Window::new("账号 / 角色")
                .open(&mut self.accounts_open)
                .default_size((640.0, 420.0))
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        egui::Grid::new("accounts_view").striped(true).show(ui, |ui| {
                            ui.strong("账号"); ui.strong("角色索引"); ui.strong("名称");
                            ui.strong("性别"); ui.strong("职业"); ui.strong("等级"); ui.strong("地图");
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
                                    ui.label(index.to_string());
                                    ui.label(char_name);
                                    ui.label(if *gender == 1 { "男" } else if *gender == 2 { "女" } else { "-" });
                                    ui.label(class_name(*class_id));
                                    ui.label(level.to_string());
                                    ui.label(map);
                                    ui.end_row();
                                }
                            }
                        });
                    });
                });
        }

        if self.data_window_open {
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
                    .default_size((1000.0, 560.0))
                    .show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("搜索");
                            if ui.text_edit_singleline(&mut self.data_search).changed() {
                                refresh = true;
                            }
                            if ui.button("刷新").clicked() {
                                refresh = true;
                            }
                            ui.label(format!("共 {} 条，预览 {} 条；显示 {} / {} 列",
                                view.total, view.rows.len(), shown.len(), view.columns.len()));
                        });
                        if let Some(error) = &view.error {
                            ui.colored_label(egui::Color32::RED, error);
                        }
                        egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                            egui::Grid::new("database_preview").striped(true).show(ui, |ui| {
                                for &index in &shown {
                                    ui.strong(&view.columns[index]);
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

fn class_name(class_id: u8) -> &'static str {
    match class_id {
        0 => "战士", 1 => "法师", 2 => "道士", 3 => "刺客", 4 => "弓手", _ => "未知",
    }
}

fn row(ui: &mut egui::Ui, key: &str, value: &str) {
    ui.label(key);
    ui.label(value);
    ui.end_row();
}

fn stat(ui: &mut egui::Ui, key: &str, value: i64) {
    ui.label(format!("{key}：{value}"));
}

fn parse_args() -> (PathBuf, PathBuf, String, u16) {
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
    let mut ip = "127.0.0.1".to_string();
    let mut port = 7000u16;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--root" if i + 1 < args.len() => { root = PathBuf::from(&args[i + 1]); i += 2; }
            "--accounts" if i + 1 < args.len() => { accounts = PathBuf::from(&args[i + 1]); i += 2; }
            "--ip" if i + 1 < args.len() => { ip = args[i + 1].clone(); i += 2; }
            "--port" if i + 1 < args.len() => {
                port = args[i + 1].parse().unwrap_or(7000);
                i += 2;
            }
            _ => i += 1,
        }
    }
    (root, accounts, ip, port)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (root, accounts, ip, port) = parse_args();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1180.0, 780.0]),
        ..Default::default()
    };
    eframe::run_native(
        "RustCrystal 服务端",
        options,
        Box::new(move |cc| Ok(Box::new(ServerApp::new(cc, root, accounts, ip, port)))),
    )?;
    Ok(())
}
