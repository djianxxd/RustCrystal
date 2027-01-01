//! TCP 监听与登录/选人/进游戏/移动/聊天的最小服务端流程。
//! 包 ID 与字段顺序沿用 Crystal，旧客户端也能走完握手与登录。

use crate::lock_ext::LockExt;
use crate::state::{RuntimeState, SessionOutbox, Stage, SESSION_OUTBOX_CAPACITY};
use rustcrystal_common::data::{load_map_grid, MapGrid, MapInfoEntry};
use rustcrystal_common::protocol::{self, ClientMessage, ServerMessage};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub type SharedState = Arc<Mutex<RuntimeState>>;
pub type SharedLog = Arc<Mutex<Vec<String>>>;

fn dotnet_now_ticks() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH)
        .map(|d| 621_355_968_000_000_000i64
            + d.as_secs() as i64 * 10_000_000
            + d.subsec_nanos() as i64 / 100)
        .unwrap_or(0)
}

pub fn push_log(logs: &SharedLog, message: impl Into<String>) {
    let mut guard = logs.lock_recover();
    guard.push(message.into());
    let excess = guard.len().saturating_sub(2000);
    if excess > 0 {
        guard.drain(..excess);
    }
}

/// 控制台「全服公告」：向所有已进入游戏世界的会话发送原版 `ChatType.Announcement(4)`，
/// 并写入聊天日志（与 C# `SMain.GlobalMessageButton_Click` 一致，无人在线也会记日志）。
pub fn send_announcement(state: &SharedState, logs: &SharedLog, text: &str) -> usize {
    let text = text.trim();
    if text.is_empty() {
        return 0;
    }
    let data = match (ServerMessage::Chat {
        message: text.to_string(),
        chat_type: 4,
    }).try_encode() {
        Ok(data) => data,
        Err(e) => {
            push_log(logs, format!("[网络] 全服公告编码失败：{e}"));
            return 0;
        }
    };
    let sent = {
        let guard = state.lock_recover();
        let mut sent = 0;
        for session in guard.sessions.values() {
            if session.stage == Stage::Game && session.tx.send(data.clone()).is_ok() {
                sent += 1;
            }
        }
        sent
    };
    push_log(logs, format!("[聊天] [全服公告] {text}"));
    sent
}

pub struct Runtime {
    pub state: SharedState,
    pub logs: SharedLog,
    pub maps: Arc<Vec<MapInfoEntry>>,
    stop: Arc<AtomicBool>,
    listener: Option<TcpListener>,
    accept_thread: Option<JoinHandle<()>>,
    ai_thread: Option<JoinHandle<()>>,
    /// 最近一次世界 tick 耗时（毫秒），控制台状态栏「循环延迟」使用。
    pub last_tick_ms: Arc<AtomicU64>,
}

impl Runtime {
    pub fn new(state: SharedState, logs: SharedLog, maps: Vec<MapInfoEntry>) -> Self {
        {
        let mut guard = state.lock_recover();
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
            last_tick_ms: Arc::new(AtomicU64::new(0)),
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
        let ai_tick_ms = self.last_tick_ms.clone();
        ai_tick_ms.store(0, Ordering::Relaxed);
        self.ai_thread = Some(thread::spawn(move || {
            crate::world::ai_loop(ai_state, ai_logs, ai_stop, ai_tick_ms);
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
        {
        let mut guard = self.state.lock_recover();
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
    let data = match message.try_encode() {
        Ok(data) => data,
        Err(error) => {
            eprintln!("[网络] 会话 #{session_id} 消息编码失败，已丢弃：{error}");
            return;
        }
    };
    {
        let guard = state.lock_recover();
        if let Some(session) = guard.sessions.get(&session_id) {
            let _ = session.tx.send(data);
        }
    }
}

fn broadcast_game(state: &SharedState, messages: Vec<ServerMessage>, except: Option<u64>) {
    {
        let mut guard = state.lock_recover();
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
        let mut guard = state.lock_recover();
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
            npc_page: String::new(), npc_input_str: None,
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
            pot_health_amount: 0, pot_mana_amount: 0, pot_time_ms: 0,
            is_gm: false,
            gm_login: false,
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
        let guard = state.lock_recover();
        guard.sessions.get(&session_id).map(|s| s.object_id)
    };
    if let Some(object_id) = object_id {
        broadcast_game(&state, vec![ServerMessage::ObjectRemove { object_id }], Some(session_id));
    }
    let mut pet_removals = Vec::new();
    {
        let mut guard = state.lock_recover();
        let maps = guard.active_maps();
        for map in maps {
            guard.activate_world(&map);
            let pets: Vec<u32> = guard.world.monsters.iter()
                .filter(|(_, m)| m.is_pet && m.owner_session == Some(session_id))
                .map(|(id, _)| *id).collect();
            for id in pets {
                crate::world::remove_monster(&mut guard, id);
                pet_removals.push(ServerMessage::ObjectRemove { object_id: id });
            }
        }
        crate::trade::on_disconnect(&mut guard, session_id);
        crate::social::on_disconnect(&mut guard, session_id);
        if let Some((account, index)) = guard.sessions.get(&session_id)
            .filter(|s| s.stage == Stage::Game)
            .and_then(|s| s.account.clone().map(|a| (a, s.char_index)))
        {
            if let Some(character) = guard.accounts.get_mut(&account)
                .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == index))
            {
                character.last_access = dotnet_now_ticks();
            }
        }
        guard.npc_buyback.retain(|(_, sid), _| *sid != session_id);
        let closed_account = guard.sessions.get(&session_id).and_then(|s| s.account.clone());
        guard.sessions.remove(&session_id);
        if let Some(account) = closed_account {
            guard.save_account(&account);
        }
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
        let in_game = state
            .lock_recover()
            .sessions
            .get(&session_id)
            .map(|s| s.stage == Stage::Game)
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
                let mut guard = state.lock_recover();
                let stage_ok = guard.sessions.get(&session_id)
                    .map(|s| s.stage == Stage::Login).unwrap_or(false);
                if !stage_ok {
                    1
                } else if !guard.allow_registration {
                    // 与原版 Envir.NewAccount 一致：关闭账号注册时返回 Result=0。
                    0
                } else if !valid_account_id(&account) {
                    1
                } else if !valid_password(&password) {
                    2
                } else if guard.accounts.contains_key(&account) {
                    7
                } else {
                    let mut new_account = crate::state::Account::default();
                    crate::state::set_password(&mut new_account, &password);
                    guard.accounts.insert(account.clone(), new_account);
                    guard.save_account(&account);
                    8
                }
            };
            send(state, session_id, ServerMessage::NewAccount { result });
        }
        ClientMessage::ChangePassword { account, current_password, new_password } => {
            let (result, changed) = {
                let mut guard = state.lock_recover();
                let stage_ok = guard.sessions.get(&session_id)
                    .map(|s| s.stage == Stage::Login).unwrap_or(false);
                let mut changed = false;
                let result = if !stage_ok || !valid_account_id(&account) {
                    1
                } else if !valid_password(&current_password) {
                    2
                } else if !valid_password(&new_password) {
                    3
                } else if let Some(account_data) = guard.accounts.get_mut(&account) {
                    if !crate::state::verify_password(account_data, &current_password) {
                        5
                    } else {
                        crate::state::set_password(account_data, &new_password);
                        changed = true;
                        6
                    }
                } else {
                    4
                };
                (result, changed)
            };
            if changed {
                {
        let mut guard = state.lock_recover();
                    guard.save_account(&account);
                }
            }
            send(state, session_id, ServerMessage::ChangePassword { result });
        }
        ClientMessage::Login { account, password, nonce: sent_nonce } => {
            // 一个连接只能从 Login 阶段登录一次；进入选人/游戏后不得靠重发 Login
            // 把当前角色会话悄悄切回选人阶段。
            let stage_ok = {
                let guard = state.lock_recover();
                guard.sessions.get(&session_id).map(|s| s.stage == Stage::Login).unwrap_or(false)
            };
            if !stage_ok {
                send(state, session_id, ServerMessage::Login { result: 4 });
                return;
            }
            let nonce_ok = {
                let guard = state.lock_recover();
                guard.sessions.get(&session_id)
                    .map(|s| s.nonce == sent_nonce)
                    .unwrap_or(false)
            };
            if !nonce_ok {
                send(state, session_id, ServerMessage::Login { result: 4 });
                return;
            }
            if !valid_account_id(&account) {
                send(state, session_id, ServerMessage::Login { result: 1 });
                return;
            }
            if !valid_password(&password) {
                send(state, session_id, ServerMessage::Login { result: 2 });
                return;
            }
            // 单账号单会话：同账号已登录（选人或游戏阶段）时拒绝新登录，防止两个
            // Session 同时驱动同一个 Character、占用两个 object_id 并互相覆盖状态。
            // “是否已在线”的检查与 session.account/stage 的赋值必须在同一次加锁内完成，
            // 否则两个连接同时登录同一账号时可能都通过检查，随后争用同一角色。
            // 返回值：(characters, rejected, duplicate_login)
            let auth_key = format!("login:{}", account.to_ascii_lowercase());
            let (characters, rejected, duplicate_login) = {
                let mut guard = state.lock_recover();
                let account_in_use = guard.sessions.values().any(|s| {
                    s.id != session_id
                        && s.stage != Stage::Login
                        && s.account.as_deref() == Some(account.as_str())
                });
                if guard.auth_throttled(&auth_key) {
                    // 连续失败已达上限且仍在锁定窗口内：直接拒绝，不再尝试验证密码。
                    (Vec::new(), true, false)
                } else if account_in_use {
                    (Vec::new(), false, true)
                } else if !guard.accounts.contains_key(&account) {
                    if !guard.allow_new_account {
                        guard.record_auth_failure(&auth_key);
                        (Vec::new(), true, false)
                    } else {
                        push_log(logs, format!("[账号] 首次登录，自动创建 {account}"));
                        let mut new_account = crate::state::Account::default();
                        crate::state::set_password(&mut new_account, &password);
                        guard.accounts.insert(account.clone(), new_account);
                        if let Some(session) = guard.sessions.get_mut(&session_id) {
                            session.account = Some(account.clone());
                            session.stage = Stage::Select;
                        }
                        guard.clear_auth_failure(&auth_key);
                        (Vec::new(), false, false)
                    }
                } else {
                    let password_ok = guard.accounts.get(&account)
                        .map(|a| crate::state::verify_password(a, &password))
                        .unwrap_or(false);
                    if !password_ok {
                        guard.record_auth_failure(&auth_key);
                        (Vec::new(), true, false)
                    } else {
                        // 旧版 FNV 散列登录成功即原地升级为 Argon2id 并清零旧散列；
                        // 随后落到选人界面，增量持久化会写入升级后的账号。
                        let upgraded = if let Some(account_data) = guard.accounts.get_mut(&account) {
                            if account_data.password_hash_v2.is_none() {
                                crate::state::set_password(account_data, &password);
                                true
                            } else {
                                false
                            }
                        } else {
                            false
                        };
                        let (chars, admin) = {
                            let acc = guard.accounts.get(&account).unwrap();
                            (acc.characters.iter().map(|c| c.to_select_info()).collect(),
                             acc.admin_account)
                        };
                        if let Some(session) = guard.sessions.get_mut(&session_id) {
                            session.account = Some(account.clone());
                            session.stage = Stage::Select;
                            // C# `PlayerObject` 构造：Account.AdminAccount 为真时自动 IsGM = true。
                            session.is_gm = admin;
                        }
                        guard.clear_auth_failure(&auth_key);
                        if upgraded {
                            guard.save_account(&account);
                        }
                        (chars, false, false)
                    }
                }
            };
            if duplicate_login {
                push_log(logs, format!("[账号] 拒绝重复登录：{account} 已在其他连接在线"));
                send(state, session_id, ServerMessage::Login { result: 4 });
                return;
            }
            if rejected {
                send(state, session_id, ServerMessage::Login { result: 4 });
                return;
            }
            // 新账号角色列表为空也是正常结果，用 LoginSuccess 通知客户端进入选人界面。
            send(state, session_id, ServerMessage::LoginSuccess { characters });
        }
        ClientMessage::NewCharacter { name, gender, class_id } => {
            let (result, created) = {
                let mut guard = state.lock_recover();
                let account_name = guard.sessions.get(&session_id)
                    .filter(|s| s.stage == Stage::Select)
                    .and_then(|s| s.account.clone());
                let Some(account_name) = account_name else { return };
                if guard.sessions.get(&session_id).map(|s| s.stage) != Some(Stage::Select) {
                    (0, None)
                } else if !valid_character_name(&name) {
                    (1, None)
                } else if gender > 1 {
                    (2, None)
                } else if class_id > 4 {
                    (3, None)
                } else if guard.accounts.get(&account_name)
                    .map(|a| a.characters.len() >= 4).unwrap_or(true) {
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
                        vamp_amount: 0,
                        vamp_time_ms: 0,
                        action_time_ms: 0,
                        spell_time_ms: 0,
                        attack_time_ms: 0,
                        operate_time_ms: 0,
                        enter_seq: 0,
                         poisons: Vec::new(),
                         hidden: false,
                         fire_wall_cast_seq: 0,
                         active_blizzard: false,
                         rev_time_ms: 0,
                        reincarnation_host: None,
                        reincarnation_ready: false,
                        active_reincarnation: false,
                        reincarnation_target: None,
                        reincarnation_expire_time_ms: 0,
                        current_poison: 0,
                        last_access: 0,
                        pearl_count: 0,
                        flags: Vec::new(),
                        current_quests: Vec::new(),
                        completed_quests: Vec::new(),
                    };
                    let derived = guard.derived_stats(&character);
                    character.hp = derived.max_hp;
                    character.mp = derived.max_mp;
                    let info = character.to_select_info();
                    if let Some(account) = guard.accounts.get_mut(&account_name) {
                        account.characters.push(character);
                    }
                    guard.save_account(&account_name);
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
                let mut guard = state.lock_recover();
                let account_name = guard.sessions.get(&session_id)
                    .and_then(|s| s.account.clone());
                let deleted = match account_name.as_deref()
                    .and_then(|name| guard.accounts.get_mut(name))
                {
                    Some(account) if account.characters.iter().any(|c| c.index == index) => {
                        account.characters.retain(|c| c.index != index);
                        true
                    }
                    _ => false,
                };
                if deleted {
                    if let Some(name) = account_name.as_deref() {
                        guard.save_account(name);
                    }
                    10
                } else {
                    1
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
        ClientMessage::SpellToggle { spell, state: toggle } => {
            crate::magic::spell_toggle(state, session_id, spell, toggle);
        }
        ClientMessage::RangeAttack { direction, x, y, target_id, target_x, target_y } => {
            crate::world::player_range_attack(
                state, logs, session_id, direction, x, y, target_id, target_x, target_y,
            );
        }
        ClientMessage::CallNpc { object_id, key } => {
            crate::npc::call(state, logs, maps.clone(), session_id, object_id, &key);
        }
        ClientMessage::NpcConfirmInput { npc_id, page_name, value } => {
            crate::npc::confirm_input(state, logs, maps.clone(), session_id, npc_id, &page_name, &value);
        }
        ClientMessage::StoreItem { from, to } => {
            crate::npc::store_item(state, session_id, from, to);
        }
        ClientMessage::TakeBackItem { from, to } => {
            crate::npc::take_back_item(state, session_id, from, to);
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
            if crate::magic::player_blocked_cast(&state.lock_recover(), session_id) {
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
                let guard = state.lock_recover();
                guard.sessions.get(&session_id).map(|session| {
                    let account = session.account.clone().unwrap_or_default();
                    session.char_index
                        .and_then(|index| guard.accounts.get(&account)?
                            .characters.iter().find(|c| c.index == index)
                            .map(|c| c.name.clone()))
                        .unwrap_or_else(|| {
                            if account.is_empty() { format!("玩家{session_id}") } else { account }
                        })
                }).unwrap_or_else(|| format!("玩家{session_id}"))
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
        | ClientMessage::GuildWarReturn { .. }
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

fn valid_account_id(name: &str) -> bool {
    // 客户端按原版仅允许字母数字；服务端保留 '_' 兼容既有测试账号/旧档案。
    (3..=15).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn valid_password(password: &str) -> bool {
    (5..=15).contains(&password.len()) && password.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// 原版 `NewCharacterDialog.Reg = ^[A-Za-z0-9]|[\u4e00-\u9fa5]{3,15}$`，配合
/// TextBox.MaxLength=15：首字符为 ASCII 字母数字，或以 3~15 个汉字结尾。
fn valid_character_name(name: &str) -> bool {
    let count = name.chars().count();
    if count == 0 || count > 15 {
        return false;
    }
    let starts_ascii = name.chars().next().map(|c| c.is_ascii_alphanumeric()).unwrap_or(false);
    let chinese_suffix = name.chars().rev()
        .take_while(|c| ('\u{4e00}'..='\u{9fa5}').contains(c))
        .count();
    starts_ascii || (3..=15).contains(&chinese_suffix)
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
            | ClientMessage::ChangePassword { .. }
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
        let mut guard = state.lock_recover();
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
        let mut guard = state.lock_recover();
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
        let mut guard = state.lock_recover();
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
    // 原版 `ObjectPlayer.NameColour`：精简版实体包不带颜色字段，进游戏单独补发自己的名字颜色。
    let my_colour = {
        let guard = state.lock_recover();
        crate::pk::name_colour(&guard, &character)
    };
    send(state, session_id, ServerMessage::ColourChanged { name_colour: my_colour });
    // 原版进游戏下发珍珠余额（C# PlayerObject.cs:14028 UpdateIntelligentCreatureList）。
    send(state, session_id, ServerMessage::UpdateIntelligentCreatureList {
        pearl_count: character.pearl_count,
    });
    if character.dead {
        send(state, session_id, ServerMessage::Death {
            x, y, direction: character.direction,
        });
    }

    let (weapon, weapon_effect, armour, wing_effect) = {
        let guard = state.lock_recover();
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
        let mut guard = state.lock_recover();
        guard.activate_world(&map_name);
        // 通知同图玩家：新玩家进入视野（只发给 ±DataRange 内并在其可见集合登记）。
        crate::world::broadcast_events(&mut guard, vec![my_packet.clone()], Some(session_id));
    }
    // 下发角色背包/装备/技能。
    crate::items::send_loadout(state, session_id);
    {
        let mut guard = state.lock_recover();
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
        let guard = state.lock_recover();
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
        let mut guard = state.lock_recover();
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
        let mut guard = state.lock_recover();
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
            // C# `HumanObject.cs:7106`（MapChanged）：传送/换图后清除 ActiveBlizzard。
            character.active_blizzard = false;
        }
        if let Some(session) = guard.sessions.get_mut(&session_id) {
            session.npc_object_id = None;
            session.npc_page.clear();
            session.npc_input_str = None;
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
        let _ = (object_id, index);
        guard.save_account(&account);
    }
    push_log(logs, format!("[地图] 玩家切换到 {}（{target}）({x}, {y})", map.title));
    true
}

/// 已持有 state 锁时直接写入会话通道，避免重复加锁死锁。
pub(crate) fn send_now(guard: &mut RuntimeState, session_id: u64, message: ServerMessage) {
    let data = match message.try_encode() {
        Ok(data) => data,
        Err(error) => {
            eprintln!("[网络] 会话 #{session_id} 消息编码失败，已丢弃：{error}");
            return;
        }
    };
    if let Some(session) = guard.sessions.get(&session_id) {
        let _ = session.tx.send(data);
    }
}

fn turn(session_id: u64, direction: u8, state: &SharedState) {
    let info = {
        let mut guard = state.lock_recover();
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
        let mut guard = state.lock_recover();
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
        let guard = state.lock_recover();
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
            let mut guard = state.lock_recover();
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
        {
        let mut guard = state.lock_recover();
            if let Some(map) = guard.character_map(session_id) {
                guard.activate_world(&map);
            }
            crate::world::sync_player_visibility(&mut guard, session_id);
            crate::world::sync_mover_visibility(&mut guard, session_id);
        }
    }
}

#[cfg(test)]
#[path = "net_tests.rs"]
mod tests;

#[cfg(test)]
mod character_name_validation_tests {
    use super::{valid_account_id, valid_character_name, valid_password};

    #[test]
    fn character_names_reject_account_archive_delimiters() {
        assert!(valid_character_name("正常角色"));
        assert!(!valid_character_name("甲,乙丙"));
        assert!(!valid_character_name("甲;乙丙"));
        assert!(!valid_character_name("甲|乙丙"));
        assert!(!valid_character_name("甲\t乙丙"));
        assert!(!valid_character_name("甲\n乙丙"));
        assert!(!valid_character_name("甲 乙丙"));
        assert!(valid_account_id("Player_1".replace('_', "").as_str()));
        assert!(!valid_account_id("ab"));
        assert!(!valid_account_id("bad,name"));
        assert!(valid_password("123456"));
        assert!(!valid_password("1234"));
    }
}
