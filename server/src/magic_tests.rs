    use super::*;
    use crate::net::SharedLog;
    use crate::state::{empty_bag, Account, Character, Session, SessionOutbox};
    use rustcrystal_common::data::MapGrid;
    use std::collections::HashSet;
    use std::path::PathBuf;
    use std::sync::{mpsc, Arc, Mutex};

    fn crystal_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release")
    }

    fn test_guard() -> RuntimeState {
        let root = crystal_root();
        let mut guard = RuntimeState::new(&root, PathBuf::from("nonexistent-accounts.txt"), false);
        guard.maps = rustcrystal_common::data::parse_map_info(
            &root.join("Envir").join("MapInfo.txt"),
        ).unwrap();
        guard.start_map = "0".into();
        guard.start_pos = (288, 616);
        guard
    }

    fn test_shared() -> Arc<Mutex<RuntimeState>> {
        let root = crystal_root();
        let accounts = PathBuf::from("target").join("rustcrystal-magic-test-accounts.txt");
        let _ = std::fs::remove_file(&accounts);
        let mut guard = RuntimeState::new(&root, accounts, true);
        guard.maps = rustcrystal_common::data::parse_map_info(
            &root.join("Envir").join("MapInfo.txt"),
        ).unwrap();
        guard.start_map = "0".into();
        guard.start_pos = (288, 616);
        Arc::new(Mutex::new(guard))
    }

    fn base_character(index: i32, name: &str, class_id: u8, level: u16, x: i32, y: i32) -> Character {
        Character {
            index, name: name.into(), gender: 0, class_id, level, x, y, direction: 0,
            map: "0".into(), hp: 100, mp: 200, exp: 0, gold: 0, pk_points: 0, a_mode: 0,
            p_mode: 0, dead: false, brown_until_ms: 0, pk_point_at_ms: 0, last_hitter: 0,
            last_hit_at_ms: 0, bind_map: "0".into(), bind_x: 0, bind_y: 0,
            inventory: empty_bag(), equipment: vec![None; 14], magics: Vec::new(),
            buffs: Vec::new(), lover_index: 0, lover_date: 0, mentor_index: 0, mentee_exp: 0,
            allow_marriage: true, allow_mentor: true, heal_amount: 0, heal_time_ms: 0,
            vamp_amount: 0, vamp_time_ms: 0,
            action_time_ms: 0, spell_time_ms: 0, attack_time_ms: 0,
            operate_time_ms: 0, enter_seq: 0,
        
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
        }
    }

    fn add_character(
        guard: &mut RuntimeState,
        account: &str,
        character: Character,
        session_id: u64,
        object_id: u32,
    ) -> mpsc::Receiver<Vec<u8>> {
        let (tx, rx) = mpsc::sync_channel(256);
        guard.accounts.insert(account.into(), Account {
            password_hash: 0, characters: vec![character], ..Default::default()
        });
        guard.sessions.insert(session_id, Session {
            id: session_id, ip: "127.0.0.1".into(), nonce: String::new(), stage: Stage::Game,
            account: Some(account.into()), char_index: Some(1), object_id,
            npc_object_id: None, npc_page: String::new(), npc_input_str: None, allow_group: true, group_invite: None,
            marriage_invite: None, divorce_invite: None, mentor_invite: None,
            world_map_setup_sent: false, next_teleport_at: None, next_attack_at: None,
            visible: HashSet::new(), world_ready: true, allow_trade: true, trade_invite: None,
            trade_partner: None, trade_items: vec![None; 10], trade_gold: 0, trade_locked: false,
            next_trade_at: None, unlock_curse: false, is_gm: false, gm_login: false, tx: SessionOutbox::for_test(tx),
pot_health_amount: 0, pot_mana_amount: 0, pot_time_ms: 0,
        });
        rx
    }

    fn test_monster(object_id: u32, x: i32, y: i32, hp: i32, magic_resist: i32) -> crate::state::Monster {
        crate::state::Monster {
            object_id, info_id: 0, name: "训练怪".into(), image: 60, ai: 0, effect: 0,
            rarity: 0, light: 0, level: 5, view: 8, exp: 10, min_ac: 0, max_ac: 0,
            min_mac: 0, max_mac: 0, min_dc: 1, max_dc: 5, undead: false, magic_resist, x, y,
            direction: 0, hp, max_hp: hp, spawn: Default::default(), spawn_slot: None,
            wake_at: Instant::now(), last_attack: None, attack_speed_ms: 1300,
            move_speed_ms: 600, last_move: None, buffs: Vec::new(),
            is_pet: false, owner_session: None, pet_level: 0, max_pet_level: 0, pet_experience: 0, route: Vec::new(),
            route_point: 0, route_waiting: false, roam_at: None,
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
        }
    }

    fn drain(rx: &mpsc::Receiver<Vec<u8>>) -> Vec<ServerMessage> {
        use rustcrystal_common::protocol::{decode_server, take_frames};
        let mut buffer = Vec::new();
        while let Ok(payload) = rx.try_recv() {
            buffer.extend_from_slice(&payload);
        }
        take_frames(&mut buffer).unwrap().into_iter()
            .filter_map(|(id, body)| decode_server(id, &body).unwrap())
            .collect()
    }

    fn learned(spell: u8, level: u8) -> CharacterMagic {
        CharacterMagic { spell, level, experience: 0, key: 0, cast_time_ms: 0 }
    }

    /// 全可走网格（可指定墙格），用于群攻/直线/群疗的确定性落点断言。
    fn test_grid(width: usize, height: usize, walls: &[(i32, i32)]) -> Arc<MapGrid> {
        let mut walkable = vec![true; width * height];
        for (x, y) in walls {
            if *x >= 0 && *y >= 0 && (*x as usize) < width && (*y as usize) < height {
                walkable[*y as usize * width + *x as usize] = false;
            }
        }
        Arc::new(MapGrid { width, height, walkable, cells: Vec::new() })
    }

    /// 推进一次世界 tick 到 `now`，返回 (direct, broadcast)。
    fn pump(
        guard: &mut RuntimeState,
        now: u64,
    ) -> (Vec<(u64, ServerMessage)>, Vec<ServerMessage>) {
        guard.time_ms = now;
        let mut direct = Vec::new();
        let mut broadcast = Vec::new();
        let mut logs = Vec::new();
        process_world_tick(guard, &mut direct, &mut broadcast, &mut logs);
        (direct, broadcast)
    }

    fn set_caster_timers(guard: &mut RuntimeState, account: &str, now: u64) {
        let ch = guard.accounts.get_mut(account).unwrap().characters.first_mut().unwrap();
        ch.action_time_ms = 0;
        ch.spell_time_ms = 0;
        ch.attack_time_ms = 0;
        let _ = now;
    }

    /// 阶段 36 测试用独立内存态（不与其他测试共享账号存档文件）。
    fn local_shared(name: &str) -> Arc<Mutex<RuntimeState>> {
        let root = crystal_root();
        let accounts = PathBuf::from("target").join(format!("rustcrystal-magic36-{name}.txt"));
        let _ = std::fs::remove_file(&accounts);
        let mut guard = RuntimeState::new(&root, accounts, true);
        guard.maps = rustcrystal_common::data::parse_map_info(
            &root.join("Envir").join("MapInfo.txt"),
        ).unwrap();
        guard.start_map = "0".into();
        guard.start_pos = (288, 616);
        Arc::new(Mutex::new(guard))
    }

    /// 重置施法动作/施法冷却与 MP，便于同一角色在测试中多次施法。
    fn ready_caster(guard: &mut RuntimeState, account: &str, mp: i32) {
        if let Some(ch) = guard.accounts.get_mut(account)
            .and_then(|a| a.characters.first_mut())
        {
            ch.action_time_ms = 0;
            ch.spell_time_ms = 0;
            ch.attack_time_ms = 0;
            ch.mp = mp;
            for m in ch.magics.iter_mut() {
                m.cast_time_ms = 0;
                m.experience = 0;
            }
        }
    }

    /// 真实物品表：按 `kind`/`shape` 取模板 id（护身符类为 `kind=8`，shape 0/1/2/3）。
    fn item_template(guard: &RuntimeState, kind: u8, shape: u16) -> i32 {
        guard.entities.items.values()
            .find(|i| i.kind == kind && i.shape == shape)
            .map(|i| i.id)
            .unwrap_or_else(|| panic!("真实物品表缺少 kind={kind} shape={shape}"))
    }

    /// 给账号首个角色的装备槽放入 `count` 个指定模板物品，返回 unique_id。
    fn equip_item(
        guard: &mut RuntimeState, account: &str, slot: usize, template: i32, count: u16,
    ) -> u64 {
        let item = guard.make_item(template, count).expect("创建物品失败");
        let uid = item.unique_id;
        let ch = guard.accounts.get_mut(account).unwrap()
            .characters.first_mut().unwrap();
        ch.equipment[slot] = Some(item);
        uid
    }

    /// 角色某项 Buff 的引用。
    fn find_buff(ch: &Character, buff_type: u8) -> Option<&crate::state::CharacterBuff> {
        ch.buffs.iter().find(|b| b.buff_type == buff_type)
    }

    /// 按属性键取 Buff 数值。
    fn find_stat(stats: &[(u8, i32)], key: u8) -> Option<i32> {
        stats.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
    }

    /// xorshift64 单步（与 `RuntimeState::rand` 一致），用于把概率分支固定到期望结果。
    fn peek_rand(seed: u64) -> (u64, u32) {
        let mut x = seed;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x, (x >> 16) as u32)
    }

    /// 种子 `seed` 下第 `index` 次（0 起）`rand()` 的返回值。
    fn peek_rand_n(seed: u64, index: usize) -> u32 {
        let mut x = seed;
        let mut out = 0;
        for _ in 0..=index {
            let (nx, r) = peek_rand(x);
            x = nx;
            out = r;
        }
        out
    }

    /// 找一个种子，使第 `index` 次 `next_int(bound)` 落在 `accept` 接受的范围内。
    fn seed_for_mod_at(bound: u32, index: usize, accept: impl Fn(u32) -> bool) -> u64 {
        let mut seed = 0x1234_5678_9ABC_DEF1u64;
        loop {
            if accept(peek_rand_n(seed, index) % bound) {
                return seed;
            }
            seed = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        }
    }

    fn seed_for_mod(bound: u32, accept: impl Fn(u32) -> bool) -> u64 {
        seed_for_mod_at(bound, 0, accept)
    }

    /// 找第一个种子满足 `accept(seed)`（`accept` 内用 `peek_rand_n(seed, index)` 描述多个随机约束）。
    fn find_seed(accept: impl Fn(u64) -> bool) -> u64 {
        let mut seed = 0x1234_5678_9ABC_DEF1u64;
        loop {
            if accept(seed) {
                return seed;
            }
            seed = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        }
    }

    #[test]
    fn aoe_magic_real_data_power_and_damage_match_csharp() {
        let mut guard = test_guard();

        // 真实 GameData.db 的 Magics 行（地狱火/爆裂火焰/疾光电影/地狱雷光/冰咆哮/火龙气焰/群体治疗术）。
        let cases: [(u8, (u8, u8, i32, i32, i32, i32, i32, f32, f32, u8)); 7] = [
            (35, (10, 3, 14, 0, 6, 0, 1800, 1.0, 0.0, 0)),
            (38, (14, 4, 8, 0, 8, 0, 1800, 1.0, 0.0, 9)),
            (40, (38, 7, 12, 0, 12, 0, 1800, 1.0, 0.0, 0)),
            (42, (29, 9, 10, 20, 10, 20, 1800, 1.0, 0.0, 0)),
            (46, (33, 3, 12, 0, 14, 0, 1800, 1.0, 0.0, 9)),
            (49, (45, 8, 100, 0, 25, 0, 1800, 1.0, 0.0, 0)),
            (75, (28, 3, 10, 0, 4, 0, 1800, 1.0, 0.0, 9)),
        ];
        for (spell, (base, per_level, mmin, madd, pmin, padd, delay, mult, mult_add, range)) in cases {
            let info = guard.entities.magics.get(&spell)
                .unwrap_or_else(|| panic!("真实技能表应含 {spell}"))
                .clone();
            assert_eq!(
                (info.base_cost, info.level_cost, info.magic_min, info.magic_add,
                 info.power_min, info.power_add, info.delay, info.mult_base, info.mult_add,
                 info.range),
                (base, per_level, mmin, madd, pmin, padd, delay, mult, mult_add, range),
                "技能 {spell} 真实数据字段不符",
            );
        }

        // 固定威力技能：威力 = round(MagicMin/4*(L+1) + PowerMin)（银行家舍入）。
        let fixed: [(u8, [i32; 4]); 6] = [
            (35, [10, 13, 16, 20]),
            (38, [10, 12, 14, 16]),
            (40, [15, 18, 21, 24]),
            (46, [17, 20, 23, 26]),
            (49, [50, 75, 100, 125]),
            (75, [6, 9, 12, 14]),
        ];
        for (spell, expected) in fixed {
            let info = guard.entities.magics.get(&spell).unwrap().clone();
            for (level, want) in expected.iter().enumerate() {
                assert_eq!(magic_power(&mut guard, &info, level as u8), *want,
                    "技能 {spell} {level} 级威力不符 C# MagicInfo.GetPower");
                // GetDamage(base) = (int)((base + power) * multiplier(1.0)) = base + power。
                assert_eq!(magic_damage(&mut guard, &info, level as u8, 7), 7 + *want);
            }
        }

        // 地狱雷光带随机追加：MagicMin/Max 10..30（上界不含）、PowerMin/Max 10..30 → L 级
        // 威力范围 [round(10/4*(L+1))+10, round(29/4*(L+1))+29]。
        let thunder = guard.entities.magics.get(&42).unwrap().clone();
        guard.rng = 0x5EED_1234_5678_9ABC;
        let bounds = [(12, 36), (15, 43), (18, 51), (20, 58)];
        for (level, (lo, hi)) in bounds.into_iter().enumerate() {
            for _ in 0..300 {
                let p = magic_power(&mut guard, &thunder, level as u8);
                assert!((lo..=hi).contains(&p), "地狱雷光 {level} 级威力 {p} 越界 [{lo}, {hi}]");
            }
        }
    }

    #[test]
    fn hellfire_level3_steps_four_cells_on_three_lines() {
        let state = test_shared();
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let rx;
        let damage;
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(40, 40, &[]));
            let mut c = base_character(1, "地狱火", 1, 40, 20, 20);
            c.mp = 1000;
            c.magics.push(learned(35, 3));
            rx = add_character(&mut guard, "hellfire", c, 1, 7);
            for (id, x, y) in [
                (1001u32, 21, 20), (1002, 22, 20), (1003, 23, 20), (1004, 24, 20),
                (1011, 21, 21), (1012, 22, 22), (1021, 21, 19),
            ] {
                guard.world.monsters.insert(id, test_monster(id, x, y, 500, 0));
            }
            guard.time_ms = 5_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 35, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m, ServerMessage::Magic { spell: 35, cast: true, .. })),
            "地狱火施法应回 S.Magic: {msgs:?}");
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic.len(), 3, "3 级地狱火应同时排 3 条线");
            let mut dirs = Vec::new();
            damage = match &guard.pending_magic[0].kind {
                PendingMagicKind::HellFireStep { damage, .. } => *damage,
                other => panic!("应为 HellFireStep，实际 {other:?}"),
            };
            for p in &guard.pending_magic {
                assert_eq!((p.due_ms, p.map.as_str()), (5_500, "0"), "首步延迟 500ms 且绑定地图");
                match &p.kind {
                    PendingMagicKind::HellFireStep {
                        location_x, location_y, dir, remaining, damage: d,
                    } => {
                        assert_eq!((*location_x, *location_y, *remaining), (20, 20, 4));
                        assert_eq!(*d, damage, "三条线共用同一威力");
                        dirs.push(*dir);
                    }
                    other => panic!("应为 HellFireStep，实际 {other:?}"),
                }
            }
            // 顺序：正面、+1、-1（C# HellFire 添加顺序）。
            assert_eq!(dirs, vec![2, 3, 1]);
            assert!(damage > 0);
        }

        // 每步 +100ms：500 首格、600 第二格、700 第三格、800 第四格；之后不再重排。
        let step_expect: [(u64, &[u32]); 4] = [
            (5_500, &[1001, 1011, 1021]),
            (5_600, &[1002, 1012]),
            (5_700, &[1003]),
            (5_800, &[1004]),
        ];
        let mut hit: Vec<u32> = Vec::new();
        for (now, hit_ids) in step_expect {
            hit.extend_from_slice(hit_ids);
            let (mut direct, mut broadcast) = {
                let mut guard = state.lock().unwrap();
                let (d, b) = pump(&mut guard, now);
                (d, b)
            };
            let _ = (&mut direct, &mut broadcast);
            let guard = state.lock().unwrap();
            for id in 1001..=1004u32 {
                let want = if hit.contains(&id) { 500 - damage } else { 500 };
                assert_eq!(guard.world.monsters.get(&id).map(|m| m.hp), Some(want),
                    "t={now} 怪物 {id} 血量不符");
            }
            for id in [1011u32, 1012, 1021] {
                let want = if hit.contains(&id) { 500 - damage } else { 500 };
                assert_eq!(guard.world.monsters.get(&id).map(|m| m.hp), Some(want),
                    "t={now} 怪物 {id} 血量不符");
            }
            let expected_pending = if now < 5_800 { 3 } else { 0 };
            assert_eq!(guard.pending_magic.len(), expected_pending,
                "t={now} 应剩余 {expected_pending} 步");
        }
    }

    #[test]
    fn hellfire_trains_each_step_and_stops_at_invalid_cell() {
        let state = test_shared();
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let rx;
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(40, 40, &[(23, 20)]));
            let mut c = base_character(1, "地狱火训练", 1, 40, 20, 20);
            c.mp = 1000;
            c.magics.push(learned(35, 0));
            rx = add_character(&mut guard, "hf_train", c, 1, 7);
            for (id, x, y) in [(1051u32, 21, 20), (1052, 22, 20), (1053, 24, 20)] {
                guard.world.monsters.insert(id, test_monster(id, x, y, 500, 0));
            }
            guard.time_ms = 5_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 35, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        drain(&rx);
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic.len(), 1, "0 级地狱火只排正面一条线");
        }

        // 第 1 步 (21,20)：命中并训练 +1 次，排下一步 5600。
        let (direct, _) = {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 5_500)
        };
        assert!(direct.iter().any(|(sid, m)| *sid == 1 && matches!(m,
            ServerMessage::MagicLeveled { spell: 35, .. })),
            "第 1 步命中应 LevelMagic：{direct:?}");
        let exp1 = {
            let guard = state.lock().unwrap();
            assert!(guard.world.monsters.get(&1051).unwrap().hp < 500);
            assert_eq!(guard.pending_magic.len(), 1);
            assert_eq!(guard.pending_magic[0].due_ms, 5_600);
            guard.accounts.get("hf_train").unwrap().characters[0].magics[0].experience
        };
        assert!((1..=3).contains(&exp1), "第 1 步经验应为 Random.Next(3)+1：{exp1}");

        // 第 2 步 (22,20)：再命中并训练 +1 次。
        let (direct, _) = {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 5_600)
        };
        assert!(direct.iter().any(|(sid, m)| *sid == 1 && matches!(m,
            ServerMessage::MagicLeveled { spell: 35, .. })),
            "第 2 步命中应再 LevelMagic：{direct:?}");
        let exp2 = {
            let guard = state.lock().unwrap();
            assert!(guard.world.monsters.get(&1052).unwrap().hp < 500);
            assert_eq!(guard.pending_magic.len(), 1);
            assert_eq!(guard.pending_magic[0].due_ms, 5_700);
            guard.accounts.get("hf_train").unwrap().characters[0].magics[0].experience
        };
        assert!(exp2 > exp1, "第 2 步经验应继续累加：{exp1} → {exp2}");

        // 第 3 步落点 (23,20) 是墙：C# `if (!ValidPoint(location)) return;` 直接终止，不重排也不训练。
        let (direct, _) = {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 5_700)
        };
        assert!(!direct.iter().any(|(_, m)| matches!(m, ServerMessage::MagicLeveled { .. })),
            "撞墙终止不应训练：{direct:?}");
        let guard = state.lock().unwrap();
        assert!(guard.pending_magic.is_empty(), "撞墙后不应再重排");
        assert_eq!(guard.world.monsters.get(&1053).unwrap().hp, 500, "墙后的怪不应被命中");
        assert_eq!(
            guard.accounts.get("hf_train").unwrap().characters[0].magics[0].experience,
            exp2,
            "撞墙后经验不再变化",
        );
    }

    #[test]
    fn firebang_and_icestorm_hit_3x3_valid_cells_once_and_honor_target_lock() {
        let state = test_shared();
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let rx;
        let fire_damage;
        {
            let mut guard = state.lock().unwrap();
            // (20,19) 为墙格：C# `if (!cell.Valid) continue;` 必须跳过。
            guard.grid = Some(test_grid(40, 40, &[(20, 19)]));
            let mut c = base_character(1, "爆裂测试", 1, 40, 17, 20);
            c.mp = 2000;
            c.magics.push(learned(38, 0));
            rx = add_character(&mut guard, "firebang", c, 1, 7);
            for (id, x, y) in [
                (1101u32, 19, 19), (1102, 20, 20), (1103, 21, 21),
                (1104, 22, 20), (1105, 20, 19), (1106, 18, 20),
            ] {
                guard.world.monsters.insert(id, test_monster(id, x, y, 500, 0));
            }
            guard.time_ms = 5_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 38, direction: 2, target_id: 0, x: 20, y: 20, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m, ServerMessage::Magic { spell: 38, cast: true, .. })));
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic.len(), 1);
            let p = &guard.pending_magic[0];
            assert_eq!((p.due_ms, p.map.as_str()), (5_500, "0"));
            match &p.kind {
                PendingMagicKind::AreaDamage { x, y, radius, damage, thunder_storm } => {
                    assert_eq!((*x, *y, *radius, *thunder_storm), (20, 20, 1, false));
                    assert!(*damage > 0);
                    fire_damage = *damage;
                }
                other => panic!("应为 AreaDamage，实际 {other:?}"),
            }
        }
        let (direct, broadcast) = {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 5_500)
        };
        {
            let guard = state.lock().unwrap();
            // 3×3 内可走格的 1101/1102/1103 命中；3×3 外的 1104/1106 与墙格 1105 不命中。
            for id in [1101u32, 1102, 1103] {
                assert_eq!(guard.world.monsters.get(&id).map(|m| m.hp), Some(500 - fire_damage),
                    "3×3 内的 {id} 应受伤");
                assert!(broadcast.iter().any(|m| matches!(m,
                    ServerMessage::DamageIndicator { object_id, kind: 0, damage: d }
                        if *object_id == id && *d == fire_damage)),
                    "应广播 {id} 伤害飘字：{broadcast:?}");
            }
            for id in [1104u32, 1105, 1106] {
                assert_eq!(guard.world.monsters.get(&id).map(|m| m.hp), Some(500),
                    "{id} 不应受伤（范围外或墙格）");
            }
        }
        // 多个目标命中只触发一次 LevelMagic。
        let leveled: Vec<_> = direct.iter().filter(|(sid, m)| *sid == 1 && matches!(m,
            ServerMessage::MagicLeveled { spell: 38, .. })).collect();
        assert_eq!(leveled.len(), 1, "多目标命中应只 LevelMagic 一次：{direct:?}");
        let exp1 = match &leveled[0].1 {
            ServerMessage::MagicLeveled { experience, .. } => *experience,
            _ => unreachable!(),
        };
        assert!((1..=3).contains(&exp1), "单次训练经验 Random.Next(3)+1：{exp1}");

        // spellTargetLock=true：以目标当前位置 (25,20) 为中心，而非请求坐标 (17,20)。
        {
            let mut guard = state.lock().unwrap();
            for (id, m) in guard.world.monsters.iter_mut() {
                m.hp = 500;
                let _ = id;
            }
            guard.world.monsters.insert(1110, test_monster(1110, 25, 20, 500, 0));
            guard.world.monsters.insert(1111, test_monster(1111, 26, 20, 500, 0));
            guard.world.monsters.insert(1112, test_monster(1112, 30, 20, 500, 0));
            set_caster_timers(&mut guard, "firebang", 8_000);
            guard.time_ms = 8_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 38, direction: 2, target_id: 1110, x: 17, y: 20, spell_target_lock: true,
        });
        drain(&rx);
        {
            let guard = state.lock().unwrap();
            let p = guard.pending_magic.last().expect("应排入新的爆裂火焰");
            match &p.kind {
                PendingMagicKind::AreaDamage { x, y, .. } => {
                    assert_eq!((*x, *y), (25, 20), "spellTargetLock 应取目标位置");
                }
                other => panic!("应为 AreaDamage，实际 {other:?}"),
            }
        }
        let (_, broadcast) = {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 8_500)
        };
        {
            let guard = state.lock().unwrap();
            assert!(guard.world.monsters.get(&1110).unwrap().hp < 500);
            assert!(guard.world.monsters.get(&1111).unwrap().hp < 500);
            assert_eq!(guard.world.monsters.get(&1112).unwrap().hp, 500, "目标 3×3 外不应受伤");
            assert_eq!(guard.world.monsters.get(&1101).unwrap().hp, 500, "旧落点不应受伤");
            let _ = broadcast;
        }

        // 冰咆哮(46) 走同一 3×3 分支：真实数据威力 14+12L。
        {
            let mut guard = state.lock().unwrap();
            for m in guard.world.monsters.values_mut() { m.hp = 500; }
            let ch = guard.accounts.get_mut("firebang").unwrap().characters.first_mut().unwrap();
            ch.magics.push(learned(46, 0));
            ch.mp = 2000;
            guard.time_ms = 11_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 46, direction: 2, target_id: 0, x: 20, y: 20, spell_target_lock: false,
        });
        drain(&rx);
        let ice_damage = {
            let guard = state.lock().unwrap();
            let p = guard.pending_magic.last().expect("应排入冰咆哮");
            assert_eq!(p.due_ms, 11_500);
            match &p.kind {
                PendingMagicKind::AreaDamage { x, y, radius, damage, thunder_storm } => {
                    assert_eq!((*x, *y, *radius, *thunder_storm), (20, 20, 1, false));
                    assert!(*damage > 0);
                    *damage
                }
                other => panic!("应为 AreaDamage，实际 {other:?}"),
            }
        };
        {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 11_500);
        }
        {
            let guard = state.lock().unwrap();
            for id in [1101u32, 1102, 1103] {
                assert_eq!(guard.world.monsters.get(&id).unwrap().hp, 500 - ice_damage,
                    "冰咆哮应命中 3×3 内的 {id}");
            }
            for id in [1104u32, 1105, 1106] {
                assert_eq!(guard.world.monsters.get(&id).unwrap().hp, 500,
                    "冰咆哮不应命中 {id}");
            }
        }
        let _ = rx;
    }

    #[test]
    fn lightning_hits_first_attack_target_per_cell_along_six_cells() {
        let state = test_shared();
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let rx;
        let damage;
        {
            let mut guard = state.lock().unwrap();
            // (12,10) 为墙格：`!ValidPoint` → continue（仍继续前进），该格怪物不受伤。
            guard.grid = Some(test_grid(40, 40, &[(12, 10)]));
            let mut c = base_character(1, "疾光测试", 1, 40, 10, 10);
            c.mp = 2000;
            c.magics.push(learned(40, 0));
            rx = add_character(&mut guard, "lightning", c, 1, 7);
            guard.world.monsters.insert(1201, test_monster(1201, 11, 10, 500, 0));
            guard.world.monsters.insert(1202, test_monster(1202, 11, 10, 500, 0));
            guard.world.monsters.insert(1203, test_monster(1203, 12, 10, 500, 0));
            guard.world.monsters.insert(1204, test_monster(1204, 13, 10, 500, 0));
            // (14,10)：低 ObjectID 的是施法者自己的宝宝（不可攻击），应跳过并命中后面的 1209。
            let mut pet = test_monster(1208, 14, 10, 500, 0);
            pet.is_pet = true;
            pet.owner_session = Some(1);
            guard.world.monsters.insert(1208, pet);
            guard.world.monsters.insert(1209, test_monster(1209, 14, 10, 500, 0));
            guard.world.monsters.insert(1205, test_monster(1205, 16, 10, 500, 0));
            guard.world.monsters.insert(1206, test_monster(1206, 17, 10, 500, 0));
            guard.time_ms = 5_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 40, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        drain(&rx);
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic.len(), 1);
            let p = &guard.pending_magic[0];
            assert_eq!(p.due_ms, 5_500);
            match &p.kind {
                PendingMagicKind::LineDamage { x, y, dir, steps, damage: d } => {
                    assert_eq!((*x, *y, *dir, *steps), (10, 10, 2, 6));
                    assert!(*d > 0);
                    damage = *d;
                }
                other => panic!("应为 LineDamage，实际 {other:?}"),
            }
        }
        let (direct, _) = {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 5_500)
        };
        {
            let guard = state.lock().unwrap();
            // 每格只打第一个可攻击目标：1201 命中、同格 1202 不中；1208 宝宝跳过、1209 命中。
            for id in [1201u32, 1204, 1209, 1205] {
                assert_eq!(guard.world.monsters.get(&id).map(|m| m.hp), Some(500 - damage),
                    "疾光电影应命中 {id}");
            }
            for id in [1202u32, 1203, 1208, 1206] {
                assert_eq!(guard.world.monsters.get(&id).map(|m| m.hp), Some(500),
                    "疾光电影不应命中 {id}");
            }
        }
        assert!(direct.iter().any(|(sid, m)| *sid == 1 && matches!(m,
            ServerMessage::MagicLeveled { spell: 40, experience, .. } if (1..=3).contains(experience))),
            "直线命中应只 LevelMagic 一次：{direct:?}");
    }

    #[test]
    fn thunder_storm_and_flame_field_hit_5x5_and_undead_rules() {
        let state = test_shared();
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let rx;
        let storm_damage;
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(40, 40, &[(19, 20)]));
            let mut c = base_character(1, "雷光测试", 1, 40, 20, 20);
            c.mp = 3000;
            c.magics.push(learned(42, 0));
            rx = add_character(&mut guard, "thunder", c, 1, 7);
            guard.world.monsters.insert(1301, test_monster(1301, 20, 22, 500, 0));
            let mut undead = test_monster(1302, 18, 20, 500, 0);
            undead.undead = true;
            guard.world.monsters.insert(1302, undead);
            guard.world.monsters.insert(1303, test_monster(1303, 23, 20, 500, 0));
            guard.world.monsters.insert(1304, test_monster(1304, 19, 20, 500, 0));
            guard.world.monsters.insert(1305, test_monster(1305, 21, 21, 500, 0));
            guard.time_ms = 5_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 42, direction: 0, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        drain(&rx);
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic.len(), 1);
            let p = &guard.pending_magic[0];
            assert_eq!(p.due_ms, 5_500);
            match &p.kind {
                PendingMagicKind::AreaDamage { x, y, radius, damage, thunder_storm } => {
                    assert_eq!((*x, *y, *radius, *thunder_storm), (20, 20, 2, true));
                    assert!(*damage >= 10, "伤害/10 应大于 0：{damage}");
                    storm_damage = *damage;
                }
                other => panic!("应为 AreaDamage，实际 {other:?}"),
            }
        }
        let (direct, _) = {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 5_500)
        };
        {
            let guard = state.lock().unwrap();
            let reduced = storm_damage / 10;
            assert!(reduced > 0, "测试前提：非不死系伤害/10 应 > 0");
            // 非不死系（1301 下 2 格、1305 斜角）伤害 /10；不死系 1302 全额。
            assert_eq!(guard.world.monsters.get(&1301).unwrap().hp, 500 - reduced);
            assert_eq!(guard.world.monsters.get(&1305).unwrap().hp, 500 - reduced);
            assert_eq!(guard.world.monsters.get(&1302).unwrap().hp, 500 - storm_damage);
            // 5×5 外 1303 与墙格 1304 不受伤。
            assert_eq!(guard.world.monsters.get(&1303).unwrap().hp, 500);
            assert_eq!(guard.world.monsters.get(&1304).unwrap().hp, 500);
        }
        assert!(direct.iter().any(|(sid, m)| *sid == 1 && matches!(m,
            ServerMessage::MagicLeveled { spell: 42, .. })),
            "地狱雷光命中应训练：{direct:?}");

        // 火龙气焰(49)：同样 5×5，但不做 Undead 判定，非不死系也全额伤害；SpellTime+2500。
        let flame_damage;
        {
            let mut guard = state.lock().unwrap();
            for m in guard.world.monsters.values_mut() { m.hp = 500; }
            let ch = guard.accounts.get_mut("thunder").unwrap().characters.first_mut().unwrap();
            ch.magics.push(learned(49, 0));
            ch.mp = 3000;
            guard.time_ms = 8_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 49, direction: 0, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        drain(&rx);
        {
            let guard = state.lock().unwrap();
            let p = guard.pending_magic.last().expect("应排入火龙气焰");
            assert_eq!(p.due_ms, 8_500);
            match &p.kind {
                PendingMagicKind::AreaDamage { x, y, radius, damage, thunder_storm } => {
                    assert_eq!((*x, *y, *radius, *thunder_storm), (20, 20, 2, false));
                    assert!(*damage > 0);
                    flame_damage = *damage;
                }
                other => panic!("应为 AreaDamage，实际 {other:?}"),
            }
            let ch = guard.accounts.get("thunder").unwrap().characters.first().unwrap();
            assert_eq!(ch.spell_time_ms, 8_000 + FLAME_FIELD_SPELL_DELAY,
                "火龙气焰 SpellTime 应 +2500");
        }
        {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 8_500);
        }
        {
            let guard = state.lock().unwrap();
            for id in [1301u32, 1302, 1305] {
                assert_eq!(guard.world.monsters.get(&id).unwrap().hp, 500 - flame_damage,
                    "火龙气焰应全额命中 {id}（含不死/非不死）");
            }
            assert_eq!(guard.world.monsters.get(&1303).unwrap().hp, 500);
            assert_eq!(guard.world.monsters.get(&1304).unwrap().hp, 500);
            assert!(guard.pending_magic.is_empty(), "5×5 一次结算，不重排");
        }
    }

    #[test]
    fn mass_healing_accumulates_area_heal_and_target_lock_fallback() {
        let state = test_shared();
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let (rx, rx_b);
        let amount;
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(40, 40, &[(19, 20)]));
            let mut c = base_character(1, "群疗施法", 1, 40, 20, 20);
            c.hp = 10;
            c.mp = 3000;
            c.magics.push(learned(75, 0));
            rx = add_character(&mut guard, "mh_a", c, 1, 7);
            let mut b = base_character(1, "群疗队友", 1, 40, 21, 20);
            b.hp = 10;
            rx_b = add_character(&mut guard, "mh_b", b, 2, 8);
            let mut c_out = base_character(1, "范围外", 1, 40, 22, 20);
            c_out.hp = 10;
            let _ = add_character(&mut guard, "mh_c", c_out, 3, 9);
            let mut d_full = base_character(1, "满血", 1, 40, 21, 21);
            d_full.hp = 100_000;
            let _ = add_character(&mut guard, "mh_d", d_full, 4, 10);
            let mut e_wall = base_character(1, "墙格", 1, 40, 19, 20);
            e_wall.hp = 10;
            let _ = add_character(&mut guard, "mh_e", e_wall, 5, 11);
            guard.world.monsters.insert(1401, test_monster(1401, 20, 20, 100, 0));
            guard.time_ms = 5_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 75, direction: 0, target_id: 0, x: 20, y: 20, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m, ServerMessage::Magic { spell: 75, cast: true, .. })));
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic.len(), 1);
            let p = &guard.pending_magic[0];
            assert_eq!(p.due_ms, 5_500);
            match &p.kind {
                PendingMagicKind::AreaHeal { x, y, amount: a } => {
                    assert_eq!((*x, *y), (20, 20));
                    // 法师 SC = 0，威力 = round(10/4*1)+4 = 6，倍率 1.0。
                    assert_eq!(*a, 6, "0 级群体治疗术 value = 6");
                    amount = *a;
                }
                other => panic!("应为 AreaHeal，实际 {other:?}"),
            }
        }
        let (direct, _) = {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 5_500)
        };
        {
            let guard = state.lock().unwrap();
            // 等级 40：inc = 40/10 + 6/10 = 4，阈值 5+4=9 ≥ 6 → 一次结算 6 点并清空 HealAmount。
            for (acc, want_hp) in [("mh_a", 16), ("mh_b", 16), ("mh_c", 10), ("mh_d", 100_000), ("mh_e", 10)] {
                let ch = guard.accounts.get(acc).unwrap().characters.first().unwrap();
                assert_eq!(ch.hp, want_hp, "{acc} 血量不符");
                assert_eq!(ch.heal_amount, 0, "{acc} HealAmount 应结算完");
            }
            assert!(direct.iter().any(|(sid, m)| *sid == 1 && matches!(m,
                ServerMessage::HealthChanged { hp: 16, .. })), "施法者应收到回血：{direct:?}");
            assert!(direct.iter().any(|(sid, m)| *sid == 2 && matches!(m,
                ServerMessage::HealthChanged { hp: 16, .. })), "旁侧队友应收到回血：{direct:?}");
            let leveled = direct.iter().filter(|(sid, m)| *sid == 1 && matches!(m,
                ServerMessage::MagicLeveled { spell: 75, .. })).count();
            assert_eq!(leveled, 1, "群疗多目标应只 LevelMagic 一次：{direct:?}");
            let exp = guard.accounts.get("mh_a").unwrap().characters[0]
                .magics.iter().find(|m| m.spell == 75).unwrap().experience;
            assert!((1..=3).contains(&exp), "群疗训练经验 Random.Next(3)+1：{exp}");
        }

        // spellTargetLock=true 且目标存在：以目标位置 (20,20) 为中心（请求坐标故意给 (20,25)）。
        {
            let mut guard = state.lock().unwrap();
            guard.time_ms = 8_000;
            set_caster_timers(&mut guard, "mh_a", 8_000);
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 75, direction: 0, target_id: 1401, x: 20, y: 25, spell_target_lock: true,
        });
        drain(&rx);
        {
            let guard = state.lock().unwrap();
            match &guard.pending_magic.last().unwrap().kind {
                PendingMagicKind::AreaHeal { x, y, .. } => assert_eq!((*x, *y), (20, 20)),
                other => panic!("应为 AreaHeal，实际 {other:?}"),
            }
        }
        {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 8_500);
        }

        // spellTargetLock=true 但目标为空：退回请求坐标 (21,20)。
        {
            let mut guard = state.lock().unwrap();
            guard.time_ms = 11_000;
            set_caster_timers(&mut guard, "mh_a", 11_000);
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 75, direction: 0, target_id: 0, x: 21, y: 20, spell_target_lock: true,
        });
        drain(&rx);
        {
            let guard = state.lock().unwrap();
            match &guard.pending_magic.last().unwrap().kind {
                PendingMagicKind::AreaHeal { x, y, .. } => {
                    assert_eq!((*x, *y), (21, 20), "无目标时退回请求坐标");
                }
                other => panic!("应为 AreaHeal，实际 {other:?}"),
            }
        }
        let _ = (rx_b, amount);
    }

    #[test]
    fn round_half_even_matches_dotnet_math_round() {
        // .NET Math.Round 默认银行家舍入：.5 取偶。
        assert_eq!(round_half_even(0.5), 0);
        assert_eq!(round_half_even(1.5), 2);
        assert_eq!(round_half_even(2.5), 2);
        assert_eq!(round_half_even(3.5), 4);
        assert_eq!(round_half_even(2.4), 2);
        assert_eq!(round_half_even(2.6), 3);
        assert_eq!(round_half_even(-0.5), 0);
        assert_eq!(round_half_even(-1.5), -2);
        assert_eq!(round_half_even(-2.5), -2);
    }

    #[test]
    fn real_magic_info_power_and_damage_follow_csharp_formula() {
        let mut guard = test_guard();
        // 真实 GameData.db：火球术 31 的固定数值（MagicInfo.GetPower 无随机项）。
        let fireball = guard.entities.magics.get(&31).cloned().expect("火球术 31 应在真实数据");
        assert_eq!((fireball.base_cost, fireball.level_cost, fireball.delay), (3, 2, 1800));
        assert_eq!((fireball.magic_min, fireball.magic_add), (8, 0));
        assert_eq!((fireball.power_min, fireball.power_add), (2, 0));
        assert_eq!((fireball.mult_base, fireball.mult_add, fireball.range), (1.0, 0.0, 9));
        for (level, expected_power) in [(0u8, 4), (1, 6), (2, 8), (3, 10)] {
            assert_eq!(magic_power(&mut guard, &fireball, level), expected_power,
                "GetPower = round(8/4*(L+1)+2)");
            assert_eq!(magic_damage(&mut guard, &fireball, level, 10), 10 + expected_power);
        }

        // 治愈术 61：MPower 14、DefPower 0、难度倍率 1.0。
        let healing = guard.entities.magics.get(&61).cloned().expect("治愈术 61 应在真实数据");
        assert_eq!((healing.magic_min, healing.magic_add, healing.power_min), (14, 0, 0));
        assert_eq!(magic_power(&mut guard, &healing, 0), round_half_even(3.5));
        assert_eq!(magic_power(&mut guard, &healing, 1), 7);

        // 雷电术 36：MPower 带 +20 随机项 → 取值范围 [Base, Base+Bonus)。
        let thunder = guard.entities.magics.get(&36).cloned().expect("雷电术 36 应在真实数据");
        assert_eq!((thunder.magic_min, thunder.magic_add, thunder.power_min), (8, 20, 9));
        guard.rng = 0x1234_5678_9ABC_DEF0;
        for _ in 0..200 {
            let p = magic_power(&mut guard, &thunder, 2);
            // round((8..28)/4*3 + 9) → [15, 29]
            assert!((15..=29).contains(&p), "雷电术 2 级威力越界：{p}");
        }

        // 倍率随等级线性变化：mult_base + mult_add * Level，(int) 截断。
        let mut custom = fireball.clone();
        custom.magic_min = 6;
        custom.magic_add = 0;
        custom.power_min = 0;
        custom.mult_base = 1.0;
        custom.mult_add = 0.5;
        let power1 = magic_power(&mut guard, &custom, 1);
        assert_eq!(power1, 3, "round(6/4*2+0)=3");
        assert_eq!(magic_damage(&mut guard, &custom, 1, 4), ((4 + 3) as f32 * 1.5) as i32);
    }

    #[test]
    fn magic_cost_applies_teleport_and_mana_penalties_and_plague_override() {
        let guard = test_guard();
        let fireball = guard.entities.magics.get(&31).expect("火球术 31");
        let teleport = guard.entities.magics.get(&37).expect("瞬息移动 37");
        let plague = guard.entities.magics.get(&82).expect("瘟疫术 82");
        let mut stats = CharacterDerived::default();
        assert_eq!(magic_cost(fireball, 0, 31, &stats), 3);
        assert_eq!(magic_cost(fireball, 2, 31, &stats), 3 + 2 * 2);

        stats.teleport_mana_penalty_percent = 50;
        // 非传送类技能不吃 TeleportManaPenaltyPercent（C# HumanObject.MagicCost）。
        assert_eq!(magic_cost(fireball, 1, 31, &stats), 5);
        assert_eq!(magic_cost(teleport, 1, 37, &stats), 13 + (13 * 50) / 100);
        // Blink(151) / StormEscape(55) 也计入传送惩罚。
        let mut blink = teleport.clone();
        blink.base_cost = 10;
        blink.level_cost = 0;
        assert_eq!(magic_cost(&blink, 0, 151, &stats), 15);
        assert_eq!(magic_cost(&blink, 0, 55, &stats), 15);
        assert_eq!(magic_cost(&blink, 0, 37, &stats), 15);

        stats.mana_penalty_percent = 10;
        // 先算传送惩罚，再叠全技能蓝耗惩罚（19 → 19 + 19*10/100 = 20）。
        assert_eq!(magic_cost(teleport, 1, 37, &stats), 19 + (19 * 10) / 100);

        // Plague(82)：最终直接取 MaxSC + MinSC，覆盖前面的惩罚累计。
        stats.min_sc = 10;
        stats.max_sc = 30;
        assert_eq!(magic_cost(plague, 1, 82, &stats), 40);
        assert_eq!(magic_cost(plague, 3, 82, &stats), 40, "Plague 与技能等级无关");
    }

    #[test]
    fn attack_and_defence_power_follow_csharp_luck_and_bounds() {
        let mut guard = test_guard();
        guard.rng = 0x0BAD_5EED_1234_5678;
        for _ in 0..200 {
            let attack = get_attack_power(&mut guard, 3, 9, 0);
            assert!((3..=9).contains(&attack), "普攻应在闭区间内：{attack}");
            let defence = get_defence_power(&mut guard, 1, 4);
            assert!((1..=4).contains(&defence), "防御应在闭区间内：{defence}");
        }
        assert_eq!(get_defence_power(&mut guard, 0, 0), 0);
        // min > max 时按 C# 取 max = min。
        assert_eq!(get_attack_power(&mut guard, 12, 5, 0), 12);
        // min < 0 时归零。
        assert_eq!(get_attack_power(&mut guard, -5, -1, 0), 0);
        // 高幸运：Luck > Random.Next(MaxLuck) 必成立 → 取上限。
        for _ in 0..50 {
            assert_eq!(get_attack_power(&mut guard, 2, 6, 100), 6);
        }
        // 负幸运：Luck < -Random.Next(MaxLuck) 必成立 → 取下限。
        for _ in 0..50 {
            assert_eq!(get_attack_power(&mut guard, 2, 6, -100), 2);
        }
    }

    #[test]
    fn magic_resist_mac_and_critical_follow_csharp_weights() {
        let mut guard = test_guard();
        guard.rng = 0x1111_2222_3333_4444;
        assert_eq!(guard.magic_resist_weight, 10);
        assert_eq!(guard.critical_rate_weight, 5);
        assert_eq!(guard.critical_damage_weight, 50);
        for _ in 0..50 {
            assert_eq!(mac_armour(&mut guard, 0, 0, 0), Some(0));
            assert_eq!(mac_armour(&mut guard, 0, 2, 2), Some(2));
            // MagicResist 100 远超权重 10：Random.Next(10) < 100 恒成立 → 必闪避。
            assert_eq!(mac_armour(&mut guard, 100, 5, 5), None);
        }
        assert_eq!(mac_armour(&mut guard, 0, 3, 7).map(|v| (3..=7).contains(&v)), Some(true));

        // CriticalRate 0 → 不暴击。
        assert_eq!(roll_critical(&mut guard, 0, 50, 30), (30, false));
        // CriticalRate 100：100*5 > Random.Next(100) 恒成立 → 必暴击。
        // 公式：damage + floor(damage * ((CriticalDamage / CriticalDamageWeight) * 10))
        assert_eq!(roll_critical(&mut guard, 100, 50, 10), (110, true));
        assert_eq!(roll_critical(&mut guard, 100, 25, 10), (60, true));
        assert_eq!(roll_critical(&mut guard, 100, 75, 10), (160, true));
        assert_eq!(roll_critical(&mut guard, 100, 50, 0), (0, true));
    }

    #[test]
    fn level_magic_messages_follow_csharp_thresholds_and_max_level() {
        let mut guard = test_guard();
        let c = base_character(1, "升级测试", 1, 6, 288, 616);
        add_character(&mut guard, "lv", c, 1, 7);
        {
            let ch = guard.accounts.get_mut("lv").unwrap().characters.first_mut().unwrap();
            ch.magics.push(learned(31, 0));
        }
        // 角色等级 6 < MagicInfo.Level1(7)：直接返回，不涨经验、不发包。
        let msgs = level_magic_msgs(&mut guard, "lv", 1, 7, 31);
        assert!(msgs.is_empty(), "等级不足不应发任何升级包");
        let ch = guard.accounts.get("lv").unwrap().characters.first().unwrap();
        assert_eq!(ch.magics[0].experience, 0);

        // 角色等级 10：0 级技能 exp=199，加 Random.Next(3)+1 后 ≥ Need1(200) 升到 1 级。
        {
            let ch = guard.accounts.get_mut("lv").unwrap().characters.first_mut().unwrap();
            ch.level = 10;
            ch.magics[0].experience = 199;
        }
        let msgs = level_magic_msgs(&mut guard, "lv", 1, 7, 31);
        let ch = guard.accounts.get("lv").unwrap().characters.first().unwrap();
        let magic = &ch.magics[0];
        assert_eq!(magic.level, 1, "经验达到 Need1 应升到 1 级");
        // 升级后经验 = 199 + roll - Need1(200)，roll ∈ 1..=3 → 0..=2
        assert!((0..=2).contains(&magic.experience), "升级后经验应为余量：{}", magic.experience);
        assert_eq!(msgs.len(), 2, "升级应发 MagicDelay + MagicLeveled：{msgs:?}");
        match (&msgs[0], &msgs[1]) {
            (ServerMessage::MagicDelay { object_id, spell, delay },
             ServerMessage::MagicLeveled { object_id: oid2, spell: sp2, level, experience }) => {
                assert_eq!((*object_id, *spell, *delay), (7, 31, 1800));
                assert_eq!((*oid2, *sp2, *level, *experience), (7, 31, 1, magic.experience));
            }
            other => panic!("升级包顺序/类型不符 C# LevelMagic：{other:?}"),
        }

        // 未升级：只发 MagicLeveled，不发 MagicDelay。
        {
            let ch = guard.accounts.get_mut("lv").unwrap().characters.first_mut().unwrap();
            ch.magics[0].experience = 0;
        }
        let msgs = level_magic_msgs(&mut guard, "lv", 1, 7, 31);
        assert_eq!(msgs.len(), 1, "未升级只发 MagicLeveled：{msgs:?}");
        match &msgs[0] {
            ServerMessage::MagicLeveled { level: 1, experience, .. } => {
                assert!((1..=3).contains(experience), "exp = Random.Next(3)+1：{experience}");
            }
            other => panic!("期望 MagicLeveled，收到 {other:?}"),
        }

        // 1 → 2 级需要角色等级 9、Need2 350；2 → 3 级需要角色等级 11、Need3 700 且经验清零。
        {
            let ch = guard.accounts.get_mut("lv").unwrap().characters.first_mut().unwrap();
            ch.level = 11;
            ch.magics[0].level = 2;
            ch.magics[0].experience = 699;
        }
        let msgs = level_magic_msgs(&mut guard, "lv", 1, 7, 31);
        let ch = guard.accounts.get("lv").unwrap().characters.first().unwrap();
        assert_eq!((ch.magics[0].level, ch.magics[0].experience), (3, 0), "升 3 级后经验归零");
        assert!(matches!(msgs[0], ServerMessage::MagicDelay { delay: 1800, .. }));
        assert!(matches!(msgs[1], ServerMessage::MagicLeveled { level: 3, experience: 0, .. }));

        // 3 级已满：直接返回，不发包也不涨经验。
        let msgs = level_magic_msgs(&mut guard, "lv", 1, 7, 31);
        assert!(msgs.is_empty(), "3 级技能不再累积经验");
        let ch = guard.accounts.get("lv").unwrap().characters.first().unwrap();
        assert_eq!(ch.magics[0].experience, 0);

        // ushort 溢出按 C# unchecked 回绕（65535 + roll → 0..2），不触发升级。
        {
            let ch = guard.accounts.get_mut("lv").unwrap().characters.first_mut().unwrap();
            ch.magics[0].level = 0;
            ch.magics[0].experience = 65535;
        }
        let _ = level_magic_msgs(&mut guard, "lv", 1, 7, 31);
        let ch = guard.accounts.get("lv").unwrap().characters.first().unwrap();
        assert_eq!(ch.magics[0].level, 0, "回绕后经验不足以升级");
        assert!((0..=2).contains(&ch.magics[0].experience));
    }

    #[test]
    fn skill_gain_multiplier_scales_magic_experience_like_csharp() {
        let mut guard = test_guard();
        let c = base_character(1, "修炼倍率", 1, 10, 288, 616);
        add_character(&mut guard, "lv", c, 1, 7);
        {
            let ch = guard.accounts.get_mut("lv").unwrap().characters.first_mut().unwrap();
            ch.magics.push(learned(31, 0));
            // `BuffType.Skill`（行会技能 Buff）：SkillGainMultiplier +2 → 基础 1 + 2 = 3。
            ch.buffs.push(crate::state::CharacterBuff {
                buff_type: rustcrystal_common::data::buff_type::SKILL,
                object_id: 7, expire_time_ms: i64::MAX, infinite: true, paused: false,
                caster_name: "行会".into(), caster_object_id: 0,
                stats: vec![(rustcrystal_common::data::stat::SKILL_GAIN_MULTIPLIER, 2)],
                values: Vec::new(), flag_for_removal: false,
                last_time_ms: 0, next_time_ms: 0,
            });
        }
        // exp = roll(1..=3) × 3 → 3/6/9（Need1=200 不会升级，只发 MagicLeveled）。
        for _ in 0..6 {
            {
                let ch = guard.accounts.get_mut("lv").unwrap().characters.first_mut().unwrap();
                ch.magics[0].experience = 0;
            }
            let msgs = level_magic_msgs(&mut guard, "lv", 1, 7, 31);
            assert_eq!(msgs.len(), 1, "倍率下不升级只发 MagicLeveled：{msgs:?}");
            let ch = guard.accounts.get("lv").unwrap().characters.first().unwrap();
            assert!((3..=9).contains(&ch.magics[0].experience) && ch.magics[0].experience % 3 == 0,
                "技能经验应为 roll×3：{}", ch.magics[0].experience);
        }

        // 佩戴「特殊_技能」物品（C# 技巧项链 `SpecialItemMode.Skill`）：基础倍率置 3，
        // 叠加 Buff +2 → 5 → exp ∈ {5,10,15}。
        std::sync::Arc::make_mut(&mut guard.entities).items.insert(999, rustcrystal_common::data::ItemInfo {
            id: 999, name: "技巧项链".into(),
            special_item_mode: rustcrystal_common::data::special_item_mode::SKILL,
            ..Default::default()
        });
        {
            let ch = guard.accounts.get_mut("lv").unwrap().characters.first_mut().unwrap();
            ch.equipment[2] = Some(crate::state::CharacterItem {
                unique_id: 555, item_index: 999, count: 1, ..Default::default()
            });
        }
        for _ in 0..6 {
            {
                let ch = guard.accounts.get_mut("lv").unwrap().characters.first_mut().unwrap();
                ch.magics[0].experience = 0;
            }
            let _ = level_magic_msgs(&mut guard, "lv", 1, 7, 31);
            let ch = guard.accounts.get("lv").unwrap().characters.first().unwrap();
            assert!((5..=15).contains(&ch.magics[0].experience) && ch.magics[0].experience % 5 == 0,
                "佩戴特殊_技能物品后经验应为 roll×5：{}", ch.magics[0].experience);
        }

        // 满级角色 exp 先置 255 再乘倍率：C# unchecked byte 回绕 255×5(项链3+Buff2)=1275 → 251，
        // 251 ≥ Need1(200) 升级，余量 251-200=51。
        {
            let ch = guard.accounts.get_mut("lv").unwrap().characters.first_mut().unwrap();
            ch.level = u16::MAX;
            ch.magics[0].experience = 0;
        }
        let _ = level_magic_msgs(&mut guard, "lv", 1, 7, 31);
        let ch = guard.accounts.get("lv").unwrap().characters.first().unwrap();
        assert_eq!((ch.magics[0].level, ch.magics[0].experience), (1, 51),
            "255×5 回绕为 251，升级后余 51：{:?}",
            (ch.magics[0].level, ch.magics[0].experience));
    }

    #[test]
    fn magic_key_updates_binding_and_clears_previous_occupant() {
        let state = test_shared();
        let rx;
        {
            let mut guard = state.lock().unwrap();
            let mut c = base_character(1, "快捷键", 1, 10, 288, 616);
            c.magics.push(CharacterMagic { spell: 31, level: 1, experience: 0, key: 1, cast_time_ms: 0 });
            c.magics.push(CharacterMagic { spell: 32, level: 1, experience: 0, key: 2, cast_time_ms: 0 });
            rx = add_character(&mut guard, "mk", c, 1, 7);
        }
        // 把 32 绑到 F1：31 原本占用 F1 → 清 0；32 的旧键 2 不保留。
        set_magic_key(&state, 1, 32, 1, 2);
        {
            let guard = state.lock().unwrap();
            let c = guard.accounts.get("mk").unwrap().characters.first().unwrap();
            assert_eq!(c.magics.iter().find(|m| m.spell == 32).unwrap().key, 1);
            assert_eq!(c.magics.iter().find(|m| m.spell == 31).unwrap().key, 0, "原占用键位的技能应清 0");
        }
        // Key/OldKey > 16 视为英雄快捷键：忽略。
        set_magic_key(&state, 1, 31, 17, 0);
        set_magic_key(&state, 1, 31, 1, 20);
        {
            let guard = state.lock().unwrap();
            let c = guard.accounts.get("mk").unwrap().characters.first().unwrap();
            assert_eq!(c.magics.iter().find(|m| m.spell == 31).unwrap().key, 0);
            assert_eq!(c.magics.iter().find(|m| m.spell == 32).unwrap().key, 1);
        }
        drop(rx);
        drop(state);
        let _ = std::fs::remove_file(PathBuf::from("target").join("rustcrystal-magic-test-accounts.txt"));
    }

    #[test]
    fn soul_fireball_consumes_equipped_amulet_and_requires_valid_target() {
        let state = test_shared();
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let rx;
        let amulet_id;
        let equipped_uid;
        {
            let mut guard = state.lock().unwrap();
            let mut c = base_character(1, "道术测试", 2, 20, 288, 616);
            c.magics.push(learned(64, 1));
            rx = add_character(&mut guard, "tao", c, 1, 7);
            guard.grid = guard.grid_for_map("0");
            let grid = guard.grid.clone().unwrap();
            assert!(grid.is_walkable(289, 616), "相邻目标格应可走");
            amulet_id = guard.entities.items.values()
                .find(|i| i.kind == 8 && i.shape == 0).map(|i| i.id)
                .expect("真实物品表应含 Shape=0 的护身符");
            let equipped = guard.make_item(amulet_id, 2).unwrap();
            equipped_uid = equipped.unique_id;
            let belt = guard.make_item(amulet_id, 5).unwrap();
            {
                let ch = guard.accounts.get_mut("tao").unwrap().characters.first_mut().unwrap();
                ch.equipment[9] = Some(equipped); // 护身符栏
                ch.inventory[4] = Some(belt);     // 腰带格（C# GetAmulet 不读这里）
            }
            guard.world.monsters.insert(900, test_monster(900, 289, 616, 100, 0));
            guard.time_ms = 5_000;
        }

        // 1. 装备栏有护身符、目标合法 → cast=true，扣符，入延时结算队列。
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 64, direction: 2, target_id: 900, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 64, target_id: 900, cast: true, level: 1, .. })),
            "应回 S.Magic{{spell:64,cast:true,target:900}}：{msgs:?}");
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::DeleteItem { unique_id, count: 1 } if *unique_id == equipped_uid)),
            "应下发 S.DeleteItem 扣 1 个护身符：{msgs:?}");
        {
            let guard = state.lock().unwrap();
            let ch = guard.accounts.get("tao").unwrap().characters.first().unwrap();
            assert_eq!(ch.equipment[9].as_ref().unwrap().count, 1, "装备栏护身符应扣 1");
            assert_eq!(ch.inventory[4].as_ref().unwrap().count, 5, "腰带护身符不应被消耗");
            assert_eq!(ch.mp, 200 - 4, "灵魂火符 1 级蓝耗 = 3 + 1*1");
            assert_eq!(ch.spell_time_ms, 5_000 + 1_800);
            assert_eq!(ch.action_time_ms, 5_000 + 600);
            assert_eq!(ch.attack_time_ms, 5_000 + 600);
            assert_eq!(guard.pending_magic.len(), 1);
            let pending = &guard.pending_magic[0];
            assert_eq!(pending.due_ms, 5_000 + 50 + 500, "延迟 = MaxDistance*50+500");
            let derived = guard.derived_stats(ch);
            match &pending.kind {
                PendingMagicKind::SingleDamage { target, target_x, target_y, damage } => {
                    assert_eq!(*target, MagicTargetRef::Monster(900));
                    assert_eq!((*target_x, *target_y), (289, 616));
                    // SC 攻击力 [MinSC, MaxSC] + 威力 round(8/4*(1+1)+3)=7，倍率 1.0。
                    assert!(*damage >= derived.min_sc + 7 && *damage <= derived.max_sc + 7,
                        "伤害应在 [MinSC+7, MaxSC+7] 内，实际 {damage}");
                }
                other => panic!("应生成 SingleDamage 延时结算，实际 {other:?}"),
            }
        }

        // 2. 目标非法（target_id=0）但装备栏仍有护身符 → cast=true、targetID=0、不扣符。
        {
            let mut guard = state.lock().unwrap();
            let one = guard.make_item(amulet_id, 1).unwrap();
            let ch = guard.accounts.get_mut("tao").unwrap().characters.first_mut().unwrap();
            ch.equipment[9] = Some(one);
            guard.time_ms = 5_000 + 2_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 64, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 64, target_id: 0, cast: true, .. })),
            "有符但目标非法应 cast=true 且 targetID=0：{msgs:?}");
        assert!(!msgs.iter().any(|m| matches!(m, ServerMessage::DeleteItem { .. })),
            "目标非法不应扣护身符：{msgs:?}");
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic.len(), 1, "目标非法不应新增延时结算");
            let ch = guard.accounts.get("tao").unwrap().characters.first().unwrap();
            assert_eq!(ch.equipment[9].as_ref().unwrap().count, 1);
        }

        // 3. 装备栏无护身符 → cast=false、targetID=0、不扣任何物品。
        {
            let mut guard = state.lock().unwrap();
            let ch = guard.accounts.get_mut("tao").unwrap().characters.first_mut().unwrap();
            ch.equipment[9] = None;
            guard.time_ms = 5_000 + 4_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 64, direction: 2, target_id: 900, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 64, target_id: 0, cast: false, .. })),
            "无护身符应 cast=false 且 targetID=0：{msgs:?}");
        assert!(!msgs.iter().any(|m| matches!(m, ServerMessage::DeleteItem { .. })));
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic.len(), 1);
            let ch = guard.accounts.get("tao").unwrap().characters.first().unwrap();
            assert_eq!(ch.inventory[4].as_ref().unwrap().count, 5,
                "腰带里的护身符不会被 GetAmulet 取用");
        }
        drop(state);
        let _ = std::fs::remove_file(PathBuf::from("target").join("rustcrystal-magic-test-accounts.txt"));
    }

    #[test]
    fn healing_accumulates_heal_amount_and_regens_over_time() {
        let state = test_shared();
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let rx;
        {
            let mut guard = state.lock().unwrap();
            let mut c = base_character(1, "治愈测试", 2, 20, 288, 616);
            c.hp = 50;
            c.magics.push(learned(61, 1));
            rx = add_character(&mut guard, "heal", c, 1, 7);
            guard.time_ms = 5_000;
        }
        // 无目标 → 默认对自己施放，targetID = ObjectID。
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 61, direction: 0, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 61, target_id: 7, cast: true, .. })),
            "治愈术应回 S.Magic{{target:ObjectID,cast:true}}：{msgs:?}");
        let (health, max_hp, expected_regen) = {
            let guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic.len(), 1);
            let pending = &guard.pending_magic[0];
            assert_eq!(pending.due_ms, 5_500, "治愈术延迟固定 500ms");
            let ch = guard.accounts.get("heal").unwrap().characters.first().unwrap();
            let derived = guard.derived_stats(ch);
            let health = match &pending.kind {
                PendingMagicKind::Heal { target, amount } => {
                    assert_eq!(*target, MagicTargetRef::Player(1));
                    // GetDamage(GetAttackPower(MinSC, MaxSC) * 2) + Level
                    let lo = (derived.min_sc * 2 + 7) + 20;
                    let hi = (derived.max_sc * 2 + 7) + 20;
                    assert!(*amount >= lo && *amount <= hi,
                        "治疗量应在 [{lo}, {hi}] 内，实际 {amount}");
                    *amount
                }
                other => panic!("应生成 Heal 延时结算，实际 {other:?}"),
            };
            let regen = 5 + 20 / 10 + health / 10; // 5 + Level/10 + HealAmount/10
            (health, derived.max_hp, regen)
        };

        // 到点结算：CompleteMagic 累加 HealAmount → Process 立即按 HealAmount 结算一次。
        let mut direct = Vec::new();
        let mut broadcast = Vec::new();
        let mut logs2 = Vec::new();
        {
            let mut guard = state.lock().unwrap();
            guard.time_ms = 5_500;
            process_world_tick(&mut guard, &mut direct, &mut broadcast, &mut logs2);
        }
        assert!(max_hp > 50 + expected_regen, "测试前提：一次回血不应顶满");
        let ch = state.lock().unwrap().accounts.get("heal").unwrap().characters.first().unwrap().clone();
        assert_eq!(ch.hp, 50 + expected_regen, "hp 应按 5+Level/10+HealAmount/10 回复");
        assert_eq!(ch.heal_amount as i32, health - expected_regen,
            "HealAmount 应扣减本次结算量");
        assert_eq!(ch.heal_time_ms, 5_500 + HEAL_DELAY, "HealTime 重置为 now+600");
        assert!(direct.iter().any(|(sid, m)| *sid == 1 && matches!(m,
            ServerMessage::HealthChanged { hp, .. } if *hp == 50 + expected_regen)),
            "回血应下发 S.HealthChanged：{direct:?}");

        // 未到 HealTime 不结算（C# `if (Envir.Time > HealTime)`）。
        let mut guard = state.lock().unwrap();
        guard.time_ms = 5_500 + HEAL_DELAY;
        let mut direct2 = Vec::new();
        process_heal_regen(&mut guard, "0", &mut direct2, &mut Vec::new());
        let ch = guard.accounts.get("heal").unwrap().characters.first().unwrap();
        assert_eq!(ch.hp, 50 + expected_regen, "HealTime 当刻不结算");
        assert!(direct2.is_empty());

        // 满血时清空剩余 HealAmount（C# `if (HP >= Stats[Stat.HP]) HealAmount = 0`）。
        {
            let ch = guard.accounts.get_mut("heal").unwrap().characters.first_mut().unwrap();
            ch.hp = max_hp - 1;
            ch.heal_amount = 50;
            ch.heal_time_ms = 0;
        }
        guard.time_ms = 20_000;
        let mut direct3 = Vec::new();
        process_heal_regen(&mut guard, "0", &mut direct3, &mut Vec::new());
        let ch = guard.accounts.get("heal").unwrap().characters.first().unwrap();
        assert_eq!(ch.hp, max_hp, "回血不应超过 MaxHP");
        assert_eq!(ch.heal_amount, 0, "HP 满后应清空剩余 HealAmount");
        assert_eq!(ch.heal_time_ms, 20_000 + HEAL_DELAY);
        drop(guard);
        drop(state);
        let _ = std::fs::remove_file(PathBuf::from("target").join("rustcrystal-magic-test-accounts.txt"));
    }

    #[test]
    fn spell_time_lock_queues_cast_retry_until_unlock_tick() {
        let state = test_shared();
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let rx;
        {
            let mut guard = state.lock().unwrap();
            let mut c = base_character(1, "法师连发", 1, 10, 288, 616);
            c.magics.push(learned(31, 1));
            rx = add_character(&mut guard, "retry", c, 1, 7);
            guard.time_ms = 5_000;
        }
        let req = CastRequest { spell: 31, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false };
        cast_magic(&state, &logs, 1, req);
        let first = drain(&rx);
        assert!(first.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 31, cast: true, .. })), "首次施法应成功：{first:?}");
        {
            let guard = state.lock().unwrap();
            let ch = guard.accounts.get("retry").unwrap().characters.first().unwrap();
            assert_eq!(ch.mp, 195, "火球术 1 级蓝耗 5");
            assert_eq!(ch.spell_time_ms, 5_000 + 1_800);
            assert_eq!(ch.action_time_ms, 5_000 + 600);
            assert_eq!(ch.attack_time_ms, 5_000 + 600);
            assert!(ch.magics[0].cast_time_ms == 5_000, "成功施法应记录 CastTime");
            assert!(guard.retry_casts.is_empty());
        }

        // 锁定期间再次施法：进入重试队列，不立刻执行也不回包。
        cast_magic(&state, &logs, 1, req);
        assert!(drain(&rx).is_empty(), "锁定期间不应回任何包");
        assert_eq!(state.lock().unwrap().retry_casts.len(), 1, "应进入 _retryList 等价的队列");

        // 6799ms 仍在 SpellTime 内：tick 不触发重试。
        let mut direct = Vec::new();
        let mut broadcast = Vec::new();
        let mut tick_logs = Vec::new();
        {
            let mut guard = state.lock().unwrap();
            guard.time_ms = 6_799;
            process_world_tick(&mut guard, &mut direct, &mut broadcast, &mut tick_logs);
        }
        assert!(direct.iter().all(|(_, m)| !matches!(m, ServerMessage::Magic { .. })),
            "SpellTime 未到不应重试施法");
        assert_eq!(state.lock().unwrap().retry_casts.len(), 1);

        // 6800ms 解锁：重试队列中的施法被执行，且冷却 (CastTime 5000 + delay 1800) 恰好满足。
        direct.clear();
        {
            let mut guard = state.lock().unwrap();
            guard.time_ms = 6_800;
            process_world_tick(&mut guard, &mut direct, &mut broadcast, &mut tick_logs);
            assert!(guard.retry_casts.is_empty(), "重试成功后队列应清空");
            let ch = guard.accounts.get("retry").unwrap().characters.first().unwrap();
            assert_eq!(ch.mp, 190, "重试施法应再扣 5 蓝");
            assert_eq!(ch.magics[0].cast_time_ms, 6_800);
            assert_eq!(ch.spell_time_ms, 6_800 + 1_800);
        }
        assert!(direct.iter().any(|(sid, m)| *sid == 1 && matches!(m,
            ServerMessage::Magic { spell: 31, cast: true, .. })), "重试应产生施法回包：{direct:?}");
        assert!(direct.iter().any(|(sid, m)| *sid == 1 && matches!(m,
            ServerMessage::HealthChanged { mp: 190, .. })), "重试应回蓝耗变化：{direct:?}");
        drop(state);
        let _ = std::fs::remove_file(PathBuf::from("target").join("rustcrystal-magic-test-accounts.txt"));
    }

    #[test]
    fn fireball_tick_applies_damage_miss_and_level_magic() {
        let state = test_shared();
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let rx;
        let (min_mc, max_mc) = {
            let mut guard = state.lock().unwrap();
            let mut c = base_character(1, "火球测试", 1, 10, 288, 616);
            c.magics.push(learned(31, 1));
            rx = add_character(&mut guard, "fire", c, 1, 7);
            guard.grid = guard.grid_for_map("0");
            guard.world.monsters.insert(901, test_monster(901, 289, 616, 100, 0));
            guard.world.monsters.insert(902, test_monster(902, 289, 616, 100, 100));
            guard.time_ms = 5_000;
            let ch = guard.accounts.get("fire").unwrap().characters.first().unwrap();
            let derived = guard.derived_stats(ch);
            assert_eq!(derived.crit, 0, "测试前提：10 级法师基础暴击为 0");
            (derived.min_mc, derived.max_mc)
        };

        // 1. 命中 901：延迟 MaxDistance*50+500 = 550ms。
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 31, direction: 2, target_id: 901, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 31, target_id: 901, cast: true, .. })));
        let mut direct = Vec::new();
        let mut broadcast = Vec::new();
        let mut tick_logs = Vec::new();
        {
            let mut guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic[0].due_ms, 5_550);
            guard.time_ms = 5_550;
            process_world_tick(&mut guard, &mut direct, &mut broadcast, &mut tick_logs);
        }
        let hp_after = state.lock().unwrap().world.monsters.get(&901).unwrap().hp;
        let dealt = 100 - hp_after;
        // 威力 = round(8/4*(1+1)+2) = 6；MAC 0..0 → 伤害 = 攻击力 + 6。
        assert!(dealt >= min_mc + 6 && dealt <= max_mc + 6,
            "伤害应在 [MinMC+6, MaxMC+6] 内，实际 {dealt}（min_mc={min_mc}, max_mc={max_mc}）");
        assert!(broadcast.iter().any(|m| matches!(m,
            ServerMessage::ObjectStruck { object_id: 901, attacker_id: 7, .. })),
            "应广播 S.ObjectStruck：{broadcast:?}");
        assert!(broadcast.iter().any(|m| matches!(m,
            ServerMessage::DamageIndicator { damage, kind: 0, object_id: 901 } if *damage == dealt)),
            "应广播伤害飘字 {dealt}：{broadcast:?}");
        assert!(broadcast.iter().any(|m| matches!(m,
            ServerMessage::ObjectHealth { object_id: 901, .. })));
        // 命中后 LevelMagic：10 级角色火球术 1 级未达 Need2(350)，只发 MagicLeveled。
        assert!(direct.iter().any(|(sid, m)| *sid == 1 && matches!(m,
            ServerMessage::MagicLeveled { object_id: 7, spell: 31, level: 1, .. })),
            "命中应触发 LevelMagic 下发 MagicLeveled：{direct:?}");

        // 2. 902 魔法躲避 100 → 必 Miss：无伤害、只广播 DamageIndicator kind=1。
        {
            let mut guard = state.lock().unwrap();
            guard.time_ms = 7_600;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 31, direction: 2, target_id: 902, x: 0, y: 0, spell_target_lock: false,
        });
        drain(&rx);
        direct.clear();
        broadcast.clear();
        {
            let mut guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic.len(), 1);
            guard.time_ms = 7_600 + 550;
            process_world_tick(&mut guard, &mut direct, &mut broadcast, &mut tick_logs);
        }
        assert_eq!(state.lock().unwrap().world.monsters.get(&902).unwrap().hp, 100,
            "魔法躲避成功不应掉血");
        assert!(broadcast.iter().any(|m| matches!(m,
            ServerMessage::DamageIndicator { damage: 0, kind: 1, object_id: 902 })),
            "Miss 应广播 DamageIndicator kind=1：{broadcast:?}");
        assert!(!direct.iter().any(|(_, m)| matches!(m, ServerMessage::MagicLeveled { .. })),
            "Miss 不应触发 LevelMagic 经验：{direct:?}");
        drop(state);
        let _ = std::fs::remove_file(PathBuf::from("target").join("rustcrystal-magic-test-accounts.txt"));
    }

    #[test]
    fn magic_damage_on_player_player_follows_pk_and_mac_rules() {
        let state = test_shared();
        let victim_rx;
        let (caster_crit, victim_max_mac) = {
            let mut guard = state.lock().unwrap();
            let mut attacker = base_character(1, "PK甲", 1, 10, 288, 616);
            attacker.a_mode = pk::attack_mode::ALL;
            let mut victim = base_character(1, "PK乙", 0, 1, 289, 616);
            victim.hp = 100;
            let _ = add_character(&mut guard, "pk_a", attacker, 1, 7);
            victim_rx = add_character(&mut guard, "pk_b", victim, 2, 8);
            let caster = guard.accounts.get("pk_a").unwrap().characters.first().unwrap();
            let target = guard.accounts.get("pk_b").unwrap().characters.first().unwrap();
            let caster_crit = guard.derived_stats(caster).crit;
            let victim_mac = guard.derived_stats(target);
            guard.time_ms = 5_000;
            (caster_crit, (victim_mac.min_mac, victim_mac.max_mac))
        };
        assert_eq!(caster_crit, 0, "测试前提：攻击者基础暴击为 0");
        let pending = PendingMagic {
            due_ms: 5_000,
            map: "0".into(),
            caster_session: 1,
            caster_account: "pk_a".into(),
            caster_index: 1,
            caster_object_id: 7,
            spell: 31,
            level: 1,
            kind: PendingMagicKind::SingleDamage {
                target: MagicTargetRef::Player(2),
                target_x: 289,
                target_y: 616,
                damage: 30,
            },
        };
        let mut direct = Vec::new();
        let mut broadcast = Vec::new();
        let mut logs = Vec::new();
        {
            let mut guard = state.lock().unwrap();
            complete_magic(&mut guard, &pending, &mut direct, &mut broadcast, &mut logs);
        }
        let victim = state.lock().unwrap().accounts.get("pk_b").unwrap().characters.first().unwrap().clone();
        let dealt = broadcast.iter().find_map(|m| match m {
            ServerMessage::DamageIndicator { damage, kind: 0, object_id: 8 } => Some(*damage),
            _ => None,
        }).expect("命中玩家应广播 DamageIndicator kind=0");
        assert!((1..=30).contains(&dealt),
            "MAC 防御 [{}, {}] 后实际伤害应在 1..=30，实际 {dealt}", victim_max_mac.0, victim_max_mac.1);
        assert_eq!(victim.hp, 100 - dealt, "玩家扣血 = 伤害 - MAC 防御");
        assert!(broadcast.iter().any(|m| matches!(m,
            ServerMessage::ObjectStruck { object_id: 8, attacker_id: 7, .. })));
        let _ = victim_rx;
        drop(state);
        let _ = std::fs::remove_file(PathBuf::from("target").join("rustcrystal-magic-test-accounts.txt"));
    }
    /// 阶段 35：Buff 叠加/计时/到期发包、安全区暂停、属性生效（C# `MapObject.AddBuff`/`HumanObject.ProcessBuffs`）。
    #[test]
    fn buff_stacking_expiry_packets_and_safe_zone_pause() {
        let mut guard = test_guard();
        guard.grid = Some(test_grid(20, 20, &[]));
        if let Some(entry) = guard.maps.iter_mut().find(|m| m.file == "0") {
            entry.safe_zones.clear();
        }
        let mut c = base_character(1, "增益", 1, 40, 10, 10);
        c.mp = 5000;
        let _rx = add_character(&mut guard, "buff", c, 1, 7);
        guard.time_ms = 5_000;
        let mut direct = Vec::new();
        let mut broadcast = Vec::new();
        let mut logs = Vec::new();

        // 魔法盾：RESET_DURATION、不可见；AddBuff 给本人，广播 ObjectEffect{MagicShieldUp}。
        let view = add_buff_player(
            &mut guard, "buff", 1, "增益", 7, buff_type::MAGIC_SHIELD, 5_000,
            vec![(stat::MIN_AC, 4), (stat::MAX_AC, 6)], vec![], &mut direct, &mut broadcast,
        ).expect("应能加 Buff");
        assert_eq!((view.buff_type, view.visible, view.object_id), (buff_type::MAGIC_SHIELD, false, 7));
        assert_eq!((view.expire_time, view.infinite, view.paused), (5_000, false, false));
        assert_eq!(view.stats, vec![(stat::MIN_AC, 4), (stat::MAX_AC, 6)]);
        assert!(matches!(&direct[0], (1, ServerMessage::AddBuff(b)) if b.buff_type == buff_type::MAGIC_SHIELD));
        assert!(broadcast.iter().any(|m| matches!(m,
            ServerMessage::ObjectEffect { object_id: 7, effect: 6, .. })),
            "魔法盾应广播 Up 特效: {broadcast:?}");
        assert!(!broadcast.iter().any(|m| matches!(m, ServerMessage::AddBuff(_))),
            "不可见 Buff 不广播 AddBuff");

        // 属性生效（`HumanObject.RefreshBuffs` 的 `Stats.Add`）。
        {
            let ch = guard.accounts.get("buff").unwrap().characters.first().unwrap();
            let base = {
                let mut copy = ch.clone();
                copy.buffs.clear();
                guard.derived_stats(&copy)
            };
            let with_buff = guard.derived_stats(ch);
            assert_eq!((with_buff.min_ac, with_buff.max_ac), (base.min_ac + 4, base.max_ac + 6));
        }

        // 1000ms 后扣减经过时间（5_000→4_000），未到期不移除。
        guard.time_ms = 6_000;
        process_buffs(&mut guard, "0", &mut direct, &mut broadcast, &mut logs);
        let buff = &guard.accounts.get("buff").unwrap().characters[0].buffs[0];
        assert_eq!(buff.expire_time_ms, 4_000, "每 1000ms 扣减经过时间");
        assert_eq!(buff.next_time_ms, 7_000);

        // 再次施加同类型：RESET_DURATION 重置时长（不累加）。
        let view2 = add_buff_player(
            &mut guard, "buff", 1, "增益", 7, buff_type::MAGIC_SHIELD, 5_000,
            vec![(stat::MIN_AC, 4), (stat::MAX_AC, 6)], vec![], &mut direct, &mut broadcast,
        ).unwrap();
        assert_eq!(view2.expire_time, 5_000, "RESET_DURATION 重置时长");
        // 到点（11000）：5000 - (11000-6000) = 0 → 移除并下发 RemoveBuff + MagicShieldDown。
        direct.clear();
        broadcast.clear();
        guard.time_ms = 11_000;
        process_buffs(&mut guard, "0", &mut direct, &mut broadcast, &mut logs);
        let ch = &guard.accounts.get("buff").unwrap().characters[0];
        assert!(ch.buffs.is_empty(), "到期应移除 Buff");
        assert!(direct.iter().any(|(sid, m)| *sid == 1 && matches!(m,
            ServerMessage::RemoveBuff { buff_type, object_id } if *buff_type == buff_type::MAGIC_SHIELD && *object_id == 7)));
        assert!(broadcast.iter().any(|m| matches!(m,
            ServerMessage::ObjectEffect { object_id: 7, effect: 7, .. })), "魔法盾到期应广播 Down 特效");
        assert!(!broadcast.iter().any(|m| matches!(m, ServerMessage::RemoveBuff { .. })),
            "不可见 Buff 移除不广播 RemoveBuff");

        // STACK_DURATION 累加时长；RESET_STAT_AND_DURATION 覆盖属性与时长；Infinite 不因到时移除。
        direct.clear();
        broadcast.clear();
        guard.time_ms = 20_000;
        add_buff_player(&mut guard, "buff", 1, "增益", 7, buff_type::EXP, 3_000,
            vec![], vec![], &mut direct, &mut broadcast);
        let exp = add_buff_player(&mut guard, "buff", 1, "增益", 7, buff_type::EXP, 3_000,
            vec![], vec![], &mut direct, &mut broadcast).unwrap();
        assert_eq!(exp.expire_time, 6_000, "STACK_DURATION 累加时长");
        add_buff_player(&mut guard, "buff", 1, "增益", 7, buff_type::ULTIMATE_ENHANCER, 4_000,
            vec![(stat::MAX_MC, 5)], vec![], &mut direct, &mut broadcast);
        let ult = add_buff_player(&mut guard, "buff", 1, "增益", 7, buff_type::ULTIMATE_ENHANCER, 7_000,
            vec![(stat::MAX_MC, 9)], vec![], &mut direct, &mut broadcast).unwrap();
        assert_eq!((ult.expire_time, ult.stats), (7_000, vec![(stat::MAX_MC, 9)]),
            "RESET_STAT_AND_DURATION 重置时长与属性");
        let mental = add_buff_player(&mut guard, "buff", 1, "增益", 7, buff_type::MENTAL_STATE, 0,
            vec![], vec![], &mut direct, &mut broadcast).unwrap();
        assert!(mental.infinite, "MentalState 为 Infinite");
        guard.time_ms = 90_000;
        process_buffs(&mut guard, "0", &mut direct, &mut broadcast, &mut logs);
        let ch = &guard.accounts.get("buff").unwrap().characters[0];
        assert!(ch.buffs.iter().any(|b| b.buff_type == buff_type::MENTAL_STATE), "Infinite 不移除");
        assert!(!ch.buffs.iter().any(|b| b.buff_type == buff_type::EXP), "EXP 到期移除");
        assert!(!ch.buffs.iter().any(|b| b.buff_type == buff_type::ULTIMATE_ENHANCER), "终极强化到期移除");

        // RemoveBuff 标记移除：可见 Buff 同时广播 `S.RemoveBuff`。
        direct.clear();
        broadcast.clear();
        guard.time_ms = 100_000;
        let swift = add_buff_player(&mut guard, "buff", 1, "增益", 7, buff_type::SWIFT_FEET, 30_000,
            vec![(stat::ATTACK_SPEED, 4)], vec![], &mut direct, &mut broadcast).unwrap();
        assert!(swift.visible);
        assert!(broadcast.iter().any(|m| matches!(m, ServerMessage::AddBuff(b) if b.buff_type == buff_type::SWIFT_FEET)),
            "可见 Buff 应广播 AddBuff");
        remove_buff_player(&mut guard, "buff", 1, buff_type::SWIFT_FEET);
        direct.clear();
        broadcast.clear();
        guard.time_ms = 100_100;
        process_buffs(&mut guard, "0", &mut direct, &mut broadcast, &mut logs);
        assert!(broadcast.iter().any(|m| matches!(m,
            ServerMessage::RemoveBuff { buff_type, object_id } if *buff_type == buff_type::SWIFT_FEET && *object_id == 7)),
            "可见 Buff 移除应广播");
        let _ = (logs, direct);

        // 安全区暂停：在安全区内 `PauseInSafeZone` 的 Buff 立即暂停、不下发倒计时；离开安全区恢复。
        let mut guard = test_guard();
        guard.grid = Some(test_grid(20, 20, &[]));
        if let Some(entry) = guard.maps.iter_mut().find(|m| m.file == "0") {
            entry.safe_zones = vec![(5, 10, 10)];
        }
        let c = base_character(1, "安全", 1, 40, 10, 10);
        let _rx = add_character(&mut guard, "safe", c, 1, 7);
        guard.time_ms = 1_000;
        let mut direct = Vec::new();
        let mut broadcast = Vec::new();
        let mut logs = Vec::new();
        let paused = add_buff_player(&mut guard, "safe", 1, "安全", 7, buff_type::EXP, 5_000,
            vec![], vec![], &mut direct, &mut broadcast).unwrap();
        assert!(paused.paused, "安全区内 PauseInSafeZone 的 Buff 立即暂停");
        guard.time_ms = 6_000;
        direct.clear();
        process_buffs(&mut guard, "0", &mut direct, &mut broadcast, &mut logs);
        let ch = &guard.accounts.get("safe").unwrap().characters[0];
        assert_eq!(ch.buffs[0].expire_time_ms, 5_000, "暂停期间不扣时长");
        assert!(ch.buffs[0].paused);
        // 离开安全区：下发 PauseBuff{false} 并恢复计时。
        guard.accounts.get_mut("safe").unwrap().characters[0].x = 19;
        guard.time_ms = 7_000;
        direct.clear();
        process_buffs(&mut guard, "0", &mut direct, &mut broadcast, &mut logs);
        assert!(direct.iter().any(|(_, m)| matches!(m,
            ServerMessage::PauseBuff { buff_type, object_id: 7, paused: false } if *buff_type == buff_type::EXP)),
            "离开安全区应下发 PauseBuff{{Paused:false}}");
        let ch = &guard.accounts.get("safe").unwrap().characters[0];
        assert!(!ch.buffs[0].paused);
        assert_eq!(ch.buffs[0].expire_time_ms, 4_000, "恢复当帧按经过的 1000ms 扣减");
        guard.time_ms = 8_500;
        process_buffs(&mut guard, "0", &mut direct, &mut broadcast, &mut logs);
        let ch = &guard.accounts.get("safe").unwrap().characters[0];
        assert_eq!(ch.buffs[0].expire_time_ms, 2_500, "8500-7000=1500ms 后再扣减");
    }

    /// 阶段 35：地面法术对象（火墙）——`S.ObjectSpell` 广播、逐跳结算、到期 `S.ObjectRemove`。
    #[test]
    fn spell_object_firewall_ticks_damages_and_expires() {
        let mut guard = test_guard();
        guard.grid = Some(test_grid(20, 20, &[]));
        if let Some(entry) = guard.maps.iter_mut().find(|m| m.file == "0") {
            entry.safe_zones.clear();
        }
        let mut c = base_character(1, "火墙", 1, 40, 10, 10);
        c.mp = 1000;
        let _rx = add_character(&mut guard, "wall", c, 1, 7);
        guard.world.monsters.insert(900, test_monster(900, 12, 10, 500, 0));
        guard.time_ms = 5_000;
        let mut broadcast = Vec::new();
        let snap = snapshot_caster(&guard, 1).expect("施法者快照");
        let object_id = spawn_spell_object(
            &mut guard, &snap, spell::FIRE_WALL, 12, 10, 12, 10, 0, false,
            40, 2000, 0, 10_000, false, 0, 0, &mut broadcast,
        );
        assert!(broadcast.iter().any(|m| matches!(m,
            ServerMessage::ObjectSpell { object_id: id, x: 12, y: 10, spell: 39, direction: 0, param: false }
            if *id == object_id)), "应广播 S.ObjectSpell: {broadcast:?}");
        assert_eq!(guard.spell_objects.len(), 1);

        let mut direct = Vec::new();
        let mut logs = Vec::new();
        // 新建的 TickTime=0：当帧立即结算一次；之后每 TickSpeed=2000ms 一跳。
        broadcast.clear();
        process_spell_objects(&mut guard, "0", &mut direct, &mut broadcast, &mut logs);
        assert_eq!(guard.world.monsters.get(&900).unwrap().hp, 460, "首跳对同格敌人造成 Value 伤害");
        assert_eq!(guard.spell_objects[0].tick_time_ms, 7_000, "下一跳 = now + TickSpeed");
        assert!(broadcast.iter().any(|m| matches!(m,
            ServerMessage::DamageIndicator { damage: 40, kind: 0, object_id: 900 })));
        // 未到 TickTime 不再结算。
        guard.time_ms = 6_500;
        broadcast.clear();
        process_spell_objects(&mut guard, "0", &mut direct, &mut broadcast, &mut logs);
        assert_eq!(guard.world.monsters.get(&900).unwrap().hp, 460);
        assert!(broadcast.is_empty(), "未到 TickTime 不应产生结算包: {broadcast:?}");
        // 7000 再结算一次。
        guard.time_ms = 7_000;
        process_spell_objects(&mut guard, "0", &mut direct, &mut broadcast, &mut logs);
        assert_eq!(guard.world.monsters.get(&900).unwrap().hp, 420);
        // 到 ExpireTime 移除并广播 ObjectRemove。
        guard.time_ms = 15_001;
        broadcast.clear();
        process_spell_objects(&mut guard, "0", &mut direct, &mut broadcast, &mut logs);
        assert!(guard.spell_objects.is_empty(), "到期应移除");
        assert!(broadcast.iter().any(|m| matches!(m, ServerMessage::ObjectRemove { object_id: id } if *id == object_id)));
        // 施法者不在同图时火墙同样消失（C# `SpellObject.Process` 的 CurrentMap != Caster.CurrentMap）。
        guard.time_ms = 20_000;
        let snap = snapshot_caster(&guard, 1).unwrap();
        broadcast.clear();
        let oid2 = spawn_spell_object(&mut guard, &snap, spell::FIRE_WALL, 12, 10, 12, 10, 0, false,
            40, 2000, 0, 10_000, false, 0, 0, &mut broadcast);
        guard.accounts.get_mut("wall").unwrap().characters[0].map = "3".into();
        broadcast.clear();
        process_spell_objects(&mut guard, "0", &mut direct, &mut broadcast, &mut logs);
        assert!(guard.spell_objects.is_empty());
        assert!(broadcast.iter().any(|m| matches!(m, ServerMessage::ObjectRemove { object_id } if *object_id == oid2)));
    }

    /// 阶段 35：暴击广播 `S.ObjectEffect{Effect = Critical}`。
    #[test]
    fn magic_critical_broadcasts_object_effect() {
        let mut guard = test_guard();
        guard.grid = Some(test_grid(20, 20, &[]));
        if let Some(entry) = guard.maps.iter_mut().find(|m| m.file == "0") {
            entry.safe_zones.clear();
        }
        let mut c = base_character(1, "暴击", 1, 40, 10, 10);
        c.mp = 5000;
        c.magics.push(learned(36, 3));
        let _rx = add_character(&mut guard, "crit", c, 1, 9);
        guard.world.monsters.insert(700, test_monster(700, 11, 10, 5000, 0));
        guard.critical_rate_weight = 100;
        guard.time_ms = 5_000;
        // 通过 Buff 的 Stats 叠加暴击率（`Stat.CriticalRate`，上限 18 → 18*100% 必暴击）。
        let (mut direct, mut broadcast) = (Vec::new(), Vec::new());
        add_buff_player(&mut guard, "crit", 1, "暴击", 9, buff_type::MAGIC_BOOSTER, 60_000,
            vec![(stat::CRITICAL_RATE, 100), (stat::MIN_MC, 5), (stat::MAX_MC, 5)], vec![],
            &mut direct, &mut broadcast);
        assert!(guard.derived_stats(guard.accounts.get("crit").unwrap().characters.first().unwrap()).crit > 0,
            "Buff.Stats 的 CriticalRate 应进入派生属性");
        let mut cast_direct = Vec::new();
        let mut cast_broadcast = Vec::new();
        let mut logs = Vec::new();
        attempt_cast(&mut guard, 1, CastRequest {
            spell: 36, direction: 2, target_id: 700, x: 0, y: 0, spell_target_lock: false,
        }, &mut cast_direct, &mut cast_broadcast, &mut logs);
        assert_eq!(guard.pending_magic.len(), 1, "雷电术应排入延时结算: {logs:?}");
        guard.time_ms = 5_500;
        let pending = guard.pending_magic.pop().unwrap();
        let mut due_broadcast = Vec::new();
        complete_magic(&mut guard, &pending, &mut cast_direct, &mut due_broadcast, &mut logs);
        assert!(due_broadcast.iter().any(|m| matches!(m,
            ServerMessage::ObjectEffect { object_id: 700, effect: 11, .. })),
            "暴击应广播 S.ObjectEffect{{Critical}}: {due_broadcast:?}");
        let dmg = due_broadcast.iter().find_map(|m| match m {
            ServerMessage::DamageIndicator { damage, kind: 0, object_id: 700 } => Some(*damage),
            _ => None,
        }).expect("应广播伤害");
        assert!(dmg > 0);
    }

    /// 阶段 35：AoE 按进入地图顺序结算；群疗覆盖友方宠物（`HealAmount` + 延时回血 `ObjectHealth`）。
    #[test]
    fn aoe_order_follows_enter_sequence_and_mass_healing_includes_pets() {
        let mut guard = test_guard();
        guard.grid = Some(test_grid(20, 20, &[]));
        if let Some(entry) = guard.maps.iter_mut().find(|m| m.file == "0") {
            entry.safe_zones.clear();
        }
        let mut c = base_character(1, "群疗宠物", 2, 40, 10, 10);
        c.hp = 50;
        c.mp = 5000;
        c.magics.push(learned(75, 3));
        let _rx = add_character(&mut guard, "healpet", c, 1, 7);
        // 同格两只怪：id 大的 enter_seq 更小 → 先结算。
        let mut m1 = test_monster(802, 10, 10, 500, 0);
        m1.enter_seq = 20;
        let mut m2 = test_monster(801, 10, 10, 500, 0);
        m2.enter_seq = 10;
        guard.world.monsters.insert(802, m1);
        guard.world.monsters.insert(801, m2);
        // 友方宠物（is_pet + owner_session = 施法者），未满血。
        let mut pet = test_monster(900, 10, 10, 500, 0);
        pet.is_pet = true;
        pet.owner_session = Some(1);
        pet.hp = 300;
        pet.enter_seq = 30;
        guard.world.monsters.insert(900, pet);
        guard.time_ms = 5_000;

        let order = cell_targets(&guard, 10, 10);
        assert_eq!(order[0], MagicTargetRef::Monster(801), "enter_seq 小的先结算");
        assert_eq!(order[1], MagicTargetRef::Monster(802));
        assert_eq!(order[2], MagicTargetRef::Monster(900), "宠物排在其后");

        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let _ = logs;
        let mut direct = Vec::new();
        let mut broadcast = Vec::new();
        let mut logs2 = Vec::new();
        attempt_cast(&mut guard, 1, CastRequest {
            spell: 75, direction: 0, target_id: 0, x: 10, y: 10, spell_target_lock: false,
        }, &mut direct, &mut broadcast, &mut logs2);
        assert_eq!(guard.pending_magic.len(), 1, "群疗应排入延时结算");
        guard.time_ms = 5_500;
        let pending = guard.pending_magic.pop().unwrap();
        let mut due_broadcast = Vec::new();
        complete_magic(&mut guard, &pending, &mut direct, &mut due_broadcast, &mut logs2);
        {
            let ch = guard.accounts.get("healpet").unwrap().characters.first().unwrap();
            assert!(ch.heal_amount > 0, "施法者自身应累加 HealAmount");
            let pet = guard.world.monsters.get(&900).unwrap();
            assert!(pet.heal_amount > 0, "友方宠物应累加 HealAmount: {pet:?}");
            assert_eq!(guard.world.monsters.get(&801).unwrap().heal_amount, 0, "敌人不应被治疗");
        }
        // 宠物延时回血：`5 + Level/10 + HealAmount/10`，通过 `S.ObjectHealth` 同步血量。
        guard.time_ms = 5_500 + HEAL_DELAY + 500;
        direct.clear();
        broadcast.clear();
        process_heal_regen(&mut guard, "0", &mut direct, &mut broadcast);
        let pet = guard.world.monsters.get(&900).unwrap();
        assert!(pet.hp > 300, "宠物应回血: hp={}", pet.hp);
        assert!(broadcast.iter().any(|m| matches!(m, ServerMessage::ObjectHealth { object_id: 900, .. })),
            "宠物回血应广播 ObjectHealth: {broadcast:?}");
        let _ = (broadcast, due_broadcast, order);
    }

    /// 阶段 35：`OperateTime = 0` 语义（`reset_operate_time`）与 `OperateTime` 字段。
    #[test]
    fn operate_time_reset_helper_matches_csharp_semantics() {
        let mut guard = test_guard();
        let c = base_character(1, "打断", 1, 40, 10, 10);
        let _rx = add_character(&mut guard, "ot", c, 1, 7);
        guard.accounts.get_mut("ot").unwrap().characters[0].operate_time_ms = 8_000;
        guard.world.monsters.insert(600, test_monster(600, 11, 10, 100, 0));
        guard.world.monsters.get_mut(&600).unwrap().operate_time_ms = 8_000;
        reset_operate_time(&mut guard, MagicTargetRef::Player(1));
        assert_eq!(guard.accounts.get("ot").unwrap().characters[0].operate_time_ms, 0);
        reset_operate_time(&mut guard, MagicTargetRef::Monster(600));
        assert_eq!(guard.world.monsters.get(&600).unwrap().operate_time_ms, 0);
    }

    // ==================== 阶段 36：道士 21 技能 / 中毒 / 宠物 / 复生 ====================

    /// 阶段 36：施毒术消耗绿毒/红毒，并按 C# `HumanObject.CompleteMagic` 生成 `PoisonList`。
    #[test]
    fn poisoning_consumes_green_and_red_poisons_and_applies_poison() {
        let state = local_shared("poisoning");
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let (rx, uid_green, red_template);
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(60, 60, &[]));
            let mut c = base_character(1, "施毒道士", 2, 40, 20, 20);
            c.mp = 1000;
            c.magics.push(learned(63, 1));
            rx = add_character(&mut guard, "tao63", c, 1, 7);
            let amulet = item_template(&guard, 8, 0);
            let green = item_template(&guard, 8, 1);
            red_template = item_template(&guard, 8, 2);
            let _ = equip_item(&mut guard, "tao63", 9, amulet, 5);
            uid_green = equip_item(&mut guard, "tao63", 10, green, 3);
            guard.world.monsters.insert(900, test_monster(900, 21, 20, 5000, 0));
            guard.time_ms = 10_000;
        }

        // 1. 装备绿毒（shape 1）：cast=true、扣 1 个绿毒、500ms 后施加 GREEN。
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 63, direction: 2, target_id: 900, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 63, target_id: 900, cast: true, .. })),
            "施毒术应回 S.Magic cast=true：{msgs:?}");
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::DeleteItem { unique_id, count: 1 } if *unique_id == uid_green)),
            "应扣 1 个绿毒：{msgs:?}");
        assert!(!msgs.iter().any(|m| matches!(m,
            ServerMessage::DeleteItem { count: 5, .. })),
            "施毒术不应扣护身符：{msgs:?}");
        let green_value;
        {
            let guard = state.lock().unwrap();
            let ch = guard.accounts.get("tao63").unwrap().characters.first().unwrap();
            assert_eq!(ch.equipment[10].as_ref().unwrap().count, 2, "绿毒应扣 1");
            assert_eq!(ch.equipment[9].as_ref().unwrap().count, 5, "护身符不应被消耗");
            assert_eq!(guard.pending_magic.len(), 1);
            let pending = &guard.pending_magic[0];
            assert_eq!(pending.due_ms, 10_500, "施毒术延时 500ms");
            match &pending.kind {
                PendingMagicKind::Poisoning { target, value, shape } => {
                    assert_eq!(*target, MagicTargetRef::Monster(900));
                    assert_eq!(*value, 5, "威力 = GetDamage(SC 5) = 5");
                    assert_eq!(*shape, 1);
                    green_value = *value;
                }
                other => panic!("应生成 Poisoning 延时结算，实际 {other:?}"),
            }
        }
        let broadcast;
        {
            let mut guard = state.lock().unwrap();
            let (_, b) = pump(&mut guard, 10_500);
            broadcast = b;
            let m = guard.world.monsters.get(&900).unwrap();
            assert_eq!(m.poisons.len(), 1, "目标应获得 1 条绿毒");
            let p = &m.poisons[0];
            assert_eq!(p.ptype, poison_type::GREEN);
            assert_eq!(p.value, green_value / 15 + 1 + 1, "绿毒强度 = value/15 + level + 1");
            assert_eq!(p.duration, (green_value * 2 + (1 + 1) * 7) as i64,
                "绿毒持续 = value*2 + (level+1)*7");
            assert_eq!(p.tick_speed, 2000);
            assert_eq!(p.owner_session, Some(1));
            assert_eq!(p.owner_object_id, 7);
            // 同一 tick 的 `process_poisons` 已结算首跳。
            assert_eq!(m.hp, 5000 - p.value, "首跳绿毒扣血");
        }
        assert!(broadcast.iter().any(|m| matches!(m,
            ServerMessage::ObjectPoisoned { object_id: 900, poison } if *poison == poison_type::GREEN)),
            "施加新毒应广播 ObjectPoisoned(GREEN)：{broadcast:?}");

        // 2. 把槽位换成红毒（shape 2）：C# `GetPoison(1)` 按槽位顺序取第一份毒药，RED 强度为 0。
        {
            let mut guard = state.lock().unwrap();
            ready_caster(&mut guard, "tao63", 1000);
            guard.time_ms = 12_000;
            let red_item = guard.make_item(red_template, 2).unwrap();
            let ch = guard.accounts.get_mut("tao63").unwrap().characters.first_mut().unwrap();
            ch.equipment[10] = Some(red_item);
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 63, direction: 2, target_id: 900, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 63, target_id: 900, cast: true, .. })));
        let red_uid = {
            let guard = state.lock().unwrap();
            let ch = guard.accounts.get("tao63").unwrap().characters.first().unwrap();
            assert_eq!(ch.equipment[10].as_ref().unwrap().count, 1, "红毒应扣 1");
            ch.equipment[10].as_ref().unwrap().unique_id
        };
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::DeleteItem { unique_id, count: 1 } if *unique_id == red_uid)),
            "应扣 1 份红毒：{msgs:?}");
        let red_value;
        {
            let guard = state.lock().unwrap();
            match &guard.pending_magic[0].kind {
                PendingMagicKind::Poisoning { target, value, shape } => {
                    assert_eq!(*target, MagicTargetRef::Monster(900));
                    assert_eq!(*shape, 2);
                    red_value = *value;
                }
                other => panic!("应生成 Poisoning(红毒)，实际 {other:?}"),
            }
            assert_eq!(guard.pending_magic[0].due_ms, 12_500);
        }
        {
            let mut guard = state.lock().unwrap();
            let (_, b) = pump(&mut guard, 12_500);
            let m = guard.world.monsters.get(&900).unwrap();
            let red = m.poisons.iter().find(|p| p.ptype == poison_type::RED)
                .expect("应追加红毒");
            assert_eq!(red.value, 0);
            assert_eq!(red.duration, (red_value * 2 + (1 + 1) * 7) as i64);
            assert_eq!(red.tick_speed, 2000);
            assert_eq!(m.poisons.len(), 2, "绿毒仍在，追加红毒");
            assert!(b.iter().any(|m| matches!(m,
                ServerMessage::ObjectPoisoned { object_id: 900, poison }
                    if *poison == (poison_type::GREEN | poison_type::RED))),
                "毒掩码应变为 GREEN|RED：{b:?}");
        }

        // 3. 无目标：cast=false，不扣物品、不入队。
        {
            let mut guard = state.lock().unwrap();
            ready_caster(&mut guard, "tao63", 1000);
            guard.time_ms = 14_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 63, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 63, target_id: 0, cast: false, .. })),
            "无目标应回 cast=false：{msgs:?}");
        assert!(!msgs.iter().any(|m| matches!(m, ServerMessage::DeleteItem { .. })));
        {
            let guard = state.lock().unwrap();
            assert!(guard.pending_magic.is_empty());
        }

        // 4. 没有毒药道具（只剩护身符）：cast=false，不扣护身符。
        {
            let mut guard = state.lock().unwrap();
            ready_caster(&mut guard, "tao63", 1000);
            guard.time_ms = 16_000;
            let ch = guard.accounts.get_mut("tao63").unwrap().characters.first_mut().unwrap();
            ch.equipment[10] = None;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 63, direction: 2, target_id: 900, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 63, cast: false, .. })), "无毒药应 cast=false：{msgs:?}");
        assert!(!msgs.iter().any(|m| matches!(m, ServerMessage::DeleteItem { .. })));
        {
            let guard = state.lock().unwrap();
            assert!(guard.pending_magic.is_empty());
            let ch = guard.accounts.get("tao63").unwrap().characters.first().unwrap();
            assert_eq!(ch.equipment[9].as_ref().unwrap().count, 5);
        }
    }

    /// 阶段 36：`process_poisons` 玩家/怪物逐跳扣血、红毒降防、减速、掩码与 S.Poisoned 广播。
    #[test]
    fn poison_processor_ticks_rates_slow_and_broadcasts_state() {
        let state = local_shared("poison_proc");
        let _rx;
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(60, 60, &[]));
            let mut c = base_character(1, "中毒者", 2, 40, 20, 20);
            c.mp = 200;
            _rx = add_character(&mut guard, "victimp", c, 1, 7);
            guard.time_ms = 0;
        }

        // ---- 玩家绿毒：每 2000ms 扣 7，共 3 跳，到期清除掩码 ----
        {
            let mut guard = state.lock().unwrap();
            let ch = guard.accounts.get_mut("victimp").unwrap().characters.first_mut().unwrap();
            ch.poisons = vec![Poison {
                owner_session: Some(1), owner_object_id: 7, ptype: poison_type::GREEN,
                value: 7, duration: 3, time: 0, tick_time: 0, tick_speed: 2000,
            }];
            let (direct, broadcast) = pump(&mut guard, 1_000);
            assert!(direct.iter().any(|(sid, m)| *sid == 1
                && matches!(m, ServerMessage::Poisoned { poison } if *poison == poison_type::GREEN)),
                "首次中毒应下发 S.Poisoned：{direct:?}");
            assert!(direct.iter().any(|(sid, m)| *sid == 1
                && matches!(m, ServerMessage::HealthChanged { hp: 93, mp: 200 })),
                "绿毒首跳应扣 7 血：{direct:?}");
            assert!(broadcast.iter().any(|m| matches!(m,
                ServerMessage::ObjectPoisoned { object_id: 7, poison }
                    if *poison == poison_type::GREEN)),
                "应广播 ObjectPoisoned：{broadcast:?}");
            assert!(broadcast.iter().any(|m| matches!(m,
                ServerMessage::DamageIndicator { damage: 7, kind: 0, object_id: 7 })),
                "应广播伤害飘字：{broadcast:?}");
            let ch = guard.accounts.get("victimp").unwrap().characters.first().unwrap();
            assert_eq!(ch.hp, 93);
            assert_eq!(ch.current_poison, poison_type::GREEN);
            assert_eq!(ch.last_hitter, 7);
            assert_eq!(ch.last_hit_at_ms, 11_000);
            assert_eq!(ch.poisons[0].time, 1);
            assert_eq!(ch.poisons[0].tick_time, 3_000);
        }
        {
            let mut guard = state.lock().unwrap();
            let (direct, _) = pump(&mut guard, 3_001);
            assert!(!direct.iter().any(|(_, m)| matches!(m, ServerMessage::Poisoned { .. })),
                "掩码不变不应重发 S.Poisoned：{direct:?}");
            assert!(direct.iter().any(|(sid, m)| *sid == 1
                && matches!(m, ServerMessage::HealthChanged { hp: 86, .. })));
            let ch = guard.accounts.get("victimp").unwrap().characters.first().unwrap();
            assert_eq!(ch.hp, 86);
            assert_eq!(ch.poisons[0].time, 2);
        }
        {
            let mut guard = state.lock().unwrap();
            let (direct, broadcast) = pump(&mut guard, 5_002);
            assert!(direct.iter().any(|(sid, m)| *sid == 1
                && matches!(m, ServerMessage::Poisoned { poison } if *poison == 0)),
                "毒到期应下发 S.Poisoned(0)：{direct:?}");
            assert!(broadcast.iter().any(|m| matches!(m,
                ServerMessage::ObjectPoisoned { object_id: 7, poison } if *poison == 0)),
                "毒到期应广播 ObjectPoisoned(0)：{broadcast:?}");
            let ch = guard.accounts.get("victimp").unwrap().characters.first().unwrap();
            assert_eq!(ch.hp, 79);
            assert!(ch.poisons.is_empty());
            assert_eq!(ch.current_poison, 0);
        }

        // ---- 红毒降甲 / 麻痹增伤（玩家与怪物系数） ----
        let flag = |ptype: u16| Poison {
            owner_session: None, owner_object_id: 0, ptype,
            value: 0, duration: 100, time: 0, tick_time: i64::MAX / 2, tick_speed: 1000,
        };
        assert!((player_armour_rate(&[flag(poison_type::RED)]) - 0.9).abs() < 1e-6);
        assert!((player_armour_rate(&[flag(poison_type::RED), flag(poison_type::RED)]) - 0.8).abs() < 1e-6);
        assert!((player_damage_rate(&[flag(poison_type::STUN)]) - 1.2).abs() < 1e-6);
        assert!((monster_armour_rate(&[flag(poison_type::RED)]) - 0.5).abs() < 1e-6);
        assert!((monster_damage_rate(&[flag(poison_type::STUN)]) - 1.5).abs() < 1e-6);
        assert_eq!(player_armour_rate(&[]), 1.0);
        assert_eq!(player_damage_rate(&[]), 1.0);

        // ---- C# CanMove / CanCast 状态位 ----
        {
            let mut guard = state.lock().unwrap();
            for (ptype, want_move, want_cast) in [
                (poison_type::FROZEN, true, true),
                (poison_type::PARALYSIS, true, true),
                (poison_type::LR_PARALYSIS, true, false),
                (poison_type::STUN, false, true),
                (poison_type::DAZED, false, true),
                (poison_type::GREEN, false, false),
            ] {
                guard.accounts.get_mut("victimp").unwrap()
                    .characters.first_mut().unwrap().poisons = vec![flag(ptype)];
                assert_eq!(player_blocked_move(&guard, 1), want_move,
                    "ptype={ptype} 的 CanMove 判定不符");
                assert_eq!(player_blocked_cast(&guard, 1), want_cast,
                    "ptype={ptype} 的 CanCast 判定不符");
            }
            guard.accounts.get_mut("victimp").unwrap()
                .characters.first_mut().unwrap().poisons.clear();
        }

        // ---- 怪物：绿毒逐跳扣血 + 减速提高攻/移速，到期恢复基础速度 ----
        {
            let mut guard = state.lock().unwrap();
            let mut m = test_monster(901, 30, 30, 100, 0);
            m.move_speed_ms = 600;
            m.base_move_speed_ms = 600;
            m.attack_speed_ms = 1300;
            m.base_attack_speed_ms = 1300;
            m.poisons = vec![
                Poison { owner_session: None, owner_object_id: 0, ptype: poison_type::SLOW,
                    value: 0, duration: 2, time: 0, tick_time: 0, tick_speed: 1000 },
                Poison { owner_session: None, owner_object_id: 0, ptype: poison_type::GREEN,
                    value: 5, duration: 3, time: 0, tick_time: 0, tick_speed: 1000 },
            ];
            guard.world.monsters.insert(901, m);
            let (_, broadcast) = pump(&mut guard, 10_000);
            let m = guard.world.monsters.get(&901).unwrap();
            assert_eq!(m.hp, 95, "绿毒每跳扣 5");
            assert_eq!(m.move_speed_ms, 700, "SLOW 每跳移速 +100");
            assert_eq!(m.attack_speed_ms, 1400, "SLOW 每跳攻速 +100");
            assert!(broadcast.iter().any(|m| matches!(m,
                ServerMessage::DamageIndicator { damage: 5, kind: 0, object_id: 901 })),
                "怪物中毒扣血应广播飘字：{broadcast:?}");
            assert!(broadcast.iter().any(|m| matches!(m,
                ServerMessage::ObjectHealth { object_id: 901, percent: 95, .. })));
        }
        {
            let mut guard = state.lock().unwrap();
            let (_, broadcast) = pump(&mut guard, 12_000);
            let m = guard.world.monsters.get(&901).unwrap();
            assert_eq!(m.hp, 90);
            assert_eq!(m.poisons.len(), 1, "SLOW 到期移除");
            assert_eq!(m.poisons[0].ptype, poison_type::GREEN);
            assert_eq!(m.move_speed_ms, 600, "SLOW 到期恢复基础移速");
            assert_eq!(m.attack_speed_ms, 1300, "SLOW 到期恢复基础攻速");
            assert!(broadcast.iter().any(|m| matches!(m,
                ServerMessage::ObjectPoisoned { object_id: 901, poison }
                    if *poison == poison_type::GREEN)),
                "掩码由 SLOW|GREEN 变为 GREEN 应广播：{broadcast:?}");
        }
        {
            let mut guard = state.lock().unwrap();
            let (_, broadcast) = pump(&mut guard, 14_000);
            let m = guard.world.monsters.get(&901).unwrap();
            assert_eq!(m.hp, 90, "怪物毒到期分支先移除再 continue，不再结算当跳伤害");
            assert!(m.poisons.is_empty(), "绿毒 3 跳后到期");
            assert!(broadcast.iter().any(|m| matches!(m,
                ServerMessage::ObjectPoisoned { object_id: 901, poison } if *poison == 0)),
                "绿毒到期应广播 ObjectPoisoned(0)：{broadcast:?}");
        }

        // ---- `monster_incapacitated`：ShockTime / HallucinationTime / 阻断毒 ----
        let mut m = test_monster(910, 35, 35, 100, 0);
        m.shock_time_ms = 20_000;
        assert!(monster_incapacitated(&m, 19_999));
        assert!(!monster_incapacitated(&m, 20_000), "ShockTime 到点即恢复");
        m.hallucination_time_ms = 30_000;
        assert!(monster_incapacitated(&m, 25_000));
        m.hallucination_time_ms = 0;
        m.poisons = vec![flag(poison_type::PARALYSIS)];
        assert!(monster_incapacitated(&m, 25_000));
        m.poisons = vec![flag(poison_type::GREEN)];
        assert!(!monster_incapacitated(&m, 25_000));
    }

    /// 阶段 36：召唤骷髅/神兽/精灵使用真实怪物表、扣护身符、同名召回、2 只上限与 NoPets。
    #[test]
    fn summon_pets_use_real_monster_table_consume_amulets_and_enforce_caps() {
        let state = local_shared("summon");
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let (rx, uid_amulet);
        let (skel_info, shinsu_info, angel_info);
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(60, 60, &[]));
            let mut c = base_character(1, "召唤道士", 2, 40, 20, 20);
            c.mp = 1000;
            c.magics.push(learned(65, 3));
            c.magics.push(learned(78, 1));
            c.magics.push(learned(80, 1));
            rx = add_character(&mut guard, "tao65", c, 1, 7);
            let amulet = item_template(&guard, 8, 0);
            uid_amulet = equip_item(&mut guard, "tao65", 9, amulet, 12);
            skel_info = guard.entities.monsters.values().find(|m| m.name == "变异骷髅")
                .cloned().expect("真实怪物表应含变异骷髅");
            shinsu_info = guard.entities.monsters.values().find(|m| m.name == "神兽")
                .cloned().expect("真实怪物表应含神兽");
            angel_info = guard.entities.monsters.values().find(|m| m.name == "精灵")
                .cloned().expect("真实怪物表应含精灵");
            guard.time_ms = 10_000;
        }

        // 1. 召唤骷髅：扣 1 个护身符，500ms 后出现在朝向格 (21,20)。
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 65, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 65, cast: true, .. })), "召唤骷髅应 cast=true：{msgs:?}");
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::DeleteItem { unique_id, count: 1 } if *unique_id == uid_amulet)),
            "应扣 1 个护身符：{msgs:?}");
        let pet_id;
        {
            let guard = state.lock().unwrap();
            let ch = guard.accounts.get("tao65").unwrap().characters.first().unwrap();
            assert_eq!(ch.equipment[9].as_ref().unwrap().count, 11);
            assert_eq!(guard.pending_magic.len(), 1);
            let pending = &guard.pending_magic[0];
            assert_eq!(pending.due_ms, 10_500);
            match &pending.kind {
                PendingMagicKind::SummonPet { pet, front_x, front_y } => {
                    assert_eq!((*front_x, *front_y), (21, 20));
                    assert_eq!(pet.name, "变异骷髅");
                    assert!(pet.is_pet);
                    assert_eq!(pet.owner_session, Some(1));
                    assert_eq!(pet.pet_level, 3);
                    assert_eq!(pet.max_pet_level, 7, "骷髅 max_pet_level = 4 + level");
                    assert_eq!(pet.max_hp, skel_info.max_hp + 3 * 20);
                    assert_eq!(pet.hp, pet.max_hp);
                    assert_eq!((pet.min_ac, pet.max_ac), (skel_info.min_ac + 6, skel_info.max_ac + 6));
                    assert_eq!((pet.min_mac, pet.max_mac), (skel_info.min_mac + 6, skel_info.max_mac + 6));
                    assert_eq!((pet.min_dc, pet.max_dc), (skel_info.min_dc + 3, skel_info.max_dc + 3));
                    assert_eq!(pet.move_speed_ms,
                        pet_speed(skel_info.move_speed, 1800).saturating_sub(7 * 130).max(400));
                    assert_eq!(pet.attack_speed_ms,
                        pet_speed(skel_info.attack_speed, 2500).saturating_sub(7 * 70).max(400));
                }
                other => panic!("应生成 SummonPet，实际 {other:?}"),
            }
        }
        {
            let mut guard = state.lock().unwrap();
            let (_, broadcast) = pump(&mut guard, 10_500);
            let pets: Vec<crate::state::Monster> = guard.world.monsters.values()
                .filter(|m| m.is_pet && m.owner_session == Some(1)).cloned().collect();
            assert_eq!(pets.len(), 1, "应生成 1 只宠物");
            pet_id = pets[0].object_id;
            assert_eq!(pets[0].name, "变异骷髅");
            assert_eq!((pets[0].x, pets[0].y), (21, 20));
            assert!(broadcast.iter().any(|m| matches!(m, ServerMessage::ObjectMonster(_))),
                "召唤成功应广播怪物实体：{broadcast:?}");
        }

        // 2. 同名召唤兽在场：转为 `RecallPet`，不扣护身符。
        {
            let mut guard = state.lock().unwrap();
            ready_caster(&mut guard, "tao65", 1000);
            guard.time_ms = 15_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 65, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 65, cast: true, .. })), "同名召回应 cast=true：{msgs:?}");
        assert!(!msgs.iter().any(|m| matches!(m, ServerMessage::DeleteItem { .. })),
            "召回不应扣护身符：{msgs:?}");
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.accounts.get("tao65").unwrap().characters[0].equipment[9]
                .as_ref().unwrap().count, 11);
            assert_eq!(guard.pending_magic.len(), 1);
            assert_eq!(guard.pending_magic[0].due_ms, 15_500);
            assert!(matches!(guard.pending_magic[0].kind,
                PendingMagicKind::RecallPet { pet_id: id, .. } if id == pet_id),
                "应生成 RecallPet: {:?}", guard.pending_magic[0].kind);
        }
        {
            let mut guard = state.lock().unwrap();
            let (_, broadcast) = pump(&mut guard, 15_500);
            let pet = guard.world.monsters.get(&pet_id).unwrap();
            assert_eq!((pet.x, pet.y), (19, 20), "召回后站在主人朝向反方向");
            assert_eq!(pet.direction, 2);
            assert!(broadcast.iter().any(|m| matches!(m,
                ServerMessage::ObjectRemove { object_id } if *object_id == pet_id)));
            assert!(broadcast.iter().any(|m| matches!(m, ServerMessage::ObjectMonster(_))));
        }

        // 3. 已有 2 只宠物：不再召唤、不扣护身符，也不入队。
        {
            let mut guard = state.lock().unwrap();
            guard.world.monsters.remove(&pet_id);
            for (id, name, x) in [(960u32, "神兽", 30), (961, "精灵", 31)] {
                let mut m = test_monster(id, x, 30, 100, 0);
                m.name = name.into();
                m.is_pet = true;
                m.owner_session = Some(1);
                guard.world.monsters.insert(id, m);
            }
            ready_caster(&mut guard, "tao65", 1000);
            guard.time_ms = 20_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 65, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 65, cast: true, .. })), "达到上限仍回 cast=true：{msgs:?}");
        assert!(!msgs.iter().any(|m| matches!(m, ServerMessage::DeleteItem { .. })));
        {
            let guard = state.lock().unwrap();
            assert!(guard.pending_magic.is_empty(), "达到 2 只上限不应排入延时");
            assert_eq!(guard.accounts.get("tao65").unwrap().characters[0].equipment[9]
                .as_ref().unwrap().count, 11);
        }

        // 4. 召唤神兽：扣 5 个护身符，max_pet_level = 1 + level*2。
        {
            let mut guard = state.lock().unwrap();
            guard.world.monsters.remove(&960);
            guard.world.monsters.remove(&961);
            ready_caster(&mut guard, "tao65", 1000);
            guard.time_ms = 25_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 78, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::DeleteItem { unique_id, count: 5 } if *unique_id == uid_amulet)),
            "召唤神兽应扣 5 个护身符：{msgs:?}");
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.accounts.get("tao65").unwrap().characters[0].equipment[9]
                .as_ref().unwrap().count, 6);
            assert_eq!(guard.pending_magic[0].due_ms, 25_500);
            match &guard.pending_magic[0].kind {
                PendingMagicKind::SummonPet { pet, .. } => {
                    assert_eq!(pet.name, "神兽");
                    assert_eq!(pet.pet_level, 1);
                    assert_eq!(pet.max_pet_level, 3);
                    assert_eq!(pet.max_hp, shinsu_info.max_hp + 20);
                    assert_eq!((pet.min_ac, pet.max_ac),
                        (shinsu_info.min_ac + 2, shinsu_info.max_ac + 2));
                    assert_eq!((pet.min_dc, pet.max_dc),
                        (shinsu_info.min_dc + 1, shinsu_info.max_dc + 1));
                    assert_eq!(pet.move_speed_ms,
                        pet_speed(shinsu_info.move_speed, 1800).saturating_sub(3 * 130).max(400));
                    assert_eq!(pet.attack_speed_ms,
                        pet_speed(shinsu_info.attack_speed, 2500).saturating_sub(3 * 70).max(400));
                }
                other => panic!("应生成 SummonPet(神兽)，实际 {other:?}"),
            }
        }
        {
            let mut guard = state.lock().unwrap();
            let _ = pump(&mut guard, 25_500);
            assert!(guard.world.monsters.values().any(|m| m.is_pet && m.name == "神兽"));
        }

        // 5. 召唤精灵：扣 2 个护身符、延时 1500ms。
        {
            let mut guard = state.lock().unwrap();
            ready_caster(&mut guard, "tao65", 1000);
            guard.time_ms = 30_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 80, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::DeleteItem { unique_id, count: 2 } if *unique_id == uid_amulet)),
            "召唤精灵应扣 2 个护身符：{msgs:?}");
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.accounts.get("tao65").unwrap().characters[0].equipment[9]
                .as_ref().unwrap().count, 4);
            assert_eq!(guard.pending_magic.len(), 1);
            assert_eq!(guard.pending_magic[0].due_ms, 31_500, "精灵延时 1500ms");
            match &guard.pending_magic[0].kind {
                PendingMagicKind::SummonPet { pet, .. } => {
                    assert_eq!(pet.name, "精灵");
                    assert_eq!(pet.max_pet_level, 3);
                    assert_eq!(pet.max_hp, angel_info.max_hp + 20);
                    assert_eq!((pet.min_ac, pet.max_ac),
                        (angel_info.min_ac + 2, angel_info.max_ac + 2));
                    assert_eq!(pet.move_speed_ms,
                        pet_speed(angel_info.move_speed, 1800).saturating_sub(3 * 130).max(400));
                    assert_eq!(pet.attack_speed_ms,
                        pet_speed(angel_info.attack_speed, 2500).saturating_sub(3 * 70).max(400));
                }
                other => panic!("应生成 SummonPet(精灵)，实际 {other:?}"),
            }
        }
        {
            let mut guard = state.lock().unwrap();
            let _ = pump(&mut guard, 31_500);
            let pets = guard.world.monsters.values()
                .filter(|m| m.is_pet && m.owner_session == Some(1)).count();
            assert_eq!(pets, 2, "神兽 + 精灵共 2 只");
        }

        // 6. NoPets 地图：直接提示，不扣护身符、cast=false。
        {
            let mut guard = state.lock().unwrap();
            for m in guard.maps.iter_mut().filter(|m| m.file == "0") {
                m.no_pets = true;
            }
            ready_caster(&mut guard, "tao65", 1000);
            guard.time_ms = 40_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 65, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 65, cast: false, .. })), "NoPets 应 cast=false：{msgs:?}");
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Chat { message, chat_type: 1 } if message == "无法在此地图召唤宠物。")),
            "NoPets 应提示无法召唤：{msgs:?}");
        assert!(!msgs.iter().any(|m| matches!(m, ServerMessage::DeleteItem { .. })));
        {
            let guard = state.lock().unwrap();
            assert!(guard.pending_magic.is_empty());
            assert_eq!(guard.accounts.get("tao65").unwrap().characters[0].equipment[9]
                .as_ref().unwrap().count, 4);
        }
    }

    /// 阶段 36：隐身/群体隐身/灵魂护盾/祝福铠甲的范围、扣符与 Buff 数值。
    #[test]
    fn hiding_mass_hiding_and_shield_buffs() {
        let state = local_shared("buffs");
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let (rx1, _rx2, uid_amulet);
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(60, 60, &[]));
            let mut c = base_character(1, "护盾道士", 2, 40, 20, 20);
            c.mp = 1000;
            c.magics.push(learned(67, 1));
            c.magics.push(learned(68, 1));
            c.magics.push(learned(69, 1));
            c.magics.push(learned(71, 1));
            rx1 = add_character(&mut guard, "tao67", c, 1, 7);
            let ally = base_character(1, "友方队友", 2, 28, 21, 20);
            _rx2 = add_character(&mut guard, "ally67", ally, 2, 8);
            let amulet = item_template(&guard, 8, 0);
            uid_amulet = equip_item(&mut guard, "tao67", 9, amulet, 10);
            guard.time_ms = 10_000;
        }
        let base = {
            let mut guard = state.lock().unwrap();
            let stats = {
                let ch = guard.accounts.get("tao67").unwrap().characters.first().unwrap();
                guard.derived_stats(ch)
            };
            attack_power_sc(&mut guard, &stats)
        };

        // 1. 隐身术：扣 1 个护身符 → 500ms 后加 HIDING Buff 并广播 ObjectHidden。
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 67, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx1);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 67, cast: true, .. })), "隐身术应 cast=true：{msgs:?}");
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::DeleteItem { unique_id, count: 1 } if *unique_id == uid_amulet)));
        let hiding_value;
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.accounts.get("tao67").unwrap().characters[0].equipment[9]
                .as_ref().unwrap().count, 9);
            assert_eq!(guard.pending_magic.len(), 1);
            assert_eq!(guard.pending_magic[0].due_ms, 10_500);
            match guard.pending_magic[0].kind {
                PendingMagicKind::Hiding { value } => {
                    hiding_value = value;
                    assert_eq!(value, base + (1 + 1) * 5, "隐身时长 = 攻击力 + (level+1)*5");
                }
                ref other => panic!("应生成 Hiding，实际 {other:?}"),
            }
        }
        {
            let mut guard = state.lock().unwrap();
            let (direct, broadcast) = pump(&mut guard, 10_500);
            assert!(broadcast.iter().any(|m| matches!(m,
                ServerMessage::ObjectHidden { object_id: 7, hidden: true })),
                "隐身应广播 ObjectHidden(true)：{broadcast:?}");
            assert!(direct.iter().any(|(sid, m)| *sid == 1
                && matches!(m, ServerMessage::AddBuff(v) if v.buff_type == buff_type::HIDING)),
                "本人应收到 AddBuff(HIDING)：{direct:?}");
            let ch = guard.accounts.get("tao67").unwrap().characters.first().unwrap();
            assert!(ch.hidden);
            let b = find_buff(ch, buff_type::HIDING).expect("应有 HIDING Buff");
            assert_eq!(b.expire_time_ms, hiding_value as i64 * 1000);
            assert_eq!(b.object_id, 7);
        }
        {
            let mut guard = state.lock().unwrap();
            let (direct, broadcast) = pump(&mut guard, 10_500 + hiding_value as u64 * 1000);
            assert!(direct.iter().any(|(sid, m)| *sid == 1
                && matches!(m, ServerMessage::RemoveBuff { buff_type, object_id }
                    if *buff_type == buff_type::HIDING && *object_id == 7)),
                "隐身到期应收到 RemoveBuff：{direct:?}");
            assert!(broadcast.iter().any(|m| matches!(m,
                ServerMessage::ObjectHidden { object_id: 7, hidden: false })),
                "隐身结束应广播 ObjectHidden(false)：{broadcast:?}");
            let ch = guard.accounts.get("tao67").unwrap().characters.first().unwrap();
            assert!(!ch.hidden);
            assert!(find_buff(ch, buff_type::HIDING).is_none());
        }

        // 2. 群体隐身术：只检查护身符、不扣符；3×3 内友方（施法者 + 队友）获得 HIDING。
        {
            let mut guard = state.lock().unwrap();
            ready_caster(&mut guard, "tao67", 1000);
            guard.time_ms = 20_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 68, direction: 2, target_id: 0, x: 20, y: 20, spell_target_lock: false,
        });
        let msgs = drain(&rx1);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 68, cast: true, .. })), "群体隐身应 cast=true：{msgs:?}");
        assert!(!msgs.iter().any(|m| matches!(m, ServerMessage::DeleteItem { .. })),
            "群体隐身不扣护身符：{msgs:?}");
        let mass_value;
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.accounts.get("tao67").unwrap().characters[0].equipment[9]
                .as_ref().unwrap().count, 9, "群体隐身不扣符");
            assert_eq!(guard.pending_magic[0].due_ms, 20_500);
            match guard.pending_magic[0].kind {
                PendingMagicKind::MassHiding { x, y, value } => {
                    assert_eq!((x, y), (20, 20));
                    mass_value = value;
                    assert_eq!(value, base / 2 + (1 + 1) * 2);
                }
                ref other => panic!("应生成 MassHiding，实际 {other:?}"),
            }
        }
        {
            let mut guard = state.lock().unwrap();
            let (direct, broadcast) = pump(&mut guard, 20_500);
            for sid in [1u64, 2u64] {
                assert!(direct.iter().any(|(s, m)| *s == sid
                    && matches!(m, ServerMessage::AddBuff(v) if v.buff_type == buff_type::HIDING)),
                    "sid {sid} 应收到 AddBuff(HIDING)：{direct:?}");
            }
            for oid in [7u32, 8u32] {
                assert!(broadcast.iter().any(|m| matches!(m,
                    ServerMessage::ObjectHidden { object_id, hidden: true } if *object_id == oid)),
                    "对象 {oid} 应广播 ObjectHidden(true)：{broadcast:?}");
            }
            for account in ["tao67", "ally67"] {
                let ch = guard.accounts.get(account).unwrap().characters.first().unwrap();
                assert!(ch.hidden, "{account} 应隐身");
                let b = find_buff(ch, buff_type::HIDING).expect("应有 HIDING Buff");
                assert_eq!(b.expire_time_ms, mass_value as i64 * 1000);
            }
        }

        // 3. 灵魂护盾：7×7 友方 +MAX_MAC(level/7+4)，扣 1 个护身符。
        {
            let mut guard = state.lock().unwrap();
            ready_caster(&mut guard, "tao67", 1000);
            guard.time_ms = 30_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 69, direction: 2, target_id: 0, x: 20, y: 20, spell_target_lock: false,
        });
        let msgs = drain(&rx1);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 69, cast: true, .. })));
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::DeleteItem { unique_id, count: 1 } if *unique_id == uid_amulet)));
        let shield_value;
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.accounts.get("tao67").unwrap().characters[0].equipment[9]
                .as_ref().unwrap().count, 8);
            assert_eq!(guard.pending_magic[0].due_ms, 30_500);
            match guard.pending_magic[0].kind {
                PendingMagicKind::ShieldBuff { spell, x, y, value } => {
                    assert_eq!((spell, x, y), (69, 20, 20));
                    shield_value = value;
                    assert_eq!(value, base * 4 + (1 + 1) * 50);
                }
                ref other => panic!("应生成 ShieldBuff，实际 {other:?}"),
            }
        }
        {
            let mut guard = state.lock().unwrap();
            let (direct, _) = pump(&mut guard, 30_500);
            assert!(direct.iter().any(|(sid, m)| *sid == 1
                && matches!(m, ServerMessage::AddBuff(v) if v.buff_type == buff_type::SOUL_SHIELD)));
            assert!(direct.iter().any(|(sid, m)| *sid == 2
                && matches!(m, ServerMessage::AddBuff(v) if v.buff_type == buff_type::SOUL_SHIELD)));
            let ch = guard.accounts.get("tao67").unwrap().characters.first().unwrap();
            let b = find_buff(ch, buff_type::SOUL_SHIELD).expect("施法者应有 SOUL_SHIELD");
            assert_eq!(b.stats, vec![(stat::MAX_MAC, 40 / 7 + 4)]);
            assert_eq!(b.expire_time_ms, shield_value as i64 * 1000);
            let ally = guard.accounts.get("ally67").unwrap().characters.first().unwrap();
            let b = find_buff(ally, buff_type::SOUL_SHIELD).expect("队友应有 SOUL_SHIELD");
            assert_eq!(b.stats, vec![(stat::MAX_MAC, 28 / 7 + 4)]);
        }

        // 4. 祝福铠甲：7×7 友方 +MAX_AC(level/7+4)，扣 1 个护身符。
        {
            let mut guard = state.lock().unwrap();
            ready_caster(&mut guard, "tao67", 1000);
            guard.time_ms = 40_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 71, direction: 2, target_id: 0, x: 20, y: 20, spell_target_lock: false,
        });
        let msgs = drain(&rx1);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 71, cast: true, .. })));
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::DeleteItem { unique_id, count: 1 } if *unique_id == uid_amulet)));
        let bless_value;
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.accounts.get("tao67").unwrap().characters[0].equipment[9]
                .as_ref().unwrap().count, 7);
            assert_eq!(guard.pending_magic[0].due_ms, 40_500);
            match guard.pending_magic[0].kind {
                PendingMagicKind::ShieldBuff { spell, value, .. } => {
                    assert_eq!(spell, 71);
                    bless_value = value;
                    assert_eq!(value, base * 4 + (1 + 1) * 50);
                }
                ref other => panic!("应生成 ShieldBuff(祝福铠甲)，实际 {other:?}"),
            }
        }
        {
            let mut guard = state.lock().unwrap();
            let _ = pump(&mut guard, 40_500);
            let ch = guard.accounts.get("tao67").unwrap().characters.first().unwrap();
            let b = find_buff(ch, buff_type::BLESSED_ARMOUR).expect("施法者应有 BLESSED_ARMOUR");
            assert_eq!(b.stats, vec![(stat::MAX_AC, 40 / 7 + 4)]);
            assert_eq!(b.expire_time_ms, bless_value as i64 * 1000);
            let ally = guard.accounts.get("ally67").unwrap().characters.first().unwrap();
            let b = find_buff(ally, buff_type::BLESSED_ARMOUR).expect("队友应有 BLESSED_ARMOUR");
            assert_eq!(b.stats, vec![(stat::MAX_AC, 28 / 7 + 4)]);
        }
    }

    /// 阶段 36：净化术/心灵启示/能量护盾（含受击回血）。
    #[test]
    fn purification_revelation_and_energy_shield() {
        let state = local_shared("utility");
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let (rx1, _rx2);
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(60, 60, &[]));
            let mut c = base_character(1, "辅助道士", 2, 40, 20, 20);
            c.mp = 1000;
            c.magics.push(learned(74, 3));
            c.magics.push(learned(70, 3));
            c.magics.push(learned(84, 3));
            rx1 = add_character(&mut guard, "tao74", c, 1, 7);
            let ally = base_character(1, "显形目标", 2, 40, 22, 20);
            _rx2 = add_character(&mut guard, "ally74", ally, 2, 8);
            guard.time_ms = 5_000;
        }

        // 1. 净化术：清空自身 Debuff Buff 与 PoisonList（3 级必定成功）。
        {
            let mut guard = state.lock().unwrap();
            let mut d = Vec::new();
            let mut b = Vec::new();
            add_buff_player(&mut guard, "tao74", 1, "诅咒者", 99, buff_type::CURSE,
                60_000, vec![(stat::MAX_DC_RATE_PERCENT, -8)], vec![], &mut d, &mut b);
            let ch = guard.accounts.get_mut("tao74").unwrap().characters.first_mut().unwrap();
            ch.poisons = vec![Poison {
                owner_session: None, owner_object_id: 0, ptype: poison_type::GREEN,
                value: 9, duration: 50, time: 0, tick_time: i64::MAX / 2, tick_speed: 2000,
            }];
            assert!(find_buff(ch, buff_type::CURSE).is_some());
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 74, direction: 0, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx1);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 74, cast: true, .. })), "净化术应 cast=true：{msgs:?}");
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic.len(), 1);
            assert_eq!(guard.pending_magic[0].due_ms, 5_500);
            assert!(matches!(guard.pending_magic[0].kind,
                PendingMagicKind::Purification { target: MagicTargetRef::Player(1) }));
        }
        {
            let mut guard = state.lock().unwrap();
            let (direct, _) = pump(&mut guard, 5_500);
            assert!(direct.iter().any(|(sid, m)| *sid == 1
                && matches!(m, ServerMessage::RemoveBuff { buff_type, .. }
                    if *buff_type == buff_type::CURSE)),
                "净化应下发 RemoveBuff(CURSE)：{direct:?}");
            let ch = guard.accounts.get("tao74").unwrap().characters.first().unwrap();
            assert!(ch.poisons.is_empty(), "净化应清空 PoisonList");
            assert!(find_buff(ch, buff_type::CURSE).is_none(), "净化应移除 Debuff");
        }

        // 2. 心灵启示：对友方玩家写入 `RevTime = now + value * 1000`。
        {
            let mut guard = state.lock().unwrap();
            ready_caster(&mut guard, "tao74", 1000);
            guard.time_ms = 10_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 70, direction: 2, target_id: 8, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx1);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 70, cast: true, target_id: 8, .. })));
        let rev_value;
        {
            let mut guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic[0].due_ms, 10_500);
            match guard.pending_magic[0].kind {
                PendingMagicKind::Revelation { target, value } => {
                    assert_eq!(target, MagicTargetRef::Player(2));
                    rev_value = value;
                }
                ref other => panic!("应生成 Revelation，实际 {other:?}"),
            }
            let stats = {
                let ch = guard.accounts.get("tao74").unwrap().characters.first().unwrap();
                guard.derived_stats(ch)
            };
            let info70 = guard.entities.magics.get(&70).unwrap().clone();
            let base = attack_power_sc(&mut guard, &stats);
            assert_eq!(rev_value, base + magic_power(&mut guard, &info70, 3));
        }
        {
            let mut guard = state.lock().unwrap();
            let _ = pump(&mut guard, 10_500);
            let ally = guard.accounts.get("ally74").unwrap().characters.first().unwrap();
            assert_eq!(ally.rev_time_ms, 10_500 + rev_value as u64 * 1000);
        }

        // 3. 能量护盾：给自己加 ENERGY_SHIELD Buff（触发概率与回血量）。
        {
            let mut guard = state.lock().unwrap();
            ready_caster(&mut guard, "tao74", 1000);
            guard.time_ms = 20_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 84, direction: 0, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx1);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 84, cast: true, .. })), "能量护盾应 cast=true：{msgs:?}");
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::AddBuff(v) if v.buff_type == buff_type::ENERGY_SHIELD)),
            "应下发 AddBuff(ENERGY_SHIELD)：{msgs:?}");
        let (percent, gain);
        {
            let mut guard = state.lock().unwrap();
            let stats = {
                let ch = guard.accounts.get("tao74").unwrap().characters.first().unwrap();
                guard.derived_stats(ch)
            };
            let info84 = guard.entities.magics.get(&84).unwrap().clone();
            let base = attack_power_sc(&mut guard, &stats);
            let chance = (10 - (stats.luck / 3 + 3 + 1)).max(2);
            let want_percent = round_half_even(100.0 / chance as f32);
            let want_gain = magic_power_with(&mut guard, &info84, 3, base);
            let ch = guard.accounts.get("tao74").unwrap().characters.first().unwrap();
            let b = find_buff(ch, buff_type::ENERGY_SHIELD).expect("应有 ENERGY_SHIELD Buff");
            assert_eq!(find_stat(&b.stats, stat::ENERGY_SHIELD_PERCENT), Some(want_percent));
            assert_eq!(find_stat(&b.stats, stat::ENERGY_SHIELD_HP_GAIN), Some(want_gain));
            assert_eq!(b.expire_time_ms, (30 + 50 * 3) as i64 * 1000);
            percent = want_percent;
            gain = want_gain;
        }
        assert!(percent > 0 && gain > 0);

        // 受击回血：把概率设为 100% 后必定回复 gain（不超上限），0% 时永不回复。
        {
            let mut guard = state.lock().unwrap();
            let max_hp = {
                let ch = guard.accounts.get("tao74").unwrap().characters.first().unwrap();
                guard.derived_stats(ch).max_hp
            };
            let set_stats = |guard: &mut RuntimeState, pct: i32, g: i32| {
                let ch = guard.accounts.get_mut("tao74").unwrap().characters.first_mut().unwrap();
                let b = ch.buffs.iter_mut()
                    .find(|b| b.buff_type == buff_type::ENERGY_SHIELD).unwrap();
                b.stats = vec![(stat::ENERGY_SHIELD_PERCENT, pct), (stat::ENERGY_SHIELD_HP_GAIN, g)];
            };
            {
                let ch = guard.accounts.get_mut("tao74").unwrap().characters.first_mut().unwrap();
                ch.hp = 10;
            }
            set_stats(&mut guard, 100, 30);
            apply_energy_shield_heal(&mut guard, 1);
            let ch = guard.accounts.get("tao74").unwrap().characters.first().unwrap();
            assert_eq!(ch.hp, (10 + 30).min(max_hp), "100% 触发应回复 30 点");
            assert_eq!(ch.hp, 40);
            {
                let ch = guard.accounts.get_mut("tao74").unwrap().characters.first_mut().unwrap();
                ch.hp = max_hp;
            }
            apply_energy_shield_heal(&mut guard, 1);
            let ch = guard.accounts.get("tao74").unwrap().characters.first().unwrap();
            assert_eq!(ch.hp, max_hp, "回血不应超过上限");
            {
                let ch = guard.accounts.get_mut("tao74").unwrap().characters.first_mut().unwrap();
                ch.hp = 10;
            }
            set_stats(&mut guard, 0, 30);
            apply_energy_shield_heal(&mut guard, 1);
            let ch = guard.accounts.get("tao74").unwrap().characters.first().unwrap();
            assert_eq!(ch.hp, 10, "0% 概率不应回血");
        }
    }

    /// 阶段 36：终极强化（按职业属性键）与宠物强化（攻防加成与到期恢复）。
    #[test]
    fn enhancers_ultimate_and_pet_enhancer() {
        let state = local_shared("enhance");
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let (rx, uid_amulet);
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(60, 60, &[]));
            let mut c = base_character(1, "强化道士", 2, 40, 20, 20);
            c.mp = 1000;
            c.magics.push(learned(77, 3));
            c.magics.push(learned(85, 2));
            rx = add_character(&mut guard, "tao77", c, 1, 7);
            let amulet = item_template(&guard, 8, 0);
            uid_amulet = equip_item(&mut guard, "tao77", 9, amulet, 3);
            let mut pet = test_monster(950, 21, 20, 100, 0);
            pet.is_pet = true;
            pet.owner_session = Some(1);
            guard.world.monsters.insert(950, pet);
            guard.time_ms = 10_000;
        }
        let base = {
            let mut guard = state.lock().unwrap();
            let stats = {
                let ch = guard.accounts.get("tao77").unwrap().characters.first().unwrap();
                guard.derived_stats(ch)
            };
            attack_power_sc(&mut guard, &stats)
        };
        // 1. 终极强化：道士目标 → MAX_SC + (max_sc/5).min(8)，扣 1 个护身符。
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 77, direction: 0, target_id: 7, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 77, cast: true, .. })), "终极强化应 cast=true：{msgs:?}");
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::DeleteItem { unique_id, count: 1 } if *unique_id == uid_amulet)));
        {
            let guard = state.lock().unwrap();
            assert!(guard.pending_magic.is_empty(), "终极强化是即时 Buff");
            let ch = guard.accounts.get("tao77").unwrap().characters.first().unwrap();
            assert_eq!(ch.equipment[9].as_ref().unwrap().count, 2);
            let b = find_buff(ch, buff_type::ULTIMATE_ENHANCER).expect("应有 ULTIMATE_ENHANCER");
            assert_eq!(find_stat(&b.stats, stat::MAX_SC), Some(1),
                "道士 max_sc=5 → (5/5).min(8)=1");
            assert_eq!(b.expire_time_ms, (base * 4 + (3 + 1) * 50) as i64 * 1000);
            assert_eq!(b.caster_object_id, 7);
        }

        // 2. 宠物强化：友方怪物 +攻防（2+lv*2 / 4+lv），到期恢复。
        {
            let mut guard = state.lock().unwrap();
            ready_caster(&mut guard, "tao77", 1000);
            guard.time_ms = 20_000;
        }
        let info85 = {
            let mut guard = state.lock().unwrap();
            let stats = {
                let ch = guard.accounts.get("tao77").unwrap().characters.first().unwrap();
                guard.derived_stats(ch)
            };
            let info = guard.entities.magics.get(&85).unwrap().clone();
            // 终极强化已生效：道士 MAX_SC +1，基础攻击力随之 +1。
            attack_power_sc(&mut guard, &stats) + magic_power(&mut guard, &info, 2)
        };
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 85, direction: 2, target_id: 950, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 85, cast: true, target_id: 950, .. })),
            "宠物强化应 cast=true：{msgs:?}");
        let duration;
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic[0].due_ms, 20_500);
            match guard.pending_magic[0].kind {
                PendingMagicKind::PetEnhancer { target, duration: d } => {
                    assert_eq!(target, MagicTargetRef::Monster(950));
                    duration = d;
                    assert_eq!(d, info85, "强化时长 = 攻击力 + 技能威力");
                }
                ref other => panic!("应生成 PetEnhancer，实际 {other:?}"),
            }
        }
        {
            let mut guard = state.lock().unwrap();
            let (_, broadcast) = pump(&mut guard, 20_500);
            let m = guard.world.monsters.get(&950).unwrap();
            // 5 级怪：DC +2+5*2=12，AC +4+5=9。
            assert_eq!((m.min_dc, m.max_dc), (1 + 12, 5 + 12));
            assert_eq!((m.min_ac, m.max_ac), (9, 9));
            let b = m.monster_buffs.iter()
                .find(|b| b.buff_type == buff_type::PET_ENHANCER).expect("应有 PET_ENHANCER");
            assert_eq!(b.expire_time_ms, duration as i64 * 1000);
            assert!(broadcast.iter().any(|m| matches!(m, ServerMessage::AddBuff(v)
                if v.buff_type == buff_type::PET_ENHANCER && v.object_id == 950)),
                "宠物强化应广播 AddBuff：{broadcast:?}");
        }
        {
            let mut guard = state.lock().unwrap();
            let (_, broadcast) = pump(&mut guard, 20_500 + duration as u64 * 1000);
            let m = guard.world.monsters.get(&950).unwrap();
            assert_eq!((m.min_dc, m.max_dc), (1, 5), "到期应恢复 DC");
            assert_eq!((m.min_ac, m.max_ac), (0, 0), "到期应恢复 AC");
            assert!(m.monster_buffs.is_empty());
            assert!(broadcast.iter().any(|m| matches!(m, ServerMessage::RemoveBuff {
                buff_type, object_id
            } if *buff_type == buff_type::PET_ENHANCER && *object_id == 950)),
                "到期应广播 RemoveBuff：{broadcast:?}");
        }
    }

    /// 阶段 36：毒雾消耗 5 护身符 + 5 绿毒，3×3 地面法术逐格结算并施加绿毒。
    #[test]
    fn poison_cloud_spawns_3x3_objects_and_applies_green_poison() {
        let state = local_shared("cloud");
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let (rx, uid_amulet, uid_poison);
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(60, 60, &[]));
            let mut c = base_character(1, "毒雾道士", 2, 40, 20, 20);
            c.mp = 1000;
            c.magics.push(learned(83, 3));
            rx = add_character(&mut guard, "tao83", c, 1, 7);
            let amulet = item_template(&guard, 8, 0);
            let poison = item_template(&guard, 8, 1);
            uid_amulet = equip_item(&mut guard, "tao83", 9, amulet, 10);
            uid_poison = equip_item(&mut guard, "tao83", 10, poison, 10);
            guard.world.monsters.insert(900, test_monster(900, 22, 20, 2000, 0));
            guard.time_ms = 10_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 83, direction: 2, target_id: 0, x: 21, y: 20, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 83, cast: true, .. })), "毒雾应 cast=true：{msgs:?}");
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::DeleteItem { unique_id, count: 5 } if *unique_id == uid_amulet)),
            "应扣 5 个护身符：{msgs:?}");
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::DeleteItem { unique_id, count: 5 } if *unique_id == uid_poison)),
            "应扣 5 份绿毒：{msgs:?}");
        let damage;
        {
            let guard = state.lock().unwrap();
            let ch = guard.accounts.get("tao83").unwrap().characters.first().unwrap();
            assert_eq!(ch.equipment[9].as_ref().unwrap().count, 5);
            assert_eq!(ch.equipment[10].as_ref().unwrap().count, 5);
            assert_eq!(guard.pending_magic.len(), 1);
            assert_eq!(guard.pending_magic[0].due_ms, 10_550, "延时 = MaxDistance*50+500");
            match &guard.pending_magic[0].kind {
                PendingMagicKind::PoisonCloud { x, y, damage: d, bonus } => {
                    assert_eq!((*x, *y), (21, 20));
                    assert_eq!(*bonus, 0, "poison_attack=0");
                    assert_eq!(*d, 65, "威力 = SC5 + round(40/4*4)+20 = 65");
                    damage = *d;
                }
                other => panic!("应生成 PoisonCloud，实际 {other:?}"),
            }
        }
        {
            let mut guard = state.lock().unwrap();
            let (_, broadcast) = pump(&mut guard, 10_550);
            let clouds: Vec<&crate::state::SpellObject> =
                guard.spell_objects.iter().filter(|s| s.spell == 83).collect();
            assert_eq!(clouds.len(), 9, "3×3 应生成 9 个地面法术对象");
            assert_eq!(clouds.iter().filter(|s| s.show).count(), 1, "仅首格 show=true");
            for s in &clouds {
                assert_eq!((s.cast_x, s.cast_y), (21, 20));
                assert_eq!(s.tick_speed_ms, 1000);
                assert_eq!(s.expire_time_ms, 10_550 + 6000);
                assert_eq!(s.value, damage);
                assert_eq!(s.bonus_dmg, 0);
                assert!(!s.param);
            }
            let spell_packets = broadcast.iter().filter(|m| matches!(m,
                ServerMessage::ObjectSpell { spell: 83, x: 21, y: 20, .. })).count();
            assert_eq!(spell_packets, 9, "应广播 9 个 S.ObjectSpell：{broadcast:?}");
            let m = guard.world.monsters.get(&900).unwrap();
            assert_eq!(m.poisons.len(), 1, "毒雾应施加绿毒");
            let p = &m.poisons[0];
            assert_eq!(p.ptype, poison_type::GREEN);
            assert_eq!(p.value, 5, "(MinSC+MaxSC)/2 + bonus = 5");
            assert_eq!(p.duration, 12);
            assert_eq!(p.tick_speed, 1000);
            assert_eq!(p.owner_session, Some(1));
            // 同一 tick：毒雾先 Attacked(damage)，随后 `process_poisons` 结算首跳绿毒 5。
            assert_eq!(m.hp, 2000 - damage - 5);
            assert!(broadcast.iter().any(|m| matches!(m,
                ServerMessage::ObjectPoisoned { object_id: 900, poison }
                    if *poison == poison_type::GREEN)),
                "中毒应广播 ObjectPoisoned：{broadcast:?}");
        }
    }

    /// 阶段 36：治愈圈 3×3 地面法术治疗友方（HealAmount=25）、伤害敌人并附加 SLOW。
    #[test]
    fn healing_circle_heals_allies_damages_enemies_and_regens_over_time() {
        let state = local_shared("circle");
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let rx;
        let max_hp;
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(60, 60, &[]));
            let mut c = base_character(1, "治愈道士", 2, 40, 20, 20);
            c.mp = 1000;
            c.magics.push(learned(86, 3));
            rx = add_character(&mut guard, "tao86", c, 1, 7);
            max_hp = {
                let ch = guard.accounts.get("tao86").unwrap().characters.first().unwrap();
                guard.derived_stats(ch).max_hp
            };
            assert!(max_hp > 100, "40 级道士最大生命应大于 100，实际 {max_hp}");
            guard.accounts.get_mut("tao86").unwrap().characters.first_mut().unwrap().hp = max_hp - 60;
            guard.world.monsters.insert(901, test_monster(901, 21, 20, 500, 0));
            guard.time_ms = 20_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 86, direction: 0, target_id: 0, x: 20, y: 20, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 86, cast: true, .. })), "治愈圈应 cast=true：{msgs:?}");
        let damage;
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic.len(), 1);
            assert_eq!(guard.pending_magic[0].due_ms, 21_700, "延时 = 500 + 1200");
            match &guard.pending_magic[0].kind {
                PendingMagicKind::HealingCircle { x, y, damage: d } => {
                    assert_eq!((*x, *y), (20, 20));
                    assert_eq!(*d, 5, "威力 = SC5 + 0");
                    damage = *d;
                }
                other => panic!("应生成 HealingCircle，实际 {other:?}"),
            }
        }
        {
            let mut guard = state.lock().unwrap();
            let (direct, broadcast) = pump(&mut guard, 21_700);
            let circles: Vec<&crate::state::SpellObject> =
                guard.spell_objects.iter().filter(|s| s.spell == 86).collect();
            assert_eq!(circles.len(), 9, "3×3 应生成 9 个治愈圈对象");
            assert_eq!(circles.iter().filter(|s| s.show).count(), 1);
            for s in &circles {
                assert_eq!((s.cast_x, s.cast_y), (20, 20));
                assert_eq!(s.tick_speed_ms, 400);
                assert_eq!(s.expire_time_ms, 21_700 + 10_000 + 5_000 * 3);
                assert_eq!(s.value, damage);
            }
            assert!(broadcast.iter().any(|m| matches!(m,
                ServerMessage::ObjectEffect { object_id: 7, effect, .. }
                    if *effect == spell_effect::HEALING)),
                "友方治疗应广播 ObjectEffect(Healing)：{broadcast:?}");
            let ch = guard.accounts.get("tao86").unwrap().characters.first().unwrap();
            // 同一 tick 的 `process_heal_regen` 立即结算一跳：5 + 40/10 + 25/10 = 11。
            assert_eq!(ch.heal_amount, 25 - 11);
            assert_eq!(ch.hp, max_hp - 60 + 11);
            assert_eq!(ch.heal_time_ms, 21_700 + HEAL_DELAY);
            assert!(direct.iter().any(|(sid, m)| *sid == 1
                && matches!(m, ServerMessage::HealthChanged { hp, .. } if *hp == max_hp - 49)),
                "回血应下发 HealthChanged：{direct:?}");
            let m = guard.world.monsters.get(&901).unwrap();
            assert_eq!(m.hp, 500 - damage, "敌对目标承受治愈圈伤害");
            assert_eq!(m.poisons.len(), 1);
            assert_eq!(m.poisons[0].ptype, poison_type::SLOW);
            assert!((5..=9).contains(&m.poisons[0].duration), "SLOW 持续 5+next_int(5)");
            assert_eq!(m.move_speed_ms, 700, "SLOW 首跳提速 +100");
        }
        {
            let mut guard = state.lock().unwrap();
            let (_, _) = pump(&mut guard, 22_301);
            let ch = guard.accounts.get("tao86").unwrap().characters.first().unwrap();
            // 第二跳：5 + 4 + 14/10(1) = 10。
            assert_eq!(ch.heal_amount, 14 - 10);
            assert_eq!(ch.hp, max_hp - 49 + 10);
        }
        {
            let mut guard = state.lock().unwrap();
            let (_, _) = pump(&mut guard, 22_902);
            let ch = guard.accounts.get("tao86").unwrap().characters.first().unwrap();
            // 第三跳：余量 4 <= 5 + 4，全部结算。
            assert_eq!(ch.heal_amount, 0);
            assert_eq!(ch.hp, max_hp - 60 + 25, "三次结算合计回满 25 点");
            assert!(ch.heal_time_ms == 22_902 + HEAL_DELAY);
        }
    }

    /// 阶段 36：困魔咒只扫描两行（Y-1 与 Y），命中怪物 ShockTime 并生成 8 个法术对象。
    #[test]
    fn trap_hexagon_scans_two_rows_and_spawns_eight_objects() {
        let state = local_shared("hex");
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let (rx, uid_amulet);
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(60, 60, &[]));
            let mut c = base_character(1, "困魔道士", 2, 40, 20, 20);
            c.mp = 1000;
            c.magics.push(learned(73, 2));
            rx = add_character(&mut guard, "tao73", c, 1, 7);
            let amulet_tpl = item_template(&guard, 8, 0);
            uid_amulet = equip_item(&mut guard, "tao73", 9, amulet_tpl, 3);
            guard.world.monsters.insert(900, test_monster(900, 22, 21, 500, 0));
            guard.time_ms = 10_000;
        }
        // 1. 中心 (22,20) 时怪物在 (22,21)（第 3 行）：C# 两行扫描不命中 → cast=false、不扣符。
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 73, direction: 2, target_id: 0, x: 22, y: 20, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 73, cast: false, .. })), "只扫两行应 cast=false：{msgs:?}");
        assert!(!msgs.iter().any(|m| matches!(m, ServerMessage::DeleteItem { .. })));
        {
            let guard = state.lock().unwrap();
            assert!(guard.pending_magic.is_empty());
            let ch = guard.accounts.get("tao73").unwrap().characters.first().unwrap();
            assert_eq!(ch.equipment[9].as_ref().unwrap().count, 3, "失败不扣护身符");
        }

        // 2. 把怪物移到 (22,20)（扫描的第 2 行）→ 命中并消耗 1 个护身符。
        {
            let mut guard = state.lock().unwrap();
            guard.world.monsters.get_mut(&900).unwrap().y = 20;
            ready_caster(&mut guard, "tao73", 1000);
            guard.time_ms = 15_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 73, direction: 2, target_id: 0, x: 22, y: 20, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 73, cast: true, .. })), "命中应 cast=true：{msgs:?}");
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::DeleteItem { unique_id, count: 1 } if *unique_id == uid_amulet)));
        {
            let guard = state.lock().unwrap();
            let ch = guard.accounts.get("tao73").unwrap().characters.first().unwrap();
            assert_eq!(ch.equipment[9].as_ref().unwrap().count, 2);
            assert_eq!(guard.pending_magic.len(), 1);
            assert_eq!(guard.pending_magic[0].due_ms, 15_500);
            match guard.pending_magic[0].kind {
                PendingMagicKind::TrapHexagon { x, y, value } => {
                    assert_eq!((x, y), (22, 20));
                    assert_eq!(value, (2 * 5 + 10) * 1000, "(level*5+10)*1000");
                }
                ref other => panic!("应生成 TrapHexagon，实际 {other:?}"),
            }
        }
        {
            let mut guard = state.lock().unwrap();
            let (_, broadcast) = pump(&mut guard, 15_500);
            let m = guard.world.monsters.get(&900).unwrap();
            assert_eq!(m.shock_time_ms, 15_500 + 20_000, "ShockTime = now + value");
            assert!(monster_incapacitated(m, 35_499));
            assert!(!monster_incapacitated(m, 35_500), "ShockTime 到点恢复");
            assert_eq!(guard.spell_objects.len(), 8, "应生成 8 个困魔咒法术对象");
            let mut coords: Vec<(i32, i32)> = guard.spell_objects.iter()
                .map(|s| (s.x, s.y)).collect();
            coords.sort();
            let mut expected = vec![
                (23, 18), (21, 18), (24, 19), (24, 21),
                (23, 22), (21, 22), (20, 19), (20, 21),
            ];
            expected.sort();
            assert_eq!(coords, expected, "8 个对象位置应按 PointMove 规则分布");
            for s in &guard.spell_objects {
                assert_eq!(s.spell, 73);
                assert_eq!(s.tick_speed_ms, 100);
                assert_eq!(s.expire_time_ms, 15_500 + 20_000);
                assert_eq!(s.target_object_id, 900);
                assert!(!s.show);
            }
            let spell_packets = broadcast.iter().filter(|m| matches!(m,
                ServerMessage::ObjectSpell { spell: 73, .. })).count();
            assert_eq!(spell_packets, 8, "应广播 8 个 S.ObjectSpell：{broadcast:?}");
        }
        {
            let mut guard = state.lock().unwrap();
            let (_, broadcast) = pump(&mut guard, 35_501);
            assert!(guard.spell_objects.is_empty(), "到期/解除后应移除全部困魔咒对象");
            let removes = broadcast.iter().filter(|m| matches!(m,
                ServerMessage::ObjectRemove { .. })).count();
            assert!(removes >= 8, "应广播 ObjectRemove：{broadcast:?}");
        }
    }

    /// 阶段 36：诅咒术命中判定、7×7 减速毒与负属性 Buff，未命中时不生效。
    #[test]
    fn curse_applies_slow_poison_and_stat_debuff_when_roll_passes() {
        let state = local_shared("curse");
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let (rx, uid_amulet);
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(60, 60, &[]));
            let mut c = base_character(1, "诅咒道士", 2, 40, 20, 20);
            c.mp = 1000;
            c.magics.push(learned(81, 3));
            rx = add_character(&mut guard, "tao81", c, 1, 7);
            let amulet_tpl = item_template(&guard, 8, 0);
            uid_amulet = equip_item(&mut guard, "tao81", 9, amulet_tpl, 4);
            guard.world.monsters.insert(902, test_monster(902, 24, 20, 500, 0));
            guard.time_ms = 10_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 81, direction: 2, target_id: 0, x: 24, y: 20, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 81, cast: true, .. })), "诅咒术应 cast=true：{msgs:?}");
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::DeleteItem { unique_id, count: 1 } if *unique_id == uid_amulet)));
        let damage;
        {
            let guard = state.lock().unwrap();
            let ch = guard.accounts.get("tao81").unwrap().characters.first().unwrap();
            assert_eq!(ch.equipment[9].as_ref().unwrap().count, 3);
            assert_eq!(guard.pending_magic.len(), 1);
            assert_eq!(guard.pending_magic[0].due_ms, 10_700, "延时 = 4*50+500");
            match guard.pending_magic[0].kind {
                PendingMagicKind::Curse { x, y, value, value2 } => {
                    assert_eq!((x, y), (24, 20));
                    assert_eq!(value, 25, "伤害 = SC5 + round(20/4*4)");
                    assert_eq!(value2, 1 + (3 + 1) * 2);
                    damage = value;
                }
                ref other => panic!("应生成 Curse，实际 {other:?}"),
            }
        }
        // 7×7 内只有怪物 902：让第一次 `next_int(10)` 落在 0..=3（命中）。
        {
            let mut guard = state.lock().unwrap();
            guard.rng = seed_for_mod(10, |r| r < 4);
            let (_, broadcast) = pump(&mut guard, 10_700);
            let m = guard.world.monsters.get(&902).unwrap();
            assert_eq!(m.poisons.len(), 1, "命中后应施加 SLOW 毒");
            let p = &m.poisons[0];
            assert_eq!(p.ptype, poison_type::SLOW);
            assert_eq!(p.value, 9);
            assert_eq!(p.duration, damage as i64);
            assert_eq!(p.tick_speed, 1000);
            assert_eq!(m.monster_buffs.len(), 1, "命中后应加 CURSE Buff");
            let b = &m.monster_buffs[0];
            assert_eq!(b.buff_type, buff_type::CURSE);
            assert_eq!(find_stat(&b.stats, stat::MAX_DC_RATE_PERCENT), Some(-9));
            assert_eq!(find_stat(&b.stats, stat::MAX_MC_RATE_PERCENT), Some(-9));
            assert_eq!(find_stat(&b.stats, stat::MAX_SC_RATE_PERCENT), Some(-9));
            assert_eq!(find_stat(&b.stats, stat::ATTACK_SPEED_RATE_PERCENT), Some(0),
                "怪物不扣攻速");
            assert_eq!(b.expire_time_ms, damage as i64 * 1000);
            assert!(broadcast.iter().any(|m| matches!(m,
                ServerMessage::ObjectPoisoned { object_id: 902, poison }
                    if *poison == poison_type::SLOW)),
                "SLOW 应广播 ObjectPoisoned：{broadcast:?}");
            // 同 tick 的 `process_poisons` 对 SLOW 首跳提速 +100。
            assert_eq!(m.move_speed_ms, 700);
            assert_eq!(m.attack_speed_ms, 1400);
        }

        // 未命中：`next_int(10) >= 4` → 不加毒、不加 Buff、不扣血。
        {
            let mut guard = state.lock().unwrap();
            guard.world.monsters.insert(903, test_monster(903, 24, 24, 500, 0));
            ready_caster(&mut guard, "tao81", 1000);
            guard.time_ms = 20_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 81, direction: 2, target_id: 0, x: 24, y: 24, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 81, cast: true, .. })));
        {
            let mut guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic.last().unwrap().due_ms, 20_700);
            guard.rng = seed_for_mod(10, |r| r >= 4);
            let _ = pump(&mut guard, 20_700);
            let m = guard.world.monsters.get(&903).unwrap();
            assert!(m.poisons.is_empty(), "判定失败不施加 SLOW");
            assert!(m.monster_buffs.is_empty(), "判定失败不加 CURSE Buff");
            assert_eq!(m.hp, 500);
        }
    }

    /// 阶段 36：瘟疫术 3×3 按 next_int(15) 选毒、怪物受伤、玩家扣 MP。
    #[test]
    fn plague_poisons_monsters_and_drains_player_mp() {
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        // ---- 怪物目标：next_int(15) 落在 5..=9 → 使用所带绿毒（GREEN） ----
        let state = local_shared("plague");
        let (rx, uid_amulet, uid_poison);
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(60, 60, &[]));
            let mut c = base_character(1, "瘟疫道士", 2, 40, 20, 20);
            c.mp = 500;
            c.magics.push(learned(82, 3));
            rx = add_character(&mut guard, "tao82", c, 1, 7);
            let amulet = item_template(&guard, 8, 0);
            let poison = item_template(&guard, 8, 1);
            uid_amulet = equip_item(&mut guard, "tao82", 9, amulet, 3);
            uid_poison = equip_item(&mut guard, "tao82", 10, poison, 3);
            guard.world.monsters.insert(904, test_monster(904, 19, 20, 500, 0));
            guard.time_ms = 10_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 82, direction: 2, target_id: 0, x: 19, y: 20, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 82, cast: true, .. })), "瘟疫术应 cast=true：{msgs:?}");
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::DeleteItem { unique_id, count: 1 } if *unique_id == uid_amulet)));
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::DeleteItem { unique_id, count: 1 } if *unique_id == uid_poison)),
            "应消耗 1 份绿毒：{msgs:?}");
        let damage;
        {
            let guard = state.lock().unwrap();
            let ch = guard.accounts.get("tao82").unwrap().characters.first().unwrap();
            assert_eq!(ch.mp, 490, "瘟疫蓝耗 = max_sc + min_sc");
            assert_eq!(ch.equipment[9].as_ref().unwrap().count, 2);
            assert_eq!(ch.equipment[10].as_ref().unwrap().count, 2);
            assert_eq!(guard.pending_magic.len(), 1);
            assert_eq!(guard.pending_magic[0].due_ms, 10_550);
            match &guard.pending_magic[0].kind {
                PendingMagicKind::Plague { x, y, damage: d, ptype } => {
                    assert_eq!((*x, *y), (19, 20));
                    assert_eq!(*ptype, poison_type::GREEN);
                    assert_eq!(*d, 5, "魔法威力 0 → 伤害 = SC5");
                    damage = *d;
                }
                other => panic!("应生成 Plague，实际 {other:?}"),
            }
        }
        {
            let mut guard = state.lock().unwrap();
            guard.rng = seed_for_mod(15, |r| (5..=9).contains(&r));
            let (_, broadcast) = pump(&mut guard, 10_550);
            let m = guard.world.monsters.get(&904).unwrap();
            assert_eq!(m.poisons.len(), 1);
            let p = &m.poisons[0];
            assert_eq!(p.ptype, poison_type::GREEN);
            assert_eq!(p.value, damage + (3 + 1) * 2, "毒值 = damage + (level+1)*2");
            assert_eq!(p.duration, (2 * (3 + 1) + damage / 10) as i64);
            assert_eq!(p.tick_speed, 1000);
            // 同 tick：先 Attacked(max_sc*2 = 10)，再 `process_poisons` 首跳 green value。
            assert_eq!(m.hp, 500 - 10 - (damage + (3 + 1) * 2));
            assert!(broadcast.iter().any(|m| matches!(m,
                ServerMessage::ObjectPoisoned { object_id: 904, poison }
                    if *poison == poison_type::GREEN)),
                "应广播 ObjectPoisoned(GREEN)：{broadcast:?}");
        }

        // ---- 玩家目标：next_int(15) 落在 10..=14 → NONE 不施毒，但仍吸蓝 + 伤害 ----
        let state2 = local_shared("plaguep");
        let (rx2, victim_hp);
        {
            let mut guard = state2.lock().unwrap();
            guard.grid = Some(test_grid(60, 60, &[]));
            let mut c = base_character(1, "瘟疫道士2", 2, 40, 20, 20);
            c.mp = 500;
            c.a_mode = pk::attack_mode::ALL;
            c.magics.push(learned(82, 3));
            rx2 = add_character(&mut guard, "tao82p", c, 1, 7);
            let amulet_tpl = item_template(&guard, 8, 0);
            let green_tpl = item_template(&guard, 8, 1);
            equip_item(&mut guard, "tao82p", 9, amulet_tpl, 3);
            equip_item(&mut guard, "tao82p", 10, green_tpl, 3);
            let mut v = base_character(1, "受术者", 0, 40, 20, 22);
            v.mp = 1000;
            victim_hp = v.hp;
            add_character(&mut guard, "victim82", v, 2, 8);
            guard.time_ms = 10_000;
        }
        cast_magic(&state2, &logs, 1, CastRequest {
            spell: 82, direction: 2, target_id: 0, x: 20, y: 21, spell_target_lock: false,
        });
        let msgs = drain(&rx2);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 82, cast: true, .. })), "瘟疫术(玩家)应 cast=true：{msgs:?}");
        {
            let mut guard = state2.lock().unwrap();
            assert_eq!(guard.pending_magic.len(), 1);
            assert_eq!(guard.pending_magic[0].due_ms, 10_550);
            guard.rng = seed_for_mod(15, |r| r >= 10);
            let (direct, _) = pump(&mut guard, 10_550);
            let drain_mp = damage + (3 + 1) * 2;
            let want_mp = 1000 - (damage + (3 + 1) * 2);
            assert!(direct.iter().any(|(sid, m)| *sid == 2
                && matches!(m, ServerMessage::HealthChanged { mp, .. } if *mp == want_mp)),
                "玩家目标应扣 {} 点 MP 并下发 HealthChanged：{direct:?}", drain_mp);
            let victim = guard.accounts.get("victim82").unwrap().characters.first().unwrap();
            assert_eq!(victim.mp, want_mp);
            assert!(victim.poisons.is_empty(), "NONE 毒分支不应施毒");
            assert!(victim.hp <= victim_hp, "玩家目标应承受 max_sc*2 伤害或被闪避");
        }
    }

    /// 阶段 36：复生术完整时间线（施法 → 到期 RequestReincarnation → 接受复活 → 取消/超时）。
    #[test]
    fn reincarnation_timeline_accept_cancel_and_timeout() {
        let state = local_shared("reinc");
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let (rx1, rx2, uid_charm, maps);
        {
            let mut guard = state.lock().unwrap();
            let grid = test_grid(60, 60, &[]);
            guard.grid = Some(grid.clone());
            guard.grids.insert("0".into(), grid);
            // 避免 `teleport_player` 重新构建整张比奇省世界。
            guard.world.built = true;
            guard.world.map_file = "0".into();
            let mut c1 = base_character(1, "复活道士", 2, 20, 20, 20);
            c1.mp = 1000;
            c1.magics.push(learned(79, 3));
            rx1 = add_character(&mut guard, "priest", c1, 1, 7);
            let mut c2 = base_character(1, "阵亡者", 0, 40, 20, 22);
            c2.dead = true;
            c2.hp = 0;
            rx2 = add_character(&mut guard, "deadguy", c2, 2, 8);
            let charm = item_template(&guard, 8, 3);
            uid_charm = equip_item(&mut guard, "priest", 9, charm, 2);
            guard.time_ms = 10_000;
            maps = Arc::new(guard.maps.clone());
        }

        // 1. 施法：cast=false、写双方复生状态、生成 5000ms 法术对象、扣 1 张复活符。
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 79, direction: 2, target_id: 8, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs1 = drain(&rx1);
        assert!(msgs1.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 79, cast: false, .. })), "复生施法应 cast=false：{msgs1:?}");
        assert!(msgs1.iter().any(|m| matches!(m,
            ServerMessage::DeleteItem { unique_id, count: 1 } if *unique_id == uid_charm)),
            "应扣 1 张复活符：{msgs1:?}");
        assert!(msgs1.iter().any(|m| matches!(m,
            ServerMessage::Chat { message, .. } if message.contains("正在复活") && message.contains("阵亡者"))),
            "附近玩家应收到广播聊天：{msgs1:?}");
        let msgs2 = drain(&rx2);
        assert!(msgs2.iter().any(|m| matches!(m,
            ServerMessage::Chat { message, .. } if message.contains("正在复活"))),
            "目标应收到广播聊天：{msgs2:?}");
        {
            let guard = state.lock().unwrap();
            let caster = guard.accounts.get("priest").unwrap().characters.first().unwrap();
            assert!(caster.reincarnation_ready);
            assert!(caster.active_reincarnation);
            assert_eq!(caster.reincarnation_target, Some(2));
            assert_eq!(caster.reincarnation_expire_time_ms, 10_000 + 5_000 + 5_000,
                "CastTime = |(3+1)*1000 - 9000| = 5000，Ready 后 +5000");
            assert_eq!(caster.equipment[9].as_ref().unwrap().count, 1);
            let target = guard.accounts.get("deadguy").unwrap().characters.first().unwrap();
            assert!(target.dead);
            assert_eq!(target.reincarnation_host, Some(1));
            assert_eq!(guard.pending_magic.len(), 1);
            assert_eq!(guard.pending_magic[0].due_ms, 15_000);
            assert!(matches!(guard.pending_magic[0].kind,
                PendingMagicKind::ReincarnationComplete { target: 2 }));
            assert_eq!(guard.spell_objects.len(), 1);
            let so = &guard.spell_objects[0];
            assert_eq!(so.spell, 79);
            assert_eq!(so.expire_time_ms, 15_000);
            assert_eq!(so.tick_speed_ms, 1000);
            assert_eq!((so.x, so.y), (20, 20));
            assert!(so.show);
        }

        // 2. 到期：给目标发 RequestReincarnation；法术对象到期写 Ready 并发 CancelReincarnation。
        {
            let mut guard = state.lock().unwrap();
            let (direct, broadcast) = pump(&mut guard, 15_001);
            assert!(direct.iter().any(|(sid, m)| *sid == 2
                && matches!(m, ServerMessage::RequestReincarnation)),
                "复生就绪应给目标发 RequestReincarnation：{direct:?}");
            assert!(direct.iter().any(|(sid, m)| *sid == 1
                && matches!(m, ServerMessage::CancelReincarnation)),
                "法术对象到期应给施法者发 CancelReincarnation：{direct:?}");
            assert!(broadcast.iter().any(|m| matches!(m,
                ServerMessage::ObjectRemove { object_id } if *object_id == 0x4000_0000)),
                "应移除复生法术对象：{broadcast:?}");
            assert!(guard.spell_objects.is_empty());
            let caster = guard.accounts.get("priest").unwrap().characters.first().unwrap();
            assert!(caster.reincarnation_ready);
            assert!(!caster.active_reincarnation);
            assert_eq!(caster.reincarnation_expire_time_ms, 15_001 + 6_000);
            assert_eq!(caster.reincarnation_target, Some(2));
        }

        // 3. `C.AcceptReincarnation`：目标半血复活、下发 Revived 并广播 ObjectRevived。
        {
            // 无 Host 准备时提示复活失败（先验证错误分支前先走正常流程）。
            pk::accept_reincarnation(&state, &logs, maps.clone(), 2);
            let msgs2 = drain(&rx2);
            assert!(msgs2.iter().any(|m| matches!(m, ServerMessage::Revived)),
                "接受复生应回 S.Revived：{msgs2:?}");
            let msgs1 = drain(&rx1);
            assert!(msgs1.iter().any(|m| matches!(m,
                ServerMessage::ObjectRevived { object_id: 8, effect: true })),
                "应广播 ObjectRevived：{msgs1:?}");
            let guard = state.lock().unwrap();
            let target = guard.accounts.get("deadguy").unwrap().characters.first().unwrap();
            assert!(!target.dead);
            assert_eq!(target.reincarnation_host, None);
            let max_hp = guard.derived_stats(target).max_hp;
            assert_eq!(target.hp, (max_hp / 2).max(1), "复活后 HP = MaxHP/2");
        }

        // 4. 目标不再死亡 → `process_reincarnation_timeouts` 清理施法者状态。
        {
            let mut guard = state.lock().unwrap();
            let _ = pump(&mut guard, 15_002);
            let caster = guard.accounts.get("priest").unwrap().characters.first().unwrap();
            assert!(!caster.reincarnation_ready && !caster.active_reincarnation);
            assert_eq!(caster.reincarnation_target, None);
        }

        // 5. 再次施法后 `C.CancelReincarnation`：下一帧提示复生失败并移除法术对象。
        {
            let mut guard = state.lock().unwrap();
            let target = guard.accounts.get_mut("deadguy").unwrap().characters.first_mut().unwrap();
            target.dead = true;
            target.hp = 0;
            target.map = "0".into();
            target.x = 20;
            target.y = 22;
            ready_caster(&mut guard, "priest", 1000);
            guard.time_ms = 30_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 79, direction: 2, target_id: 8, x: 0, y: 0, spell_target_lock: false,
        });
        let _ = drain(&rx1);
        let _ = drain(&rx2);
        {
            let guard = state.lock().unwrap();
            let caster = guard.accounts.get("priest").unwrap().characters.first().unwrap();
            assert!(caster.reincarnation_ready && caster.active_reincarnation);
            assert_eq!(caster.reincarnation_expire_time_ms, 30_000 + 5_000 + 5_000);
            assert!(caster.equipment[9].is_none(), "最后 1 张复活符消耗后槽位清空");
            assert_eq!(guard.pending_magic.last().unwrap().due_ms, 35_000);
        }
        pk::cancel_reincarnation(&state, 1);
        {
            let mut guard = state.lock().unwrap();
            assert_eq!(guard.accounts.get("priest").unwrap().characters[0]
                .reincarnation_expire_time_ms, 30_000, "取消把过期时间置为当前时间");
            let (direct, _) = pump(&mut guard, 30_000);
            assert!(direct.iter().any(|(sid, m)| *sid == 1
                && matches!(m, ServerMessage::Chat { message, chat_type: 2 }
                    if message == "复生失败")),
                "取消/超时应提示复生失败：{direct:?}");
            let caster = guard.accounts.get("priest").unwrap().characters.first().unwrap();
            assert!(!caster.reincarnation_ready && !caster.active_reincarnation);
            assert_eq!(caster.reincarnation_target, None);
        }
        {
            let mut guard = state.lock().unwrap();
            let (direct, broadcast) = pump(&mut guard, 30_001);
            assert!(direct.iter().any(|(sid, m)| *sid == 1
                && matches!(m, ServerMessage::CancelReincarnation)),
                "ActiveReincarnation=false 应移除法术对象并发 CancelReincarnation：{direct:?}");
            assert!(broadcast.iter().any(|m| matches!(m, ServerMessage::ObjectRemove { .. })));
            assert!(guard.spell_objects.is_empty());
            // 35_000 的 ReincarnationComplete 已不再 Ready → 不给目标发 RequestReincarnation。
            let (direct3, _) = pump(&mut guard, 35_000);
            assert!(!direct3.iter().any(|(sid, m)| *sid == 2
                && matches!(m, ServerMessage::RequestReincarnation)),
                "未 Ready 不应发 RequestReincarnation：{direct3:?}");
        }

        // 6. 无 Host 的 `AcceptReincarnation` 应提示复活失败。
        {
            pk::accept_reincarnation(&state, &logs, maps.clone(), 2);
            let msgs2 = drain(&rx2);
            assert!(msgs2.iter().any(|m| matches!(m,
                ServerMessage::Chat { message, chat_type: 1 } if message == "复活失败")),
                "无 Host 接受复生应提示复活失败：{msgs2:?}");
            let _ = &logs;
        }
    }

    /// 火墙(39)：施法 +500ms 后以落点为中心生成落点 + 上/右/下/左 共 5 格，
    /// 每格 `ExpireTime = now + (10 + value/2) * 1000`、`TickSpeed = 2000`；
    /// 同格已有火墙不再叠加，到期移除 `S.ObjectRemove`（C# `Map.cs:1167-1245`）。
    #[test]
    fn firewall_cast_spawns_cross_cells_expires_and_skips_existing() {
        let state = test_shared();
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let rx;
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(40, 40, &[]));
            if let Some(entry) = guard.maps.iter_mut().find(|m| m.file == "0") {
                entry.safe_zones.clear();
                entry.fire_wall_limit = false;
                entry.fire_wall_count = 0;
            }
            let mut c = base_character(1, "火墙", 1, 40, 20, 20);
            c.mp = 5000;
            c.magics.push(learned(39, 2));
            rx = add_character(&mut guard, "firewall", c, 1, 7);
            guard.world.monsters.clear();
            guard.time_ms = 5_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 39, direction: 2, target_id: 0, x: 21, y: 20, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 39, cast: true, .. })),
            "火墙应回 S.Magic(cast=true): {msgs:?}");
        let damage;
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic.len(), 1);
            assert_eq!(guard.pending_magic[0].due_ms, 5_500, "+500ms 延迟");
            match &guard.pending_magic[0].kind {
                PendingMagicKind::FireWall { x, y, damage: d, cast_id } => {
                    assert_eq!((*x, *y, *cast_id), (21, 20, 1));
                    damage = *d;
                }
                other => panic!("应为 FireWall: {other:?}"),
            }
            assert!(damage > 0);
            assert!(guard.spell_objects.is_empty(), "延迟未到不应生成火墙");
        }
        let (_, broadcast) = {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 5_500)
        };
        let expire_ms = 5_500 + (10 + damage / 2) as u64 * 1000;
        {
            let guard = state.lock().unwrap();
            let mut cells: Vec<(i32, i32)> = guard.spell_objects.iter().map(|s| (s.x, s.y)).collect();
            cells.sort();
            assert_eq!(cells, vec![(20, 20), (21, 19), (21, 20), (21, 21), (22, 20)],
                "落点 + 上/右/下/左 共 5 格");
            for so in &guard.spell_objects {
                assert_eq!(so.spell, 39);
                assert_eq!(so.value, damage);
                assert_eq!(so.tick_speed_ms, 2000);
                assert_eq!(so.expire_time_ms, expire_ms, "到期 = now + (10 + value/2) 秒");
                assert_eq!(so.cast_instance_id, 1);
            }
        }
        assert_eq!(broadcast.iter().filter(|m| matches!(m,
            ServerMessage::ObjectSpell { spell: 39, .. })).count(), 5,
            "5 格应各广播 S.ObjectSpell: {broadcast:?}");

        // 同一落点再次施放：批次号 +1、仍入队延时，但 5 格都已有火墙 → 不新增对象。
        {
            let mut guard = state.lock().unwrap();
            guard.time_ms = 8_000;
            let ch = &mut guard.accounts.get_mut("firewall").unwrap().characters[0];
            ch.magics[0].cast_time_ms = 0;
            ch.action_time_ms = 0; ch.spell_time_ms = 0; ch.attack_time_ms = 0;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 39, direction: 2, target_id: 0, x: 21, y: 20, spell_target_lock: false,
        });
        let _ = drain(&rx);
        {
            let mut guard = state.lock().unwrap();
            assert!(matches!(&guard.pending_magic[0].kind,
                PendingMagicKind::FireWall { cast_id: 2, .. }), "第二批批次号应为 2");
            let _ = pump(&mut guard, 8_500);
            assert_eq!(guard.spell_objects.len(), 5, "同格已有火墙不应重复生成");
            assert!(guard.spell_objects.iter().all(|s| s.cast_instance_id == 1),
                "旧火墙保持原批次");
        }
        // 到期：全部移除并广播 ObjectRemove。
        let (_, broadcast) = {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, expire_ms + 1)
        };
        {
            let guard = state.lock().unwrap();
            assert!(guard.spell_objects.is_empty(), "过 ExpireTime 应全部移除");
        }
        assert_eq!(broadcast.iter().filter(|m| matches!(m, ServerMessage::ObjectRemove { .. })).count(), 5);
    }

    /// `FIREWALLLIMIT` + `FIREWALLCOUNT(n)`（C# `HumanObject.cs:4200-4259`）：
    /// 批次数达到上限时回收 `CastInstanceId` 最旧的一批；`DefaultIfEmpty(0)` 使空集也计 1 批，
    /// 因此 `FireWallCount=1` 且无火墙可回收时会提示“无法回收现有火墙，请稍候。”并中止。
    #[test]
    fn firewall_limit_recycles_oldest_cast_and_aborts_when_nothing_to_replace() {
        let state = test_shared();
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let rx;
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(60, 40, &[]));
            if let Some(entry) = guard.maps.iter_mut().find(|m| m.file == "0") {
                entry.safe_zones.clear();
                entry.fire_wall_limit = true;
                entry.fire_wall_count = 3;
            }
            let mut c = base_character(1, "火墙上限", 1, 40, 20, 20);
            c.mp = 50_000;
            c.magics.push(learned(39, 2));
            rx = add_character(&mut guard, "firewall_limit", c, 1, 7);
            guard.world.monsters.clear();
        }
        let mut t = 5_000u64;
        for i in 0..3 {
            {
                let mut guard = state.lock().unwrap();
                guard.time_ms = t;
                let ch = &mut guard.accounts.get_mut("firewall_limit").unwrap().characters[0];
                ch.magics[0].cast_time_ms = 0;
                ch.action_time_ms = 0; ch.spell_time_ms = 0; ch.attack_time_ms = 0;
            }
            cast_magic(&state, &logs, 1, CastRequest {
                spell: 39, direction: 2, target_id: 0, x: 15 + i * 4, y: 20,
                spell_target_lock: false,
            });
            let _ = drain(&rx);
            let mut guard = state.lock().unwrap();
            let _ = pump(&mut guard, t + 500);
            t += 2_500;
        }
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.spell_objects.len(), 15, "3 批 × 5 格");
            let ids: HashSet<u32> = guard.spell_objects.iter().map(|s| s.cast_instance_id).collect();
            assert_eq!(ids, [1u32, 2, 3].into_iter().collect());
        }
        // 第 4 批：批次数 3 >= FireWallCount(3) → 回收最旧一批（cast_id=1）后再生成。
        {
            let mut guard = state.lock().unwrap();
            guard.time_ms = t;
            let ch = &mut guard.accounts.get_mut("firewall_limit").unwrap().characters[0];
            ch.magics[0].cast_time_ms = 0;
            ch.action_time_ms = 0; ch.spell_time_ms = 0; ch.attack_time_ms = 0;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 39, direction: 2, target_id: 0, x: 27, y: 20, spell_target_lock: false,
        });
        let _ = drain(&rx);
        {
            let mut guard = state.lock().unwrap();
            let _ = pump(&mut guard, t + 500);
            let ids: Vec<u32> = guard.spell_objects.iter().map(|s| s.cast_instance_id).collect();
            assert_eq!(ids.iter().filter(|id| **id == 1).count(), 0, "最旧一批已回收");
            assert_eq!(ids.iter().filter(|id| **id == 4).count(), 5, "新一批 5 格已生成");
            assert_eq!(guard.spell_objects.len(), 15, "回收 5 + 新增 5");
        }
        // FireWallCount=1 且地图上没有自己的火墙：空集按 1 批 → 进入回收分支但无批可回收 → 提示并中止。
        {
            let mut guard = state.lock().unwrap();
            guard.spell_objects.clear();
            if let Some(entry) = guard.maps.iter_mut().find(|m| m.file == "0") {
                entry.fire_wall_count = 1;
            }
            guard.time_ms = t + 5_000;
            let ch = &mut guard.accounts.get_mut("firewall_limit").unwrap().characters[0];
            ch.magics[0].cast_time_ms = 0;
            ch.action_time_ms = 0; ch.spell_time_ms = 0; ch.attack_time_ms = 0;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 39, direction: 2, target_id: 0, x: 27, y: 20, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Chat { message, .. } if message == "无法回收现有火墙，请稍候。")),
            "无可回收批次应提示: {msgs:?}");
        let guard = state.lock().unwrap();
        assert!(guard.pending_magic.is_empty(), "中止后不再入队延时火墙");
        assert!(guard.spell_objects.is_empty());
    }

    /// 魔法盾(43)：+500ms 加 Buff，时长 `GetPower(MC+15)` 秒、减伤 `(Level+2)*10%`；
    /// 受击时伤害减免生效且剩余时长按 `(damage - armour) * 60ms` 缩短；已有盾时再次施放不刷新。
    #[test]
    fn magic_shield_buff_reduces_damage_decays_on_hit_and_blocks_recast() {
        let state = test_shared();
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let rx;
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(40, 40, &[]));
            if let Some(entry) = guard.maps.iter_mut().find(|m| m.file == "0") {
                entry.safe_zones.clear();
            }
            let mut c = base_character(1, "魔法盾", 1, 40, 10, 20);
            c.mp = 5000;
            c.magics.push(learned(43, 2));
            rx = add_character(&mut guard, "shield", c, 1, 7);
            guard.world.monsters.clear();
            guard.time_ms = 5_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 43, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 43, cast: true, .. })), "应回 S.Magic: {msgs:?}");
        let value;
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic.len(), 1);
            assert_eq!(guard.pending_magic[0].due_ms, 5_500);
            match &guard.pending_magic[0].kind {
                PendingMagicKind::MagicShield { value: v } => {
                    value = *v;
                    assert!(*v > 0, "GetPower(MC+15) 应为正秒数");
                }
                other => panic!("应为 MagicShield: {other:?}"),
            }
        }
        let (direct, broadcast) = {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 5_500)
        };
        assert!(direct.iter().any(|(sid, m)| *sid == 1 && matches!(m,
            ServerMessage::AddBuff(b) if b.buff_type == buff_type::MAGIC_SHIELD)),
            "本人应收到 S.AddBuff(MagicShield): {direct:?}");
        assert!(broadcast.iter().any(|m| matches!(m,
            ServerMessage::ObjectEffect { object_id: 7, effect, .. }
                if *effect == spell_effect::MAGIC_SHIELD_UP)),
            "应广播 ObjectEffect(MagicShieldUp): {broadcast:?}");
        let base_expire = value as i64 * 1000;
        {
            let guard = state.lock().unwrap();
            let ch = &guard.accounts.get("shield").unwrap().characters[0];
            let buff = ch.buffs.iter().find(|b| b.buff_type == buff_type::MAGIC_SHIELD)
                .expect("魔法盾 Buff");
            assert_eq!(buff.expire_time_ms, base_expire, "时长 = GetPower(MC+15) 秒");
            assert_eq!(buff.stats, vec![(stat::DAMAGE_REDUCTION_PERCENT, 40)],
                "2 级 = (Level+2)*10% 伤害减免");
            assert_eq!(guard.derived_stats(ch).damage_reduction_percent, 40);
        }

        // 另一个法师（All 模式）用火球攻击带盾玩家：伤害先减 40% 再扣 MAC 护甲（此处 MAC 0）。
        let rx2;
        {
            let mut guard = state.lock().unwrap();
            let mut a = base_character(1, "法师", 1, 40, 13, 20);
            a.mp = 5000;
            a.a_mode = 5;
            a.magics.push(learned(31, 1));
            rx2 = add_character(&mut guard, "attacker", a, 2, 8);
            guard.time_ms = 5_600;
        }
        cast_magic(&state, &logs, 2, CastRequest {
            spell: 31, direction: 6, target_id: 7, x: 10, y: 20, spell_target_lock: false,
        });
        let amsgs = drain(&rx2);
        let raw_damage;
        {
            let guard = state.lock().unwrap();
            let p = guard.pending_magic.iter().find(|p| p.spell == 31)
                .unwrap_or_else(|| panic!("火球待结算 missing, pending={:?}, amsgs={:?}",
                    guard.pending_magic, amsgs));
            raw_damage = match &p.kind {
                PendingMagicKind::SingleDamage { damage, .. } => *damage,
                other => panic!("应为 SingleDamage: {other:?}"),
            };
        }
        let hp_before = {
            let guard = state.lock().unwrap();
            guard.accounts.get("shield").unwrap().characters[0].hp
        };
        let _ = {
            let mut guard = state.lock().unwrap();
            // 火球飞行延迟 = 距离 3 × 50 + 500 = 650ms（5600 + 650 = 6250 到期）。
            pump(&mut guard, 6_300)
        };
        let expected = raw_damage - raw_damage * 40 / 100;
        assert!(expected < raw_damage);
        let expire_after_hit = base_expire - expected as i64 * 60;
        {
            let guard = state.lock().unwrap();
            let ch = &guard.accounts.get("shield").unwrap().characters[0];
            assert_eq!(ch.hp, hp_before - expected,
                "魔法盾 40% 减伤应生效（raw {raw_damage} → {expected}）");
            let buff = ch.buffs.iter().find(|b| b.buff_type == buff_type::MAGIC_SHIELD).unwrap();
            assert_eq!(buff.expire_time_ms, expire_after_hit,
                "命中后按 (damage - armour) * 60ms 缩短剩余时长");
        }
        // 已有魔法盾时再次施放：CompleteMagic 直接 return（不重加、不刷新时长）。
        {
            let mut guard = state.lock().unwrap();
            guard.time_ms = 9_000;
            let ch = &mut guard.accounts.get_mut("shield").unwrap().characters[0];
            ch.magics.iter_mut().find(|m| m.spell == 43).unwrap().cast_time_ms = 0;
            ch.action_time_ms = 0; ch.spell_time_ms = 0; ch.attack_time_ms = 0;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 43, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        let _ = drain(&rx);
        {
            let mut guard = state.lock().unwrap();
            assert!(matches!(&guard.pending_magic.iter().find(|p| p.spell == 43).map(|p| &p.kind),
                Some(PendingMagicKind::MagicShield { .. })), "再次施放仍会排延时");
            let _ = pump(&mut guard, 9_500);
            let ch = &guard.accounts.get("shield").unwrap().characters[0];
            let shields: Vec<_> = ch.buffs.iter()
                .filter(|b| b.buff_type == buff_type::MAGIC_SHIELD).collect();
            assert_eq!(shields.len(), 1, "不产生第二个魔法盾 Buff");
            // 旧 Buff 只按时间扣减（9_500 - 上次 process_buffs 的 last_time 5_500 = 4_000ms），
            // 没有被重置为 GetPower(...) 秒。
            assert_eq!(shields[0].expire_time_ms, expire_after_hit - 4_000,
                "已有魔法盾时再次施放不应刷新时长");
        }
    }

    /// 冰咆哮(50)/流星打击(52)：按 C# `Map.cs:1696-1812` 以落点 5×5 逐格生成
    /// （`StartTime=now+800`、`ExpireTime=now+3000`、`TickSpeed=440`，仅第一格 `Show=true` 产生
    /// `S.ObjectSpell`）；结算要求施法者 `ActiveBlizzard` 为真（受击/换图/到期清除）。
    #[test]
    fn blizzard_and_meteor_strike_spawn_5x5_and_require_active_blizzard() {
        let state = test_shared();
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let rx;
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(40, 40, &[]));
            if let Some(entry) = guard.maps.iter_mut().find(|m| m.file == "0") {
                entry.safe_zones.clear();
            }
            let mut c = base_character(1, "冰法", 1, 40, 20, 20);
            c.mp = 50_000;
            c.magics.push(learned(50, 2));
            c.magics.push(learned(52, 1));
            rx = add_character(&mut guard, "ice", c, 1, 7);
            guard.world.monsters.clear();
            guard.world.monsters.insert(900, test_monster(900, 21, 20, 100_000, 0));
            guard.time_ms = 5_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 50, direction: 2, target_id: 0, x: 21, y: 20, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 50, cast: true, .. })));
        let damage;
        {
            let guard = state.lock().unwrap();
            assert!(guard.accounts.get("ice").unwrap().characters[0].active_blizzard,
                "冰咆哮施放后 ActiveBlizzard=true");
            assert_eq!(guard.pending_magic.len(), 1);
            assert_eq!(guard.pending_magic[0].due_ms, 5_500);
            match &guard.pending_magic[0].kind {
                PendingMagicKind::Blizzard { x, y, damage: d } => {
                    assert_eq!((*x, *y), (21, 20));
                    damage = *d;
                }
                other => panic!("应为 Blizzard: {other:?}"),
            }
        }
        let (_, broadcast) = {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 5_500)
        };
        assert_eq!(broadcast.iter().filter(|m| matches!(m,
            ServerMessage::ObjectSpell { spell: 50, .. })).count(), 1,
            "5×5 只有 Show=true 的第一格广播 S.ObjectSpell: {broadcast:?}");
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.spell_objects.len(), 25, "5×5 格");
            let xs: HashSet<i32> = guard.spell_objects.iter().map(|s| s.x).collect();
            let ys: HashSet<i32> = guard.spell_objects.iter().map(|s| s.y).collect();
            assert_eq!(xs, (19..=23).collect());
            assert_eq!(ys, (18..=22).collect());
            for so in &guard.spell_objects {
                assert_eq!(so.spell, 50);
                assert_eq!(so.value, damage);
                assert_eq!(so.tick_speed_ms, 440);
                assert_eq!(so.expire_time_ms, 8_500, "ExpireTime = now + 3000");
                assert_eq!(so.start_time_ms, 6_300, "StartTime = now + 800");
                assert_eq!((so.cast_x, so.cast_y), (21, 20), "CastLocation = 落点");
            }
            assert_eq!(guard.spell_objects.iter().filter(|s| s.show).count(), 1);
            assert_eq!(guard.world.monsters.get(&900).unwrap().hp, 100_000,
                "StartTime 未到不结算");
            assert!(broadcast.iter().any(|m| matches!(m,
                ServerMessage::ObjectSpell { spell: 50, x: 21, y: 20, .. })));
        }
        // 5500 时首轮 process_spell_objects 把 TickTime 推到 5940（<StartTime 不结算）；
        // 6380 到达 StartTime 之后的第一跳才对中心格怪物结算伤害。
        let _ = { let mut guard = state.lock().unwrap(); pump(&mut guard, 5_940) };
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.world.monsters.get(&900).unwrap().hp, 100_000,
                "5940 < StartTime 6300 不结算");
        }
        let _ = { let mut guard = state.lock().unwrap(); pump(&mut guard, 6_380) };
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.world.monsters.get(&900).unwrap().hp, 100_000 - damage,
                "StartTime 之后首跳结算伤害");
        }
        // ActiveBlizzard=false（如施法者被击）时不结算，即使法术对象仍在。
        {
            let mut guard = state.lock().unwrap();
            guard.accounts.get_mut("ice").unwrap().characters[0].active_blizzard = false;
        }
        let _ = { let mut guard = state.lock().unwrap(); pump(&mut guard, 6_820) };
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.world.monsters.get(&900).unwrap().hp, 100_000 - damage,
                "ActiveBlizzard=false 时不结算");
        }
        // 到期（8500）全部移除并把 ActiveBlizzard 置回 false。
        {
            let mut guard = state.lock().unwrap();
            guard.accounts.get_mut("ice").unwrap().characters[0].active_blizzard = true;
        }
        let (_, broadcast) = { let mut guard = state.lock().unwrap(); pump(&mut guard, 8_501) };
        {
            let guard = state.lock().unwrap();
            assert!(guard.spell_objects.is_empty(), "8500 到期后全部移除");
            assert!(!guard.accounts.get("ice").unwrap().characters[0].active_blizzard,
                "法术对象到期后 ActiveBlizzard=false");
        }
        assert_eq!(broadcast.iter().filter(|m| matches!(m,
            ServerMessage::ObjectRemove { .. })).count(), 25);

        // 流星打击(52)：同样 5×5、每格 3000ms/440ms/StartTime+800。
        {
            let mut guard = state.lock().unwrap();
            guard.time_ms = 10_000;
            let ch = &mut guard.accounts.get_mut("ice").unwrap().characters[0];
            ch.action_time_ms = 0; ch.spell_time_ms = 0; ch.attack_time_ms = 0;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 52, direction: 2, target_id: 0, x: 25, y: 20, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 52, cast: true, .. })));
        let meteor_damage;
        {
            let guard = state.lock().unwrap();
            assert!(guard.accounts.get("ice").unwrap().characters[0].active_blizzard);
            match &guard.pending_magic[0].kind {
                PendingMagicKind::MeteorStrike { x, y, damage: d } => {
                    assert_eq!((*x, *y), (25, 20));
                    meteor_damage = *d;
                }
                other => panic!("应为 MeteorStrike: {other:?}"),
            }
        }
        let _ = { let mut guard = state.lock().unwrap(); pump(&mut guard, 10_500) };
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.spell_objects.len(), 25);
            assert!(guard.spell_objects.iter().all(|s| s.spell == 52
                && s.start_time_ms == 11_300 && s.expire_time_ms == 13_500
                && s.tick_speed_ms == 440 && s.value == meteor_damage));
            assert_eq!(guard.spell_objects.iter().filter(|s| s.show).count(), 1);
        }
    }

    /// 魔力强化(51)：C# `HumanObject.MagicBooster`（`HumanObject.cs:4396-4401`）与
    /// `CompleteMagic`（`HumanObject.cs:6282-6294`）：+500ms 加 60 秒可见 Buff，
    /// `MinMC/MaxMC += 6 + 6*Level`、`ManaPenaltyPercent = 6 + Level`。
    #[test]
    fn magic_booster_adds_visible_mc_buff_and_mana_penalty_and_resets_duration() {
        let state = test_shared();
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let rx;
        let before_mc;
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(40, 40, &[]));
            if let Some(entry) = guard.maps.iter_mut().find(|m| m.file == "0") {
                entry.safe_zones.clear();
            }
            let mut c = base_character(1, "强化", 1, 40, 10, 20);
            c.mp = 5_000;
            c.magics.push(learned(51, 2));
            before_mc = guard.derived_stats(&c);
            rx = add_character(&mut guard, "booster", c, 1, 7);
            guard.world.monsters.clear();
            guard.time_ms = 5_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 51, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 51, cast: true, .. })),
            "应回 S.Magic(51, cast=true): {msgs:?}");
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic.len(), 1);
            assert_eq!(guard.pending_magic[0].due_ms, 5_500);
            assert!(matches!(guard.pending_magic[0].kind,
                PendingMagicKind::MagicBooster { bonus: 18 }),
                "2 级 bonus = 6 + 2*6 = 18: {:?}", guard.pending_magic[0].kind);
        }
        let (direct, broadcast) = {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 5_500)
        };
        assert!(direct.iter().any(|(sid, m)| *sid == 1 && matches!(m,
            ServerMessage::AddBuff(b) if b.buff_type == buff_type::MAGIC_BOOSTER
                && b.expire_time == 60_000
                && b.stats == vec![
                    (stat::MIN_MC, 18), (stat::MAX_MC, 18),
                    (stat::MANA_PENALTY_PERCENT, 8),
                ])),
            "本人应收到 S.AddBuff(MagicBooster): {direct:?}");
        assert!(broadcast.iter().any(|m| matches!(m,
            ServerMessage::AddBuff(b) if b.buff_type == buff_type::MAGIC_BOOSTER)),
            "MagicBooster 的 BuffInfo.Visible=true，应广播 S.AddBuff: {broadcast:?}");
        {
            let guard = state.lock().unwrap();
            let ch = &guard.accounts.get("booster").unwrap().characters[0];
            let buff = ch.buffs.iter().find(|b| b.buff_type == buff_type::MAGIC_BOOSTER)
                .expect("魔力强化 Buff");
            assert_eq!(buff.expire_time_ms, 60_000);
            assert_eq!(buff.stats, vec![
                (stat::MIN_MC, 18), (stat::MAX_MC, 18), (stat::MANA_PENALTY_PERCENT, 8),
            ]);
            let after = guard.derived_stats(ch);
            assert_eq!(after.min_mc, before_mc.min_mc + 18, "MinMC 应 +18");
            assert_eq!(after.max_mc, before_mc.max_mc + 18, "MaxMC 应 +18");
            assert_eq!(after.mana_penalty_percent, 8, "2 级蓝耗惩罚 = 6+2 = 8%");
            // C# `HumanObject.MagicCost`：蓝耗 = 基础 + 等级追加，再按 ManaPenaltyPercent 追加。
            let fireball = guard.entities.magics.get(&31).expect("真实火球技能数据");
            let base = magic_cost(fireball, 0, 31, &before_mc);
            let boosted = magic_cost(fireball, 0, 31, &after);
            assert_eq!(boosted, base + (base * 8) / 100,
                "魔力强化的 8% 蓝耗惩罚应作用于其他技能");
        }

        // 再次施放（3 级 bonus=24）：`BuffStackType.ResetDuration` 只刷新时长，
        // 属性仍沿用第一次的 18/8（C# `MapObject.AddBuff` `ResetDuration` 分支）。
        {
            let mut guard = state.lock().unwrap();
            // 按 1 秒步进模拟正常 Buff 计时，使 LastTime 推进到 9500；
            // 否则一次性跳到 10500 会把 5 秒经过时间在刷新后的 Buff 上一次性扣除。
            for now in [6_500, 7_500, 8_500, 9_500] {
                let _ = pump(&mut guard, now);
            }
            let ch = &mut guard.accounts.get_mut("booster").unwrap().characters[0];
            ch.magics[0].level = 3;
            ch.buffs[0].expire_time_ms = 30_000;
            guard.time_ms = 10_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 51, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        let _ = drain(&rx);
        {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 10_500)
        };
        {
            let guard = state.lock().unwrap();
            let ch = &guard.accounts.get("booster").unwrap().characters[0];
            let buff = ch.buffs.iter().find(|b| b.buff_type == buff_type::MAGIC_BOOSTER).unwrap();
            assert_eq!(buff.expire_time_ms, 59_000,
                "ResetDuration 刷新为 60 秒，结算时扣除施法延迟 500ms 与本次计时步长 1000ms 内的经过时间");
            assert_eq!(buff.stats, vec![
                (stat::MIN_MC, 18), (stat::MAX_MC, 18), (stat::MANA_PENALTY_PERCENT, 8),
            ], "ResetDuration 不替换既有 Stats");
        }
    }

    /// 冰刺术(53)：C# `HumanObject.IceThrust`（`HumanObject.cs:4382-4394`）与
    /// `Map.CompleteMagic`（`Map.cs:1561-1636`）：+1500ms 后正前 3×3 区域结算，
    /// 前两排近伤害、第三排 `(int)(damage*0.6)` 远伤害，命中后按等级/技能等级概率附 SLOW/FROZEN。
    #[test]
    fn ice_thrust_hits_front_3x3_near_far_and_applies_slow_or_frozen() {
        let state = test_shared();
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let rx;
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(60, 60, &[]));
            if let Some(entry) = guard.maps.iter_mut().find(|m| m.file == "0") {
                entry.safe_zones.clear();
            }
            let mut c = base_character(1, "冰刺", 1, 40, 10, 20);
            c.mp = 10_000_000;
            c.magics.push(learned(53, 3));
            rx = add_character(&mut guard, "thrust", c, 1, 7);
            guard.world.monsters.clear();
            // 方向 2（右）：location=(11,20)，三列起点为 (12,19)/(12,20)/(12,21)，
            // 各列向右延伸 3 格 → x=12,13（近）与 x=14（远）。
            guard.world.monsters.insert(700, test_monster(700, 12, 20, 10_000_000, 0));
            guard.world.monsters.insert(701, test_monster(701, 14, 20, 10_000_000, 0));
            // location 本身与射程外一格都不在 3×3 内。
            guard.world.monsters.insert(702, test_monster(702, 11, 20, 10_000_000, 0));
            guard.world.monsters.insert(703, test_monster(703, 15, 20, 10_000_000, 0));
            guard.time_ms = 5_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 53, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 53, cast: true, .. })),
            "应回 S.Magic(53, cast=true): {msgs:?}");
        let (near, far);
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic.len(), 1);
            assert_eq!(guard.pending_magic[0].due_ms, 6_500);
            match guard.pending_magic[0].kind {
                PendingMagicKind::IceThrust { near: n, far: f, .. } => {
                    near = n;
                    far = f;
                    assert_eq!(far, (near as f64 * 0.6) as i32,
                        "远排伤害应为 damage * 0.6 截断");
                }
                ref other => panic!("应为 IceThrust: {other:?}"),
            }
        }
        let _ = {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 6_500)
        };
        {
            let guard = state.lock().unwrap();
            let hp = |id: u32| guard.world.monsters.get(&id).map(|m| m.hp).unwrap_or(0);
            assert_eq!(hp(700), 10_000_000 - near, "第一排近伤害应命中中心列");
            assert_eq!(hp(701), 10_000_000 - far, "第三排应按 0.6 倍远伤害结算");
            assert_eq!(hp(702), 10_000_000, "location 前一格不应命中");
            assert_eq!(hp(703), 10_000_000, "3×3 之外不应命中");
        }

        // 技能 3 级：怪物 SLOW 概率 4/20、FROZEN 4/40。多次施放直到两种毒都出现
        // （高血量怪物不会死亡，每次施放间隔 2000ms 满足 1800ms 冷却）。
        let mut saw_slow = false;
        let mut saw_frozen = false;
        for step in 0..120u64 {
            let now = 7_000 + step * 2_000;
            {
                let mut guard = state.lock().unwrap();
                guard.time_ms = now;
                let ch = &mut guard.accounts.get_mut("thrust").unwrap().characters[0];
                ch.mp = 10_000_000;
                ch.action_time_ms = 0;
                ch.spell_time_ms = 0;
            }
            cast_magic(&state, &logs, 1, CastRequest {
                spell: 53, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false,
            });
            let _ = drain(&rx);
            let _ = {
                let mut guard = state.lock().unwrap();
                pump(&mut guard, now + 1_500)
            };
            let guard = state.lock().unwrap();
            let poison = |id: u32, ptype: u16| guard.world.monsters.get(&id)
                .map(|m| m.poisons.iter().any(|p| p.ptype == ptype)).unwrap_or(false);
            saw_slow = poison(700, poison_type::SLOW) || poison(701, poison_type::SLOW);
            saw_frozen = poison(700, poison_type::FROZEN) || poison(701, poison_type::FROZEN);
            if saw_slow && saw_frozen {
                break;
            }
        }
        assert!(saw_slow, "冰刺术应按概率施加 SLOW");
        assert!(saw_frozen, "冰刺术应按概率施加 FROZEN");
    }

    /// 瞬息移动(37)：C# `HumanObject.cs:3587-3590,6150-6163` + `PlayerObject.MagicTeleport`。
    /// +200ms 后按 `BindMapIndex/BindLocation` 当前地图宽高 `/(Level+1)` 随机寻点；
    /// 换图延后到 world tick 结束后执行，成功才加 30 秒 `TemporalFlux`（传送蓝耗 +30%）
    /// 并 `LevelMagic`；`NoTeleport` 地图只提示、不传送不加 Buff。
    #[test]
    fn teleport_uses_bind_map_queues_map_switch_adds_temporal_flux_and_respects_no_teleport() {
        let state = test_shared();
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let rx;
        {
            let mut guard = state.lock().unwrap();
            guard.maps.push(rustcrystal_common::data::MapInfoEntry {
                index: 990,
                file: "teleport_test".into(),
                title: "传送测试".into(),
                start: Some((20, 20)),
                ..Default::default()
            });
            let grid = test_grid(40, 40, &[]);
            guard.grids.insert("teleport_test".into(), grid);
            guard.activate_world("teleport_test");
            guard.world.monsters.clear();
            let mut c = base_character(1, "瞬移", 1, 40, 10, 10);
            c.map = "teleport_test".into();
            c.bind_map = "teleport_test".into();
            c.bind_x = 20;
            c.bind_y = 20;
            c.mp = 5_000;
            c.magics.push(learned(37, 2));
            rx = add_character(&mut guard, "teleport", c, 1, 7);
            guard.time_ms = 5_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 37, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 37, cast: true, .. })),
            "应回 S.Magic(37, cast=true): {msgs:?}");
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic.len(), 1);
            assert_eq!(guard.pending_magic[0].due_ms, 5_200, "+200ms 结算");
            assert!(matches!(guard.pending_magic[0].kind, PendingMagicKind::Teleport));
        }
        let (direct, _) = {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 5_200)
        };
        assert!(direct.is_empty(), "+200ms 只选点排队，不应立即发包：{direct:?}");
        let destination;
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.pending_teleports.len(), 1);
            let pending = &guard.pending_teleports[0];
            assert_eq!(pending.session_id, 1);
            assert_eq!(pending.map, "teleport_test");
            assert_eq!(pending.spell, 37);
            // level=2 → divisor=3 → mapSize=40/3=13；绑定 (20,20) → 落点 [7,32]。
            assert!((7..=32).contains(&pending.x), "x 应在绑定点±13：{}", pending.x);
            assert!((7..=32).contains(&pending.y), "y 应在绑定点±13：{}", pending.y);
            assert!(guard.grid.as_ref().unwrap().is_walkable(pending.x, pending.y),
                "落点必须可走");
            destination = (pending.x, pending.y);
            let ch = &guard.accounts.get("teleport").unwrap().characters[0];
            assert_eq!((ch.map.as_str(), ch.x, ch.y), ("teleport_test", 10, 10),
                "world tick 结束前不应切图/改坐标");
            assert!(!ch.buffs.iter().any(|b| b.buff_type == buff_type::TEMPORAL_FLUX),
                "换图成功前不应加 TemporalFlux");
        }

        let _ = crate::world::process_pending_teleports(&state);
        {
            let guard = state.lock().unwrap();
            let ch = &guard.accounts.get("teleport").unwrap().characters[0];
            assert_eq!(ch.map, "teleport_test");
            assert_eq!((ch.x, ch.y), destination, "应落在选定的绑定地图坐标");
            let buff = ch.buffs.iter().find(|b| b.buff_type == buff_type::TEMPORAL_FLUX)
                .expect("Teleport 成功应加 TemporalFlux");
            assert_eq!(buff.expire_time_ms, 30_000, "TemporalFlux 持续 30 秒");
            assert_eq!(buff.stats,
                vec![(stat::TELEPORT_MANA_PENALTY_PERCENT, 30)],
                "TeleportManaPenaltyPercent=30");
            assert_eq!(guard.derived_stats(ch).teleport_mana_penalty_percent, 30,
                "Buff 派生统计应反映传送蓝耗惩罚");
        }

        // NoTeleport 地图：CompleteMagic 仅发本地化提示并 return，不选点、不换图、不加 Buff。
        let _ = drain(&rx);
        {
            let mut guard = state.lock().unwrap();
            guard.maps.iter_mut().find(|m| m.file == "teleport_test").unwrap().no_teleport = true;
            let ch = &mut guard.accounts.get_mut("teleport").unwrap().characters[0];
            ch.buffs.retain(|b| b.buff_type != buff_type::TEMPORAL_FLUX);
            ch.action_time_ms = 0;
            ch.spell_time_ms = 0;
            guard.time_ms = 10_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 37, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        let _ = drain(&rx);
        let (direct, _) = {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 10_200)
        };
        let expected_message = state.lock().unwrap().text("YouCannotTeleportOnMap");
        assert!(direct.iter().any(|(sid, m)| *sid == 1 && matches!(m,
            ServerMessage::Chat { message, .. } if *message == expected_message)),
            "NoTeleport 应提示本地化文案 {expected_message:?}: {direct:?}");
        let guard = state.lock().unwrap();
        assert!(guard.pending_teleports.is_empty(), "NoTeleport 不应排队换图");
        let ch = &guard.accounts.get("teleport").unwrap().characters[0];
        assert_eq!((ch.x, ch.y), destination, "NoTeleport 不应移动角色");
        assert!(!ch.buffs.iter().any(|b| b.buff_type == buff_type::TEMPORAL_FLUX),
            "NoTeleport 失败不应加 TemporalFlux");
    }

    /// 寒冰掌(41)：C# `HumanObject.cs:3553-3554` 走 `Fireball(target, magic)`（距离×50+500ms），
    /// 结算 `HumanObject.cs:6016-6050`：`Attacked(MAC) > 0` 后才按等级/技能等级概率附 SLOW/FROZEN，
    /// 随后训练；未造成伤害时不加控制也不训练。
    #[test]
    fn frost_crunch_uses_fireball_delay_and_applies_slow_or_frozen_only_on_damage() {
        let state = test_shared();
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let rx;
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(60, 60, &[]));
            if let Some(entry) = guard.maps.iter_mut().find(|m| m.file == "0") {
                entry.safe_zones.clear();
            }
            let mut c = base_character(1, "寒冰", 1, 40, 10, 20);
            c.mp = 10_000_000;
            c.magics.push(learned(41, 3));
            rx = add_character(&mut guard, "frost", c, 1, 7);
            guard.world.monsters.clear();
            guard.world.monsters.insert(800, test_monster(800, 14, 20, 10_000_000, 0));
            // 高 MAC 目标：Attacked(MAC) 返回 0，用来验证不会附 SLOW/FROZEN。
            let mut armored = test_monster(801, 12, 24, 1_000, 0);
            armored.min_mac = 1_000_000;
            armored.max_mac = 1_000_000;
            guard.world.monsters.insert(801, armored);
            guard.time_ms = 5_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 41, direction: 2, target_id: 800, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 41, cast: true, .. })),
            "应回 S.Magic(41, cast=true): {msgs:?}");
        let (damage, due) = {
            let guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic.len(), 1);
            let pending = &guard.pending_magic[0];
            assert_eq!(pending.spell, 41);
            assert_eq!(pending.due_ms, 5_700, "距离 4 → 4*50+500=700ms");
            match pending.kind {
                PendingMagicKind::SingleDamage { target: MagicTargetRef::Monster(800), damage: d, .. } => {
                    assert!(d > 0);
                    (d, pending.due_ms)
                }
                ref other => panic!("应为目标 800 的 SingleDamage: {other:?}"),
            }
        };
        assert_eq!(due, 5_700);
        let _ = {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 5_700)
        };
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.world.monsters.get(&800).unwrap().hp, 10_000_000 - damage,
                "寒冰掌应按火球单体伤害结算");
        }

        // 高 MAC 目标：伤害 0 → 不应进入毒判定，也不应训练。
        {
            let mut guard = state.lock().unwrap();
            guard.time_ms = 8_000;
            let ch = &mut guard.accounts.get_mut("frost").unwrap().characters[0];
            ch.action_time_ms = 0;
            ch.spell_time_ms = 0;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 41, direction: 3, target_id: 801, x: 0, y: 0, spell_target_lock: false,
        });
        let _ = drain(&rx);
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic.len(), 1, "高 MAC 目标仍应排入伤害结算");
        }
        let _ = {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 8_700)
        };
        {
            let guard = state.lock().unwrap();
            let armored = guard.world.monsters.get(&801).unwrap();
            assert_eq!(armored.hp, 1_000, "MAC 高于伤害时不应掉血");
            assert!(armored.poisons.is_empty(), "未造成伤害不应附 SLOW/FROZEN");
        }

        // 技能 3 级：怪物 SLOW 4/20、FROZEN 4/40。重复施放直到两种控制都出现。
        let mut saw_slow = false;
        let mut saw_frozen = false;
        for step in 0..120u64 {
            let now = 12_000 + step * 2_000;
            {
                let mut guard = state.lock().unwrap();
                guard.time_ms = now;
                let ch = &mut guard.accounts.get_mut("frost").unwrap().characters[0];
                ch.mp = 10_000_000;
                ch.action_time_ms = 0;
                ch.spell_time_ms = 0;
            }
            cast_magic(&state, &logs, 1, CastRequest {
                spell: 41, direction: 2, target_id: 800, x: 0, y: 0, spell_target_lock: false,
            });
            let _ = drain(&rx);
            let _ = {
                let mut guard = state.lock().unwrap();
                pump(&mut guard, now + 700)
            };
            let guard = state.lock().unwrap();
            let monster = guard.world.monsters.get(&800).unwrap();
            saw_slow = monster.poisons.iter().any(|p| p.ptype == poison_type::SLOW);
            saw_frozen = monster.poisons.iter().any(|p| p.ptype == poison_type::FROZEN);
            if saw_slow && saw_frozen {
                break;
            }
        }
        assert!(saw_slow, "寒冰掌命中后应按概率施加 SLOW");
        assert!(saw_frozen, "寒冰掌命中后应按概率施加 FROZEN");
    }

    /// 风暴逃脱(55)：C# `HumanObject.cs:3632-3638` 先排入 `ThunderStorm(magic)`（+500ms，5×5 全额），
    /// 再排 +750ms 逃脱动作；`HumanObject.cs:6134-6146` 校验当前地图 `NoTeleport`、目标点可走、
    /// `Random.Next(4) < Level+1`，成功后换点、广播 `SpellEffect.StormEscape`、加 30 秒
    /// `TemporalFlux`（传送蓝耗 +30%）并 `LevelMagic`。
    #[test]
    fn storm_escape_deals_full_5x5_then_escapes_with_effect_and_temporal_flux() {
        let state = test_shared();
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let rx;
        {
            let mut guard = state.lock().unwrap();
            guard.maps.push(rustcrystal_common::data::MapInfoEntry {
                index: 991,
                file: "storm_test".into(),
                title: "风暴测试".into(),
                start: Some((10, 20)),
                ..Default::default()
            });
            guard.grids.insert("storm_test".into(), test_grid(40, 40, &[]));
            guard.activate_world("storm_test");
            guard.world.monsters.clear();
            let mut c = base_character(1, "风暴", 1, 40, 10, 20);
            c.map = "storm_test".into();
            c.bind_map = "storm_test".into();
            c.bind_x = 20;
            c.bind_y = 20;
            c.mp = 10_000_000;
            c.magics.push(learned(55, 3));
            rx = add_character(&mut guard, "storm", c, 1, 7);
            guard.world.monsters.insert(900, test_monster(900, 11, 20, 10_000_000, 0));
            guard.time_ms = 5_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 55, direction: 2, target_id: 0, x: 15, y: 20, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 55, cast: true, .. })),
            "应回 S.Magic(55, cast=true): {msgs:?}");
        let damage;
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic.len(), 2, "应排入范围伤害与逃脱两个动作");
            let area = guard.pending_magic.iter().find(|p| p.due_ms == 5_500)
                .expect("+500ms 范围伤害");
            match area.kind {
                PendingMagicKind::AreaDamage { x, y, radius, damage: d, thunder_storm } => {
                    assert_eq!((x, y, radius), (10, 20, 2), "以施法位置为中心 5×5");
                    assert!(!thunder_storm, "StormEscape 不把非不死系伤害 /10");
                    damage = d;
                }
                ref other => panic!("应为 AreaDamage: {other:?}"),
            }
            let escape = guard.pending_magic.iter().find(|p| p.due_ms == 5_750)
                .expect("+750ms 逃脱动作");
            assert!(matches!(escape.kind, PendingMagicKind::StormEscape { x: 15, y: 20 }));
        }
        let _ = {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 5_500)
        };
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.world.monsters.get(&900).unwrap().hp, 10_000_000 - damage,
                "5×5 内目标应受全额伤害");
            assert!(guard.pending_teleports.is_empty(), "+750ms 前不应排队换点");
        }
        let _ = {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 5_750)
        };
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.pending_teleports.len(), 1, "3 级必过 Random.Next(4) < 4");
            let pending = &guard.pending_teleports[0];
            assert_eq!(pending.spell, 55);
            assert_eq!(pending.map, "storm_test");
            assert_eq!((pending.x, pending.y), (15, 20));
            let ch = &guard.accounts.get("storm").unwrap().characters[0];
            assert_eq!((ch.x, ch.y), (10, 20), "world tick 结束前不换点");
            assert!(!ch.buffs.iter().any(|b| b.buff_type == buff_type::TEMPORAL_FLUX),
                "换点前不应加 TemporalFlux");
        }

        let _ = drain(&rx);
        let _ = crate::world::process_pending_teleports(&state);
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::ObjectEffect { object_id: 7, effect, .. }
                if *effect == spell_effect::STORM_ESCAPE)),
            "换点成功应广播 ObjectEffect(StormEscape): {msgs:?}");
        {
            let guard = state.lock().unwrap();
            let ch = &guard.accounts.get("storm").unwrap().characters[0];
            assert_eq!((ch.x, ch.y), (15, 20), "应到达 C.Magic.Location");
            let buff = ch.buffs.iter().find(|b| b.buff_type == buff_type::TEMPORAL_FLUX)
                .expect("成功应加 TemporalFlux");
            assert_eq!(buff.expire_time_ms, 30_000);
            assert_eq!(buff.stats, vec![(stat::TELEPORT_MANA_PENALTY_PERCENT, 30)]);
            assert_eq!(guard.derived_stats(ch).teleport_mana_penalty_percent, 30);
        }

        // NoTeleport 地图：+750ms 只回本地化提示，不换点不加 Buff。
        let _ = drain(&rx);
        {
            let mut guard = state.lock().unwrap();
            guard.maps.iter_mut().find(|m| m.file == "storm_test").unwrap().no_teleport = true;
            let ch = &mut guard.accounts.get_mut("storm").unwrap().characters[0];
            ch.buffs.retain(|b| b.buff_type != buff_type::TEMPORAL_FLUX);
            ch.action_time_ms = 0;
            ch.spell_time_ms = 0;
            guard.time_ms = 9_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 55, direction: 2, target_id: 0, x: 16, y: 20, spell_target_lock: false,
        });
        let _ = drain(&rx);
        let _ = {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 9_500)
        };
        let (direct, _) = {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 9_750)
        };
        let expected_message = state.lock().unwrap().text("YouCannotTeleportOnMap");
        assert!(direct.iter().any(|(sid, m)| *sid == 1 && matches!(m,
            ServerMessage::Chat { message, .. } if *message == expected_message)),
            "NoTeleport 应提示本地化文案: {direct:?}");
        let guard = state.lock().unwrap();
        assert!(guard.pending_teleports.is_empty(), "NoTeleport 不应排队换点");
        let ch = &guard.accounts.get("storm").unwrap().characters[0];
        assert_eq!((ch.x, ch.y), (15, 20), "NoTeleport 不应移动");
        assert!(!ch.buffs.iter().any(|b| b.buff_type == buff_type::TEMPORAL_FLUX),
            "NoTeleport 失败不应加 TemporalFlux");
    }

    /// 圣言术(44)：C# `HumanObject.TurnUndead`（`HumanObject.cs:4267-4292`）与
    /// `CompleteMagic`（`HumanObject.cs:6265-6276`）——仅不死系怪物可被选中；
    /// 两级随机（`Next(2)+Level-1 > target.Level` 且 `Next(100) < (Lv+1<<3)+dif`）都通过后
    /// +500ms 击杀，普通怪掉落并给施法者经验，同时 `LevelMagic`。
    #[test]
    fn turn_undead_checks_undead_probability_then_kills_undead_monster_with_exp() {
        let state = test_shared();
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let rx;
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(40, 40, &[]));
            if let Some(entry) = guard.maps.iter_mut().find(|m| m.file == "0") {
                entry.safe_zones.clear();
            }
            let mut c = base_character(1, "圣言", 1, 40, 10, 20);
            c.mp = 10_000_000;
            c.magics.push(learned(44, 1));
            rx = add_character(&mut guard, "turnundead", c, 1, 7);
            guard.world.monsters.clear();
            let mut undead = test_monster(930, 11, 20, 100, 0);
            undead.undead = true;
            // 等级与施法者差 <10：ReduceExp 不衰减（等级差衰减已由
            // monster_exp_reduces_by_level_gap_and_shares_with_party 单测覆盖）。
            undead.level = 35;
            undead.exp = 123;
            undead.name = "僵尸".into();
            guard.world.monsters.insert(930, undead);
            guard.world.monsters.insert(931, test_monster(931, 12, 20, 100, 0));
            guard.time_ms = 5_000;
        }

        // 非不死系目标：直接返回，不排入动作。
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 44, direction: 2, target_id: 931, x: 0, y: 0, spell_target_lock: false,
        });
        let _ = drain(&rx);
        {
            let guard = state.lock().unwrap();
            assert!(guard.pending_magic.is_empty(), "非不死系目标不应排入圣言术结算");
            assert!(guard.world.monsters.contains_key(&931));
        }

        let fail_seed = seed_for_mod_at(100, 1, |r| r >= 66);
        {
            let mut guard = state.lock().unwrap();
            set_caster_timers(&mut guard, "turnundead", 6_000);
            guard.time_ms = 6_000;
            guard.rng = fail_seed;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 44, direction: 2, target_id: 930, x: 0, y: 0, spell_target_lock: false,
        });
        let _ = drain(&rx);
        {
            let guard = state.lock().unwrap();
            assert!(guard.pending_magic.is_empty(), "Second(100) 失败不应排入结算");
            assert_eq!(guard.world.monsters.get(&930).map(|m| m.hp), Some(100));
        }

        // 成功阈值 = (Level+1)<<3 + (施法者等级 - 怪物等级 + 15) = 16 + 20 = 36。
        let hit_seed = seed_for_mod_at(100, 1, |r| r < 36);
        {
            let mut guard = state.lock().unwrap();
            set_caster_timers(&mut guard, "turnundead", 7_000);
            guard.time_ms = 7_000;
            guard.rng = hit_seed;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 44, direction: 2, target_id: 930, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m, ServerMessage::Magic { spell: 44, cast: true, .. })),
            "应回 S.Magic(44, cast=true): {msgs:?}");
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic.len(), 1);
            let p = &guard.pending_magic[0];
            assert_eq!((p.spell, p.due_ms, p.map.as_str()), (44, 7_500, "0"));
            assert!(matches!(p.kind, PendingMagicKind::TurnUndead { target: 930 }),
                "应为目标 930 的 TurnUndead：{:?}", p.kind);
        }
        let (direct, broadcast) = {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 7_500)
        };
        assert!(broadcast.iter().any(|m| matches!(m,
            ServerMessage::ObjectDied { object_id: 930, .. })),
            "圣言术成功应广播 ObjectDied(930): {broadcast:?}");
        assert!(broadcast.iter().any(|m| matches!(m,
            ServerMessage::ObjectRemove { object_id: 930 })),
            "圣言术成功应广播 ObjectRemove(930): {broadcast:?}");
        assert!(direct.iter().any(|(sid, m)| *sid == 1 && matches!(m,
            ServerMessage::GainExperience { amount: 123 })),
            "击杀应给施法者 123 经验: {direct:?}");
        assert!(direct.iter().any(|(sid, m)| *sid == 1 && matches!(m,
            ServerMessage::MagicLeveled { spell: 44, .. })),
            "击杀后应 LevelMagic 下发 MagicLeveled: {direct:?}");
        let guard = state.lock().unwrap();
        assert!(!guard.world.monsters.contains_key(&930), "被击杀的不死怪应移除");
        assert!(guard.world.monsters.contains_key(&931), "其他怪物不受影响");
        let ch = &guard.accounts.get("turnundead").unwrap().characters[0];
        assert_eq!(ch.exp, 123, "角色经验应增加 123");
    }

    /// 吸血术(45)：C# `HumanObject.Vampirism`（`HumanObject.cs:4183-4191`）与
    /// `CompleteMagic`（`HumanObject.cs:6056-6067`）——+500ms 单体 MAC 伤害，
    /// 命中值按 `value*(Level+1)*0.25` 累加到 `VampAmount`，首次累加把 `VampTime` 设为 1 秒后；
    /// `HumanObject.Process` 每 500ms 把 `VampAmount` 每次最多 10 点转为生命回复。
    #[test]
    fn vampirism_pools_heal_from_mac_damage_and_drains_over_time() {
        let state = test_shared();
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let rx;
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(40, 40, &[]));
            if let Some(entry) = guard.maps.iter_mut().find(|m| m.file == "0") {
                entry.safe_zones.clear();
            }
            let mut c = base_character(1, "吸血", 1, 40, 10, 20);
            c.mp = 10_000_000;
            c.hp = 50;
            c.magics.push(learned(45, 1));
            rx = add_character(&mut guard, "vampirism", c, 1, 7);
            guard.world.monsters.clear();
            let mut target = test_monster(940, 11, 20, 100_000, 0);
            target.min_mac = 0;
            target.max_mac = 0;
            guard.world.monsters.insert(940, target);
            guard.time_ms = 5_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 45, direction: 2, target_id: 940, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m, ServerMessage::Magic { spell: 45, cast: true, .. })),
            "应回 S.Magic(45, cast=true): {msgs:?}");
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic.len(), 1);
            let p = &guard.pending_magic[0];
            assert_eq!((p.spell, p.due_ms), (45, 5_500));
            assert!(matches!(p.kind, PendingMagicKind::SingleDamage {
                target: MagicTargetRef::Monster(940), damage, ..
            } if damage > 0), "应为目标 940 的 SingleDamage：{:?}", p.kind);
        }
        let _ = {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 5_500)
        };
        let max_hp = {
            let guard = state.lock().unwrap();
            let monster_hp = guard.world.monsters.get(&940).unwrap().hp;
            let dealt = 100_000 - monster_hp;
            assert!(dealt > 0, "MAC 为 0 的目标应受到伤害");
            let expected_add = ((dealt as f32) * (1.0 + 1.0) * 0.25) as u16;
            assert!(expected_add > 0);
            let ch = &guard.accounts.get("vampirism").unwrap().characters[0];
            assert_eq!(ch.hp, 50, "吸血是延时回复，命中瞬间不回血");
            assert_eq!(ch.vamp_amount, expected_add,
                "VampAmount 应累加 floor(dealt * (level+1) * 0.25)");
            assert_eq!(ch.vamp_time_ms, 6_500, "首次累加把 VampTime 设为 now + 1000");
            let derived_max_hp = guard.derived_stats(ch).max_hp;
            derived_max_hp
        };

        // 每 500ms 回复（每次最多 10 点），直到 VampAmount 清零。
        let mut remaining = {
            let guard = state.lock().unwrap();
            guard.accounts.get("vampirism").unwrap().characters[0].vamp_amount as i32
        };
        let mut expect_hp = 50i32;
        let mut t = 6_501u64;
        for _ in 0..64 {
            {
                let mut guard = state.lock().unwrap();
                guard.time_ms = t;
            }
            let (direct, _) = {
                let mut guard = state.lock().unwrap();
                pump(&mut guard, t)
            };
            let heal = remaining.min(10);
            remaining -= heal;
            expect_hp = (expect_hp + heal).min(max_hp);
            let guard = state.lock().unwrap();
            let ch = &guard.accounts.get("vampirism").unwrap().characters[0];
            assert_eq!(ch.vamp_amount as i32, remaining, "t={t} 剩余吸血池不符");
            assert_eq!(ch.hp, expect_hp, "t={t} 回复后生命不符");
            if heal > 0 {
                assert!(direct.iter().any(|(sid, m)| *sid == 1 && matches!(m,
                    ServerMessage::HealthChanged { hp, .. } if *hp == expect_hp)),
                    "t={t} 应下发 HealthChanged({expect_hp}): {direct:?}");
            }
            if remaining == 0 {
                break;
            }
            t += 501; // 结算后 VampTime = now + 500，下一次需 now > VampTime
        }
        assert_eq!(remaining, 0, "VampAmount 应在若干跳后清零");

        // 高 MAC 目标：Miss → 不累积 VampAmount，也不训练。
        {
            let mut guard = state.lock().unwrap();
            let mut armored = test_monster(941, 12, 20, 1_000, 0);
            armored.min_mac = 1_000_000;
            armored.max_mac = 1_000_000;
            guard.world.monsters.insert(941, armored);
            set_caster_timers(&mut guard, "vampirism", 30_000);
            guard.time_ms = 30_000;
            let ch = guard.accounts.get("vampirism").unwrap().characters[0].clone();
            assert_eq!(ch.vamp_amount, 0);
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 45, direction: 2, target_id: 941, x: 0, y: 0, spell_target_lock: false,
        });
        let _ = drain(&rx);
        let (direct, _) = {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 30_500)
        };
        assert!(!direct.iter().any(|(sid, m)| *sid == 1 && matches!(m,
            ServerMessage::MagicLeveled { spell: 45, .. })), "Miss 不应训练吸血术");
        let guard = state.lock().unwrap();
        assert_eq!(guard.accounts.get("vampirism").unwrap().characters[0].vamp_amount, 0,
            "Miss 不应累积 VampAmount");
    }

    /// 抗拒火环(32)：C# `HumanObject.Repulsion`（`HumanObject.cs:4041-4099`，与能量抗拒 72 共用）——
    /// 3×3 内等级低于施法者的可攻击目标，`Random.Next(20) < 6 + Level*3 + 施法者等级 - 目标等级`
    /// 时沿施法者指向目标的方向推动 `1 + max(0, Level-1) + Random.Next(2)` 格；
    /// 至少推动一个目标才 `LevelMagic`。与能量抗拒同为即时结算、不排延时动作。
    #[test]
    fn repulsion_pushes_lower_level_monster_and_skips_equal_level_targets() {
        let state = local_shared("repulsion");
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let rx;
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(60, 60, &[]));
            if let Some(entry) = guard.maps.iter_mut().find(|m| m.file == "0") {
                entry.safe_zones.clear();
            }
            let mut c = base_character(1, "抗拒", 1, 30, 20, 20);
            c.mp = 1_000_000;
            c.magics.push(learned(32, 1));
            rx = add_character(&mut guard, "repulsion", c, 1, 7);
            guard.world.monsters.clear();
            let mut low = test_monster(950, 21, 20, 100, 0);
            low.level = 5;
            guard.world.monsters.insert(950, low);
            let mut equal = test_monster(951, 20, 21, 100, 0);
            equal.level = 30; // 与施法者同级 → 不推动
            guard.world.monsters.insert(951, equal);
            guard.time_ms = 5_000;
            // 第 1 次随机是 Next(20)（6+1*3+30-5=34，恒通过）；第 2 次 Next(2) 固定为 1 → 推动距离 2。
            guard.rng = seed_for_mod_at(2, 1, |r| r == 1);
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 32, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 32, cast: true, .. })),
            "抗拒火环应回 S.Magic(32, cast=true): {msgs:?}");
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::MagicLeveled { spell: 32, .. })),
            "推动成功应训练抗拒火环: {msgs:?}");
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::ObjectWalk { object_id: 950, x: 23, y: 20, direction: 2 })),
            "5 级怪应被向东推 2 格: {msgs:?}");
        {
            let guard = state.lock().unwrap();
            assert_eq!((guard.world.monsters[&950].x, guard.world.monsters[&950].y), (23, 20));
            assert_eq!((guard.world.monsters[&951].x, guard.world.monsters[&951].y), (20, 21),
                "同级目标不应被推动");
            assert!(guard.pending_magic.is_empty(), "抗拒火环为即时结算，不排延时动作");
        }

        // 只剩同级目标：不推动、不训练，仍回 cast=true。
        {
            let mut guard = state.lock().unwrap();
            guard.world.monsters.remove(&950);
            ready_caster(&mut guard, "repulsion", 1_000_000);
            guard.time_ms = 9_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 32, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 32, cast: true, .. })));
        assert!(!msgs.iter().any(|m| matches!(m,
            ServerMessage::MagicLeveled { spell: 32, .. })),
            "未推动任何目标不应训练: {msgs:?}");
        {
            let guard = state.lock().unwrap();
            assert_eq!((guard.world.monsters[&951].x, guard.world.monsters[&951].y), (20, 21));
        }
    }

    /// 诱惑之光(33)：C# `HumanObject.ElectricShock`（`HumanObject.cs:3569-3571,4060-4154,6087-6091`）——
    /// +500ms 结算：先过 `Random.Next(4 - Level) == 0` 门槛（失败时 50% 仍训练）；
    /// 通过即训练，随后自宠物/50% 麻痹；等级 ≤ 施法者+2 且 `Info.CanTame` 才可驯服；
    /// `Random.Next(Level+20+Level*5) > 目标等级+10`、宠物数上限、`Random.Next(rate) == 0`
    /// 依次通过后目标转为施法者宠物（`MaxPetLevel = 1 + Level*2`，解除刷怪点归属）。
    #[test]
    fn electric_shock_tames_monster_and_gates_on_level_and_can_tame() {
        let state = local_shared("electric");
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let rx;
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(60, 60, &[]));
            if let Some(entry) = guard.maps.iter_mut().find(|m| m.file == "0") {
                entry.safe_zones.clear();
            }
            let mut c = base_character(1, "诱惑", 1, 40, 20, 20);
            c.mp = 1_000_000;
            c.magics.push(learned(33, 2));
            rx = add_character(&mut guard, "electric", c, 1, 7);
            guard.world.monsters.clear();
            let mut target = test_monster(920, 21, 20, 100, 0);
            target.info_id = 48; // 半兽人：CanTame = true、非 Boss
            target.name = "半兽人".into();
            target.level = 15;
            guard.world.monsters.insert(920, target);
            guard.time_ms = 5_000;
            // 随机顺序：Next(4-2=2) 门槛（要 0）→ LevelMagic 的 Next(3) → Next(2) 麻痹判定（要 0）→
            // Next(40+20+2*5=70) 二次概率（要 > 15+10=25）→ Next(2) 驯服判定（要 0）。
            guard.rng = find_seed(|s| {
                peek_rand_n(s, 0) % 2 == 0
                    && peek_rand_n(s, 2) % 2 == 0
                    && peek_rand_n(s, 3) % 70 > 25
                    && peek_rand_n(s, 4) % 2 == 0
            });
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 33, direction: 2, target_id: 920, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 33, cast: true, .. })),
            "诱惑之光应回 S.Magic(33, cast=true): {msgs:?}");
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic.len(), 1);
            let p = &guard.pending_magic[0];
            assert_eq!((p.spell, p.due_ms, p.map.as_str()), (33, 5_500, "0"));
            assert!(matches!(p.kind, PendingMagicKind::ElectricShock { target: 920 }),
                "应排入 ElectricShock(920)：{:?}", p.kind);
        }
        let (direct, broadcast) = {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 5_500)
        };
        assert!(direct.iter().any(|(sid, m)| *sid == 1 && matches!(m,
            ServerMessage::MagicLeveled { spell: 33, .. })),
            "通过门槛即应训练并下发 MagicLeveled: {direct:?}");
        assert!(broadcast.iter().any(|m| matches!(m,
            ServerMessage::ObjectHealth { object_id: 920, percent: 100, expire: 5 })),
            "驯服成功应广播 ObjectHealth(920): {broadcast:?}");
        {
            let guard = state.lock().unwrap();
            let m = guard.world.monsters.get(&920).expect("驯服后怪物仍在世界");
            assert!(m.is_pet, "应转为主人的宠物");
            assert_eq!(m.owner_session, Some(1), "Master 应为施法者");
            assert_eq!(m.spawn_slot, None, "野生怪驯服后解除刷怪点归属");
            assert_eq!(m.pet_level, 0);
            assert_eq!(m.max_pet_level, 5, "MaxPetLevel = 1 + Level*2 = 5");
            assert_eq!(m.hp, 100, "野生怪驯服不清空血量");
            assert_eq!(m.shock_time_ms, 0);
            assert_eq!(m.operate_time_ms, 0);
        }

        // 门槛失败（1 级技能 Next(3) != 0）：只按 Next(2) == 0 训练，不麻痹也不驯服。
        {
            let mut guard = state.lock().unwrap();
            guard.accounts.get_mut("electric").unwrap().characters[0].magics[0] = learned(33, 1);
            let mut m = test_monster(921, 22, 20, 100, 0);
            m.level = 5;
            guard.world.monsters.insert(921, m);
            ready_caster(&mut guard, "electric", 1_000_000);
            guard.time_ms = 10_000;
            guard.rng = find_seed(|s| {
                peek_rand_n(s, 0) % 3 != 0 && peek_rand_n(s, 1) % 2 == 0
            });
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 33, direction: 2, target_id: 921, x: 0, y: 0, spell_target_lock: false,
        });
        let _ = drain(&rx);
        let (direct, broadcast) = {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 10_500)
        };
        assert!(direct.iter().any(|(sid, m)| *sid == 1 && matches!(m,
            ServerMessage::MagicLeveled { spell: 33, .. })),
            "门槛失败时 Next(2)==0 仍应训练: {direct:?}");
        assert!(!broadcast.iter().any(|m| matches!(m,
            ServerMessage::ObjectHealth { object_id: 921, .. })),
            "门槛失败不应产生驯服广播: {broadcast:?}");
        {
            let guard = state.lock().unwrap();
            let m = guard.world.monsters.get(&921).unwrap();
            assert!(!m.is_pet, "门槛失败不应驯服");
            assert_eq!(m.owner_session, None);
            assert_eq!(m.hp, 100);
            assert_eq!(m.shock_time_ms, 0, "门槛失败也不麻痹");
        }

        // 可驯服=false（分身 info 13）：通过门槛与麻痹判定后仍在 CanTame 处返回。
        {
            let mut guard = state.lock().unwrap();
            guard.accounts.get_mut("electric").unwrap().characters[0].magics[0] = learned(33, 3);
            guard.world.monsters.remove(&921);
            let mut m = test_monster(922, 21, 21, 100, 0);
            m.info_id = 13;
            m.name = "分身".into();
            m.level = 10;
            guard.world.monsters.insert(922, m);
            ready_caster(&mut guard, "electric", 1_000_000);
            guard.time_ms = 20_000;
            guard.rng = find_seed(|s| peek_rand_n(s, 2) % 2 == 0);
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 33, direction: 2, target_id: 922, x: 0, y: 0, spell_target_lock: false,
        });
        let _ = drain(&rx);
        let (_, broadcast) = {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 20_500)
        };
        assert!(!broadcast.iter().any(|m| matches!(m,
            ServerMessage::ObjectHealth { object_id: 922, .. })),
            "CanTame=false 不应驯服: {broadcast:?}");
        {
            let guard = state.lock().unwrap();
            let m = guard.world.monsters.get(&922).unwrap();
            assert!(!m.is_pet, "分身不可被诱惑之光驯服");
            assert_eq!(m.owner_session, None);
        }
    }

    /// 分身术(48)：C# `HumanObject.Mirroring`（`HumanObject.cs:4322-4355`）与
    /// `Map.CompleteMagic` Mirroring（`Map.cs:1675-1687`）——无存活分身时 `LevelMagic` 后
    /// +500ms 在朝向前一格生成 `CloneName`（"分身"）宠物；已有分身则 +500ms 让其 `Die()`
    /// （不训练、不生成）；`NoPets` 地图只提示；落点不可走时落回施法者当前位置。
    #[test]
    fn mirroring_spawns_clone_kills_existing_and_respects_no_pets() {
        let state = local_shared("mirroring");
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let rx;
        let clone_info;
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(60, 60, &[]));
            if let Some(entry) = guard.maps.iter_mut().find(|m| m.file == "0") {
                entry.safe_zones.clear();
            }
            let mut c = base_character(1, "分身", 1, 45, 20, 20);
            c.mp = 1_000_000;
            c.magics.push(learned(48, 1));
            rx = add_character(&mut guard, "mirroring", c, 1, 7);
            guard.world.monsters.clear();
            clone_info = guard.entities.monsters.values()
                .find(|m| m.name == "分身").cloned()
                .expect("真实怪物表应含 分身（CloneName）");
            guard.time_ms = 5_000;
        }
        // 1. 无分身：+500ms 在方向 2 的前一格 (21,20) 生成分身，并训练。
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 48, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 48, cast: true, .. })),
            "分身术应回 S.Magic(48, cast=true): {msgs:?}");
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::MagicLeveled { spell: 48, .. })),
            "生成新分身应训练分身术: {msgs:?}");
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic.len(), 1);
            let p = &guard.pending_magic[0];
            assert_eq!((p.spell, p.due_ms, p.map.as_str()), (48, 5_500, "0"));
            match &p.kind {
                PendingMagicKind::MirroringSpawn { pet, front_x, front_y } => {
                    assert_eq!((*front_x, *front_y), (21, 20));
                    assert_eq!(pet.name, "分身");
                    assert!(pet.is_pet);
                    assert_eq!(pet.owner_session, Some(1));
                    assert_eq!(pet.pet_level, 0, "GetMonster 的 PetLevel 为 0");
                    assert_eq!(pet.max_pet_level, 1);
                    assert_eq!(pet.max_hp, clone_info.max_hp);
                    assert_eq!(pet.hp, pet.max_hp);
                }
                other => panic!("应排入 MirroringSpawn，实际 {other:?}"),
            }
        }
        let clone_id;
        {
            let mut guard = state.lock().unwrap();
            let (_, broadcast) = pump(&mut guard, 5_500);
            let clone = guard.world.monsters.values()
                .find(|m| m.name == "分身").cloned()
                .expect("500ms 后应生成分身");
            clone_id = clone.object_id;
            assert!(clone.is_pet);
            assert_eq!(clone.owner_session, Some(1));
            assert_eq!((clone.x, clone.y), (21, 20));
            assert_eq!(clone.hp, clone.max_hp);
            assert_eq!(clone.pet_level, 0);
            assert_eq!(clone.max_pet_level, 1);
            assert_eq!(clone.max_hp, clone_info.max_hp);
            assert!(broadcast.iter().any(|m| matches!(m,
                ServerMessage::ObjectMonster(p) if p.object_id == clone_id)),
                "生成分身应广播 ObjectMonster: {broadcast:?}");
        }

        // 2. 已有存活分身：+500ms 让分身 Die，不训练也不生成新分身。
        {
            let mut guard = state.lock().unwrap();
            ready_caster(&mut guard, "mirroring", 1_000_000);
            guard.time_ms = 9_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 48, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 48, cast: true, .. })));
        assert!(!msgs.iter().any(|m| matches!(m,
            ServerMessage::MagicLeveled { spell: 48, .. })),
            "解散已有分身不训练: {msgs:?}");
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic.len(), 1);
            assert_eq!(guard.pending_magic[0].due_ms, 9_500);
            assert!(matches!(guard.pending_magic[0].kind,
                PendingMagicKind::MirroringKill { pet_id } if pet_id == clone_id),
                "应排入 MirroringKill({clone_id})：{:?}", guard.pending_magic[0].kind);
        }
        {
            let mut guard = state.lock().unwrap();
            let (_, broadcast) = pump(&mut guard, 9_500);
            assert!(!guard.world.monsters.contains_key(&clone_id), "已有分身应被移除");
            assert_eq!(guard.world.monsters.values().filter(|m| m.name == "分身").count(), 0);
            assert!(broadcast.iter().any(|m| matches!(m,
                ServerMessage::ObjectDied { object_id, .. } if *object_id == clone_id)),
                "解散分身应广播 ObjectDied: {broadcast:?}");
            assert!(broadcast.iter().any(|m| matches!(m,
                ServerMessage::ObjectRemove { object_id } if *object_id == clone_id)),
                "解散分身应广播 ObjectRemove: {broadcast:?}");
        }

        // 3. 朝向前一格是墙：`ValidPoint(front)` 为假时落回施法者当前位置。
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(60, 60, &[(21, 20)]));
            ready_caster(&mut guard, "mirroring", 1_000_000);
            guard.time_ms = 15_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 48, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        let _ = drain(&rx);
        {
            let mut guard = state.lock().unwrap();
            let _ = pump(&mut guard, 15_500);
            let clone = guard.world.monsters.values()
                .find(|m| m.name == "分身").expect("墙格应回退到施法者位置");
            assert_eq!((clone.x, clone.y), (20, 20), "前格不可走时落在施法者处");
        }

        // 4. NoPets 地图：只提示，不排入动作（C# cast 仍为 true）。
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(60, 60, &[]));
            for m in guard.maps.iter_mut().filter(|m| m.file == "0") {
                m.no_pets = true;
            }
            ready_caster(&mut guard, "mirroring", 1_000_000);
            guard.time_ms = 20_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 48, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Chat { message, chat_type: 1 } if message == "无法在此地图召唤宠物。")),
            "NoPets 地图应提示无法召唤宠物: {msgs:?}");
        assert!(msgs.iter().any(|m| matches!(m,
            ServerMessage::Magic { spell: 48, cast: true, .. })),
            "NoPets 分支 C# 的 cast 仍为 true: {msgs:?}");
        {
            let guard = state.lock().unwrap();
            assert!(guard.pending_magic.is_empty(), "NoPets 不应排入延时动作");
        }
    }

    #[test]
    fn weapon_attack_resolution_matches_csharp_switch() {
        let mut guard = test_guard();
        let mut ch = base_character(1, "战士甲", 0, 30, 10, 10);
        ch.hp = 1000;
        ch.mp = 1000;
        ch.magics = vec![
            learned(spell::SLAYING, 1),
            learned(spell::THRUSTING, 2),
            learned(spell::HALF_MOON, 1),
            learned(spell::CROSS_HALF_MOON, 0),
            learned(spell::DOUBLE_SLASH, 1),
            learned(spell::TWIN_DRAKE_BLADE, 1),
            learned(spell::FLAMING_SWORD, 1),
        ];
        let _rx = add_character(&mut guard, "war_a", ch, 1, 100);
        let cost = |guard: &RuntimeState, sp: u8, lv: u8| -> i32 {
            let info = guard.entities.magics.get(&sp).cloned()
                .expect("技能表应包含武器技能");
            info.base_cost as i32 + info.level_cost as i32 * lv as i32
        };
        let mp_now = |guard: &RuntimeState| -> i32 {
            guard.accounts.get("war_a").unwrap().characters[0].mp
        };
        let mut direct = Vec::new();

        // 1. 未开启攻杀剑术：请求 Slaying 退回普通攻击（`spell = None`）。
        let wa = resolve_weapon_attack(&mut guard, 1, spell::SLAYING, &mut direct).unwrap();
        assert_eq!(wa.spell, 0, "未开启 Slaying 时应退回普通攻击");

        // 2. DoubleSlash：扣蓝 `BaseCost + Level * LevelCost`，level 取用户技能等级。
        let before = mp_now(&guard);
        let wa = resolve_weapon_attack(&mut guard, 1, spell::DOUBLE_SLASH, &mut direct).unwrap();
        assert_eq!((wa.spell, wa.level), (spell::DOUBLE_SLASH, 1));
        assert_eq!(mp_now(&guard), before - cost(&guard, spell::DOUBLE_SLASH, 1));

        // 3. 蓝量不足：DoubleSlash 退回普通攻击且不扣蓝。
        guard.accounts.get_mut("war_a").unwrap().characters[0].mp = 0;
        let wa = resolve_weapon_attack(&mut guard, 1, spell::DOUBLE_SLASH, &mut direct).unwrap();
        assert_eq!(wa.spell, 0);
        assert_eq!(mp_now(&guard), 0);

        // 4. Thrusting：学会即可用，不扣蓝。
        guard.accounts.get_mut("war_a").unwrap().characters[0].mp = 500;
        let before = mp_now(&guard);
        let wa = resolve_weapon_attack(&mut guard, 1, spell::THRUSTING, &mut direct).unwrap();
        assert_eq!((wa.spell, wa.level), (spell::THRUSTING, 2));
        assert_eq!(mp_now(&guard), before);

        // 5. FlamingSword / TwinDrakeBlade 需先由 SpellToggle 置位。
        let wa = resolve_weapon_attack(&mut guard, 1, spell::FLAMING_SWORD, &mut direct).unwrap();
        assert_eq!(wa.spell, 0, "FlamingSword 未开启标记时应退回普通攻击");
        guard.player_skills.entry(1).or_default().flaming_sword = true;
        let before = mp_now(&guard);
        let wa = resolve_weapon_attack(&mut guard, 1, spell::FLAMING_SWORD, &mut direct).unwrap();
        assert_eq!((wa.spell, wa.level), (spell::FLAMING_SWORD, 1));
        assert_eq!(mp_now(&guard), before, "FlamingSword 出手不再扣蓝（开关时已扣）");

        let wa = resolve_weapon_attack(&mut guard, 1, spell::TWIN_DRAKE_BLADE, &mut direct).unwrap();
        assert_eq!(wa.spell, 0, "TwinDrakeBlade 未开启标记时应退回普通攻击");
        guard.player_skills.entry(1).or_default().twin_drake_blade = true;
        let before = mp_now(&guard);
        let wa = resolve_weapon_attack(&mut guard, 1, spell::TWIN_DRAKE_BLADE, &mut direct).unwrap();
        assert_eq!((wa.spell, wa.level), (spell::TWIN_DRAKE_BLADE, 1));
        assert_eq!(mp_now(&guard), before - cost(&guard, spell::TWIN_DRAKE_BLADE, 1));
    }

    #[test]
    fn weapon_attack_passives_apply_fatal_sword_and_hemorrhage() {
        let mut guard = test_guard();
        guard.grid = Some(test_grid(40, 40, &[]));
        let mut ch = base_character(1, "刺客甲", 3, 30, 10, 10);
        ch.hp = 1000;
        ch.mp = 500;
        ch.magics = vec![
            learned(spell::FATAL_SWORD, 1),
            learned(spell::HEMORRHAGE, 1),
            learned(spell::MPEATER, 1),
            learned(spell::FENCING, 1),
            learned(spell::SPIRIT_SWORD, 1),
        ];
        let _rx = add_character(&mut guard, "ass_a", ch, 1, 100);
        guard.world.monsters.insert(900, test_monster(900, 11, 10, 5000, 0));
        {
            let st = guard.player_skills.entry(1).or_default();
            st.fatal_sword = true;
        }
        let max_dc = {
            let c = guard.accounts.get("ass_a").unwrap().characters.first().unwrap();
            guard.derived_stats(c).max_dc
        };
        // 仅 FatalSword：数据为 魔威下限 20 / 倍率 1.0 → `GetPower = round(20/4*2) = 10`，
        // `GetDamage(100) = (100 + 10) * 1.0 = 110`。
        let mut direct = Vec::new();
        let mut broadcast = Vec::new();
        let hit = apply_weapon_attack_passives(
            &mut guard, 1, 0, MagicTargetRef::Monster(900), 100, &mut direct, &mut broadcast,
        );
        assert!(hit.fatal_sword, "FatalSword 标记生效于本击");
        assert_eq!(hit.power, 110, "FatalSword 的 GetDamage 应为 (100+10)*1.0");
        assert!(guard.world.monsters.get(&900).unwrap().poisons.is_empty(),
            "未触发 Hemorrhage 不应上毒");

        // 再叠加 Hemorrhage：数据为 倍率 0.2+0.05*1 / 威力 0 → `GetDamage(110) = 27`。
        guard.player_skills.entry(1).or_default().hemorrhage = true;
        let mut direct = Vec::new();
        let mut broadcast = Vec::new();
        let hit = apply_weapon_attack_passives(
            &mut guard, 1, 0, MagicTargetRef::Monster(900), 100, &mut direct, &mut broadcast,
        );
        assert!(hit.fatal_sword, "FatalSword 标记生效于本击");
        assert_eq!(hit.power, 27, "Hemorrhage 的 GetDamage(110) 应为 110*0.25=27（实际 {}）", hit.power);
        {
            let monster = guard.world.monsters.get(&900).unwrap();
            let bleeding = monster.poisons.iter()
                .find(|p| p.ptype == poison_type::BLEEDING)
                .expect("Hemorrhage 应施加流血毒");
            assert_eq!(bleeding.tick_speed, 1000);
            assert_eq!(bleeding.value, max_dc + 1);
        }
        assert!(broadcast.iter().any(|m| matches!(m,
            ServerMessage::ObjectEffect { object_id: 900, effect, .. }
                if *effect == spell_effect::HEMORRHAGE)),
            "应广播 Hemorrhage 特效: {broadcast:?}");

        let mut direct2 = Vec::new();
        let mut broadcast2 = Vec::new();
        confirm_weapon_hit(
            &mut guard, 1, MagicTargetRef::Monster(900), true, true, &mut direct2, &mut broadcast2,
        );
        assert!(!guard.player_skills.get(&1).unwrap().fatal_sword, "命中后应清除 FatalSword");
        assert!(broadcast2.iter().any(|m| matches!(m,
            ServerMessage::ObjectEffect { object_id: 900, effect, .. }
                if *effect == spell_effect::FATAL_SWORD)),
            "命中后应广播 FatalSword 特效: {broadcast2:?}");

        // 未命中同样清掉 FatalSword 标记（C# `CompleteAttack:6849`）。
        guard.player_skills.entry(1).or_default().fatal_sword = true;
        let mut direct3 = Vec::new();
        let mut broadcast3 = Vec::new();
        confirm_weapon_hit(
            &mut guard, 1, MagicTargetRef::Monster(900), true, false, &mut direct3, &mut broadcast3,
        );
        assert!(!guard.player_skills.get(&1).unwrap().fatal_sword);
        assert!(!broadcast3.iter().any(|m| matches!(m,
            ServerMessage::ObjectEffect { effect, .. } if *effect == spell_effect::FATAL_SWORD)));
    }

    #[test]
    fn weapon_attack_sweeps_hit_expected_tiles() {
        let mut guard = test_guard();
        guard.grid = Some(test_grid(40, 40, &[]));
        let mut ch = base_character(1, "战士乙", 0, 30, 10, 10);
        ch.direction = 2;
        ch.magics = vec![
            learned(spell::THRUSTING, 1),
            learned(spell::HALF_MOON, 1),
            learned(spell::CROSS_HALF_MOON, 1),
        ];
        let _rx = add_character(&mut guard, "war_b", ch, 1, 100);
        // Thrusting：正前 2 格（12,10）首个目标受击。
        guard.world.monsters.insert(901, test_monster(901, 12, 10, 5000, 0));
        // HalfMoon（朝向 Right=2）：从 PreviousDir 起 4 格跳过正前 → (11,9)/(11,11)/(10,11)。
        guard.world.monsters.insert(902, test_monster(902, 11, 11, 5000, 0));
        // CrossHalfMoon：除正前 (11,10) 外 7 格。
        guard.world.monsters.insert(903, test_monster(903, 10, 9, 5000, 0));

        let mut direct = Vec::new();
        let mut broadcast = Vec::new();
        let mut logs = Vec::new();
        weapon_attack_sweep(
            &mut guard, 1, spell::THRUSTING, 2, 100, &mut direct, &mut broadcast, &mut logs,
        );
        assert!(guard.world.monsters.get(&901).unwrap().hp < 5000, "Thrusting 应命中正前 2 格目标");
        assert_eq!(guard.world.monsters.get(&902).unwrap().hp, 5000, "Thrusting 不应波及侧面");

        let mut direct = Vec::new();
        let mut broadcast = Vec::new();
        let mut logs = Vec::new();
        weapon_attack_sweep(
            &mut guard, 1, spell::HALF_MOON, 2, 100, &mut direct, &mut broadcast, &mut logs,
        );
        assert!(guard.world.monsters.get(&902).unwrap().hp < 5000, "HalfMoon 应命中 (11,11)");
        assert_eq!(guard.world.monsters.get(&903).unwrap().hp, 5000, "HalfMoon 不应波及 (10,9)");

        let mut direct = Vec::new();
        let mut broadcast = Vec::new();
        let mut logs = Vec::new();
        weapon_attack_sweep(
            &mut guard, 1, spell::CROSS_HALF_MOON, 2, 100, &mut direct, &mut broadcast, &mut logs,
        );
        assert!(guard.world.monsters.get(&903).unwrap().hp < 5000, "CrossHalfMoon 应命中 (10,9)");
    }

    #[test]
    fn battle_cry_uses_level_threshold_and_skips_cool_eye_monsters() {
        let state = test_shared();
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let _rx;
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(40, 40, &[]));
            let mut c = base_character(1, "战吼", 0, 30, 20, 20);
            c.mp = 1000;
            c.magics.push(learned(spell::BATTLE_CRY, 3));
            _rx = add_character(&mut guard, "cry", c, 1, 7);
            let mut normal = test_monster(2001, 21, 20, 500, 0);
            normal.operate_time_ms = 777;
            guard.world.monsters.insert(2001, normal);
            let mut immune = test_monster(2002, 21, 21, 500, 0);
            // 真实怪物表 505（精灵1）的 `反隐`（CoolEye）为 100。
            immune.info_id = 505;
            immune.operate_time_ms = 888;
            guard.world.monsters.insert(2002, immune);
            assert_eq!(guard.entities.monsters.get(&505).map(|i| i.cool_eye), Some(100),
                "真实怪物表 505 应为 CoolEye=100");
            guard.time_ms = 5_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: spell::BATTLE_CRY, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        {
            let mut guard = state.lock().unwrap();
            assert!(matches!(guard.pending_magic.first().map(|p| &p.kind),
                Some(PendingMagicKind::LionRoar { battle_cry: true, .. })),
                "战吼应排入 LionRoar{{battle_cry:true}}");
            assert!(drain(&_rx).iter().any(|m| matches!(m, ServerMessage::Magic { spell: 153, cast: true, .. })));
            // 3 级战吼阈值 30：掷 0..99 不超过 30 才生效。
            guard.rng = seed_for_mod_at(100, 0, |r| r <= 30);
            pump(&mut guard, 5_500);
        }
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.world.monsters.get(&2001).unwrap().operate_time_ms, 0,
                "战吼命中普通怪物应 `OperateTime = 0`");
            assert_eq!(guard.world.monsters.get(&2002).unwrap().operate_time_ms, 888,
                "`CoolEye == 100` 的怪物应免疫战吼");
        }
        // 未过阈值：全部怪物都不受影响。
        {
            let mut guard = state.lock().unwrap();
            guard.world.monsters.get_mut(&2001).unwrap().operate_time_ms = 555;
            ready_caster(&mut guard, "cry", 1000);
            guard.time_ms = 6_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: spell::BATTLE_CRY, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        {
            let mut guard = state.lock().unwrap();
            guard.rng = seed_for_mod_at(100, 0, |r| r > 30);
            pump(&mut guard, 6_500);
            assert_eq!(guard.world.monsters.get(&2001).unwrap().operate_time_ms, 555,
                "未过战吼阈值时不应影响怪物");
        }
    }

    #[test]
    fn battle_cry_locks_monster_target_until_out_of_data_range() {
        // C# `Map.cs:2348` `target.Target = player`；`MonsterObject.Process:1325-1326`
        // 校验：换图 / `!IsAttackTarget` / 超出 `DataRange(16)` 时清除，否则持续锁定
        // （`ProcessRoam:1954` 有目标不巡逻，`ProcessTarget` 追击该玩家）。
        let state = test_shared();
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let _rx;
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(40, 40, &[]));
            let mut c = base_character(1, "战吼", 0, 19, 20, 20);
            c.mp = 1000;
            c.magics.push(learned(spell::BATTLE_CRY, 3));
            _rx = add_character(&mut guard, "cry", c, 1, 7);
            let mut normal = test_monster(2001, 21, 20, 500, 0);
            normal.operate_time_ms = 777;
            // 冻结本 tick 的行动/攻击计时，先只结算战吼排定的延时。
            let now = std::time::Instant::now();
            normal.last_move = Some(now);
            normal.last_attack = Some(now);
            guard.world.monsters.insert(2001, normal);
            guard.time_ms = 5_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: spell::BATTLE_CRY, direction: 2, target_id: 0, x: 0, y: 0, spell_target_lock: false,
        });
        {
            let mut guard = state.lock().unwrap();
            guard.rng = seed_for_mod_at(100, 0, |r| r <= 30);
            pump(&mut guard, 5_500);
            assert_eq!(guard.world.monsters.get(&2001).unwrap().forced_target_session, Some(1),
                "战吼命中应把施法者会话写入怪物锁定目标（C# target.Target = player）");
        }
        // 施法者走出怪物视野(8)但留在 DataRange(16) 内：锁定目标不因视野失效而清除，
        // 怪物应持续追击（正常 AI 在此距离根本不会选中施法者）。
        {
            let mut guard = state.lock().unwrap();
            guard.accounts.get_mut("cry").unwrap().characters[0].x = 10;
            guard.world.monsters.get_mut(&2001).unwrap().last_move = None;
        }
        let _ = crate::world::tick(&state);
        {
            let guard = state.lock().unwrap();
            let m = guard.world.monsters.get(&2001).unwrap();
            assert_eq!((m.x, m.direction), (20, 6),
                "锁定目标应向施法者(10,20)方向追击一步（向西=6）");
            assert_eq!(m.forced_target_session, Some(1), "追击中锁定保持");
        }
        // 锁定目标超出 DataRange(16)：按 `Process:1325-1326` 清除。
        {
            let mut guard = state.lock().unwrap();
            guard.world.monsters.get_mut(&2001).unwrap().x = 38;
        }
        let _ = crate::world::tick(&state);
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.world.monsters.get(&2001).unwrap().forced_target_session, None,
                "距离超过 DataRange(16) 的锁定目标应被清除");
        }
    }

    /// C# `PlayerObject.IsAttackTarget(MonsterObject)`（`PlayerObject.cs:5297`）：
    /// 召唤兽按主人 `AMode` 与「主人链」（主人被目标打过 / 主人打过目标 / 已锁定）
    /// 攻击玩家；主人 AMode=Peace/EnemyGuild 或无主人链时不攻击。
    #[test]
    fn pet_attacks_players_per_master_link_and_attack_mode() {
        let state = test_shared();
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(40, 40, &[]));
            let mut master = base_character(1, "主人", 0, 20, 20, 20);
            master.a_mode = crate::pk::attack_mode::ALL;
            let _rx = add_character(&mut guard, "master", master, 1, 7);
            // 注意 add_character 硬编码 char_index=Some(1)，角色 index 必须为 1 才能进玩家列表。
            let mut victim = base_character(1, "路人", 0, 20, 22, 20);
            victim.hp = 10;
            let _rx2 = add_character(&mut guard, "victim", victim, 2, 8);
            let mut pet = test_monster(3001, 21, 20, 100, 0);
            pet.is_pet = true;
            pet.owner_session = Some(1);
            pet.min_dc = 5;
            pet.max_dc = 5;
            guard.world.monsters.insert(3001, pet);
            guard.time_ms = 5_000;
        }
        // 无主人链：宠物不打玩家（C# `LastHitter` 链不成立且无宠物锁定）。
        let _ = crate::world::tick(&state);
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.accounts.get("victim").unwrap().characters[0].hp, 10,
                "无主人链时召唤兽不打玩家");
        }
        // 主人被打过（master.last_hitter = 路人 oid 8）→ 宠物攻击路人。
        {
            let mut guard = state.lock().unwrap();
            let now = guard.time_ms;
            let master = guard.accounts.get_mut("master").unwrap();
            master.characters[0].last_hitter = 8;
            // last_hit_at_ms 是击杀者链过期时间（pk.rs: `now >= last_hit_at_ms` 即清零），
            // 需设在足够远的未来，避免下一 tick 过期清链。
            master.characters[0].last_hit_at_ms = now + 60_000;
            guard.world.monsters.get_mut(&3001).unwrap().last_attack = None;
        }
        let _ = crate::world::tick(&state);
        {
            let guard = state.lock().unwrap();
            let victim = guard.accounts.get("victim").unwrap().characters[0].clone();
            assert!(victim.hp < 10, "主人被打后召唤兽应攻击玩家：hp={}", victim.hp);
            // C#：宠物（MonsterObject）攻击不设棕名/PK 链。
            assert_eq!(victim.last_hitter, 0, "宠物攻击不写入 PK 击杀者链");
        }
    }

    #[test]
    fn portal_creates_spell_objects_and_pairs_teleport() {
        let state = test_shared();
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let _rx;
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(40, 40, &[]));
            let mut c = base_character(1, "传送门", 1, 30, 20, 20);
            c.mp = 1000;
            c.direction = 4;
            c.magics.push(learned(spell::PORTAL, 2));
            _rx = add_character(&mut guard, "portal", c, 1, 7);
            guard.time_ms = 5_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: spell::PORTAL, direction: 4, target_id: 0, x: 22, y: 20, spell_target_lock: false,
        });
        {
            let mut guard = state.lock().unwrap();
            assert!(matches!(guard.pending_magic.first().map(|p| &p.kind),
                Some(PendingMagicKind::Portal { x: 22, y: 20, duration: 90, passthrough: 3 })),
                "2 级传送门应为 90 秒、可通过 3 次");
            pump(&mut guard, 5_500);
            let portals: Vec<_> = guard.spell_objects.iter()
                .filter(|s| s.spell == spell::PORTAL).collect();
            assert_eq!(portals.len(), 1, "第一个传送门应已生成");
            assert_eq!(
                (portals[0].x, portals[0].y, portals[0].value, portals[0].tick_speed_ms),
                (22, 20, 3, 2000),
            );
            assert_eq!(portals[0].expire_time_ms, 5_500 + 90_000);
            ready_caster(&mut guard, "portal", 1000);
            guard.time_ms = 6_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: spell::PORTAL, direction: 4, target_id: 0, x: 20, y: 24, spell_target_lock: false,
        });
        {
            let mut guard = state.lock().unwrap();
            pump(&mut guard, 6_500);
            assert_eq!(guard.spell_objects.iter()
                .filter(|s| s.spell == spell::PORTAL).count(), 2, "第二座传送门应已生成");
        }
        // 站上第一座传送门，朝下（4）→ 传送到第二座传送门下方 (20,25)。
        {
            let mut guard = state.lock().unwrap();
            if let Some(ch) = guard.accounts.get_mut("portal")
                .and_then(|a| a.characters.first_mut())
            {
                ch.x = 22;
                ch.y = 20;
                ch.direction = 4;
            }
            guard.time_ms = 7_500;
            pump(&mut guard, 7_500);
            assert_eq!(guard.pending_teleports.len(), 1, "踩上传送门应排一次传送");
            let tp = &guard.pending_teleports[0];
            assert_eq!(
                (tp.session_id, tp.map.as_str(), tp.x, tp.y, tp.spell),
                (1, "0", 20, 25, spell::PORTAL),
            );
            let first = guard.spell_objects.iter()
                .find(|s| s.spell == spell::PORTAL && s.x == 22)
                .expect("第一座传送门应仍在");
            assert_eq!(first.value, 2, "使用一次后 Value 应递减");
        }
    }

    #[test]
    fn counter_attack_strikes_back_when_player_is_hit() {
        let mut guard = test_guard();
        guard.grid = Some(test_grid(40, 40, &[]));
        let mut c = base_character(1, "反击", 0, 35, 20, 20);
        c.hp = 1000;
        c.mp = 1000;
        c.magics.push(learned(spell::COUNTER_ATTACK, 3));
        let _rx = add_character(&mut guard, "ctr", c, 1, 7);
        guard.world.monsters.insert(900, test_monster(900, 21, 20, 5000, 0));
        guard.time_ms = 10_000;
        let mut fired = false;
        for attempt in 0..64u64 {
            {
                let st = guard.player_skills.entry(1).or_default();
                st.counter_attack = true;
                st.counter_attack_until_ms = 17_000;
            }
            guard.rng = 0x1234_5678_9ABC_DEF1u64.wrapping_add(attempt);
            let mut direct = Vec::new();
            let mut broadcast = Vec::new();
            counter_attack_cast(
                &mut guard, 1, MagicTargetRef::Monster(900), &mut direct, &mut broadcast,
            );
            if direct.iter().any(|(sid, m)| *sid == 1 && matches!(m,
                ServerMessage::ObjectMagic { spell, cast: true, .. }
                    if *spell == spell::COUNTER_ATTACK))
            {
                fired = true;
                break;
            }
            guard.pending_magic.clear();
            guard.player_skills.entry(1).or_default().counter_attack = false;
        }
        assert!(fired, "反击应在若干随机种子下成功触发");
        assert!(!guard.player_skills.get(&1).unwrap().counter_attack,
            "触发后应清除 CounterAttack 标记");
        assert!(matches!(guard.pending_magic.first().map(|p| &p.kind),
            Some(PendingMagicKind::CounterAttack { .. })), "应排入延时 AC 反击伤害");
        let hp_before = guard.world.monsters.get(&900).unwrap().hp;
        pump(&mut guard, 10_000);
        assert!(guard.world.monsters.get(&900).map(|m| m.hp).unwrap_or(0) < hp_before,
            "反击应造成 AC 伤害");
    }

    #[test]
    fn focus_and_meditation_roll_from_real_skills() {
        let mut guard = test_guard();
        guard.grid = Some(test_grid(40, 40, &[]));
        let mut c = base_character(1, "专注", 4, 30, 20, 20);
        c.magics.push(learned(spell::FOCUS, 1));
        c.magics.push(learned(spell::MEDITATION, 3));
        let _rx = add_character(&mut guard, "archer", c, 1, 7);
        // Focus：`Random.Next(5) <= Level`。
        guard.rng = seed_for_mod_at(5, 0, |r| r <= 1);
        let mut direct = Vec::new();
        assert!(range_focus_roll(&mut guard, 1, &mut direct), "专注应在概率命中时触发");
        guard.rng = seed_for_mod_at(5, 0, |r| r > 1);
        assert!(!range_focus_roll(&mut guard, 1, &mut direct), "未过专注判定应返回 false");

        // Meditation：`Random.Next(10) >= 8 - 等级 - 集中加持`（3 级 → >= 5）。
        guard.rng = seed_for_mod_at(10, 0, |r| r >= 5);
        let mut direct = Vec::new();
        let mut broadcast = Vec::new();
        gather_element(&mut guard, 1, &mut direct, &mut broadcast);
        let skill = guard.player_skills.get(&1).unwrap();
        assert_eq!(skill.elements_level, 1, "冥想术 3 级应收集到 1 点元素值");
        assert!(!skill.has_elemental, "不足 50 点尚不显示元素球");
        guard.rng = seed_for_mod_at(10, 0, |r| r < 5);
        gather_element(&mut guard, 1, &mut direct, &mut broadcast);
        assert_eq!(guard.player_skills.get(&1).unwrap().elements_level, 1, "未过判定不应收集");
    }

    #[test]
    fn fast_move_is_a_no_op_cast() {
        let state = test_shared();
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let rx;
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(40, 40, &[]));
            let mut c = base_character(1, "快速移动", 1, 30, 20, 20);
            c.mp = 1000;
            c.magics.push(learned(spell::FAST_MOVE, 2));
            rx = add_character(&mut guard, "fastmove", c, 1, 7);
            guard.world.monsters.insert(2101, test_monster(2101, 21, 20, 500, 0));
            guard.time_ms = 5_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: spell::FAST_MOVE, direction: 2, target_id: 2101, x: 21, y: 20, spell_target_lock: false,
        });
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m, ServerMessage::Magic { spell: 54, cast: false, .. })),
            "快速移动应回 S.Magic{{cast:false}}: {msgs:?}");
        let guard = state.lock().unwrap();
        assert!(guard.pending_magic.is_empty(), "快速移动不应排入任何延时动作");
        assert_eq!(guard.world.monsters.get(&2101).unwrap().hp, 500, "快速移动不应造成伤害");
    }

    #[test]
    fn ranged_attack_queues_two_stage_delayed_damage() {
        // C# `HumanObject.RangeAttack:2880-2884`：命中排 `DelayedType.Damage`
        // （delay = distance*50 + 550，`ACAgility` + damageWeapon=true），
        // 未命中排 `DelayedType.DamageIndicator`（Miss）。
        let state = test_shared();
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let rx;
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(40, 40, &[]));
            let mut c = base_character(1, "弓手", 4, 30, 20, 20);
            // 从真实物品表找一把弓（Shape / 100 == 2）装备到武器槽。
            let bow = guard.entities.items.values()
                .find(|i| i.shape / 100 == 2)
                .map(|i| (i.id, i.shape))
                .expect("物品表应包含弓类武器");
            c.equipment = vec![Some(crate::state::CharacterItem {
                unique_id: 1, item_index: bow.0, count: 1, current_dura: 1000, max_dura: 1000,
                soul_bound_id: -1, identified: true, cursed: false, wedding_ring: -1,
                buyback_expiry_date_ms: 0, added_stats: Vec::new(),
            })];
            rx = add_character(&mut guard, "archer", c, 1, 7);
            guard.world.monsters.insert(2101, test_monster(2101, 20, 23, 5000, 0));
            guard.time_ms = 10_000;
        }
        crate::world::player_range_attack(&state, &logs, 1, 4, 0, 0, 2101, 20, 23);
        let guard = state.lock().unwrap();
        assert_eq!(guard.pending_magic.len(), 1, "远程普攻应排入一条延时弹道");
        let pending = &guard.pending_magic[0];
        let distance = 3;
        assert_eq!(pending.due_ms, 10_000 + distance as u64 * 50 + 550,
            "延时弹道应为 distance*50 + 550（C# 每 50ms/步 + 500 + 50）");
        assert_eq!(pending.map, "0", "延时动作应挂在施法地图");
        assert!(matches!(pending.kind,
            crate::state::PendingMagicKind::WeaponDamage { .. }
            | crate::state::PendingMagicKind::RangedMiss { .. }),
            "应排入 RangedDamage/RangedMiss，实际 {:?}", pending.kind);
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m, ServerMessage::ObjectRangeAttack { spell, .. }
            if *spell == 0 || *spell == spell::FOCUS)), "应广播 ObjectRangeAttack: {msgs:?}");
        assert!(msgs.iter().all(|m| !matches!(m, ServerMessage::ObjectStruck { .. })),
            "命中结算前不应广播受击");
    }

    #[test]
    fn ranged_delayed_damage_resolves_with_ac_agility() {
        // C# `HumanObject.CompleteAttack:6829-6887`：`Attacked(damage, ACAgility, damageWeapon=true)`。
        let mut guard = test_guard();
        guard.grid = Some(test_grid(40, 40, &[]));
        let mut c = base_character(1, "弓手", 4, 30, 20, 20);
        c.equipment = vec![Some(crate::state::CharacterItem {
            unique_id: 1, item_index: 1, count: 1, current_dura: 1000, max_dura: 1000,
            soul_bound_id: -1, identified: true, cursed: false, wedding_ring: -1,
            buyback_expiry_date_ms: 0, added_stats: Vec::new(),
        })];
        let _rx = add_character(&mut guard, "archer", c, 1, 7);
        guard.world.monsters.insert(2101, test_monster(2101, 20, 21, 5000, 0));
        guard.time_ms = 10_000;
        guard.pending_magic.push(crate::state::PendingMagic {
            due_ms: 10_500,
            map: "0".into(),
            caster_session: 1,
            caster_account: "archer".into(),
            caster_index: 1,
            caster_object_id: 7,
            spell: 0,
            level: 0,
            kind: crate::state::PendingMagicKind::WeaponDamage {
                target: crate::state::MagicTargetRef::Monster(2101),
                x: 20, y: 21, damage: 100,
            },
        });
        let (direct, broadcast) = pump(&mut guard, 10_600);
        assert!(guard.world.monsters.get(&2101).map(|m| m.hp).unwrap_or(5000) < 5000,
            "延时弹道命中应造成伤害");
        assert!(broadcast.iter().any(|m| matches!(m, ServerMessage::ObjectStruck { object_id: 2101, .. })),
            "命中应广播 ObjectStruck");
        assert!(broadcast.iter().any(|m| matches!(m, ServerMessage::DamageIndicator { object_id: 2101, kind: 0, .. })),
            "命中应广播伤害飘字");
        assert!(direct.is_empty() || direct.iter().all(|(sid, _)| *sid == 1),
            "武器持久消息只发给施法者本人");
        // 武器持久：C# damageWeapon=true 命中后按 1/7 概率扣持久（`damage_weapon`）。
        // 这里不做确定性断言（随机），只验证不 panic。
    }

    #[test]
    fn ranged_miss_resolves_as_delayed_indicator() {
        // C# `HumanObject.CompleteDamageIndicator:6915-6922`：目标有效才广播 Miss 飘字。
        let mut guard = test_guard();
        guard.grid = Some(test_grid(40, 40, &[]));
        let c = base_character(1, "弓手", 4, 30, 20, 20);
        let _rx = add_character(&mut guard, "archer", c, 1, 7);
        guard.world.monsters.insert(2101, test_monster(2101, 20, 21, 5000, 0));
        guard.time_ms = 10_000;
        guard.pending_magic.push(crate::state::PendingMagic {
            due_ms: 10_500,
            map: "0".into(),
            caster_session: 1,
            caster_account: "archer".into(),
            caster_index: 1,
            caster_object_id: 7,
            spell: 0,
            level: 0,
            kind: crate::state::PendingMagicKind::RangedMiss {
                target: crate::state::MagicTargetRef::Monster(2101),
                x: 20, y: 21,
            },
        });
        let (_, broadcast) = pump(&mut guard, 10_600);
        assert!(broadcast.iter().any(|m| matches!(m,
            ServerMessage::DamageIndicator { object_id: 2101, kind: 1, damage: 0 })),
            "未命中应延时广播 Miss 飘字");
        assert_eq!(guard.world.monsters.get(&2101).unwrap().hp, 5000,
            "未命中不应造成伤害");
    }

    #[test]
    fn melee_attack_queues_delayed_two_stage_damage() {
        // C# `HumanObject.Attack:3246-3253`：命中排 `DelayedType.Damage`（+300ms，
        // `ACAgility` + damageWeapon=true），由 `CompleteAttack` 延时结算。
        let state = test_shared();
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let rx;
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(40, 40, &[]));
            let c = base_character(1, "战士", 0, 35, 20, 20);
            rx = add_character(&mut guard, "warrior", c, 1, 7);
            guard.world.monsters.insert(2101, test_monster(2101, 21, 20, 5000, 0));
            guard.time_ms = 10_000;
        }
        crate::world::player_attack(&state, &logs, 1, 2, 0);
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic.len(), 1, "近战普攻应排入一条延时伤害");
            let p = &guard.pending_magic[0];
            assert_eq!(p.due_ms, 10_300, "近战应排 +300ms DelayedType.Damage");
            assert!(matches!(p.kind, crate::state::PendingMagicKind::WeaponDamage { .. }));
            assert_eq!(guard.world.monsters.get(&2101).unwrap().hp, 5000,
                "两段式：结算前不应扣血");
        }
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m, ServerMessage::ObjectAttack { .. })),
            "攻击动作应立即广播: {msgs:?}");
        assert!(msgs.iter().all(|m| !matches!(m, ServerMessage::ObjectStruck { .. })),
            "受击应延时到 CompleteAttack 才广播");
        let mut guard = state.lock().unwrap();
        let (_, broadcast) = pump(&mut guard, 10_600);
        assert!(guard.world.monsters.get(&2101).map(|m| m.hp).unwrap_or(5000) < 5000,
            "延时结算应造成 AC 伤害");
        assert!(broadcast.iter().any(|m| matches!(m,
            ServerMessage::ObjectStruck { object_id: 2101, .. })),
            "延时结算应广播 ObjectStruck");
        assert!(broadcast.iter().any(|m| matches!(m,
            ServerMessage::DamageIndicator { object_id: 2101, kind: 0, .. })),
            "延时结算应广播伤害飘字");
    }


    #[test]
    fn archer_summon_alive_time_recall_and_out_of_range_self_destruct() {
        // C# `HumanObject.cs:6770` Vampire `AliveTime = Envir.Time + (Level*1500 + 15000)`；
        // `VampireSpider.Process:30-36`：主人不在同图 15 格内或超时 → `Die()`；
        // 同名在场 `HumanObject.cs:6744-6746`：`DelayedType.Recall +500`（`PetRecall(target)`
        // 传送到目标位置）并 `monster.Target = target`。
        let state = test_shared();
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let rx;
        {
            let mut guard = state.lock().unwrap();
            guard.grid = Some(test_grid(60, 60, &[]));
            let mut c = base_character(1, "弓手", 4, 30, 20, 20);
            c.magics.push(learned(132, 3));
            rx = add_character(&mut guard, "archer", c, 1, 7);
            guard.time_ms = 10_000;
        }
        // 1. 召唤吸血蜘蛛：alive_until_ms = 10_000 + 3*1500 + 15000 = 29_500。
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 132, direction: 2, target_id: 0, x: 21, y: 20, spell_target_lock: false,
        });
        let pet_id;
        {
            let mut guard = state.lock().unwrap();
            assert!(matches!(guard.pending_magic[0].kind,
                PendingMagicKind::ArcherSummon { alive_until_ms: 29_500, .. }),
                "ArcherSummon 应携带 AliveTime：{:?}", guard.pending_magic[0].kind);
            let (_, broadcast) = pump(&mut guard, 11_600);
            let pets: Vec<_> = guard.world.monsters.values()
                .filter(|m| m.is_pet && m.owner_session == Some(1)).cloned().collect();
            assert_eq!(pets.len(), 1, "应生成 1 只宠物");
            pet_id = pets[0].object_id;
            assert_eq!(pets[0].name, "吸血蜘蛛");
            assert_eq!(pets[0].alive_until_ms, 29_500, "AliveTime 应落到怪物状态");
            assert!(broadcast.iter().any(|m| matches!(m, ServerMessage::ObjectMonster(_))));
        }
        // 2. AliveTime 到期：world tick 自毁并广播死亡/移除。
        {
            let mut guard = state.lock().unwrap();
            guard.time_ms = 29_600;
        }
        let _ = crate::world::tick(&state);
        {
            let guard = state.lock().unwrap();
            assert!(guard.world.monsters.get(&pet_id).is_none(), "超时应自毁");
            let msgs = drain(&rx);
            assert!(msgs.iter().any(|m| matches!(m,
                ServerMessage::ObjectDied { object_id, .. } if *object_id == pet_id)),
                "自毁应广播 ObjectDied：{msgs:?}");
            assert!(msgs.iter().any(|m| matches!(m,
                ServerMessage::ObjectRemove { object_id } if *object_id == pet_id)));
        }
        // 3. 同名在场：施法转为 RecallPet（传送至目标位置）。
        {
            let mut guard = state.lock().unwrap();
            ready_caster(&mut guard, "archer", 1000);
            guard.world.monsters.insert(2101, test_monster(2101, 25, 20, 5000, 0));
            guard.time_ms = 30_000;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 132, direction: 2, target_id: 2101, x: 21, y: 20, spell_target_lock: false,
        });
        {
            let mut guard = state.lock().unwrap();
            let (_, broadcast) = pump(&mut guard, 31_300);
            assert!(broadcast.iter().any(|m| matches!(m, ServerMessage::ObjectMonster(_))),
                "第二次召唤应生成实体");
            let pets: Vec<_> = guard.world.monsters.values()
                .filter(|m| m.is_pet && m.owner_session == Some(1)).cloned().collect();
            assert_eq!(pets.len(), 1, "应重新生成一只吸血蜘蛛");
            assert_eq!(pets[0].alive_until_ms, 30_000 + 3 * 1500 + 15_000,
                "第二只宠物也应携带 AliveTime");
        }
        // 同名后再次施法：同名判定在 C# `CompleteMagic`（ArcherSummon 结算）时进行，
        // 结算后转为 `RecallPet`（+500ms，传送至目标位置）。
        {
            let mut guard = state.lock().unwrap();
            ready_caster(&mut guard, "archer", 1000);
            guard.time_ms = 31_300;
        }
        cast_magic(&state, &logs, 1, CastRequest {
            spell: 132, direction: 2, target_id: 2101, x: 21, y: 20, spell_target_lock: false,
        });
        {
            let mut guard = state.lock().unwrap();
            let (_, _) = pump(&mut guard, 32_800);
            assert!(matches!(&guard.pending_magic[0].kind,
                PendingMagicKind::RecallPet { pet_id, to: Some((25, 20)) }
                    if guard.world.monsters.get(pet_id).map(|m| m.is_pet).unwrap_or(false)),
                "同名应生成带目标位置的 RecallPet：{:?}", guard.pending_magic[0].kind);
            let (_, _) = pump(&mut guard, 33_400);
            let pet = guard.world.monsters.values()
                .find(|m| m.is_pet && m.owner_session == Some(1)).unwrap();
            assert_eq!((pet.x, pet.y), (25, 20), "应传送到目标位置（PetRecall(target)）");
        }
        // 4. 主人移出 15 格：world tick 自毁。
        {
            let mut guard = state.lock().unwrap();
            guard.accounts.get_mut("archer").unwrap().characters[0].x = 50;
            guard.time_ms = 34_000;
        }
        let _ = crate::world::tick(&state);
        {
            let guard = state.lock().unwrap();
            assert!(guard.world.monsters.values()
                .any(|m| m.is_pet && m.owner_session == Some(1)) == false,
                "主人超出 15 格应自毁");
        }
    }

    /// C# `ItemObject.Owner` 归属拾取：非归属者（且非同组）拾取失败并提示；
    /// 归属者 / 同组成员 / 归属过期后均可拾取。归属时长 `Settings.Minute` = 60 秒。
    #[test]
    fn drop_ownership_blocks_non_owner_pickup() {
        use crate::state::{GroundItem, ITEM_TIME_OUT_MS};
        let state = test_shared();
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let mut guard = state.lock().unwrap();
        guard.start_map = "0".into();
        guard.start_pos = (50, 50);
        guard.current_map = "0".into();
        let rx_owner = add_character(&mut guard, "owner", base_character(1, "归属者", 0, 22, 50, 50), 1, 101);
        let rx_other = add_character(&mut guard, "other", base_character(1, "路人", 0, 20, 51, 50), 2, 102);
        // 归属中的地面物品（object_id 500）与归属过期的物品（501）。
        let item = crate::state::CharacterItem { item_index: 1, unique_id: 11, count: 1, current_dura: 100, ..Default::default() };
        let view = crate::items::item_view(&guard, &item);
        let (owner_until, expire_at) =
            (guard.time_ms + 60_000, guard.time_ms + ITEM_TIME_OUT_MS);
        guard.world.ground_items.insert(500, GroundItem {
            object_id: 500, item: item.clone(), name: view.name.clone(), image: view.image,
            grade: view.grade, x: 50, y: 50, from_monster: true, is_gold: false, gold_amount: 0,
            owner_session: Some(1), owner_until_ms: owner_until, expire_time_ms: expire_at,
        });
        guard.world.ground_items.insert(501, GroundItem {
            object_id: 501, item: item.clone(), name: view.name.clone(), image: view.image,
            grade: view.grade, x: 50, y: 50, from_monster: true, is_gold: false, gold_amount: 0,
            owner_session: Some(1), owner_until_ms: owner_until - 1, expire_time_ms: expire_at,
        });
        drop(guard);
        // 1) 非归属者拾取：失败、物品留在地上、收到提示。
        crate::items::pick_up(&state, &logs, 2, 500);
        {
            let guard = state.lock().unwrap();
            assert!(guard.world.ground_items.contains_key(&500), "归属期内路人不能拾取");
        }
        let sent = rx_other.try_recv().expect("路人应收到拾取失败提示");
        assert!(String::from_utf8_lossy(&sent).contains("无法拾取"),
            "提示应包含归属失败文案");
        // 2) 同组成员可拾取（C# `!IsGroupMember(ob.Owner)` 豁免）。
        state.lock().unwrap().groups.push(vec![1, 2]);
        crate::items::pick_up(&state, &logs, 2, 500);
        {
            let guard = state.lock().unwrap();
            assert!(!guard.world.ground_items.contains_key(&500),
                "同组成员应能拾取归属物品");
        }
        let _ = rx_owner.try_recv();
        // 3) 归属过期后路人可拾取。
        crate::items::pick_up(&state, &logs, 2, 501);
        {
            let guard = state.lock().unwrap();
            assert!(!guard.world.ground_items.contains_key(&501),
                "OwnerTime 过期后应无归属限制");
        }
    }

    /// C# `PlayerObject.GainExp(uint, MapObject)`：ReduceExp 等级差衰减 + 组队
    /// `partyExpRate[nearCount-1]` 按 `DataRange(16)` 内成员等级比例分摊。
    #[test]
    fn monster_exp_reduces_by_level_gap_and_shares_with_party() {
        let mut guard = test_guard();
        guard.start_map = "0".into();
        guard.start_pos = (60, 60);
        add_character(&mut guard, "a", base_character(1, "高等级", 0, 45, 60, 60), 1, 201);
        add_character(&mut guard, "b", base_character(1, "低等级", 0, 10, 61, 60), 2, 202);
        // 组队（近距 2 人 → 倍率 1.3；等级和 55）。
        guard.groups.push(vec![1, 2]);
        // GainExperience 金额断言（角色 exp 会受经验表升级影响，不直接比对）。
        let exp_amounts = |direct: &[(u64, ServerMessage)]| -> Vec<u32> {
            direct.iter().filter_map(|(_, m)| match m {
                ServerMessage::GainExperience { amount } => Some(*amount),
                _ => None,
            }).collect()
        };
        let mut direct = Vec::new();
        let mut broadcast = Vec::new();
        // 1) 等级差衰减：玩家 45 级杀 30 级怪（超出 5 级）：1000 - max(1000/15,1)*5 = 670；
        //    组队分摊：670 * 1.3 = 87100（万分基准）；高级 87100*45/55/100 = 712、低级 158。
        crate::items::grant_monster_exp(&mut guard, 1, 1000, Some(30), &mut direct, &mut broadcast);
        assert_eq!(exp_amounts(&direct), vec![712, 158],
            "近距 2 人按 partyExpRate(1.3) 与等级比例分摊（含 ReduceExp 衰减）");
        // 2) 远距成员（>16）不分摊：全额归近距者。
        guard.accounts.get_mut("b").unwrap().characters[0].x = 100;
        let mut direct = Vec::new();
        let mut broadcast = Vec::new();
        crate::items::grant_monster_exp(&mut guard, 1, 1000, Some(30), &mut direct, &mut broadcast);
        assert_eq!(exp_amounts(&direct), vec![670],
            "远距成员不分摊，近距者拿 ReduceExp 后全额");
    }

    /// C# `ItemObject.Process`：地面掉落物 `ExpireTime` 到期由世界 tick 删除。
    #[test]
    fn ground_item_expires_and_is_removed_by_world_tick() {
        use crate::state::{GroundItem, ITEM_TIME_OUT_MS};
        let state = test_shared();
        let mut guard = state.lock().unwrap();
        guard.start_map = "0".into();
        guard.start_pos = (70, 70);
        guard.current_map = "0".into();
        guard.grid = Some(test_grid(60, 60, &[]));
        add_character(&mut guard, "p", base_character(1, "玩家", 0, 20, 70, 70), 1, 301);
        guard.time_ms = 1_000;
        let item = crate::state::CharacterItem { item_index: 1, unique_id: 21, count: 1, current_dura: 100, ..Default::default() };
        let view = crate::items::item_view(&guard, &item);
        let now = guard.time_ms;
        guard.world.ground_items.insert(600, GroundItem {
            object_id: 600, item: item.clone(), name: view.name.clone(), image: view.image,
            grade: view.grade, x: 70, y: 70, from_monster: false, is_gold: false, gold_amount: 0,
            owner_session: None, owner_until_ms: 0, expire_time_ms: now - 1,
        });
        guard.world.ground_items.insert(601, GroundItem {
            object_id: 601, item, name: view.name.clone(), image: view.image,
            grade: view.grade, x: 70, y: 71, from_monster: false, is_gold: false, gold_amount: 0,
            owner_session: None, owner_until_ms: 0, expire_time_ms: now + ITEM_TIME_OUT_MS,
        });
        drop(guard);
        let _ = crate::world::tick(&state);
        let guard = state.lock().unwrap();
        assert!(!guard.world.ground_items.contains_key(&600), "过期掉落物应被 tick 删除");
        assert!(guard.world.ground_items.contains_key(&601), "未过期掉落物保留");
    }

    /// 构造挖矿测试环境：玩家 (20,20)、目标格 (21,20) 为矿墙、矿区配置可确定性命中。
    fn mining_setup(guard: &mut RuntimeState) {
        guard.grid = Some(test_grid(40, 40, &[(21, 20)]));
        // 矿区：地图 "0" 全图 mine_index=1；确定性配置（必中碎屑、必中产出段）。
        guard.maps.retain(|m| !m.file.eq_ignore_ascii_case("0"));
        guard.maps.push(rustcrystal_common::data::MapInfoEntry {
            file: "0".into(), mine_index: 1, ..Default::default()
        });
        guard.mine_sets = vec![rustcrystal_common::data::MineSet {
            name: "测试矿区".into(),
            spot_regen_rate: 5,
            max_stones: 80,
            hit_rate: 100,
            drop_rate: 100,
            total_slots: 1,
            drops: vec![rustcrystal_common::data::MineDrop {
                item_name: "金矿".into(),
                min_slot: 0, max_slot: 0, min_dura: 3, max_dura: 16,
                bonus_chance: 0, max_bonus_dura: 0,
            }],
        }];
        // 预置矿点剩余次数（C# 首挖 stones_left=0 时只走再生）。
        guard.mine_spots.insert(("0".into(), 21, 20), crate::state::MineSpot {
            stones_left: 10, last_regen_tick: 0,
        });
        guard.time_ms = 10_000;
    }

    /// 鹤嘴锄装备（真实物品表 id 836，`CanMine`）。
    fn pickaxe() -> Option<crate::state::CharacterItem> {
        Some(crate::state::CharacterItem {
            unique_id: 1,
            item_index: 836,
            count: 1,
            current_dura: 1000,
            max_dura: 1000,
            soul_bound_id: -1, identified: true, cursed: false,
            wedding_ring: -1, buyback_expiry_date_ms: 0, added_stats: Vec::new(),
        })
    }

    #[test]
    fn mining_requires_pickaxe_and_mine_zone() {
        // C# `Attack:3347-3357`：武器必须 `CanMine`（鹤嘴锄）且目标格在矿区内，否则直接返回。
        let mut guard = test_guard();
        guard.grid = Some(test_grid(40, 40, &[(21, 20)]));
        guard.time_ms = 10_000;
        // 矿区内但武器不可挖矿（默认装备空）。
        let c = base_character(1, "战士", 0, 35, 20, 20);
        let _rx = add_character(&mut guard, "warrior", c, 1, 7);
        let mut to_session = Vec::new();
        let mut broadcast = Vec::new();
        crate::world::mining_attempt(
            &mut guard, 1, Some("warrior".into()), Some(1), 7,
            21, 20, 2, &mut to_session, &mut broadcast,
        );
        assert!(guard.mine_spots.is_empty(), "无鹤嘴锄不应创建矿点状态");
        assert!(guard.pending_magic.is_empty(), "无鹤嘴锄不应排延时");
        // 鹤嘴锄但非矿区（maps 无 mine_index=1 的 "0" 条目）。
        let mut guard = test_guard();
        guard.grid = Some(test_grid(40, 40, &[(21, 20)]));
        guard.maps.retain(|m| !m.file.eq_ignore_ascii_case("0"));
        guard.mine_sets = vec![rustcrystal_common::data::MineSet::default()];
        let mut c = base_character(1, "战士", 0, 35, 20, 20);
        c.equipment = vec![pickaxe()];
        let _rx = add_character(&mut guard, "warrior", c, 1, 7);
        guard.time_ms = 10_000;
        let mut to_session = Vec::new();
        let mut broadcast = Vec::new();
        crate::world::mining_attempt(
            &mut guard, 1, Some("warrior".into()), Some(1), 7,
            21, 20, 2, &mut to_session, &mut broadcast,
        );
        assert!(guard.mine_spots.is_empty(), "非矿区不应创建矿点状态");
        assert!(guard.pending_magic.is_empty(), "非矿区不应排延时");
    }

    #[test]
    fn mining_attack_queues_delayed_mine_effect() {
        // C# `Attack:3344-3420`：命中碎屑判定后排 `DelayedType.Mine` +400ms。
        let state = test_shared();
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let rx;
        {
            let mut guard = state.lock().unwrap();
            mining_setup(&mut guard);
            let mut c = base_character(1, "战士", 0, 35, 20, 20);
            c.equipment = vec![pickaxe()];
            rx = add_character(&mut guard, "warrior", c, 1, 7);
        }
        crate::world::player_attack(&state, &logs, 1, 2, 0);
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.pending_magic.len(), 1, "挖矿应排一条 MapEffect 延时");
            let p = &guard.pending_magic[0];
            assert_eq!(p.due_ms, 10_400, "C# DelayedType.Mine 为 +400ms");
            assert!(matches!(p.kind, crate::state::PendingMagicKind::Mine { x: 20, y: 20 }),
                "延时 Mine 的碎屑位置应为玩家脚下 (20,20)，实际 {:?}", p.kind);
            let spot = guard.mine_spots.get(&("0".into(), 21, 20)).unwrap();
            assert_eq!(spot.stones_left, 9, "每挖一次 StonesLeft 减 1");
            let dura = guard.accounts.get("warrior").unwrap().characters[0]
                .equipment[0].as_ref().unwrap().current_dura;
            assert!(dura < 1000, "C# DamageItem(5+rand(15)) 应扣武器持久，实际 {dura}");
        }
        let msgs = drain(&rx);
        assert!(msgs.iter().any(|m| matches!(m, ServerMessage::ObjectAttack { .. })),
            "挖矿攻击动作应立即广播");
        assert!(msgs.iter().all(|m| !matches!(m, ServerMessage::MapEffect { .. })),
            "MapEffect 应延时到 CompleteMine 才广播");
        // 延时结算：MapEffect + 碎屑方向 +1。
        let mut guard = state.lock().unwrap();
        let (_, broadcast) = pump(&mut guard, 10_500);
        // C# CompleteMine 的 Value = 结算时刻玩家朝向（本测试攻击方向 2）。
        assert!(broadcast.iter().any(|m| matches!(m,
            ServerMessage::MapEffect { x: 20, y: 20, effect: 12, value: 2 })),
            "延时结算应广播 MapEffect{{Mine=12}}: {broadcast:?}");
        let rubble = guard.spell_objects.iter().find(|so| so.spell == spell::RUBBLE);
        assert!(rubble.is_some(), "玩家脚下应生成 Rubble 碎屑法术对象");
        assert_eq!(rubble.unwrap().direction, 1, "C# CompleteMine：碎屑方向 +1");
        assert!(broadcast.iter().any(|m| matches!(m, ServerMessage::ObjectSpell { spell: 201, .. })),
            "碎屑 GetInfo 应广播 ObjectSpell");
    }

    #[test]
    fn mining_payout_grants_ore_with_dura() {
        // C# `GetMinePayout:958-994`：命中 slot 段给矿石入包，持久 (min+rand(range))*1000。
        let mut guard = test_guard();
        mining_setup(&mut guard);
        let mut c = base_character(1, "战士", 0, 35, 20, 20);
        c.equipment = vec![pickaxe()];
        let _rx = add_character(&mut guard, "warrior", c, 1, 7);
        crate::world::mining_attempt(
            &mut guard, 1, Some("warrior".into()), Some(1), 7,
            21, 20, 2, &mut Vec::new(), &mut Vec::new(),
        );
        let character = &guard.accounts.get("warrior").unwrap().characters[0];
        let ore = character.inventory.iter().flatten()
            .find(|i| i.item_index == 827);
        assert!(ore.is_some(), "必中产出段应把金矿(827)放入背包");
        let ore = ore.unwrap();
        assert!(ore.current_dura >= 3000 && ore.current_dura <= 16000,
            "金矿持久应为 (3+rand(13))*1000，实际 {}", ore.current_dura);
    }

    #[test]
    fn runtime_loads_mines_ini_config() {
        // C# `Settings.LoadMines`：RuntimeState 构造时读取 `Configs/Mines.ini`（真实配置），
        // 替代此前硬编码的两套默认矿区。
        let guard = test_guard();
        assert_eq!(guard.mine_sets.first().map(|s| s.name.as_str()), Some("BichonMines"),
            "Configs/Mines.ini 的 Mine0 应作为第一套矿区加载");
        assert_eq!(guard.mine_sets[0].total_slots, 120);
        assert_eq!(guard.mine_sets[0].drops[0].item_name, "金矿");
        assert_eq!(guard.mine_sets[0].drops[0].min_slot, 1);
    }

    #[test]
    fn mining_payout_applies_mine_rate_percent_bonus() {
        // C# `Attack:3398`：`Next(100) < (Mine.DropRate + Stats[Stat.MineRatePercent])`。
        // MineRatePercent（C# Stat=103，装备 `属性_挖矿速度%` + Buff stats 103 聚合）并入产出掷骰。
        let mut guard = test_guard();
        mining_setup(&mut guard);
        // 产出段只 50% 命中（drop_rate=50），叠加 Buff 的 MineRatePercent=50 后必中。
        guard.mine_sets[0].drop_rate = 50;
        let mut c = base_character(1, "战士", 0, 35, 20, 20);
        c.equipment = vec![pickaxe()];
        c.buffs.push(crate::state::CharacterBuff {
            buff_type: 255,
            object_id: 1,
            expire_time_ms: 60_000,
            infinite: false,
            paused: false,
            caster_name: "测试".into(),
            caster_object_id: 1,
            stats: vec![(rustcrystal_common::data::stat::MINE_RATE_PERCENT, 50)],
            values: Vec::new(),
            flag_for_removal: false,
            last_time_ms: 0,
            next_time_ms: 0,
        });
        let _rx = add_character(&mut guard, "warrior", c, 1, 7);
        let derived = guard.derived_stats(&guard.accounts["warrior"].characters[0]);
        assert_eq!(derived.mine_rate_percent, 50,
            "Buff 的 MineRatePercent(103) 应聚合进派生属性（鹤嘴锄数据库挖矿加成为 0）");
        crate::world::mining_attempt(
            &mut guard, 1, Some("warrior".into()), Some(1), 7,
            21, 20, 2, &mut Vec::new(), &mut Vec::new(),
        );
        let character = &guard.accounts.get("warrior").unwrap().characters[0];
        let ore = character.inventory.iter().flatten()
            .find(|i| i.item_index == 827);
        assert!(ore.is_some(),
            "DropRate(50) + MineRatePercent(50) = 100 应必中产出段把金矿(827)放入背包");
    }

    #[test]
    fn mining_exhausted_spot_regens_stones() {
        // C# `Attack:3406-3413`：StonesLeft 耗尽后按 SpotRegenRate 分钟再生随机 MaxStones。
        let mut guard = test_guard();
        mining_setup(&mut guard);
        let mut c = base_character(1, "战士", 0, 35, 20, 20);
        c.equipment = vec![pickaxe()];
        let _rx = add_character(&mut guard, "warrior", c, 1, 7);
        let mut to_session = Vec::new();
        let mut broadcast = Vec::new();
        let key = ("0".into(), 21, 20);
        guard.mine_spots.insert(key.clone(), crate::state::MineSpot {
            stones_left: 0, last_regen_tick: 0,
        });
        crate::world::mining_attempt(
            &mut guard, 1, Some("warrior".into()), Some(1), 7,
            21, 20, 2, &mut to_session, &mut broadcast,
        );
        let spot = guard.mine_spots.get(&key).unwrap();
        assert!(spot.stones_left > 0, "耗尽矿点应再生出随机石头数");
        assert!(spot.last_regen_tick >= 10_000 + 5 * 60 * 1000,
            "再生时间应为 time + SpotRegenRate*60*1000");
    }
