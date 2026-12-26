//! TCP 监听与登录/选人/进游戏/移动/聊天的最小服务端流程。
//! 包 ID 与字段顺序沿用 Crystal，旧客户端也能走完握手与登录。

use crate::state::{
    hash_password, RuntimeState, SessionOutbox, Stage, SESSION_OUTBOX_CAPACITY,
};
use rustcrystal_common::data::{load_map_grid, MapGrid, MapInfoEntry};
use rustcrystal_common::protocol::{self, ClientMessage, ServerMessage};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

pub type SharedState = Arc<Mutex<RuntimeState>>;
pub type SharedLog = Arc<Mutex<Vec<String>>>;

pub fn push_log(logs: &SharedLog, message: impl Into<String>) {
    let mut guard = logs.lock().unwrap();
    guard.push(message.into());
    let excess = guard.len().saturating_sub(400);
    if excess > 0 {
        guard.drain(..excess);
    }
}

pub struct Runtime {
    pub state: SharedState,
    pub logs: SharedLog,
    pub maps: Arc<Vec<MapInfoEntry>>,
    stop: Arc<AtomicBool>,
    listener: Option<TcpListener>,
    accept_thread: Option<JoinHandle<()>>,
    ai_thread: Option<JoinHandle<()>>,
}

impl Runtime {
    pub fn new(state: SharedState, logs: SharedLog, maps: Vec<MapInfoEntry>) -> Self {
        if let Ok(mut guard) = state.lock() {
            guard.maps = maps.clone();
        }
        Self {
            state,
            logs,
            maps: Arc::new(maps),
            stop: Arc::new(AtomicBool::new(false)),
            listener: None,
            accept_thread: None,
            ai_thread: None,
        }
    }

    pub fn running(&self) -> bool {
        self.accept_thread.is_some()
    }

    pub fn start(&mut self, ip: &str, port: u16) -> Result<String, String> {
        if self.running() {
            return Err("服务已经在运行".into());
        }
        let listener = TcpListener::bind((ip, port))
            .map_err(|e| format!("监听 {ip}:{port} 失败：{e}"))?;
        listener.set_nonblocking(true).ok();
        let address = listener.local_addr().map_err(|e| e.to_string())?;

        let clone = listener.try_clone().map_err(|e| e.to_string())?;
        let state = self.state.clone();
        let logs = self.logs.clone();
        let maps = self.maps.clone();
        let stop = self.stop.clone();
        stop.store(false, Ordering::SeqCst);

        self.listener = Some(listener);
        self.accept_thread = Some(thread::spawn(move || {
            // Windows 上 try_clone 出来的监听套接字不继承 nonblocking 标志，重设一次，
            // 否则 stop() 里的 join 会卡在 accept() 上。
            clone.set_nonblocking(true).ok();
            while !stop.load(Ordering::SeqCst) {
                match clone.accept() {
                    Ok((stream, addr)) => {
                        let session_state = state.clone();
                        let session_logs = logs.clone();
                        let session_maps = maps.clone();
                        let session_stop = stop.clone();
                        thread::spawn(move || {
                            serve_client(stream, addr, session_state, session_logs, session_maps, session_stop);
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(40));
                    }
                    Err(e) => {
                        push_log(&logs, format!("[网络] 接受连接失败：{e}"));
                        thread::sleep(Duration::from_millis(100));
                    }
                }
            }
            push_log(&logs, "[网络] 监听线程已退出");
        }));

        let ai_state = self.state.clone();
        let ai_logs = self.logs.clone();
        let ai_stop = self.stop.clone();
        self.ai_thread = Some(thread::spawn(move || {
            crate::world::ai_loop(ai_state, ai_logs, ai_stop);
        }));

        push_log(&self.logs, format!("[网络] 已监听 {address}，等待客户端连接"));
        push_log(&self.logs, "[世界] 怪物 AI 线程已启动");
        Ok(address.to_string())
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.accept_thread.take() {
            let _ = thread.join();
        }
        if let Some(thread) = self.ai_thread.take() {
            let _ = thread.join();
        }
        if let Some(listener) = self.listener.take() {
            drop(listener);
        }
        if let Ok(mut guard) = self.state.lock() {
            for session in guard.sessions.values() {
                let _ = session.tx.send(ServerMessage::Disconnect { reason: 0 }.encode());
            }
            // 先排空此前排队的异步保存，避免旧快照在下面同步写入刷怪进度后再覆盖它。
            guard.flush_persistence();
            // 停服前先落盘当前/已访问地图的 SAVETIME 刷怪进度（清空 worlds 就读不到了）。
            guard.save_respawn_saves();
            guard.sessions.clear();
            guard.grid = None;
            guard.world = crate::state::GameWorld::default();
            guard.worlds.clear();
            guard.grids.clear();
            guard.save();
            guard.flush_persistence();
        }
        push_log(&self.logs, "[网络] 服务已停止");
    }
}

pub(crate) fn send(state: &SharedState, session_id: u64, message: ServerMessage) {
    let data = message.encode();
    if let Ok(guard) = state.lock() {
        if let Some(session) = guard.sessions.get(&session_id) {
            let _ = session.tx.send(data);
        }
    }
}

fn broadcast_game(state: &SharedState, messages: Vec<ServerMessage>, except: Option<u64>) {
    if let Ok(mut guard) = state.lock() {
        // 视野感知分派：实体进入包按 ±DataRange 裁剪并记入可见集合，移除包清理可见集合。
        crate::world::broadcast_events(&mut guard, messages, except);
    }
}

/// 构造某会话对应角色的 `ObjectPlayer` 包（外观取当前装备），供视野同步复用。
pub(crate) fn session_player_packet(
    guard: &RuntimeState,
    session_id: u64,
) -> Option<rustcrystal_common::protocol::ObjectPlayerPacket> {
    let session = guard.sessions.get(&session_id)?;
    let account = session.account.as_ref()?;
    let character = guard.accounts.get(account)?
        .characters.iter().find(|c| Some(c.index) == session.char_index)?;
    let (weapon, weapon_effect, armour, wing_effect) =
        crate::items::character_looks(guard, character);
    Some(rustcrystal_common::protocol::ObjectPlayerPacket {
        object_id: session.object_id,
        name: character.name.clone(),
        class_id: character.class_id,
        gender: character.gender,
        level: character.level,
        x: character.x,
        y: character.y,
        direction: character.direction,
        hair: 0,
        weapon,
        weapon_effect,
        armour,
        wing_effect,
    })
}

fn nonce() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    format!("{:016x}{:08x}", nanos, COUNTER.fetch_add(1, Ordering::SeqCst))
}

fn serve_client(
    mut stream: TcpStream,
    addr: SocketAddr,
    state: SharedState,
    logs: SharedLog,
    maps: Arc<Vec<MapInfoEntry>>,
    stop: Arc<AtomicBool>,
) {
    stream.set_read_timeout(Some(Duration::from_millis(200))).ok();
    stream.set_nodelay(true).ok();

    let (sync_tx, rx) = mpsc::sync_channel::<Vec<u8>>(SESSION_OUTBOX_CAPACITY);
    let Ok(mut writer) = stream.try_clone() else {
        push_log(&logs, "[连接] 无法复制写端套接字，连接关闭");
        return;
    };
    let Ok(shutdown_stream) = stream.try_clone() else {
        push_log(&logs, "[连接] 无法创建队列溢出关闭句柄，连接关闭");
        return;
    };
    let tx = SessionOutbox::new(sync_tx, shutdown_stream);
    thread::spawn(move || {
        for bytes in rx {
            if writer.write_all(&bytes).is_err() {
                break;
            }
        }
        // 写线程退出时主动关闭连接，确保对端阻塞的写和本会话读线程都能结束。
        let _ = writer.shutdown(std::net::Shutdown::Both);
    });
    let (session_id, greeting) = {
        let mut guard = state.lock().unwrap();
        let id = guard.next_session_id;
        guard.next_session_id += 1;
        let secret = nonce();
        let object_id = guard.next_object_id;
        guard.next_object_id += 1;
        guard.sessions.insert(id, crate::state::Session {
            id,
            ip: addr.ip().to_string(),
            nonce: secret.clone(),
            stage: Stage::Login,
            account: None,
            char_index: None,
            object_id,
            npc_object_id: None,
            npc_page: String::new(),
            allow_group: true,
            group_invite: None,
            marriage_invite: None,
            divorce_invite: None,
            mentor_invite: None,
            world_map_setup_sent: false,
            next_teleport_at: None,
            next_attack_at: None,
            visible: std::collections::HashSet::new(),
            world_ready: false,
            allow_trade: true,
            trade_invite: None,
            trade_partner: None,
            trade_items: vec![None; crate::state::TRADE_SLOTS],
            trade_gold: 0,
            trade_locked: false,
            next_trade_at: None,
            unlock_curse: false,
            tx: tx.clone(),
        });
        (id, ServerMessage::Connected { nonce: secret }.encode())
    };
    let _ = tx.send(greeting);
    push_log(&logs, format!("[连接] #{session_id} {} 已接入", addr));

    let mut buffer: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buffer.extend_from_slice(&chunk[..n]);
                let frames = match protocol::take_frames(&mut buffer) {
                    Ok(frames) => frames,
                    Err(e) => {
                        push_log(&logs, format!("[包错误] #{session_id} {e}"));
                        break;
                    }
                };
                for (id, body) in frames {
                    match protocol::decode_client(id, &body) {
                        Ok(Some(message)) => handle(message, session_id, &state, &logs, &maps),
                        Ok(None) => {}
                        Err(e) => push_log(&logs, format!("[包错误] #{session_id} 包 {id}：{e}")),
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock
                || e.kind() == std::io::ErrorKind::TimedOut => continue,
            Err(e) => {
                push_log(&logs, format!("[连接] #{session_id} 读包失败：{e}"));
                break;
            }
        }
    }

    let object_id = {
        let guard = state.lock().unwrap();
        guard.sessions.get(&session_id).map(|s| s.object_id)
    };
    if let Some(object_id) = object_id {
        broadcast_game(&state, vec![ServerMessage::ObjectRemove { object_id }], Some(session_id));
    }
    let mut pet_removals = Vec::new();
    if let Ok(mut guard) = state.lock() {
        let maps = guard.active_maps();
        for map in maps {
            guard.activate_world(&map);
            let pets: Vec<u32> = guard.world.monsters.iter()
                .filter(|(_, m)| m.is_pet && m.owner_session == Some(session_id))
                .map(|(id, _)| *id).collect();
            for id in pets {
                guard.world.monsters.remove(&id);
                pet_removals.push(ServerMessage::ObjectRemove { object_id: id });
            }
        }
        crate::trade::on_disconnect(&mut guard, session_id);
        crate::social::on_disconnect(&mut guard, session_id);
        guard.sessions.remove(&session_id);
        guard.save();
    }
    if !pet_removals.is_empty() {
        broadcast_game(&state, pet_removals, None);
    }
    push_log(&logs, format!("[连接] #{session_id} 已断开"));
}

fn handle(
    message: ClientMessage,
    session_id: u64,
    state: &SharedState,
    logs: &SharedLog,
    maps: &Arc<Vec<MapInfoEntry>>,
) {
    // 分发层统一闸门：除握手、登录/选人流程和控制包外，所有游戏消息都必须已经
    // 进入 Stage::Game，避免未登录或仍在选人的连接直接调用世界/社交 handler。
    if requires_game_stage(&message) {
        let in_game = state.lock()
            .map(|guard| guard.sessions.get(&session_id).map(|s| s.stage == Stage::Game).unwrap_or(false))
            .unwrap_or(false);
        if !in_game {
            return;
        }
    }
    match message {
        ClientMessage::ClientVersion { .. } => {
            send(state, session_id, ServerMessage::ClientVersion { result: 1 });
        }
        ClientMessage::KeepAlive { time } => {
            send(state, session_id, ServerMessage::KeepAlive { time });
        }
        ClientMessage::Disconnect | ClientMessage::Logout => {
            send(state, session_id, ServerMessage::Disconnect { reason: 0 });
        }
        ClientMessage::NewAccount { account, password, .. } => {
            let result = {
                let mut guard = state.lock().unwrap();
                let stage_ok = guard.sessions.get(&session_id)
                    .map(|s| s.stage == Stage::Login).unwrap_or(false);
                if !stage_ok || !valid_name(&account) || password.is_empty()
                    || guard.accounts.contains_key(&account)
                {
                    1
                } else {
                    guard.accounts.insert(account.clone(), crate::state::Account {
                        password_hash: hash_password(&password),
                        characters: Vec::new(),
                        friends: Vec::new(),
                        mails: Vec::new(),
                    });
                    guard.save();
                    8
                }
            };
            send(state, session_id, ServerMessage::NewAccount { result });
        }
        ClientMessage::Login { account, password, nonce: sent_nonce } => {
            // 一个连接只能从 Login 阶段登录一次；进入选人/游戏后不得靠重发 Login
            // 把当前角色会话悄悄切回选人阶段。
            let stage_ok = {
                let guard = state.lock().unwrap();
                guard.sessions.get(&session_id).map(|s| s.stage == Stage::Login).unwrap_or(false)
            };
            if !stage_ok {
                send(state, session_id, ServerMessage::Login { result: 4 });
                return;
            }
            let nonce_ok = {
                let guard = state.lock().unwrap();
                guard.sessions.get(&session_id)
                    .map(|s| s.nonce == sent_nonce)
                    .unwrap_or(false)
            };
            if !nonce_ok {
                send(state, session_id, ServerMessage::Login { result: 4 });
                return;
            }
            if !valid_name(&account) || password.is_empty() {
                send(state, session_id, ServerMessage::Login { result: 1 });
                return;
            }
            // 单账号单会话：同账号已登录（选人或游戏阶段）时拒绝新登录，防止两个
            // Session 同时驱动同一个 Character、占用两个 object_id 并互相覆盖状态。
            let account_in_use = {
                let guard = state.lock().unwrap();
                guard.sessions.values().any(|s| {
                    s.id != session_id
                        && s.stage != Stage::Login
                        && s.account.as_deref() == Some(account.as_str())
                })
            };
            if account_in_use {
                push_log(logs, format!("[账号] 拒绝重复登录：{account} 已在其他连接在线"));
                send(state, session_id, ServerMessage::Login { result: 4 });
                return;
            }
            let (characters, rejected) = {
                let mut guard = state.lock().unwrap();
                if !guard.accounts.contains_key(&account) {
                    if !guard.allow_new_account {
                        (Vec::new(), true)
                    } else {
                        push_log(logs, format!("[账号] 首次登录，自动创建 {account}"));
                        guard.accounts.insert(account.clone(), crate::state::Account {
                            password_hash: hash_password(&password),
                            characters: Vec::new(),
                            friends: Vec::new(),
                            mails: Vec::new(),
                        });
                        let chars: Vec<_> = {
                            if let Some(session) = guard.sessions.get_mut(&session_id) {
                                session.account = Some(account.clone());
                                session.stage = Stage::Select;
                            }
                            Vec::new()
                        };
                        (chars, false)
                    }
                } else {
                    let password_ok = guard.accounts.get(&account)
                        .map(|a| a.password_hash == hash_password(&password))
                        .unwrap_or(false);
                    if !password_ok {
                        (Vec::new(), true)
                    } else {
                        let chars: Vec<_> = guard.accounts.get(&account)
                            .unwrap().characters.iter().map(|c| c.to_select_info()).collect();
                        if let Some(session) = guard.sessions.get_mut(&session_id) {
                            session.account = Some(account.clone());
                            session.stage = Stage::Select;
                        }
                        (chars, false)
                    }
                }
            };
            if rejected {
                send(state, session_id, ServerMessage::Login { result: 4 });
                return;
            }
            // 新账号角色列表为空也是正常结果，用 LoginSuccess 通知客户端进入选人界面。
            send(state, session_id, ServerMessage::LoginSuccess { characters });
        }
        ClientMessage::NewCharacter { name, gender, class_id } => {
            let (result, created) = {
                let mut guard = state.lock().unwrap();
                let account_name = guard.sessions.get(&session_id)
                    .filter(|s| s.stage == Stage::Select)
                    .and_then(|s| s.account.clone());
                let Some(account_name) = account_name else { return };
                if guard.sessions.get(&session_id).map(|s| s.stage) != Some(Stage::Select) {
                    (0, None)
                } else if !valid_name(&name) {
                    (1, None)
                } else if guard.accounts.get(&account_name)
                    .map(|a| a.characters.len() >= 5).unwrap_or(true) {
                    (4, None)
                } else if guard.accounts.get(&account_name)
                    .map(|a| a.characters.iter().any(|c| c.name == name)).unwrap_or(true) {
                    (5, None)
                } else {
                    let index = guard.next_character_id;
                    guard.next_character_id += 1;
                    let safe_class = class_id.min(4);
                    let (inventory, equipment, magics, gold) = guard.starter_loadout(safe_class, gender);
                    let mut character = crate::state::Character {
                        index,
                        name: name.clone(),
                        gender: gender.min(1),
                        class_id: safe_class,
                        level: 1,
                        x: guard.start_pos.0,
                        y: guard.start_pos.1,
                        direction: 0,
                        map: guard.start_map.clone(),
                        hp: 1,
                        mp: 1,
                        exp: 0,
                        gold,
                        pk_points: 0,
                        a_mode: crate::pk::attack_mode::PEACE,
                        p_mode: crate::pk::pet_mode::BOTH,
                        dead: false,
                        brown_until_ms: 0,
                        pk_point_at_ms: 0,
                        last_hitter: 0,
                        last_hit_at_ms: 0,
                        bind_map: guard.start_map.clone(),
                        bind_x: guard.start_pos.0,
                        bind_y: guard.start_pos.1,
                        inventory,
                        equipment,
                        magics,
                        buffs: Vec::new(),
                        lover_index: 0,
                        lover_date: 0,
                        mentor_index: 0,
                        mentee_exp: 0,
                        allow_marriage: true,
                        allow_mentor: true,
                        heal_amount: 0,
                        heal_time_ms: 0,
                        action_time_ms: 0,
                        spell_time_ms: 0,
                        attack_time_ms: 0,
                        operate_time_ms: 0,
                        enter_seq: 0,
                        poisons: Vec::new(),
                        hidden: false,
                        rev_time_ms: 0,
                        reincarnation_host: None,
                        reincarnation_ready: false,
                        active_reincarnation: false,
                        reincarnation_target: None,
                        reincarnation_expire_time_ms: 0,
                    };
                    let derived = guard.derived_stats(&character);
                    character.hp = derived.max_hp;
                    character.mp = derived.max_mp;
                    let info = character.to_select_info();
                    if let Some(account) = guard.accounts.get_mut(&account_name) {
                        account.characters.push(character);
                    }
                    guard.save();
                    push_log(logs, format!("[角色] {account_name} 创建角色 {name} (#{index})"));
                    (10, Some(info))
                }
            };
            match created {
                Some(info) => send(state, session_id, ServerMessage::NewCharacterSuccess { info }),
                None => send(state, session_id, ServerMessage::NewCharacter { result }),
            }
        }
        ClientMessage::DeleteCharacter { index } => {
            let result = {
                let mut guard = state.lock().unwrap();
                let account_name = guard.sessions.get(&session_id)
                    .and_then(|s| s.account.clone());
                match account_name.and_then(|n| guard.accounts.get_mut(&n)) {
                    Some(account) if account.characters.iter().any(|c| c.index == index) => {
                        account.characters.retain(|c| c.index != index);
                        guard.save();
                        10
                    }
                    _ => 1,
                }
            };
            if result == 10 {
                send(state, session_id, ServerMessage::DeleteCharacterSuccess { index });
            } else {
                send(state, session_id, ServerMessage::DeleteCharacter { result });
            }
        }
        ClientMessage::StartGame { index } => enter_game(session_id, index, state, logs, maps),
        ClientMessage::Turn { direction } => turn(session_id, direction, state),
        ClientMessage::Walk { direction } => move_player(session_id, direction, false, state),
        ClientMessage::Run { direction } => move_player(session_id, direction, true, state),
        ClientMessage::Attack { direction, spell } => {
            crate::world::player_attack(state, logs, session_id, direction, spell);
        }
        ClientMessage::RangeAttack { direction, x, y, target_id, target_x, target_y } => {
            crate::world::player_range_attack(
                state, logs, session_id, direction, x, y, target_id, target_x, target_y,
            );
        }
        ClientMessage::CallNpc { object_id, key } => {
            crate::npc::call(state, logs, maps.clone(), session_id, object_id, &key);
        }
        ClientMessage::PickUp { object_id } => {
            crate::items::pick_up(state, logs, session_id, object_id);
        }
        ClientMessage::UseItem { unique_id } => {
            crate::items::use_item(state, session_id, unique_id);
        }
        ClientMessage::DropItem { unique_id, count } => {
            crate::items::drop_item(state, session_id, unique_id, count);
        }
        ClientMessage::EquipItem { grid, unique_id, to } => {
            crate::inventory::equip_item(state, logs, session_id, grid, unique_id, to);
        }
        ClientMessage::RemoveItem { grid, unique_id, to } => {
            crate::inventory::remove_item(state, logs, session_id, grid, unique_id, to);
        }
        ClientMessage::MagicKey { spell, key, old_key } => {
            crate::magic::set_magic_key(state, session_id, spell, key, old_key);
        }
        ClientMessage::Magic { object_id, spell, direction, target_id, x, y, spell_target_lock } => {
            let _ = object_id;
            if crate::magic::player_blocked_cast(&state.lock().unwrap(), session_id) {
                return; // C# HumanObject.CanCast：麻痹/冰冻/眩晕/昏迷不可施法
            }
            crate::magic::cast_magic(state, logs, session_id, crate::magic::CastRequest {
                spell, direction, target_id, x, y, spell_target_lock,
            });
        }
        ClientMessage::BuyItem { item_index, count, panel_type } => {
            crate::npc::buy(state, session_id, item_index, count, panel_type);
        }
        ClientMessage::SellItem { unique_id, count } => {
            crate::npc::sell(state, session_id, unique_id, count);
        }
        ClientMessage::RepairItem { unique_id } => {
            crate::npc::repair(state, session_id, unique_id, false);
        }
        ClientMessage::SRepairItem { unique_id } => {
            crate::npc::repair(state, session_id, unique_id, true);
        }
        ClientMessage::BuyItemBack { .. } => {}
        ClientMessage::MoveItem { grid, from, to } => {
            crate::inventory::move_item(state, logs, session_id, grid, from, to);
        }
        ClientMessage::MergeItem { grid_from, grid_to, id_from, id_to } => {
            crate::inventory::merge_item(state, logs, session_id, grid_from, grid_to, id_from, id_to);
        }
        ClientMessage::SplitItem { grid, unique_id, count } => {
            crate::inventory::split_item(state, logs, session_id, grid, unique_id, count);
        }
        ClientMessage::SortInventory => {
            crate::inventory::sort_inventory(state, logs, session_id);
        }
        ClientMessage::RefreshInventory => {
            crate::inventory::send_inventory_refresh(state, session_id);
        }
        ClientMessage::ChangeAMode { mode } => {
            crate::pk::change_a_mode(state, session_id, mode);
        }
        ClientMessage::ChangePMode { mode } => {
            crate::pk::change_p_mode(state, session_id, mode);
        }
        ClientMessage::TownRevive => {
            crate::pk::town_revive(state, logs, maps.clone(), session_id);
        }
        ClientMessage::AcceptReincarnation => {
            crate::pk::accept_reincarnation(state, logs, maps.clone(), session_id);
        }
        ClientMessage::CancelReincarnation => {
            crate::pk::cancel_reincarnation(state, session_id);
        }
        ClientMessage::DepositTradeItem { from, to } => {
            crate::trade::deposit(state, logs, session_id, from, to);
        }
        ClientMessage::RetrieveTradeItem { from, to } => {
            crate::trade::retrieve(state, logs, session_id, from, to);
        }
        ClientMessage::ChangeTrade { allow } => {
            crate::trade::change_trade(state, session_id, allow);
        }
        ClientMessage::TradeRequest => {
            crate::trade::request(state, logs, session_id);
        }
        ClientMessage::TradeReply { accept } => {
            crate::trade::reply(state, logs, session_id, accept);
        }
        ClientMessage::TradeGold { amount } => {
            crate::trade::gold(state, logs, session_id, amount);
        }
        ClientMessage::TradeConfirm { locked } => {
            crate::trade::confirm(state, logs, session_id, locked);
        }
        ClientMessage::TradeCancel => {
            crate::trade::cancel(state, logs, session_id);
        }
        ClientMessage::Chat { message } => {
            if crate::social::chat_command(state, logs, session_id, &message) {
                return;
            }
            let name = {
                let guard = state.lock().unwrap();
                guard.sessions.get(&session_id)
                    .and_then(|s| s.account.clone())
                    .unwrap_or_else(|| format!("玩家{session_id}"))
            };
            let text = format!("{name}: {message}");
            push_log(logs, format!("[聊天] {text}"));
            broadcast_game(state, vec![ServerMessage::Chat {
                message: text,
                chat_type: 0,
            }], None);
        }
        ClientMessage::SwitchGroup { .. }
        | ClientMessage::AddMember { .. }
        | ClientMessage::DelMember { .. }
        | ClientMessage::GroupInvite { .. }
        | ClientMessage::MarriageRequest { .. }
        | ClientMessage::ChangeMarriage
        | ClientMessage::DivorceRequest
        | ClientMessage::MarriageReply { .. }
        | ClientMessage::DivorceReply { .. }
        | ClientMessage::MentorReply { .. }
        | ClientMessage::AddMentor { .. }
        | ClientMessage::AllowMentor
        | ClientMessage::CancelMentor
        | ClientMessage::AddFriend { .. }
        | ClientMessage::RemoveFriend { .. }
        | ClientMessage::RefreshFriends
        | ClientMessage::AddMemo { .. }
        | ClientMessage::RequestGuildInfo { .. }
        | ClientMessage::GuildNameReturn { .. }
        | ClientMessage::EditGuildNotice { .. }
        | ClientMessage::SendMail { .. }
        | ClientMessage::ReadMail { .. }
        | ClientMessage::CollectParcel { .. }
        | ClientMessage::DeleteMail { .. }
        | ClientMessage::LockMail { .. }
        | ClientMessage::MailCost { .. } => {
            crate::social::handle(message, session_id, state, logs);
        }
        ClientMessage::TeleportToNpc { object_id } => {
            crate::mapinfo::teleport_to_npc(state, logs, maps.clone(), session_id, object_id);
        }
        ClientMessage::TeleportTo { x, y } => {
            crate::mapinfo::teleport_to(state, logs, maps.clone(), session_id, x, y);
        }
        ClientMessage::RequestGameData { map_file } => {
            // 客户端只取当前地图的刷怪点；怪物/物品定义全量下发，由客户端本地缓存。
            crate::gamedata::handle_request(&map_file, session_id, state, logs, maps);
        }
        ClientMessage::RequestMapInfo { map_index } => {
            crate::mapinfo::request(state, session_id, map_index, maps);
        }
        ClientMessage::SearchMap { text } => {
            crate::mapinfo::search(state, logs, session_id, &text, maps);
        }
    }
}

fn valid_name(name: &str) -> bool {
    name.len() >= 3 && name.len() <= 20 && name.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// 该消息是否只能由已进入游戏的会话发送。握手、登录/选人和连接控制包在各自
/// handler 内单独校验阶段；其余消息统一在分发入口要求 `Stage::Game`。
fn requires_game_stage(message: &ClientMessage) -> bool {
    !matches!(
        message,
        ClientMessage::ClientVersion { .. }
            | ClientMessage::Disconnect
            | ClientMessage::KeepAlive { .. }
            | ClientMessage::NewAccount { .. }
            | ClientMessage::Login { .. }
            | ClientMessage::NewCharacter { .. }
            | ClientMessage::DeleteCharacter { .. }
            | ClientMessage::StartGame { .. }
            | ClientMessage::Logout
    )
}

fn enter_game(
    session_id: u64,
    index: i32,
    state: &SharedState,
    logs: &SharedLog,
    maps: &Arc<Vec<MapInfoEntry>>,
) {
    let (character, object_id, maps_dir, max_experience, start_hp, start_mp) = {
        let mut guard = state.lock().unwrap();
        if guard.sessions.get(&session_id).map(|s| s.stage) != Some(Stage::Select) {
            send_now(&mut guard, session_id, ServerMessage::StartGame {
                result: 1, resolution: 1024, assist: true,
            });
            return;
        }
        let account = guard.sessions.get(&session_id).and_then(|s| s.account.clone());
        let character = account.and_then(|name| guard.accounts.get(&name))
            .and_then(|account| account.characters.iter().find(|c| c.index == index).cloned());
        let Some(character) = character else {
            send_now(&mut guard, session_id, ServerMessage::StartGame {
                result: 2, resolution: 1024, assist: true,
            });
            return;
        };
        let derived = guard.derived_stats(&character);
        let start_hp = if character.hp <= 0 || character.hp > derived.max_hp { derived.max_hp } else { character.hp };
        let start_mp = if character.mp <= 0 || character.mp > derived.max_mp { derived.max_mp } else { character.mp };
        if let Some(session) = guard.sessions.get_mut(&session_id) {
            session.stage = Stage::Game;
            session.char_index = Some(index);
            session.allow_group = true;
            session.group_invite = None;
            session.marriage_invite = None;
            session.divorce_invite = None;
            session.mentor_invite = None;
            session.world_map_setup_sent = false;
            session.next_teleport_at = None;
            session.next_attack_at = None;
            session.visible.clear();
            session.world_ready = false;
        }
        (character, guard.sessions.get(&session_id).unwrap().object_id,
         guard.maps_dir.clone(), derived.max_experience, start_hp, start_mp)
    };

    let map = maps.iter().find(|m| m.file == character.map).cloned();
    let map_name = character.map.clone();
    let grid = Arc::new(match load_map_grid(&maps_dir, &map_name) {
        Ok(grid) => grid,
        Err(e) => {
            // 地图文件缺失时按出生点+刷怪点范围造全可走兜底网格，保证进图能看见怪；
            // 绝不再退化成 1×1 假格子（那样所有刷怪点落空，玩家一只怪都看不到）。
            push_log(logs, format!(
                "[地图] {map_name}.map 加载失败：{e}；使用刷怪点兜底网格（请检查 dist/server/Maps）"
            ));
            MapGrid::spawn_fallback(
                map.as_ref().and_then(|m| m.start),
                map.as_ref().map(|m| m.spawns.as_slice()).unwrap_or(&[]),
            )
        }
    });
    {
        let mut guard = state.lock().unwrap();
        guard.activate_world(&map_name);
        guard.grids.insert(map_name.clone(), grid.clone());
        guard.grid = Some(grid.clone());
        if let Some(map) = map.as_ref() {
            crate::world::ensure_world(&mut guard, map, &grid);
        }
    }

    let mut x = character.x;
    let mut y = character.y;
    if !grid.is_walkable(x, y) {
        let preferred = map.as_ref().and_then(|m| m.start);
        if let Some((px, py)) = grid.find_walkable(preferred) {
            x = px;
            y = py;
        }
    }
    {
        let mut guard = state.lock().unwrap();
        let account = guard.sessions.get(&session_id).and_then(|s| s.account.clone());
        if let Some(account) = account {
            if let Some(c) = guard.accounts.get_mut(&account)
                .and_then(|a| a.characters.iter_mut().find(|c| c.index == index)) {
                c.x = x;
                c.y = y;
            }
        }
    }

    send(state, session_id, ServerMessage::StartGame {
        result: 4, resolution: 1024, assist: true,
    });
    if let Some(map) = map {
        send(state, session_id, ServerMessage::MapInformation(rustcrystal_common::protocol::MapInfoPacket {
            map_index: map.index,
            file_name: map.file.clone(),
            title: map.title.clone(),
            mini_map: map.mini_map,
            big_map: map.big_map,
            light: map.light,
            lightning: false,
            fire: false,
            dark_light: map.map_light,
            music: map.music,
            weather: map.weather,
        }));
    }
    send(state, session_id, ServerMessage::UserInformation(rustcrystal_common::protocol::UserInfoPacket {
        object_id,
        real_id: character.index as u32,
        name: character.name.clone(),
        class_id: character.class_id,
        gender: character.gender,
        level: character.level,
        x,
        y,
        direction: character.direction,
        hair: 0,
        hp: start_hp,
        mp: start_mp,
        experience: character.exp,
        max_experience,
        gold: character.gold,
        credit: 0,
    }));
    send(state, session_id, ServerMessage::UserLocation { x, y, direction: character.direction });
    // 原版进游戏下发 SwitchGroup（默认允许组队）与当前攻击/宠物模式（C# PlayerObject.cs:1310）。
    send(state, session_id, ServerMessage::SwitchGroup { allow: true });
    send(state, session_id, ServerMessage::ChangeAMode { mode: character.a_mode });
    send(state, session_id, ServerMessage::ChangePMode { mode: character.p_mode });
    if character.dead {
        send(state, session_id, ServerMessage::Death {
            x, y, direction: character.direction,
        });
    }

    let (weapon, weapon_effect, armour, wing_effect) = {
        let guard = state.lock().unwrap();
        crate::items::character_looks(&guard, &character)
    };
    let my_packet = ServerMessage::ObjectPlayer(rustcrystal_common::protocol::ObjectPlayerPacket {
        object_id,
        name: character.name.clone(),
        class_id: character.class_id,
        gender: character.gender,
        level: character.level,
        x,
        y,
        direction: character.direction,
        hair: 0,
        weapon,
        weapon_effect,
        armour,
        wing_effect,
    });
    {
        let mut guard = state.lock().unwrap();
        guard.activate_world(&map_name);
        // 通知同图玩家：新玩家进入视野（只发给 ±DataRange 内并在其可见集合登记）。
        crate::world::broadcast_events(&mut guard, vec![my_packet.clone()], Some(session_id));
    }
    // 下发角色背包/装备/技能。
    crate::items::send_loadout(state, session_id);
    {
        let mut guard = state.lock().unwrap();
        crate::mapinfo::maybe_send_world_setup(&mut guard, session_id, maps);
        crate::social::send_initial(&mut guard, session_id);
        // 视野同步（对应 C# `PlayerObject.GetObjects`）：只下发 ±DataRange 内的
        // 怪物 / NPC / 地面掉落 / 其他玩家，不再整图下发上千只怪。
        guard.activate_world(&map_name);
        crate::world::sync_player_visibility(&mut guard, session_id);
        // 握手包与首次视野同步已入队，此后世界 tick 才能向该会话下发实体更新。
        if let Some(session) = guard.sessions.get_mut(&session_id) {
            session.world_ready = true;
        }
    }
    let world_counts = {
        let guard = state.lock().unwrap();
        (guard.world.npcs.len(), guard.world.monsters.len())
    };
    push_log(logs, format!(
        "[进游戏] {} 进入地图 {}，怪物 {} / NPC {}",
        character.name, map_name, world_counts.1, world_counts.0
    ));
}

/// NPC 脚本 MOVE / 传送效果共用：把玩家送到目标地图并刷新客户端可见对象。
pub fn teleport_player(
    state: &SharedState,
    logs: &SharedLog,
    maps: Arc<Vec<MapInfoEntry>>,
    session_id: u64,
    target: &str,
    x: i32,
    y: i32,
) -> bool {
    let map = maps.iter().find(|m| {
        m.file == target || m.index.to_string() == target || m.title == target || m.title.contains(target)
    }).cloned();
    let Some(map) = map else {
        send(state, session_id, ServerMessage::Chat {
            message: format!("找不到地图：{target}"), chat_type: 1,
        });
        return false;
    };

    let (old_map, object_id, account, index, player, player_name) = {
        let mut guard = state.lock().unwrap();
        let values = {
            let Some(session) = guard.sessions.get(&session_id) else { return false };
            let Some(account_name) = session.account.clone() else { return false };
            let Some(character) = guard.accounts.get(&account_name)
                .and_then(|a| a.characters.iter().find(|c| Some(c.index) == session.char_index))
            else { return false };
            if character.dead { return false; } // C# Dead 状态下不可传送，须先 TownRevive
            let (weapon, weapon_effect, armour, wing_effect) =
                crate::items::character_looks(&guard, character);
            (character.map.clone(), session.object_id, account_name, session.char_index,
             rustcrystal_common::protocol::ObjectPlayerPacket {
                 object_id: session.object_id,
                 name: character.name.clone(),
                 class_id: character.class_id,
                 gender: character.gender,
                 level: character.level,
                 x,
                 y,
                 direction: character.direction,
                 hair: 0,
                 weapon,
                 weapon_effect,
                 armour,
                 wing_effect,
             },
             character.name.clone())
        };
        // 换图期间暂停世界 tick 的视野同步，等 MapChanged 与新图实体包全部入队后再恢复。
        if let Some(session) = guard.sessions.get_mut(&session_id) {
            session.world_ready = false;
        }
        values
    };

    let (player_class, player_gender, player_level) = (player.class_id, player.gender, player.level);
    {
        let mut guard = state.lock().unwrap();
        if old_map != map.file {
            guard.activate_world(&old_map);
            let remove = ServerMessage::ObjectRemove { object_id }.encode();
            let ids: Vec<u64> = guard.sessions.values().filter(|s| {
                s.stage == Stage::Game && s.id != session_id
                    && guard.character_map(s.id).as_deref() == Some(old_map.as_str())
            }).map(|s| s.id).collect();
            for id in ids {
                if let Some(session) = guard.sessions.get_mut(&id) {
                    session.visible.remove(&object_id);
                    let _ = session.tx.send(remove.clone());
                }
            }
        }

        guard.activate_world(&map.file);
        let Some(grid) = guard.grid_for_map(&map.file) else {
            send_now(&mut guard, session_id, ServerMessage::Chat {
                message: format!("地图 {} 的数据文件不存在", map.file), chat_type: 1,
            });
            return false;
        };
        let (tx, ty) = grid.find_walkable(Some((x, y))).unwrap_or((x, y));
        let enter_seq = guard.alloc_enter_seq();
        if let Some(character) = guard.accounts.get_mut(&account)
            .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == index))
        {
            character.map = map.file.clone();
            character.x = tx;
            character.y = ty;
            character.enter_seq = enter_seq;
        }
        if let Some(session) = guard.sessions.get_mut(&session_id) {
            session.npc_object_id = None;
            session.npc_page.clear();
            // 客户端收到 MapChanged 会清空场景：同步清空本地可见集，下面按新坐标重新下发。
            session.visible.clear();
        }
        crate::world::ensure_world(&mut guard, &map, &grid);

        let info = rustcrystal_common::protocol::MapInfoPacket {
            map_index: map.index,
            file_name: map.file.clone(),
            title: map.title.clone(),
            mini_map: map.mini_map,
            big_map: map.big_map,
            light: map.light,
            lightning: false,
            fire: false,
            dark_light: map.map_light,
            music: map.music,
            weather: map.weather,
        };
        let direction = player.direction;
        send_now(&mut guard, session_id, ServerMessage::MapChanged {
            info, x: tx, y: ty, direction,
        });
        send_now(&mut guard, session_id, ServerMessage::UserLocation { x: tx, y: ty, direction });
        send_now(&mut guard, session_id, ServerMessage::ObjectPlayer(player));

        // 视野同步：只下发新位置 ±DataRange 内的怪物 / NPC / 掉落 / 其他玩家。
        crate::world::sync_player_visibility(&mut guard, session_id);
        // 通知目标地图范围内其他玩家：自己换图后出现在他们视野（在原地图那边已发 ObjectRemove）。
        let mine = session_player_packet(&guard, session_id).map(ServerMessage::ObjectPlayer);
        if let Some(mine) = mine {
            crate::world::broadcast_events(&mut guard, vec![mine], Some(session_id));
        }
        if let Some(session) = guard.sessions.get_mut(&session_id) {
            session.world_ready = true;
        }
        let _ = (player_name, player_class, player_gender, player_level);
        let _ = (object_id, index, account);
        guard.save();
    }
    push_log(logs, format!("[地图] 玩家切换到 {}（{target}）({x}, {y})", map.title));
    true
}

/// 已持有 state 锁时直接写入会话通道，避免重复加锁死锁。
pub(crate) fn send_now(guard: &mut RuntimeState, session_id: u64, message: ServerMessage) {
    let data = message.encode();
    if let Some(session) = guard.sessions.get(&session_id) {
        let _ = session.tx.send(data);
    }
}

fn turn(session_id: u64, direction: u8, state: &SharedState) {
    let info = {
        let mut guard = state.lock().unwrap();
        let Some(session) = guard.sessions.get_mut(&session_id) else { return };
        if session.stage != Stage::Game { return; }
        let object_id = session.object_id;
        let account = session.account.clone();
        let index = session.char_index;
        if let (Some(account), Some(index)) = (account, index) {
            if let Some(c) = guard.accounts.get_mut(&account)
                .and_then(|a| a.characters.iter_mut().find(|c| c.index == index)) {
                c.direction = direction;
            }
        }
        (object_id, direction)
    };
    broadcast_game(state, vec![ServerMessage::ObjectTurn {
        object_id: info.0,
        direction: info.1,
    }], Some(session_id));
}

fn move_player(session_id: u64, direction: u8, run: bool, state: &SharedState) {
    const DX: [i32; 8] = [0, 1, 1, 1, 0, -1, -1, -1];
    const DY: [i32; 8] = [-1, -1, 0, 1, 1, 1, 0, -1];
    if direction >= 8 {
        return;
    }
    let (object_id, account, index, grid) = {
        let mut guard = state.lock().unwrap();
        let (object_id, account, index) = {
            let Some(session) = guard.sessions.get(&session_id) else { return };
            if session.stage != Stage::Game {
                return;
            }
            (session.object_id, session.account.clone(), session.char_index)
        };
        if let Some(map) = guard.character_map(session_id) {
            guard.activate_world(&map);
        }
        (object_id, account, index, guard.grid.clone())
    };
    let Some(grid) = grid else { return };
    let (mut px, mut py) = {
        let guard = state.lock().unwrap();
        let Some(current) = account.as_ref()
            .and_then(|name| guard.accounts.get(name))
            .and_then(|a| a.characters.iter().find(|c| Some(c.index) == index)) else { return };
        if current.dead { return; } // C# CanMove：Dead 不可移动
        let pos = (current.x, current.y);
        if crate::magic::player_blocked_move(&guard, session_id) { return; } // C# CanMove：麻痹/冰冻
        pos
    };
    let mut moved = false;
    for _ in 0..if run { 2 } else { 1 } {
        let nx = px + DX[direction as usize];
        let ny = py + DY[direction as usize];
        if !grid.is_walkable(nx, ny) {
            break;
        }
        px = nx;
        py = ny;
        moved = true;
    }
    if moved {
        {
            let mut guard = state.lock().unwrap();
            if let (Some(account), Some(index)) = (account, index) {
                if let Some(c) = guard.accounts.get_mut(&account)
                    .and_then(|a| a.characters.iter_mut().find(|c| c.index == index)) {
                    c.x = px;
                    c.y = py;
                    c.direction = direction;
                }
            }
        }
        send(state, session_id, ServerMessage::UserLocation { x: px, y: py, direction });
        let message = if run {
            ServerMessage::ObjectRun { object_id, x: px, y: py, direction }
        } else {
            ServerMessage::ObjectWalk { object_id, x: px, y: py, direction }
        };
        broadcast_game(state, vec![message], Some(session_id));
        // 走到新位置后按 ±DataRange 增量补发/移除视野内实体，并让同图其他玩家看见/移出自己。
        if let Ok(mut guard) = state.lock() {
            if let Some(map) = guard.character_map(session_id) {
                guard.activate_world(&map);
            }
            crate::world::sync_player_visibility(&mut guard, session_id);
            crate::world::sync_mover_visibility(&mut guard, session_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustcrystal_common::data::MapInfoEntry;
    use rustcrystal_common::protocol::decode_server;
    use std::collections::VecDeque;
    use std::path::PathBuf;
    use crate::state::{bag_from_compact, bag_items, BAG_SLOTS};

    struct Peer {
        stream: TcpStream,
        buffer: Vec<u8>,
        frames: VecDeque<(i16, Vec<u8>)>,
    }

    impl Peer {
        fn connect(port: u16) -> Self {
            let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            Self { stream, buffer: Vec::new(), frames: VecDeque::new() }
        }

        fn send(&mut self, message: ClientMessage) {
            self.stream.write_all(&message.encode()).unwrap();
        }

        /// 进图初始化时下发的社交/世界地图状态包，测试核心流程时统一跳过。
        fn is_init_packet(message: &ServerMessage) -> bool {
            matches!(message,
                ServerMessage::SwitchGroup { .. }
                | ServerMessage::WorldMapSetupInfo { .. }
                | ServerMessage::GuildStatus(_)
                | ServerMessage::GuildNoticeChange { .. }
                | ServerMessage::GuildMemberChange { .. }
                | ServerMessage::LoverUpdate { .. }
                | ServerMessage::MentorUpdate { .. }
                | ServerMessage::GuildNameRequest
                | ServerMessage::MailCost { .. }
                | ServerMessage::ReceiveMail { .. }
                // 战斗血量同步旁路包：测试主流程不校验，避免污染战斗包序列。
                | ServerMessage::ObjectHealth { .. })
        }

        fn recv_raw(&mut self) -> ServerMessage {
            loop {
                if let Some((id, body)) = self.frames.pop_front() {
                    return decode_server(id, &body).unwrap().unwrap();
                }
                let mut chunk = [0u8; 8192];
                let n = self.stream.read(&mut chunk).expect("读取服务端响应失败");
                assert!(n > 0, "服务端提前关闭连接");
                self.buffer.extend_from_slice(&chunk[..n]);
                let frames = protocol::take_frames(&mut self.buffer).unwrap();
                self.frames.extend(frames);
            }
        }

        fn recv(&mut self) -> ServerMessage {
            loop {
                let message = self.recv_raw();
                if !Self::is_init_packet(&message) { return message; }
            }
        }

        /// 丢弃服务端进图时整图下发的怪物包（完整刷怪后比奇省约 1900 只）：
        /// 只滤掉 `ObjectMonster`，其余初始化/社交包按原顺序保留在缓冲队列里。
        fn discard_world_monsters(&mut self) {
            self.stream.set_nonblocking(true).unwrap();
            let mut idle_rounds = 0;
            loop {
                let mut chunk = [0u8; 16384];
                match self.stream.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        idle_rounds = 0;
                        self.buffer.extend_from_slice(&chunk[..n]);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        idle_rounds += 1;
                        if idle_rounds >= 12 { break; }
                        std::thread::sleep(Duration::from_millis(8));
                    }
                    Err(e) => panic!("读取服务端响应失败：{e}"),
                }
            }
            self.stream.set_nonblocking(false).unwrap();
            let frames = protocol::take_frames(&mut self.buffer).unwrap();
            self.frames.extend(frames);
            let queued: Vec<_> = self.frames.drain(..).collect();
            for (id, body) in queued {
                let keep = match decode_server(id, &body) {
                    Ok(Some(ServerMessage::ObjectMonster(_))) => false,
                    _ => true,
                };
                if keep { self.frames.push_back((id, body)); }
            }
        }

        /// 丢弃当前已到达的全部待读包（进图握手阶段剩余的用户信息/技能/物品包等）。
        fn drain_pending(&mut self) {
            self.stream.set_nonblocking(true).unwrap();
            let mut idle_rounds = 0;
            loop {
                let mut chunk = [0u8; 16384];
                match self.stream.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        idle_rounds = 0;
                        self.buffer.extend_from_slice(&chunk[..n]);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        idle_rounds += 1;
                        if idle_rounds >= 12 { break; }
                        std::thread::sleep(Duration::from_millis(8));
                    }
                    Err(e) => panic!("读取服务端响应失败：{e}"),
                }
            }
            self.stream.set_nonblocking(false).unwrap();
            let _ = protocol::take_frames(&mut self.buffer).unwrap();
            self.frames.clear();
        }

        /// 读取直到匹配指定包（含被 `recv` 过滤的社交/地图初始化包）。
        fn recv_where<F>(&mut self, mut pred: F) -> ServerMessage
        where F: FnMut(&ServerMessage) -> bool,
        {
            let mut recent: Vec<String> = Vec::new();
            // 怪物会随 world tick 整图广播 ObjectWalk，突发时单轮可达上千个包，上限放宽到 12000。
            for _ in 0..12000 {
                let message = self.recv_raw();
                recent.push(format!("{message:?}"));
                if recent.len() > 8 { recent.remove(0); }
                if pred(&message) { return message; }
            }
            panic!("未在 12000 个包内收到期望社交包，最近包：{recent:?}");
        }

        fn recv_until<F>(&mut self, mut predicate: F) -> ServerMessage
        where
            F: FnMut(&ServerMessage) -> bool,
        {
            for _ in 0..1200 {
                let message = self.recv();
                if predicate(&message) {
                    return message;
                }
            }
            panic!("未在 1200 个包内收到期望响应");
        }
    }

    fn login_and_enter(port: u16, account: &str, name: &str, class_id: u8) -> (Peer, i32) {
        let mut peer = Peer::connect(port);
        let nonce = match peer.recv() {
            ServerMessage::Connected { nonce } => nonce,
            other => panic!("期望 Connected，收到 {other:?}"),
        };
        peer.send(ClientMessage::ClientVersion { hash: vec![0x52; 16] });
        assert!(matches!(peer.recv(), ServerMessage::ClientVersion { result: 1 }));
        peer.send(ClientMessage::Login {
            account: account.to_string(), password: "123456".to_string(), nonce,
        });
        assert!(matches!(peer.recv(), ServerMessage::LoginSuccess { .. }));
        peer.send(ClientMessage::NewCharacter {
            name: name.to_string(), gender: 0, class_id,
        });
        let index = match peer.recv() {
            ServerMessage::NewCharacterSuccess { info } => info.index,
            other => panic!("期望 NewCharacterSuccess，收到 {other:?}"),
        };
        peer.send(ClientMessage::StartGame { index });
        assert!(matches!(peer.recv(), ServerMessage::StartGame { result: 4, .. }));
        assert!(matches!(peer.recv(), ServerMessage::MapInformation(_)));
        (peer, index)
    }

    #[test]
    fn login_select_enter_game_flow() {
        fn direction_to(dx: i32, dy: i32) -> u8 {
            if dx > 0 { 2 } else if dx < 0 { 6 } else if dy > 0 { 4 } else { 0 }
        }

        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let accounts = PathBuf::from("target").join("rustcrystal-test-accounts.txt");
        let _ = std::fs::remove_file(&accounts);
        let state = Arc::new(Mutex::new(RuntimeState::new(&root, accounts.clone(), true)));
        {
            let mut guard = state.lock().unwrap();
            guard.start_map = "0".to_string();
            guard.start_pos = (288, 616);
            guard.maps_dir = root.join("Maps");
        }
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let maps: Vec<MapInfoEntry> = rustcrystal_common::data::parse_map_info(
            &root.join("Envir").join("MapInfo.txt")
        ).unwrap().into_iter().filter(|m| m.file == "0").collect();
        let mut runtime = Runtime::new(state.clone(), logs, maps);
        let addr = runtime.start("127.0.0.1", 0).unwrap();
        let port = addr.rsplit(':').next().unwrap().parse::<u16>().unwrap();

        let mut peer = Peer::connect(port);
        let nonce = match peer.recv() {
            ServerMessage::Connected { nonce } => nonce,
            other => panic!("期望 Connected，收到 {other:?}"),
        };
        peer.send(ClientMessage::ClientVersion { hash: vec![0x52; 16] });
        assert!(matches!(peer.recv(), ServerMessage::ClientVersion { result: 1 }));

        peer.send(ClientMessage::Login {
            account: "rusttest".to_string(),
            password: "123456".to_string(),
            nonce,
        });
        match peer.recv() {
            ServerMessage::LoginSuccess { characters } => assert!(characters.is_empty()),
            other => panic!("期望 LoginSuccess，收到 {other:?}"),
        }

        peer.send(ClientMessage::NewCharacter {
            name: "测试侠".to_string(),
            gender: 0,
            class_id: 0,
        });
        let index = match peer.recv() {
            ServerMessage::NewCharacterSuccess { info } => info.index,
            other => panic!("期望 NewCharacterSuccess，收到 {other:?}"),
        };

        peer.send(ClientMessage::StartGame { index });
        match peer.recv() {
            ServerMessage::StartGame { result, .. } => assert_eq!(result, 4),
            other => panic!("期望 StartGame，收到 {other:?}"),
        }
        match peer.recv() {
            ServerMessage::MapInformation(info) => assert_eq!(info.file_name, "0"),
            other => panic!("期望 MapInformation，收到 {other:?}"),
        }
        let (x, y) = match peer.recv() {
            ServerMessage::UserInformation(info) => (info.x, info.y),
            other => panic!("期望 UserInformation，收到 {other:?}"),
        };
        match peer.recv() {
            ServerMessage::UserLocation { .. } => {}
            other => panic!("期望 UserLocation，收到 {other:?}"),
        }
        assert!(x > 0 && y > 0, "出生点应当有效：({x}, {y})");

        // 进图后只下发 ±DataRange（16 格）内的怪物与 NPC（C# `PlayerObject.GetObjects` 视野裁剪）。
        let expected_world = {
            let guard = state.lock().unwrap();
            let (px, py) = (x, y);
            let in_range = |mx: i32, my: i32| (mx - px).abs() <= 16 && (my - py).abs() <= 16;
            (
                guard.world.monsters.values().filter(|m| in_range(m.x, m.y)).count(),
                guard.world.npcs.values().filter(|n| in_range(n.x, n.y)).count(),
            )
        };
        let (mut monster_count, mut npc_count) = (0, 0);
        let (mut equip_count, mut monster_hp_ok) = (0, false);
        for _ in 0..(expected_world.0 + expected_world.1 + 80) {
            match peer.recv() {
                ServerMessage::ObjectMonster(ref m) => {
                    if m.max_hp > 0 && m.hp > 0 && m.hp <= m.max_hp { monster_hp_ok = true; }
                    monster_count += 1;
                }
                ServerMessage::ObjectNpc(_) => npc_count += 1,
                ServerMessage::ObjectWalk { .. }
                | ServerMessage::ObjectTurn { .. }
                | ServerMessage::ObjectAttack { .. }
                | ServerMessage::ObjectStruck { .. }
                | ServerMessage::ObjectDied { .. }
                | ServerMessage::ObjectRemove { .. }
                | ServerMessage::DamageIndicator { .. }
                | ServerMessage::ObjectHealth { .. }
                | ServerMessage::Chat { .. }
                | ServerMessage::NewItemInfo(_)
                | ServerMessage::GainedItem(_)
                | ServerMessage::NewMagic(_)
                | ServerMessage::PlayerUpdate { .. }
                | ServerMessage::CharacterStats(_)
                | ServerMessage::ObjectItem(_)
                | ServerMessage::GainGold { .. }
                | ServerMessage::ObjectGold { .. }
                | ServerMessage::ObjectEffect { .. } | ServerMessage::ObjectProjectile { .. }
                | ServerMessage::AddBuff(_) | ServerMessage::RemoveBuff { .. }
                | ServerMessage::PauseBuff { .. } | ServerMessage::ObjectSpell { .. }
                | ServerMessage::SetConcentration { .. } | ServerMessage::SetElemental { .. }
                | ServerMessage::ChangeAMode { .. } | ServerMessage::ChangePMode { .. }
                | ServerMessage::KeepAlive { .. } => {}
                ServerMessage::EquipItem { .. } | ServerMessage::RemoveItem { .. } | ServerMessage::RefreshItem { .. }
                | ServerMessage::EquippedItem { .. } => equip_count += 1,
                other => panic!("期望世界包，收到 {other:?}"),
            }
            if monster_count >= expected_world.0 && npc_count >= expected_world.1 {
                break;
            }
        }
        assert!(monster_count > 0, "地图应刷出怪物");
        assert!(npc_count > 0, "地图应刷出 NPC");
        assert!(monster_hp_ok, "怪物包应携带有效血量供客户端绘制血条");
        assert!(equip_count >= 2, "新角色应带武器与衣服两件装备（实际 {equip_count}）");

        // 把角色挪到怪物旁边，并保证下一步有可走格，验证攻击 → 受击 → 移动链路。
        let (teleport_x, teleport_y, attack_direction, walk_direction, walk_x, walk_y) = {
            let mut guard = state.lock().unwrap();
            let grid = guard.grid.clone().expect("地图网格应已加载");
            let around: [(u8, i32, i32); 4] = [(2, 1, 0), (6, -1, 0), (4, 0, 1), (0, 0, -1)];
            let mut chosen = None;
            // 中立守卫不可被攻击，不能作为战斗测试目标。
            for monster in guard.world.monsters.values().filter(|m| !rustcrystal_common::data::is_guard_ai(m.ai)) {
                for (_dir, dx, dy) in around {
                    let (px, py) = (monster.x + dx, monster.y + dy);
                    if !grid.is_walkable(px, py) { continue; }
                    for (wdir, wdx, wdy) in around {
                        let (wx, wy) = (px + wdx, py + wdy);
                        if grid.is_walkable(wx, wy) {
                            chosen = Some((px, py, direction_to(-dx, -dy), wdir, wx, wy));
                            break;
                        }
                    }
                    if chosen.is_some() { break; }
                }
                if chosen.is_some() { break; }
            }
            let (px, py, adir, wdir, wx, wy) = chosen.expect("找不到可攻击且可移动的位置");
            if let Some(character) = guard.accounts.get_mut("rusttest")
                .and_then(|a| a.characters.iter_mut().find(|c| c.index == index))
            {
                character.x = px;
                character.y = py;
            }
            (px, py, adir, wdir, wx, wy)
        };
        peer.send(ClientMessage::Attack { direction: attack_direction, spell: 0 });
        let mut hit = false;
        for _ in 0..40 {
            match peer.recv() {
                ServerMessage::DamageIndicator { .. }
                | ServerMessage::GainExperience { .. } => {
                    hit = true;
                    break;
                }
                ServerMessage::ObjectTurn { .. }
                | ServerMessage::ObjectAttack { .. }
                | ServerMessage::ObjectStruck { .. }
                | ServerMessage::ObjectDied { .. }
                | ServerMessage::ObjectRemove { .. }
                | ServerMessage::ObjectMonster(_)
                | ServerMessage::ObjectItem(_)
                | ServerMessage::CharacterStats(_)
                | ServerMessage::GainGold { .. }
                | ServerMessage::ObjectGold { .. }
                | ServerMessage::ObjectEffect { .. } | ServerMessage::ObjectProjectile { .. }
                | ServerMessage::AddBuff(_) | ServerMessage::RemoveBuff { .. }
                | ServerMessage::PauseBuff { .. } | ServerMessage::ObjectSpell { .. }
                | ServerMessage::SetConcentration { .. } | ServerMessage::SetElemental { .. }
                | ServerMessage::MagicCast { .. }
                | ServerMessage::ObjectMagic { .. }
                | ServerMessage::Chat { .. }
                | ServerMessage::ObjectWalk { .. } => {}
                other => panic!("期望战斗包，收到 {other:?}"),
            }
        }
        assert!(hit, "攻击应产生伤害或经验包");

        // 近战攻击后会话应进入冷却（原版 GameScene.AttackTime）。
        {
            let guard = state.lock().unwrap();
            let cooling = guard.sessions.values()
                .filter(|s| s.stage == Stage::Game)
                .any(|s| s.next_attack_at.is_some());
            assert!(cooling, "攻击后应设置 next_attack_at 冷却");
        }

        peer.send(ClientMessage::Walk { direction: walk_direction });
        let mut walked = false;
        for _ in 0..40 {
            match peer.recv() {
                ServerMessage::UserLocation { x: nx, y: ny, .. } => {
                    assert_eq!((nx, ny), (walk_x, walk_y),
                        "移动应到达可走格：({teleport_x}, {teleport_y}) -> ({walk_x}, {walk_y})，实际 ({nx}, {ny})");
                    walked = true;
                    break;
                }
                ServerMessage::ObjectWalk { .. }
                | ServerMessage::ObjectAttack { .. }
                | ServerMessage::ObjectStruck { .. }
                | ServerMessage::ObjectDied { .. }
                | ServerMessage::ObjectRemove { .. }
                | ServerMessage::ObjectMonster(_)
                | ServerMessage::ObjectNpc(_)
                | ServerMessage::ObjectTurn { .. }
                | ServerMessage::ObjectItem(_)
                | ServerMessage::CharacterStats(_)
                | ServerMessage::GainGold { .. }
                | ServerMessage::ObjectGold { .. }
                | ServerMessage::ObjectEffect { .. } | ServerMessage::ObjectProjectile { .. }
                | ServerMessage::AddBuff(_) | ServerMessage::RemoveBuff { .. }
                | ServerMessage::PauseBuff { .. } | ServerMessage::ObjectSpell { .. }
                | ServerMessage::SetConcentration { .. } | ServerMessage::SetElemental { .. }
                | ServerMessage::GainExperience { .. }
                | ServerMessage::DamageIndicator { .. }
                | ServerMessage::HealthChanged { .. }
                | ServerMessage::DuraChanged { .. }
                | ServerMessage::MagicLeveled { .. }
                | ServerMessage::Chat { .. } => {}
                other => panic!("期望移动包，收到 {other:?}"),
            }
        }
        assert!(walked, "移动应收到 UserLocation");

        peer.send(ClientMessage::Chat { message: "你好，Rust".to_string() });
        let mut chatted = false;
        for _ in 0..300 {
            match peer.recv() {
                ServerMessage::Chat { message, .. } => {
                    if message.contains("你好，Rust") {
                        chatted = true;
                        break;
                    }
                }
                ServerMessage::ObjectWalk { .. }
                | ServerMessage::ObjectAttack { .. }
                | ServerMessage::ObjectStruck { .. }
                | ServerMessage::ObjectDied { .. }
                | ServerMessage::ObjectRemove { .. }
                | ServerMessage::ObjectMonster(_)
                | ServerMessage::ObjectNpc(_)
                | ServerMessage::ObjectTurn { .. }
                | ServerMessage::ObjectItem(_)
                | ServerMessage::CharacterStats(_)
                | ServerMessage::GainGold { .. }
                | ServerMessage::ObjectGold { .. }
                | ServerMessage::ObjectEffect { .. } | ServerMessage::ObjectProjectile { .. }
                | ServerMessage::AddBuff(_) | ServerMessage::RemoveBuff { .. }
                | ServerMessage::PauseBuff { .. } | ServerMessage::ObjectSpell { .. }
                | ServerMessage::SetConcentration { .. } | ServerMessage::SetElemental { .. }
                | ServerMessage::DamageIndicator { .. }
                | ServerMessage::HealthChanged { .. } => {}
                other => panic!("期望 Chat，收到 {other:?}"),
            }
        }
        assert!(chatted, "聊天应收到广播");

        // 弓手远程攻击：换上木弓，站在怪物 3 格外发 RangeAttack，应产生远程动画与伤害。
        let ranged = {
            let mut guard = state.lock().unwrap();
            let grid = guard.grid.clone().expect("地图网格应已加载");
            let positions: Vec<(u32, i32, i32)> = guard.world.monsters.values()
                .filter(|m| !rustcrystal_common::data::is_guard_ai(m.ai))
                .map(|m| (m.object_id, m.x, m.y)).collect();
            let mut chosen = None;
            for (id, mx, my) in positions {
                for (dx, dy) in [(3, 0), (0, 3), (-3, 0), (0, -3)] {
                    let (px, py) = (mx + dx, my + dy);
                    if grid.is_walkable(px, py) {
                        chosen = Some((id, mx, my, px, py));
                        break;
                    }
                }
                if chosen.is_some() { break; }
            }
            let character = guard.accounts.get_mut("rusttest")
                .and_then(|a| a.characters.iter_mut().find(|c| c.index == index))
                .expect("测试角色应存在");
            character.class_id = 4;
            if let Some(weapon) = character.equipment.first_mut().and_then(|e| e.as_mut()) {
                weapon.item_index = 298; // 木弓，Shape=200 → 200/100=2
            }
            if let Some((_, _, _, px, py)) = chosen {
                character.x = px;
                character.y = py;
            }
            for session in guard.sessions.values_mut() {
                if session.stage == Stage::Game { session.next_attack_at = None; }
            }
            chosen.expect("找不到 3 格外的可站位置")
        };
        peer.send(ClientMessage::RangeAttack {
            direction: if ranged.3 < ranged.1 { 2 } else { 6 },
            x: ranged.3, y: ranged.4,
            target_id: ranged.0, target_x: ranged.1, target_y: ranged.2,
        });
        let response = peer.recv_until(|message| matches!(message,
            ServerMessage::ObjectRangeAttack { .. }
            | ServerMessage::DamageIndicator { .. }
            | ServerMessage::GainExperience { .. }
        ));
        match response {
            ServerMessage::ObjectRangeAttack { target_id, .. } => {
                assert_eq!(target_id, ranged.0, "远程动画应指向锁定的怪物");
            }
            ServerMessage::DamageIndicator { .. } | ServerMessage::GainExperience { .. } => {}
            other => panic!("期望远程攻击包，收到 {other:?}"),
        }
        {
            let guard = state.lock().unwrap();
            let cooling = guard.sessions.values()
                .filter(|s| s.stage == Stage::Game)
                .any(|s| s.next_attack_at.is_some());
            assert!(cooling, "远程攻击后应进入攻速冷却");
        }

        runtime.stop();
        let _ = std::fs::remove_file(&accounts);
    }

    #[test]
    fn login_is_single_session_and_only_allowed_from_login_stage() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let accounts = PathBuf::from("target").join("rustcrystal-login-guard-accounts.txt");
        let _ = std::fs::remove_file(&accounts);
        let state = Arc::new(Mutex::new(RuntimeState::new(&root, accounts.clone(), true)));
        {
            let mut guard = state.lock().unwrap();
            guard.start_map = "0".to_string();
            guard.start_pos = (288, 616);
            guard.maps_dir = root.join("Maps");
        }
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let maps: Vec<MapInfoEntry> = rustcrystal_common::data::parse_map_info(
            &root.join("Envir").join("MapInfo.txt")
        ).unwrap().into_iter().filter(|m| m.file == "0").collect();
        let mut runtime = Runtime::new(state.clone(), logs, maps);
        let addr = runtime.start("127.0.0.1", 0).unwrap();
        let port = addr.rsplit(':').next().unwrap().parse::<u16>().unwrap();

        let mut first = Peer::connect(port);
        let nonce = match first.recv() {
            ServerMessage::Connected { nonce } => nonce,
            other => panic!("期望 Connected，收到 {other:?}"),
        };
        first.send(ClientMessage::Login {
            account: "guarduser".into(), password: "123456".into(), nonce: nonce.clone(),
        });
        assert!(matches!(first.recv(), ServerMessage::LoginSuccess { .. }));

        // 已进入选人阶段的同一连接不能再次 Login 把会话切回 Login/改绑账号。
        first.send(ClientMessage::Login {
            account: "guarduser".into(), password: "123456".into(), nonce,
        });
        assert!(matches!(first.recv(), ServerMessage::Login { result: 4 }));

        // 注册只允许在 Login 阶段进行。
        first.send(ClientMessage::NewAccount {
            account: "late_register".into(), password: "123456".into(), user_name: "Late".into(),
        });
        assert!(matches!(first.recv(), ServerMessage::NewAccount { result: 1 }));

        // 同账号的第二个连接必须被拒绝，不能产生两个 Session 驱动同一角色。
        let mut second = Peer::connect(port);
        let second_nonce = match second.recv() {
            ServerMessage::Connected { nonce } => nonce,
            other => panic!("期望 Connected，收到 {other:?}"),
        };
        second.send(ClientMessage::Login {
            account: "guarduser".into(), password: "123456".into(), nonce: second_nonce,
        });
        assert!(matches!(second.recv(), ServerMessage::Login { result: 4 }));

        runtime.stop();
        let _ = std::fs::remove_file(&accounts);
    }

    #[test]
    fn inventory_magic_and_pickup_flow() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let accounts = PathBuf::from("target").join("rustcrystal-test-items-accounts.txt");
        let _ = std::fs::remove_file(&accounts);
        let state = Arc::new(Mutex::new(RuntimeState::new(&root, accounts.clone(), true)));
        {
            let mut guard = state.lock().unwrap();
            guard.start_map = "0".to_string();
            guard.start_pos = (288, 616);
            guard.maps_dir = root.join("Maps");
        }
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let maps: Vec<MapInfoEntry> = rustcrystal_common::data::parse_map_info(
            &root.join("Envir").join("MapInfo.txt")
        ).unwrap().into_iter().filter(|m| m.file == "0").collect();
        let mut runtime = Runtime::new(state.clone(), logs, maps);
        let addr = runtime.start("127.0.0.1", 0).unwrap();
        let port = addr.rsplit(':').next().unwrap().parse::<u16>().unwrap();

        let mut peer = Peer::connect(port);
        let nonce = match peer.recv() {
            ServerMessage::Connected { nonce } => nonce,
            other => panic!("期望 Connected，收到 {other:?}"),
        };
        peer.send(ClientMessage::ClientVersion { hash: vec![0x52; 16] });
        assert!(matches!(peer.recv(), ServerMessage::ClientVersion { result: 1 }));
        peer.send(ClientMessage::Login {
            account: "itemuser".to_string(), password: "123456".to_string(), nonce,
        });
        assert!(matches!(peer.recv(), ServerMessage::LoginSuccess { .. }));
        peer.send(ClientMessage::NewCharacter {
            name: "物品测试".to_string(), gender: 0, class_id: 1,
        });
        let index = match peer.recv() {
            ServerMessage::NewCharacterSuccess { info } => info.index,
            other => panic!("期望 NewCharacterSuccess，收到 {other:?}"),
        };
        peer.send(ClientMessage::StartGame { index });
        assert!(matches!(peer.recv(), ServerMessage::StartGame { result: 4, .. }));
        assert!(matches!(peer.recv(), ServerMessage::MapInformation(_)));
        assert!(matches!(peer.recv(), ServerMessage::UserInformation(_)));
        assert!(matches!(peer.recv(), ServerMessage::UserLocation { .. }));

        // 读取进图后的 loadout：应有初始物品与技能。
        let (mut gained, mut magics, mut equips) = (0, 0, 0);
        let mut done = false;
        for _ in 0..300 {
            match peer.recv() {
                ServerMessage::GainedItem(_) => gained += 1,
                ServerMessage::NewMagic(_) => magics += 1,
                ServerMessage::EquipItem { .. } | ServerMessage::RemoveItem { .. } | ServerMessage::RefreshItem { .. } | ServerMessage::EquippedItem { .. } => {
                    equips += 1;
                    assert!(equips <= 14, "装备槽最多 14 个");
                }
                ServerMessage::PlayerUpdate { .. }
                | ServerMessage::NewItemInfo(_) | ServerMessage::CharacterStats(_)
                | ServerMessage::ObjectItem(_) | ServerMessage::ObjectGold { .. }
                | ServerMessage::GainGold { .. } | ServerMessage::ObjectEffect { .. } | ServerMessage::ObjectProjectile { .. }
                | ServerMessage::AddBuff(_) | ServerMessage::RemoveBuff { .. }
                | ServerMessage::PauseBuff { .. } | ServerMessage::ObjectSpell { .. }
                | ServerMessage::SetConcentration { .. } | ServerMessage::SetElemental { .. } => {}
                ServerMessage::ObjectMonster(_) | ServerMessage::ObjectNpc(_)
                | ServerMessage::ObjectWalk { .. } | ServerMessage::ObjectTurn { .. }
                | ServerMessage::ChangeAMode { .. } | ServerMessage::ChangePMode { .. }
                | ServerMessage::KeepAlive { .. } => { done = true; }
                other => panic!("期望进图包，收到 {other:?}"),
            }
            // 至少收到物品和技能，且已进入世界包阶段。
            if gained >= 2 && magics >= 1 && done { break; }
        }
        assert!(gained >= 2, "新角色应有初始消耗品，实际 {gained}");
        assert!(magics >= 1, "新角色应学会初始技能，实际 {magics}");
        assert!(equips >= 1, "新角色应下发已穿戴的初始武器，实际 {equips}");
        // 丢弃整图刷出的怪物包，避免后续断言被上千条 ObjectMonster 淹没。
        peer.discard_world_monsters();

        // 清空怪物，避免 AI 包干扰后续断言。
        {
            let mut guard = state.lock().unwrap();
            guard.world.monsters.clear();
        }
        // 施放火球术（31）：C# `HumanObject.Magic` 回 `S.UserLocation` + `S.Magic{Spell,TargetID,Cast,Level}`
        // 与扣蓝 `S.HealthChanged`；`S.MagicCast` 是仅含 Spell 的旧包，不再用于本人施法结果。
        peer.send(ClientMessage::Magic { object_id: 0, spell: 31, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false });
        let mut cast = false;
        let mut user_location = false;
        for _ in 0..800 {
            match peer.recv() {
                ServerMessage::Magic { spell, cast: true, .. } if spell == 31 => cast = true,
                ServerMessage::UserLocation { .. } => user_location = true,
                ServerMessage::MagicCast { spell } => { assert_eq!(spell, 31); }
                ServerMessage::HealthChanged { .. } | ServerMessage::Chat { .. }
                | ServerMessage::ObjectMagic { .. } | ServerMessage::ObjectWalk { .. }
                | ServerMessage::ObjectAttack { .. } | ServerMessage::ObjectStruck { .. }
                | ServerMessage::DamageIndicator { .. } | ServerMessage::ObjectDied { .. }
                | ServerMessage::ObjectRemove { .. } | ServerMessage::ObjectMonster(_)
                | ServerMessage::ObjectNpc(_) | ServerMessage::ObjectItem(_)
                | ServerMessage::CharacterStats(_)
                | ServerMessage::GainGold { .. }
                | ServerMessage::ObjectGold { .. }
                | ServerMessage::ObjectEffect { .. } | ServerMessage::ObjectProjectile { .. }
                | ServerMessage::AddBuff(_) | ServerMessage::RemoveBuff { .. }
                | ServerMessage::PauseBuff { .. } | ServerMessage::ObjectSpell { .. }
                | ServerMessage::SetConcentration { .. } | ServerMessage::SetElemental { .. }
                | ServerMessage::NewMagic(_)
                | ServerMessage::ObjectTurn { .. } => {}
                other => panic!("期望技能包，收到 {other:?}"),
            }
            if cast && user_location { break; }
        }
        assert!(cast, "施放火球术应收到 S.Magic{{Cast:true}}");
        assert!(user_location, "施放成功应回 S.UserLocation 同步朝向");

        // 在角色脚边放一件掉落物，验证拾取入包。
        let (object_id, item_unique) = {
            let mut guard = state.lock().unwrap();
            let (px, py) = {
                let c = guard.accounts.get("itemuser").unwrap()
                    .characters.iter().find(|c| c.index == index).unwrap();
                (c.x, c.y)
            };
            let item = guard.make_item(221, 1).unwrap(); // 木剑
            let unique = item.unique_id;
            let oid = guard.world.next_object_id;
            guard.world.next_object_id += 1;
            guard.world.ground_items.insert(oid, crate::state::GroundItem {
                object_id: oid, item, name: "木剑".into(), image: 54, grade: 2,
                x: px, y: py, from_monster: true, is_gold: false, gold_amount: 0,
            });
            (oid, unique)
        };
        peer.send(ClientMessage::PickUp { object_id });
        let mut picked = false;
        for _ in 0..30 {
            match peer.recv() {
                ServerMessage::GainedItem(item) => {
                    assert_eq!(item.unique_id, item_unique);
                    picked = true;
                    break;
                }
                ServerMessage::ObjectRemove { .. } | ServerMessage::Chat { .. }
                | ServerMessage::ObjectWalk { .. } | ServerMessage::KeepAlive { .. }
                | ServerMessage::ObjectTurn { .. } | ServerMessage::ObjectAttack { .. }
                | ServerMessage::ObjectStruck { .. } | ServerMessage::DamageIndicator { .. }
                | ServerMessage::ObjectDied { .. } | ServerMessage::ObjectMonster(_)
                | ServerMessage::ObjectNpc(_) | ServerMessage::ObjectItem(_)
                | ServerMessage::CharacterStats(_)
                | ServerMessage::GainGold { .. }
                | ServerMessage::ObjectGold { .. }
                | ServerMessage::ObjectEffect { .. } | ServerMessage::ObjectProjectile { .. }
                | ServerMessage::AddBuff(_) | ServerMessage::RemoveBuff { .. }
                | ServerMessage::PauseBuff { .. } | ServerMessage::ObjectSpell { .. }
                | ServerMessage::SetConcentration { .. } | ServerMessage::SetElemental { .. }
                | ServerMessage::ObjectMagic { .. } | ServerMessage::MagicCast { .. }
                | ServerMessage::Magic { .. } | ServerMessage::UserLocation { .. }
                | ServerMessage::MagicDelay { .. }
                | ServerMessage::HealthChanged { .. }
                | ServerMessage::DuraChanged { .. }
                | ServerMessage::MagicLeveled { .. }
                | ServerMessage::NewItemInfo(_) => {}
                other => panic!("期望拾取包，收到 {other:?}"),
            }
        }
        assert!(picked, "拾取应收到 GainedItem");
        // 校验背包确实增加。
        let bag_len = {
            let guard = state.lock().unwrap();
            guard.accounts.get("itemuser").unwrap()
                .characters.iter().find(|c| c.index == index).unwrap().inventory
                .iter().filter(|s| s.is_some()).count()
        };
        assert!(bag_len >= 3, "拾取后背包应至少 3 件，实际 {bag_len}");

        runtime.stop();
        let _ = std::fs::remove_file(&accounts);
    }

    #[test]
    fn special_effects_flow() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let accounts = PathBuf::from("target").join("rustcrystal-test-effects-accounts.txt");
        let _ = std::fs::remove_file(&accounts);
        let state = Arc::new(Mutex::new(RuntimeState::new(&root, accounts.clone(), true)));
        {
            let mut guard = state.lock().unwrap();
            guard.start_map = "0".to_string();
            guard.start_pos = (288, 616);
            guard.maps_dir = root.join("Maps");
        }
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let maps: Vec<MapInfoEntry> = rustcrystal_common::data::parse_map_info(
            &root.join("Envir").join("MapInfo.txt")
        ).unwrap().into_iter().filter(|m| m.file == "0").collect();
        let mut runtime = Runtime::new(state.clone(), logs, maps);
        let addr = runtime.start("127.0.0.1", 0).unwrap();
        let port = addr.rsplit(':').next().unwrap().parse::<u16>().unwrap();

        let mut peer = Peer::connect(port);
        let nonce = match peer.recv() {
            ServerMessage::Connected { nonce } => nonce,
            other => panic!("期望 Connected，收到 {other:?}"),
        };
        peer.send(ClientMessage::ClientVersion { hash: vec![0x52; 16] });
        assert!(matches!(peer.recv(), ServerMessage::ClientVersion { result: 1 }));
        peer.send(ClientMessage::Login {
            account: "effectuser".to_string(), password: "123456".to_string(), nonce,
        });
        assert!(matches!(peer.recv(), ServerMessage::LoginSuccess { .. }));
        peer.send(ClientMessage::NewCharacter {
            name: "效果测试".to_string(), gender: 0, class_id: 2,
        });
        let index = match peer.recv() {
            ServerMessage::NewCharacterSuccess { info } => info.index,
            other => panic!("期望 NewCharacterSuccess，收到 {other:?}"),
        };
        peer.send(ClientMessage::StartGame { index });
        assert!(matches!(peer.recv(), ServerMessage::StartGame { result: 4, .. }));
        assert!(matches!(peer.recv(), ServerMessage::MapInformation(_)));
        assert!(matches!(peer.recv(), ServerMessage::UserInformation(_)));
        assert!(matches!(peer.recv(), ServerMessage::UserLocation { .. }));

        // 进图后应收到装备属性汇总包。
        let mut got_stats = false;
        for _ in 0..400 {
            match peer.recv() {
                ServerMessage::CharacterStats(stats) => {
                    assert!(stats.max_hp > 0 && stats.bag_weight > 0, "属性应按职业等级计算");
                    got_stats = true;
                    break;
                }
                ServerMessage::NewItemInfo(_) | ServerMessage::GainedItem(_)
                | ServerMessage::NewMagic(_) | ServerMessage::EquipItem { .. } | ServerMessage::RemoveItem { .. } | ServerMessage::RefreshItem { .. }
                | ServerMessage::EquippedItem { .. } | ServerMessage::PlayerUpdate { .. }
                | ServerMessage::ObjectMonster(_) | ServerMessage::ObjectNpc(_)
                | ServerMessage::ObjectWalk { .. } | ServerMessage::ObjectTurn { .. }
                | ServerMessage::ObjectItem(_) | ServerMessage::ObjectGold { .. }
                | ServerMessage::GainGold { .. } | ServerMessage::ObjectEffect { .. } | ServerMessage::ObjectProjectile { .. }
                | ServerMessage::AddBuff(_) | ServerMessage::RemoveBuff { .. }
                | ServerMessage::PauseBuff { .. } | ServerMessage::ObjectSpell { .. }
                | ServerMessage::SetConcentration { .. } | ServerMessage::SetElemental { .. }
                | ServerMessage::ChangeAMode { .. } | ServerMessage::ChangePMode { .. }
                | ServerMessage::KeepAlive { .. } => {}
                other => panic!("期望进图包，收到 {other:?}"),
            }
        }
        assert!(got_stats, "进图应下发 CharacterStats");

        // 把进图后排队的怪物/NPC 世界包读完，避免干扰后续技能断言。
        let (expected_monsters, expected_npcs) = {
            let guard = state.lock().unwrap();
            let (px, py) = guard.accounts.get("effectuser")
                .and_then(|a| a.characters.iter().find(|c| c.index == index))
                .map(|c| (c.x, c.y)).unwrap();
            let in_range = |mx: i32, my: i32| (mx - px).abs() <= 16 && (my - py).abs() <= 16;
            (
                guard.world.monsters.values().filter(|m| in_range(m.x, m.y)).count(),
                guard.world.npcs.values().filter(|n| in_range(n.x, n.y)).count(),
            )
        };
        let (mut seen_monsters, mut seen_npcs) = (0usize, 0usize);
        for _ in 0..(expected_monsters + expected_npcs + 120) {
            match peer.recv() {
                ServerMessage::ObjectMonster(_) => seen_monsters += 1,
                ServerMessage::ObjectNpc(_) => seen_npcs += 1,
                ServerMessage::ObjectWalk { .. } | ServerMessage::ObjectTurn { .. }
                | ServerMessage::ObjectAttack { .. } | ServerMessage::ObjectStruck { .. }
                | ServerMessage::ObjectDied { .. } | ServerMessage::ObjectRemove { .. }
                | ServerMessage::DamageIndicator { .. } | ServerMessage::ObjectHealth { .. }
                | ServerMessage::Chat { .. }
                | ServerMessage::ObjectItem(_) | ServerMessage::ObjectGold { .. }
                | ServerMessage::GainGold { .. } | ServerMessage::ObjectEffect { .. } | ServerMessage::ObjectProjectile { .. }
                | ServerMessage::AddBuff(_) | ServerMessage::RemoveBuff { .. }
                | ServerMessage::PauseBuff { .. } | ServerMessage::ObjectSpell { .. }
                | ServerMessage::SetConcentration { .. } | ServerMessage::SetElemental { .. }
                | ServerMessage::CharacterStats(_) | ServerMessage::KeepAlive { .. } => {}
                other => panic!("期望世界包，收到 {other:?}"),
            }
            if seen_monsters >= expected_monsters && seen_npcs >= expected_npcs { break; }
        }

        // 准备：低血量、高蓝量，清空怪物后放一只可控目标，并补学毒/召唤技能。
        let target_id = {
            let mut guard = state.lock().unwrap();
            // 中立守卫不可被技能伤害，测试目标必须是普通怪。
            let Some(monster) = guard.world.monsters.values()
                .find(|m| !rustcrystal_common::data::is_guard_ai(m.ai)).cloned()
            else { panic!("地图应刷出可攻击怪物"); };
            guard.world.monsters.clear();
            let mut target = monster;
            // 目标须在 `FindObject(targetID, 10)` 范围内（C# 施毒术要求 target != null）。
            target.x = 295;
            target.y = 618;
            target.hp = target.max_hp;
            target.buffs.clear();
            target.wake_at = std::time::Instant::now() + Duration::from_secs(3600);
            let tid = target.object_id;
            guard.world.monsters.insert(tid, target);
            let amulet_idx = guard.entities.items.iter()
                .find(|(_, i)| i.kind == 8 && i.shape == 0).map(|(k, _)| *k);
            let poison_idx = guard.entities.items.iter()
                .find(|(_, i)| i.kind == 8 && i.shape == 1).map(|(k, _)| *k);
            if let Some(character) = guard.accounts.get_mut("effectuser")
                .and_then(|a| a.characters.iter_mut().find(|c| c.index == index))
            {
                character.hp = 5;
                character.mp = 300;
                if let Some(item_index) = amulet_idx {
                    character.equipment[11] = Some(crate::state::CharacterItem {
                        unique_id: 9001, item_index, count: 10,
                        ..Default::default()
                    });
                }
                if let Some(item_index) = poison_idx {
                    character.equipment[12] = Some(crate::state::CharacterItem {
                        unique_id: 9002, item_index, count: 10,
                        ..Default::default()
                    });
                }
                for spell in [63u8, 65u8] {
                    if !character.magics.iter().any(|m| m.spell == spell) {
                        character.magics.push(crate::state::CharacterMagic {
                            spell, level: 1, experience: 0, key: 0, cast_time_ms: 0,
                        });
                    }
                }
            }
            tid
        };

        // 治愈术（61）：C# `HumanObject.Healing` 延时 500ms 的 `CompleteMagic` 只在目标未满血时累加
        // `HealAmount`，随后 `Process` 每 600ms 结算 `5 + Level/10 + HealAmount/10` 回血并下发
        // `S.HealthChanged`（无 `StatusEffect` 治疗包）。
        peer.send(ClientMessage::Magic { object_id: 0, spell: 61, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false });
        let mut heal_cast = false;
        let mut healed = false;
        for _ in 0..2000 {
            match peer.recv() {
                ServerMessage::Magic { spell, cast, .. } if spell == 61 => {
                    assert!(cast, "治愈术应成功施放");
                    heal_cast = true;
                }
                ServerMessage::HealthChanged { hp, .. } if hp > 5 => healed = true,
                ServerMessage::Magic { .. } | ServerMessage::UserLocation { .. }
                | ServerMessage::MagicCast { .. } | ServerMessage::ObjectMagic { .. }
                | ServerMessage::HealthChanged { .. } | ServerMessage::Chat { .. }
                | ServerMessage::ObjectWalk { .. } | ServerMessage::ObjectTurn { .. }
                | ServerMessage::ObjectAttack { .. } | ServerMessage::ObjectStruck { .. }
                | ServerMessage::DamageIndicator { .. } | ServerMessage::ObjectDied { .. }
                | ServerMessage::ObjectRemove { .. } | ServerMessage::ObjectMonster(_)
                | ServerMessage::ObjectNpc(_) | ServerMessage::ObjectItem(_)
                | ServerMessage::ObjectGold { .. } | ServerMessage::GainGold { .. }
                | ServerMessage::ObjectEffect { .. } | ServerMessage::ObjectProjectile { .. }
                | ServerMessage::AddBuff(_) | ServerMessage::RemoveBuff { .. }
                | ServerMessage::PauseBuff { .. } | ServerMessage::ObjectSpell { .. }
                | ServerMessage::SetConcentration { .. } | ServerMessage::SetElemental { .. } | ServerMessage::CharacterStats(_)
                | ServerMessage::DuraChanged { .. } | ServerMessage::MagicLeveled { .. }
                | ServerMessage::MagicDelay { .. }
                | ServerMessage::ChangeAMode { .. } | ServerMessage::ChangePMode { .. }
                | ServerMessage::KeepAlive { .. } => {}
                other => panic!("期望治疗包，收到 {other:?}"),
            }
            if heal_cast && healed { break; }
        }
        assert!(heal_cast, "治愈术应回 S.Magic{{Cast:true}}");
        assert!(healed, "治愈术经 HealAmount 延时结算应回复生命");

        // 施毒术（63）：需要装备栏毒药（shape 1），`CompleteMagic` 真实扣 1 张并施加 Green 毒；
        // 中毒状态通过 `S.ObjectMonster` 的 `poison` 位标志同步。
        peer.send(ClientMessage::Magic { object_id: 0, spell: 63, direction: 2, target_id, x: 0, y: 0, spell_target_lock: false });
        let mut poisoned = false;
        for _ in 0..120 {
            match peer.recv() {
                ServerMessage::ObjectMonster(monster)
                    if monster.object_id == target_id && monster.poison != 0 => poisoned = true,
                ServerMessage::DamageIndicator { .. } | ServerMessage::ObjectStruck { .. }
                | ServerMessage::MagicCast { .. } | ServerMessage::ObjectMagic { .. }
                | ServerMessage::Magic { .. } | ServerMessage::UserLocation { .. }
                | ServerMessage::MagicDelay { .. } | ServerMessage::MagicLeveled { .. }
                | ServerMessage::GainExperience { .. }
                | ServerMessage::Chat { .. } | ServerMessage::HealthChanged { .. }
                | ServerMessage::ObjectDied { .. } | ServerMessage::ObjectRemove { .. }
                | ServerMessage::ObjectWalk { .. } | ServerMessage::ObjectTurn { .. }
                | ServerMessage::ObjectAttack { .. } | ServerMessage::ObjectMonster(_)
                | ServerMessage::ObjectNpc(_) | ServerMessage::ObjectItem(_)
                | ServerMessage::ObjectGold { .. } | ServerMessage::GainGold { .. }
                | ServerMessage::ObjectEffect { .. } | ServerMessage::ObjectProjectile { .. }
                | ServerMessage::AddBuff(_) | ServerMessage::RemoveBuff { .. }
                | ServerMessage::PauseBuff { .. } | ServerMessage::ObjectSpell { .. }
                | ServerMessage::SetConcentration { .. } | ServerMessage::SetElemental { .. } | ServerMessage::CharacterStats(_)
                | ServerMessage::DuraChanged { .. } | ServerMessage::DeleteItem { .. }
                | ServerMessage::ChangeAMode { .. } | ServerMessage::ChangePMode { .. }
                | ServerMessage::KeepAlive { .. } => {}
                other => panic!("期望中毒包，收到 {other:?}"),
            }
            if poisoned { break; }
        }
        assert!(poisoned, "施毒术应广播中毒状态");
        let poison_count = {
            let guard = state.lock().unwrap();
            guard.world.monsters.get(&target_id)
                .map(|m| m.poisons.iter().filter(|p| p.ptype & rustcrystal_common::data::poison_type::GREEN != 0).count())
                .unwrap_or(0)
        };
        assert!(poison_count > 0, "怪物应处于绿毒状态");

        // 召唤骷髅：专属召唤效果应新增召唤兽对象。
        peer.send(ClientMessage::Magic { object_id: 0, spell: 65, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false });
        let mut summoned = false;
        for _ in 0..120 {
            match peer.recv() {
                ServerMessage::ObjectMonster(m) if m.name == "变异骷髅" => summoned = true,
                ServerMessage::Magic { .. } | ServerMessage::UserLocation { .. }
                | ServerMessage::MagicCast { .. } | ServerMessage::ObjectMagic { .. }
                | ServerMessage::MagicDelay { .. } | ServerMessage::MagicLeveled { .. }
                | ServerMessage::Chat { .. } | ServerMessage::HealthChanged { .. }
                | ServerMessage::ObjectWalk { .. } | ServerMessage::ObjectTurn { .. }
                | ServerMessage::ObjectAttack { .. } | ServerMessage::ObjectStruck { .. }
                | ServerMessage::DamageIndicator { .. } | ServerMessage::ObjectDied { .. }
                | ServerMessage::ObjectRemove { .. } | ServerMessage::ObjectNpc(_)
                | ServerMessage::ObjectMonster(_)
                | ServerMessage::ObjectItem(_) | ServerMessage::ObjectGold { .. }
                | ServerMessage::GainGold { .. } | ServerMessage::ObjectEffect { .. } | ServerMessage::ObjectProjectile { .. }
                | ServerMessage::AddBuff(_) | ServerMessage::RemoveBuff { .. }
                | ServerMessage::PauseBuff { .. } | ServerMessage::ObjectSpell { .. }
                | ServerMessage::SetConcentration { .. } | ServerMessage::SetElemental { .. }
                | ServerMessage::CharacterStats(_) | ServerMessage::KeepAlive { .. }
                | ServerMessage::DuraChanged { .. } | ServerMessage::DeleteItem { .. } => {}
                other => panic!("期望召唤包，收到 {other:?}"),
            }
            if summoned { break; }
        }
        assert!(summoned, "召唤技能应产生召唤兽");
        let pet_count = {
            let guard = state.lock().unwrap();
            guard.world.monsters.values().filter(|m| m.is_pet).count()
        };
        assert!(pet_count > 0, "世界中应存在召唤兽");

        // 金币掉落拾取：地面金币应直接增加角色金币，而非进背包。
        let gold_object = {
            let mut guard = state.lock().unwrap();
            let (px, py) = guard.accounts.get("effectuser").unwrap()
                .characters.iter().find(|c| c.index == index).map(|c| (c.x, c.y)).unwrap();
            let oid = guard.world.next_object_id;
            guard.world.next_object_id += 1;
            guard.world.ground_items.insert(oid, crate::state::GroundItem {
                object_id: oid, item: Default::default(), name: "金币×120".into(),
                image: 0, grade: 0, x: px, y: py, from_monster: true,
                is_gold: true, gold_amount: 120,
            });
            oid
        };
        peer.send(ClientMessage::PickUp { object_id: gold_object });
        let mut gained_gold = false;
        for _ in 0..60 {
            match peer.recv() {
                ServerMessage::GainGold { amount, total } => {
                    assert_eq!(amount, 120);
                    assert!(total >= 120);
                    gained_gold = true;
                    break;
                }
                ServerMessage::ObjectRemove { .. } | ServerMessage::Chat { .. }
                | ServerMessage::MagicCast { .. } | ServerMessage::ObjectMagic { .. }
                | ServerMessage::Magic { .. } | ServerMessage::UserLocation { .. }
                | ServerMessage::MagicDelay { .. }
                | ServerMessage::HealthChanged { .. } | ServerMessage::ObjectWalk { .. }
                | ServerMessage::ObjectTurn { .. } | ServerMessage::ObjectAttack { .. }
                | ServerMessage::ObjectStruck { .. } | ServerMessage::DamageIndicator { .. }
                | ServerMessage::ObjectDied { .. } | ServerMessage::ObjectMonster(_)
                | ServerMessage::ObjectNpc(_) | ServerMessage::ObjectItem(_)
                | ServerMessage::ObjectGold { .. } | ServerMessage::ObjectEffect { .. } | ServerMessage::ObjectProjectile { .. }
                | ServerMessage::AddBuff(_) | ServerMessage::RemoveBuff { .. }
                | ServerMessage::PauseBuff { .. } | ServerMessage::ObjectSpell { .. }
                | ServerMessage::SetConcentration { .. } | ServerMessage::SetElemental { .. }
                | ServerMessage::CharacterStats(_) | ServerMessage::KeepAlive { .. }
                | ServerMessage::MagicLeveled { .. } | ServerMessage::DuraChanged { .. }
                | ServerMessage::ChangeAMode { .. } | ServerMessage::ChangePMode { .. } => {}
                other => panic!("期望金币包，收到 {other:?}"),
            }
        }
        assert!(gained_gold, "拾取金币应收到 GainGold");

        // 卸下装备后应重新下发包含专属属性的 CharacterStats。
        let (equip_uid, free_bag) = {
            let guard = state.lock().unwrap();
            let c = guard.accounts.get("effectuser").unwrap()
                .characters.iter().find(|c| c.index == index).unwrap();
            let uid = c.equipment[0].as_ref().map(|it| it.unique_id).unwrap_or(0);
            let free = c.inventory.iter().position(|it| it.is_none()).unwrap_or(6);
            (uid, free)
        };
        peer.send(ClientMessage::RemoveItem { grid: 0, unique_id: equip_uid, to: free_bag as i32 });
        let mut stats_after_unequip = false;
        for _ in 0..60 {
            match peer.recv() {
                ServerMessage::CharacterStats(_) => { stats_after_unequip = true; break; }
                ServerMessage::EquipItem { .. } | ServerMessage::RemoveItem { .. } | ServerMessage::RefreshItem { .. } | ServerMessage::Chat { .. }
                | ServerMessage::PlayerUpdate { .. } | ServerMessage::EquippedItem { .. }
                | ServerMessage::MagicCast { .. } | ServerMessage::ObjectMagic { .. }
                | ServerMessage::Magic { .. } | ServerMessage::UserLocation { .. }
                | ServerMessage::MagicDelay { .. } | ServerMessage::MagicLeveled { .. }
                | ServerMessage::HealthChanged { .. } | ServerMessage::ObjectWalk { .. }
                | ServerMessage::ObjectTurn { .. } | ServerMessage::ObjectAttack { .. }
                | ServerMessage::ObjectStruck { .. } | ServerMessage::DamageIndicator { .. }
                | ServerMessage::ObjectDied { .. } | ServerMessage::ObjectRemove { .. }
                | ServerMessage::ObjectMonster(_) | ServerMessage::ObjectNpc(_)
                | ServerMessage::ObjectItem(_) | ServerMessage::ObjectGold { .. }
                | ServerMessage::GainGold { .. } | ServerMessage::ObjectEffect { .. } | ServerMessage::ObjectProjectile { .. }
                | ServerMessage::AddBuff(_) | ServerMessage::RemoveBuff { .. }
                | ServerMessage::PauseBuff { .. } | ServerMessage::ObjectSpell { .. }
                | ServerMessage::SetConcentration { .. } | ServerMessage::SetElemental { .. }
                | ServerMessage::ChangeAMode { .. } | ServerMessage::ChangePMode { .. }
                | ServerMessage::KeepAlive { .. } => {}
                other => panic!("期望属性包，收到 {other:?}"),
            }
        }
        assert!(stats_after_unequip, "装备变化应刷新 CharacterStats");

        // 阶段 35：魔法盾(43，纵切回退) 走真实 Buff 系统：本人收 S.AddBuff（带 AC 加成），
        // 广播 S.ObjectEffect{MagicShieldUp}；到期后收 S.RemoveBuff 并广播 S.ObjectEffect{MagicShieldDown}。
        let (player_object_id, shield_buff_type) = {
            let mut guard = state.lock().unwrap();
            let sid = guard.sessions.values()
                .find(|s| s.account.as_deref() == Some("effectuser")).unwrap().id;
            let oid = guard.sessions.get(&sid).unwrap().object_id;
            let ch = guard.accounts.get_mut("effectuser").unwrap()
                .characters.iter_mut().find(|c| c.index == index).unwrap();
            ch.mp = 500;
            ch.spell_time_ms = 0;
            ch.action_time_ms = 0;
            ch.attack_time_ms = 0;
            if !ch.magics.iter().any(|m| m.spell == 43) {
                ch.magics.push(crate::state::CharacterMagic {
                    spell: 43, level: 1, experience: 0, key: 0, cast_time_ms: 0,
                });
            }
            (oid, rustcrystal_common::data::buff_type::MAGIC_SHIELD)
        };
        peer.send(ClientMessage::Magic {
            object_id: 0, spell: 43, direction: 2, target_id: 0, x: 0, y: 0,
            spell_target_lock: false,
        });
        let mut shield_cast = false;
        let mut shield_buff = false;
        let mut shield_up = false;
        for _ in 0..400 {
            match peer.recv() {
                ServerMessage::Magic { spell: 43, cast, .. } => {
                    assert!(cast, "魔法盾应施放成功");
                    shield_cast = true;
                }
                ServerMessage::AddBuff(b)
                    if b.buff_type == shield_buff_type && b.object_id == player_object_id =>
                {
                    assert_eq!(b.expire_time, 30_000, "魔法盾默认持续 30 秒");
                    assert_eq!(
                        b.stats,
                        vec![
                            (rustcrystal_common::data::stat::MIN_AC, 4),
                            (rustcrystal_common::data::stat::MAX_AC, 4),
                        ],
                        "魔法盾 Buff 应带 AC +4（按 Stat 升序）",
                    );
                    shield_buff = true;
                }
                ServerMessage::ObjectEffect { object_id, effect, .. }
                    if object_id == player_object_id && effect == 6 =>
                {
                    shield_up = true;
                }
                ServerMessage::Magic { .. } | ServerMessage::UserLocation { .. }
                | ServerMessage::MagicCast { .. } | ServerMessage::ObjectMagic { .. }
                | ServerMessage::MagicDelay { .. } | ServerMessage::MagicLeveled { .. }
                | ServerMessage::Chat { .. } | ServerMessage::HealthChanged { .. }
                | ServerMessage::ObjectWalk { .. } | ServerMessage::ObjectTurn { .. }
                | ServerMessage::ObjectAttack { .. } | ServerMessage::ObjectStruck { .. }
                | ServerMessage::DamageIndicator { .. } | ServerMessage::ObjectDied { .. }
                | ServerMessage::ObjectRemove { .. } | ServerMessage::ObjectMonster(_)
                | ServerMessage::ObjectNpc(_) | ServerMessage::ObjectItem(_)
                | ServerMessage::ObjectGold { .. } | ServerMessage::GainGold { .. }
                | ServerMessage::ObjectEffect { .. } | ServerMessage::ObjectProjectile { .. }
                | ServerMessage::AddBuff(_) | ServerMessage::RemoveBuff { .. }
                | ServerMessage::PauseBuff { .. } | ServerMessage::ObjectSpell { .. }
                | ServerMessage::SetConcentration { .. } | ServerMessage::SetElemental { .. }
                | ServerMessage::CharacterStats(_) | ServerMessage::DuraChanged { .. }
                | ServerMessage::ChangeAMode { .. } | ServerMessage::ChangePMode { .. }
                | ServerMessage::KeepAlive { .. } => {}
                other => panic!("期望魔法盾包，收到 {other:?}"),
            }
            if shield_cast && shield_buff && shield_up { break; }
        }
        assert!(shield_cast, "魔法盾应回 S.Magic{{Cast:true}}");
        assert!(shield_buff, "施放魔法盾应给本人下发 S.AddBuff");
        assert!(shield_up, "施放魔法盾应广播 S.ObjectEffect{{MagicShieldUp}}");

        // 推进 31 秒模拟时间：Buff 到期后本人收 S.RemoveBuff，广播 S.ObjectEffect{MagicShieldDown}。
        {
            let mut guard = state.lock().unwrap();
            guard.time_ms += 31_000;
        }
        let mut shield_removed = false;
        let mut shield_down = false;
        for _ in 0..600 {
            match peer.recv() {
                ServerMessage::RemoveBuff { buff_type, object_id }
                    if buff_type == shield_buff_type && object_id == player_object_id =>
                {
                    shield_removed = true;
                }
                ServerMessage::ObjectEffect { object_id, effect, .. }
                    if object_id == player_object_id && effect == 7 =>
                {
                    shield_down = true;
                }
                ServerMessage::Magic { .. } | ServerMessage::UserLocation { .. }
                | ServerMessage::MagicCast { .. } | ServerMessage::ObjectMagic { .. }
                | ServerMessage::MagicDelay { .. } | ServerMessage::MagicLeveled { .. }
                | ServerMessage::Chat { .. } | ServerMessage::HealthChanged { .. }
                | ServerMessage::ObjectWalk { .. } | ServerMessage::ObjectTurn { .. }
                | ServerMessage::ObjectAttack { .. } | ServerMessage::ObjectStruck { .. }
                | ServerMessage::DamageIndicator { .. } | ServerMessage::ObjectDied { .. }
                | ServerMessage::ObjectRemove { .. } | ServerMessage::ObjectMonster(_)
                | ServerMessage::ObjectNpc(_) | ServerMessage::ObjectItem(_)
                | ServerMessage::ObjectGold { .. } | ServerMessage::GainGold { .. }
                | ServerMessage::ObjectEffect { .. } | ServerMessage::ObjectProjectile { .. }
                | ServerMessage::AddBuff(_) | ServerMessage::RemoveBuff { .. }
                | ServerMessage::PauseBuff { .. } | ServerMessage::ObjectSpell { .. }
                | ServerMessage::SetConcentration { .. } | ServerMessage::SetElemental { .. }
                | ServerMessage::CharacterStats(_) | ServerMessage::DuraChanged { .. }
                | ServerMessage::ChangeAMode { .. } | ServerMessage::ChangePMode { .. }
                | ServerMessage::KeepAlive { .. } => {}
                other => panic!("期望魔法盾到期包，收到 {other:?}"),
            }
            if shield_removed && shield_down { break; }
        }
        assert!(shield_removed, "魔法盾到期应下发 S.RemoveBuff");
        assert!(shield_down, "魔法盾到期应广播 S.ObjectEffect{{MagicShieldDown}}");
        {
            let guard = state.lock().unwrap();
            let ch = guard.accounts.get("effectuser").unwrap()
                .characters.iter().find(|c| c.index == index).unwrap();
            assert!(ch.buffs.iter().all(|b| b.buff_type != shield_buff_type),
                "到期后角色身上不应残留魔法盾 Buff");
        }

        runtime.stop();
        let _ = std::fs::remove_file(&accounts);
    }

    #[test]
    fn npc_script_dialogue_and_map_change_flow() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let accounts = PathBuf::from("target").join("rustcrystal-test-script-accounts.txt");
        let _ = std::fs::remove_file(&accounts);
        let state = Arc::new(Mutex::new(RuntimeState::new(&root, accounts.clone(), true)));
        {
            let mut guard = state.lock().unwrap();
            guard.start_map = "0".to_string();
            guard.start_pos = (288, 616);
            guard.maps_dir = root.join("Maps");
        }
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let maps: Vec<MapInfoEntry> = rustcrystal_common::data::parse_map_info(
            &root.join("Envir").join("MapInfo.txt")
        ).unwrap().into_iter().filter(|m| m.file == "0" || m.file == "3").collect();
        let mut runtime = Runtime::new(state.clone(), logs, maps);
        let addr = runtime.start("127.0.0.1", 0).unwrap();
        let port = addr.rsplit(':').next().unwrap().parse::<u16>().unwrap();

        let mut peer = Peer::connect(port);
        let nonce = match peer.recv() {
            ServerMessage::Connected { nonce } => nonce,
            other => panic!("期望 Connected，收到 {other:?}"),
        };
        peer.send(ClientMessage::ClientVersion { hash: vec![0x52; 16] });
        assert!(matches!(peer.recv(), ServerMessage::ClientVersion { result: 1 }));
        peer.send(ClientMessage::Login {
            account: "scripttest".into(), password: "123456".into(), nonce,
        });
        assert!(matches!(peer.recv(), ServerMessage::LoginSuccess { .. }));
        peer.send(ClientMessage::NewCharacter {
            name: "脚本测试".into(), gender: 0, class_id: 0,
        });
        let index = match peer.recv() {
            ServerMessage::NewCharacterSuccess { info } => info.index,
            other => panic!("期望 NewCharacterSuccess，收到 {other:?}"),
        };
        peer.send(ClientMessage::StartGame { index });
        assert!(matches!(peer.recv(), ServerMessage::StartGame { result: 4, .. }));
        // 丢弃整图刷出的怪物包，避免 NPC 响应被上千条 ObjectMonster 淹没。
        peer.discard_world_monsters();

        // 比奇省传送员（NPC #387）使用真实脚本文档：@main -> @safezone -> @safemengzhong。
        let npc_id = {
            let guard = state.lock().unwrap();
            guard.world.npcs.iter().find(|(_, npc)| npc.info_id == 387)
                .map(|(id, _)| *id).expect("比奇省应有传送员 NPC")
        };
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@main".into() });
        let lines = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NPC 对话，收到 {other:?}"),
        };
        assert!(lines.join("\n").contains("安全区域"), "应执行真实 NPC 脚本");

        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@safezone".into() });
        let lines = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望传送菜单，收到 {other:?}"),
        };
        assert!(lines.join("\n").contains("盟重省"), "脚本应生成传送按钮");

        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@safemengzhong".into() });
        let lines = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望盟重菜单，收到 {other:?}"),
        };
        assert!(lines.join("\n").contains("土城"), "脚本应生成盟重落点按钮");

        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@go_safemengzhong".into() });
        let map_changed = peer.recv_until(|m| matches!(m, ServerMessage::MapChanged { .. }));
        let ServerMessage::MapChanged { info, x, y, .. } = map_changed else { unreachable!() };
        assert_eq!(info.file_name, "3");
        assert_eq!((x, y), (330, 330));

        let (map, gold) = {
            let guard = state.lock().unwrap();
            let character = guard.accounts.get("scripttest").and_then(|a| {
                a.characters.iter().find(|c| c.index == index)
            }).unwrap();
            (character.map.clone(), character.gold)
        };
        assert_eq!(map, "3");
        assert_eq!(gold, 5000, "传送员脚本不应扣金币");
        // AI 线程会逐图切换活动世界，等待它回到玩家所在地图后再断言。
        let mut world_retained = false;
        for _ in 0..50 {
            let guard = state.lock().unwrap();
            if guard.current_map == "3" && guard.worlds.contains_key("0") {
                world_retained = true;
                break;
            }
            drop(guard);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(world_retained, "原地图世界应保留且当前地图为 3");

        runtime.stop();
        let _ = std::fs::remove_file(&accounts);
    }

    /// 视野裁剪（C# `Globals.DataRange`）：进图只下发 ±16 格内的怪物/NPC；
    /// 角色移动到远处后，视野同步下线旧实体并补发新位置周围实体，可见集合与距离一致。
    #[test]
    fn data_range_visibility_sync_on_enter_and_move() {
        use std::collections::HashSet;
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let accounts = PathBuf::from("target").join("rustcrystal-test-vision-accounts.txt");
        let _ = std::fs::remove_file(&accounts);
        let state = Arc::new(Mutex::new(RuntimeState::new(&root, accounts.clone(), true)));
        {
            let mut guard = state.lock().unwrap();
            guard.start_map = "0".to_string();
            guard.start_pos = (288, 616);
            guard.maps_dir = root.join("Maps");
        }
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let maps: Vec<MapInfoEntry> = rustcrystal_common::data::parse_map_info(
            &root.join("Envir").join("MapInfo.txt")
        ).unwrap().into_iter().filter(|m| m.file == "0").collect();
        let mut runtime = Runtime::new(state.clone(), logs, maps);
        let addr = runtime.start("127.0.0.1", 0).unwrap();
        let port = addr.rsplit(':').next().unwrap().parse::<u16>().unwrap();

        let mut peer = Peer::connect(port);
        let nonce = match peer.recv() {
            ServerMessage::Connected { nonce } => nonce,
            other => panic!("期望 Connected，收到 {other:?}"),
        };
        peer.send(ClientMessage::ClientVersion { hash: vec![0x52; 16] });
        assert!(matches!(peer.recv(), ServerMessage::ClientVersion { result: 1 }));
        peer.send(ClientMessage::Login {
            account: "visionuser".into(), password: "123456".into(), nonce,
        });
        assert!(matches!(peer.recv(), ServerMessage::LoginSuccess { .. }));
        peer.send(ClientMessage::NewCharacter {
            name: "视觉测试".into(), gender: 0, class_id: 0,
        });
        let index = match peer.recv() {
            ServerMessage::NewCharacterSuccess { info } => info.index,
            other => panic!("期望 NewCharacterSuccess，收到 {other:?}"),
        };
        peer.send(ClientMessage::StartGame { index });
        peer.recv_until(|m| matches!(m, ServerMessage::UserLocation { .. }));

        let in_range = |x: i32, y: i32, cx: i32, cy: i32| {
            (x - cx).abs() <= 16 && (y - cy).abs() <= 16
        };
        let (sid, px, py, expected_monsters, expected_npcs) = {
            let guard = state.lock().unwrap();
            let c = guard.accounts.get("visionuser")
                .and_then(|a| a.characters.iter().find(|c| c.index == index)).unwrap();
            let monsters: HashSet<u32> = guard.world.monsters.values()
                .filter(|m| in_range(m.x, m.y, c.x, c.y)).map(|m| m.object_id).collect();
            let npcs: HashSet<u32> = guard.world.npcs.values()
                .filter(|n| in_range(n.x, n.y, c.x, c.y)).map(|n| n.object_id).collect();
            let sid = guard.sessions.values()
                .find(|s| s.stage == Stage::Game && s.account.as_deref() == Some("visionuser"))
                .map(|s| s.id).unwrap();
            (sid, c.x, c.y, monsters, npcs)
        };
        assert!(!expected_monsters.is_empty() && !expected_npcs.is_empty(),
            "出生点 ±16 格内应有怪物与 NPC 才能验证视野裁剪");

        let (mut got_monsters, mut got_npcs) = (HashSet::new(), HashSet::new());
        for _ in 0..(expected_monsters.len() + expected_npcs.len() + 120) {
            match peer.recv() {
                ServerMessage::ObjectMonster(m) => { got_monsters.insert(m.object_id); }
                ServerMessage::ObjectNpc(n) => { got_npcs.insert(n.object_id); }
                ServerMessage::GainedItem(_) | ServerMessage::NewMagic(_)
                | ServerMessage::NewItemInfo(_) | ServerMessage::EquipItem { .. } | ServerMessage::RemoveItem { .. } | ServerMessage::RefreshItem { .. }
                | ServerMessage::EquippedItem { .. } | ServerMessage::PlayerUpdate { .. }
                | ServerMessage::CharacterStats(_) | ServerMessage::KeepAlive { .. }
                | ServerMessage::ChangeAMode { .. } | ServerMessage::ChangePMode { .. }
                | ServerMessage::SwitchGroup { .. } | ServerMessage::WorldMapSetupInfo { .. }
                | ServerMessage::GuildStatus(_) | ServerMessage::GuildNoticeChange { .. }
                | ServerMessage::GuildMemberChange { .. } | ServerMessage::LoverUpdate { .. }
                | ServerMessage::MentorUpdate { .. } | ServerMessage::GuildNameRequest
                | ServerMessage::MailCost { .. } | ServerMessage::ReceiveMail { .. }
                | ServerMessage::ObjectWalk { .. } | ServerMessage::ObjectTurn { .. }
                | ServerMessage::ObjectItem(_) | ServerMessage::ObjectGold { .. }
                | ServerMessage::GainGold { .. } | ServerMessage::ObjectEffect { .. } | ServerMessage::ObjectProjectile { .. }
                | ServerMessage::AddBuff(_) | ServerMessage::RemoveBuff { .. }
                | ServerMessage::PauseBuff { .. } | ServerMessage::ObjectSpell { .. }
                | ServerMessage::SetConcentration { .. } | ServerMessage::SetElemental { .. } => {}
                other => panic!("进图视野包异常：{other:?}"),
            }
            if got_monsters.len() >= expected_monsters.len()
                && got_npcs.len() >= expected_npcs.len() { break; }
        }
        assert_eq!(got_monsters, expected_monsters, "进图只应下发 ±16 格内的怪物，不能整图下发");
        assert_eq!(got_npcs, expected_npcs, "进图只应下发 ±16 格内的 NPC");

        // 把角色移到一只视野外怪物的位置，触发视野同步。
        let (old_visible, removed, added, expected_new_visible) = {
            let mut guard = state.lock().unwrap();
            let far = guard.world.monsters.values()
                .find(|m| !in_range(m.x, m.y, px, py))
                .map(|m| (m.x, m.y)).expect("地图上应有视野外的怪物");
            let world_snapshot_ids = |guard: &RuntimeState, cx: i32, cy: i32| -> HashSet<u32> {
                let mut ids = HashSet::new();
                ids.extend(guard.world.monsters.values()
                    .filter(|m| in_range(m.x, m.y, cx, cy)).map(|m| m.object_id));
                ids.extend(guard.world.npcs.values()
                    .filter(|n| in_range(n.x, n.y, cx, cy)).map(|n| n.object_id));
                ids.extend(guard.world.ground_items.values()
                    .filter(|i| in_range(i.x, i.y, cx, cy)).map(|i| i.object_id));
                ids
            };
            let old_visible = guard.sessions.get(&sid).unwrap().visible.clone();
            let new_visible = world_snapshot_ids(&guard, far.0, far.1);
            let removed: HashSet<u32> = old_visible.difference(&new_visible).copied().collect();
            let added: HashSet<u32> = new_visible.difference(&old_visible).copied().collect();
            {
                let c = guard.accounts.get_mut("visionuser").unwrap()
                    .characters.iter_mut().find(|c| c.index == index).unwrap();
                c.x = far.0;
                c.y = far.1;
            }
            crate::world::sync_player_visibility(&mut guard, sid);
            assert_eq!(guard.sessions.get(&sid).unwrap().visible, new_visible,
                "同步后可见集合应等于新位置 ±16 格内的实体");
            (old_visible, removed, added, new_visible)
        };
        assert!(!removed.is_empty(), "离开旧位置应有实体被移除");
        assert!(!added.is_empty(), "到达新位置应有实体补发");
        let (mut seen_removed, mut seen_added) = (HashSet::new(), HashSet::new());
        for _ in 0..(removed.len() + added.len() + 80) {
            match peer.recv() {
                ServerMessage::ObjectRemove { object_id } => {
                    assert!(removed.contains(&object_id), "不应移除视野内实体 {object_id}");
                    assert!(!old_visible.contains(&object_id) || removed.contains(&object_id));
                    seen_removed.insert(object_id);
                }
                ServerMessage::ObjectMonster(m) => {
                    assert!(added.contains(&m.object_id), "不应补发视野外怪物 {}", m.object_id);
                    seen_added.insert(m.object_id);
                }
                ServerMessage::ObjectNpc(n) => {
                    assert!(added.contains(&n.object_id), "不应补发视野外 NPC {}", n.object_id);
                    seen_added.insert(n.object_id);
                }
                ServerMessage::ObjectItem(i) => {
                    assert!(added.contains(&i.object_id));
                    seen_added.insert(i.object_id);
                }
                ServerMessage::ObjectGold { object_id, .. } => {
                    assert!(added.contains(&object_id));
                    seen_added.insert(object_id);
                }
                ServerMessage::ObjectWalk { .. } | ServerMessage::ObjectTurn { .. }
                | ServerMessage::ObjectAttack { .. } | ServerMessage::ObjectStruck { .. }
                | ServerMessage::ObjectDied { .. } | ServerMessage::DamageIndicator { .. }
                | ServerMessage::ObjectHealth { .. } | ServerMessage::KeepAlive { .. }
                | ServerMessage::Chat { .. } => {}
                other => panic!("视野同步包异常：{other:?}"),
            }
            if seen_removed.len() >= removed.len() && seen_added.len() >= added.len() { break; }
        }
        assert_eq!(seen_removed, removed, "所有离开视野的实体都应收到 ObjectRemove");
        assert_eq!(seen_added, added, "所有新进入视野的实体都应收到实体包");
        let _ = expected_new_visible;
        runtime.stop();
        let _ = std::fs::remove_file(&accounts);
    }

    #[test]
    fn social_and_bigmap_packets_end_to_end() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let accounts = PathBuf::from("target").join("rustcrystal-test-social-accounts.txt");
        let _ = std::fs::remove_file(&accounts);
        let state = Arc::new(Mutex::new(RuntimeState::new(&root, accounts.clone(), true)));
        {
            let mut guard = state.lock().unwrap();
            guard.start_map = "0".to_string();
            guard.start_pos = (288, 616);
            guard.maps_dir = root.join("Maps");
        }
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let maps: Vec<MapInfoEntry> = rustcrystal_common::data::parse_map_info(
            &root.join("Envir").join("MapInfo.txt")
        ).unwrap().into_iter().filter(|m| m.file == "0").collect();
        let mut runtime = Runtime::new(state.clone(), logs, maps);
        let addr = runtime.start("127.0.0.1", 0).unwrap();
        let port = addr.rsplit(':').next().unwrap().parse::<u16>().unwrap();

        let mut peer = Peer::connect(port);
        let nonce = match peer.recv() {
            ServerMessage::Connected { nonce } => nonce,
            other => panic!("期望 Connected，收到 {other:?}"),
        };
        peer.send(ClientMessage::ClientVersion { hash: vec![0x52; 16] });
        assert!(matches!(peer.recv(), ServerMessage::ClientVersion { result: 1 }));
        peer.send(ClientMessage::Login {
            account: "socialuser".to_string(), password: "123456".to_string(), nonce,
        });
        assert!(matches!(peer.recv(), ServerMessage::LoginSuccess { .. }));
        peer.send(ClientMessage::NewCharacter {
            name: "社交测试".to_string(), gender: 0, class_id: 0,
        });
        let index = match peer.recv() {
            ServerMessage::NewCharacterSuccess { info } => info.index,
            other => panic!("期望 NewCharacterSuccess，收到 {other:?}"),
        };
        peer.send(ClientMessage::StartGame { index });
        assert!(matches!(peer.recv(), ServerMessage::StartGame { result: 4, .. }));
        assert!(matches!(peer.recv(), ServerMessage::MapInformation(_)));
        // 清空怪物，避免 AI 高频移动包淹没社交响应（其它测试同样做法）。
        {
            let mut guard = state.lock().unwrap();
            guard.world.monsters.clear();
        }
        // 丢弃已入队的整图怪物包，保留进图的设置/社交初始化包。
        peer.discard_world_monsters();

        // 进图下发的世界地图配置 / 空行会状态
        let setup = peer.recv_where(|m| matches!(m, ServerMessage::WorldMapSetupInfo { .. }));
        assert!(matches!(setup, ServerMessage::WorldMapSetupInfo { teleport_to_npc_cost: 1000, .. }));
        let status = peer.recv_where(|m| matches!(m, ServerMessage::GuildStatus(_)));
        assert!(matches!(status, ServerMessage::GuildStatus(s) if s.guild_name.is_empty()));

        // 好友列表刷新
        peer.send(ClientMessage::RefreshFriends);
        let friends = peer.recv_where(|m| matches!(m, ServerMessage::FriendUpdate { .. }));
        assert!(matches!(friends, ServerMessage::FriendUpdate { friends } if friends.is_empty()));
        // 组队开关回包
        peer.send(ClientMessage::SwitchGroup { allow: false });
        assert!(matches!(peer.recv_where(|m| matches!(m, ServerMessage::SwitchGroup { .. })),
                         ServerMessage::SwitchGroup { allow: false }));

        // 行会创建（由 @createguild 触发 GuildNameRequest，再回传名称）
        peer.send(ClientMessage::Chat { message: "@createguild".into() });
        assert!(matches!(peer.recv_where(|m| matches!(m, ServerMessage::GuildNameRequest)),
                         ServerMessage::GuildNameRequest));
        peer.send(ClientMessage::GuildNameReturn { name: "测试行会".into() });
        let guild = peer.recv_where(|m| matches!(m, ServerMessage::GuildStatus(s) if !s.guild_name.is_empty()));
        match guild {
            ServerMessage::GuildStatus(s) => {
                assert_eq!(s.guild_name, "测试行会");
                assert_eq!(s.guild_rank_name, "会长");
                assert_eq!(s.member_count, 1);
            }
            other => panic!("期望行会状态，收到 {other:?}"),
        }
        let notice = peer.recv_where(|m| matches!(m, ServerMessage::GuildNoticeChange { .. }));
        assert!(matches!(notice, ServerMessage::GuildNoticeChange { notice } if !notice.is_empty()));
        peer.send(ClientMessage::EditGuildNotice { notice: vec!["新公告".into()] });
        let changed = peer.recv_where(|m| matches!(m, ServerMessage::GuildNoticeChange { .. }));
        assert!(matches!(changed, ServerMessage::GuildNoticeChange { notice } if notice == vec!["新公告".to_string()]));

        // 大地图记录：当前地图宽高与 NPC 数据
        peer.send(ClientMessage::RequestMapInfo { map_index: 1 });
        let info = peer.recv_where(|m| matches!(m, ServerMessage::NewMapInfo { .. }));
        match info {
            ServerMessage::NewMapInfo { map_index, info } => {
                assert_eq!(map_index, 1);
                assert!(info.width > 0 && info.height > 0, "应读到地图网格尺寸");
                assert_eq!(info.title, "比奇省");
                assert!(!info.npcs.is_empty(), "应带出本地图 NPC");
            }
            other => panic!("期望 NewMapInfo，收到 {other:?}"),
        }
        peer.send(ClientMessage::SearchMap { text: "比奇".into() });
        let result = peer.recv_where(|m| matches!(m, ServerMessage::SearchMapResult { .. }));
        assert!(matches!(result, ServerMessage::SearchMapResult { map_index, .. } if map_index == 1));

        // 邮件：发给自己失败；无收件人时也返回失败结果包
        peer.send(ClientMessage::SendMail {
            name: "社交测试".into(), message: "测试".into(), gold: 0,
            items_idx: Vec::new(), stamped: false,
        });
        let sent = peer.recv_where(|m| matches!(m, ServerMessage::MailSent { .. }));
        assert!(matches!(sent, ServerMessage::MailSent { result: 1 }), "不能给自己发邮件");
        peer.send(ClientMessage::SendMail {
            name: "不存在的人".into(), message: "测试".into(), gold: 0,
            items_idx: Vec::new(), stamped: false,
        });
        let sent = peer.recv_where(|m| matches!(m, ServerMessage::MailSent { .. }));
        assert!(matches!(sent, ServerMessage::MailSent { result: 1 }));
        peer.send(ClientMessage::ReadMail { mail_id: 999 });
        peer.send(ClientMessage::DeleteMail { mail_id: 999 });
        peer.send(ClientMessage::CollectParcel { mail_id: 999 });
        let collected = peer.recv_where(|m| matches!(m, ServerMessage::ParcelCollected { .. }));
        assert!(matches!(collected, ServerMessage::ParcelCollected { result: 1 }));

        // 传送到 NPC：目标不存在时给出提示且不换图
        peer.send(ClientMessage::TeleportToNpc { object_id: 999999 });
        let chat = peer.recv_where(|m| matches!(m, ServerMessage::Chat { .. }));
        assert!(matches!(chat, ServerMessage::Chat { ref message, .. } if message.contains("找不到")));

        // 坐标传送：未佩戴传送戒指时提示；佩戴后可传送到可走格
        peer.send(ClientMessage::TeleportTo { x: 300, y: 300 });
        let chat = peer.recv_where(|m| matches!(m, ServerMessage::Chat { .. }));
        assert!(matches!(chat, ServerMessage::Chat { ref message, .. } if message.contains("传送戒指")));
        {
            let mut guard = state.lock().unwrap();
            let ring = guard.entities.item_by_name.get("传送戒指").copied();
            let account_name = guard.accounts.keys()
                .find(|name| guard.accounts.get(*name)
                    .map(|a| a.characters.iter().any(|c| c.index == index)).unwrap_or(false))
                .cloned();
            if let (Some(account_name), Some(item_index)) = (account_name, ring) {
                let item = guard.make_item(item_index, 1);
                if let (Some(item), Some(character)) = (item, guard.accounts.get_mut(&account_name)
                    .and_then(|a| a.characters.iter_mut().find(|c| c.index == index)))
                {
                    if character.equipment.len() <= 7 { character.equipment.resize(8, None); }
                    character.equipment[7] = Some(item);
                }
            }
        }
        // 选一个明确可走的格子作为目标
        let target = {
            let guard = state.lock().unwrap();
            let grid = guard.grid.as_ref().unwrap();
            let mut found = None;
            'outer: for y in 0..grid.height as i32 {
                for x in 0..grid.width as i32 {
                    if grid.is_walkable(x, y) && (x, y) != (288, 616) {
                        found = Some((x, y));
                        break 'outer;
                    }
                }
            }
            found.unwrap()
        };
        peer.send(ClientMessage::TeleportTo { x: target.0, y: target.1 });
        let loc = peer.recv_where(|m| matches!(m, ServerMessage::UserLocation { .. }));
        assert!(matches!(loc, ServerMessage::UserLocation { x, y, .. } if (x, y) == target));
    }

    #[test]
    fn trade_flow_end_to_end() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let accounts = PathBuf::from("target").join("rustcrystal-test-trade-accounts.txt");
        let _ = std::fs::remove_file(&accounts);
        let state = Arc::new(Mutex::new(RuntimeState::new(&root, accounts.clone(), true)));
        {
            let mut guard = state.lock().unwrap();
            guard.start_map = "0".to_string();
            guard.start_pos = (288, 616);
            guard.maps_dir = root.join("Maps");
        }
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let maps: Vec<MapInfoEntry> = rustcrystal_common::data::parse_map_info(
            &root.join("Envir").join("MapInfo.txt")
        ).unwrap().into_iter().filter(|m| m.file == "0").collect();
        let mut runtime = Runtime::new(state.clone(), logs, maps);
        let addr = runtime.start("127.0.0.1", 0).unwrap();
        let port = addr.rsplit(':').next().unwrap().parse::<u16>().unwrap();

        let (mut a, a_index) = login_and_enter(port, "tradea", "交易甲", 0);
        let (mut b, b_index) = login_and_enter(port, "tradeb", "交易乙", 0);
        // 清空怪物，并把两人放到相邻可走格上互相面对（甲东向、乙西向）。
        {
            let mut guard = state.lock().unwrap();
            guard.world.monsters.clear();
            let (ax, ay) = {
                let grid = guard.grid.as_ref().expect("地图网格应已加载");
                let mut found = None;
                'outer: for y in 0..grid.height as i32 {
                    for x in 0..grid.width as i32 - 1 {
                        if grid.is_walkable(x, y) && grid.is_walkable(x + 1, y) {
                            found = Some((x, y));
                            break 'outer;
                        }
                    }
                }
                found.expect("应存在相邻可走格")
            };
            for (acc, idx, x, dir) in [("tradea", a_index, ax, 2u8), ("tradeb", b_index, ax + 1, 6u8)] {
                let character = guard.accounts.get_mut(acc)
                    .and_then(|ac| ac.characters.iter_mut().find(|c| c.index == idx))
                    .expect("角色应存在");
                character.map = "0".to_string();
                character.x = x;
                character.y = ay;
                character.direction = dir;
            }
        }
        a.discard_world_monsters();
        b.discard_world_monsters();

        let (a_inv, b_inv, a_gold, b_gold) = {
            let guard = state.lock().unwrap();
            let get = |acc: &str, idx: i32| guard.accounts.get(acc)
                .and_then(|ac| ac.characters.iter().find(|c| c.index == idx))
                .cloned().expect("角色应存在");
            let ca = get("tradea", a_index);
            let cb = get("tradeb", b_index);
            (ca.inventory, cb.inventory, ca.gold, cb.gold)
        };
        assert!(bag_items(&a_inv).count() >= 2 && bag_items(&b_inv).count() >= 2, "初始背包应有至少两件物品");
        let a_item0 = bag_items(&a_inv).next().unwrap().unique_id;
        let b_item1 = bag_items(&b_inv).nth(1).unwrap().unique_id;
        let a_offer = bag_items(&a_inv).nth(1).unwrap().unique_id;
        // 1. 甲发起交易、乙接受。
        a.send(ClientMessage::TradeRequest);
        let invite = b.recv_where(|m| matches!(m, ServerMessage::TradeRequest { .. }));
        assert!(matches!(invite, ServerMessage::TradeRequest { ref name } if name == "交易甲"));
        b.send(ClientMessage::TradeReply { accept: true });
        let accepted_a = a.recv_where(|m| matches!(m, ServerMessage::TradeAccept { .. }));
        assert!(matches!(accepted_a, ServerMessage::TradeAccept { ref name } if name == "交易乙"));
        let accepted_b = b.recv_where(|m| matches!(m, ServerMessage::TradeAccept { .. }));
        assert!(matches!(accepted_b, ServerMessage::TradeAccept { ref name } if name == "交易甲"));
        // 2. 甲放入第 1 件物品再取回：双方收到对应回包/同步。
        a.send(ClientMessage::DepositTradeItem { from: 0, to: 0 });
        let dep = a.recv_where(|m| matches!(m, ServerMessage::DepositTradeItem { .. }));
        assert!(matches!(dep, ServerMessage::DepositTradeItem { from: 0, to: 0, success: true }));
        let synced = b.recv_where(|m| matches!(m, ServerMessage::TradeItem { .. }));
        match synced {
            ServerMessage::TradeItem { trade_items } => {
                assert_eq!(trade_items.len(), 10);
                assert_eq!(trade_items[0].as_ref().map(|i| i.unique_id), Some(a_item0));
            }
            other => panic!("期望 TradeItem，收到 {other:?}"),
        }
        // C# PlayerObject.RetrieveTradeItem：目标背包格必须为空，原 slot 0 刚移空，故放回 0。
        a.send(ClientMessage::RetrieveTradeItem { from: 0, to: 0 });
        let ret = a.recv_where(|m| matches!(m, ServerMessage::RetrieveTradeItem { .. }));
        assert!(matches!(ret, ServerMessage::RetrieveTradeItem { from: 0, to: 0, success: true }));
        let synced = b.recv_where(|m| matches!(m, ServerMessage::TradeItem { .. }));
        assert!(matches!(synced, ServerMessage::TradeItem { ref trade_items } if trade_items[0].is_none()));
        // 3. 双方放入正式交易物品与金币。
        a.send(ClientMessage::DepositTradeItem { from: 1, to: 2 });
        let dep = a.recv_where(|m| matches!(m, ServerMessage::DepositTradeItem { .. }));
        assert!(matches!(dep, ServerMessage::DepositTradeItem { from: 1, to: 2, success: true }));
        b.recv_where(|m| matches!(m, ServerMessage::TradeItem { .. }));
        b.send(ClientMessage::DepositTradeItem { from: 1, to: 1 });
        let dep = b.recv_where(|m| matches!(m, ServerMessage::DepositTradeItem { .. }));
        assert!(matches!(dep, ServerMessage::DepositTradeItem { from: 1, to: 1, success: true }));
        a.recv_where(|m| matches!(m, ServerMessage::TradeItem { .. }));

        a.send(ClientMessage::TradeGold { amount: 1000 });
        let lose = a.recv_where(|m| matches!(m, ServerMessage::LoseGold { .. }));
        assert!(matches!(lose, ServerMessage::LoseGold { gold: 1000 }));
        let offer = b.recv_where(|m| matches!(m, ServerMessage::TradeGold { .. }));
        assert!(matches!(offer, ServerMessage::TradeGold { amount: 1000 }));
        b.send(ClientMessage::TradeGold { amount: 500 });
        let lose = b.recv_where(|m| matches!(m, ServerMessage::LoseGold { .. }));
        assert!(matches!(lose, ServerMessage::LoseGold { gold: 500 }));
        let offer = a.recv_where(|m| matches!(m, ServerMessage::TradeGold { .. }));
        assert!(matches!(offer, ServerMessage::TradeGold { amount: 500 }));
        // 4. 甲锁定后，乙收到催确认提示；乙锁定后双方交换物品与金币。
        a.send(ClientMessage::TradeConfirm { locked: true });
        let wait = b.recv_where(|m| matches!(m, ServerMessage::Chat { .. }));
        assert!(matches!(wait, ServerMessage::Chat { ref message, .. }
            if message.contains("等待你确认")));
        b.send(ClientMessage::TradeConfirm { locked: true });
        let gained = a.recv_where(|m| matches!(m, ServerMessage::GainedItem(ref it) if it.unique_id == b_item1));
        assert!(matches!(gained, ServerMessage::GainedItem(_)));
        let gold = a.recv_where(|m| matches!(m, ServerMessage::GainGold { .. }));
        assert!(matches!(gold, ServerMessage::GainGold { amount: 500, total }
            if total == a_gold - 1000 + 500));
        assert!(matches!(a.recv_where(|m| matches!(m, ServerMessage::TradeConfirm)), ServerMessage::TradeConfirm));
        let gained = b.recv_where(|m| matches!(m, ServerMessage::GainedItem(ref it) if it.unique_id == a_offer));
        assert!(matches!(gained, ServerMessage::GainedItem(_)));
        let gold = b.recv_where(|m| matches!(m, ServerMessage::GainGold { .. }));
        assert!(matches!(gold, ServerMessage::GainGold { amount: 1000, total }
            if total == b_gold - 500 + 1000));
        assert!(matches!(b.recv_where(|m| matches!(m, ServerMessage::TradeConfirm)), ServerMessage::TradeConfirm));
        {
            let guard = state.lock().unwrap();
            let get = |acc: &str, idx: i32| guard.accounts.get(acc)
                .and_then(|ac| ac.characters.iter().find(|c| c.index == idx))
                .cloned().expect("角色应存在");
            let ca = get("tradea", a_index);
            let cb = get("tradeb", b_index);
            assert!(bag_items(&ca.inventory).any(|i| i.unique_id == b_item1), "甲应收到乙的物品");
            assert!(!bag_items(&ca.inventory).any(|i| i.unique_id == a_offer), "甲的物品应已交出");
            assert!(bag_items(&cb.inventory).any(|i| i.unique_id == a_offer), "乙应收到甲的物品");
            assert_eq!(ca.gold, a_gold - 1000 + 500);
            assert_eq!(cb.gold, b_gold - 500 + 1000);
        }
        // 清冷却后再次交易并取消：放入的物品应退回、双方收到 TradeCancel。
        let reset_cooldown = || {
            let mut guard = state.lock().unwrap();
            for s in guard.sessions.values_mut() { s.next_trade_at = None; }
        };
        reset_cooldown();
        a.send(ClientMessage::TradeRequest);
        b.recv_where(|m| matches!(m, ServerMessage::TradeRequest { .. }));
        b.send(ClientMessage::TradeReply { accept: true });
        a.recv_where(|m| matches!(m, ServerMessage::TradeAccept { .. }));
        b.recv_where(|m| matches!(m, ServerMessage::TradeAccept { .. }));
        let returned_uid = {
            let guard = state.lock().unwrap();
            guard.accounts.get("tradea").unwrap().characters.iter()
                .find(|c| c.index == a_index).unwrap().inventory[0].as_ref().unwrap().unique_id
        };
        a.send(ClientMessage::DepositTradeItem { from: 0, to: 0 });
        a.recv_where(|m| matches!(m, ServerMessage::DepositTradeItem { .. }));
        b.recv_where(|m| matches!(m, ServerMessage::TradeItem { .. }));
        a.send(ClientMessage::TradeCancel);
        let ret = a.recv_where(|m| matches!(m, ServerMessage::RetrieveTradeItem { .. }));
        assert!(matches!(ret, ServerMessage::RetrieveTradeItem { from: 0, success: true, .. }));
        let cancel_a = a.recv_where(|m| matches!(m, ServerMessage::TradeCancel { .. }));
        assert!(matches!(cancel_a, ServerMessage::TradeCancel { unlock: false }));
        let cancel_b = b.recv_where(|m| matches!(m, ServerMessage::TradeCancel { .. }));
        assert!(matches!(cancel_b, ServerMessage::TradeCancel { unlock: false }));
        {
            let guard = state.lock().unwrap();
            let ca = guard.accounts.get("tradea").unwrap().characters.iter()
                .find(|c| c.index == a_index).unwrap();
            assert!(bag_items(&ca.inventory).any(|i| i.unique_id == returned_uid), "取消后应退回物品");
            assert!(guard.sessions.values().all(|s| s.trade_partner.is_none()));
        }
        // 5. 未面对对方时发起交易被拒。
        reset_cooldown();
        {
            let mut guard = state.lock().unwrap();
            if let Some(c) = guard.accounts.get_mut("tradea")
                .and_then(|ac| ac.characters.iter_mut().find(|c| c.index == a_index))
            {
                c.direction = 0;
            }
        }
        a.send(ClientMessage::TradeRequest);
        let hint = a.recv_where(|m| matches!(m, ServerMessage::Chat { .. }));
        assert!(matches!(hint, ServerMessage::Chat { ref message, .. }
            if message.contains("请面向要交易的玩家")));
        {
            let mut guard = state.lock().unwrap();
            if let Some(c) = guard.accounts.get_mut("tradea")
                .and_then(|ac| ac.characters.iter_mut().find(|c| c.index == a_index))
            {
                c.direction = 2;
            }
        }
        // 6. @allowtrade 切换后拒绝邀请方的交易；恢复后乙拒绝邀请也通知甲。
        b.send(ClientMessage::Chat { message: "@allowtrade".into() });
        let deny = b.recv_where(|m| matches!(m, ServerMessage::Chat { ref message, .. }
            if message.contains("不再允许交易")));
        assert!(matches!(deny, ServerMessage::Chat { .. }));
        reset_cooldown();
        a.send(ClientMessage::TradeRequest);
        let blocked = a.recv_where(|m| matches!(m, ServerMessage::Chat { .. }));
        assert!(matches!(blocked, ServerMessage::Chat { ref message, .. }
            if message.contains("对方不允许交易")));
        b.send(ClientMessage::Chat { message: "@allowtrade".into() });
        b.recv_where(|m| matches!(m, ServerMessage::Chat { ref message, .. }
            if message.contains("允许他人向你发起交易")));
        reset_cooldown();
        a.send(ClientMessage::TradeRequest);
        b.recv_where(|m| matches!(m, ServerMessage::TradeRequest { .. }));
        b.send(ClientMessage::TradeReply { accept: false });
        let refused = a.recv_where(|m| matches!(m, ServerMessage::Chat { .. }));
        assert!(matches!(refused, ServerMessage::Chat { ref message, .. }
            if message.contains("拒绝了交易")));

        // 7. 背包满时取消交易：物品通过系统邮件退回，不再塞回背包。
        reset_cooldown();
        a.send(ClientMessage::TradeRequest);
        b.recv_where(|m| matches!(m, ServerMessage::TradeRequest { .. }));
        b.send(ClientMessage::TradeReply { accept: true });
        a.recv_where(|m| matches!(m, ServerMessage::TradeAccept { .. }));
        b.recv_where(|m| matches!(m, ServerMessage::TradeAccept { .. }));
        let mailed_item = {
            let mut guard = state.lock().unwrap();
            let mut items = Vec::new();
            for _ in 0..BAG_SLOTS {
                items.push(guard.make_item(658, 1).expect("应能生成金创药"));
            }
            let first = items[0].unique_id;
            let character = guard.accounts.get_mut("tradea")
                .and_then(|ac| ac.characters.iter_mut().find(|c| c.index == a_index))
                .expect("角色应存在");
            character.inventory = bag_from_compact(items);
            first
        };
        a.send(ClientMessage::DepositTradeItem { from: 0, to: 0 });
        let dep = a.recv_where(|m| matches!(m, ServerMessage::DepositTradeItem { .. }));
        assert!(matches!(dep, ServerMessage::DepositTradeItem { from: 0, to: 0, success: true }));
        b.recv_where(|m| matches!(m, ServerMessage::TradeItem { .. }));
        {
            let mut guard = state.lock().unwrap();
            let extra = guard.make_item(658, 1).expect("应能生成金创药");
            let character = guard.accounts.get_mut("tradea")
                .and_then(|ac| ac.characters.iter_mut().find(|c| c.index == a_index))
                .expect("角色应存在");
            // 补回刚放入交易栏而空出的 slot 0，使背包处于全满状态（定长槽位数组）。
            character.inventory[0] = Some(extra);
            assert_eq!(bag_items(&character.inventory).count(), BAG_SLOTS as usize);
        }
        a.send(ClientMessage::TradeCancel);
        let ret = a.recv_where(|m| matches!(m, ServerMessage::RetrieveTradeItem { .. }));
        assert!(matches!(ret, ServerMessage::RetrieveTradeItem { from: 0, success: false, .. }),
            "背包已满时不应把物品塞回背包");
        assert!(matches!(a.recv_where(|m| matches!(m, ServerMessage::TradeCancel { .. })),
                         ServerMessage::TradeCancel { unlock: false }));
        assert!(matches!(b.recv_where(|m| matches!(m, ServerMessage::TradeCancel { .. })),
                         ServerMessage::TradeCancel { unlock: false }));
        {
            let guard = state.lock().unwrap();
            let account = guard.accounts.get("tradea").expect("账号应存在");
            assert!(
                account.mails.iter().any(|mail| mail.sender_name == "系统"
                    && mail.items.iter().any(|it| it.unique_id == mailed_item)),
                "背包已满时交易物品应通过系统邮件退回"
            );
        }

        runtime.stop();
        let _ = std::fs::remove_file(&accounts);
    }

    /// P0-1 服务端对齐验证：MoveItem / MergeItem / SplitItem / SortInventory / RefreshInventory
    /// 全部使用真实 Crystal 数据与真实 TCP 包序列（C# PlayerObject.cs:5932/7169/7297/8402/9126）。
    #[test]
    fn inventory_grid_operations_end_to_end() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let accounts = PathBuf::from("target").join("rustcrystal-inventory-grid-accounts.txt");
        let _ = std::fs::remove_file(&accounts);
        let state = Arc::new(Mutex::new(RuntimeState::new(&root, accounts.clone(), true)));
        {
            let mut guard = state.lock().unwrap();
            guard.start_map = "0".to_string();
            guard.start_pos = (288, 616);
            guard.maps_dir = root.join("Maps");
        }
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let maps: Vec<MapInfoEntry> = rustcrystal_common::data::parse_map_info(
            &root.join("Envir").join("MapInfo.txt")
        ).unwrap().into_iter().filter(|m| m.file == "0").collect();
        let mut runtime = Runtime::new(state.clone(), logs, maps);
        let addr = runtime.start("127.0.0.1", 0).unwrap();
        let port = addr.rsplit(':').next().unwrap().parse::<u16>().unwrap();

        let (mut peer, index) = login_and_enter(port, "invgrid", "格子测试", 1);
        peer.discard_world_monsters();

        // 用真实 GameData.db 模板构造确定的初始背包（含快捷栏、护身符、装备与堆叠药品）。
        let (pot_id, amulet_id, weapon_id) = {
            let mut guard = state.lock().unwrap();
            let amulet = guard.entities.items.values()
                .find(|i| i.kind == 8).map(|i| i.id)
                .expect("真实物品表应含护身符");
            let mut bag = crate::state::empty_bag();
            let pot = guard.make_item(658, 5).expect("金创药 658 应在真实物品表");
            let pot_id = pot.unique_id;
            bag[0] = Some(pot);
            bag[1] = Some(guard.make_item(659, 5).expect("魔法药 659 应在真实物品表"));
            bag[2] = Some(guard.make_item(amulet, 1).unwrap());
            bag[3] = Some(guard.make_item(221, 1).expect("木剑 221 应在真实物品表"));
            let character = guard.accounts.get_mut("invgrid").unwrap()
                .characters.iter_mut().find(|c| c.index == index).unwrap();
            character.inventory = bag;
            (pot_id, amulet, 221)
        };
        let _ = (amulet_id, weapon_id);

        // 1. MoveItem：装备从背包区 3 → 10 成功；再拖入快捷栏 0 被拒绝（C# CanPutInBeltSlot）。
        peer.send(ClientMessage::MoveItem { grid: 1, from: 3, to: 10 });
        assert!(matches!(peer.recv_where(|m| matches!(m, ServerMessage::MoveItem { .. })),
            ServerMessage::MoveItem { grid: 1, from: 3, to: 10, success: true }));
        peer.send(ClientMessage::MoveItem { grid: 1, from: 10, to: 0 });
        assert!(matches!(peer.recv_where(|m| matches!(m, ServerMessage::MoveItem { .. })),
            ServerMessage::MoveItem { grid: 1, from: 10, to: 0, success: false }));
        // 护身符可进 4..6，但不可进 0..4 药品位。
        peer.send(ClientMessage::MoveItem { grid: 1, from: 2, to: 4 });
        assert!(matches!(peer.recv_where(|m| matches!(m, ServerMessage::MoveItem { .. })),
            ServerMessage::MoveItem { grid: 1, from: 2, to: 4, success: true }));
        peer.send(ClientMessage::MoveItem { grid: 1, from: 4, to: 0 });
        assert!(matches!(peer.recv_where(|m| matches!(m, ServerMessage::MoveItem { .. })),
            ServerMessage::MoveItem { grid: 1, from: 4, to: 0, success: false }));

        // 2. MergeItem：同模板可堆叠合并；不可堆叠装备合并失败。
        let extra_pot_id = {
            let mut guard = state.lock().unwrap();
            let item = guard.make_item(658, 3).expect("金创药 658 应存在");
            let uid = item.unique_id;
            let c = guard.accounts.get_mut("invgrid").unwrap()
                .characters.iter_mut().find(|c| c.index == index).unwrap();
            c.inventory[5] = Some(item);
            uid
        };
        peer.send(ClientMessage::MergeItem {
            grid_from: 1, grid_to: 1, id_from: extra_pot_id, id_to: pot_id,
        });
        assert!(matches!(peer.recv_where(|m| matches!(m, ServerMessage::MergeItem { .. })),
            ServerMessage::MergeItem { grid_from: 1, grid_to: 1, success: true, .. }));
        {
            let guard = state.lock().unwrap();
            let c = guard.accounts.get("invgrid").unwrap()
                .characters.iter().find(|c| c.index == index).unwrap();
            assert_eq!(c.inventory[0].as_ref().unwrap().count, 8, "合并后堆叠应为 5+3=8");
            assert!(c.inventory[5].is_none(), "合并后源格应清空");
        }
        let extra_weapon_id = {
            let mut guard = state.lock().unwrap();
            let item = guard.make_item(221, 1).unwrap();
            let uid = item.unique_id;
            let c = guard.accounts.get_mut("invgrid").unwrap()
                .characters.iter_mut().find(|c| c.index == index).unwrap();
            c.inventory[6] = Some(item);
            uid
        };
        let weapon_uid = {
            let guard = state.lock().unwrap();
            guard.accounts.get("invgrid").unwrap()
                .characters.iter().find(|c| c.index == index).unwrap().inventory[10]
                .as_ref().unwrap().unique_id
        };
        peer.send(ClientMessage::MergeItem {
            grid_from: 1, grid_to: 1, id_from: extra_weapon_id, id_to: weapon_uid,
        });
        assert!(matches!(peer.recv_where(|m| matches!(m, ServerMessage::MergeItem { .. })),
            ServerMessage::MergeItem { success: false, .. }));

        // 3. SplitItem：拆分 8 → 5+3，S.SplitItem1 与 S.SplitItem 按 C# 顺序下发新物品；
        //    数量 >= 堆叠数时失败。
        peer.send(ClientMessage::SplitItem { grid: 1, unique_id: pot_id, count: 3 });
        assert!(matches!(peer.recv_where(|m| matches!(m, ServerMessage::SplitItem1 { .. })),
            ServerMessage::SplitItem1 { grid: 1, unique_id, count: 3, success: true } if unique_id == pot_id));
        let split_view = match peer.recv_where(|m| matches!(m, ServerMessage::SplitItem { .. })) {
            ServerMessage::SplitItem { item: Some(view), grid: 1 } => view,
            other => panic!("期望 S.SplitItem，收到 {other:?}"),
        };
        assert_eq!(split_view.item_index, 658);
        assert_eq!(split_view.count, 3);
        assert_ne!(split_view.unique_id, pot_id);
        peer.send(ClientMessage::SplitItem { grid: 1, unique_id: pot_id, count: 99 });
        assert!(matches!(peer.recv_where(|m| matches!(m, ServerMessage::SplitItem1 { .. })),
            ServerMessage::SplitItem1 { success: false, .. }));

        // 4. SortInventory：C# PlayerObject.SortInventory 只整理背包区 6..86，
        //    快捷栏 0..5 不动；按 Type → Index → Name 排序，空格排末尾，每次交换发一个 S.MoveItem。
        let belt_before: Vec<Option<u64>> = {
            let guard = state.lock().unwrap();
            guard.accounts.get("invgrid").unwrap()
                .characters.iter().find(|c| c.index == index).unwrap().inventory[..6]
                .iter().map(|s| s.as_ref().map(|i| i.unique_id)).collect()
        };
        peer.send(ClientMessage::SortInventory);
        peer.send(ClientMessage::RefreshInventory);
        let mut swap_packets = 0;
        let refresh: Vec<Option<rustcrystal_common::protocol::UserItemView>> = loop {
            match peer.recv_raw() {
                ServerMessage::MoveItem { success: true, .. } => swap_packets += 1,
                ServerMessage::InventoryRefresh { items } => break items,
                _ => {}
            }
        };
        assert!(swap_packets > 0, "背包整理应产生至少一个 S.MoveItem 交换包");
        assert_eq!(refresh.len(), BAG_SLOTS as usize, "S.InventoryRefresh 应下发 86 格");
        {
            let guard = state.lock().unwrap();
            let c = guard.accounts.get("invgrid").unwrap()
                .characters.iter().find(|c| c.index == index).unwrap();
            let belt_after: Vec<Option<u64>> = c.inventory[..6]
                .iter().map(|s| s.as_ref().map(|i| i.unique_id)).collect();
            assert_eq!(belt_after, belt_before, "快捷栏 0..5 不应受 SortInventory 影响");
            let mut keys: Vec<(u8, i32, String)> = Vec::new();
            let mut bag_seen_empty = false;
            for (slot, entry) in c.inventory.iter().enumerate() {
                match (&refresh[slot], entry) {
                    (None, None) => {
                        if slot >= 6 { bag_seen_empty = true; }
                    }
                    (Some(view), Some(item)) => {
                        assert_eq!(view.unique_id, item.unique_id);
                        assert_eq!(view.count, item.count);
                        if slot >= 6 {
                            assert!(!bag_seen_empty, "整理后背包区空格应集中在末尾");
                            let info = guard.entities.items.get(&item.item_index).unwrap();
                            keys.push((info.kind, info.id, info.name.clone()));
                        }
                    }
                    other => panic!("第 {slot} 格与服务端不一致：{other:?}"),
                }
            }
            let sorted = {
                let mut k = keys.clone();
                k.sort();
                k
            };
            assert_eq!(keys, sorted, "整理后背包区应按 Type→Index→Name 升序，空格在末尾");
        }

        runtime.stop();
        // 账号存档使用紧凑顺序化格式，重载后仍还原到相同的定长槽位。
        let reloaded = RuntimeState::new(&root, accounts.clone(), true);
        let c = reloaded.accounts.get("invgrid").unwrap()
            .characters.iter().find(|c| c.index == index).unwrap();
        assert_eq!(c.inventory.len(), BAG_SLOTS as usize, "重载后背包应仍为 86 格定长数组");
        assert_eq!(c.inventory.iter().filter(|s| s.is_some()).count(), 6,
            "重载后物品数量应与整理前一致（金创药2 + 魔法药1 + 护身符1 + 木剑2）");
        let _ = std::fs::remove_file(&accounts);
    }

    /// P0-1 服务端对齐验证：装备穿戴/卸下协议、`CanEquipItem` 槽位与腕力校验、
    /// 鉴定/装备绑定 `S.RefreshItem`、诅咒装备 + 神秘水解锁、灵魂绑定他人拒绝与存档兼容。
    #[test]
    fn equip_identify_bind_and_curse_flow() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let accounts = PathBuf::from("target").join("rustcrystal-equip-bind-accounts.txt");
        let _ = std::fs::remove_file(&accounts);
        let state = Arc::new(Mutex::new(RuntimeState::new(&root, accounts.clone(), true)));
        {
            let mut guard = state.lock().unwrap();
            guard.start_map = "0".to_string();
            guard.start_pos = (288, 616);
            guard.maps_dir = root.join("Maps");
        }
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let maps: Vec<MapInfoEntry> = rustcrystal_common::data::parse_map_info(
            &root.join("Envir").join("MapInfo.txt")
        ).unwrap().into_iter().filter(|m| m.file == "0").collect();
        let mut runtime = Runtime::new(state.clone(), logs, maps);
        let addr = runtime.start("127.0.0.1", 0).unwrap();
        let port = addr.rsplit(':').next().unwrap().parse::<u16>().unwrap();

        let (mut peer, index) = login_and_enter(port, "equipuser", "装备测试", 1);
        peer.discard_world_monsters();

        let (uid_helmet, uid_sword, uid_water, uid_cursed, uid_bound) = {
            let mut guard = state.lock().unwrap();
            let mut bag = crate::state::empty_bag();
            // 神秘头盔 120（NeedIdentify=1）；赤血魔剑 1256（BindOnEquip + DontDeathdrop）；神水 123（Potion.Shape=2）。
            let helmet = guard.make_item(120, 1).expect("神秘头盔 120 应在真实物品表");
            let sword = guard.make_item(1256, 1).expect("赤血魔剑 1256 应在真实物品表");
            let water = guard.make_item(123, 1).expect("神水 123 应在真实物品表");
            let mut cursed = guard.make_item(221, 1).expect("木剑 221 应在真实物品表");
            cursed.cursed = true;
            let mut bound = guard.make_item(1256, 1).unwrap();
            bound.soul_bound_id = index + 999;
            let ids = (helmet.unique_id, sword.unique_id, water.unique_id,
                cursed.unique_id, bound.unique_id);
            bag[6] = Some(helmet);
            bag[7] = Some(sword);
            bag[8] = Some(water);
            bag[9] = Some(bound);
            let mut equipment = vec![None; 14];
            equipment[0] = Some(cursed);
            let c = guard.accounts.get_mut("equipuser").unwrap()
                .characters.iter_mut().find(|c| c.index == index).unwrap();
            // 赤血魔剑需要 35 级且重量 22，提升等级使腕力满足 C# CanEquipItem 校验。
            c.level = 35;
            c.equipment = equipment;
            c.inventory = bag;
            ids
        };

        // 1. 槽位类型不符：头盔不能进武器槽 0（C# HumanObject.CanEquipItem:7823）。
        peer.send(ClientMessage::EquipItem { grid: 1, unique_id: uid_helmet, to: 0 });
        assert!(matches!(
            peer.recv_where(|m| matches!(m, ServerMessage::EquipItem { .. })),
            ServerMessage::EquipItem { grid: 1, unique_id, to: 0, success: false } if unique_id == uid_helmet
        ));

        // 2. 需要鉴定的神秘头盔穿戴：先 S.RefreshItem（identified=true），再 S.EquipItem(success=true)。
        peer.send(ClientMessage::EquipItem { grid: 1, unique_id: uid_helmet, to: 2 });
        match peer.recv_where(|m| matches!(m, ServerMessage::RefreshItem { .. })) {
            ServerMessage::RefreshItem { item, .. } => {
                assert_eq!(item.unique_id, uid_helmet);
                assert_eq!(item.item_index, 120);
                assert!(item.identified, "NeedIdentify 物品穿戴时应下发已鉴定 RefreshItem");
                assert_eq!(item.soul_bound_id, -1);
                assert_eq!(item.wedding_ring, -1);
            }
            other => panic!("期望 RefreshItem，收到 {other:?}"),
        }
        assert!(matches!(
            peer.recv_where(|m| matches!(m, ServerMessage::EquipItem { .. })),
            ServerMessage::EquipItem { grid: 1, unique_id, to: 2, success: true } if unique_id == uid_helmet
        ));

        // 3. 诅咒装备阻止替换与卸下（C# PlayerObject.cs:6272 / 5714）。
        peer.send(ClientMessage::EquipItem { grid: 1, unique_id: uid_sword, to: 0 });
        assert!(matches!(
            peer.recv_where(|m| matches!(m, ServerMessage::EquipItem { .. })),
            ServerMessage::EquipItem { grid: 1, unique_id, to: 0, success: false } if unique_id == uid_sword
        ));
        peer.send(ClientMessage::RemoveItem { grid: 1, unique_id: uid_cursed, to: 20 });
        assert!(matches!(
            peer.recv_where(|m| matches!(m, ServerMessage::RemoveItem { .. })),
            ServerMessage::RemoveItem { grid: 1, unique_id, to: 20, success: false } if unique_id == uid_cursed
        ));

        // 4. 使用神水解锁一次诅咒装备卸下（C# PlayerObject.cs:6645）。
        peer.send(ClientMessage::UseItem { unique_id: uid_water });
        assert!(matches!(
            peer.recv_where(|m| matches!(m, ServerMessage::DeleteItem { .. })),
            ServerMessage::DeleteItem { unique_id, count: 1 } if unique_id == uid_water
        ));
        assert!(state.lock().unwrap().sessions.values()
            .any(|s| s.account.as_deref() == Some("equipuser") && s.unlock_curse),
            "神水应设置 UnlockCurse");
        peer.send(ClientMessage::RemoveItem { grid: 1, unique_id: uid_cursed, to: 20 });
        assert!(matches!(
            peer.recv_where(|m| matches!(m, ServerMessage::RemoveItem { .. })),
            ServerMessage::RemoveItem { grid: 1, unique_id, to: 20, success: true } if unique_id == uid_cursed
        ));
        assert!(!state.lock().unwrap().sessions.values()
            .any(|s| s.account.as_deref() == Some("equipuser") && s.unlock_curse),
            "卸下诅咒装备后 UnlockCurse 应复位");

        // 5. 装备绑定的赤血魔剑穿戴：S.RefreshItem 携带 soul_bound_id=角色 index，随后 S.EquipItem 成功。
        peer.send(ClientMessage::EquipItem { grid: 1, unique_id: uid_sword, to: 0 });
        match peer.recv_where(|m| matches!(m, ServerMessage::RefreshItem { .. })) {
            ServerMessage::RefreshItem { item, .. } => {
                assert_eq!(item.unique_id, uid_sword);
                assert_eq!(item.soul_bound_id, index, "BindOnEquip 应绑定当前角色编号");
            }
            other => panic!("期望装备绑定 RefreshItem，收到 {other:?}"),
        }
        assert!(matches!(
            peer.recv_where(|m| matches!(m, ServerMessage::EquipItem { .. })),
            ServerMessage::EquipItem { grid: 1, unique_id, to: 0, success: true } if unique_id == uid_sword
        ));

        // 6. 他人灵魂绑定物品不可穿戴（C# PlayerObject.cs:6287）。
        peer.send(ClientMessage::EquipItem { grid: 1, unique_id: uid_bound, to: 0 });
        assert!(matches!(
            peer.recv_where(|m| matches!(m, ServerMessage::EquipItem { .. })),
            ServerMessage::EquipItem { grid: 1, unique_id, to: 0, success: false } if unique_id == uid_bound
        ));

        // 7. 卸下时目标背包格必须为空（C# PlayerObject.cs:5737 / CanRemoveItem:8711）；格 20 已被诅咒木剑占用。
        peer.send(ClientMessage::RemoveItem { grid: 1, unique_id: uid_sword, to: 20 });
        assert!(matches!(
            peer.recv_where(|m| matches!(m, ServerMessage::RemoveItem { .. })),
            ServerMessage::RemoveItem { grid: 1, unique_id, to: 20, success: false } if unique_id == uid_sword
        ));

        runtime.stop();
        let reloaded = RuntimeState::new(&root, accounts.clone(), true);
        let c = reloaded.accounts.get("equipuser").unwrap()
            .characters.iter().find(|c| c.index == index).unwrap();
        assert_eq!(c.equipment[0].as_ref().unwrap().item_index, 1256);
        assert_eq!(c.equipment[0].as_ref().unwrap().soul_bound_id, index, "装备绑定应持久化");
        assert_eq!(c.equipment[2].as_ref().unwrap().item_index, 120);
        assert!(c.equipment[2].as_ref().unwrap().identified, "鉴定状态应持久化");
        assert_eq!(c.inventory[20].as_ref().unwrap().unique_id, uid_cursed);
        assert!(c.inventory[20].as_ref().unwrap().cursed, "诅咒标记应持久化");
        let _ = std::fs::remove_file(&accounts);
    }

    /// P0-3 服务端对齐验证：技能书使用（C# `PlayerObject.UseItem:6589` / `HumanObject.CanUseItem:1051` /
    /// `ItemInfo.IsHeroBook:49`）—— 英雄书前置提示、职业先于等级、`RequiredType.Level`、成功学技能
    /// 消耗一本（不查重）并下发 `S.NewMagic` + `S.UseItem{Success=true}`，全部用真实 `GameData.db` 与真实 TCP。
    #[test]
    fn skill_book_learning_matches_csharp_flow() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let accounts = PathBuf::from("target").join("rustcrystal-skill-accounts.txt");
        let _ = std::fs::remove_file(&accounts);
        let state = Arc::new(Mutex::new(RuntimeState::new(&root, accounts.clone(), true)));
        {
            let mut guard = state.lock().unwrap();
            guard.start_map = "0".to_string();
            guard.start_pos = (288, 616);
            guard.maps_dir = root.join("Maps");
        }
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let maps: Vec<MapInfoEntry> = rustcrystal_common::data::parse_map_info(
            &root.join("Envir").join("MapInfo.txt")
        ).unwrap().into_iter().filter(|m| m.file == "0").collect();
        let mut runtime = Runtime::new(state.clone(), logs, maps);
        let addr = runtime.start("127.0.0.1", 0).unwrap();
        let port = addr.rsplit(':').next().unwrap().parse::<u16>().unwrap();

        // 战士（class_id 0）1 级。
        let (mut peer, index) = login_and_enter(port, "skilluser", "技能测试", 0);
        peer.discard_world_monsters();

        let (uid_book, uid_book2, uid_hero, uid_fire) = {
            let mut guard = state.lock().unwrap();
            let mut bag = crate::state::empty_bag();
            // 真实技能书：基本剑术 973（战士、7 级）、英雄基本剑术 1641（英雄专用）、火球术 990（法师、7 级）。
            let book = guard.make_item(973, 1).expect("基本剑术 973 应在真实物品表");
            let book2 = guard.make_item(973, 1).expect("基本剑术 973 副本");
            let hero = guard.make_item(1641, 1).expect("英雄基本剑术 1641 应在真实物品表");
            let fire = guard.make_item(990, 1).expect("火球术 990 应在真实物品表");
            assert!(guard.entities.items.get(&1641).unwrap().is_hero_book());
            assert!(!guard.entities.items.get(&973).unwrap().is_hero_book());
            let ids = (book.unique_id, book2.unique_id, hero.unique_id, fire.unique_id);
            bag[6] = Some(book);
            bag[7] = Some(book2);
            bag[8] = Some(hero);
            bag[9] = Some(fire);
            let c = guard.accounts.get_mut("skilluser").unwrap()
                .characters.iter_mut().find(|c| c.index == index).unwrap();
            assert_eq!(c.level, 1, "新建角色应为 1 级");
            assert_eq!(c.class_id, 0);
            c.inventory = bag;
            // 新手战士自带基础剑术/攻杀剑术；清空后便于精确断言技能书学习结果。
            c.magics.clear();
            ids
        };

        // 1. 1 级战士用基本剑术书（要求 7 级）：C# CanUseItem → LowLevel「你的等级不足。」+ S.UseItem{false}。
        peer.send(ClientMessage::UseItem { unique_id: uid_book });
        match peer.recv_where(|m| matches!(m, ServerMessage::Chat { .. })) {
            ServerMessage::Chat { message, chat_type } => {
                assert_eq!(message, "你的等级不足。", "提示应取 Localization/Chinese.json 的 LowLevel");
                assert_eq!(chat_type, 2, "CanUseItem 失败提示应为 ChatType.System");
            }
            other => panic!("期望 Chat，收到 {other:?}"),
        }
        assert!(matches!(
            peer.recv_where(|m| matches!(m, ServerMessage::UseItem { .. })),
            ServerMessage::UseItem { unique_id, success: false, grid: 1 } if unique_id == uid_book
        ));

        // 2. 英雄专用技能书：先于 CanUseItem 拦截（1 级若不先拦会报等级不足），只提示不消耗。
        peer.send(ClientMessage::UseItem { unique_id: uid_hero });
        match peer.recv_where(|m| matches!(m, ServerMessage::Chat { .. })) {
            ServerMessage::Chat { message, chat_type } => {
                assert_eq!(message, "这是英雄技能书，只能由英雄学习。");
                assert_eq!(chat_type, 3, "英雄书提示应为 ChatType.Hint");
            }
            other => panic!("期望 Chat，收到 {other:?}"),
        }
        assert!(matches!(
            peer.recv_where(|m| matches!(m, ServerMessage::UseItem { .. })),
            ServerMessage::UseItem { unique_id, success: false, grid: 1 } if unique_id == uid_hero
        ));

        // 3. 战士用火球术书：职业校验先于等级（1 级也报职业，不报等级不足）。
        peer.send(ClientMessage::UseItem { unique_id: uid_fire });
        match peer.recv_where(|m| matches!(m, ServerMessage::Chat { .. })) {
            ServerMessage::Chat { message, chat_type } => {
                assert_eq!(message, "战士不能使用该物品。");
                assert_eq!(chat_type, 2);
            }
            other => panic!("期望 Chat，收到 {other:?}"),
        }
        assert!(matches!(
            peer.recv_where(|m| matches!(m, ServerMessage::UseItem { .. })),
            ServerMessage::UseItem { unique_id, success: false, grid: 1 } if unique_id == uid_fire
        ));

        {
            let guard = state.lock().unwrap();
            let c = guard.accounts.get("skilluser").unwrap()
                .characters.iter().find(|c| c.index == index).unwrap();
            assert!(c.magics.is_empty(), "失败的使用不应学会技能");
            for slot in 6..=9 {
                assert!(c.inventory[slot].is_some(), "失败的使用不应消耗物品（槽位 {slot}）");
            }
        }

        // 4. 升到 30 级后使用基本剑术书：S.NewMagic(spell=1, level=0, key=0) → 消耗一本 → S.UseItem{true}。
        {
            let mut guard = state.lock().unwrap();
            let c = guard.accounts.get_mut("skilluser").unwrap()
                .characters.iter_mut().find(|c| c.index == index).unwrap();
            c.level = 30;
        }
        peer.send(ClientMessage::UseItem { unique_id: uid_book });
        match peer.recv_where(|m| matches!(m, ServerMessage::NewMagic(_))) {
            ServerMessage::NewMagic(magic) => {
                assert_eq!(magic.spell, 1);
                assert_eq!(magic.name, "基本剑术");
                assert_eq!(magic.level, 0, "技能书学会的技能为 0 级（C# new UserMagic 默认 Level=0）");
                assert_eq!(magic.key, 0, "技能书学会的技能 Key=0（C# new UserMagic 默认 Key=0）");
                assert_eq!(magic.experience, 0);
                // C# `UserMagic.CreateClientMagic`：Need1..3 / Level1..3 取技能表真实值（基本剑术 1 级需求 270）。
                assert_eq!(magic.need1, 270, "Need1 应为 Magics 表「1级需求」的真实值");
            }
            other => panic!("期望 NewMagic，收到 {other:?}"),
        }
        assert!(matches!(
            peer.recv_where(|m| matches!(m, ServerMessage::UseItem { .. })),
            ServerMessage::UseItem { unique_id, success: true, grid: 1 } if unique_id == uid_book
        ));
        {
            let guard = state.lock().unwrap();
            let c = guard.accounts.get("skilluser").unwrap()
                .characters.iter().find(|c| c.index == index).unwrap();
            assert_eq!(c.magics.len(), 1);
            assert_eq!(c.magics[0].spell, 1);
            assert_eq!(c.magics[0].level, 0);
            assert!(c.inventory[6].is_none(), "技能书应消耗（清空槽位）");
            assert!(c.inventory[7].is_some(), "副本不应被消耗");
        }

        // 5. C# 技能书不查重：`Info.Magics.Add(magic)` 无条件追加，再学一次仍下发 NewMagic 并消耗。
        peer.send(ClientMessage::UseItem { unique_id: uid_book2 });
        assert!(matches!(
            peer.recv_where(|m| matches!(m, ServerMessage::NewMagic(_))),
            ServerMessage::NewMagic(ref m) if m.spell == 1
        ));
        assert!(matches!(
            peer.recv_where(|m| matches!(m, ServerMessage::UseItem { .. })),
            ServerMessage::UseItem { unique_id, success: true, grid: 1 } if unique_id == uid_book2
        ));
        // 30 级战士仍不能学英雄技能书，物品保留。
        peer.send(ClientMessage::UseItem { unique_id: uid_hero });
        assert!(matches!(
            peer.recv_where(|m| matches!(m, ServerMessage::Chat { .. })),
            ServerMessage::Chat { ref message, .. } if message == "这是英雄技能书，只能由英雄学习。"
        ));
        assert!(matches!(
            peer.recv_where(|m| matches!(m, ServerMessage::UseItem { .. })),
            ServerMessage::UseItem { unique_id, success: false, grid: 1 } if unique_id == uid_hero
        ));

        runtime.stop();
        let reloaded = RuntimeState::new(&root, accounts.clone(), true);
        let c = reloaded.accounts.get("skilluser").unwrap()
            .characters.iter().find(|c| c.index == index).unwrap();
        assert_eq!(c.magics.iter().map(|m| m.spell).collect::<Vec<_>>(), vec![1, 1], "技能表应持久化");
        assert!(c.inventory[6].is_none() && c.inventory[7].is_none());
        assert_eq!(c.inventory[8].as_ref().unwrap().item_index, 1641, "英雄书应仍在背包");
        assert_eq!(c.inventory[9].as_ref().unwrap().item_index, 990);
        let _ = std::fs::remove_file(&accounts);
    }

    /// P0-2 服务端对齐验证：攻击模式切换、PK 击杀 +100、棕/黄/红名、死亡掉落、
    /// `C.TownRevive` 与红名 PK 监狱传送，全部使用真实 Crystal 数据与双 TCP 连接。
    #[test]
    fn pk_mode_death_revive_end_to_end() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let accounts = PathBuf::from("target").join("rustcrystal-pk-accounts.txt");
        let _ = std::fs::remove_file(&accounts);
        let state = Arc::new(Mutex::new(RuntimeState::new(&root, accounts.clone(), true)));
        {
            let mut guard = state.lock().unwrap();
            guard.start_map = "0".to_string();
            guard.start_pos = (288, 616);
            guard.maps_dir = root.join("Maps");
        }
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let maps: Vec<MapInfoEntry> = rustcrystal_common::data::parse_map_info(
            &root.join("Envir").join("MapInfo.txt")
        ).unwrap().into_iter().filter(|m| m.file == "0" || m.file == "3").collect();
        let mut runtime = Runtime::new(state.clone(), logs, maps);
        let addr = runtime.start("127.0.0.1", 0).unwrap();
        let port = addr.rsplit(':').next().unwrap().parse::<u16>().unwrap();

        let (mut a, a_index) = login_and_enter(port, "pk_a", "PK甲", 1);
        let (mut b, b_index) = login_and_enter(port, "pk_b", "PK乙", 1);
        a.discard_world_monsters();
        b.discard_world_monsters();

        // 1. ChangeAMode / ChangePMode 严格按 C# 包号与字节回环。
        a.send(ClientMessage::ChangeAMode { mode: crate::pk::attack_mode::ALL });
        assert!(matches!(
            a.recv_where(|m| matches!(m, ServerMessage::ChangeAMode { mode: 5 })),
            ServerMessage::ChangeAMode { mode: 5 }
        ));
        a.send(ClientMessage::ChangePMode { mode: crate::pk::pet_mode::NONE });
        assert!(matches!(
            a.recv_where(|m| matches!(m, ServerMessage::ChangePMode { mode: 3 })),
            ServerMessage::ChangePMode { mode: 3 }
        ));
        {
            let guard = state.lock().unwrap();
            let ca = guard.accounts.get("pk_a").unwrap().characters.iter().find(|c| c.index == a_index).unwrap();
            assert_eq!(ca.a_mode, 5);
            assert_eq!(ca.p_mode, 3);
        }

        // 2. 放到非安全区相邻可走格；清空乙的防御与装备，确保甲方必定命中。
        let setup = {
            let mut guard = state.lock().unwrap();
            let grid = guard.grid.clone().unwrap();
            assert!(grid.is_walkable(288, 616) && grid.is_walkable(289, 616), "测试格应可走");
            assert!(!crate::pk::in_safe_zone(&guard, "0", 288, 616), "测试格应在安全区外");
            let cb = guard.accounts.get_mut("pk_b").unwrap()
                .characters.iter_mut().find(|c| c.index == b_index).unwrap();
            cb.x = 289;
            cb.y = 616;
            cb.equipment = vec![None; 14];
            cb.hp = 1;
            let ca = guard.accounts.get_mut("pk_a").unwrap()
                .characters.iter_mut().find(|c| c.index == a_index).unwrap();
            ca.x = 288;
            ca.y = 616;
            (guard.sessions.values().find(|s| s.account.as_deref() == Some("pk_a")).unwrap().id,
             guard.sessions.values().find(|s| s.account.as_deref() == Some("pk_b")).unwrap().id)
        };
        let (a_sid, b_sid) = setup;
        // 3. 首次击杀：乙收到 S.Death，甲获得棕名（C# GetNameColour 中棕名优先于 100 PK 黄名）。
        a.send(ClientMessage::Attack { direction: 2, spell: 0 });
        assert!(matches!(b.recv_where(|m| matches!(m, ServerMessage::Death { .. })),
                         ServerMessage::Death { x: 289, y: 616, .. }));
        let colour = a.recv_where(|m| matches!(m, ServerMessage::ColourChanged { .. }));
        assert!(matches!(colour, ServerMessage::ColourChanged { name_colour: crate::pk::name_colour::SADDLE_BROWN }),
            "C# GetNameColour 中棕名优先于 100 PK 黄名");
        {
            let guard = state.lock().unwrap();
            let ca = guard.accounts.get("pk_a").unwrap().characters.iter().find(|c| c.index == a_index).unwrap();
            let cb = guard.accounts.get("pk_b").unwrap().characters.iter().find(|c| c.index == b_index).unwrap();
            assert_eq!(ca.pk_points, 100, "击杀玩家应加 100 PK 点");
            assert!(cb.dead && cb.hp == 0, "被击杀玩家应进入死亡状态");
        }
        // 4. 乙回城复活：满血、dead=false、收到 S.Revived。
        b.send(ClientMessage::TownRevive);
        let revived = b.recv_where(|m| matches!(m, ServerMessage::Revived));
        assert!(matches!(revived, ServerMessage::Revived));
        {
            let guard = state.lock().unwrap();
            let cb = guard.accounts.get("pk_b").unwrap().characters.iter().find(|c| c.index == b_index).unwrap();
            assert!(!cb.dead && cb.hp > 0, "TownRevive 后应复活并回满血");
        }
        // 5. 第二次击杀：甲 PK 达 200 变红名。
        {
            let mut guard = state.lock().unwrap();
            guard.sessions.get_mut(&a_sid).unwrap().next_attack_at = None;
            let cb = guard.accounts.get_mut("pk_b").unwrap()
                .characters.iter_mut().find(|c| c.index == b_index).unwrap();
            cb.x = 289;
            cb.y = 616;
            cb.hp = 1;
            // 跳过 C# 的 BrownTime 灰名保护窗口，验证连续击杀的 PK 累计。
            cb.brown_until_ms = 0;
        }
        a.send(ClientMessage::Attack { direction: 2, spell: 0 });
        assert!(matches!(b.recv_where(|m| matches!(m, ServerMessage::Death { .. })),
                         ServerMessage::Death { .. }));
        let red = a.recv_where(|m| matches!(m, ServerMessage::ColourChanged { name_colour: crate::pk::name_colour::RED }));
        assert!(matches!(red, ServerMessage::ColourChanged { name_colour: crate::pk::name_colour::RED }));
        {
            let guard = state.lock().unwrap();
            let ca = guard.accounts.get("pk_a").unwrap().characters.iter().find(|c| c.index == a_index).unwrap();
            assert_eq!(ca.pk_points, 200, "两次击杀后应为红名");
        }
        // 6. 乙切 All 反杀红名甲（PK > 200）：验证 RedDeathDrop 背包全掉与红名 PK 监狱复活。
        b.send(ClientMessage::ChangeAMode { mode: crate::pk::attack_mode::ALL });
        assert!(matches!(
            b.recv_where(|m| matches!(m, ServerMessage::ChangeAMode { mode: 5 })),
            ServerMessage::ChangeAMode { mode: 5 }
        ));
        {
            let mut guard = state.lock().unwrap();
            guard.sessions.get_mut(&b_sid).unwrap().next_attack_at = None;
            // 固定取一件无绑定保护、不可堆叠的武器模板（木剑类），避免 HashMap 随机序取到
            // BindMode.DontDeathdrop / BreakOnDeath 物品导致掉落断言随机失败。
            let template = guard.entities.items.values()
                .find(|i| i.kind == 1 && i.bind == 0 && i.stack_size <= 1)
                .map(|i| i.id)
                .unwrap_or(221);
            let items: Vec<_> = (0..3).filter_map(|_| guard.make_item(template, 1)).collect();
            let ca = guard.accounts.get_mut("pk_a").unwrap()
                .characters.iter_mut().find(|c| c.index == a_index).unwrap();
            ca.x = 288;
            ca.y = 616;
            ca.hp = 1;
            ca.pk_points = 201; // 超过 C# Die 的 RedDeathDrop 阈值 200
            ca.equipment = vec![None; 14];
            for (slot, item) in items.into_iter().enumerate() {
                ca.inventory[crate::state::BELT_SIZE + slot] = Some(item);
            }
            let cb = guard.accounts.get_mut("pk_b").unwrap()
                .characters.iter_mut().find(|c| c.index == b_index).unwrap();
            cb.x = 289;
            cb.y = 616;
            cb.equipment = vec![None; 14];
        }
        b.send(ClientMessage::Attack { direction: 6, spell: 0 });
        assert!(matches!(a.recv_where(|m| matches!(m, ServerMessage::Death { .. })),
                         ServerMessage::Death { x: 288, y: 616, .. }));
        {
            let guard = state.lock().unwrap();
            let ca = guard.accounts.get("pk_a").unwrap().characters.iter().find(|c| c.index == a_index).unwrap();
            assert!(ca.dead, "红名甲应进入死亡状态");
            assert_eq!(crate::state::bag_items(&ca.inventory).count(), 0,
                "C# RedDeathDrop 应掉光红名玩家背包所有未绑定物品");
        }

        // 7. 红名回城复活应被送往 [PKTown] 地图 3 的 (848,677)。
        a.send(ClientMessage::TownRevive);
        let map_changed = a.recv_where(|m| matches!(m, ServerMessage::MapChanged { .. }));
        match map_changed {
            ServerMessage::MapChanged { info, x, y, .. } => {
                assert_eq!(info.file_name, "3", "红名复活应进入 PK 监狱地图");
                assert_eq!((x, y), (848, 677), "红名复活坐标应取 Setup.ini [PKTown]");
            }
            other => panic!("期望 MapChanged，收到 {other:?}"),
        }
        assert!(matches!(a.recv_where(|m| matches!(m, ServerMessage::Revived)), ServerMessage::Revived));
        {
            let guard = state.lock().unwrap();
            let ca = guard.accounts.get("pk_a").unwrap().characters.iter().find(|c| c.index == a_index).unwrap();
            assert_eq!(ca.map, "3");
            assert!(!ca.dead && ca.hp > 0);
        }
        let _ = (a_sid, b_sid);

        runtime.stop();
        let _ = std::fs::remove_file(&accounts);
    }

    /// P0 第 4 项「释放技能」端到端：真实 `GameData.db` + 真实 TCP。
    /// 覆盖 `C.Magic`(58) → `S.Magic`/`S.UserLocation`/`HealthChanged`/`S.ObjectMagic`，
    /// 延时结算 `DamageIndicator`/`ObjectStruck`/`ObjectHealth`，`LevelMagic` 升级
    /// `S.MagicDelay` + `S.MagicLeveled`，未学习技能回 `S.UserLocation`，以及
    /// 灵魂火符（64）从装备栏扣护身符（`S.DeleteItem`）与无符 `Cast:false`。
    #[test]
    fn cast_magic_flow_end_to_end() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let accounts = PathBuf::from("target").join("rustcrystal-test-magic-accounts.txt");
        let _ = std::fs::remove_file(&accounts);
        let state = Arc::new(Mutex::new(RuntimeState::new(&root, accounts.clone(), true)));
        {
            let mut guard = state.lock().unwrap();
            guard.start_map = "0".to_string();
            guard.start_pos = (288, 616);
            guard.maps_dir = root.join("Maps");
        }
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let maps: Vec<MapInfoEntry> = rustcrystal_common::data::parse_map_info(
            &root.join("Envir").join("MapInfo.txt")
        ).unwrap().into_iter().filter(|m| m.file == "0").collect();
        let mut runtime = Runtime::new(state.clone(), logs, maps);
        let addr = runtime.start("127.0.0.1", 0).unwrap();
        let port = addr.rsplit(':').next().unwrap().parse::<u16>().unwrap();

        let (mut caster, caster_index) = login_and_enter(port, "magic_caster", "施法测试", 1);
        let (mut watcher, _watcher_index) = login_and_enter(port, "magic_watcher", "观察测试", 1);
        caster.discard_world_monsters();
        watcher.discard_world_monsters();
        caster.drain_pending();
        watcher.drain_pending();

        // 清空刷怪并放一只沉睡的测试怪在施法者相邻可走格，给足蓝量。
        let monster_id = 990_001u32;
        let (caster_oid, cast_dir, monster_x, monster_y) = {
            let mut guard = state.lock().unwrap();
            let grid = guard.grid.clone().expect("地图网格应已加载");
            let (cx, cy) = (288, 616);
            let dirs: [(u8, i32, i32); 8] = [
                (2, 1, 0), (4, 0, 1), (6, -1, 0), (0, 0, -1),
                (3, 1, 1), (1, 1, -1), (5, -1, 1), (7, -1, -1),
            ];
            let (dir, mx, my) = dirs.iter()
                .map(|(d, dx, dy)| (*d, cx + dx, cy + dy))
                .find(|(_, x, y)| grid.is_walkable(*x, *y))
                .expect("出生点旁边应存在可走格");
            guard.world.monsters.clear();
            guard.world.respawns.clear();
            guard.world.monsters.insert(monster_id, crate::state::Monster {
                object_id: monster_id, info_id: 0, name: "测试怪".into(), image: 60, ai: 0,
                effect: 0, rarity: 0, light: 0, level: 5, view: 8, exp: 10,
                min_ac: 0, max_ac: 0, min_mac: 0, max_mac: 0, min_dc: 1, max_dc: 2,
                undead: false, magic_resist: 0, x: mx, y: my, direction: 0,
                hp: 500, max_hp: 500, spawn: Default::default(), spawn_slot: None,
                wake_at: std::time::Instant::now() + Duration::from_secs(3600),
                last_attack: None, attack_speed_ms: 1300, move_speed_ms: 600,
                last_move: None, buffs: Vec::new(),  
                is_pet: false, owner_session: None, pet_level: 0, max_pet_level: 0, pet_experience: 0, route: Vec::new(), route_point: 0,
                route_waiting: false, roam_at: None,
                enter_seq: 0, heal_amount: 0, heal_time_ms: 0, operate_time_ms: 0,
            
                poisons: Vec::new(),
                shock_time_ms: 0,
                hallucination_time_ms: 0,
                hidden: false,
                rev_time_ms: 0,
                monster_buffs: Vec::new(),
                base_move_speed_ms: 600,
                base_attack_speed_ms: 1300,
            });
            let caster_sid = guard.sessions.values()
                .find(|s| s.account.as_deref() == Some("magic_caster")).unwrap().id;
            let caster_oid = guard.sessions.get(&caster_sid).unwrap().object_id;
            let ch = guard.accounts.get_mut("magic_caster").unwrap()
                .characters.iter_mut().find(|c| c.index == caster_index).unwrap();
            ch.mp = 500;
            (caster_oid, dir, mx, my)
        };
        let _ = (monster_x, monster_y);

        // 1. 火球术(31)：本人收 S.Magic{Cast:true} + S.UserLocation + 扣蓝 S.HealthChanged；
        //    同图范围内其他玩家收 S.ObjectMagic（MapObject.Broadcast 排除自己）。
        caster.send(ClientMessage::Magic {
            object_id: 0, spell: 31, direction: cast_dir, target_id: monster_id,
            x: 0, y: 0, spell_target_lock: false,
        });
        let mut self_magic = None;
        let mut user_location = false;
        let mut mp_after_cast = None;
        for _ in 0..200 {
            match caster.recv() {
                ServerMessage::Magic { spell, target_id, cast, level, .. } if spell == 31 => {
                    self_magic = Some((target_id, cast, level));
                }
                ServerMessage::UserLocation { direction, .. } => {
                    assert_eq!(direction, cast_dir, "施法成功回包朝向应为请求方向");
                    user_location = true;
                }
                ServerMessage::HealthChanged { mp, .. } => { mp_after_cast = Some(mp); }
                ServerMessage::MagicCast { .. } | ServerMessage::ObjectMagic { .. }
                | ServerMessage::ObjectWalk { .. } | ServerMessage::ObjectTurn { .. }
                | ServerMessage::ObjectDied { .. } | ServerMessage::ObjectRemove { .. }
                | ServerMessage::ObjectStruck { .. } | ServerMessage::ObjectHealth { .. }
                | ServerMessage::DamageIndicator { .. }
                | ServerMessage::KeepAlive { .. } | ServerMessage::ObjectMonster(_)
                | ServerMessage::CharacterStats(_) | ServerMessage::Chat { .. }
                | ServerMessage::ObjectEffect { .. } | ServerMessage::ObjectProjectile { .. }
                | ServerMessage::AddBuff(_) | ServerMessage::RemoveBuff { .. }
                | ServerMessage::PauseBuff { .. } | ServerMessage::ObjectSpell { .. }
                | ServerMessage::SetConcentration { .. } | ServerMessage::SetElemental { .. } => {}
                other => panic!("期望施法回包，收到 {other:?}"),
            }
            if self_magic.is_some() && user_location && mp_after_cast.is_some() { break; }
        }
        assert_eq!(self_magic, Some((monster_id, true, 1)),
            "S.Magic 应为 spell=31 target=怪物 Cast=true Level=1");
        assert!(user_location, "施法成功应回 S.UserLocation 同步朝向");
        assert_eq!(mp_after_cast, Some(495), "火球术 1 级蓝耗 = 3 + 2*1 = 5");

        let other_magic = watcher.recv_where(|m| matches!(m, ServerMessage::ObjectMagic { spell: 31, .. }));
        match other_magic {
            ServerMessage::ObjectMagic {
                object_id, spell, target_id, cast, level, self_broadcast, direction, ..
            } => {
                assert_eq!((object_id, spell, target_id, cast, level, self_broadcast, direction),
                    (caster_oid, 31, monster_id, true, 1, false, cast_dir),
                    "S.ObjectMagic 字段应与 C# HumanObject.Magic 广播一致");
            }
            other => panic!("期望 ObjectMagic，收到 {other:?}"),
        }

        // 延时结算（距离 1 → MaxDistance*50+500 = 550ms）：伤害飘字 / 受击 / 血条。
        let dealt = match caster.recv_where(|m| matches!(m,
            ServerMessage::DamageIndicator { object_id, kind: 0, .. } if *object_id == monster_id)) {
            ServerMessage::DamageIndicator { damage, .. } => {
                assert!(damage > 0, "火球术命中应有正伤害");
                damage
            }
            other => panic!("期望 DamageIndicator，收到 {other:?}"),
        };
        let struck = watcher.recv_where(|m| matches!(m,
            ServerMessage::ObjectStruck { object_id, .. } if *object_id == monster_id));
        assert!(matches!(struck,
            ServerMessage::ObjectStruck { attacker_id, object_id, .. }
                if attacker_id == caster_oid && object_id == monster_id));
        {
            let guard = state.lock().unwrap();
            let monster = guard.world.monsters.get(&monster_id).expect("测试怪应存活");
            assert_eq!(monster.hp, 500 - dealt, "怪物扣血应等于飘字伤害");
            let ch = guard.accounts.get("magic_caster").unwrap()
                .characters.iter().find(|c| c.index == caster_index).unwrap();
            assert_eq!(ch.mp, 495);
            assert!(ch.action_time_ms > guard.time_ms.saturating_sub(2500), "应写入 ActionTime 锁定");
            assert!(ch.magics.iter().find(|m| m.spell == 31).unwrap().cast_time_ms > 0,
                "成功施法应记录 CastTime 冷却");
        }

        // 2. 未学习技能（雷电术 36）：C# HumanObject.Magic 未学会分支只回 S.UserLocation，不回 S.Magic。
        {
            let mut guard = state.lock().unwrap();
            guard.time_ms += 10_000;
            let ch = guard.accounts.get_mut("magic_caster").unwrap()
                .characters.iter_mut().find(|c| c.index == caster_index).unwrap();
            ch.spell_time_ms = 0;
            ch.action_time_ms = 0;
            ch.attack_time_ms = 0;
        }
        caster.send(ClientMessage::Magic {
            object_id: 0, spell: 36, direction: cast_dir, target_id: 0,
            x: 0, y: 0, spell_target_lock: false,
        });
        let mut saw_magic_36 = false;
        loop {
            match caster.recv() {
                ServerMessage::UserLocation { .. } => break,
                ServerMessage::Magic { spell: 36, .. } => { saw_magic_36 = true; break; }
                ServerMessage::KeepAlive { .. } | ServerMessage::ObjectWalk { .. }
                | ServerMessage::ObjectTurn { .. } | ServerMessage::ObjectMagic { .. }
                | ServerMessage::CharacterStats(_) | ServerMessage::ObjectEffect { .. } | ServerMessage::ObjectProjectile { .. }
                | ServerMessage::AddBuff(_) | ServerMessage::RemoveBuff { .. }
                | ServerMessage::PauseBuff { .. } | ServerMessage::ObjectSpell { .. }
                | ServerMessage::SetConcentration { .. } | ServerMessage::SetElemental { .. }
                | ServerMessage::ObjectHealth { .. } => {}
                other => panic!("期望未学习技能回 S.UserLocation，收到 {other:?}"),
            }
        }
        assert!(!saw_magic_36, "未学会的技能不应回 S.Magic");
        {
            let guard = state.lock().unwrap();
            let ch = guard.accounts.get("magic_caster").unwrap()
                .characters.iter().find(|c| c.index == caster_index).unwrap();
            assert_eq!(ch.mp, 495, "未学会技能不应扣蓝");
        }

        // 3. LevelMagic：角色 10 级、火球术 0 级经验 199（Need1=200）命中后升 1 级，
        //    应依次下发 S.MagicDelay{delay:1800} 与 S.MagicLeveled{level:1}。
        {
            let mut guard = state.lock().unwrap();
            guard.time_ms += 10_000;
            if let Some(monster) = guard.world.monsters.get_mut(&monster_id) {
                monster.hp = 500;
            }
            let ch = guard.accounts.get_mut("magic_caster").unwrap()
                .characters.iter_mut().find(|c| c.index == caster_index).unwrap();
            ch.level = 10;
            ch.hp = 100;
            ch.mp = 500;
            ch.spell_time_ms = 0;
            ch.action_time_ms = 0;
            ch.attack_time_ms = 0;
            let magic = ch.magics.iter_mut().find(|m| m.spell == 31).unwrap();
            magic.level = 0;
            magic.experience = 199;
            magic.cast_time_ms = 0;
        }
        caster.send(ClientMessage::Magic {
            object_id: 0, spell: 31, direction: cast_dir, target_id: monster_id,
            x: 0, y: 0, spell_target_lock: false,
        });
        let cast_msg = caster.recv_where(|m| matches!(m, ServerMessage::Magic { spell: 31, .. }));
        assert!(matches!(cast_msg, ServerMessage::Magic { cast: true, level: 0, target_id, .. } if target_id == monster_id),
            "升级前施法回包应带当前技能等级 0：{cast_msg:?}");
        let mut delay_msg = None;
        let mut leveled_msg = None;
        for _ in 0..600 {
            match caster.recv() {
                ServerMessage::MagicDelay { object_id, spell, delay } if spell == 31 => {
                    delay_msg = Some((object_id, delay));
                }
                ServerMessage::MagicLeveled { object_id, spell, level, experience } if spell == 31 => {
                    leveled_msg = Some((object_id, level, experience));
                }
                ServerMessage::DamageIndicator { .. } | ServerMessage::ObjectStruck { .. }
                | ServerMessage::ObjectHealth { .. } | ServerMessage::HealthChanged { .. }
                | ServerMessage::UserLocation { .. } | ServerMessage::Magic { .. }
                | ServerMessage::KeepAlive { .. } | ServerMessage::ObjectWalk { .. }
                | ServerMessage::ObjectTurn { .. } | ServerMessage::ObjectEffect { .. } | ServerMessage::ObjectProjectile { .. }
                | ServerMessage::AddBuff(_) | ServerMessage::RemoveBuff { .. }
                | ServerMessage::PauseBuff { .. } | ServerMessage::ObjectSpell { .. }
                | ServerMessage::SetConcentration { .. } | ServerMessage::SetElemental { .. }
                | ServerMessage::CharacterStats(_) | ServerMessage::ObjectMonster(_) => {}
                other => panic!("期望技能升级包，收到 {other:?}"),
            }
            if delay_msg.is_some() && leveled_msg.is_some() { break; }
        }
        assert_eq!(delay_msg, Some((caster_oid, 1800)),
            "升级后应先发 S.MagicDelay{{ObjectID,Spell:31,Delay:1800}}");
        match leveled_msg {
            Some((object_id, level, experience)) => {
                assert_eq!((object_id, level), (caster_oid, 1), "火球术应升到 1 级");
                assert!(experience <= 2, "经验余量 = 199 + roll - 200 ∈ 0..=2，实际 {experience}");
            }
            None => panic!("未收到 S.MagicLeveled"),
        }

        // 4. 灵魂火符(64)：装备栏护身符栏（槽 9）扣 1 并下发 S.DeleteItem；无符 Cast:false、targetID=0。
        let (amulet_uid, amulet_item_index) = {
            let mut guard = state.lock().unwrap();
            guard.time_ms += 10_000;
            let amulet_id = guard.entities.items.values()
                .find(|i| i.kind == 8 && i.shape == 0).map(|i| i.id)
                .expect("真实物品表应含 Shape=0 的护身符");
            let amulet = guard.make_item(amulet_id, 2).expect("应能创建护身符");
            let uid = amulet.unique_id;
            let ch = guard.accounts.get_mut("magic_caster").unwrap()
                .characters.iter_mut().find(|c| c.index == caster_index).unwrap();
            ch.equipment[9] = Some(amulet);
            ch.hp = 100;
            ch.mp = 500;
            ch.spell_time_ms = 0;
            ch.action_time_ms = 0;
            ch.attack_time_ms = 0;
            if !ch.magics.iter().any(|m| m.spell == 64) {
                ch.magics.push(crate::state::CharacterMagic {
                    spell: 64, level: 1, experience: 0, key: 0, cast_time_ms: 0,
                });
            }
            (uid, amulet_id)
        };
        caster.send(ClientMessage::Magic {
            object_id: 0, spell: 64, direction: cast_dir, target_id: monster_id,
            x: 0, y: 0, spell_target_lock: false,
        });
        let mut soul_cast = None;
        let mut delete_item = None;
        for _ in 0..200 {
            match caster.recv() {
                ServerMessage::Magic { spell, target_id, cast, .. } if spell == 64 => {
                    soul_cast = Some((target_id, cast));
                }
                ServerMessage::DeleteItem { unique_id, count } => {
                    delete_item = Some((unique_id, count));
                }
                ServerMessage::HealthChanged { .. } | ServerMessage::UserLocation { .. }
                | ServerMessage::MagicDelay { .. } | ServerMessage::MagicLeveled { .. }
                | ServerMessage::ObjectMagic { .. } | ServerMessage::ObjectWalk { .. }
                | ServerMessage::ObjectTurn { .. } | ServerMessage::KeepAlive { .. }
                | ServerMessage::ObjectEffect { .. } | ServerMessage::ObjectProjectile { .. }
                | ServerMessage::AddBuff(_) | ServerMessage::RemoveBuff { .. }
                | ServerMessage::PauseBuff { .. } | ServerMessage::ObjectSpell { .. }
                | ServerMessage::SetConcentration { .. } | ServerMessage::SetElemental { .. } | ServerMessage::CharacterStats(_) => {}
                other => panic!("期望灵魂火符回包，收到 {other:?}"),
            }
            if soul_cast.is_some() && delete_item.is_some() { break; }
        }
        assert_eq!(soul_cast, Some((monster_id, true)), "有符且目标合法应 Cast=true");
        assert_eq!(delete_item, Some((amulet_uid, 1)), "应下发 S.DeleteItem 扣 1 个护身符");
        {
            let mut guard = state.lock().unwrap();
            let ch = guard.accounts.get("magic_caster").unwrap()
                .characters.iter().find(|c| c.index == caster_index).unwrap();
            assert_eq!(ch.equipment[9].as_ref().unwrap().count, 1, "装备栏护身符 2 → 1");
            assert_eq!(ch.equipment[9].as_ref().unwrap().item_index, amulet_item_index);
            guard.time_ms += 10_000;
            let ch = guard.accounts.get_mut("magic_caster").unwrap()
                .characters.iter_mut().find(|c| c.index == caster_index).unwrap();
            ch.equipment[9] = None;
            ch.mp = 500;
            ch.spell_time_ms = 0;
            ch.action_time_ms = 0;
            ch.attack_time_ms = 0;
        }
        caster.send(ClientMessage::Magic {
            object_id: 0, spell: 64, direction: cast_dir, target_id: monster_id,
            x: 0, y: 0, spell_target_lock: false,
        });
        let mut soul_cast = None;
        let mut saw_delete = false;
        for _ in 0..200 {
            match caster.recv() {
                ServerMessage::Magic { spell, target_id, cast, .. } if spell == 64 => {
                    soul_cast = Some((target_id, cast));
                }
                ServerMessage::DeleteItem { .. } => { saw_delete = true; }
                ServerMessage::HealthChanged { .. } | ServerMessage::UserLocation { .. }
                | ServerMessage::MagicDelay { .. } | ServerMessage::MagicLeveled { .. }
                | ServerMessage::ObjectMagic { .. } | ServerMessage::ObjectWalk { .. }
                | ServerMessage::ObjectTurn { .. } | ServerMessage::KeepAlive { .. }
                | ServerMessage::ObjectEffect { .. } | ServerMessage::ObjectProjectile { .. }
                | ServerMessage::AddBuff(_) | ServerMessage::RemoveBuff { .. }
                | ServerMessage::PauseBuff { .. } | ServerMessage::ObjectSpell { .. }
                | ServerMessage::SetConcentration { .. } | ServerMessage::SetElemental { .. } | ServerMessage::CharacterStats(_)
                | ServerMessage::DamageIndicator { .. } | ServerMessage::ObjectStruck { .. }
                | ServerMessage::ObjectHealth { .. } => {}
                other => panic!("期望灵魂火符无符回包，收到 {other:?}"),
            }
            if soul_cast.is_some() { break; }
        }
        assert_eq!(soul_cast, Some((0, false)), "无护身符应 Cast=false 且 targetID=0");
        assert!(!saw_delete, "无护身符不应下发 S.DeleteItem");

        runtime.stop();
        let _ = std::fs::remove_file(&accounts);
    }

    fn aoe_spawn_monster(
        guard: &mut RuntimeState,
        id: u32,
        x: i32,
        y: i32,
        hp: i32,
        undead: bool,
    ) {
        guard.world.monsters.insert(id, crate::state::Monster {
            object_id: id, info_id: 0, name: format!("群攻测试怪{id}"), image: 60, ai: 0,
            effect: 0, rarity: 0, light: 0, level: 5, view: 8, exp: 10,
            min_ac: 0, max_ac: 0, min_mac: 0, max_mac: 0, min_dc: 1, max_dc: 2,
            undead, magic_resist: 0, x, y, direction: 0,
            hp, max_hp: hp, spawn: Default::default(), spawn_slot: None,
            wake_at: std::time::Instant::now() + Duration::from_secs(3600),
            last_attack: None, attack_speed_ms: 1300, move_speed_ms: 600,
            last_move: None, buffs: Vec::new(),  
            is_pet: false, owner_session: None, route: Vec::new(), route_point: 0,
            route_waiting: false, roam_at: None,
            enter_seq: 0, heal_amount: 0, heal_time_ms: 0, operate_time_ms: 0,
        
            poisons: Vec::new(),
            shock_time_ms: 0,
            hallucination_time_ms: 0,
            hidden: false,
            rev_time_ms: 0,
            monster_buffs: Vec::new(),
            base_move_speed_ms: 600,
            base_attack_speed_ms: 1300,
            pet_level: 0,
            max_pet_level: 0,
            pet_experience: 0,
        });
    }

    fn aoe_ensure_magic(character: &mut crate::state::Character, spell: u8) {
        character.action_time_ms = 0;
        character.spell_time_ms = 0;
        character.attack_time_ms = 0;
        if let Some(magic) = character.magics.iter_mut().find(|m| m.spell == spell) {
            magic.level = 0;
            magic.experience = 0;
            magic.cast_time_ms = 0;
        } else {
            character.magics.push(crate::state::CharacterMagic {
                spell, level: 0, experience: 0, key: 0, cast_time_ms: 0,
            });
        }
    }

    struct AoeHitReport {
        damage: std::collections::HashMap<u32, i32>,
        leveled: bool,
        struck: std::collections::HashSet<u32>,
        health: std::collections::HashSet<u32>,
    }

    fn collect_aoe_hits(peer: &mut Peer, ids: &[u32], spell: u8) -> AoeHitReport {
        let mut report = AoeHitReport {
            damage: std::collections::HashMap::new(),
            leveled: false,
            struck: std::collections::HashSet::new(),
            health: std::collections::HashSet::new(),
        };
        for _ in 0..4000 {
            let message = peer.recv_raw();
            match message {
                ServerMessage::DamageIndicator { object_id, damage, kind: 0 }
                    if ids.contains(&object_id) => {
                    report.damage.insert(object_id, damage);
                }
                ServerMessage::ObjectStruck { object_id, .. } if ids.contains(&object_id) => {
                    report.struck.insert(object_id);
                }
                ServerMessage::ObjectHealth { object_id, .. } if ids.contains(&object_id) => {
                    report.health.insert(object_id);
                }
                ServerMessage::MagicLeveled { spell: s, .. } if s == spell => {
                    report.leveled = true;
                }
                _ => {}
            }
            if report.damage.len() == ids.len()
                && report.struck.len() == ids.len()
                && report.health.len() == ids.len()
                && report.leveled
            {
                break;
            }
        }
        report
    }

    /// P0-4 阶段 34 真实 TCP 端到端：双客户端（施法者 + 同图观察/队友）。
    /// 覆盖 FireBang 3×3 双怪（飘字/受击/血条/MagicLeveled）、ThunderStorm 不死/非不死差异、
    /// Lightning 直线命中、MassHealing 自身与旁侧队友回血 `S.HealthChanged`。
    #[test]
    fn aoe_magic_flow_end_to_end() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let accounts = PathBuf::from("target").join("rustcrystal-test-aoe-magic-accounts.txt");
        let _ = std::fs::remove_file(&accounts);
        let state = Arc::new(Mutex::new(RuntimeState::new(&root, accounts.clone(), true)));
        {
            let mut guard = state.lock().unwrap();
            guard.start_map = "0".to_string();
            guard.start_pos = (288, 616);
            guard.maps_dir = root.join("Maps");
        }
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let maps: Vec<MapInfoEntry> = rustcrystal_common::data::parse_map_info(
            &root.join("Envir").join("MapInfo.txt")
        ).unwrap().into_iter().filter(|m| m.file == "0").collect();
        let mut runtime = Runtime::new(state.clone(), logs, maps);
        let addr = runtime.start("127.0.0.1", 0).unwrap();
        let port = addr.rsplit(':').next().unwrap().parse::<u16>().unwrap();

        let (mut caster, caster_index) = login_and_enter(port, "aoe_caster", "群攻法师", 1);
        let (mut mate, mate_index) = login_and_enter(port, "aoe_mate", "群攻队友", 1);
        caster.discard_world_monsters();
        mate.discard_world_monsters();
        caster.drain_pending();
        mate.drain_pending();

        // 准备：清空刷怪/刷怪点，双角色 40 级、同格站在出生点，记录可走的邻格与直线格。
        let (neighbors, line_dir, line_cells) = {
            let mut guard = state.lock().unwrap();
            guard.world.monsters.clear();
            guard.world.respawns.clear();
            guard.pending_magic.clear();
            let grid = guard.grid.clone().expect("地图网格应已加载");
            let neighbors: Vec<(i32, i32)> = [
                (-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1),
            ].iter().map(|(dx, dy)| (288 + dx, 616 + dy))
                .filter(|(x, y)| grid.is_walkable(*x, *y)).collect();
            assert!(neighbors.len() >= 2, "出生点周围应至少有两个可走邻格：{neighbors:?}");
            const DIRS: [(u8, i32, i32); 8] = [
                (0, 0, -1), (1, 1, -1), (2, 1, 0), (3, 1, 1),
                (4, 0, 1), (5, -1, 1), (6, -1, 0), (7, -1, -1),
            ];
            let (line_dir, line_cells) = DIRS.iter().filter_map(|(dir, dx, dy)| {
                let cells: Vec<(i32, i32)> = (1..=6)
                    .map(|step| (288 + dx * step, 616 + dy * step))
                    .collect();
                let walkable: Vec<(i32, i32)> = cells.into_iter()
                    .filter(|(x, y)| grid.is_walkable(*x, *y)).collect();
                if walkable.len() >= 3 { Some((*dir, walkable)) } else { None }
            }).next().expect("出生点附近应存在可走直线方向");
            let caster = guard.accounts.get_mut("aoe_caster").unwrap()
                .characters.iter_mut().find(|c| c.index == caster_index).unwrap();
            caster.level = 40;
            caster.hp = 100;
            caster.mp = 50_000;
            caster.x = 288;
            caster.y = 616;
            caster.map = "0".into();
            caster.dead = false;
            let mate = guard.accounts.get_mut("aoe_mate").unwrap()
                .characters.iter_mut().find(|c| c.index == mate_index).unwrap();
            mate.level = 40;
            mate.hp = 100;
            mate.mp = 50_000;
            mate.x = 288;
            mate.y = 616;
            mate.map = "0".into();
            mate.dead = false;
            (neighbors, line_dir, line_cells)
        };

        // 1. FireBang(38)：目标点 3×3 命中相邻两怪，飘字/受击/血条与一次 MagicLeveled。
        let (fb_m1, fb_m2) = (991_001u32, 991_002u32);
        {
            let mut guard = state.lock().unwrap();
            guard.world.monsters.clear();
            guard.pending_magic.clear();
            aoe_spawn_monster(&mut guard, fb_m1, neighbors[0].0, neighbors[0].1, 500, false);
            aoe_spawn_monster(&mut guard, fb_m2, neighbors[1].0, neighbors[1].1, 500, false);
            let caster = guard.accounts.get_mut("aoe_caster").unwrap()
                .characters.iter_mut().find(|c| c.index == caster_index).unwrap();
            aoe_ensure_magic(caster, 38);
            caster.mp = 50_000;
        }
        caster.drain_pending();
        mate.drain_pending();
        caster.send(ClientMessage::Magic {
            object_id: 0, spell: 38, direction: 2, target_id: 0,
            x: 288, y: 616, spell_target_lock: false,
        });
        let cast_msg = caster.recv_where(|m| matches!(m, ServerMessage::Magic { spell: 38, .. }));
        assert!(matches!(cast_msg, ServerMessage::Magic { cast: true, spell: 38, .. }),
            "爆裂火焰应 Cast=true：{cast_msg:?}");
        let obj_msg = mate.recv_where(|m| matches!(m, ServerMessage::ObjectMagic { spell: 38, .. }));
        assert!(matches!(obj_msg, ServerMessage::ObjectMagic { cast: true, spell: 38, .. }),
            "同图队友应收到 S.ObjectMagic：{obj_msg:?}");
        let report = collect_aoe_hits(&mut caster, &[fb_m1, fb_m2], 38);
        assert_eq!(report.damage.len(), 2, "爆裂火焰应命中两怪：{:?}", report.damage);
        let fb_damage = report.damage[&fb_m1];
        assert!(fb_damage > 0 && report.damage[&fb_m2] == fb_damage,
            "两怪同 MAC/无暴击应受等额伤害：{:?}", report.damage);
        assert!(report.leveled, "命中应下发 S.MagicLeveled");
        assert_eq!((report.struck.len(), report.health.len()), (2, 2),
            "两怪都应广播 ObjectStruck 与 ObjectHealth");
        {
            let guard = state.lock().unwrap();
            for id in [fb_m1, fb_m2] {
                assert_eq!(guard.world.monsters.get(&id).unwrap().hp, 500 - fb_damage,
                    "怪物 {id} 扣血应等于飘字伤害");
            }
        }

        // 2. ThunderStorm(42)：5×5 内不死系全额、非不死系伤害 /10。
        let (ts_undead, ts_living) = (991_011u32, 991_012u32);
        {
            let mut guard = state.lock().unwrap();
            guard.world.monsters.clear();
            guard.pending_magic.clear();
            aoe_spawn_monster(&mut guard, ts_undead, neighbors[0].0, neighbors[0].1, 500, true);
            aoe_spawn_monster(&mut guard, ts_living, neighbors[1].0, neighbors[1].1, 500, false);
            let caster = guard.accounts.get_mut("aoe_caster").unwrap()
                .characters.iter_mut().find(|c| c.index == caster_index).unwrap();
            aoe_ensure_magic(caster, 42);
            caster.mp = 50_000;
        }
        caster.drain_pending();
        mate.drain_pending();
        caster.send(ClientMessage::Magic {
            object_id: 0, spell: 42, direction: 0, target_id: 0,
            x: 0, y: 0, spell_target_lock: false,
        });
        let cast_msg = caster.recv_where(|m| matches!(m, ServerMessage::Magic { spell: 42, .. }));
        assert!(matches!(cast_msg, ServerMessage::Magic { cast: true, spell: 42, .. }));
        let report = collect_aoe_hits(&mut caster, &[ts_undead, ts_living], 42);
        assert_eq!(report.damage.len(), 2, "地狱雷光应命中两怪：{:?}", report.damage);
        let undead_damage = report.damage[&ts_undead];
        let living_damage = report.damage[&ts_living];
        assert!(undead_damage >= 10, "测试前提：地狱雷光基础伤害应 ≥ 10：{undead_damage}");
        assert_eq!(living_damage, undead_damage / 10,
            "非不死系应受 value/10（整型截断）：不死={undead_damage} 非不死={living_damage}");
        assert!(living_damage > 0, "非不死系伤害/10 应大于 0");
        assert!(report.leveled, "地狱雷光命中应下发 S.MagicLeveled");
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.world.monsters.get(&ts_undead).unwrap().hp, 500 - undead_damage);
            assert_eq!(guard.world.monsters.get(&ts_living).unwrap().hp, 500 - living_damage);
        }

        // 3. Lightning(40)：沿方向直线推进 6 格，命中直线上的两怪。
        let (lg_m1, lg_m2) = (991_021u32, 991_022u32);
        {
            let mut guard = state.lock().unwrap();
            guard.world.monsters.clear();
            guard.pending_magic.clear();
            let (x1, y1) = line_cells[0];
            let (x2, y2) = line_cells[2];
            aoe_spawn_monster(&mut guard, lg_m1, x1, y1, 500, false);
            aoe_spawn_monster(&mut guard, lg_m2, x2, y2, 500, false);
            let caster = guard.accounts.get_mut("aoe_caster").unwrap()
                .characters.iter_mut().find(|c| c.index == caster_index).unwrap();
            aoe_ensure_magic(caster, 40);
            caster.mp = 50_000;
        }
        caster.drain_pending();
        mate.drain_pending();
        caster.send(ClientMessage::Magic {
            object_id: 0, spell: 40, direction: line_dir, target_id: 0,
            x: 0, y: 0, spell_target_lock: false,
        });
        let cast_msg = caster.recv_where(|m| matches!(m, ServerMessage::Magic { spell: 40, .. }));
        assert!(matches!(cast_msg, ServerMessage::Magic { cast: true, spell: 40, .. }));
        let report = collect_aoe_hits(&mut caster, &[lg_m1, lg_m2], 40);
        assert_eq!(report.damage.len(), 2, "疾光电影应命中直线上的两怪：{:?}", report.damage);
        let lg_damage = report.damage[&lg_m1];
        assert!(lg_damage > 0 && report.damage[&lg_m2] == lg_damage,
            "同值直线伤害应相等：{:?}", report.damage);
        assert!(report.leveled, "疾光电影命中应下发 S.MagicLeveled");
        {
            let guard = state.lock().unwrap();
            for id in [lg_m1, lg_m2] {
                assert_eq!(guard.world.monsters.get(&id).unwrap().hp, 500 - lg_damage);
            }
        }

        // 4. MassHealing(75)：3×3 内自身与同格队友累加 HealAmount 并收到回血 HealthChanged。
        let (mate_hp_before, caster_hp_before) = {
            let mut guard = state.lock().unwrap();
            guard.world.monsters.clear();
            guard.pending_magic.clear();
            let caster = guard.accounts.get_mut("aoe_caster").unwrap()
                .characters.iter_mut().find(|c| c.index == caster_index).unwrap();
            aoe_ensure_magic(caster, 75);
            caster.hp = 50;
            caster.heal_amount = 0;
            caster.heal_time_ms = 0;
            caster.mp = 50_000;
            caster.x = 288;
            caster.y = 616;
            caster.dead = false;
            let mate_hp = {
                let mate = guard.accounts.get_mut("aoe_mate").unwrap()
                    .characters.iter_mut().find(|c| c.index == mate_index).unwrap();
                mate.hp = 50;
                mate.heal_amount = 0;
                mate.heal_time_ms = 0;
                mate.x = 288;
                mate.y = 616;
                mate.map = "0".into();
                mate.dead = false;
                mate.hp
            };
            let caster_hp = {
                let caster = guard.accounts.get("aoe_caster").unwrap()
                    .characters.iter().find(|c| c.index == caster_index).unwrap();
                caster.hp
            };
            (mate_hp, caster_hp)
        };
        assert_eq!((caster_hp_before, mate_hp_before), (50, 50));
        caster.drain_pending();
        mate.drain_pending();
        caster.send(ClientMessage::Magic {
            object_id: 0, spell: 75, direction: 0, target_id: 0,
            x: 288, y: 616, spell_target_lock: false,
        });
        let cast_msg = caster.recv_where(|m| matches!(m, ServerMessage::Magic { spell: 75, .. }));
        assert!(matches!(cast_msg, ServerMessage::Magic { cast: true, spell: 75, .. }));
        let caster_heal = caster.recv_where(|m| matches!(m,
            ServerMessage::HealthChanged { hp, .. } if *hp > 50));
        let caster_hp_after = match caster_heal {
            ServerMessage::HealthChanged { hp, .. } => hp,
            other => panic!("期望施法者回血 HealthChanged，收到 {other:?}"),
        };
        let mate_heal = mate.recv_where(|m| matches!(m,
            ServerMessage::HealthChanged { hp, .. } if *hp > 50));
        let mate_hp_after = match mate_heal {
            ServerMessage::HealthChanged { hp, .. } => hp,
            other => panic!("期望队友回血 HealthChanged，收到 {other:?}"),
        };
        assert_eq!(caster_hp_after, mate_hp_after,
            "同职业同级同血量的自身与队友应回复等量生命");
        {
            let guard = state.lock().unwrap();
            let caster = guard.accounts.get("aoe_caster").unwrap()
                .characters.iter().find(|c| c.index == caster_index).unwrap();
            let mate = guard.accounts.get("aoe_mate").unwrap()
                .characters.iter().find(|c| c.index == mate_index).unwrap();
            assert_eq!((caster.hp, mate.hp), (caster_hp_after, mate_hp_after),
                "服务端血量应与 HealthChanged 一致");
            assert_eq!(mate.heal_amount, 0, "HealAmount 应已按 5+Level/10+HealAmount/10 结算");
        }

        runtime.stop();
        let _ = std::fs::remove_file(&accounts);
    }

}

#[cfg(test)]
mod character_name_validation_tests {
    use super::valid_name;

    #[test]
    fn character_names_reject_account_archive_delimiters() {
        assert!(valid_name("正常角色"));
        assert!(!valid_name("甲,乙丙"));
        assert!(!valid_name("甲;乙丙"));
        assert!(!valid_name("甲|乙丙"));
        assert!(!valid_name("甲\t乙丙"));
        assert!(!valid_name("甲\n乙丙"));
        assert!(!valid_name("甲 乙丙"));
    }
}
