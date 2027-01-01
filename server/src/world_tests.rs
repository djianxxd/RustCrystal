    use super::*;
    use crate::state::RespawnTimer;
    use rustcrystal_common::data::{load_all, load_map_grid};
    use std::path::{Path, PathBuf};

    fn test_state() -> (RuntimeState, Vec<MapInfoEntry>) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..").join("Crystal").join("Build").join("Server").join("Release");
        let maps = load_all(&root).unwrap().maps;
        let state = RuntimeState::new(&root, PathBuf::from("accounts_test.txt"), true);
        (state, maps)
    }

    #[test]
    fn world_spawns_monsters_near_start_and_places_npcs_at_database_coordinates() {
        let (mut guard, maps) = test_state();
        let map = maps.iter().find(|m| m.file == "0").unwrap().clone();
        let grid = load_map_grid(&guard.maps_dir, "0").unwrap();
        ensure_world(&mut guard, &map, &grid);

        let origin = map.start.unwrap();
        let near = guard.world.monsters.values()
            .filter(|m| (m.x - origin.0).abs().max((m.y - origin.1).abs()) <= 60)
            .count();
        assert!(near >= 3, "出生点附近应有可见怪物，实际 {near} 只");

        let cells: HashSet<_> = guard.world.monsters.values().map(|m| (m.x, m.y)).collect();
        assert_eq!(cells.len(), guard.world.monsters.len(), "怪物不应叠在同一格");

        for npc in guard.world.npcs.values() {
            let info = guard.entities.npcs.get(&npc.info_id).unwrap();
            assert_eq!((npc.x, npc.y), (info.x, info.y), "NPC 必须落在数据库原坐标");
        }
        let npc = guard.world.npcs.values()
            .find(|n| n.info_id == 1).expect("传送石应存在");
        assert_eq!((npc.x, npc.y), (287, 615));
    }

    /// 回归：独立发布的 dist/server 必须自带 Maps/0.map，否则进图退化成 1×1 假格子，
    /// 所有刷怪点落空，玩家一只怪都看不到（2026-12-17 实际故障）。
    #[test]
    fn dist_server_has_maps_and_spawns_monsters() {
        let dist = Path::new(env!("CARGO_MANIFEST_DIR")).join("../dist/server");
        if !dist.join("Envir/GameData.db").exists() { return; }
        assert!(dist.join("Maps/0.map").exists(),
            "dist/server/Maps/0.map 缺失：服务端会退化成 1×1 假格子导致全场无怪");
        let maps = load_all(&dist).unwrap().maps;
        let map = maps.iter().find(|m| m.file == "0").unwrap().clone();
        let grid = load_map_grid(&dist.join("Maps"), "0").unwrap();
        assert!(grid.width > 100 && grid.height > 100, "0.map 应加载为真实尺寸格子");
        let mut state = RuntimeState::new(&dist, PathBuf::from("accounts_dist_test.txt"), true);
        ensure_world(&mut state, &map, &grid);
        let origin = map.start.unwrap();
        let near = state.world.monsters.values()
            .filter(|m| (m.x - origin.0).abs().max((m.y - origin.1).abs()) <= 60)
            .count();
        assert!(near >= 3, "dist 出生点附近应有可见怪物，实际 {near} 只");
        let route_spawns = map.spawns.iter().filter(|s| !s.route.is_empty()).count();
        assert!(route_spawns > 0, "比奇省应有带 ROUTE 的刷怪点");
        let routed = state.world.monsters.values().filter(|m| !m.route.is_empty()).count();
        assert_eq!(routed, route_spawns,
            "dist/server 应自带 Envir/Routes 并让所有 ROUTE 刷怪点加载到巡逻路线");
    }

    #[test]
    fn town_guards_use_database_ai_and_are_neutral() {
        let (mut guard, maps) = test_state();
        let map = maps.iter().find(|m| m.file == "0").unwrap().clone();
        let grid = load_map_grid(&guard.maps_dir, "0").unwrap();
        ensure_world(&mut guard, &map, &grid);

        let guards: Vec<_> = guard.world.monsters.values()
            .filter(|m| is_guard_ai(m.ai)).collect();
        assert!(!guards.is_empty(), "比奇省应按 MapInfo 刷出卫士/弓箭护卫");
        for monster in guards {
            let info = guard.entities.monsters.get(&monster.info_id).unwrap();
            assert_eq!(monster.ai, info.ai, "守卫 AI 必须来自 GameData.db");
            assert_eq!(monster.image, info.image, "守卫外观必须来自 GameData.db");
            let (hp, ..) = guard.monster_rarity.scaled_monster(info, monster.rarity);
            assert_eq!(monster.max_hp, hp, "血量应等于数据库血量乘稀有度倍率");
            if monster.route.is_empty() {
                assert_eq!(monster.move_speed_ms, 0,
                    "无 ROUTE 的守卫按原版 CanMove 固定在刷怪点，不应移动");
            } else {
                assert!(monster.move_speed_ms > 0,
                    "带 ROUTE 的守卫/弓箭护卫按原版 CanMove 可沿路线巡逻（{}）", monster.name);
                assert!(monster.route.len() >= 2, "路线应加载到至少 2 个点");
            }
            let ServerMessage::ObjectMonster(packet) = monster_packet(monster) else { panic!("应下发怪物包") };
            assert_eq!(packet.name_colour, 0x87CEEB, "守卫名字为 C# Color.SkyBlue");
        }
        assert!(!monster_can_target_player(6, 0, false), "普通玩家不是守卫目标");
        assert!(monster_can_target_player(6, 200, false), "红名玩家应被守卫攻击");
        assert!(!monster_can_target_player(6, 200, true), "安全区内红名玩家不受守卫攻击");
        assert!(is_invulnerable_guard_ai(57), "弓箭护卫按中立守卫展示且不可伤害");
    }

    #[test]
    fn big_map_uses_original_npc_coordinates() {
        let (mut guard, maps) = test_state();
        let map = maps.iter().find(|m| m.file == "0").unwrap().clone();
        let grid = load_map_grid(&guard.maps_dir, "0").unwrap();
        ensure_world(&mut guard, &map, &grid);

        let Some(ServerMessage::NewMapInfo { info, .. }) =
            crate::mapinfo::map_info_message(&mut guard, map.index, &maps)
        else { panic!("应生成大地图记录") };
        let npc = info.npcs.iter().find(|n| n.index == 1).unwrap();
        assert_eq!((npc.x, npc.y), (287, 615), "大地图标点应使用 NPCs 表坐标");
    }

    /// 完整刷怪：按 RESPAWN 的 Count 全量生成（不再有 180 上限），落点在 spread 方形范围内
    /// 的可走空格、互不叠格，补刷间隔按分钟排定。
    #[test]
    fn full_respawn_spawns_exact_counts_within_spread_without_stacking() {
        let (mut guard, maps) = test_state();
        let map = maps.iter().find(|m| m.file == "0").unwrap().clone();
        let grid = load_map_grid(&guard.maps_dir, "0").unwrap();
        let started = Instant::now();
        ensure_world(&mut guard, &map, &grid);

        // 与 C# `Map.Load` 一致：怪物定义缺失的 RESPAWN 点不建组也不刷怪。
        let expected_groups: Vec<&SpawnInfo> = map.spawns.iter()
            .filter(|s| guard.entities.monsters.contains_key(&s.monster_id))
            .collect();
        assert_eq!(guard.world.respawns.len(), expected_groups.len());
        let expected_total: i32 = expected_groups.iter().map(|s| s.count).sum();
        assert_eq!(guard.world.monsters.len() as i32, expected_total,
            "应按 RESPAWN 数量全量刷怪（0 图 {expected_total} 只）");
        assert!(expected_total > 1000, "比奇省应全量刷出上千只，不再被旧上限截断");

        for point in &guard.world.respawns {
            assert_eq!(point.alive, point.spawn.count.max(0));
            let next = point.next_at.expect("每个刷怪点都应有下次补刷时间");
            assert!(next > started, "补刷时间应在未来");
            let wait = next.duration_since(started);
            assert!(wait >= Duration::from_secs(60), "补刷间隔至少 1 分钟（C# max(1, Delay)）");
            assert!(wait <= Duration::from_secs(180 * 60 + 5), "间隔不应超过数据里的最大 Delay");
        }

        let cells: HashSet<_> = guard.world.monsters.values().map(|m| (m.x, m.y)).collect();
        assert_eq!(cells.len(), guard.world.monsters.len(), "怪物不应叠在同一格");
        let spawn_of_slot: Vec<&SpawnInfo> = guard.world.respawns.iter().map(|p| &p.spawn).collect();
        let mut rare_count = 0;
        for m in guard.world.monsters.values() {
            let s = spawn_of_slot[m.spawn_slot.expect("刷出的怪必须归属某个刷怪点")];
            assert!((m.x - s.x).abs() <= s.spread && (m.y - s.y).abs() <= s.spread,
                "落点超出 RESPAWN({},{}) spread={}：({},{})", s.x, s.y, s.spread, m.x, m.y);
            assert!(grid.is_walkable(m.x, m.y), "怪物必须落在可走格");
            assert!(m.wake_at > started, "新刷出的怪应有 2 秒出生保护");
            assert_eq!(m.hp, m.max_hp);
            // 稀有度：属性按 MonsterRarity 倍率缩放，实体包携带稀有度与对应名字颜色。
            let info = guard.entities.monsters.get(&m.info_id).unwrap();
            let (hp, min_ac, max_ac, min_dc, max_dc, exp) =
                guard.monster_rarity.scaled_monster(info, m.rarity);
            assert_eq!((m.max_hp, m.min_ac, m.max_ac, m.min_dc, m.max_dc, m.exp),
                (hp, min_ac, max_ac, min_dc, max_dc, exp),
                "怪物 {} 稀有度 {} 属性应按倍率缩放", m.name, m.rarity);
            if m.rarity != 0 {
                rare_count += 1;
                if !is_guard_ai(m.ai) {
                    let ServerMessage::ObjectMonster(packet) = monster_packet(m) else { panic!() };
                    assert_eq!(packet.rarity, m.rarity);
                    assert_eq!(packet.name_colour, guard.monster_rarity.name_colour(m.rarity));
                }
            }
        }
        assert!(rare_count > 0, "上千只怪按默认概率应掷出若干稀有怪");
    }

    /// 补刷：死亡立即移除并归还名额，未到点不刷；到点以新 object_id 补满并广播 ObjectMonster。
    #[test]
    fn respawn_wave_refills_dead_monsters_with_new_object_id() {
        let (mut guard, maps) = test_state();
        let map = maps.iter().find(|m| m.file == "0110").unwrap().clone();
        let grid = load_map_grid(&guard.maps_dir, "0110").unwrap();
        ensure_world(&mut guard, &map, &grid);
        assert_eq!(guard.world.respawns.len(), 2);
        assert_eq!(guard.world.monsters.len(), 2);

        let slot = 0usize;
        assert_eq!(guard.world.respawns[slot].alive, 1);
        let victim = guard.world.monsters.values()
            .find(|m| m.spawn_slot == Some(slot)).unwrap().object_id;
        remove_monster(&mut guard, victim);
        assert!(guard.world.monsters.get(&victim).is_none(), "死亡怪应立即下榜");
        assert_eq!(guard.world.respawns[slot].alive, 0, "名额应归还");
        assert_eq!(guard.world.monsters.len(), 1);

        let now = Instant::now();
        let mut broadcast = Vec::new();
        let mut logs = Vec::new();
        process_respawns(&mut guard, &grid, now, &[], &mut broadcast, &mut logs);
        assert_eq!(guard.world.monsters.len(), 1, "未到补刷时间不应生成");
        assert!(broadcast.is_empty());

        let spawn = guard.world.respawns[slot].spawn.clone();
        guard.world.respawns[slot].next_at = Some(now - Duration::from_millis(1));
        let mut broadcast = Vec::new();
        process_respawns(&mut guard, &grid, now, &[], &mut broadcast, &mut logs);
        assert_eq!(guard.world.monsters.len(), 2, "到点应补满");
        assert_eq!(guard.world.respawns[slot].alive, 1);
        let spawned: Vec<&Monster> = guard.world.monsters.values()
            .filter(|m| m.spawn_slot == Some(slot)).collect();
        assert_eq!(spawned.len(), 1);
        assert_ne!(spawned[0].object_id, victim, "补刷应使用新的 object_id");
        assert_eq!(spawned[0].hp, spawned[0].max_hp);
        assert!((spawned[0].x - spawn.x).abs() <= spawn.spread);
        assert!((spawned[0].y - spawn.y).abs() <= spawn.spread);
        assert!(matches!(broadcast.as_slice(), [ServerMessage::ObjectMonster(_)]),
            "补刷的怪应广播 ObjectMonster 让同图玩家看到");
        let wait = guard.world.respawns[slot].next_at.unwrap().duration_since(now);
        assert_eq!(wait, Duration::from_secs(60), "Delay=0 按原版 max(1) 分钟补刷");
        assert_eq!(guard.world.respawns[slot].error_count, 0);
    }

    #[test]
    fn respawn_delay_is_minutes_with_random_jitter() {
        let mut rng = 0x1234_5678u64;
        let fixed = SpawnInfo { interval: 5, ..Default::default() };
        assert_eq!(roll_respawn_delay(&fixed, &mut rng), Duration::from_secs(300));
        let zero = SpawnInfo { interval: 0, ..Default::default() };
        assert_eq!(roll_respawn_delay(&zero, &mut rng), Duration::from_secs(60),
            "Delay=0 按 max(1) 分钟");
        let jitter = SpawnInfo { interval: 10, random_delay: 3, ..Default::default() };
        for _ in 0..200 {
            let secs = roll_respawn_delay(&jitter, &mut rng).as_secs();
            assert!((7 * 60..13 * 60).contains(&secs), "应在 [7,13) 分钟内，实际 {secs}s");
        }
        let edge = SpawnInfo { interval: 2, random_delay: 5, ..Default::default() };
        assert_eq!(roll_respawn_delay(&edge, &mut rng), Duration::from_secs(60),
            "RandomDelay 波动后不足 1 分钟按 1 分钟");
    }

    #[test]
    fn spawn_multiplier_scales_respawn_counts() {
        let (mut guard, maps) = test_state();
        let map = maps.iter().find(|m| m.file == "0110").unwrap().clone();
        let grid = load_map_grid(&guard.maps_dir, "0110").unwrap();
        guard.spawn_multiplier = 2;
        ensure_world(&mut guard, &map, &grid);
        assert_eq!(guard.world.respawns.len(), 2);
        let base_total: i32 = guard.world.respawns.iter().map(|p| p.spawn.count).sum();
        assert_eq!(guard.world.monsters.len() as i32, base_total * 2,
            "SpawnMultiplier=2 时每个刷怪点按 Count×2 生成");
        for point in &guard.world.respawns {
            assert_eq!(point.alive, point.spawn.count * 2);
        }
    }

    #[test]
    fn save_time_restores_respawn_progress_across_restarts() {
        let (mut guard, maps) = test_state();
        let mut map = maps.iter().find(|m| m.file == "0110").unwrap().clone();
        map.spawns.truncate(1);
        map.spawns[0].count = 2;
        map.spawns[0].respawn_ticks = 3;
        map.spawns[0].save_respawn_time = true;
        let grid = load_map_grid(&guard.maps_dir, "0110").unwrap();
        let key = ("0110".to_string(), map.spawns[0].index);

        let dir = std::env::temp_dir().join(format!("rustcrystal_savetime_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("RespawnSaves.txt");
        let _ = std::fs::remove_file(&path);

        guard.respawn_saves_path = path.clone();
        guard.respawn_saves.clear();
        guard.respawn_tick.current_tick_counter = 10;
        ensure_world(&mut guard, &map, &grid);
        assert_eq!(guard.world.monsters.len(), 2, "首刷按 Count 生成");
        assert_eq!(guard.world.respawns[0].next_tick, 13, "TICKS(3) 排到当前波次 +3");

        // 杀掉一只（未满员），并把波次目标推进到 17 后存盘。
        let victim = guard.world.monsters.keys().copied().next().unwrap();
        remove_monster(&mut guard, victim);
        guard.world.respawns[0].next_tick = 17;
        guard.save_respawn_saves();
        let saved = crate::state::load_respawn_saves(&path);
        assert_eq!(saved.get(&key), Some(&crate::state::RespawnSaveEntry {
            next_tick: 17, spawned: false,
        }));

        // 重启：恢复 next_tick；存档未满员时不立即刷，等波次计数器到点再补满。
        let (mut guard2, _) = test_state();
        guard2.respawn_saves_path = path.clone();
        guard2.respawn_saves = crate::state::load_respawn_saves(&path);
        guard2.respawn_tick.current_tick_counter = 16;
        ensure_world(&mut guard2, &map, &grid);
        assert_eq!(guard2.world.respawns[0].next_tick, 17, "恢复保存的波次目标");
        assert_eq!(guard2.world.monsters.len(), 0, "未满员存档重启后不立即刷怪");
        let mut broadcast = Vec::new();
        let mut logs = Vec::new();
        process_respawns(&mut guard2, &grid, Instant::now(), &[], &mut broadcast, &mut logs);
        assert_eq!(guard2.world.monsters.len(), 0, "波次未到不补刷");
        guard2.respawn_tick.current_tick_counter = 17;
        process_respawns(&mut guard2, &grid, Instant::now(), &[], &mut broadcast, &mut logs);
        assert_eq!(guard2.world.monsters.len(), 2, "波次到点补满");
        assert_eq!(guard2.world.respawns[0].next_tick, 20);

        // 满员存档：重启后立即恢复满员并沿用保存的 next_tick。
        guard2.save_respawn_saves();
        let saved = crate::state::load_respawn_saves(&path);
        assert!(saved.get(&key).unwrap().spawned, "满员存盘应记为 Spawned");
        let (mut guard3, _) = test_state();
        guard3.respawn_saves_path = path.clone();
        guard3.respawn_saves = crate::state::load_respawn_saves(&path);
        guard3.respawn_tick.current_tick_counter = 19;
        ensure_world(&mut guard3, &map, &grid);
        assert_eq!(guard3.world.monsters.len(), 2, "满员存档重启后立即补满");
        assert_eq!(guard3.world.respawns[0].next_tick, 20, "保留保存的 next_tick");
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn non_savetime_spawn_points_ignore_saved_progress() {
        let (mut guard, maps) = test_state();
        let map = maps.iter().find(|m| m.file == "0110").unwrap().clone();
        let grid = load_map_grid(&guard.maps_dir, "0110").unwrap();
        let dir = std::env::temp_dir().join(format!("rustcrystal_savetime_ignore_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("RespawnSaves.txt");
        let key = ("0110".to_string(), map.spawns[0].index);
        guard.respawn_saves_path = path.clone();
        guard.respawn_saves.insert(key.clone(), crate::state::RespawnSaveEntry {
            next_tick: 999, spawned: false,
        });
        ensure_world(&mut guard, &map, &grid);
        assert_eq!(guard.world.monsters.len(), 2, "未配置 SAVETIME 的点不应受存档影响");
        assert_ne!(guard.world.respawns[0].next_tick, 999);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn active_maps_only_contains_maps_with_players() {
        let (guard, _) = test_state();
        assert!(guard.active_maps().is_empty(), "没有玩家在线时不应处理任何地图");
    }

    /// 路线加载：比奇省 24 个带 ROUTE 的刷怪点（卫士/弓箭护卫/巡逻怪）都从
    /// `Envir/Routes/<路线>.txt` 读到了路线点；带路线的守卫可移动，无路线的仍固定。
    #[test]
    fn patrol_routes_are_loaded_onto_spawned_monsters() {
        let (mut guard, maps) = test_state();
        let map = maps.iter().find(|m| m.file == "0").unwrap().clone();
        let grid = load_map_grid(&guard.maps_dir, "0").unwrap();
        ensure_world(&mut guard, &map, &grid);

        let expected: Vec<&SpawnInfo> = map.spawns.iter().filter(|s| !s.route.is_empty()).collect();
        assert_eq!(expected.len(), 12, "比奇省应解析出 12 个带 ROUTE 的刷怪点");
        for spawn in &expected {
            let loaded = load_route(&guard.routes_dir, &spawn.route);
            assert!(loaded.len() >= 2, "路线 {} 应至少 2 个点", spawn.route);
        }
        let routed: Vec<&Monster> = guard.world.monsters.values()
            .filter(|m| !m.route.is_empty()).collect();
        assert_eq!(routed.len(), expected.len(), "每个 ROUTE 刷怪点刷出的怪都应带路线");
        for m in routed {
            assert_eq!(m.route_point, 0);
            assert!(!m.route_waiting);
            assert!(m.move_speed_ms > 0, "带路线的怪必须能移动");
            assert_eq!(m.route, load_route(&guard.routes_dir, &m.spawn.route));
        }
        let north_east = guard.world.monsters.values()
            .find(|m| m.spawn.route == "BichonWall/Guard-NorthEast")
            .expect("应刷出东北角巡逻卫士");
        assert_eq!(north_east.route[0], RoutePoint { x: 353, y: 238, delay_ms: 0 });
        assert_eq!(north_east.route.len(), 4);
    }

    /// 路线行走（C# `ProcessRoute`）：到达路线点且有 Delay 时原地等待 `1000 + Delay` 毫秒，
    /// 等待结束后推进到下一个点并走一格；走到无 Delay 的点后立即切回下一点。
    #[test]
    fn route_walker_moves_between_points_and_honors_point_delay() {
        let (mut guard, maps) = test_state();
        let map = maps.iter().find(|m| m.file == "0").unwrap().clone();
        let grid = load_map_grid(&guard.maps_dir, "0").unwrap();
        ensure_world(&mut guard, &map, &grid);

        // 在出生点附近找一对相邻可走且未被占用的格子作为测试路线。
        let occupied: HashSet<(i32, i32)> = guard.world.monsters.values()
            .map(|m| (m.x, m.y)).collect();
        let mut pair = None;
        'scan: for y in 590..640 {
            for x in 270..310 {
                if grid.is_walkable(x, y) && grid.is_walkable(x + 1, y)
                    && !occupied.contains(&(x, y)) && !occupied.contains(&(x + 1, y))
                {
                    pair = Some(((x, y), (x + 1, y)));
                    break 'scan;
                }
            }
        }
        let (a, b) = pair.expect("出生点附近应存在相邻可走空格");
        let id = guard.world.monsters.values()
            .find(|m| !m.route.is_empty()).unwrap().object_id;
        {
            let m = guard.world.monsters.get_mut(&id).unwrap();
            m.x = a.0;
            m.y = a.1;
            m.direction = 0;
            m.route = vec![
                RoutePoint { x: a.0, y: a.1, delay_ms: 3000 },
                RoutePoint { x: b.0, y: b.1, delay_ms: 0 },
            ];
            m.route_point = 0;
            m.route_waiting = false;
            m.roam_at = None;
            m.last_move = None;
        }
        let t0 = Instant::now();
        // 站在带 3 秒停留的路线点上：进入等待，不移动，下次尝试时刻为 1000+3000ms 之后。
        let moved = process_route(&mut guard, &grid, id, &[], t0, true, 0);
        assert!(moved.is_none(), "停留等待期间不应移动");
        let m = guard.world.monsters.get(&id).unwrap();
        assert_eq!((m.x, m.y), a);
        assert!(m.route_waiting, "应标记为正在路线点停留");
        let wait = m.roam_at.unwrap().duration_since(t0);
        assert_eq!(wait, Duration::from_millis(1000 + 3000),
            "等待时长应为 RoamDelay(1000ms) + 路线点 Delay");

        // 等待结束后：推进到下一个点并走一格。
        let t1 = t0 + Duration::from_millis(4000);
        let moved = process_route(&mut guard, &grid, id, &[], t1, true, 0);
        assert_eq!(moved, Some((b.0, b.1, 2)), "应向右走到下一个路线点");
        let m = guard.world.monsters.get(&id).unwrap();
        assert_eq!((m.x, m.y), b);
        assert_eq!(m.route_point, 1);
        assert!(!m.route_waiting);
        assert_eq!(m.last_move, Some(t1));

        // 到达 b（Delay=0）：立刻折返 a。
        let t2 = t1 + Duration::from_millis(500);
        let moved = process_route(&mut guard, &grid, id, &[], t2, true, 0);
        assert_eq!(moved, Some((a.0, a.1, 6)), "应向左走回第一个路线点");
        let m = guard.world.monsters.get(&id).unwrap();
        assert_eq!((m.x, m.y), a);
        assert_eq!(m.route_point, 0, "到达末尾后路线点下标应回绕");
        // 折返到 a 后再次进入 3 秒停留等待。
        let t3 = t2 + Duration::from_millis(500);
        assert!(process_route(&mut guard, &grid, id, &[], t3, true, 0).is_none());
        let m = guard.world.monsters.get(&id).unwrap();
        assert_eq!((m.x, m.y), a);
        assert!(m.route_waiting);
        assert_eq!(m.roam_at, Some(t3 + ROUTE_WAIT_BUFFER + Duration::from_millis(3000)));
        // 等待结束后目标为 b，但移动速度节流未到（move_ready=false）时不移动，仅推后寻路时间。
        let t4 = t3 + Duration::from_millis(4000);
        assert!(process_route(&mut guard, &grid, id, &[], t4, false, 0).is_none());
        let m = guard.world.monsters.get(&id).unwrap();
        assert_eq!((m.x, m.y), a);
        assert!(!m.route_waiting, "等待结束后应推进到下一个路线点");
        assert_eq!(m.route_point, 1);
        assert_eq!(m.roam_at, Some(t4 + ROUTE_STEP_INTERVAL));
    }

    #[test]
    fn dir8_from_point_matches_csharp_direction_from_point() {
        assert_eq!(dir8_from_point(0, 0, 0, -1), 0);
        assert_eq!(dir8_from_point(0, 0, 1, -1), 1);
        assert_eq!(dir8_from_point(0, 0, 1, 0), 2);
        assert_eq!(dir8_from_point(0, 0, 1, 1), 3);
        assert_eq!(dir8_from_point(0, 0, 0, 1), 4);
        assert_eq!(dir8_from_point(0, 0, -1, 1), 5);
        assert_eq!(dir8_from_point(0, 0, -1, 0), 6);
        assert_eq!(dir8_from_point(0, 0, -1, -1), 7);
        assert_eq!(dir8_from_point(0, 0, 2, -1), 1, "横向占优仍取对角方向");
    }

    /// 世界 tick 里带路线的怪会实际走一步（醒来后、无目标时优先走路线而不是随机闲逛）。
    #[test]
    fn world_tick_moves_patrol_route_monsters() {
        let (mut guard, maps) = test_state();
        let map = maps.iter().find(|m| m.file == "0").unwrap().clone();
        let grid = load_map_grid(&guard.maps_dir, "0").unwrap();
        ensure_world(&mut guard, &map, &grid);
        let (id, start) = {
            let m = guard.world.monsters.values()
                .find(|m| !m.route.is_empty()).unwrap();
            (m.object_id, (m.x, m.y))
        };
        guard.current_map = "0".into();
        guard.grid = Some(Arc::new(grid));
        {
            let m = guard.world.monsters.get_mut(&id).unwrap();
            m.wake_at = Instant::now() - Duration::from_secs(1);
            m.last_move = None;
            m.roam_at = None;
        }
        let state = Arc::new(std::sync::Mutex::new(guard));
        let _ = tick_active(&state);
        let guard = state.lock().unwrap();
        let m = guard.world.monsters.get(&id).unwrap();
        assert_ne!((m.x, m.y), start, "带路线的怪应在世界 tick 中沿路线移动一步");
        assert!(m.route_point > 0 || m.roam_at.is_some());
    }

    /// 波次计时器（C# `RespawnTimer` + `SpawnTick.txt`）：配置文件解析与玩家数倍率。
    #[test]
    fn respawn_timer_parses_spawn_tick_config_and_ticks_by_player_count() {
        let timer = RespawnTimer::from_text(
            "// 注释\nBASERATE=10\nOPTION 0 1.0\nOPTION 3 0.5\n坏行\nOPTION -1 2\nOPTION 2 0\n");
        assert_eq!(timer.base_spawn_rate, 10);
        assert_eq!(timer.options.len(), 2, "非法 OPTION 行应被跳过");
        assert_eq!(timer.options[1].user_count, 3);
        assert_eq!(timer.options[1].delay_loss, 0.5);

        let mut timer = timer;
        let t0 = Instant::now();
        timer.process(t0, 0);
        assert_eq!(timer.current_tick_counter, 1, "首次处理即建立一个波次基准");
        assert_eq!(timer.current_delay, Duration::from_secs(10 * 60));
        timer.process(t0 + Duration::from_secs(9 * 60), 0);
        assert_eq!(timer.current_tick_counter, 1, "未到间隔不推进波次");
        timer.process(t0 + Duration::from_secs(10 * 60), 0);
        assert_eq!(timer.current_tick_counter, 2);

        // 在线 3 人触发 OPTION 3 0.5：间隔减半为 5 分钟。
        timer.process(t0 + Duration::from_secs(10 * 60), 3);
        assert_eq!(timer.current_delay, Duration::from_secs(5 * 60));
        timer.process(t0 + Duration::from_secs(10 * 60 + 4 * 60), 3);
        assert_eq!(timer.current_tick_counter, 2);
        timer.process(t0 + Duration::from_secs(10 * 60 + 5 * 60), 3);
        assert_eq!(timer.current_tick_counter, 3);

        // 默认值与容错：无文件/BASERATE=0（按 1 处理）/只有 BASERATE 时保留默认选项。
        let defaults = RespawnTimer::default();
        assert_eq!(defaults.base_spawn_rate, 20);
        assert_eq!(defaults.current_delay, Duration::from_secs(20 * 60));
        assert_eq!(RespawnTimer::from_text("BASERATE=0").base_spawn_rate, 1);
        let only_base = RespawnTimer::from_text("BASERATE=15");
        assert_eq!(only_base.base_spawn_rate, 15);
        assert_eq!(only_base.options.len(), 1, "只有 BASERATE 时保留默认 OPTION");
        assert_eq!(RespawnTimer::from_text("").base_spawn_rate, 20);
    }

    /// TICKS(n) 刷怪点按全局波次计数器补刷：未到波次不刷、到波次补满并推进 n 个波次；
    /// 普通点（TICKS=0）仍按自己的分钟计时器，不受波次影响。
    #[test]
    fn ticks_spawn_points_refill_on_global_wave_counter() {
        let (mut guard, maps) = test_state();
        let mut map = maps.iter().find(|m| m.file == "0110").unwrap().clone();
        assert_eq!(map.spawns.len(), 2);
        map.spawns[0].respawn_ticks = 2;
        let grid = load_map_grid(&guard.maps_dir, "0110").unwrap();
        ensure_world(&mut guard, &map, &grid);
        assert_eq!(guard.world.respawns.len(), 2);
        assert_eq!(guard.world.monsters.len(), 2);
        let slot = 0usize;
        let base_counter = guard.respawn_tick.current_tick_counter;
        assert_eq!(guard.world.respawns[slot].next_tick, base_counter + 2,
            "TICKS(2) 点首次补满后应排到 2 个波次之后");
        assert_eq!(guard.world.respawns[1].next_tick, 0, "普通点不使用波次计数器");

        let victim = guard.world.monsters.values()
            .find(|m| m.spawn_slot == Some(slot)).unwrap().object_id;
        remove_monster(&mut guard, victim);
        assert_eq!(guard.world.respawns[slot].alive, 0);

        let now = Instant::now();
        let mut broadcast = Vec::new();
        let mut logs = Vec::new();
        guard.respawn_tick.current_tick_counter = base_counter + 1;
        process_respawns(&mut guard, &grid, now, &[], &mut broadcast, &mut logs);
        assert_eq!(guard.world.respawns[slot].alive, 0, "未到波次不应补刷");
        assert!(broadcast.is_empty());

        guard.respawn_tick.current_tick_counter = base_counter + 2;
        process_respawns(&mut guard, &grid, now, &[], &mut broadcast, &mut logs);
        assert_eq!(guard.world.respawns[slot].alive, 1, "到波次应补满");
        assert_eq!(guard.world.monsters.len(), 2);
        assert!(matches!(broadcast.as_slice(), [ServerMessage::ObjectMonster(_)]));
        assert_eq!(guard.world.respawns[slot].next_tick, base_counter + 4,
            "补满后下次目标为 当前波次 + TICKS(2)");
        // 同一波次内再次处理不会重复补刷。
        let mut broadcast = Vec::new();
        process_respawns(&mut guard, &grid, now, &[], &mut broadcast, &mut logs);
        assert!(broadcast.is_empty());
    }

    /// 无人在线（无活动地图）时世界 tick 仍要推进全局波次计数（对应 C# Envir 主循环）。
    #[test]
    fn world_tick_advances_respawn_timer_without_active_maps() {
        let (mut guard, _) = test_state();
        guard.respawn_tick.last_tick = Some(Instant::now() - Duration::from_secs(25 * 60));
        let before = guard.respawn_tick.current_tick_counter;
        let state = Arc::new(std::sync::Mutex::new(guard));
        let _ = tick(&state);
        let guard = state.lock().unwrap();
        assert!(guard.active_maps().is_empty());
        assert_eq!(guard.respawn_tick.current_tick_counter, before + 1,
            "超过基准间隔后应推进一次波次");
    }

    #[test]
    fn broadcast_scopes_entity_events_to_visible_or_nearby_and_keeps_chat_global() {
        use crate::state::{Account, Character, Session, SessionOutbox};
        use std::sync::mpsc;

        let accounts = PathBuf::from(format!(
            "target/rustcrystal-broadcast-scope-{}.txt", std::process::id()
        ));
        let _ = std::fs::remove_file(&accounts);
        let mut guard = RuntimeState::new(Path::new("target"), accounts, false);
        guard.current_map = "0".into();
        let mut receivers = Vec::new();
        for (sid, name, x, y, object_id) in [
            (1u64, "near", 100, 100, 1001u32),
            (2, "subject", 110, 100, 1002),
            (3, "far", 300, 300, 1003),
        ] {
            let character = Character {
                index: sid as i32,
                name: name.into(),
                map: "0".into(),
                x, y,
                ..Default::default()
            };
            guard.accounts.insert(name.into(), Account {
                password_hash: 0,
                characters: vec![character],
                ..Default::default()
            });
            let (tx, rx) = mpsc::sync_channel(64);
            guard.sessions.insert(sid, Session {
                id: sid, ip: "127.0.0.1".into(), nonce: String::new(), stage: Stage::Game,
                account: Some(name.into()), char_index: Some(sid as i32), object_id,
                npc_object_id: None, npc_page: String::new(), npc_input_str: None, allow_group: true,
                group_invite: None, marriage_invite: None, divorce_invite: None,
                mentor_invite: None, world_map_setup_sent: false, next_teleport_at: None,
                next_attack_at: None, visible: HashSet::new(), world_ready: true,
                allow_trade: true, trade_invite: None, trade_partner: None,
                trade_items: vec![None; 10], trade_gold: 0, trade_locked: false,
                next_trade_at: None, unlock_curse: false, is_gm: false, gm_login: false,
            pot_health_amount: 0, pot_mana_amount: 0, pot_time_ms: 0, tx: SessionOutbox::for_test(tx),
            });
            receivers.push(rx);
        }

        // 主体是 110,100 的玩家(对象 1002)：附近玩家与主体自己收到；300,300 的远处玩家收不到。
        broadcast_events(&mut guard, vec![ServerMessage::ObjectWalk {
            object_id: 1002, x: 111, y: 100, direction: 2,
        }], None);
        let near_count = receivers[0].try_iter().count();
        let subject_count = receivers[1].try_iter().count();
        let far_count = receivers[2].try_iter().count();
        assert!(near_count > 0, "主体视野内的附近玩家应收到移动事件");
        assert!(subject_count > 0, "主体自己应收到自己的移动事件");
        assert_eq!(far_count, 0, "远处玩家不应收到同图无关主体的移动事件");

        // 已移除、查不到坐标的主体仍按可见集合路由。
        guard.sessions.get_mut(&1).unwrap().visible.insert(999);
        broadcast_events(&mut guard, vec![ServerMessage::ObjectDied {
            object_id: 999, x: 105, y: 100, direction: 0, kind: 0,
        }], None);
        assert!(receivers[0].try_iter().count() > 0, "可见集合命中的主体移除事件应送达");
        assert_eq!(receivers[1].try_iter().count(), 0, "未见过主体 999 的会话不应收到其死亡事件");
        assert_eq!(receivers[2].try_iter().count(), 0, "远处玩家不应收到主体 999 的事件");

        // 没有主体的聊天仍按同图广播给包括远处玩家在内的所有会话。
        broadcast_events(&mut guard, vec![ServerMessage::Chat {
            message: "同图消息".into(), chat_type: 0,
        }], None);
        for (index, rx) in receivers.iter().enumerate() {
            assert!(rx.try_iter().count() > 0, "同图 Chat 应送达会话 {index}");
        }
    }

    #[test]
    fn spatial_visibility_sync_matches_full_scan_for_all_players() {
        use crate::state::{Account, Character, Session, SessionOutbox};
        use std::sync::mpsc;

        let (mut guard, maps) = test_state();
        let map = maps.iter().find(|m| m.file == "0").unwrap().clone();
        let grid = load_map_grid(&guard.maps_dir, "0").unwrap();
        ensure_world(&mut guard, &map, &grid);
        guard.current_map = "0".into();
        let start = map.start.unwrap();
        let sids = [101u64, 102, 103];
        let mut receivers = Vec::new();
        for (slot, &sid) in sids.iter().enumerate() {
            let name = format!("spatial_{slot}");
            let offset = [(0, 0), (10, 0), (300, 300)][slot];
            let character = Character {
                index: slot as i32 + 1,
                name: name.clone(),
                map: "0".into(),
                x: start.0 + offset.0,
                y: start.1 + offset.1,
                ..Default::default()
            };
            guard.accounts.insert(name.clone(), Account {
                password_hash: 0,
                characters: vec![character],
                ..Default::default()
            });
            let (tx, rx) = mpsc::sync_channel(8192);
            guard.sessions.insert(sid, Session {
                id: sid, ip: "127.0.0.1".into(), nonce: String::new(), stage: Stage::Game,
                account: Some(name), char_index: Some(slot as i32 + 1),
                object_id: 2000 + slot as u32, npc_object_id: None, npc_page: String::new(), npc_input_str: None,
                allow_group: true, group_invite: None, marriage_invite: None,
                divorce_invite: None, mentor_invite: None, world_map_setup_sent: false,
                next_teleport_at: None, next_attack_at: None, visible: HashSet::new(),
                world_ready: true, allow_trade: true, trade_invite: None, trade_partner: None,
                trade_items: vec![None; 10], trade_gold: 0, trade_locked: false,
                next_trade_at: None, unlock_curse: false, is_gm: false, gm_login: false,
            pot_health_amount: 0, pot_mana_amount: 0, pot_time_ms: 0, tx: SessionOutbox::for_test(tx),
            });
            receivers.push(rx);
        }

        // 基准：逐个玩家全图扫描。
        for &sid in &sids {
            sync_player_visibility(&mut guard, sid);
        }
        let expected: Vec<HashSet<u32>> = sids.iter()
            .map(|sid| guard.sessions.get(sid).unwrap().visible.clone())
            .collect();
        // 清空可见集合与待读包，改用一次建桶的空间索引同步。
        for &sid in &sids {
            guard.sessions.get_mut(&sid).unwrap().visible.clear();
        }
        for rx in &receivers {
            let _ = rx.try_iter().count();
        }
        sync_map_player_visibility(&mut guard, &sids);

        for (slot, &sid) in sids.iter().enumerate() {
            assert_eq!(
                guard.sessions.get(&sid).unwrap().visible, expected[slot],
                "玩家 {slot} 的空间桶视野结果应与全量扫描完全一致"
            );
        }
    }

    #[test]
    fn monster_occupancy_index_tracks_rebuild_move_add_and_remove() {
        let (mut guard, maps) = test_state();
        let map = maps.iter().find(|m| m.file == "0").unwrap().clone();
        let grid = load_map_grid(&guard.maps_dir, "0").unwrap();
        ensure_world(&mut guard, &map, &grid);
        let total = guard.world.monsters.len() as u32;
        assert!(total > 0, "真实 0.map 应刷出怪物");

        // 首次查询会按实际怪物表重建索引（覆盖测试/脚本直接改 monsters 的情况）。
        let (id, (mx, my)) = guard.world.monsters.iter()
            .next().map(|(id, m)| (*id, (m.x, m.y))).unwrap();
        assert!(guard.monster_cell_taken(mx, my));
        assert!(guard.world.occupancy_valid);
        assert_eq!(guard.world.occupied_cells.values().sum::<u32>(), total);

        // 选一个当前没有怪物的空格作为移动目标；移动后旧格计数-1、新格+1。
        let mut target = (-10_000i32, -10_000i32);
        while guard.world.occupancy_contains(target.0, target.1) {
            target.0 += 1;
        }
        if let Some(m) = guard.world.monsters.get_mut(&id) {
            m.x = target.0;
            m.y = target.1;
        }
        guard.world.occupancy_move((mx, my), target);
        assert!(guard.world.occupancy_contains(target.0, target.1));
        assert_eq!(guard.world.occupied_cells.values().sum::<u32>(), total);
        assert_eq!(guard.world.occupancy_contains(mx, my),
            guard.world.monsters.values().any(|m| m.x == mx && m.y == my));

        // remove_monster 统一入口会同步注销占位计数。
        remove_monster(&mut guard, id);
        assert!(!guard.world.occupancy_contains(target.0, target.1),
            "唯一占据该格的怪物移除后格子应释放");
        assert_eq!(guard.world.occupied_cells.values().sum::<u32>(), total - 1);

        // 同格多只怪：计数允许重复 +1/-1，直到归零才释放。
        let cell = (12_345, 67_890);
        guard.world.occupancy_add(cell.0, cell.1);
        guard.world.occupancy_add(cell.0, cell.1);
        assert_eq!(guard.world.occupied_cells.get(&cell), Some(&2));
        guard.world.occupancy_remove(cell.0, cell.1);
        assert_eq!(guard.world.occupied_cells.get(&cell), Some(&1));
        guard.world.occupancy_remove(cell.0, cell.1);
        assert!(!guard.world.occupancy_contains(cell.0, cell.1));
    }

    /// Rust 精简版 `ObjectPlayer` 包不带 C# 的 `NameColour` 字段：视野同步/移动进入视野时
    /// 必须给观察者补发 `ObjectColourChanged`，红名玩家的初始颜色才能正确显示。
    #[test]
    fn visibility_sync_supplies_name_colour_for_other_players() {
        use crate::state::{Account, Character, Session, SessionOutbox};
        use rustcrystal_common::protocol::{decode_server, ServerMessage};
        use std::sync::mpsc;

        fn decode_all(rx: &mpsc::Receiver<Vec<u8>>) -> Vec<ServerMessage> {
            let mut out = Vec::new();
            for mut data in rx.try_iter() {
                if let Ok(frames) = rustcrystal_common::protocol::take_frames(&mut data) {
                    for (id, body) in frames {
                        if let Ok(Some(message)) = decode_server(id, &body) {
                            out.push(message);
                        }
                    }
                }
            }
            out
        }

        let (mut guard, maps) = test_state();
        let map = maps.iter().find(|m| m.file == "0").unwrap().clone();
        let grid = load_map_grid(&guard.maps_dir, "0").unwrap();
        ensure_world(&mut guard, &map, &grid);
        guard.current_map = "0".into();
        let start = map.start.unwrap();
        let sids = [201u64, 202];
        let mut receivers = Vec::new();
        for (slot, &sid) in sids.iter().enumerate() {
            let name = format!("colour_{slot}");
            let character = Character {
                index: slot as i32 + 1,
                name: name.clone(),
                map: "0".into(),
                x: start.0 + slot as i32 * 3,
                y: start.1,
                // 第二个玩家是红名（PK >= 200），第一个是普通白名。
                pk_points: if slot == 1 { 200 } else { 0 },
                ..Default::default()
            };
            guard.accounts.insert(name.clone(), Account {
                password_hash: 0,
                characters: vec![character],
                ..Default::default()
            });
            let (tx, rx) = mpsc::sync_channel(16384);
            guard.sessions.insert(sid, Session {
                id: sid, ip: "127.0.0.1".into(), nonce: String::new(), stage: Stage::Game,
                account: Some(name), char_index: Some(slot as i32 + 1),
                object_id: 3000 + slot as u32, npc_object_id: None,
                npc_page: String::new(), npc_input_str: None, allow_group: true,
                group_invite: None, marriage_invite: None, divorce_invite: None,
                mentor_invite: None, world_map_setup_sent: false, next_teleport_at: None,
                next_attack_at: None, visible: HashSet::new(), world_ready: true,
                allow_trade: true, trade_invite: None, trade_partner: None,
                trade_items: vec![None; 10], trade_gold: 0, trade_locked: false,
                next_trade_at: None, unlock_curse: false, is_gm: false, gm_login: false,
            pot_health_amount: 0, pot_mana_amount: 0, pot_time_ms: 0,
                tx: SessionOutbox::for_test(tx),
            });
            receivers.push(rx);
        }

        // 1) 进图全量视野同步：观察者(201)应收到红名玩家(202, object_id=3001)的实体包与颜色包。
        sync_player_visibility(&mut guard, 201);
        let viewer_packets = decode_all(&receivers[0]);
        assert!(viewer_packets.iter().any(|m| matches!(m,
            ServerMessage::ObjectPlayer(p) if p.object_id == 3001)), "应下发红名玩家实体包");
        assert!(viewer_packets.iter().any(|m| matches!(m,
            ServerMessage::ObjectColourChanged { object_id: 3001, name_colour }
                if *name_colour == crate::pk::name_colour::RED)),
            "应补发红名玩家的 ObjectColourChanged(RED)");
        assert!(guard.sessions.get(&201).unwrap().visible.contains(&3001));

        // 2) 增量：观察者清空可见集合后，红名玩家移动进入视野，两个包也要一起补发。
        guard.sessions.get_mut(&201).unwrap().visible.remove(&3001);
        let _ = decode_all(&receivers[0]);
        sync_mover_visibility(&mut guard, 202);
        let mover_packets = decode_all(&receivers[0]);
        assert!(mover_packets.iter().any(|m| matches!(m,
            ServerMessage::ObjectPlayer(p) if p.object_id == 3001)));
        assert!(mover_packets.iter().any(|m| matches!(m,
            ServerMessage::ObjectColourChanged { object_id: 3001, name_colour }
                if *name_colour == crate::pk::name_colour::RED)),
            "移动进入视野也应补发 ObjectColourChanged(RED)");
    }
