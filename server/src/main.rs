mod items;
mod mapinfo;
mod net;
mod npc;
mod social;
mod state;
mod world;

use eframe::egui;
use rustcrystal_common::data::LoadedData;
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
        let allow_new_account = true;
        let shared_state = Arc::new(Mutex::new(RuntimeState::new(
            &root,
            accounts_path.clone(),
            allow_new_account,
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
        }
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
                    let mut guard = self.shared_state.lock().unwrap();
                    guard.start_map = map.file.clone();
                    guard.start_pos = map.start.unwrap();
                }
                {
                    let mut guard = self.shared_state.lock().unwrap();
                    guard.maps_dir = root.join("Maps");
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
            self.runtime.stop();
            self.status = "服务已停止".into();
        } else {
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
    }
}

impl eframe::App for ServerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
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
                    let mut guard = self.shared_state.lock().unwrap();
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
                    let guard = self.shared_state.lock().unwrap();
                    ui.label(format!(
                        "当前世界：地图 {}，怪物 {} / {}，NPC {}，刷怪点 {}",
                        guard.world.map_file,
                        guard.world.monsters.len(),
                        guard.monster_cap,
                        guard.world.npcs.len(),
                        data.maps.iter().find(|m| m.file == guard.world.map_file)
                            .map(|m| m.spawns.len()).unwrap_or(0),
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
                let guard = self.shared_state.lock().unwrap();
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
                let logs = self.logs.lock().unwrap();
                for line in logs.iter() {
                    ui.monospace(line);
                }
            });
        });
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
