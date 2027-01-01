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
                | ServerMessage::ColourChanged { .. } | ServerMessage::ObjectColourChanged { .. }
                | ServerMessage::UpdateIntelligentCreatureList { .. }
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
            // 中立守卫不可被攻击，不能作为战斗测试目标；两段式延时结算走
            // `IsAttackTarget`（安全区互不可攻），所以还要避开安全区内的怪与落点。
            let map_name = guard.current_map.clone();
            for monster in guard.world.monsters.values().filter(|m| !rustcrystal_common::data::is_guard_ai(m.ai)) {
                if crate::pk::in_safe_zone(&guard, &map_name, monster.x, monster.y) { continue; }
                for (_dir, dx, dy) in around {
                    let (px, py) = (monster.x + dx, monster.y + dy);
                    if !grid.is_walkable(px, py) { continue; }
                    if crate::pk::in_safe_zone(&guard, &map_name, px, py) { continue; }
                    for (wdir, wdx, wdy) in around {
                        let (wx, wy) = (px + wdx, py + wdy);
                        if !grid.is_walkable(wx, wy) { continue; }
                        if crate::pk::in_safe_zone(&guard, &map_name, wx, wy) { continue; }
                        chosen = Some((px, py, direction_to(-dx, -dy), wdir, wx, wy));
                        break;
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
        // 近战普攻为两段式（C# `DelayedType.Damage` +300ms）：伤害由世界 tick 延时结算，
        // 推进两个 tick 让 +300ms 的 `WeaponDamage` 到期（tick 粒度 250ms）。
        crate::world::tick(&state);
        crate::world::tick(&state);
        let mut hit = false;
        // 两段式后伤害包排在世界 tick 的视野同步包之后，窗口需更大。
        for _ in 0..600 {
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
    fn console_online_view_guild_view_and_global_announcement() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let accounts = PathBuf::from("target").join(format!(
            "rustcrystal-console-view-{}.txt", std::process::id()
        ));
        let _ = std::fs::remove_file(&accounts);
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let state = Arc::new(Mutex::new(RuntimeState::new(&root, accounts.clone(), true)));
        {
            let mut guard = state.lock().unwrap();
            guard.start_map = "0".to_string();
            guard.start_pos = (288, 616);
            guard.maps_dir = root.join("Maps");
            guard.world = crate::state::GameWorld::default();
        }
        let maps: Vec<MapInfoEntry> = rustcrystal_common::data::parse_map_info(
            &root.join("Envir").join("MapInfo.txt")
        ).unwrap().into_iter().filter(|m| m.file == "0").collect();
        let mut runtime = Runtime::new(state.clone(), logs.clone(), maps);
        let addr = runtime.start("127.0.0.1", 0).unwrap();
        let port = addr.rsplit(':').next().unwrap().parse::<u16>().unwrap();

        let (mut peer, character_index) = login_and_enter(port, "viewuser", "视图角色", 0);
        let (players, guilds_before) = {
            let guard = state.lock().unwrap();
            (guard.online_player_views(), guard.guild_views())
        };
        assert_eq!(players.len(), 1, "进入游戏世界后在线玩家页应出现该角色");
        assert_eq!(players[0].index, character_index);
        assert_eq!(players[0].name, "视图角色");
        assert_eq!(players[0].class_id, 0);
        assert!(guilds_before.is_empty());

        {
            let mut guard = state.lock().unwrap();
            guard.guilds.push(crate::state::GuildRecord {
                name: "视图行会".to_string(),
                level: 2,
                gold: 5000,
                members: vec![
                    crate::state::GuildMemberRecord {
                        name: "视图角色".to_string(), rank: 0, ..Default::default()
                    },
                    crate::state::GuildMemberRecord {
                        name: "第二名成员".to_string(), rank: 1, ..Default::default()
                    },
                ],
                ..Default::default()
            });
        }
        let guilds = state.lock().unwrap().guild_views();
        assert_eq!(guilds.len(), 1);
        assert_eq!(guilds[0].name, "视图行会");
        assert_eq!(guilds[0].leader, "视图角色");
        assert_eq!(guilds[0].members, 2);
        assert_eq!(guilds[0].level, 2);
        assert_eq!(guilds[0].gold, 5000);

        let sent = send_announcement(&state, &logs, "全服公告测试");
        assert_eq!(sent, 1, "公告应只发送给已进入游戏世界的会话");
        match peer.recv_where(|m| matches!(m, ServerMessage::Chat { .. })) {
            ServerMessage::Chat { message, chat_type } => {
                assert_eq!(message, "全服公告测试");
                assert_eq!(chat_type, 4, "全服公告使用原版 ChatType.Announcement(4)");
            }
            other => panic!("期望 Chat，收到 {other:?}"),
        }
        assert!(logs.lock().unwrap().iter()
            .any(|line| line == "[聊天] [全服公告] 全服公告测试"));

        drop(peer);
        runtime.stop();
        let _ = std::fs::remove_file(&accounts);
    }

    #[test]
    fn registration_permission_switch_returns_result_zero() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let accounts = PathBuf::from("target").join(format!(
            "rustcrystal-console-register-{}.txt", std::process::id()
        ));
        let _ = std::fs::remove_file(&accounts);
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let state = Arc::new(Mutex::new(RuntimeState::new(&root, accounts.clone(), false)));
        state.lock().unwrap().allow_registration = false;
        let mut runtime = Runtime::new(state.clone(), logs, Vec::new());
        let addr = runtime.start("127.0.0.1", 0).unwrap();
        let port = addr.rsplit(':').next().unwrap().parse::<u16>().unwrap();

        let mut peer = Peer::connect(port);
        let _nonce = match peer.recv() {
            ServerMessage::Connected { nonce } => nonce,
            other => panic!("期望 Connected，收到 {other:?}"),
        };
        peer.send(ClientMessage::NewAccount {
            account: "blocked_register".into(),
            password: "123456".into(),
            birth_date: 0,
            user_name: "Blocked".into(),
            secret_question: String::new(),
            secret_answer: String::new(),
            email: String::new(),
        });
        assert!(matches!(peer.recv(), ServerMessage::NewAccount { result: 0 }));
        assert!(!state.lock().unwrap().accounts.contains_key("blocked_register"),
            "关闭账号注册后不应写入新账号");

        drop(peer);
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
            account: "late_register".into(), password: "123456".into(), birth_date: 0,
            user_name: "Late".into(), secret_question: String::new(),
            secret_answer: String::new(), email: String::new(),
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

        // 修改密码：仅在 Login 阶段；校验当前密码、保存新密码，旧密码随即失效。
        let mut third = Peer::connect(port);
        let third_nonce = match third.recv() {
            ServerMessage::Connected { nonce } => nonce,
            other => panic!("期望 Connected，收到 {other:?}"),
        };
        third.send(ClientMessage::NewAccount {
            account: "passuser".into(), password: "123456".into(), birth_date: 0,
            user_name: "PassUser".into(), secret_question: String::new(),
            secret_answer: String::new(), email: String::new(),
        });
        assert!(matches!(third.recv(), ServerMessage::NewAccount { result: 8 }));
        third.send(ClientMessage::ChangePassword {
            account: "passuser".into(), current_password: "badpass".into(),
            new_password: "654321".into(),
        });
        assert!(matches!(third.recv(), ServerMessage::ChangePassword { result: 5 }));
        third.send(ClientMessage::ChangePassword {
            account: "passuser".into(), current_password: "123456".into(),
            new_password: "654321".into(),
        });
        assert!(matches!(third.recv(), ServerMessage::ChangePassword { result: 6 }));
        third.send(ClientMessage::Login {
            account: "passuser".into(), password: "123456".into(), nonce: third_nonce.clone(),
        });
        assert!(matches!(third.recv(), ServerMessage::Login { result: 4 }));
        third.send(ClientMessage::Login {
            account: "passuser".into(), password: "654321".into(), nonce: third_nonce,
        });
        assert!(matches!(third.recv(), ServerMessage::LoginSuccess { .. }));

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
                | ServerMessage::ColourChanged { .. } | ServerMessage::ObjectColourChanged { .. }
                | ServerMessage::UpdateIntelligentCreatureList { .. }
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
                owner_session: None, owner_until_ms: 0, expire_time_ms: 0,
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
                | ServerMessage::ColourChanged { .. } | ServerMessage::ObjectColourChanged { .. }
                | ServerMessage::UpdateIntelligentCreatureList { .. }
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
                | ServerMessage::ObjectPoisoned { .. }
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
                | ServerMessage::DuraChanged { .. } | ServerMessage::DeleteItem { .. }
                | ServerMessage::ObjectPoisoned { .. } => {}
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
                owner_session: None, owner_until_ms: 0, expire_time_ms: 0,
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

        // 魔法盾(43，C# `HumanObject.cs:6252`) 走真实 Buff 系统：本人收 S.AddBuff（带伤害减免属性），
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
        let mut shield_expire = 0i64;
        for _ in 0..400 {
            match peer.recv() {
                ServerMessage::Magic { spell: 43, cast, .. } => {
                    assert!(cast, "魔法盾应施放成功");
                    shield_cast = true;
                }
                ServerMessage::AddBuff(b)
                    if b.buff_type == shield_buff_type && b.object_id == player_object_id =>
                {
                    // C# `HumanObject.cs:3640,6257`：时长 = `GetPower(GetAttackPower(MinMC, MaxMC) + 15)` 秒；
                    // 1 级道士 MC=0 → Round(15/4 * (1+1) + 0) = 8 秒；减伤 = (Level+2)*10% = 30%。
                    assert_eq!(b.expire_time, 8_000, "魔法盾时长应为 GetPower(MC+15) 秒");
                    shield_expire = b.expire_time;
                    assert_eq!(
                        b.stats,
                        vec![(rustcrystal_common::data::stat::DAMAGE_REDUCTION_PERCENT, 30)],
                        "魔法盾 Buff 应带 (Level+2)*10% 伤害减免",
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

        // 推进超过 Buff 剩余时长：到期后本人收 S.RemoveBuff，广播 S.ObjectEffect{MagicShieldDown}。
        {
            let mut guard = state.lock().unwrap();
            guard.time_ms += shield_expire as u64 + 1_000;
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

    #[test]
    fn npc_merchant_dialogue_buy_repair_sell_flow_uses_real_database() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let accounts = PathBuf::from("target").join("rustcrystal-test-shop-accounts.txt");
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
            account: "shopuser".into(), password: "123456".into(), nonce,
        });
        assert!(matches!(peer.recv(), ServerMessage::LoginSuccess { .. }));
        peer.send(ClientMessage::NewCharacter {
            name: "商店测试".into(), gender: 0, class_id: 0,
        });
        let index = match peer.recv() {
            ServerMessage::NewCharacterSuccess { info } => info.index,
            other => panic!("期望 NewCharacterSuccess，收到 {other:?}"),
        };
        peer.send(ClientMessage::StartGame { index });
        assert!(matches!(peer.recv(), ServerMessage::StartGame { result: 4, .. }));
        peer.discard_world_monsters();

        // 真实 GameData.db 中比奇省边界村的商人_史密斯（info_id=5）及其真实脚本。
        let npc_id = {
            let guard = state.lock().unwrap();
            guard.world.npcs.iter().find(|(_, npc)| npc.info_id == 5)
                .map(|(id, _)| *id).expect("起始地图应有商人_史密斯")
        };
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@main".into() });
        let lines = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NPC 对话，收到 {other:?}"),
        };
        assert!(lines.join("\n").contains("需要些什么"), "应返回真实 NPC 对话：{lines:?}");

        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@BuySell".into() });
        let lines = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NPC 对话，收到 {other:?}"),
        };
        assert!(lines.join("\n").contains("买卖"), "商店页正文：{lines:?}");
        let goods = match peer.recv_until(|m| matches!(m, ServerMessage::NpcGoods { .. })) {
            ServerMessage::NpcGoods { items, rate, panel_type, .. } => {
                assert_eq!(panel_type, rustcrystal_common::protocol::ids::panel_type::BUY);
                assert!((rate - 1.0).abs() < 1e-6);
                items
            }
            other => panic!("期望 NPCGoods，收到 {other:?}"),
        };
        peer.recv_until(|m| matches!(m, ServerMessage::NpcSell));
        let sword = goods.iter().find(|g| g.name == "木剑")
            .cloned().expect("商人_史密斯的 [Trade] 应包含木剑");
        assert_eq!(sword.count, 1);
        peer.send(ClientMessage::BuyItem {
            item_index: sword.unique_id, count: 1,
            panel_type: rustcrystal_common::protocol::ids::panel_type::BUY,
        });
        let bought = match peer.recv_until(|m| matches!(m, ServerMessage::GainedItem(it) if it.name == "木剑")) {
            ServerMessage::GainedItem(it) => it,
            other => panic!("期望购买得到木剑，收到 {other:?}"),
        };
        let sword_uid = bought.unique_id;
        {
            let mut guard = state.lock().unwrap();
            let character = guard.accounts.get_mut("shopuser").unwrap().characters.iter_mut()
                .find(|c| c.index == index).unwrap();
            assert_eq!(character.gold, 5000 - 50, "木剑单价 50 金币，应按真实数据库扣除");
            let slot = character.inventory.iter_mut().flatten()
                .find(|it| it.unique_id == sword_uid).expect("木剑应进入角色背包");
            slot.current_dura = slot.max_dura / 2;
        }
        // 修理：同一真实 NPC 的 @Repair 页 + 半持久木剑。
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@Repair".into() });
        peer.recv_until(|m| matches!(m, ServerMessage::NpcRepair { .. }));
        peer.send(ClientMessage::RepairItem { unique_id: sword_uid });
        let (new_max, new_cur) = match peer.recv_until(|m| matches!(m, ServerMessage::ItemRepaired { .. })) {
            ServerMessage::ItemRepaired { unique_id, max_dura, current_dura } => {
                assert_eq!(unique_id, sword_uid);
                (max_dura, current_dura)
            }
            other => panic!("期望 ItemRepaired，收到 {other:?}"),
        };
        // C# RepairPrice：基础修理费 floor(4000*(25/4000)+25) - floor(12.5+6.25+25)=7；
        // 普通修理后最大持久下降 (4000-2000)/30=66。
        assert_eq!((new_max, new_cur), (3934, 3934));
        {
            let guard = state.lock().unwrap();
            let character = guard.accounts.get("shopuser").unwrap().characters.iter()
                .find(|c| c.index == index).unwrap();
            assert_eq!(character.gold, 5000 - 50 - 7, "修理费应等于原版 RepairPrice×Rate");
        }
        // 回到买卖页并出售刚买到的木剑：真实 [Types] 包含武器类型 1，返回成功。
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@BuySell".into() });
        peer.recv_until(|m| matches!(m, ServerMessage::NpcSell));
        peer.send(ClientMessage::SellItem { unique_id: sword_uid, count: 1 });
        let sold = peer.recv_until(|m| matches!(m, ServerMessage::SellItem { .. }));
        assert!(matches!(sold, ServerMessage::SellItem { unique_id, count: 1, success: true }
            if unique_id == sword_uid));
        {
            let guard = state.lock().unwrap();
            let character = guard.accounts.get("shopuser").unwrap().characters.iter()
                .find(|c| c.index == index).unwrap();
            assert!(character.inventory.iter().flatten().all(|it| it.unique_id != sword_uid));
            assert!(character.gold > 5000 - 50 - 7, "出售应返还金币");
        }
        // 买回页：真实脚本 @BuyBack 应下发刚卖出的物品（保留修理后的耐久），并可按原 UniqueID 买回。
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@BuyBack".into() });
        peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. }));
        let buyback = match peer.recv_until(|m| matches!(m, ServerMessage::NpcGoods { .. })) {
            ServerMessage::NpcGoods { items, panel_type, .. } => {
                assert_eq!(panel_type, rustcrystal_common::protocol::ids::panel_type::BUY);
                items
            }
            other => panic!("期望买回列表，收到 {other:?}"),
        };
        let back = buyback.iter().find(|it| it.unique_id == sword_uid)
            .cloned().expect("买回列表应包含刚出售的木剑");
        assert_eq!((back.current_dura, back.max_dura), (3934, 3934));
        peer.send(ClientMessage::BuyItem {
            item_index: sword_uid, count: 1,
            panel_type: rustcrystal_common::protocol::ids::panel_type::BUY,
        });
        let rebought = match peer.recv_until(|m| matches!(m, ServerMessage::GainedItem(it) if it.unique_id == sword_uid)) {
            ServerMessage::GainedItem(it) => it,
            other => panic!("期望买回木剑，收到 {other:?}"),
        };
        assert_eq!((rebought.current_dura, rebought.max_dura), (3934, 3934));
        peer.recv_until(|m| matches!(m, ServerMessage::NpcGoods { .. }));

        runtime.stop();
        let _ = std::fs::remove_file(&accounts);
    }

    #[test]
    fn npc_request_input_and_confirm_input_use_real_npc_and_script() {
        use rustcrystal_common::scripts::{self, NpcPage, NpcSegment, ScriptAction};

        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let accounts = PathBuf::from("target").join("rustcrystal-test-npc-input-accounts.txt");
        let _ = std::fs::remove_file(&accounts);
        let state = Arc::new(Mutex::new(RuntimeState::new(&root, accounts.clone(), true)));
        {
            let mut guard = state.lock().unwrap();
            guard.start_map = "0".to_string();
            guard.start_pos = (288, 616);
            guard.maps_dir = root.join("Maps");
            // 在真实 GameData.db 的 NPC info_id=5（商人_史密斯）脚本上追加 [@@ask_name] 输入页。
            let script_name = guard.entities.npcs.get(&5).unwrap().script.clone();
            let mut script = scripts::lookup(&guard.entities.scripts, &script_name)
                .cloned().expect("真实 NPC 脚本应加载");
            let key = scripts::normalize_key("[@@ask_name]");
            script.pages.insert(key.clone(), NpcPage {
                key: key.clone(),
                segments: vec![NpcSegment {
                    say: vec!["你输入的是：%INPUTSTR".into()],
                    acts: vec![
                        ScriptAction::LocalMessage("记录：%INPUTSTR".into()),
                        ScriptAction::Raw("TAKEGOLD %INPUTSTR".into()),
                    ],
                    ..Default::default()
                }],
            });
            let entities = std::sync::Arc::make_mut(&mut guard.entities);
            entities.scripts.insert("test_npc_input".into(), script);
            entities.npcs.get_mut(&5).unwrap().script = "test_npc_input.txt".into();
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
            account: "inputuser".into(), password: "123456".into(), nonce,
        });
        assert!(matches!(peer.recv(), ServerMessage::LoginSuccess { .. }));
        peer.send(ClientMessage::NewCharacter {
            name: "输入测试".into(), gender: 0, class_id: 0,
        });
        let index = match peer.recv() {
            ServerMessage::NewCharacterSuccess { info } => info.index,
            other => panic!("期望 NewCharacterSuccess，收到 {other:?}"),
        };
        peer.send(ClientMessage::StartGame { index });
        assert!(matches!(peer.recv(), ServerMessage::StartGame { result: 4, .. }));
        peer.discard_world_monsters();

        let npc_id = {
            let guard = state.lock().unwrap();
            guard.world.npcs.iter().find(|(_, npc)| npc.info_id == 5)
                .map(|(id, _)| *id).expect("起始地图应有商人_史密斯")
        };
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "[@@ask_name]".into() });
        let requested = match peer.recv_until(|m| matches!(m,
            ServerMessage::NpcRequestInput { .. } | ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcRequestInput { npc_id: id, page_name } => {
                assert_eq!(id, npc_id);
                assert_eq!(page_name, "[@@ASK_NAME]");
                page_name
            }
            other => panic!("期望 NpcRequestInput，收到 {other:?}"),
        };

        // 伪造错误 NPCID / 页面名的确认包必须被忽略：紧接着请求输入仍应先回到 NpcRequestInput。
        peer.send(ClientMessage::NpcConfirmInput {
            npc_id: npc_id + 999, page_name: requested.clone(), value: "999".into(),
        });
        peer.send(ClientMessage::NpcConfirmInput {
            npc_id, page_name: "[@@WRONG]".into(), value: "999".into(),
        });
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "[@@ask_name]".into() });
        assert!(matches!(
            peer.recv_until(|m| matches!(m,
                ServerMessage::NpcRequestInput { .. } | ServerMessage::NpcResponse { .. })),
            ServerMessage::NpcRequestInput { .. }),
            "非法 NPCConfirmInput 不应触发页面执行");

        peer.send(ClientMessage::NpcConfirmInput {
            npc_id, page_name: requested.clone(), value: "17".into(),
        });
        let lines = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望输入页执行后的 NpcResponse，收到 {other:?}"),
        };
        let joined = lines.join("\n");
        assert!(joined.contains("你输入的是：17"), "%INPUTSTR 应替换到 SAY 文本：{joined:?}");
        assert!(joined.contains("记录：17"), "%INPUTSTR 应替换到 LOCALMESSAGE：{joined:?}");
        {
            let guard = state.lock().unwrap();
            let character = guard.accounts.get("inputuser").unwrap().characters.iter()
                .find(|c| c.index == index).unwrap();
            assert_eq!(character.gold, 5000 - 17, "TAKEGOLD %INPUTSTR 应扣 17 金币");
        }

        // C# NPCScript.Call:1303：执行完毕移除 NPCInputStr，再次进入仍要请求输入。
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "[@@ask_name]".into() });
        assert!(matches!(
            peer.recv_until(|m| matches!(m,
                ServerMessage::NpcRequestInput { .. } | ServerMessage::NpcResponse { .. })),
            ServerMessage::NpcRequestInput { .. }),
            "输入页执行后应清除 NPCInputStr");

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
                | ServerMessage::ColourChanged { .. } | ServerMessage::ObjectColourChanged { .. }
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
                | ServerMessage::SetConcentration { .. } | ServerMessage::SetElemental { .. }
                | ServerMessage::UpdateIntelligentCreatureList { .. } => {}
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
            // Envir.Time 由 world tick 每 250ms 推进：测试起手可能早于首个 tick（time_ms==0），
            // 会让 `now > brown_until_ms(0)` 的棕名判定落空，这里把逻辑时钟推进到非零值。
            guard.time_ms = guard.time_ms.max(1_000);
            // 清掉附近游荡的怪物：乙被设为 1 HP，若在步骤 1 等待期间被怪物打死，
            // 乙收到的 Death 就不是甲方造成的（看门犬式偶发超时）。
            guard.world.monsters.clear();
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
        // 玩家普攻带 C# ACAgility 闪避（`Random.Next(Agility + 1) > Accuracy`）：
        // 单次 Attack 可能 Miss，循环重试直到目标 dead，避免测试随机失败。
        let attack_until_dead = |state: &Arc<Mutex<RuntimeState>>, attacker_sid: u64,
                                 attacker: &mut Peer, victim_account: &str,
                                 victim_index: i32, direction: u8| {
            for _ in 0..200 {
                {
                    let mut guard = state.lock().unwrap();
                    if let Some(session) = guard.sessions.get_mut(&attacker_sid) {
                        session.next_attack_at = None;
                    }
                }
                attacker.send(ClientMessage::Attack { direction, spell: 0 });
                for _ in 0..100 {
                    std::thread::sleep(Duration::from_millis(5));
                    let dead = {
                        let guard = state.lock().unwrap();
                        guard.accounts.get(victim_account)
                            .and_then(|a| a.characters.iter().find(|c| c.index == victim_index))
                            .map(|c| c.dead).unwrap_or(false)
                    };
                    if dead { return; }
                }
            }
            panic!("多次攻击后仍未击杀目标（可能一直被敏捷闪避）");
        };
        // 3. 首次击杀：乙收到 S.Death，甲获得棕名（C# GetNameColour 中棕名优先于 100 PK 黄名）。
        attack_until_dead(&state, a_sid, &mut a, "pk_b", b_index, 2);
        assert!(matches!(b.recv_where(|m| matches!(m, ServerMessage::Death { .. })),
                         ServerMessage::Death { x: 289, y: 616, .. }));
        // 进游戏时服务端会先补发自己的初始颜色（白），这里按 SADDLE_BROWN 精确匹配。
        let colour = a.recv_where(|m| matches!(m,
            ServerMessage::ColourChanged { name_colour } if *name_colour == crate::pk::name_colour::SADDLE_BROWN));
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
        attack_until_dead(&state, a_sid, &mut a, "pk_b", b_index, 2);
        assert!(matches!(b.recv_where(|m| matches!(m, ServerMessage::Death { .. })),
                         ServerMessage::Death { .. }));
        let red = a.recv_where(|m| matches!(m, ServerMessage::ColourChanged { name_colour: crate::pk::name_colour::RED }));
        assert!(matches!(red, ServerMessage::ColourChanged { name_colour: crate::pk::name_colour::RED }));
        {
            let guard = state.lock().unwrap();
            let ca = guard.accounts.get("pk_a").unwrap().characters.iter().find(|c| c.index == a_index).unwrap();
            assert_eq!(ca.pk_points, 200, "两次击杀后应为红名");
        }
        // 乙在上一步再次被击杀，反杀前必须先回城复活（Dead 状态服务端不允许攻击）。
        b.send(ClientMessage::TownRevive);
        assert!(matches!(b.recv_where(|m| matches!(m, ServerMessage::Revived)),
                         ServerMessage::Revived));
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
            // 乙在第 2 步被清空装备（初始匕首一并丢失）；1 级法师基础 DC 为 0，
            // 必须补回一把武器，否则乙对甲永远打不出伤害。
            let dagger = guard.make_item(222, 1);
            let cb = guard.accounts.get_mut("pk_b").unwrap()
                .characters.iter_mut().find(|c| c.index == b_index).unwrap();
            cb.x = 289;
            cb.y = 616;
            cb.equipment = vec![None; 14];
            cb.equipment[0] = dagger;
        }
        attack_until_dead(&state, b_sid, &mut b, "pk_a", a_index, 6);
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
                forced_target_session: None,
                alive_until_ms: 0,
                exp_owner_session: None,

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
            forced_target_session: None,
            alive_until_ms: 0,
            exp_owner_session: None,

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

    #[test]
    fn npc_advanced_goods_pearl_used_and_goods_on_use_real_database() {
        use rustcrystal_common::scripts::{self, NpcPage, NpcSegment};

        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let accounts = PathBuf::from("target").join("rustcrystal-test-advanced-goods-accounts.txt");
        let _ = std::fs::remove_file(&accounts);
        let state = Arc::new(Mutex::new(RuntimeState::new(&root, accounts.clone(), true)));
        {
            let mut guard = state.lock().unwrap();
            guard.start_map = "0".to_string();
            guard.start_pos = (288, 616);
            guard.maps_dir = root.join("Maps");
            // 在真实 GameData.db 的 NPC info_id=5（商人_史密斯）脚本上追加 @PearlBuy/@BuyUsed 页，
            // 商品表仍来自真实脚本 [Trade]。
            let script_name = guard.entities.npcs.get(&5).unwrap().script.clone();
            let mut script = scripts::lookup(&guard.entities.scripts, &script_name)
                .cloned().expect("真实 NPC 脚本应加载");
            for key in ["@PEARLBUY", "@BUYUSED"] {
                let normalized = scripts::normalize_key(key);
                script.pages.insert(normalized.clone(), NpcPage {
                    key: normalized,
                    segments: vec![NpcSegment {
                        say: vec!["特殊商品".into()],
                        ..Default::default()
                    }],
                });
            }
            Arc::make_mut(&mut guard.entities).scripts.insert(script_name, script);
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
            account: "advancedgoods".into(), password: "123456".into(), nonce,
        });
        assert!(matches!(peer.recv(), ServerMessage::LoginSuccess { .. }));
        peer.send(ClientMessage::NewCharacter {
            name: "商品测试".into(), gender: 0, class_id: 0,
        });
        let index = match peer.recv() {
            ServerMessage::NewCharacterSuccess { info } => info.index,
            other => panic!("期望 NewCharacterSuccess，收到 {other:?}"),
        };
        peer.send(ClientMessage::StartGame { index });
        assert!(matches!(peer.recv(), ServerMessage::StartGame { result: 4, .. }));
        peer.discard_world_monsters();

        let npc_id = {
            let guard = state.lock().unwrap();
            guard.world.npcs.iter().find(|(_, npc)| npc.info_id == 5)
                .map(|(id, _)| *id).expect("起始地图应有商人_史密斯")
        };
        // 原版进游戏下发珍珠余额（S.UpdateIntelligentCreatureList）。
        assert!(matches!(
            peer.recv_until(|m| matches!(m, ServerMessage::UpdateIntelligentCreatureList { .. })),
            ServerMessage::UpdateIntelligentCreatureList { pearl_count: 0 }
        ));

        // 1) @PEARLBUY：必须下发 S.NPCPearlGoods(243)，购买只扣珍珠不扣金币、不发 LoseGold。
        {
            let mut guard = state.lock().unwrap();
            let character = guard.accounts.get_mut("advancedgoods").unwrap().characters.iter_mut()
                .find(|c| c.index == index).unwrap();
            character.pearl_count = 1000;
            character.gold = 5000;
        }
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@PearlBuy".into() });
        peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. }));
        let pearl_goods = match peer.recv_until(|m| matches!(m,
            ServerMessage::NpcPearlGoods { .. } | ServerMessage::NpcGoods { .. })) {
            ServerMessage::NpcPearlGoods { items, rate, panel_type } => {
                assert!((rate - 1.0).abs() < 1e-6);
                assert_eq!(panel_type, rustcrystal_common::protocol::ids::panel_type::BUY);
                items
            }
            other => panic!("@PEARLBUY 应下发 NPCPearlGoods，收到 {other:?}"),
        };
        let sword = pearl_goods.iter().find(|g| g.name == "木剑")
            .cloned().expect("珍珠商品列表应包含木剑");
        peer.send(ClientMessage::BuyItem {
            item_index: sword.unique_id, count: 1,
            panel_type: rustcrystal_common::protocol::ids::panel_type::BUY,
        });
        let mut saw_gained = false;
        let mut saw_pearl_update = false;
        for _ in 0..40 {
            match peer.recv() {
                ServerMessage::GainedItem(it) if it.name == "木剑" => saw_gained = true,
                ServerMessage::UpdateIntelligentCreatureList { pearl_count } => {
                    assert_eq!(pearl_count, 950, "木剑单价 50，应扣 50 珍珠");
                    saw_pearl_update = true;
                }
                ServerMessage::LoseGold { .. } => panic!("珍珠商店不应下发 LoseGold"),
                _ => {}
            }
            if saw_gained && saw_pearl_update { break; }
        }
        assert!(saw_gained && saw_pearl_update, "应收到珍珠余额更新与购买物品");
        {
            let guard = state.lock().unwrap();
            let character = guard.accounts.get("advancedgoods").unwrap().characters.iter()
                .find(|c| c.index == index).unwrap();
            assert_eq!(character.pearl_count, 950);
            assert_eq!(character.gold, 5000, "珍珠购买不得扣金币");
        }

        // 2) 出售 → 到期 ProcessGoods → 二手商品 @BUYUSED（BuySub）→ 购买后整条移除并刷新列表。
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@BuySell".into() });
        peer.recv_until(|m| matches!(m, ServerMessage::NpcSell));
        let sword_uid = {
            let guard = state.lock().unwrap();
            guard.accounts.get("advancedgoods").unwrap().characters.iter()
                .find(|c| c.index == index).unwrap().inventory.iter().flatten()
                .find(|it| it.item_index == sword.item_index)
                .map(|it| it.unique_id).expect("木剑应在背包内")
        };
        peer.send(ClientMessage::SellItem { unique_id: sword_uid, count: 1 });
        assert!(matches!(peer.recv_until(|m| matches!(m, ServerMessage::SellItem { .. })),
            ServerMessage::SellItem { success: true, .. }));
        {
            let mut guard = state.lock().unwrap();
            assert!(guard.npc_buyback.values().any(|l| l.len() == 1), "出售应进入买回列表");
            guard.time_ms += 61 * 60_000;
            guard.next_goods_process_ms = 0;
            crate::npc::process_goods_timers(&mut guard);
            assert!(guard.npc_buyback.is_empty(), "到期买回应转入二手商品");
            assert_eq!(guard.npc_used_goods.get(&npc_id).map(|l| l.len()), Some(1));
        }
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@BuyUsed".into() });
        peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. }));
        let used = match peer.recv_until(|m| matches!(m, ServerMessage::NpcGoods { .. })) {
            ServerMessage::NpcGoods { items, panel_type, hide_added_stats, .. } => {
                assert_eq!(panel_type, rustcrystal_common::protocol::ids::panel_type::BUY_SUB);
                assert!(hide_added_stats, "GoodsHideAddedStats 默认 true");
                items
            }
            other => panic!("@BUYUSED 应下发 BuySub 商品列表，收到 {other:?}"),
        };
        assert_eq!(used.len(), 1);
        assert_eq!(used[0].unique_id, sword_uid);
        peer.send(ClientMessage::BuyItem {
            item_index: sword_uid, count: 1,
            panel_type: rustcrystal_common::protocol::ids::panel_type::BUY_SUB,
        });
        peer.recv_until(|m| matches!(m, ServerMessage::GainedItem(it) if it.unique_id == sword_uid));
        let refreshed = match peer.recv_until(|m| matches!(m, ServerMessage::NpcGoods { .. })) {
            ServerMessage::NpcGoods { items, panel_type, .. } => {
                assert_eq!(panel_type, rustcrystal_common::protocol::ids::panel_type::BUY_SUB);
                items
            }
            other => panic!("购买二手商品后应刷新 BuySub 列表，收到 {other:?}"),
        };
        assert!(refreshed.iter().all(|it| it.unique_id != sword_uid),
            "二手商品购买后应移除整条记录，但保留原版普通商店 Goods");
        assert!(!refreshed.is_empty(), "原版购买二手商品后刷新的是 Goods + 剩余 UsedGoods");
        {
            let guard = state.lock().unwrap();
            assert!(guard.npc_used_goods.get(&npc_id).map(|l| l.is_empty()).unwrap_or(true));
        }

        // 3) Settings.GoodsOn=false 时不再记录买回、不补货。
        {
            let mut guard = state.lock().unwrap();
            guard.goods_config.on = false;
        }
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@BuySell".into() });
        peer.recv_until(|m| matches!(m, ServerMessage::NpcSell));
        peer.send(ClientMessage::SellItem { unique_id: sword_uid, count: 1 });
        assert!(matches!(peer.recv_until(|m| matches!(m, ServerMessage::SellItem { .. })),
            ServerMessage::SellItem { success: true, .. }));
        {
            let guard = state.lock().unwrap();
            assert!(guard.npc_buyback.is_empty(), "GoodsOn=false 时出售不进入买回列表");
        }

        runtime.stop();
        let _ = std::fs::remove_file(&accounts);
    }

    #[test]
    fn npc_storage_page_and_store_take_back_use_real_database() {
        use rustcrystal_common::scripts::{self, NpcPage, NpcSegment};

        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let accounts = PathBuf::from("target").join("rustcrystal-test-storage-accounts.txt");
        let _ = std::fs::remove_file(&accounts);
        let state = Arc::new(Mutex::new(RuntimeState::new(&root, accounts.clone(), true)));
        {
            let mut guard = state.lock().unwrap();
            guard.start_map = "0".to_string();
            guard.start_pos = (288, 616);
            guard.maps_dir = root.join("Maps");
            // 在真实 GameData.db 的 NPC info_id=5（商人_史密斯）脚本上注入 @Storage 页。
            let script_name = guard.entities.npcs.get(&5).unwrap().script.clone();
            let mut script = scripts::lookup(&guard.entities.scripts, &script_name)
                .cloned().expect("真实 NPC 脚本应加载");
            let key = scripts::normalize_key("@STORAGE");
            script.pages.insert(key.clone(), NpcPage {
                key,
                segments: vec![NpcSegment {
                    say: vec!["这里可以存放物品".into()],
                    ..Default::default()
                }],
            });
            Arc::make_mut(&mut guard.entities).scripts.insert(script_name, script);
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
            account: "storageuser".into(), password: "123456".into(), nonce,
        });
        assert!(matches!(peer.recv(), ServerMessage::LoginSuccess { .. }));
        peer.send(ClientMessage::NewCharacter {
            name: "仓库测试".into(), gender: 0, class_id: 0,
        });
        let index = match peer.recv() {
            ServerMessage::NewCharacterSuccess { info } => info.index,
            other => panic!("期望 NewCharacterSuccess，收到 {other:?}"),
        };
        peer.send(ClientMessage::StartGame { index });
        assert!(matches!(peer.recv(), ServerMessage::StartGame { result: 4, .. }));
        peer.discard_world_monsters();
        assert!(matches!(
            peer.recv_until(|m| matches!(m, ServerMessage::UpdateIntelligentCreatureList { .. })),
            ServerMessage::UpdateIntelligentCreatureList { .. }
        ));

        let npc_id = {
            let guard = state.lock().unwrap();
            guard.world.npcs.iter().find(|(_, npc)| npc.info_id == 5)
                .map(|(id, _)| *id).expect("起始地图应有商人_史密斯")
        };

        // 1) @STORAGE 下发 S.UserStorage(130) + S.NPCStorage(110)，仓储默认 80 格。
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@Storage".into() });
        peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. }));
        let storage_items = match peer.recv_until(|m| matches!(m, ServerMessage::UserStorage { .. })) {
            ServerMessage::UserStorage { items } => {
                assert_eq!(items.len(), 80, "原版账号仓储基础格数为 80");
                items
            }
            other => panic!("@STORAGE 应下发 UserStorage，收到 {other:?}"),
        };
        assert!(storage_items.iter().all(|it| it.is_none()));
        assert!(matches!(
            peer.recv_until(|m| matches!(m, ServerMessage::NpcStorage)),
            ServerMessage::NpcStorage
        ));

        // 用真实 GameData.db 的木剑放进背包第 6 格，保持背包空槽下标不动。
        let sword_index = {
            let mut guard = state.lock().unwrap();
            let (sword_index, max_dura) = guard.entities.items.values()
                .find(|info| info.name == "木剑")
                .map(|info| (info.id, info.durability))
                .expect("真实物品表应有木剑");
            let character = guard.accounts.get_mut("storageuser").unwrap()
                .characters.iter_mut().find(|c| c.index == index).unwrap();
            assert!(character.inventory[6].is_none());
            character.inventory[6] = Some(crate::state::CharacterItem {
                unique_id: 777, item_index: sword_index,
                current_dura: max_dura, max_dura,
                ..Default::default()
            });
            sword_index
        };

        // 2) 存入：背包 6 -> 仓储 3，回包成功且背包空格不被压缩。
        peer.send(ClientMessage::StoreItem { from: 6, to: 3 });
        assert!(matches!(peer.recv_until(|m| matches!(m, ServerMessage::StoreItem { .. })),
            ServerMessage::StoreItem { from: 6, to: 3, success: true }));
        {
            let guard = state.lock().unwrap();
            let account = guard.accounts.get("storageuser").unwrap();
            let character = account.characters.iter().find(|c| c.index == index).unwrap();
            assert!(character.inventory[6].is_none(), "存入后原背包格应清空而非压缩");
            assert_eq!(account.storage.len(), 80);
            assert_eq!(account.storage[3].as_ref().map(|it| it.unique_id), Some(777));
            assert_eq!(account.storage[3].as_ref().map(|it| it.item_index), Some(sword_index));
        }

        // 3) 非法仓储格（未扩展时 index 80）应被拒绝，物品不动。
        peer.send(ClientMessage::StoreItem { from: 6, to: 80 });
        assert!(matches!(peer.recv_until(|m| matches!(m, ServerMessage::StoreItem { .. })),
            ServerMessage::StoreItem { from: 6, to: 80, success: false }));

        // 4) 离开 @STORAGE 页后不得存取。
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@MAIN".into() });
        peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. }));
        peer.send(ClientMessage::TakeBackItem { from: 3, to: 6 });
        assert!(matches!(peer.recv_until(|m| matches!(m, ServerMessage::TakeBackItem { .. })),
            ServerMessage::TakeBackItem { from: 3, to: 6, success: false }));

        // 5) 重新打开 @STORAGE 后取回：仓储 3 -> 背包 6。
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@Storage".into() });
        peer.recv_until(|m| matches!(m, ServerMessage::NpcStorage));
        peer.send(ClientMessage::TakeBackItem { from: 3, to: 6 });
        assert!(matches!(peer.recv_until(|m| matches!(m, ServerMessage::TakeBackItem { .. })),
            ServerMessage::TakeBackItem { from: 3, to: 6, success: true }));
        {
            let guard = state.lock().unwrap();
            let account = guard.accounts.get("storageuser").unwrap();
            let character = account.characters.iter().find(|c| c.index == index).unwrap();
            assert!(account.storage[3].is_none());
            assert_eq!(character.inventory[6].as_ref().map(|it| it.unique_id), Some(777));
        }

        // 6) 再次存入并重启：仓储内容应随账号存档持久化。
        peer.send(ClientMessage::StoreItem { from: 6, to: 12 });
        assert!(matches!(peer.recv_until(|m| matches!(m, ServerMessage::StoreItem { .. })),
            ServerMessage::StoreItem { from: 6, to: 12, success: true }));
        runtime.stop();
        let reloaded = RuntimeState::new(&root, accounts.clone(), true);
        assert_eq!(reloaded.accounts.get("storageuser").unwrap()
            .storage[12].as_ref().map(|it| it.unique_id), Some(777));
        let _ = std::fs::remove_file(&accounts);
    }

    #[test]
    fn npc_flag_check_and_set_use_real_script_and_persist() {
        use rustcrystal_common::scripts;

        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let accounts = PathBuf::from("target").join("rustcrystal-test-flags-accounts.txt");
        let _ = std::fs::remove_file(&accounts);
        let state = Arc::new(Mutex::new(RuntimeState::new(&root, accounts.clone(), true)));
        {
            let mut guard = state.lock().unwrap();
            guard.start_map = "0".to_string();
            guard.start_pos = (288, 616);
            guard.maps_dir = root.join("Maps");
            // 把真实脚本「比奇省/半兽人洞穴/神秘的石头.txt」原封不动挂到起始地图 NPC 5，
            // 验证 CHECK [536]/[535] 与 SET [536] 的真实分支流转。
            let script_name = guard.entities.scripts.keys()
                .find(|name| name.contains("比奇省/半兽人洞穴/神秘的石头"))
                .cloned()
                .expect("真实脚本库应包含比奇省半兽人洞穴的神秘的石头.txt");
            assert!(scripts::lookup(&guard.entities.scripts, &script_name).is_some());
            Arc::make_mut(&mut guard.entities).npcs.get_mut(&5).unwrap().script = script_name;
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
            account: "flaguser".into(), password: "123456".into(), nonce,
        });
        assert!(matches!(peer.recv(), ServerMessage::LoginSuccess { .. }));
        peer.send(ClientMessage::NewCharacter {
            name: "标志测试".into(), gender: 0, class_id: 0,
        });
        let index = match peer.recv() {
            ServerMessage::NewCharacterSuccess { info } => info.index,
            other => panic!("期望 NewCharacterSuccess，收到 {other:?}"),
        };
        peer.send(ClientMessage::StartGame { index });
        assert!(matches!(peer.recv(), ServerMessage::StartGame { result: 4, .. }));
        peer.discard_world_monsters();
        assert!(matches!(
            peer.recv_until(|m| matches!(m, ServerMessage::UpdateIntelligentCreatureList { .. })),
            ServerMessage::UpdateIntelligentCreatureList { .. }
        ));

        let npc_id = {
            let guard = state.lock().unwrap();
            guard.world.npcs.iter().find(|(_, npc)| npc.info_id == 5)
                .map(|(id, _)| *id).expect("起始地图应有 NPC")
        };

        // 1) 标志为空：@MAIN 的 CHECK [536] 1 失败 → GOTO @MAIN-1 → CHECK [535] 1 失败 → #ELSESAY。
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@MAIN".into() });
        let response = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NpcResponse，收到 {other:?}"),
        };
        assert!(response.iter().any(|l| l.contains("这块石头散发出一股神秘的气息")),
                "未满足前置标志时应走 #ELSESAY：{response:?}");

        // 2) 模拟前序任务已完成（535=1），再次进入真实脚本：@MAIN-1 应执行 SET [536] 1。
        {
            let mut guard = state.lock().unwrap();
            let character = guard.accounts.get_mut("flaguser").unwrap()
                .characters.iter_mut().find(|c| c.index == index).unwrap();
            assert!(character.set_flag(535, true));
        }
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@MAIN".into() });
        assert!(matches!(
            peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })),
            ServerMessage::NpcResponse { .. }
        ));
        {
            let guard = state.lock().unwrap();
            let character = guard.accounts.get("flaguser").unwrap()
                .characters.iter().find(|c| c.index == index).unwrap();
            assert_eq!(character.flags, vec![535, 536], "真实脚本 SET [536] 1 应写入标志位");
        }

        // 3) CHECK [536] 1 通过：@MAIN 显示远古地牢入口链接。
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@MAIN".into() });
        let response = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NpcResponse，收到 {other:?}"),
        };
        assert!(response.iter().any(|l| l.contains("神秘的石头与远古符号")),
                "SET 后 CHECK [536] 1 应通过：{response:?}");
        assert!(response.iter().any(|l| l.contains("@omacavea")),
                "通过分支应给出远古地牢按钮：{response:?}");

        // 4) 重启后标志位随账号存档持久化。
        runtime.stop();
        let reloaded = RuntimeState::new(&root, accounts.clone(), true);
        assert_eq!(reloaded.accounts.get("flaguser").unwrap().characters[0].flags, vec![535, 536]);
        let _ = std::fs::remove_file(&accounts);
    }

    #[test]
    fn npc_pet_commands_use_real_script_and_monster_table() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let accounts = PathBuf::from("target").join("rustcrystal-test-pet-accounts.txt");
        let _ = std::fs::remove_file(&accounts);
        let state = Arc::new(Mutex::new(RuntimeState::new(&root, accounts.clone(), true)));
        {
            let mut guard = state.lock().unwrap();
            guard.start_map = "0".to_string();
            guard.start_pos = (288, 616);
            guard.maps_dir = root.join("Maps");
            // 真实脚本「行会领地/庄园0/GTPetNPC.txt」：PETCOUNT / CHECKPET / PETLEVEL /
            // GIVEPET / CLEARPETS / REMOVEPET 均有真实使用。
            let script_name = guard.entities.scripts.keys()
                .find(|name| name.contains("行会领地/庄园0/gtpetnpc"))
                .cloned()
                .expect("真实脚本库应包含 GTPetNPC.txt");
            Arc::make_mut(&mut guard.entities).npcs.get_mut(&5).unwrap().script = script_name;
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
            account: "petuser".into(), password: "123456".into(), nonce,
        });
        assert!(matches!(peer.recv(), ServerMessage::LoginSuccess { .. }));
        peer.send(ClientMessage::NewCharacter {
            name: "宠物测试".into(), gender: 0, class_id: 0,
        });
        let index = match peer.recv() {
            ServerMessage::NewCharacterSuccess { info } => info.index,
            other => panic!("期望 NewCharacterSuccess，收到 {other:?}"),
        };
        peer.send(ClientMessage::StartGame { index });
        assert!(matches!(peer.recv(), ServerMessage::StartGame { result: 4, .. }));
        peer.discard_world_monsters();
        assert!(matches!(
            peer.recv_until(|m| matches!(m, ServerMessage::UpdateIntelligentCreatureList { .. })),
            ServerMessage::UpdateIntelligentCreatureList { .. }
        ));
        let session_id = state.lock().unwrap().sessions.values()
            .find(|s| s.account.as_deref() == Some("petuser"))
            .map(|s| s.id).expect("应有 petuser 会话");
        {
            let mut guard = state.lock().unwrap();
            let character = guard.accounts.get_mut("petuser").unwrap()
                .characters.iter_mut().find(|c| c.index == index).unwrap();
            character.level = 30;
            character.class_id = 1; // Wizard，@MAIN 的 CHECKCLASS Wizard 分支
            character.gold = 500_000;
        }
        let npc_id = state.lock().unwrap().world.npcs.iter()
            .find(|(_, npc)| npc.info_id == 5).map(|(id, _)| *id).expect("起始地图应有 NPC");

        // 1) @BuyP：PETCOUNT == 0 通过 → GOTO @BuyP1。
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@BuyP".into() });
        let response = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NpcResponse，收到 {other:?}"),
        };
        assert!(response.iter().any(|l| l.contains("@pet1")),
                "PETCOUNT == 0 应进入宠物列表页：{response:?}");

        // 2) @pet1：TAKEGOLD 25000 + GIVEPET 红蛇1 5（真实怪物表，等级 0）。
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@pet1".into() });
        assert!(matches!(
            peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })),
            ServerMessage::NpcResponse { .. }
        ));
        {
            let guard = state.lock().unwrap();
            let pets: Vec<_> = guard.world.monsters.values()
                .filter(|m| m.is_pet && m.owner_session == Some(session_id))
                .collect();
            assert_eq!(pets.len(), 5, "GIVEPET 红蛇1 5 应生成 5 只宠物");
            assert!(pets.iter().all(|m| m.name == "红蛇1" && m.pet_level == 0));
            let character = guard.accounts.get("petuser").unwrap()
                .characters.iter().find(|c| c.index == index).unwrap();
            assert_eq!(character.gold, 475_000);
        }

        // 3) PETCOUNT == 0 失败；@Storepet1 的 PETLEVEL == 7 失败。
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@BuyP".into() });
        let response = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NpcResponse，收到 {other:?}"),
        };
        assert!(response.iter().any(|l| l.contains("有宠物处于出战状态")),
                "PETCOUNT == 0 不满足时应拒绝：{response:?}");
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@Storepet1".into() });
        let response = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NpcResponse，收到 {other:?}"),
        };
        assert!(response.iter().any(|l| l.contains("尚未满足寄存宠物的条件")),
                "0 级宠物不应通过 CHECKPET + PETLEVEL == 7：{response:?}");

        // 4) 清掉 0 级宠物后走 @petsev1 生成 5 只 7 级红蛇1。
        let old_ids: Vec<u32> = {
            let guard = state.lock().unwrap();
            guard.world.monsters.iter()
                .filter(|(_, m)| m.is_pet && m.owner_session == Some(session_id))
                .map(|(id, _)| *id).collect()
        };
        for id in old_ids {
            crate::world::remove_monster(&mut state.lock().unwrap(), id);
        }
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@petsev1".into() });
        assert!(matches!(
            peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })),
            ServerMessage::NpcResponse { .. }
        ));
        {
            let guard = state.lock().unwrap();
            let pets: Vec<_> = guard.world.monsters.values()
                .filter(|m| m.is_pet && m.owner_session == Some(session_id))
                .collect();
            assert_eq!(pets.len(), 5);
            assert!(pets.iter().all(|m| m.name == "红蛇1" && m.pet_level == 7));
        }

        // 5) @Storepet1：CHECKPET + PETLEVEL == 7 + PETCOUNT == 5 全部通过 → CLEARPETS。
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@Storepet1".into() });
        assert!(matches!(
            peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })),
            ServerMessage::NpcResponse { .. }
        ));
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.world.monsters.values()
                .filter(|m| m.is_pet && m.owner_session == Some(session_id))
                .count(), 0, "CLEARPETS 应清除主人全部宠物");
        }

        // 6) 清除后 @BuyP 的 PETCOUNT == 0 再次通过，可重新购买宠物。
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@BuyP".into() });
        let response = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NpcResponse，收到 {other:?}"),
        };
        assert!(response.iter().any(|l| l.contains("@pet1")),
                "CLEARPETS 后应能再次进入宠物列表页：{response:?}");
        runtime.stop();
        let _ = std::fs::remove_file(&accounts);
    }

    #[test]
    fn npc_mongen_checkmon_and_monclear_use_real_activity_script() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let accounts = PathBuf::from("target").join("rustcrystal-test-mongen-accounts.txt");
        let _ = std::fs::remove_file(&accounts);
        let state = Arc::new(Mutex::new(RuntimeState::new(&root, accounts.clone(), true)));
        {
            let mut guard = state.lock().unwrap();
            guard.start_map = "0".to_string();
            guard.start_pos = (288, 616);
            guard.maps_dir = root.join("Maps");
            // 真实脚本「比奇省/活动/开始.txt」：Param1 EM001 / Param2 13 / Param3 16 /
            // MonGen 沃玛卫士 1，随后 CHECKMON >= 1 em001 判断本关是否清完。
            let script_name = guard.entities.scripts.keys()
                .find(|name| name.as_str() == "比奇省/活动/开始")
                .cloned()
                .expect("真实脚本库应包含活动/开始.txt");
            let mut script = guard.entities.scripts.get(&script_name).unwrap().clone();
            // 追加一页调用原版 MONCLEAR 语义（真实脚本中用于 EM001~003 关卡重置）。
            let mut segment = rustcrystal_common::scripts::NpcSegment::default();
            segment.acts.push(rustcrystal_common::scripts::ScriptAction::MonClear {
                map: "EM001".into(), instance: 1, monster_name: String::new(),
            });
            script.pages.insert("@CLEARTEST".into(), rustcrystal_common::scripts::NpcPage {
                key: "@CLEARTEST".into(),
                segments: vec![segment],
                ..Default::default()
            });
            Arc::make_mut(&mut guard.entities).scripts.insert(script_name.clone(), script);
            Arc::make_mut(&mut guard.entities).npcs.get_mut(&5).unwrap().script = script_name;
        }
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let maps: Vec<MapInfoEntry> = rustcrystal_common::data::parse_map_info(
            &root.join("Envir").join("MapInfo.txt")
        ).unwrap().into_iter().filter(|m| m.file == "0" || m.file == "EM001").collect();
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
            account: "mongenuser".into(), password: "123456".into(), nonce,
        });
        assert!(matches!(peer.recv(), ServerMessage::LoginSuccess { .. }));
        peer.send(ClientMessage::NewCharacter {
            name: "刷怪测试".into(), gender: 0, class_id: 0,
        });
        let index = match peer.recv() {
            ServerMessage::NewCharacterSuccess { info } => info.index,
            other => panic!("期望 NewCharacterSuccess，收到 {other:?}"),
        };
        peer.send(ClientMessage::StartGame { index });
        assert!(matches!(peer.recv(), ServerMessage::StartGame { result: 4, .. }));
        peer.discard_world_monsters();
        assert!(matches!(
            peer.recv_until(|m| matches!(m, ServerMessage::UpdateIntelligentCreatureList { .. })),
            ServerMessage::UpdateIntelligentCreatureList { .. }
        ));
        let npc_id = state.lock().unwrap().world.npcs.iter()
            .find(|(_, npc)| npc.info_id == 5).map(|(id, _)| *id).expect("起始地图应有 NPC");
        let (home_count, em_before) = {
            let guard = state.lock().unwrap();
            (guard.world.monsters.len(),
             guard.worlds.get("EM001").map(|w| w.monsters.len()).unwrap_or(0))
        };

        // 1) @start18：在 EM001 的 (13,16) 刷出 1 只「沃玛卫士」，并设置标志 517=0/518=1。
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@start18".into() });
        let response = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NpcResponse，收到 {other:?}"),
        };
        let spawned_id = {
            let guard = state.lock().unwrap();
            assert_eq!(guard.current_map, "0", "脚本刷完怪应切回玩家所在活动地图");
            assert_eq!(guard.world.monsters.len(), home_count,
                "跨图刷怪不应改变原图怪物数；响应 {response:?}，worlds {:?}", guard.worlds.keys().collect::<Vec<_>>());
            let em = guard.worlds.get("EM001").unwrap_or_else(|| panic!(
                "EM001 世界应被创建并持久化；响应 {response:?}，worlds {:?}",
                guard.worlds.keys().collect::<Vec<_>>()
            ));
            assert_eq!(em.monsters.len(), em_before + 1, "EM001 应恰好新增 1 只脚本怪");
            let spawned: Vec<_> = em.monsters.values()
                .filter(|m| m.name == "沃玛卫士").collect();
            assert_eq!(spawned.len(), 1, "MonGen 沃玛卫士 1 应生成同名怪");
            assert!(spawned[0].spawn_slot.is_none(), "脚本刷怪不归属 RESPAWN 刷怪点");
            assert!((spawned[0].x - 13).abs() <= 2 && (spawned[0].y - 16).abs() <= 2,
                    "刷怪点应落在 Param2/Param3 附近：( {}, {} )", spawned[0].x, spawned[0].y);
            assert!(guard.world.next_object_id > spawned[0].object_id,
                    "全局 object_id 应单调同步，避免跨图 ID 冲突");
            let character = guard.accounts.get("mongenuser").unwrap()
                .characters.iter().find(|c| c.index == index).unwrap();
            assert!(character.flags.contains(&518) && !character.flags.contains(&517));
            spawned[0].object_id
        };

        // 2) @check18：CHECKMON >= 1 em001 为真 → 提示尚未消灭怪物。
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@check18".into() });
        let response = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NpcResponse，收到 {other:?}"),
        };
        assert!(response.iter().any(|l| l.contains("你还未消灭所有怪物")),
                "EM001 有怪时 CHECKMON >= 1 应成立：{response:?}");

        // 3) MONCLEAR EM001：清空目标图怪物后再 CHECKMON 应失败。
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@CLEARTEST".into() });
        assert!(matches!(
            peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })),
            ServerMessage::NpcResponse { .. }
        ));
        {
            let guard = state.lock().unwrap();
            assert!(!guard.worlds.get("EM001").unwrap().monsters.contains_key(&spawned_id),
                    "MONCLEAR 应移除脚本刷出的怪");
            assert_eq!(guard.current_map, "0");
        }
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@check18".into() });
        let response = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NpcResponse，收到 {other:?}"),
        };
        assert!(response.iter().any(|l| l.contains("你已经通过了此关")),
                "MONCLEAR 后 CHECKMON >= 1 em001 应失败：{response:?}");
        {
            let guard = state.lock().unwrap();
            assert!(guard.worlds.get("EM001").unwrap().ground_items.is_empty(),
                    "EM001 带 NODROPMONSTER，MONCLEAR 不应产生地面掉落");
        }

        runtime.stop();
        let _ = std::fs::remove_file(&accounts);
    }

    #[test]
    fn npc_mongen_cross_map_uses_target_grid_and_survives_map_entry() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let accounts = PathBuf::from("target").join("rustcrystal-test-mongen-cross-grid.txt");
        let _ = std::fs::remove_file(&accounts);
        let state = Arc::new(Mutex::new(RuntimeState::new(&root, accounts.clone(), true)));
        {
            let mut guard = state.lock().unwrap();
            guard.start_map = "0".to_string();
            guard.start_pos = (288, 616);
            guard.maps_dir = root.join("Maps");
            let script_name = guard.entities.scripts.keys()
                .find(|name| name.as_str() == "比奇省/活动/开始")
                .cloned()
                .expect("真实脚本库应包含活动/开始.txt");
            let mut script = guard.entities.scripts.get(&script_name).unwrap().clone();
            use rustcrystal_common::scripts::{CompareOp, NpcPage, NpcSegment, ScriptAction, ScriptCheck};
            // 跨图换到 EM001，验证脚本刷出的怪在玩家进图后保留并可见。
            let mut move_seg = NpcSegment::default();
            move_seg.acts.push(ScriptAction::Move { map: "EM001".into(), x: 13, y: 16 });
            script.pages.insert("@GOTOEM".into(), NpcPage {
                key: "@GOTOEM".into(), segments: vec![move_seg], ..Default::default()
            });
            // 已定义但尚未构建的目标地图（EM002）MonsterCount 应为 0；未知地图应失败。
            let mut empty_seg = NpcSegment::default();
            empty_seg.checks.push(ScriptCheck::MonCount {
                op: CompareOp::Equal, value: 0, map: "EM002".into(), instance: 1,
            });
            empty_seg.say.push("EM002为空".into());
            script.pages.insert("@CHECKEMPTY2".into(), NpcPage {
                key: "@CHECKEMPTY2".into(), segments: vec![empty_seg], ..Default::default()
            });
            let mut unknown_seg = NpcSegment::default();
            unknown_seg.checks.push(ScriptCheck::MonCount {
                op: CompareOp::Equal, value: 0, map: "NO_SUCH_MAP".into(), instance: 1,
            });
            unknown_seg.say.push("未知地图为空".into());
            script.pages.insert("@CHECKUNKNOWN".into(), NpcPage {
                key: "@CHECKUNKNOWN".into(), segments: vec![unknown_seg], ..Default::default()
            });
            Arc::make_mut(&mut guard.entities).scripts.insert(script_name.clone(), script);
            Arc::make_mut(&mut guard.entities).npcs.get_mut(&5).unwrap().script = script_name;
        }
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let maps: Vec<MapInfoEntry> = rustcrystal_common::data::parse_map_info(
            &root.join("Envir").join("MapInfo.txt")
        ).unwrap().into_iter()
            .filter(|m| m.file == "0" || m.file == "EM001" || m.file == "EM002")
            .collect();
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
            account: "mongengriduser".into(), password: "123456".into(), nonce,
        });
        assert!(matches!(peer.recv(), ServerMessage::LoginSuccess { .. }));
        peer.send(ClientMessage::NewCharacter {
            name: "跨图刷怪".into(), gender: 0, class_id: 0,
        });
        let index = match peer.recv() {
            ServerMessage::NewCharacterSuccess { info } => info.index,
            other => panic!("期望 NewCharacterSuccess，收到 {other:?}"),
        };
        peer.send(ClientMessage::StartGame { index });
        assert!(matches!(peer.recv(), ServerMessage::StartGame { result: 4, .. }));
        peer.discard_world_monsters();
        assert!(matches!(
            peer.recv_until(|m| matches!(m, ServerMessage::UpdateIntelligentCreatureList { .. })),
            ServerMessage::UpdateIntelligentCreatureList { .. }
        ));
        let npc_id = state.lock().unwrap().world.npcs.iter()
            .find(|(_, npc)| npc.info_id == 5).map(|(id, _)| *id).expect("起始地图应有 NPC");
        {
            let guard = state.lock().unwrap();
            assert!(!guard.worlds.contains_key("EM001"), "初次跨图刷怪前 EM001 尚未构建");
            assert!(!guard.grids.contains_key("EM001"), "初次跨图刷怪前 EM001 网格尚未加载");
        }

        // 1) 首次从比奇省向 EM001 刷怪：必须用 EM001 自己的 MapGrid 初始化并落点，
        //    且 ObjectMonster 包只定向广播给 EM001 玩家（此时玩家仍在 0 图）。
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@start18".into() });
        let mut seen_monsters = Vec::new();
        let response = loop {
            let message = peer.recv();
            if let ServerMessage::ObjectMonster(view) = &message {
                seen_monsters.push(view.object_id);
            }
            if let ServerMessage::NpcResponse { lines } = message {
                break lines;
            }
        };
        let _ = response; // @start18 只执行 ACT，不输出对话文本。
        let (spawned_id, spawned_pos) = {
            let guard = state.lock().unwrap();
            assert_eq!(guard.current_map, "0");
            let target_grid = guard.grids.get("EM001")
                .expect("跨图刷怪应加载 EM001 自身网格");
            assert!(!std::sync::Arc::ptr_eq(target_grid, guard.grids.get("0").unwrap()),
                    "EM001 不得复用比奇省网格");
            let em = guard.worlds.get("EM001").expect("EM001 应被初始化并持久化");
            assert!(em.built, "EM001 应完成正式世界初始化");
            let mob = em.monsters.values().find(|m| m.name == "沃玛卫士")
                .expect("EM001 应有脚本刷出的沃玛卫士");
            assert!(target_grid.is_walkable(mob.x, mob.y),
                    "脚本刷怪落点 ({},{}) 必须在 EM001 网格上可走", mob.x, mob.y);
            assert!(!seen_monsters.contains(&mob.object_id),
                    "目标图刷出的怪不应广播给仍在 0 图的玩家");
            (mob.object_id, (mob.x, mob.y))
        };

        // 2) CHECKMON >= 1 em001 成立（首次跨图刷怪后应能查询到目标图怪物）。
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@check18".into() });
        let response = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NpcResponse，收到 {other:?}"),
        };
        assert!(response.iter().any(|l| l.contains("你还未消灭所有怪物")),
                "CHECKMON >= 1 em001 应成立：{response:?}");

        // 3) 未构建的 EM002 怪数为 0（CHECKMON == 0 成立），未知地图 CHECKMON 失败。
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@CHECKEMPTY2".into() });
        let response = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NpcResponse，收到 {other:?}"),
        };
        assert!(response.iter().any(|l| l.contains("EM002为空")),
                "未构建的已定义地图 CHECKMON == 0 应成立：{response:?}");
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@CHECKUNKNOWN".into() });
        let response = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NpcResponse，收到 {other:?}"),
        };
        assert!(!response.iter().any(|l| l.contains("未知地图为空")),
                "未知地图 CHECKMON 应失败：{response:?}");

        // 4) 玩家进入 EM001：世界不应被重新构建覆盖，且脚本怪通过视野同步下发给玩家。
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@GOTOEM".into() });
        assert!(matches!(
            peer.recv_until(|m| matches!(m, ServerMessage::MapChanged { .. })),
            ServerMessage::MapChanged { .. }
        ));
        let visible = peer.recv_where(|m| matches!(m, ServerMessage::ObjectMonster(v)
            if v.object_id == spawned_id));
        match visible {
            ServerMessage::ObjectMonster(view) => {
                assert_eq!((view.x, view.y), spawned_pos);
            }
            other => panic!("期望进入 EM001 后收到脚本刷出的怪物，收到 {other:?}"),
        }
        assert!(matches!(
            peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })),
            ServerMessage::NpcResponse { .. }
        ));
        crate::world::tick(&state);
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.current_map, "EM001");
            assert!(guard.world.monsters.contains_key(&spawned_id),
                    "玩家进图与 world tick 后脚本刷出的怪应继续存在");
        }

        runtime.stop();
        let _ = std::fs::remove_file(&accounts);
    }

    #[test]
    fn npc_is_admin_uses_real_gm_script_and_login_password() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let accounts = PathBuf::from("target").join("rustcrystal-test-isadmin-accounts.txt");
        let _ = std::fs::remove_file(&accounts);
        // 预置 AdminAccount=1 的存档（第 8 列），验证存档持久化与登录即 GM。
        let admin_hash = crate::state::hash_password("123456");
        std::fs::write(&accounts, format!(
            "admin_gm_user\t{admin_hash:016x}\t\t\t\t\t0\t1\n"
        )).unwrap();
        let state = Arc::new(Mutex::new(RuntimeState::new(&root, accounts.clone(), true)));
        {
            let mut guard = state.lock().unwrap();
            assert_eq!(guard.gm_password, "C#Mir 4.0", "应读取真实 Setup.ini 的 GMPassword");
            assert!(guard.accounts.get("admin_gm_user").unwrap().admin_account);
            let script = guard.entities.npcs.values()
                .map(|n| n.script.clone())
                .find(|s| s.to_ascii_lowercase().contains("管理员-武器"))
                .expect("真实 NPC 表应有使用管理员-武器.txt 的 NPC");
            assert!(rustcrystal_common::scripts::lookup(&guard.entities.scripts, &script).is_some(),
                    "真实脚本库应包含管理员-武器.txt");
            Arc::make_mut(&mut guard.entities).npcs.get_mut(&5).unwrap().script = script;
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

        // 普通账号：ISADMIN 失败 → 走 #ELSEACT，再通过 @LOGIN + 真实 GMPassword 获得权限。
        let mut peer = Peer::connect(port);
        let nonce = match peer.recv() {
            ServerMessage::Connected { nonce } => nonce,
            other => panic!("期望 Connected，收到 {other:?}"),
        };
        peer.send(ClientMessage::ClientVersion { hash: vec![0x52; 16] });
        assert!(matches!(peer.recv(), ServerMessage::ClientVersion { result: 1 }));
        peer.send(ClientMessage::Login {
            account: "isadmin_user".into(), password: "123456".into(), nonce,
        });
        assert!(matches!(peer.recv(), ServerMessage::LoginSuccess { .. }));
        peer.send(ClientMessage::NewCharacter {
            name: "权限测试".into(), gender: 0, class_id: 0,
        });
        let index = match peer.recv() {
            ServerMessage::NewCharacterSuccess { info } => info.index,
            other => panic!("期望 NewCharacterSuccess，收到 {other:?}"),
        };
        peer.send(ClientMessage::StartGame { index });
        assert!(matches!(peer.recv(), ServerMessage::StartGame { result: 4, .. }));
        peer.discard_world_monsters();
        assert!(matches!(
            peer.recv_until(|m| matches!(m, ServerMessage::UpdateIntelligentCreatureList { .. })),
            ServerMessage::UpdateIntelligentCreatureList { .. }
        ));
        let npc_id = state.lock().unwrap().world.npcs.iter()
            .find(|(_, npc)| npc.info_id == 5).map(|(id, _)| *id).expect("起始地图应有 NPC");
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@Main".into() });
        let response = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NpcResponse，收到 {other:?}"),
        };
        assert!(!response.iter().any(|l| l.contains("你好，")),
                "非 GM 不应通过 ISADMIN：{response:?}");
        assert!(!state.lock().unwrap().sessions.values()
            .find(|s| s.account.as_deref() == Some("isadmin_user"))
            .unwrap().is_gm);

        peer.send(ClientMessage::Chat { message: "@LOGIN".into() });
        let hint = peer.recv_where(|m| matches!(m, ServerMessage::Chat { .. }));
        match hint {
            ServerMessage::Chat { message, .. } => {
                assert!(message.contains("请输入管理员"), "应提示输入 GM 密码：{message}");
            }
            other => panic!("期望 GM 密码提示，收到 {other:?}"),
        }
        peer.send(ClientMessage::Chat { message: "wrong_password".into() });
        let hint = peer.recv_where(|m| matches!(m, ServerMessage::Chat { .. }));
        match hint {
            ServerMessage::Chat { message, .. } => {
                assert!(message.contains("登录密码错误"), "应提示 GM 密码错误：{message}");
            }
            other => panic!("期望 GM 密码错误提示，收到 {other:?}"),
        }
        assert!(!state.lock().unwrap().sessions.values()
            .find(|s| s.account.as_deref() == Some("isadmin_user"))
            .unwrap().is_gm, "错误 GM 密码不应授予权限");
        // 原版 GMLogin 在校验后即清空，需重新 @LOGIN 再输正确密码。
        peer.send(ClientMessage::Chat { message: "@LOGIN".into() });
        assert!(matches!(
            peer.recv_where(|m| matches!(m, ServerMessage::Chat { .. })),
            ServerMessage::Chat { .. }
        ));
        peer.send(ClientMessage::Chat { message: "C#Mir 4.0".into() });
        let hint = peer.recv_where(|m| matches!(m, ServerMessage::Chat { .. }));
        match hint {
            ServerMessage::Chat { message, .. } => {
                assert!(message.contains("管理员"), "正确密码应提示已成为 GM：{message}");
            }
            other => panic!("期望 GM 认证成功提示，收到 {other:?}"),
        }
        assert!(state.lock().unwrap().sessions.values()
            .find(|s| s.account.as_deref() == Some("isadmin_user"))
            .unwrap().is_gm);
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@Main".into() });
        let response = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NpcResponse，收到 {other:?}"),
        };
        assert!(response.iter().any(|l| l.contains("你好，")),
                "GM 通过 @LOGIN 后 ISADMIN 应成立：{response:?}");

        // AdminAccount=1 的账号登录即 GM，无需 @LOGIN。
        let mut admin_peer = Peer::connect(port);
        let nonce = match admin_peer.recv() {
            ServerMessage::Connected { nonce } => nonce,
            other => panic!("期望 Connected，收到 {other:?}"),
        };
        admin_peer.send(ClientMessage::ClientVersion { hash: vec![0x52; 16] });
        assert!(matches!(admin_peer.recv(), ServerMessage::ClientVersion { result: 1 }));
        admin_peer.send(ClientMessage::Login {
            account: "admin_gm_user".into(), password: "123456".into(), nonce,
        });
        assert!(matches!(admin_peer.recv(), ServerMessage::LoginSuccess { .. }));
        assert!(state.lock().unwrap().sessions.values()
            .find(|s| s.account.as_deref() == Some("admin_gm_user"))
            .unwrap().is_gm);
        admin_peer.send(ClientMessage::NewCharacter {
            name: "管理员号".into(), gender: 0, class_id: 0,
        });
        let admin_index = match admin_peer.recv() {
            ServerMessage::NewCharacterSuccess { info } => info.index,
            other => panic!("期望 NewCharacterSuccess，收到 {other:?}"),
        };
        admin_peer.send(ClientMessage::StartGame { index: admin_index });
        assert!(matches!(admin_peer.recv(), ServerMessage::StartGame { result: 4, .. }));
        admin_peer.discard_world_monsters();
        assert!(matches!(
            admin_peer.recv_until(|m| matches!(m, ServerMessage::UpdateIntelligentCreatureList { .. })),
            ServerMessage::UpdateIntelligentCreatureList { .. }
        ));
        admin_peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@Main".into() });
        let response = match admin_peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NpcResponse，收到 {other:?}"),
        };
        assert!(response.iter().any(|l| l.contains("你好，")),
                "AdminAccount 账号登录即应通过 ISADMIN：{response:?}");

        runtime.stop();
        let _ = std::fs::remove_file(&accounts);
    }

    #[test]
    fn npc_checkquest_uses_real_script_and_gm_setquest() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let accounts = PathBuf::from("target").join("rustcrystal-test-checkquest-accounts.txt");
        let _ = std::fs::remove_file(&accounts);
        // 预置 AdminAccount=1 的存档（第 8 列），登录即 GM，可直接用原版 @SETQUEST。
        let admin_hash = crate::state::hash_password("123456");
        std::fs::write(&accounts, format!(
            "quest_gm_user\t{admin_hash:016x}\t\t\t\t\t0\t1\n"
        )).unwrap();
        let state = Arc::new(Mutex::new(RuntimeState::new(&root, accounts.clone(), true)));
        {
            let mut guard = state.lock().unwrap();
            let script = guard.entities.scripts.keys()
                .find(|s| s.to_ascii_lowercase().ends_with("14qas-d604"))
                .cloned()
                .expect("真实脚本库应包含 14Qas-D604.txt");
            assert!(rustcrystal_common::scripts::lookup(&guard.entities.scripts, &script).is_some(),
                    "真实脚本库应包含 14Qas-D604.txt");
            Arc::make_mut(&mut guard.entities).npcs.get_mut(&5).unwrap().script = script;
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
            account: "quest_gm_user".into(), password: "123456".into(), nonce,
        });
        assert!(matches!(peer.recv(), ServerMessage::LoginSuccess { .. }));
        peer.send(ClientMessage::NewCharacter {
            name: "任务测试".into(), gender: 0, class_id: 0,
        });
        let index = match peer.recv() {
            ServerMessage::NewCharacterSuccess { info } => info.index,
            other => panic!("期望 NewCharacterSuccess，收到 {other:?}"),
        };
        peer.send(ClientMessage::StartGame { index });
        assert!(matches!(peer.recv(), ServerMessage::StartGame { result: 4, .. }));
        peer.discard_world_monsters();
        assert!(matches!(
            peer.recv_until(|m| matches!(m, ServerMessage::UpdateIntelligentCreatureList { .. })),
            ServerMessage::UpdateIntelligentCreatureList { .. }
        ));
        let npc_id = state.lock().unwrap().world.npcs.iter()
            .find(|(_, npc)| npc.info_id == 5).map(|(id, _)| *id).expect("起始地图应有 NPC");
        // Chat 命令由会话线程异步处理：轮询等待 completed_quests 变为期望值（原测试发送后立刻断言，
        // 在负载高时会出现偶发竞态）。
        let wait_quests = |state: &Arc<Mutex<RuntimeState>>, want: &[i32]| {
            for _ in 0..400 {
                {
                    let guard = state.lock().unwrap();
                    if guard.accounts.get("quest_gm_user").unwrap().characters[0]
                        .completed_quests == want
                    {
                        return;
                    }
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            let guard = state.lock().unwrap();
            panic!("@SETQUEST 后 completed_quests 未变为 {want:?}，实际 {:?}",
                guard.accounts.get("quest_gm_user").unwrap().characters[0].completed_quests);
        };

        // 真实脚本「盟重省/14Qas-D604.txt」[@MAIN] 的 CHECKQUEST 105 0：
        // 原版仅 ACTIVE 查进行中，此处 0 同样按已完成任务判定。
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@Main".into() });
        let response = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NpcResponse，收到 {other:?}"),
        };
        assert!(response.iter().any(|l| l.contains("这是失落之魂的残骸")),
                "未完成任务 105 应走 #ELSESAY：{response:?}");

        // 原版 GM 命令 @SETQUEST 105 1 → 完成列表持久化，CHECKQUEST 105 0 成立。
        peer.send(ClientMessage::Chat { message: "@SETQUEST 105 1".into() });
        wait_quests(&state, &[105]);
        {
            let guard = state.lock().unwrap();
            let ch = guard.accounts.get("quest_gm_user").unwrap().characters[0].clone();
            assert_eq!(ch.completed_quests, vec![105]);
        }
        state.lock().unwrap().flush_persistence();
        assert_eq!(crate::state::load_accounts(&accounts)
            .get("quest_gm_user").unwrap().characters[0].completed_quests, vec![105],
            "@SETQUEST 应写入账号存档");
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@Main".into() });
        let response = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NpcResponse，收到 {other:?}"),
        };
        assert!(response.iter().any(|l| l.contains("这是一具残骸")),
                "@SETQUEST 105 1 后 CHECKQUEST 105 0 应成立：{response:?}");

        // @SETQUEST 105 0 取消完成状态，脚本回到 #ELSESAY。
        peer.send(ClientMessage::Chat { message: "@SETQUEST 105 0".into() });
        wait_quests(&state, &[]);
        assert!(state.lock().unwrap().accounts.get("quest_gm_user").unwrap().characters[0]
            .completed_quests.is_empty());
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@Main".into() });
        let response = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NpcResponse，收到 {other:?}"),
        };
        assert!(response.iter().any(|l| l.contains("这是失落之魂的残骸")),
                "@SETQUEST 105 0 后 CHECKQUEST 105 0 应失败：{response:?}");

        // 非 GM 不能使用 @SETQUEST（原版 `!IsGM && !Settings.TestServer` 直接 return）。
        let mut normal_peer = Peer::connect(port);
        let nonce = match normal_peer.recv() {
            ServerMessage::Connected { nonce } => nonce,
            other => panic!("期望 Connected，收到 {other:?}"),
        };
        normal_peer.send(ClientMessage::ClientVersion { hash: vec![0x52; 16] });
        assert!(matches!(normal_peer.recv(), ServerMessage::ClientVersion { result: 1 }));
        normal_peer.send(ClientMessage::Login {
            account: "quest_normal".into(), password: "123456".into(), nonce,
        });
        let normal_login = normal_peer.recv();
        assert!(matches!(normal_login, ServerMessage::LoginSuccess { .. }),
                "普通账号登录失败：{normal_login:?}");
        normal_peer.send(ClientMessage::NewCharacter {
            name: "普通玩家".into(), gender: 0, class_id: 0,
        });
        let normal_index = match normal_peer.recv() {
            ServerMessage::NewCharacterSuccess { info } => info.index,
            other => panic!("期望 NewCharacterSuccess，收到 {other:?}"),
        };
        normal_peer.send(ClientMessage::StartGame { index: normal_index });
        assert!(matches!(normal_peer.recv(), ServerMessage::StartGame { result: 4, .. }));
        normal_peer.discard_world_monsters();
        assert!(matches!(
            normal_peer.recv_until(|m| matches!(m, ServerMessage::UpdateIntelligentCreatureList { .. })),
            ServerMessage::UpdateIntelligentCreatureList { .. }
        ));
        normal_peer.send(ClientMessage::Chat { message: "@SETQUEST 105 1".into() });
        assert!(state.lock().unwrap().accounts.get("quest_normal").unwrap().characters[0]
            .completed_quests.is_empty(), "非 GM 的 @SETQUEST 不应改变任务状态");

        runtime.stop();
        let _ = std::fs::remove_file(&accounts);
    }

    #[test]
    fn npc_conquest_guard_and_wall_use_real_sabuk_script_and_config() {
        use rustcrystal_common::data::{CONQUEST_GATE, CONQUEST_GUARD, CONQUEST_WALL};
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let accounts = PathBuf::from("target").join("rustcrystal-test-conquest-accounts.txt");
        let _ = std::fs::remove_file(&accounts);
        let gm_hash = crate::state::hash_password("123456");
        std::fs::write(&accounts, format!(
            "cq_gm_user\t{gm_hash:016x}\t\t\t\t\t0\t1\n"
        )).unwrap();
        let state = Arc::new(Mutex::new(RuntimeState::new(&root, accounts.clone(), true)));
        {
            let mut guard = state.lock().unwrap();
            assert_eq!(guard.conquests.len(), 1, "应加载真实 ConquestInfoList.txt");
            assert_eq!(guard.conquests[0].info.name, "沙巴克");
            guard.conquests[0].owner_guild = Some(0);
            guard.conquests[0].gold_storage = 1234;
            guard.conquests[0].npc_rate = 15;
            guard.guilds.push(crate::state::GuildRecord {
                name: "沙巴克行会".into(),
                gold: 5000,
                members: vec![crate::state::GuildMemberRecord {
                    name: "城主测试".into(), id: 1, rank: 0, ..Default::default()
                }],
                ..Default::default()
            });
            let sabuk = guard.entities.scripts.keys()
                .find(|s| s.to_ascii_lowercase().ends_with("沙巴克管理员"))
                .cloned().expect("真实脚本库应包含沙巴克管理员.txt");
            assert!(rustcrystal_common::scripts::lookup(&guard.entities.scripts, &sabuk).is_some());
            Arc::make_mut(&mut guard.entities).npcs.get_mut(&5).unwrap().script = sabuk;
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

        // 行会成员（城主）：进入真实「沙巴克管理员.txt」入口页，验证城主与宏。
        let mut peer = Peer::connect(port);
        let nonce = match peer.recv() {
            ServerMessage::Connected { nonce } => nonce,
            other => panic!("期望 Connected，收到 {other:?}"),
        };
        peer.send(ClientMessage::ClientVersion { hash: vec![0x52; 16] });
        assert!(matches!(peer.recv(), ServerMessage::ClientVersion { result: 1 }));
        peer.send(ClientMessage::Login {
            account: "cq_user".into(), password: "123456".into(), nonce,
        });
        assert!(matches!(peer.recv(), ServerMessage::LoginSuccess { .. }));
        peer.send(ClientMessage::NewCharacter {
            name: "城主测试".into(), gender: 0, class_id: 0,
        });
        let index = match peer.recv() {
            ServerMessage::NewCharacterSuccess { info } => info.index,
            other => panic!("期望 NewCharacterSuccess，收到 {other:?}"),
        };
        peer.send(ClientMessage::StartGame { index });
        assert!(matches!(peer.recv(), ServerMessage::StartGame { result: 4, .. }));
        peer.discard_world_monsters();
        assert!(matches!(
            peer.recv_until(|m| matches!(m, ServerMessage::UpdateIntelligentCreatureList { .. })),
            ServerMessage::UpdateIntelligentCreatureList { .. }
        ));
        let npc_id = state.lock().unwrap().world.npcs.iter()
            .find(|(_, npc)| npc.info_id == 5).map(|(id, _)| *id).expect("起始地图应有 NPC");

        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@main".into() });
        let response = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NpcResponse，收到 {other:?}"),
        };
        let joined = response.join("\n");
        assert!(joined.contains("欢迎沙巴克行会"), "CONQUESTOWNER 1 应成立：{joined}");
        assert!(joined.contains("1234"), "<$CONQUESTGOLD(1)> 应展开城主资金：{joined}");
        assert!(joined.contains("15%"), "<$CONQUESTRATE(1)> 应展开税率：{joined}");
        assert!(joined.contains("暂无战争安排"), "<$CONQUESTSCHEDULE(1)> 应展开：{joined}");

        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@repaircastle".into() });
        let response = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NpcResponse，收到 {other:?}"),
        };
        assert!(response.join("\n").contains("南墙壁 - [ 无需维修 ]"),
                "完好城墙的宏应显示无需维修：{response:?}");

        // 制造城墙半血与弓箭手阵亡，检查真实修理费计价与宏。
        let (wall_cost, guard_cost) = {
            let mut guard = state.lock().unwrap();
            let c = &mut guard.conquests[0];
            let max_hp = c.facility(CONQUEST_WALL, 1).unwrap().max_hp;
            c.facility_mut(CONQUEST_WALL, 1).unwrap().hp = max_hp / 2;
            c.facility_mut(CONQUEST_GUARD, 1).unwrap().alive = false;
            (c.repair_cost(CONQUEST_WALL, 1), c.repair_cost(CONQUEST_GUARD, 1))
        };
        assert!(wall_cost > 0 && guard_cost > 0, "受损设施应产生修理费");
        let suffix = |cost: i32| state.lock().unwrap().text("GoldCost")
            .replace("{0}", &crate::npc::format_thousands(cost));
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@repaircastle".into() });
        let response = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NpcResponse，收到 {other:?}"),
        };
        assert!(response.join("\n").contains(&format!("南墙壁{}", suffix(wall_cost))),
                "受损城墙宏应显示真实修理费：{response:?}");
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@reliveachers".into() });
        let response = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NpcResponse，收到 {other:?}"),
        };
        assert!(response.join("\n").contains(&format!("Guard{}", suffix(guard_cost))),
                "阵亡弓箭手宏应显示全额外修理费：{response:?}");

        // AFFORDWALL + CONQUESTWALL：扣行会金库并恢复完好。
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@wl".into() });
        let response = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NpcResponse，收到 {other:?}"),
        };
        assert!(response.iter().any(|l| l.contains("你已修好左墙")),
                "AFFORDWALL 成立应执行修复：{response:?}");
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.guilds[0].gold, 5000 - wall_cost as u32);
            assert_eq!(guard.conquests[0].repair_cost(CONQUEST_WALL, 1), 0);
        }
        // AFFORDGUARD + CONQUESTGUARD：扣行会金库并重新雇佣弓箭手。
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@ach1".into() });
        let response = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NpcResponse，收到 {other:?}"),
        };
        assert!(response.iter().any(|l| l.contains("你已重新雇回弓箭手一号")),
                "AFFORDGUARD 成立应重新雇佣：{response:?}");
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.guilds[0].gold, 5000 - wall_cost as u32 - guard_cost as u32);
            assert!(guard.conquests[0].facility(CONQUEST_GUARD, 1).unwrap().alive);
        }
        // AFFORDGATE + CONQUESTGATE：真实「@mg」页修复正门。
        let gate_cost = {
            let mut guard = state.lock().unwrap();
            let c = &mut guard.conquests[0];
            let max_hp = c.facility(CONQUEST_GATE, 1).unwrap().max_hp;
            c.facility_mut(CONQUEST_GATE, 1).unwrap().hp = max_hp / 2;
            c.repair_cost(CONQUEST_GATE, 1)
        };
        assert!(gate_cost > 0);
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@mg".into() });
        let response = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NpcResponse，收到 {other:?}"),
        };
        assert!(response.iter().any(|l| l.contains("你已修好正门")),
                "AFFORDGATE 成立应修复正门：{response:?}");
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.guilds[0].gold,
                       5000 - wall_cost as u32 - guard_cost as u32 - gate_cost as u32);
            assert_eq!(guard.conquests[0].repair_cost(CONQUEST_GATE, 1), 0);
        }
        // 已完好的设施 GetRepairCost() == 0，AFFORDWALL 应失败且不再扣费。
        let gold_after = state.lock().unwrap().guilds[0].gold;
        peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@wl".into() });
        let response = match peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NpcResponse，收到 {other:?}"),
        };
        assert!(response.iter().any(|l| l.contains("你没有足够的资金修理左墙")),
                "无需维修时 AFFORDWALL 应失败：{response:?}");
        assert_eq!(state.lock().unwrap().guilds[0].gold, gold_after);

        // GM（无行会）：CONQUESTOWNER 失败；但 GM 脚本的 CONQUESTWALL 动作免费修复。
        let mut gm_peer = Peer::connect(port);
        let nonce = match gm_peer.recv() {
            ServerMessage::Connected { nonce } => nonce,
            other => panic!("期望 Connected，收到 {other:?}"),
        };
        gm_peer.send(ClientMessage::ClientVersion { hash: vec![0x52; 16] });
        assert!(matches!(gm_peer.recv(), ServerMessage::ClientVersion { result: 1 }));
        gm_peer.send(ClientMessage::Login {
            account: "cq_gm_user".into(), password: "123456".into(), nonce,
        });
        assert!(matches!(gm_peer.recv(), ServerMessage::LoginSuccess { .. }));
        gm_peer.send(ClientMessage::NewCharacter {
            name: "GM测试".into(), gender: 0, class_id: 0,
        });
        let gm_index = match gm_peer.recv() {
            ServerMessage::NewCharacterSuccess { info } => info.index,
            other => panic!("期望 NewCharacterSuccess，收到 {other:?}"),
        };
        gm_peer.send(ClientMessage::StartGame { index: gm_index });
        assert!(matches!(gm_peer.recv(), ServerMessage::StartGame { result: 4, .. }));
        gm_peer.discard_world_monsters();
        assert!(matches!(
            gm_peer.recv_until(|m| matches!(m, ServerMessage::UpdateIntelligentCreatureList { .. })),
            ServerMessage::UpdateIntelligentCreatureList { .. }
        ));
        gm_peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@main".into() });
        let response = match gm_peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NpcResponse，收到 {other:?}"),
        };
        assert!(response.iter().any(|l| l.contains("等你拥有沙巴克城墙再来")),
                "非城主 GM 不应通过 CONQUESTOWNER：{response:?}");

        {
            let mut guard = state.lock().unwrap();
            let c = &mut guard.conquests[0];
            let max_hp = c.facility(CONQUEST_WALL, 2).unwrap().max_hp;
            c.facility_mut(CONQUEST_WALL, 2).unwrap().hp = max_hp / 2;
            let gm_script = guard.entities.scripts.keys()
                .find(|s| s.to_ascii_lowercase().ends_with("gm-manager1"))
                .cloned().expect("真实脚本库应包含 GM-Manager1.txt");
            Arc::make_mut(&mut guard.entities).npcs.get_mut(&5).unwrap().script = gm_script;
        }
        gm_peer.send(ClientMessage::CallNpc { object_id: npc_id, key: "@RepairAllWalls".into() });
        let response = match gm_peer.recv_until(|m| matches!(m, ServerMessage::NpcResponse { .. })) {
            ServerMessage::NpcResponse { lines } => lines,
            other => panic!("期望 NpcResponse，收到 {other:?}"),
        };
        assert!(response.iter().any(|l| l.contains("所有城墙已修复")),
                "GM 免费修复应执行完整脚本：{response:?}");
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.conquests[0].repair_cost(CONQUEST_WALL, 2), 0,
                       "GM 修复后中墙应完好");
            assert_eq!(guard.guilds[0].gold, gold_after,
                       "GM 修复不应扣行会金库");
        }

        runtime.stop();
        let _ = std::fs::remove_file(&accounts);
    }
