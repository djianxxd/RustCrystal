use eframe::egui;
use rustcrystal_common::data::MapGrid;
use rustcrystal_common::protocol::{
    self, CharacterStatsView, ClientMagicView, ClientMessage, MapInfoPacket, ObjectItemPacket,
    SelectInfo, ServerMessage, UserItemView,
};
use rustcrystal_common::ui::install_chinese_font;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

struct NetClient {
    outbound: Sender<Vec<u8>>,
    inbound: Receiver<Result<ServerMessage, String>>,
}

impl NetClient {
    fn connect(host: &str, port: u16) -> Result<Self, String> {
        let mut stream = TcpStream::connect((host, port))
            .map_err(|e| format!("连接 {host}:{port} 失败：{e}"))?;
        stream.set_nodelay(true).ok();
        let mut reader = stream.try_clone().map_err(|e| e.to_string())?;
        let (outbound, outgoing_rx) = mpsc::channel::<Vec<u8>>();
        let (inbound_tx, inbound) = mpsc::channel::<Result<ServerMessage, String>>();

        thread::spawn(move || {
            for bytes in outgoing_rx {
                if stream.write_all(&bytes).is_err() {
                    break;
                }
            }
        });
        thread::spawn(move || {
            let mut buffer = Vec::new();
            let mut chunk = [0u8; 8192];
            loop {
                match reader.read(&mut chunk) {
                    Ok(0) => {
                        let _ = inbound_tx.send(Err("服务器已关闭连接".into()));
                        break;
                    }
                    Ok(n) => {
                        buffer.extend_from_slice(&chunk[..n]);
                        let frames = match protocol::take_frames(&mut buffer) {
                            Ok(frames) => frames,
                            Err(e) => {
                                let _ = inbound_tx.send(Err(e));
                                break;
                            }
                        };
                        for (id, body) in frames {
                            match protocol::decode_server(id, &body) {
                                Ok(Some(message)) => {
                                    if inbound_tx.send(Ok(message)).is_err() {
                                        return;
                                    }
                                }
                                Ok(None) => {}
                                Err(e) => {
                                    let _ = inbound_tx.send(Err(format!("解析包 {id} 失败：{e}")));
                                }
                            }
                        }
                    }
                    Err(e) => {
                        let _ = inbound_tx.send(Err(format!("读包失败：{e}")));
                        break;
                    }
                }
            }
        });
        Ok(Self { outbound, inbound })
    }

    fn send(&self, message: ClientMessage) {
        let _ = self.outbound.send(message.encode());
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Screen {
    Login,
    Select,
    Game,
}

#[derive(Default)]
struct GameState {
    map_title: String,
    map_file: String,
    grid: Option<MapGrid>,
    x: i32,
    y: i32,
    direction: u8,
    object_id: u32,
    name: String,
    level: u16,
    hp: i32,
    mp: i32,
    others: HashMap<u32, OtherPlayer>,
    monsters: HashMap<u32, MonsterView>,
    npcs: HashMap<u32, NpcView>,
    effects: Vec<DamageEffect>,
    exp: i64,
    gold: u32,
    target: Option<u32>,
    chat: Vec<String>,
    inventory: Vec<UserItemView>,
    equipment: Vec<Option<(u8, UserItemView)>>,
    magics: Vec<ClientMagicView>,
    ground_items: HashMap<u32, ObjectItemPacket>,
    ground_gold: HashMap<u32, (u32, i32, i32)>,
    stats: Option<CharacterStatsView>,
    buffs: Vec<(String, Instant)>,
    selected_item: Option<u64>,
    npc_dialog: Option<NpcDialog>,
    last_npc_object_id: Option<u32>,
}

#[derive(Clone, Debug)]
struct NpcDialog {
    object_id: u32,
    lines: Vec<String>,
}

#[derive(Clone, Debug)]
struct DialogPart {
    text: String,
    key: Option<String>,
}

#[derive(Clone)]
struct MonsterView {
    name: String,
    x: i32,
    y: i32,
    hp: i32,
    max_hp: i32,
    buffs: Vec<u8>,
}

#[derive(Clone)]
struct NpcView {
    name: String,
    x: i32,
    y: i32,
}

struct DamageEffect {
    x: i32,
    y: i32,
    text: String,
    at: Instant,
}

#[derive(Clone)]
struct OtherPlayer {
    name: String,
    x: i32,
    y: i32,
    direction: u8,
}

impl Default for OtherPlayer {
    fn default() -> Self {
        Self { name: String::new(), x: 0, y: 0, direction: 0 }
    }
}

struct ClientApp {
    host: String,
    port: u16,
    maps_dir: PathBuf,
    account: String,
    password: String,
    nonce: String,
    status: String,
    screen: Screen,
    characters: Vec<SelectInfo>,
    selected: Option<i32>,
    new_name: String,
    gender: u8,
    class_id: u8,
    chat_input: String,
    show_bag: bool,
    game: GameState,
    net: Option<NetClient>,
}

impl ClientApp {
    fn new(host: String, port: u16, maps_dir: PathBuf) -> Self {
        Self {
            host,
            port,
            maps_dir,
            account: String::new(),
            password: String::new(),
            nonce: String::new(),
            status: "填写账号密码后连接服务端".into(),
            screen: Screen::Login,
            characters: Vec::new(),
            selected: None,
            new_name: String::new(),
            gender: 0,
            class_id: 0,
            chat_input: String::new(),
            show_bag: false,
            game: GameState::default(),
            net: None,
        }
    }

    fn send(&self, message: ClientMessage) {
        if let Some(net) = &self.net {
            net.send(message);
        }
    }

    fn apply_map_info(&mut self, info: &MapInfoPacket, x: i32, y: i32, direction: u8) {
        self.game.monsters.clear();
        self.game.npcs.clear();
        self.game.ground_items.clear();
        self.game.ground_gold.clear();
        self.game.effects.clear();
        self.game.others.clear();
        self.game.target = None;
        self.game.npc_dialog = None;
        self.game.map_title = info.title.clone();
        self.game.map_file = info.file_name.clone();
        self.game.x = x;
        self.game.y = y;
        self.game.direction = direction;
        self.game.grid = match rustcrystal_common::data::load_map_grid(&self.maps_dir, &info.file_name) {
            Ok(grid) => Some(grid),
            Err(e) => {
                self.status = format!("地图 {} 加载失败：{e}", info.file_name);
                None
            }
        };
        self.status = format!("已进入地图「{}」", self.game.map_title);
    }

    fn login(&mut self) {
        if self.account.trim().is_empty() || self.password.is_empty() {
            self.status = "请输入账号和密码".into();
            return;
        }
        match NetClient::connect(&self.host, self.port) {
            Ok(net) => {
                self.net = Some(net);
                self.status = format!("正在连接 {}:{}…", self.host, self.port);
            }
            Err(e) => self.status = e,
        }
    }

    fn handle_event(&mut self, event: Result<ServerMessage, String>) {
        let message = match event {
            Ok(message) => message,
            Err(e) => {
                self.status = e;
                self.net = None;
                return;
            }
        };
        match message {
            ServerMessage::Connected { nonce } => {
                self.nonce = nonce;
                // 原客户端会发自身 exe 的 MD5；Rust 服务端不做版本校验，
                // 这里发送固定长度的握手值即可完成同样的流程。
                self.send(ClientMessage::ClientVersion { hash: vec![0x52; 16] });
                self.status = "已连接，正在握手".into();
            }
            ServerMessage::ClientVersion { result } => {
                if result == 1 {
                    self.send(ClientMessage::Login {
                        account: self.account.clone(),
                        password: self.password.clone(),
                        nonce: self.nonce.clone(),
                    });
                    self.status = "握手完成，正在登录".into();
                } else {
                    self.status = "客户端版本不被接受".into();
                }
            }
            ServerMessage::Login { result } => {
                self.status = match result {
                    0 => "登录已被服务端禁用".into(),
                    1 => "账号格式不合法".into(),
                    2 => "密码格式不合法".into(),
                    4 => "账号或密码错误".into(),
                    5 => "需要先修改密码".into(),
                    other => format!("登录失败（结果码 {other}）"),
                };
            }
            ServerMessage::LoginSuccess { characters } => {
                self.characters = characters;
                self.selected = self.characters.first().map(|c| c.index);
                self.screen = Screen::Select;
                self.status = format!("登录成功，共 {} 个角色", self.characters.len());
            }
            ServerMessage::NewCharacterSuccess { info } => {
                self.characters.push(info.clone());
                self.selected = Some(info.index);
                self.new_name.clear();
                self.status = format!("角色 {} 创建成功", info.name);
            }
            ServerMessage::NewCharacter { result } => {
                self.status = format!("创建角色失败（结果码 {result}）");
            }
            ServerMessage::DeleteCharacterSuccess { index } => {
                self.characters.retain(|c| c.index != index);
                self.selected = self.characters.first().map(|c| c.index);
                self.status = "角色已删除".into();
            }
            ServerMessage::StartGame { result, .. } => {
                if result == 4 {
                    self.screen = Screen::Game;
                    self.status = "正在进入地图…".into();
                } else {
                    self.status = format!("进入游戏失败（结果码 {result}）");
                }
            }
            ServerMessage::MapInformation(info) => {
                let (x, y, direction) = (self.game.x, self.game.y, self.game.direction);
                self.apply_map_info(&info, x, y, direction);
            }
            ServerMessage::MapChanged { info, x, y, direction } => {
                self.apply_map_info(&info, x, y, direction);
                self.game.chat.push(format!("传送到地图「{}」", info.title));
            }
            ServerMessage::UserInformation(info) => {
                self.game.object_id = info.object_id;
                self.game.name = info.name;
                self.game.level = info.level;
                self.game.hp = info.hp;
                self.game.mp = info.mp;
                self.game.x = info.x;
                self.game.y = info.y;
                self.game.direction = info.direction;
                self.game.gold = info.gold;
            }
            ServerMessage::UserLocation { x, y, direction } => {
                self.game.x = x;
                self.game.y = y;
                self.game.direction = direction;
            }
            ServerMessage::ObjectPlayer(info) => {
                self.game.others.insert(info.object_id, OtherPlayer {
                    name: info.name,
                    x: info.x,
                    y: info.y,
                    direction: info.direction,
                });
            }
            ServerMessage::ObjectWalk { object_id, x, y, direction }
            | ServerMessage::ObjectRun { object_id, x, y, direction } => {
                if let Some(other) = self.game.others.get_mut(&object_id) {
                    other.x = x;
                    other.y = y;
                    other.direction = direction;
                }
            }
            ServerMessage::ObjectTurn { object_id, direction } => {
                if let Some(other) = self.game.others.get_mut(&object_id) {
                    other.direction = direction;
                }
            }
            ServerMessage::ObjectRemove { object_id } => {
                self.game.others.remove(&object_id);
                self.game.monsters.remove(&object_id);
                self.game.npcs.remove(&object_id);
                self.game.ground_items.remove(&object_id);
                self.game.ground_gold.remove(&object_id);
                if self.game.target == Some(object_id) {
                    self.game.target = None;
                }
            }
            ServerMessage::Chat { message, .. } => {
                self.game.chat.push(message);
                if self.game.chat.len() > 100 {
                    self.game.chat.remove(0);
                }
            }
            ServerMessage::ObjectMonster(info) => {
                let entry = self.game.monsters.entry(info.object_id).or_insert_with(|| MonsterView {
                    name: info.name.clone(),
                    x: info.x,
                    y: info.y,
                    hp: 1,
                    max_hp: 1,
                    buffs: Vec::new(),
                });
                entry.name = info.name;
                entry.x = info.x;
                entry.y = info.y;
                entry.buffs = info.buffs;
                if !info.dead {
                    entry.max_hp = entry.max_hp.max(1);
                }
            }
            ServerMessage::ObjectNpc(info) => {
                self.game.npcs.insert(info.object_id, NpcView {
                    name: info.name, x: info.x, y: info.y,
                });
            }
            ServerMessage::ObjectAttack { .. } => {}
            ServerMessage::Struck { .. } => {}
            ServerMessage::ObjectStruck { .. } => {}
            ServerMessage::DamageIndicator { damage, kind, object_id } => {
                let label = if kind == 1 { "MISS".to_string() } else { format!("-{damage}") };
                if let Some(monster) = self.game.monsters.get_mut(&object_id) {
                    monster.hp -= damage;
                    self.game.effects.push(DamageEffect {
                        x: monster.x, y: monster.y, text: label, at: Instant::now(),
                    });
                } else if object_id == self.game.object_id {
                    self.game.hp -= damage;
                    self.game.effects.push(DamageEffect {
                        x: self.game.x, y: self.game.y, text: label, at: Instant::now(),
                    });
                }
                if self.game.effects.len() > 40 {
                    self.game.effects.remove(0);
                }
            }
            ServerMessage::HealthChanged { hp, mp } => {
                self.game.hp = hp;
                self.game.mp = mp;
            }
            ServerMessage::Death => {
                self.game.chat.push("你阵亡了，已在出生点复活".into());
            }
            ServerMessage::ObjectDied { object_id, .. } => {
                self.game.monsters.remove(&object_id);
                self.game.npcs.remove(&object_id);
                if self.game.target == Some(object_id) {
                    self.game.target = None;
                }
            }
            ServerMessage::GainExperience { amount } => {
                self.game.exp += amount as i64;
                self.game.chat.push(format!("获得 {amount} 点经验"));
            }
            ServerMessage::NpcResponse { lines } => {
                if lines.is_empty() {
                    self.game.npc_dialog = None;
                } else {
                    let object_id = self.game.last_npc_object_id.unwrap_or(0);
                    self.game.npc_dialog = Some(NpcDialog { object_id, lines: lines.clone() });
                    for line in lines {
                        self.game.chat.push(line);
                    }
                }
            }
            ServerMessage::NewItemInfo(_) => {}
            ServerMessage::GainedItem(item) => {
                // 堆叠则累加数量，否则新增一格。
                if let Some(slot) = self.game.inventory.iter_mut()
                    .find(|v| v.item_index == item.item_index && item.count > 1)
                {
                    slot.count = slot.count.max(item.count);
                } else {
                    self.game.inventory.push(item.clone());
                }
            }
            ServerMessage::DeleteItem { unique_id, count } => {
                if let Some(slot) = self.game.inventory.iter_mut().find(|v| v.unique_id == unique_id) {
                    slot.count = slot.count.saturating_sub(count);
                }
                self.game.inventory.retain(|v| v.count > 0);
                if self.game.selected_item == Some(unique_id) {
                    self.game.selected_item = None;
                }
            }
            ServerMessage::EquipResult { unique_id, slot, success } => {
                if success {
                    if let Some(pos) = self.game.inventory.iter().position(|v| v.unique_id == unique_id) {
                        let item = self.game.inventory.remove(pos);
                        while self.game.equipment.len() <= slot as usize {
                            self.game.equipment.push(None);
                        }
                        self.game.equipment[slot as usize] = Some((slot, item));
                        self.game.selected_item = None;
                    }
                } else {
                    if let Some(slot_entry) = self.game.equipment.get_mut(slot as usize) {
                        if let Some((_, item)) = slot_entry.take() {
                            self.game.inventory.push(item);
                        }
                    }
                }
            }
            ServerMessage::NewMagic(magic) => {
                if !self.game.magics.iter().any(|m| m.spell == magic.spell) {
                    self.game.magics.push(magic);
                }
            }
            ServerMessage::ObjectItem(item) => {
                self.game.ground_items.insert(item.object_id, item);
            }
            ServerMessage::ObjectGold { object_id, amount, x, y } => {
                self.game.ground_gold.insert(object_id, (amount, x, y));
            }
            ServerMessage::GainGold { amount, total } => {
                self.game.gold = total;
                self.game.chat.push(format!("拾取金币 {amount}，当前金币 {total}"));
            }
            ServerMessage::CharacterStats(stats) => {
                self.game.gold = stats.gold;
                self.game.stats = Some(stats);
            }
            ServerMessage::StatusEffect { target_id, effect, duration_secs, value } => {
                let label = match effect {
                    1 => format!("中毒 -{value}/跳"),
                    2 => format!("迅捷 +{value}"),
                    3 => format!("魔力 +{value}"),
                    4 => format!("护盾 +{value}"),
                    5 => format!("治疗 +{value}"),
                    6 => format!("吸血 +{value}"),
                    _ => format!("状态 {effect} +{value}"),
                };
                if target_id == self.game.object_id && duration_secs > 0 {
                    self.game.buffs.push((label.clone(), Instant::now() + Duration::from_secs(duration_secs as u64)));
                } else if let Some(monster) = self.game.monsters.get_mut(&target_id) {
                    if !monster.buffs.contains(&effect) { monster.buffs.push(effect); }
                }
                self.game.effects.push(DamageEffect {
                    x: if target_id == self.game.object_id { self.game.x } else {
                        self.game.monsters.get(&target_id).map(|m| m.x).unwrap_or(self.game.x)
                    },
                    y: if target_id == self.game.object_id { self.game.y } else {
                        self.game.monsters.get(&target_id).map(|m| m.y).unwrap_or(self.game.y)
                    },
                    text: label,
                    at: Instant::now(),
                });
            }
            ServerMessage::MagicCast { .. } | ServerMessage::ObjectMagic { .. } => {
                // 特效由 DamageIndicator 统一呈现。
            }
            ServerMessage::KeepAlive { time } => {
                self.send(ClientMessage::KeepAlive { time });
            }
            ServerMessage::Disconnect { reason } => {
                self.status = format!("服务端断开连接（原因码 {reason}）");
                self.net = None;
                self.screen = Screen::Login;
            }
            _ => {}
        }
    }
}

impl eframe::App for ClientApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let mut events = Vec::new();
        if let Some(net) = &self.net {
            for _ in 0..64 {
                match net.inbound.try_recv() {
                    Ok(event) => events.push(event),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        events.push(Err("连接线程已退出".into()));
                        break;
                    }
                }
            }
        }
        for event in events {
            self.handle_event(event);
        }

        egui::TopBottomPanel::top("client_toolbar").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.heading("RustCrystal 客户端");
                ui.separator();
                ui.label(format!("服务端 {}:{}", self.host, self.port));
                ui.label(&self.status);
                if self.net.is_some() && ui.button("断开").clicked() {
                    self.net = None;
                    self.screen = Screen::Login;
                    self.status = "已断开".into();
                }
            });
        });

        match self.screen {
            Screen::Login => self.login_ui(ctx),
            Screen::Select => self.select_ui(ctx),
            Screen::Game => self.game_ui(ctx),
        }
    }
}

impl ClientApp {
    fn login_ui(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(90.0);
                ui.heading("登录游戏");
                ui.add_space(18.0);
            });
            ui.vertical_centered(|ui| {
                egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(32, 24))
                    .fill(egui::Color32::from_gray(28))
                    .corner_radius(8.0)
                    .show(ui, |ui| {
                        egui::Grid::new("login_grid").show(ui, |ui| {
                            ui.label("账号");
                            ui.add(egui::TextEdit::singleline(&mut self.account).desired_width(220.0));
                            ui.end_row();
                            ui.label("密码");
                            ui.add(egui::TextEdit::singleline(&mut self.password).password(true).desired_width(220.0));
                            ui.end_row();
                        });
                        ui.add_space(12.0);
                        if ui.button("连接并登录").clicked() {
                            self.login();
                        }
                        ui.add_space(8.0);
                        ui.small("首次登录会自动创建演示账号（仅用于本地联调）");
                    });
            });
        });
    }

    fn select_ui(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                ui.heading("选择角色");
                ui.add_space(10.0);
            });
            ui.horizontal(|ui| {
                ui.label("角色名");
                ui.add(egui::TextEdit::singleline(&mut self.new_name).desired_width(180.0));
                ui.label("性别");
                ui.add(egui::DragValue::new(&mut self.gender).range(0..=1));
                ui.label("职业");
                ui.add(egui::DragValue::new(&mut self.class_id).range(0..=4));
                if ui.button("创建角色").clicked() {
                    if !self.new_name.trim().is_empty() {
                        self.send(ClientMessage::NewCharacter {
                            name: self.new_name.trim().to_string(),
                            gender: self.gender,
                            class_id: self.class_id,
                        });
                    }
                }
            });
            ui.add_space(12.0);
            egui::Grid::new("chars_grid").striped(true).show(ui, |ui| {
                ui.strong(""); ui.strong("名称"); ui.strong("等级"); ui.strong("职业"); ui.strong("性别"); ui.end_row();
                for character in &self.characters {
                    ui.radio_value(&mut self.selected, Some(character.index), "");
                    ui.label(&character.name);
                    ui.label(character.level.to_string());
                    ui.label(class_name(character.class_id));
                    ui.label(if character.gender == 0 { "男" } else { "女" });
                    ui.end_row();
                }
            });
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                if ui.button("进入游戏").clicked() {
                    if let Some(index) = self.selected {
                        self.send(ClientMessage::StartGame { index });
                    } else {
                        self.status = "请先选择或创建角色".into();
                    }
                }
                if ui.button("返回登录").clicked() {
                    self.net = None;
                    self.screen = Screen::Login;
                }
            });
        });
    }

    fn game_ui(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        self.game.buffs.retain(|(_, until)| *until > now);
        // 键盘移动：方向键与 WASD 都可以；空格攻击当前朝向。
        let mut move_dir = None;
        let mut attack_dir = None;
        let mut skill_slot = None;
        let facing = self.game.direction;
        ctx.input_mut(|input| {
            let keys = [
                (egui::Key::ArrowUp, 0u8), (egui::Key::W, 0u8),
                (egui::Key::ArrowRight, 2), (egui::Key::D, 2),
                (egui::Key::ArrowDown, 4), (egui::Key::S, 4),
                (egui::Key::ArrowLeft, 6), (egui::Key::A, 6),
            ];
            for (key, direction) in keys {
                if input.consume_key(egui::Modifiers::NONE, key) {
                    move_dir = Some(direction);
                    break;
                }
            }
            if input.consume_key(egui::Modifiers::NONE, egui::Key::Space) {
                attack_dir = Some(facing);
            }
            for (i, key) in [
                egui::Key::Num1, egui::Key::Num2, egui::Key::Num3, egui::Key::Num4,
                egui::Key::Num5, egui::Key::Num6, egui::Key::Num7, egui::Key::Num8,
            ].iter().enumerate() {
                if input.consume_key(egui::Modifiers::NONE, *key) {
                    skill_slot = Some(i);
                    break;
                }
            }
        });
        if let Some(direction) = move_dir {
            self.game.direction = direction;
            self.send(ClientMessage::Walk { direction });
        }
        if let Some(direction) = attack_dir {
            self.send(ClientMessage::Attack { direction, spell: 0 });
        }
        if let Some(slot) = skill_slot {
            if let Some(magic) = self.game.magics.get(slot).cloned() {
                let target = self.game.target.unwrap_or(0);
                self.send(ClientMessage::Magic { spell: magic.spell, direction: facing, target_id: target });
            }
        }

        egui::SidePanel::left("game_side").default_width(260.0).show(ctx, |ui| {
            ui.heading(&self.game.name);
            ui.label(format!("地图：{}（{}）", self.game.map_title, self.game.map_file));
            ui.label(format!("坐标：{}, {}", self.game.x, self.game.y));
            ui.label(format!("等级：{}  HP：{}  MP：{}  经验：{}",
                self.game.level, self.game.hp, self.game.mp, self.game.exp));
            ui.label(format!("金币：{}  背包：{} 格  技能：{} 个",
                self.game.gold, self.game.inventory.len(), self.game.magics.len()));
            if let Some(stats) = &self.game.stats {
                ui.label(format!("生命上限 {}  魔法上限 {}  攻击 {}-{}  魔法 {}-{}",
                    stats.max_hp, stats.max_mp, stats.min_dc, stats.max_dc,
                    stats.min_mc, stats.max_mc));
                ui.label(format!("防御 {}-{}  幸运 {}  暴击 {}%  吸血 {}%",
                    stats.min_ac, stats.max_ac, stats.luck, stats.crit, stats.lifesteal));
            }
            if !self.game.buffs.is_empty() {
                ui.label(format!("状态：{}", self.game.buffs.iter()
                    .map(|(label, _)| label.as_str()).collect::<Vec<_>>().join("、")));
            }
            ui.label(format!("附近玩家 {} / 怪物 {} / NPC {} / 地面物品 {}",
                self.game.others.len(), self.game.monsters.len(), self.game.npcs.len(),
                self.game.ground_items.len()));
            if let Some(target) = self.game.target {
                if let Some(monster) = self.game.monsters.get(&target) {
                    ui.label(format!("目标：{}  HP {}", monster.name, monster.hp));
                }
            }
            for other in self.game.others.values() {
                ui.small(format!("· {} ({}, {})", other.name, other.x, other.y));
            }
            ui.separator();
            ui.heading("聊天");
            egui::ScrollArea::vertical().show(ui, |ui| {
                for line in &self.game.chat {
                    ui.label(line);
                }
            });
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.chat_input).desired_width(170.0));
                if ui.button("发送").clicked() && !self.chat_input.is_empty() {
                    self.send(ClientMessage::Chat { message: self.chat_input.clone() });
                    self.chat_input.clear();
                }
            });
            ui.separator();
            ui.toggle_value(&mut self.show_bag, "背包 / 技能 (B)");
            if ui.button("返回登录").clicked() {
                self.net = None;
                self.screen = Screen::Login;
            }
        });

        // B 键切换背包窗口。
        if ctx.input(|i| i.key_pressed(egui::Key::B)) {
            self.show_bag = !self.show_bag;
        }
        if self.show_bag {
            egui::Window::new("背包与技能")
                .default_width(420.0)
                .show(ctx, |ui| {
                    ui.heading("背包");
                    egui::Grid::new("inventory_grid").num_columns(5).spacing([4.0, 4.0]).show(ui, |ui| {
                        for item in &self.game.inventory {
                            let selected = self.game.selected_item == Some(item.unique_id);
                            let label = if item.count > 1 {
                                format!("{}\n×{}", item.name, item.count)
                            } else {
                                item.name.clone()
                            };
                            if ui.selectable_label(selected, label).clicked() {
                                self.game.selected_item = Some(item.unique_id);
                            }
                        }
                    });
                    if let Some(uid) = self.game.selected_item {
                        if let Some(item) = self.game.inventory.iter().find(|v| v.unique_id == uid).cloned() {
                            ui.separator();
                            ui.label(format!("选中：{}（图标 {}）", item.name, item.image));
                            ui.horizontal(|ui| {
                                if ui.button("使用").clicked() {
                                    self.send(ClientMessage::UseItem { unique_id: uid });
                                }
                                if ui.button("装备").clicked() {
                                    let slot = item_slot_hint(&item.name);
                                    self.send(ClientMessage::EquipItem { unique_id: uid, slot });
                                }
                                if ui.button("丢弃").clicked() {
                                    self.send(ClientMessage::DropItem { unique_id: uid, count: item.count });
                                }
                            });
                        }
                    }
                    ui.separator();
                    ui.heading("装备栏");
                    let slot_names = ["武器", "衣服", "头盔", "火把", "项链", "手镯L", "手镯R", "戒指L", "戒指R", "护符", "腰带", "鞋子", "宝石", "坐骑"];
                    egui::Grid::new("equipment_grid").num_columns(2).show(ui, |ui| {
                        for (i, name) in slot_names.iter().enumerate() {
                            let text = self.game.equipment.get(i).and_then(|v| v.as_ref())
                                .map(|(_, item)| item.name.clone())
                                .unwrap_or_else(|| "—".into());
                            ui.label(format!("{name}：{text}"));
                            if i % 2 == 1 { ui.end_row(); }
                        }
                    });
                    ui.horizontal(|ui| {
                        let slot = self.game.selected_item.and_then(|uid| {
                            self.game.equipment.iter().position(|v| v.as_ref().map(|(_, i)| i.unique_id) == Some(uid))
                        });
                        if let Some(s) = slot {
                            if ui.button("卸下选中装备").clicked() {
                                self.send(ClientMessage::RemoveItem { slot: s as u8 });
                            }
                        }
                    });
                    ui.separator();
                    ui.heading("技能（数字键 1-8 施放）");
                    egui::Grid::new("magic_grid").num_columns(4).show(ui, |ui| {
                        for (i, magic) in self.game.magics.iter().enumerate() {
                            let idx = i + 1;
                            let effect = magic_effect_label(magic.spell);
                            if ui.button(format!("{} [{}] Lv{}\n{} · {}", magic.name, idx,
                                magic.level, magic.base_cost, effect)).clicked() {
                                let target = self.game.target.unwrap_or(0);
                                self.send(ClientMessage::Magic {
                                    spell: magic.spell, direction: self.game.direction, target_id: target,
                                });
                            }
                            if i % 4 == 3 { ui.end_row(); }
                        }
                    });
                });
        }

        let dialog = self.game.npc_dialog.clone();
        if let Some(dialog) = dialog {
            egui::Window::new("NPC 对话")
                .default_width(420.0)
                .show(ctx, |ui| {
                    let mut clicked_keys = Vec::new();
                    for line in &dialog.lines {
                        for part in dialog_parts(line) {
                            match part.key {
                                Some(key) => {
                                    if ui.button(part.text).clicked() {
                                        clicked_keys.push(key);
                                    }
                                }
                                None => {
                                    if !part.text.is_empty() {
                                        ui.label(part.text);
                                    }
                                }
                            }
                        }
                    }
                    ui.separator();
                    if ui.button("关闭").clicked() {
                        clicked_keys.push("@exit".into());
                    }
                    for key in clicked_keys {
                        if key.eq_ignore_ascii_case("@exit") {
                            self.game.npc_dialog = None;
                        }
                        self.send(ClientMessage::CallNpc {
                            object_id: dialog.object_id,
                            key,
                        });
                    }
                });
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading(format!("「{}」— WASD/方向键移动，空格或点击怪物攻击，点击 NPC 对话", self.game.map_title));
            ui.add_space(6.0);
            let width = ui.available_width().min(920.0);
            let height = ui.available_height().min(640.0);
            let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 0.0, egui::Color32::from_gray(18));

            let Some(grid) = &self.game.grid else {
                painter.text(rect.center(), egui::Align2::CENTER_CENTER,
                    "地图数据尚未加载", egui::FontId::proportional(20.0), egui::Color32::LIGHT_GRAY);
                return;
            };

            let cell = 22.0f32;
            let cols = (width / cell).floor() as i32;
            let rows = (height / cell).floor() as i32;
            let half_x = cols / 2;
            let half_y = rows / 2;
            for dy in -half_y..=half_y {
                for dx in -half_x..=half_x {
                    let x = self.game.x + dx;
                    let y = self.game.y + dy;
                    if !grid.in_bounds(x, y) {
                        continue;
                    }
                    let px = rect.left() + (dx + half_x) as f32 * cell;
                    let py = rect.top() + (dy + half_y) as f32 * cell;
                    let tile = egui::Rect::from_min_size(egui::pos2(px, py), egui::vec2(cell - 1.0, cell - 1.0));
                    let color = if grid.is_walkable(x, y) {
                        egui::Color32::from_rgb(52, 74, 62)
                    } else {
                        egui::Color32::from_rgb(96, 86, 74)
                    };
                    painter.rect_filled(tile, 0.0, color);
                }
            }

            for other in self.game.others.values() {
                if (other.x - self.game.x).abs() > half_x || (other.y - self.game.y).abs() > half_y {
                    continue;
                }
                let px = rect.left() + (other.x - self.game.x + half_x) as f32 * cell;
                let py = rect.top() + (other.y - self.game.y + half_y) as f32 * cell;
                painter.rect_filled(
                    egui::Rect::from_min_size(egui::pos2(px + 3.0, py + 2.0), egui::vec2(cell - 7.0, cell - 5.0)),
                    3.0, egui::Color32::from_rgb(90, 150, 230));
            }

            let (camera_x, camera_y) = (self.game.x, self.game.y);
            let visible = |x: i32, y: i32| {
                (x - camera_x).abs() <= half_x && (y - camera_y).abs() <= half_y
            };
            let screen_pos = |x: i32, y: i32| -> egui::Pos2 {
                rect.left_top() + egui::vec2(
                    (x - camera_x + half_x) as f32 * cell,
                    (y - camera_y + half_y) as f32 * cell,
                )
            };

            for npc in self.game.npcs.values() {
                if !visible(npc.x, npc.y) { continue; }
                let pos = screen_pos(npc.x, npc.y);
                painter.rect_filled(
                    egui::Rect::from_min_size(pos + egui::vec2(2.0, 2.0), egui::vec2(cell - 5.0, cell - 5.0)),
                    3.0, egui::Color32::from_rgb(60, 190, 180),
                );
                painter.text(pos + egui::vec2(0.0, -14.0), egui::Align2::LEFT_TOP,
                    npc.name.clone(), egui::FontId::proportional(11.0), egui::Color32::from_rgb(180, 240, 230));
            }

            for monster in self.game.monsters.values() {
                if !visible(monster.x, monster.y) { continue; }
                let pos = screen_pos(monster.x, monster.y);
                painter.rect_filled(
                    egui::Rect::from_min_size(pos + egui::vec2(2.0, 2.0), egui::vec2(cell - 5.0, cell - 5.0)),
                    2.0, egui::Color32::from_rgb(200, 100, 60),
                );
                let ratio = if monster.max_hp > 0 {
                    (monster.hp.max(0) as f32 / monster.max_hp as f32).min(1.0)
                } else { 0.0 };
                painter.rect_filled(
                    egui::Rect::from_min_size(pos + egui::vec2(2.0, cell - 3.0), egui::vec2((cell - 5.0) * ratio, 3.0)),
                    0.0, egui::Color32::from_rgb(110, 230, 100),
                );
                let buff_text = if monster.buffs.is_empty() { String::new() } else {
                    format!(" [{}]", monster.buffs.iter().map(|b| match b {
                        1 => "毒", 2 => "麻", 3 => "冰", _ => "?",
                    }).collect::<String>())
                };
                painter.text(pos + egui::vec2(0.0, -13.0), egui::Align2::LEFT_TOP,
                    format!("{} {}{}", monster.name, monster.hp, buff_text),
                    egui::FontId::proportional(10.0), egui::Color32::from_rgb(255, 210, 170));
            }

            // 地面金币：亮金色钱堆，点击拾取。
            for (amount, gx, gy) in self.game.ground_gold.values() {
                if !visible(*gx, *gy) { continue; }
                let pos = screen_pos(*gx, *gy) + egui::vec2(cell * 0.5, cell * 0.5);
                painter.circle_filled(pos, cell * 0.24, egui::Color32::from_rgb(255, 215, 60));
                painter.text(pos + egui::vec2(0.0, -cell * 0.55), egui::Align2::CENTER_BOTTOM,
                    format!("金币×{amount}"), egui::FontId::proportional(10.0),
                    egui::Color32::from_rgb(255, 225, 100));
            }

            // 地面掉落物：金色菱形 + 名称，点击查看即拾取。
            for item in self.game.ground_items.values() {
                if !visible(item.x, item.y) { continue; }
                let pos = screen_pos(item.x, item.y) + egui::vec2(cell * 0.5, cell * 0.5);
                let color = if item.from_monster {
                    egui::Color32::from_rgb(255, 200, 60)
                } else {
                    egui::Color32::from_rgb(180, 200, 230)
                };
                painter.rect_filled(
                    egui::Rect::from_center_size(pos, egui::vec2(cell * 0.45, cell * 0.45)),
                    2.0, color,
                );
                painter.text(pos + egui::vec2(0.0, -cell * 0.55), egui::Align2::CENTER_BOTTOM,
                    item.name.clone(), egui::FontId::proportional(10.0), color);
            }

            self.game.effects.retain(|effect| effect.at.elapsed() < Duration::from_millis(900));
            for effect in &self.game.effects {
                if !visible(effect.x, effect.y) { continue; }
                let pos = screen_pos(effect.x, effect.y);
                let age = effect.at.elapsed().as_secs_f32().min(0.9);
                painter.text(pos + egui::vec2(0.0, -age * 28.0), egui::Align2::LEFT_TOP,
                    effect.text.clone(), egui::FontId::proportional(14.0),
                    egui::Color32::from_rgb(255, 230, 90));
            }

            if response.clicked() {
                if let Some(point) = response.interact_pointer_pos() {
                    let local = point - rect.left_top();
                    let tx = self.game.x + (local.x / cell) as i32 - half_x;
                    let ty = self.game.y + (local.y / cell) as i32 - half_y;
                    let npc_id = self.game.npcs.iter()
                        .find(|(_, n)| n.x == tx && n.y == ty)
                        .map(|(id, _)| *id);
                    if let Some(id) = npc_id {
                        self.game.last_npc_object_id = Some(id);
                        self.send(ClientMessage::CallNpc { object_id: id, key: "@main".into() });
                    } else {
                        let gold = self.game.ground_gold.iter()
                            .find(|(_, (_, gx, gy))| *gx == tx && *gy == ty)
                            .map(|(id, _)| *id);
                        if let Some(id) = gold {
                            self.send(ClientMessage::PickUp { object_id: id });
                            return;
                        }
                        let ground = self.game.ground_items.iter()
                            .find(|(_, item)| item.x == tx && item.y == ty)
                            .map(|(id, _)| *id);
                        if let Some(id) = ground {
                            self.send(ClientMessage::PickUp { object_id: id });
                            return;
                        }
                        let target = self.game.monsters.iter()
                            .filter(|(_, m)| (m.x - tx).abs() <= 2 && (m.y - ty).abs() <= 2)
                            .min_by_key(|(_, m)| (m.x - tx).abs() + (m.y - ty).abs())
                            .map(|(id, m)| (*id, m.x, m.y));
                        if let Some((id, mx, my)) = target {
                            let dx = mx - self.game.x;
                            let dy = my - self.game.y;
                            let direction = if dx.abs() >= dy.abs() {
                                if dx >= 0 { 2 } else { 6 }
                            } else if dy >= 0 { 4 } else { 0 };
                            self.game.direction = direction;
                            self.game.target = Some(id);
                            self.send(ClientMessage::Attack { direction, spell: 0 });
                        }
                    }
                }
            }

            let center = rect.left_center() + egui::vec2(half_x as f32 * cell + cell / 2.0, 0.0)
                + egui::vec2(0.0, half_y as f32 * cell - cell / 2.0);
            painter.circle_filled(center, cell * 0.38, egui::Color32::from_rgb(240, 80, 70));
            painter.text(
                rect.left_top() + egui::vec2(12.0, 12.0),
                egui::Align2::LEFT_TOP,
                format!("{}  ({}, {})", self.game.name, self.game.x, self.game.y),
                egui::FontId::proportional(16.0),
                egui::Color32::WHITE,
            );
        });
    }
}

/// 把 Crystal 的 `<显示文字/@KEY>` 拆成可点击按钮和普通文本。
fn dialog_parts(line: &str) -> Vec<DialogPart> {
    let mut parts = Vec::new();
    let mut rest = line;
    while let Some(start) = rest.find('<') {
        let before = rest[..start].trim_end_matches('\\').trim();
        if !before.is_empty() {
            parts.push(DialogPart { text: before.to_string(), key: None });
        }
        let after = &rest[start + 1..];
        let Some(end) = after.find('>') else {
            break;
        };
        let inner = &after[..end];
        let (text, key) = if let Some(pos) = inner.find("/@") {
            let label = inner[..pos].trim().to_string();
            let key = inner[pos + 2..].trim().to_ascii_uppercase();
            (label, if key.is_empty() { None } else { Some(format!("@{key}")) })
        } else {
            (inner.trim().to_string(), None)
        };
        if !text.is_empty() {
            parts.push(DialogPart { text, key });
        }
        rest = &after[end + 1..];
    }
    let tail = rest.trim_end_matches('\\').trim();
    if !tail.is_empty() {
        parts.push(DialogPart { text: tail.to_string(), key: None });
    }
    parts
}

fn item_slot_hint(name: &str) -> u8 {
    if name.contains("盔甲") || name.contains("衣服") || name.contains("布衣") { 1 }
    else if name.contains("头盔") { 2 }
    else if name.contains("项链") { 4 }
    else if name.contains("手镯") { 5 }
    else if name.contains("戒指") { 7 }
    else if name.contains("腰带") { 10 }
    else if name.contains("鞋") { 11 }
    else if name.contains("宝石") { 12 }
    else { 0 } // 默认当作武器
}

/// 技能栏上标注专属效果，方便玩家区分治疗/召唤/控制/范围。
fn magic_effect_label(spell: u8) -> &'static str {
    match spell {
        61 => "治疗", 75 | 86 => "群疗",
        65 | 78 | 80 | 132 | 134 | 137 => "召唤",
        37 | 54 | 55 | 127 | 151 | 152 => "传送",
        12 | 43 | 51 | 77 | 84 | 93 | 95 | 129 | 131 | 139 | 141 => "增益",
        63 | 81 | 82 | 83 | 99 | 103 | 104 | 135 | 136 | 140 => "减益",
        34 | 38 | 42 | 46 | 49 | 50 | 52 | 53 | 97 | 98 | 106 | 124 | 138 | 154 | 155 => "范围",
        _ => "伤害",
    }
}

fn class_name(class_id: u8) -> &'static str {
    match class_id {
        0 => "战士",
        1 => "法师",
        2 => "道士",
        3 => "刺客",
        4 => "弓手",
        _ => "未知",
    }
}

fn parse_args() -> (String, u16, PathBuf) {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut host = "127.0.0.1".to_string();
    let mut port = 7000u16;
    let mut maps = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
        .join("Crystal").join("Build").join("Server").join("Release").join("Maps");
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--host" if i + 1 < args.len() => { host = args[i + 1].clone(); i += 2; }
            "--port" if i + 1 < args.len() => {
                port = args[i + 1].parse().unwrap_or(7000);
                i += 2;
            }
            "--maps" if i + 1 < args.len() => { maps = PathBuf::from(&args[i + 1]); i += 2; }
            _ => i += 1,
        }
    }
    (host, port, maps)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (host, port, maps) = parse_args();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1180.0, 780.0]),
        ..Default::default()
    };
    eframe::run_native(
        "RustCrystal 客户端",
        options,
        Box::new(move |cc| {
            install_chinese_font(&cc.egui_ctx);
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            Ok(Box::new(ClientApp::new(host.clone(), port, maps.clone())))
        }),
    )?;
    Ok(())
}
