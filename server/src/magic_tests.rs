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
            action_time_ms: 0, spell_time_ms: 0, attack_time_ms: 0,
            operate_time_ms: 0, enter_seq: 0,
        
            poisons: Vec::new(),
            hidden: false,
            rev_time_ms: 0,
            reincarnation_host: None,
            reincarnation_ready: false,
            active_reincarnation: false,
            reincarnation_target: None,
            reincarnation_expire_time_ms: 0,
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
            password_hash: 0, characters: vec![character], friends: Vec::new(), mails: Vec::new(),
        });
        guard.sessions.insert(session_id, Session {
            id: session_id, ip: "127.0.0.1".into(), nonce: String::new(), stage: Stage::Game,
            account: Some(account.into()), char_index: Some(1), object_id,
            npc_object_id: None, npc_page: String::new(), allow_group: true, group_invite: None,
            marriage_invite: None, divorce_invite: None, mentor_invite: None,
            world_map_setup_sent: false, next_teleport_at: None, next_attack_at: None,
            visible: HashSet::new(), world_ready: true, allow_trade: true, trade_invite: None,
            trade_partner: None, trade_items: vec![None; 10], trade_gold: 0, trade_locked: false,
            next_trade_at: None, unlock_curse: false, tx: SessionOutbox::for_test(tx),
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
            assert_eq!(guard.world.monsters.get(&1051).unwrap().hp < 500, true);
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
            assert_eq!(pending.due_ms, 5_000 + 1 * 50 + 500, "延迟 = MaxDistance*50+500");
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
        assert!(dealt >= 1 && dealt <= 30,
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
            40, 2000, 0, 10_000, false, 0, &mut broadcast,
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
            40, 2000, 0, 10_000, false, 0, &mut broadcast);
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

