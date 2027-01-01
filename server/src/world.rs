//! 地图世界：按 MapInfo 的 RESPAWN 刷怪、NPC 摆放、怪物 AI 与战斗结算。
//! 所有写入都在持有 RuntimeState 锁时完成，发包在放锁后统一发出。

use crate::lock_ext::LockExt;
use crate::net::{push_log, SharedLog, SharedState};
use crate::rarity::{MonsterRarity, RARITY_NORMAL};
use crate::state::{GameWorld, GroundItem, Monster, Npc, RespawnPoint, RuntimeState, Stage};
use rustcrystal_common::data::{
    is_guard_ai, is_invulnerable_guard_ai, load_route, GameEntities, MapGrid, MapInfoEntry,
    MonsterInfo, RoutePoint, SpawnInfo,
};
use rustcrystal_common::protocol::{ObjectMonsterPacket, ObjectNpcPacket, ServerMessage};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub(crate) const WORLD_OBJECT_BASE: u32 = 100_000_000;
const MONSTER_ATTACK_COOLDOWN: Duration = Duration::from_millis(1300);
/// 新刷出的怪物出生保护（C# `MonsterObject.Spawned`：`ActionTime = Envir.Time + 2000`）。
const SPAWN_ACTION_DELAY: Duration = Duration::from_millis(2000);
/// 刷怪点生成失败后的重试冷却（C# `Map.ProcessRespawns`：`RespawnTime = now + 1 分钟`）。
const SPAWN_FAIL_RETRY: Duration = Duration::from_secs(60);
/// 连续失败达到该次数后写一条告警日志（C# `ErrorCount` 到 5 后再失败一次时记录）。
const SPAWN_ERROR_LOG_THRESHOLD: u32 = 5;
/// 巡逻路线两次寻路尝试的最小间隔（C# `MonsterObject.ProcessRoute`：`RoamTime = now + 500`）。
const ROUTE_STEP_INTERVAL: Duration = Duration::from_millis(500);
/// 路线点停留延时之外的额外缓冲（C# `MonsterObject.RoamDelay = 1000` 毫秒）。
const ROUTE_WAIT_BUFFER: Duration = Duration::from_millis(1000);
/// 弓手最大射程（C# `Globals.MaxAttackRange`）。
pub const MAX_ATTACK_RANGE: i32 = 9;
/// 玩家客户端可见范围（C# `Globals.DataRange`：以玩家为中心的 ±16 格方形）。
pub const DATA_RANGE: i32 = 16;

/// 两个坐标是否在视野同步距离内（C# `Functions.InRange`：方形判定）。
fn within_data_range(ax: i32, ay: i32, bx: i32, by: i32) -> bool {
    (ax - bx).abs() <= DATA_RANGE && (ay - by).abs() <= DATA_RANGE
}

/// 波次刷怪目标计数器：`current + RespawnTicks`，超过 `long.MaxValue` 时减去它以防溢出
/// （C# `Map.ProcessRespawns`）。
fn advance_tick(counter: u64, ticks: u16) -> u64 {
    let next = counter.wrapping_add(ticks as u64);
    if next > i64::MAX as u64 { next - i64::MAX as u64 } else { next }
}

/// 与 `RuntimeState::rand` 相同的 xorshift，便于在拆分借用时独立取随机数。
fn next_rand(rng: &mut u64) -> u32 {
    let mut x = *rng;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *rng = x;
    (x >> 16) as u32
}

/// 刷怪点补刷间隔：`max(1, Delay - RandomDelay + rand(0..2*RandomDelay))` 分钟
/// （C# `Map.ProcessRespawns`，`Settings.Minute = 60000`）。`RandomDelay == 0` 时无波动。
pub fn roll_respawn_delay(spawn: &SpawnInfo, rng: &mut u64) -> Duration {
    let delay = spawn.interval as i64;
    let jitter = spawn.random_delay as i64;
    let minutes = if jitter > 0 {
        (delay - jitter + (next_rand(rng) % (jitter * 2) as u32) as i64).max(1)
    } else {
        delay.max(1)
    };
    Duration::from_secs(minutes as u64 * 60)
}

/// 在 RESPAWN 的方形范围内均匀随机取一个可走格（对应 C# `MapRespawn.WalkableCells`
/// 里等概率随机选一格）；`occupied` 非空时尽量避开已有怪物/玩家/NPC 的格子。
fn pick_spawn_cell(
    grid: &MapGrid,
    rng: &mut u64,
    cx: i32,
    cy: i32,
    spread: i32,
    occupied: Option<&HashSet<(i32, i32)>>,
) -> Option<(i32, i32)> {
    let free = |x: i32, y: i32| {
        grid.is_walkable(x, y) && !occupied.map(|set| set.contains(&(x, y))).unwrap_or(false)
    };
    if spread <= 0 {
        return free(cx, cy).then_some((cx, cy));
    }
    let side = spread * 2 + 1;
    // 先做均匀随机采样：正常地形几次就能命中可走空格。
    for _ in 0..128 {
        let x = cx - spread + (next_rand(rng) % side as u32) as i32;
        let y = cy - spread + (next_rand(rng) % side as u32) as i32;
        if free(x, y) {
            return Some((x, y));
        }
    }
    // 稀疏地形兜底：遍历方形范围做蓄水池抽样，保证均匀且不漏掉可走格。
    let mut picked = None;
    let mut count = 0u32;
    for y in (cy - spread)..=(cy + spread) {
        for x in (cx - spread)..=(cx + spread) {
            if free(x, y) {
                count += 1;
                if next_rand(rng).is_multiple_of(count) {
                    picked = Some((x, y));
                }
            }
        }
    }
    picked
}

/// 随机落点：优先不叠格；若范围内所有可走格都被占满，则退回任意可走格
/// （C# `MapRespawn.Spawn` 不检查占格，保证刷怪不会因拥挤而失败）。
fn random_spawn_cell(
    grid: &MapGrid,
    rng: &mut u64,
    cx: i32,
    cy: i32,
    spread: i32,
    occupied: &HashSet<(i32, i32)>,
) -> Option<(i32, i32)> {
    pick_spawn_cell(grid, rng, cx, cy, spread, Some(occupied))
        .or_else(|| pick_spawn_cell(grid, rng, cx, cy, spread, None))
}

/// 进图时构建该地图的怪物/NPC；同一张地图只构建一次。
pub fn ensure_world(guard: &mut RuntimeState, map: &MapInfoEntry, grid: &MapGrid) {
    if guard.world.map_file == map.file && guard.world.built {
        return;
    }
    let now = Instant::now();
    let entities = guard.entities.clone();
    let mut world = GameWorld {
        map_file: map.file.clone(),
        built: true,
        next_object_id: guard.next_world_object_id.max(WORLD_OBJECT_BASE),
        ..Default::default()
    };

    // 与 C# `Map.Load` 一致：怪物定义缺失的 RESPAWN 点直接跳过。
    for spawn in &map.spawns {
        if !entities.monsters.contains_key(&spawn.monster_id) {
            continue;
        }
        // 路线文件读不到时该点退化为普通刷怪点（C# `MapRespawn.LoadRoutes` 容错）。
        let route = load_route(&guard.routes_dir, &spawn.route);
        world.respawns.push(RespawnPoint {
            spawn: spawn.clone(),
            alive: 0,
            next_at: None,
            next_tick: 0,
            error_count: 0,
            route,
        });
    }

    // 首次刷新：每个点按 Count × SpawnMultiplier 一次补满并排定下次补刷时刻
    // （对应 C# 地图加载后第一轮 `ProcessRespawns`）。
    // `SAVETIME + TICKS` 点若存在跨重启存档（C# `RespawnSave`）：恢复 `NextSpawnTick`；
    // 存档时满员的立即补满，未满员的不刷，等波次计数器到点后由 `ProcessRespawns` 补。
    let tick_counter = guard.respawn_tick.current_tick_counter;
    let spawn_multiplier = guard.spawn_multiplier.max(1);
    let mut occupied = HashSet::new();
    let mut packets = Vec::new();
    for slot in 0..world.respawns.len() {
        let spawn = world.respawns[slot].spawn.clone();
        let saved = (spawn.save_respawn_time && spawn.respawn_ticks != 0)
            .then(|| guard.respawn_saves.get(&(map.file.clone(), spawn.index)).copied())
            .flatten();
        let target = (spawn.count * spawn_multiplier).max(0);
        let fill = match saved {
            Some(entry) => {
                world.respawns[slot].next_tick = entry.next_tick;
                if entry.spawned { target } else { 0 }
            }
            None => target,
        };
        let spawned = if fill > 0 {
            spawn_at_slot(&entities, &mut guard.rng, &guard.monster_rarity, &mut world,
                grid, slot, fill, &mut occupied, now, &mut packets, &mut guard.next_enter_seq)
        } else {
            0
        };
        let point = &mut world.respawns[slot];
        if fill > 0 && spawned == 0 {
            point.next_at = Some(now + SPAWN_FAIL_RETRY);
            point.error_count = 1;
            // TICKS 点生成失败时不推进 next_tick：下一次世界 tick 立即重试（同 C#）。
        } else {
            let delay = roll_respawn_delay(&point.spawn, &mut guard.rng);
            point.next_at = Some(now + delay);
            // 存档存在时保留恢复的 next_tick；没有存档的 TICKS 点按当前波次排下一目标。
            if spawn.respawn_ticks != 0 && saved.is_none() {
                point.next_tick = advance_tick(tick_counter, spawn.respawn_ticks);
            }
        }
    }
    // 首次刷新的怪物包由进图流程的 world_packets 统一下发，这里丢弃即可。
    drop(packets);

    let npc_ids: Vec<i32> = guard.entities.npcs_by_map
        .get(&map.file).cloned().unwrap_or_default();
    for id in npc_ids {
        let Some(info) = guard.entities.npcs.get(&id).cloned() else { continue };
        // C# `Map.Load` 用 `ValidPoint(info.Location)` 直接摆放 NPC，不做随机偏移；
        // 偏移会让 NPC 离开原地图标注点，也让大地图点位与实际位置对不上。
        if !grid.is_walkable(info.x, info.y) { continue; }
        let object_id = world.next_object_id;
        world.next_object_id += 1;
        world.npcs.insert(object_id, Npc {
            object_id,
            info_id: info.id,
            name: info.name.clone(),
            image: info.image,
            x: info.x,
            y: info.y,
            direction: 4,
        });
    }

    guard.next_world_object_id = guard.next_world_object_id.max(world.next_object_id);
    guard.world = world;
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_monster(
    info: &MonsterInfo,
    spawn: &SpawnInfo,
    slot: Option<usize>,
    object_id: u32,
    x: i32,
    y: i32,
    direction: u8,
    route: Vec<RoutePoint>,
    rarity: u8,
    rarity_cfg: &MonsterRarity,
    now: Instant,
) -> Monster {
    // 稀有度倍率（C# `ApplyMonsterTypeBonuses`）：HP / 防御 / 攻击 / 经验一起缩放。
    let (max_hp, min_ac, max_ac, min_dc, max_dc, exp) =
        rarity_cfg.scaled_monster(info, rarity);
    let has_route = !route.is_empty();
    let attack_speed_ms = speed_or(info.attack_speed, 2500);
    // C# Guard/TownArcher 的 CanMove 为 `Route.Count > 0 && ...`：没有路线的守卫固定
    // 站在 RESPAWN 点，带 ROUTE 的守卫/弓箭护卫按数据库速度沿路线巡逻。
    let move_speed_ms = if is_guard_ai(info.ai) && !has_route {
        0
    } else {
        speed_or(info.move_speed, 1800)
    };
    Monster {
        object_id,
        info_id: info.id,
        name: info.name.clone(),
        image: info.image,
        ai: info.ai,
        effect: info.effect,
        rarity,
        light: info.light,
        level: info.level,
        view: info.view.clamp(2, 16),
        exp,
        min_ac,
        max_ac,
        min_mac: info.min_mac,
        max_mac: info.max_mac,
        min_dc,
        max_dc,
        undead: info.undead,
        magic_resist: info.magic_resist,
        x,
        y,
        direction,
        hp: max_hp,
        max_hp,
        spawn: spawn.clone(),
        spawn_slot: slot,
        route,
        route_point: 0,
        route_waiting: false,
        roam_at: None,
        wake_at: now + SPAWN_ACTION_DELAY,
        last_attack: None,
        attack_speed_ms,
        move_speed_ms,
        last_move: None,
        buffs: Vec::new(),
        poisons: Vec::new(),
        shock_time_ms: 0,
        hallucination_time_ms: 0,
        hidden: false,
        rev_time_ms: 0,
        monster_buffs: Vec::new(),
        base_move_speed_ms: move_speed_ms,
        base_attack_speed_ms: attack_speed_ms,
        is_pet: false,
        owner_session: None,
        pet_level: 0,
        max_pet_level: 0,
        pet_experience: 0,
        enter_seq: 0,
        heal_amount: 0,
        heal_time_ms: 0,
        operate_time_ms: 0,
        forced_target_session: None,
        alive_until_ms: 0,
        exp_owner_session: None,
    }
}

/// 为指定刷怪点生成 `limit` 只怪，返回实际生成数量。
/// 每只怪都是新 `object_id`，落点在 RESPAWN 范围内均匀随机可走空格；
/// 新刷出的 `ObjectMonster` 包写入 `broadcast`，由调用方发给同图玩家。
#[allow(clippy::too_many_arguments)]
fn spawn_at_slot(
    entities: &GameEntities,
    rng: &mut u64,
    rarity_cfg: &MonsterRarity,
    world: &mut GameWorld,
    grid: &MapGrid,
    slot: usize,
    limit: i32,
    occupied: &mut HashSet<(i32, i32)>,
    now: Instant,
    broadcast: &mut Vec<ServerMessage>,
    next_enter_seq: &mut u64,
) -> usize {
    let Some(spawn) = world.respawns.get(slot).map(|p| p.spawn.clone()) else { return 0 };
    let Some(info) = entities.monsters.get(&spawn.monster_id).cloned() else { return 0 };
    let route = world.respawns.get(slot).map(|p| p.route.clone()).unwrap_or_default();
    let mut spawned = 0;
    for _ in 0..limit.max(0) {
        let Some((x, y)) = random_spawn_cell(grid, rng, spawn.x, spawn.y, spawn.spread, occupied)
        else {
            break;
        };
        let object_id = world.next_object_id;
        world.next_object_id += 1;
        // C# `MonsterObject` 构造时朝向随机 0..7；`MapRespawn.Spawn` 逐只掷稀有度。
        let direction = (next_rand(rng) % 8) as u8;
        let rarity = rarity_cfg.roll_with(next_rand(rng) % 10_000);
        let mut monster = build_monster(&info, &spawn, Some(slot), object_id, x, y, direction,
            route.clone(), rarity, rarity_cfg, now);
        monster.enter_seq = *next_enter_seq;
        *next_enter_seq = next_enter_seq.saturating_add(1);
        broadcast.push(monster_packet(&monster));
        world.monsters.insert(object_id, monster);
        world.occupancy_add(x, y);
        if let Some(point) = world.respawns.get_mut(slot) {
            point.alive += 1;
        }
        occupied.insert((x, y));
        spawned += 1;
    }
    spawned
}

/// 从地图移除一只怪物（死亡/清理统一入口）：归还其所属刷怪点名额。
/// 正常死亡流程由调用方在移除后广播 `ObjectDied` / `ObjectRemove` 并结算掉落。
pub fn remove_monster(guard: &mut RuntimeState, object_id: u32) -> Option<Monster> {
    let monster = guard.world.monsters.remove(&object_id)?;
    guard.world.occupancy_remove(monster.x, monster.y);
    if let Some(slot) = monster.spawn_slot {
        if let Some(point) = guard.world.respawns.get_mut(slot) {
            point.alive = (point.alive - 1).max(0);
        }
    }
    Some(monster)
}

/// 到点补刷（对应 C# `Map.ProcessRespawns`）：每个刷怪点独立计时，
/// 普通点按 `RespawnTime` 到点补足存活数到 Count；`TICKS(n)` 点改为按全局波次计数器
/// （`current_tick_counter >= next_tick`）判定。成功则按 `Delay ± RandomDelay` 排下一轮
/// （TICKS 点同时把 `next_tick` 推进 n 个波次），失败则 1 分钟后重试并累计失败次数。
fn process_respawns(
    guard: &mut RuntimeState,
    grid: &MapGrid,
    now: Instant,
    players: &[(u64, u32, i32, i32, i32)],
    broadcast: &mut Vec<ServerMessage>,
    logs: &mut Vec<String>,
) {
    let tick_counter = guard.respawn_tick.current_tick_counter;
    let due_slots: Vec<usize> = guard.world.respawns.iter().enumerate()
        .filter(|(_, r)| {
            if r.spawn.respawn_ticks != 0 {
                tick_counter >= r.next_tick
            } else {
                r.next_at.map(|at| now >= at).unwrap_or(false)
            }
        })
        .map(|(slot, _)| slot)
        .collect();
    if due_slots.is_empty() {
        return;
    }
    let entities = guard.entities.clone();
    let map_file = guard.world.map_file.clone();
    let mut occupied: HashSet<(i32, i32)> = guard.world.monsters.values()
        .map(|m| (m.x, m.y))
        .collect();
    for (_, _, px, py, _) in players {
        occupied.insert((*px, *py));
    }
    for npc in guard.world.npcs.values() {
        occupied.insert((npc.x, npc.y));
    }
    let spawn_multiplier = guard.spawn_multiplier.max(1);
    for slot in due_slots {
        let (spawn, alive) = {
            let point = &guard.world.respawns[slot];
            (point.spawn.clone(), point.alive)
        };
        let target = (spawn.count * spawn_multiplier).max(0);
        let missing = (target - alive).max(0);
        let spawned = if missing > 0 {
            spawn_at_slot(&entities, &mut guard.rng, &guard.monster_rarity, &mut guard.world,
                grid, slot, missing, &mut occupied, now, broadcast, &mut guard.next_enter_seq)
        } else {
            0
        };
        let failed = missing > 0 && spawned == 0;
        if failed {
            let point = &mut guard.world.respawns[slot];
            point.next_at = Some(now + SPAWN_FAIL_RETRY);
            // 与 C# 一致：TICKS 点失败时 next_tick 保持不变，下轮立即重试；
            // ErrorCount 到 5 后再失败一次时记录一次告警（上限 6）。
            if point.error_count < SPAWN_ERROR_LOG_THRESHOLD {
                point.error_count += 1;
            } else if point.error_count == SPAWN_ERROR_LOG_THRESHOLD {
                point.error_count += 1;
                logs.push(format!(
                    "[刷怪] 地图 {} 刷怪点 ({},{}) 怪物 {} 连续 {} 次生成失败（范围内无可走空格）",
                    map_file, spawn.x, spawn.y, spawn.monster_id, point.error_count
                ));
            }
        } else {
            let delay = roll_respawn_delay(&spawn, &mut guard.rng);
            let next_tick = (spawn.respawn_ticks != 0)
                .then(|| advance_tick(tick_counter, spawn.respawn_ticks));
            let point = &mut guard.world.respawns[slot];
            point.next_at = Some(now + delay);
            if let Some(next_tick) = next_tick {
                point.next_tick = next_tick;
            }
            point.error_count = 0;
        }
    }
}

pub fn monster_packet(monster: &Monster) -> ServerMessage {
    // C# `Guard` 构造把 NameColour 设为 SkyBlue；非守卫的稀有怪用稀有度名字颜色
    // （Uncommon 浅绿 / Rare 深天蓝 / Elite 金色）。
    let name_colour = if is_guard_ai(monster.ai) {
        0x87CEEB
    } else if monster.rarity != RARITY_NORMAL {
        crate::rarity::MonsterRarity::default().name_colour(monster.rarity)
    } else {
        -1
    };
    ServerMessage::ObjectMonster(ObjectMonsterPacket {
        object_id: monster.object_id,
        name: monster.name.clone(),
        name_colour,
        rarity: monster.rarity,
        x: monster.x,
        y: monster.y,
        image: monster.image,
        direction: monster.direction,
        effect: monster.effect,
        ai: monster.ai,
        light: monster.light,
        // 死亡怪物立即从地图移除（尸体动画由客户端按 ObjectDied 播放），
        // 补刷出来的是新 object_id 的满血怪，因此这里恒为存活。
        dead: false,
        // C# `ObjectMonster.Poison`（PoisonType 位掩码）与 `Buffs`（可见 BuffType 列表）。
        poison: crate::magic::poison_mask(&monster.poisons),
        hidden: monster.hidden,
        shock_time: monster.shock_time_ms as i64,
        buffs: monster.buffs.clone(),
        hp: monster.hp,
        max_hp: monster.max_hp,
        ..Default::default()
    })
}

pub fn npc_packet(npc: &Npc) -> ServerMessage {
    ServerMessage::ObjectNpc(ObjectNpcPacket {
        object_id: npc.object_id,
        name: npc.name.clone(),
        name_colour: -1,
        image: npc.image,
        colour: -1,
        x: npc.x,
        y: npc.y,
        direction: npc.direction,
        ..Default::default()
    })
}

/// 数据库未配置或异常速度回退到 C# `MonsterInfo` 默认值（2500 / 1800 毫秒）。
fn speed_or(value: i32, default: i32) -> u32 {
    if value <= 0 { default as u32 } else { value.clamp(300, 8000) as u32 }
}

/// C# `PlayerObject.IsAttackTarget(MonsterObject)` + `MapObject.IsAttackTarget`：
/// 守卫只攻击 PK>=200 的红名玩家；安全区玩家不受任何怪物攻击（AI 56 训练怪除外）。
fn monster_can_target_player(ai: u8, pk_points: i32, player_in_safe: bool) -> bool {
    if ai != 56 && player_in_safe {
        return false;
    }
    !is_guard_ai(ai) || pk_points >= 200
}

/// 守卫按原版射程攻击：大刀卫士用视野范围，弓箭护卫 10 格，普通怪近战 1 格。
fn monster_attack_range(ai: u8, view: i32) -> i32 {
    match ai {
        57 | 113 => 10,
        6 | 58 => view.max(1),
        _ => 1,
    }
}

/// 守卫使用数据库 999/999 DC（C# GetAttackPower），普通怪沿用旧兜底公式。
fn monster_attack_damage(min_dc: i32, max_dc: i32, level: u16, ai: u8, rand: u32) -> i32 {
    if is_guard_ai(ai) && max_dc > 0 {
        return max_dc.clamp(1, 9999);
    }
    let attack = if max_dc > 0 && max_dc < 200 {
        min_dc.min(max_dc) + (rand % (max_dc - min_dc + 1).max(1) as u32) as i32
    } else {
        3 + (level / 5) as i32
    };
    (attack - 1).max(1)
}

/// C# `PlayerObject.IsAttackTarget(MonsterObject)`（`PlayerObject.cs:5297-5330`）的
/// 召唤兽打玩家判定：主人链（主人打过我 / 我打过主人 / 宠物已锁定我）+
/// 主人 `AMode`（Group 不打同组、Guild 恒可打、EnemyGuild/Peace 不可打、RedBrown 只打红棕名）+ 安全区。
fn pet_player_target(
    guard: &RuntimeState,
    pet_id: u32,
    owner_sid: Option<u64>,
    players: &[(u64, u32, i32, i32, i32)],
    hidden_players: &HashSet<u64>,
) -> Option<(u64, u32, i32, i32, i32)> {
    let owner_sid = owner_sid?;
    let owner = crate::magic::get_character(guard, owner_sid)?;
    let owner_oid = guard.sessions.get(&owner_sid)?.object_id;
    // C#：`attacker.Master.InSafeZone` → 主人在安全区时宠物不打任何玩家。
    if crate::pk::in_safe_zone(guard, &owner.map, owner.x, owner.y) {
        return None;
    }
    let owner_mode = owner.a_mode;
    let owner_last_hitter = owner.last_hitter;
    let forced = guard.world.monsters.get(&pet_id)?.forced_target_session;
    players.iter().copied().find(|(sid, oid, _, _, pk)| {
        if hidden_players.contains(sid) {
            return false;
        }
        let Some(victim) = crate::pk::character_of(guard, *sid) else { return false };
        if crate::pk::in_safe_zone(guard, &victim.map, victim.x, victim.y) {
            return false;
        }
        // C# LastHitter 链：victim 被 master 打过 / master 被 victim 打过 / 宠物已锁定。
        let linked = forced == Some(*sid)
            || victim.last_hitter == owner_oid
            || owner_last_hitter == *oid;
        if !linked {
            return false;
        }
        match owner_mode {
            crate::pk::attack_mode::ALL => true,
            crate::pk::attack_mode::GROUP => !crate::pk::same_group(guard, owner_sid, *sid),
            // C#：`case AttackMode.Guild: return true;`（宠物忽略行会关系）。
            crate::pk::attack_mode::GUILD => true,
            crate::pk::attack_mode::ENEMY_GUILD | crate::pk::attack_mode::PEACE => false,
            crate::pk::attack_mode::RED_BROWN => {
                *pk >= 200 || guard.time_ms < victim.brown_until_ms
            }
            _ => true,
        }
    })
}

/// 地面掉落物的实体包（金币用 `ObjectGold`，物品用 `ObjectItem`）。
pub fn ground_item_packet(item: &GroundItem) -> ServerMessage {
    if item.is_gold {
        ServerMessage::ObjectGold {
            object_id: item.object_id,
            amount: item.gold_amount,
            x: item.x,
            y: item.y,
        }
    } else {
        ServerMessage::ObjectItem(rustcrystal_common::protocol::ObjectItemPacket {
            object_id: item.object_id,
            name: item.name.clone(),
            name_colour: -1,
            x: item.x,
            y: item.y,
            image: item.image,
            grade: item.grade,
            from_monster: item.from_monster,
        })
    }
}

/// 实体进入视野的包：返回 (object_id, x, y)，用于按 `DATA_RANGE` 裁剪并记入可见集合。
fn entity_add_target(message: &ServerMessage) -> Option<(u32, i32, i32)> {
    match message {
        ServerMessage::ObjectMonster(m) => Some((m.object_id, m.x, m.y)),
        ServerMessage::ObjectNpc(n) => Some((n.object_id, n.x, n.y)),
        ServerMessage::ObjectItem(i) => Some((i.object_id, i.x, i.y)),
        ServerMessage::ObjectGold { object_id, x, y, .. } => Some((*object_id, *x, *y)),
        ServerMessage::ObjectPlayer(p) => Some((p.object_id, p.x, p.y)),
        _ => None,
    }
}

/// 视野内事件涉及的少量主体对象 ID（最多 4 个，避免每条广播分配 Vec）。
#[derive(Clone, Copy)]
struct EventSubjects {
    ids: [u32; 4],
    len: usize,
}

impl EventSubjects {
    fn new() -> Self {
        Self { ids: [0; 4], len: 0 }
    }

    fn push(&mut self, id: u32) {
        if id == 0 || self.len >= self.ids.len() || self.contains(id) {
            return;
        }
        self.ids[self.len] = id;
        self.len += 1;
    }

    fn contains(&self, id: u32) -> bool {
        self.ids[..self.len].contains(&id)
    }

    fn iter(&self) -> impl Iterator<Item = u32> + '_ {
        self.ids[..self.len].iter().copied()
    }
}

/// 提取移动/战斗/状态事件的主体：这类事件不应发给整张地图，而应只发给
/// “看得见主体”或“主体自身”的会话。
fn event_subjects(message: &ServerMessage) -> Option<EventSubjects> {
    let mut subjects = EventSubjects::new();
    match message {
        ServerMessage::ObjectTurn { object_id, .. }
        | ServerMessage::ObjectWalk { object_id, .. }
        | ServerMessage::ObjectRun { object_id, .. }
        | ServerMessage::ObjectAttack { object_id, .. }
        | ServerMessage::DamageIndicator { object_id, .. }
        | ServerMessage::ObjectHealth { object_id, .. }
        | ServerMessage::ObjectDied { object_id, .. }
        | ServerMessage::PlayerUpdate { object_id, .. }
        | ServerMessage::MagicDelay { object_id, .. }
        | ServerMessage::MagicLeveled { object_id, .. }
        | ServerMessage::ObjectLeveled { object_id, .. }
        | ServerMessage::ObjectEffect { object_id, .. }
        | ServerMessage::RemoveBuff { object_id, .. }
        | ServerMessage::PauseBuff { object_id, .. }
        | ServerMessage::ObjectColourChanged { object_id, .. }
        | ServerMessage::ObjectRevived { object_id, .. }
        | ServerMessage::ObjectHidden { object_id, .. }
        | ServerMessage::SetConcentration { object_id, .. }
        | ServerMessage::SetElemental { object_id, .. } => subjects.push(*object_id),
        ServerMessage::Struck { attacker_id } => subjects.push(*attacker_id),
        ServerMessage::ObjectStruck { object_id, attacker_id, .. } => {
            subjects.push(*object_id);
            subjects.push(*attacker_id);
        }
        ServerMessage::ObjectRangeAttack { object_id, target_id, .. } => {
            subjects.push(*object_id);
            subjects.push(*target_id);
        }
        ServerMessage::ObjectMagic { object_id, target_id, .. } => {
            subjects.push(*object_id);
            subjects.push(*target_id);
        }
        ServerMessage::ObjectProjectile { source, destination, .. } => {
            subjects.push(*source);
            subjects.push(*destination);
        }
        ServerMessage::AddBuff(buff) => subjects.push(buff.object_id),
        _ => return None,
    }
    (subjects.len > 0).then_some(subjects)
}

/// 有坐标的场景法术包（如 ObjectSpell）按坐标做视野裁剪，而不是按对象可见集：
/// 法术对象 ID 不属于实体可见集合，也不对应玩家/怪物对象表。
fn event_area(message: &ServerMessage) -> Option<(i32, i32)> {
    match message {
        ServerMessage::ObjectSpell { x, y, .. } => Some((*x, *y)),
        _ => None,
    }
}

/// 解析事件主体当前所在地图与坐标，作为可见集合之外的兜底范围判断。
/// 怪物被移除后 `ObjectDied` 等包不再能查到坐标，此时仍由 `Session.visible` 命中。
fn subject_locations(guard: &RuntimeState, subjects: &EventSubjects) -> Vec<(String, i32, i32)> {
    let mut out = Vec::new();
    for id in subjects.iter() {
        if let Some(monster) = guard.world.monsters.get(&id) {
            out.push((guard.current_map.clone(), monster.x, monster.y));
            continue;
        }
        if let Some(npc) = guard.world.npcs.get(&id) {
            out.push((guard.current_map.clone(), npc.x, npc.y));
            continue;
        }
        for session in guard.sessions.values() {
            if session.object_id == id && session.stage == Stage::Game {
                if let Some(pos) = session_player_pos(guard, session.id) {
                    out.push(pos);
                }
                break;
            }
        }
    }
    out
}

/// 已持有 state 锁时的视野感知广播（供世界 AI / 玩家行为 / 物品 / 技能共用）：
/// - 实体进入包（怪物/NPC/掉落/其他玩家）：只发给 `±DATA_RANGE` 内的同图玩家，
///   并记入该玩家可见集合（对应 C# `MapObject.Add(observer)`）；
/// - `ObjectRemove`：发给可见集合里包含该 id 的玩家（以及同图玩家）并从集合移除；
/// - 移动/战斗/状态事件：只发给主体自身、可见集合包含主体、或主体当前坐标
///   `±DATA_RANGE` 内的同图玩家；
/// - 场景法术按包内坐标裁剪；聊天/全局提示等没有主体的包才回退为同图广播。
pub fn broadcast_events(
    guard: &mut RuntimeState,
    messages: Vec<ServerMessage>,
    except: Option<u64>,
) {
    let map = guard.current_map.clone();
    broadcast_events_to(guard, messages, &map, except);
}

/// 与 [`broadcast_events`] 相同的视野感知广播，但显式指定目标地图。
/// 供 NPC 脚本跨地图刷怪/清怪使用，不依赖 `guard.current_map` 是否恰好切到目标图。
pub fn broadcast_events_to(
    guard: &mut RuntimeState,
    messages: Vec<ServerMessage>,
    map: &str,
    except: Option<u64>,
) {
    if messages.is_empty() {
        return;
    }
    for message in messages {
        if let Some((object_id, x, y)) = entity_add_target(&message) {
            let Ok(payload) = message.try_encode() else {
                eprintln!("[广播] 消息编码失败（超出单帧上限），已丢弃");
                continue;
            };
            let targets: Vec<u64> = guard.sessions.values()
                .filter(|s| s.stage == Stage::Game && s.world_ready && Some(s.id) != except
                    && s.object_id != object_id)
                .filter_map(|s| {
                    let account = s.account.as_ref()?;
                    let character = guard.accounts.get(account)?
                        .characters.iter().find(|c| Some(c.index) == s.char_index)?;
                    (character.map == map
                        && within_data_range(character.x, character.y, x, y))
                        .then_some(s.id)
                })
                .collect();
            for id in targets {
                if let Some(session) = guard.sessions.get_mut(&id) {
                    session.visible.insert(object_id);
                    let _ = session.tx.send(payload.clone());
                }
            }
            continue;
        }
        if let ServerMessage::ObjectRemove { object_id } = message {
            let Ok(payload) = (ServerMessage::ObjectRemove { object_id }).try_encode() else {
                eprintln!("[广播] ObjectRemove 编码失败，已丢弃");
                continue;
            };
            let ids: Vec<u64> = guard.sessions.values()
                .filter(|s| s.stage == Stage::Game && s.world_ready && Some(s.id) != except)
                .map(|s| s.id)
                .collect();
            for id in ids {
                let on_map = guard.character_map(id).as_deref() == Some(map);
                let Some(session) = guard.sessions.get_mut(&id) else { continue };
                let had = session.visible.remove(&object_id);
                if had || on_map {
                    let _ = session.tx.send(payload.clone());
                }
            }
            continue;
        }
        if let Some((area_x, area_y)) = event_area(&message) {
            let Ok(payload) = message.try_encode() else {
                eprintln!("[广播] 消息编码失败（超出单帧上限），已丢弃");
                continue;
            };
            let targets: Vec<u64> = guard.sessions.values()
                .filter(|s| s.stage == Stage::Game && s.world_ready && Some(s.id) != except)
                .filter_map(|s| {
                    let (c_map, x, y) = session_player_pos(guard, s.id)?;
                    (c_map == map && within_data_range(x, y, area_x, area_y)).then_some(s.id)
                })
                .collect();
            for id in targets {
                if let Some(session) = guard.sessions.get(&id) {
                    let _ = session.tx.send(payload.clone());
                }
            }
            continue;
        }
        if let Some(subjects) = event_subjects(&message) {
            let locations = subject_locations(guard, &subjects);
            let Ok(payload) = message.try_encode() else {
                eprintln!("[广播] 消息编码失败（超出单帧上限），已丢弃");
                continue;
            };
            let targets: Vec<u64> = guard.sessions.values()
                .filter(|s| s.stage == Stage::Game && s.world_ready && Some(s.id) != except)
                .filter_map(|s| {
                    if subjects.contains(s.object_id) {
                        return Some(s.id);
                    }
                    if subjects.iter().any(|id| s.visible.contains(&id)) {
                        return Some(s.id);
                    }
                    let (c_map, x, y) = session_player_pos(guard, s.id)?;
                    locations.iter().any(|(s_map, sx, sy)| {
                        *s_map == c_map && within_data_range(x, y, *sx, *sy)
                    }).then_some(s.id)
                })
                .collect();
            for id in targets {
                if let Some(session) = guard.sessions.get(&id) {
                    let _ = session.tx.send(payload.clone());
                }
            }
            continue;
        }
        // 聊天、声音、无主体的全局提示等保留同图广播。
        let Ok(payload) = message.try_encode() else {
            eprintln!("[广播] 消息编码失败（超出单帧上限），已丢弃");
            continue;
        };
        let ids: Vec<u64> = guard.sessions.values()
            .filter(|s| s.stage == Stage::Game && s.world_ready && Some(s.id) != except
                && guard.character_map(s.id).as_deref() == Some(map))
            .map(|s| s.id)
            .collect();
        for id in ids {
            if let Some(session) = guard.sessions.get(&id) {
                let _ = session.tx.send(payload.clone());
            }
        }
    }
}

/// 已持有 state 锁时向同图玩家发包（视野感知，见 [`broadcast_events`]）。
pub fn broadcast_locked(
    guard: &mut RuntimeState,
    messages: Vec<ServerMessage>,
    except: Option<u64>,
) {
    broadcast_events(guard, messages, except);
}

/// 已持有 state 锁时向指定地图的视野内玩家发包（见 [`broadcast_events_to`]）。
pub fn broadcast_locked_to(
    guard: &mut RuntimeState,
    messages: Vec<ServerMessage>,
    map: &str,
    except: Option<u64>,
) {
    broadcast_events_to(guard, messages, map, except);
}

/// 玩家所在角色坐标（地图, x, y）；未进游戏或角色不存在时返回 None。
pub(crate) fn session_player_pos(guard: &RuntimeState, session_id: u64) -> Option<(String, i32, i32)> {
    let session = guard.sessions.get(&session_id)?;
    if session.stage != Stage::Game {
        return None;
    }
    let account = session.account.as_ref()?;
    let character = guard.accounts.get(account)?
        .characters.iter().find(|c| Some(c.index) == session.char_index)?;
    Some((character.map.clone(), character.x, character.y))
}

/// 把玩家客户端的可见实体集合与当前坐标 `±DATA_RANGE` 对齐（对应 C# `PlayerObject.GetObjects`
/// 以及进出视野时的 `Add` / `Remove`）：新进入范围的怪物/NPC/掉落/其他玩家下发实体包，
/// 离开范围的下发 `ObjectRemove`。调用前 `guard.world` 须为玩家当前地图（先 `activate_world`）。
pub fn sync_player_visibility(guard: &mut RuntimeState, session_id: u64) {
    let Some((map, px, py)) = session_player_pos(guard, session_id) else { return };
    if guard.current_map != map || !guard.world.built {
        return;
    }
    let Some(own_id) = guard.sessions.get(&session_id).map(|s| s.object_id) else { return };
    let already: HashSet<u32> = guard.sessions.get(&session_id)
        .map(|s| s.visible.clone()).unwrap_or_default();
    let mut desired: HashSet<u32> = HashSet::new();
    let mut adds: Vec<ServerMessage> = Vec::new();

    for m in guard.world.monsters.values() {
        if !within_data_range(m.x, m.y, px, py) {
            continue;
        }
        desired.insert(m.object_id);
        if !already.contains(&m.object_id) {
            adds.push(monster_packet(m));
        }
    }
    for n in guard.world.npcs.values() {
        if !within_data_range(n.x, n.y, px, py) {
            continue;
        }
        desired.insert(n.object_id);
        if !already.contains(&n.object_id) {
            adds.push(npc_packet(n));
        }
    }
    for item in guard.world.ground_items.values() {
        if !within_data_range(item.x, item.y, px, py) {
            continue;
        }
        desired.insert(item.object_id);
        if !already.contains(&item.object_id) {
            adds.push(ground_item_packet(item));
        }
    }
    let other_ids: Vec<u64> = guard.sessions.values()
        .filter(|s| s.id != session_id && s.stage == Stage::Game && s.world_ready)
        .map(|s| s.id)
        .collect();
    for sid in other_ids {
        let Some(oid) = guard.sessions.get(&sid).map(|s| s.object_id) else { continue };
        let Some((omap, ox, oy)) = session_player_pos(guard, sid) else { continue };
        if omap != map || !within_data_range(ox, oy, px, py) {
            continue;
        }
        desired.insert(oid);
        if !already.contains(&oid) {
            if let Some(packet) = crate::net::session_player_packet(guard, sid) {
                adds.push(ServerMessage::ObjectPlayer(packet));
                adds.push(ServerMessage::ObjectColourChanged {
                    object_id: oid,
                    name_colour: crate::pk::session_name_colour(guard, sid),
                });
            }
        }
    }

    let removes: Vec<u32> = already.iter()
        .filter(|id| **id != own_id && !desired.contains(id))
        .copied()
        .collect();
    desired.remove(&own_id);
    let Some(session) = guard.sessions.get_mut(&session_id) else { return };
    for message in adds {
        let _ = session.tx.send(message.encode());
    }
    for object_id in removes {
        let _ = session.tx.send(ServerMessage::ObjectRemove { object_id }.encode());
    }
    session.visible = desired;
}

fn visibility_bucket(x: i32, y: i32) -> (i32, i32) {
    (x.div_euclid(DATA_RANGE), y.div_euclid(DATA_RANGE))
}

/// 一次 tick 内为同图多个玩家同步可见性：先把实体按 `DATA_RANGE` 大小的空间桶
/// 建索引，每个玩家只查自己 ±DATA_RANGE 覆盖的最多 3×3 个桶，避免每个玩家都
/// 遍历全图 1900+ 怪物。同步结果与逐个调用 `sync_player_visibility` 等价。
pub fn sync_map_player_visibility(guard: &mut RuntimeState, session_ids: &[u64]) {
    if session_ids.is_empty() || !guard.world.built {
        return;
    }
    let map = guard.current_map.clone();
    let mut monster_buckets: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
    for (&id, monster) in &guard.world.monsters {
        monster_buckets.entry(visibility_bucket(monster.x, monster.y)).or_default().push(id);
    }
    let mut npc_buckets: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
    for (&id, npc) in &guard.world.npcs {
        npc_buckets.entry(visibility_bucket(npc.x, npc.y)).or_default().push(id);
    }
    let mut ground_buckets: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
    for (&id, item) in &guard.world.ground_items {
        ground_buckets.entry(visibility_bucket(item.x, item.y)).or_default().push(id);
    }
    let other_ids: Vec<u64> = guard.sessions.values()
        .filter(|s| s.stage == Stage::Game && s.world_ready)
        .map(|s| s.id)
        .collect();

    for &session_id in session_ids {
        let Some((s_map, px, py)) = session_player_pos(guard, session_id) else { continue };
        if s_map != map {
            continue;
        }
        let Some(own_id) = guard.sessions.get(&session_id).map(|s| s.object_id) else { continue };
        let already: HashSet<u32> = guard.sessions.get(&session_id)
            .map(|s| s.visible.clone()).unwrap_or_default();
        let mut desired: HashSet<u32> = HashSet::new();
        let mut adds: Vec<ServerMessage> = Vec::new();
        let (bx0, by0) = visibility_bucket(px - DATA_RANGE, py - DATA_RANGE);
        let (bx1, by1) = visibility_bucket(px + DATA_RANGE, py + DATA_RANGE);

        for by in by0..=by1 {
            for bx in bx0..=bx1 {
                if let Some(ids) = monster_buckets.get(&(bx, by)) {
                    for id in ids {
                        let Some(m) = guard.world.monsters.get(id) else { continue };
                        if !within_data_range(m.x, m.y, px, py) {
                            continue;
                        }
                        desired.insert(m.object_id);
                        if !already.contains(&m.object_id) {
                            adds.push(monster_packet(m));
                        }
                    }
                }
                if let Some(ids) = npc_buckets.get(&(bx, by)) {
                    for id in ids {
                        let Some(n) = guard.world.npcs.get(id) else { continue };
                        if !within_data_range(n.x, n.y, px, py) {
                            continue;
                        }
                        desired.insert(n.object_id);
                        if !already.contains(&n.object_id) {
                            adds.push(npc_packet(n));
                        }
                    }
                }
                if let Some(ids) = ground_buckets.get(&(bx, by)) {
                    for id in ids {
                        let Some(item) = guard.world.ground_items.get(id) else { continue };
                        if !within_data_range(item.x, item.y, px, py) {
                            continue;
                        }
                        desired.insert(item.object_id);
                        if !already.contains(&item.object_id) {
                            adds.push(ground_item_packet(item));
                        }
                    }
                }
            }
        }
        for &sid in &other_ids {
            if sid == session_id {
                continue;
            }
            let Some(oid) = guard.sessions.get(&sid).map(|s| s.object_id) else { continue };
            let Some((omap, ox, oy)) = session_player_pos(guard, sid) else { continue };
            if omap != map || !within_data_range(ox, oy, px, py) {
                continue;
            }
            desired.insert(oid);
            if !already.contains(&oid) {
                if let Some(packet) = crate::net::session_player_packet(guard, sid) {
                    adds.push(ServerMessage::ObjectPlayer(packet));
                    adds.push(ServerMessage::ObjectColourChanged {
                        object_id: oid,
                        name_colour: crate::pk::session_name_colour(guard, sid),
                    });
                }
            }
        }

        let removes: Vec<u32> = already.iter()
            .filter(|id| **id != own_id && !desired.contains(id))
            .copied()
            .collect();
        desired.remove(&own_id);
        let Some(session) = guard.sessions.get_mut(&session_id) else { continue };
        for message in adds {
            let _ = session.tx.send(message.encode());
        }
        for object_id in removes {
            let _ = session.tx.send(ServerMessage::ObjectRemove { object_id }.encode());
        }
        session.visible = desired;
    }
}

/// 玩家移动/进图/传送后，增量刷新同图其他玩家对他的可见性：
/// 进入 `±DATA_RANGE` 的下发 `ObjectPlayer` 并记录，离开的下发 `ObjectRemove`。
pub fn sync_mover_visibility(guard: &mut RuntimeState, mover_id: u64) {
    let Some((map, mx, my)) = session_player_pos(guard, mover_id) else { return };
    if guard.current_map != map {
        return;
    }
    let Some(mover_oid) = guard.sessions.get(&mover_id).map(|s| s.object_id) else { return };
    let other_ids: Vec<u64> = guard.sessions.values()
        .filter(|s| s.id != mover_id && s.stage == Stage::Game && s.world_ready)
        .map(|s| s.id)
        .collect();
    for sid in other_ids {
        let Some((omap, ox, oy)) = session_player_pos(guard, sid) else { continue };
        if omap != map {
            continue;
        }
        let in_range = within_data_range(mx, my, ox, oy);
        let known = guard.sessions.get(&sid)
            .map(|s| s.visible.contains(&mover_oid))
            .unwrap_or(false);
        if in_range && !known {
            if let Some(packet) = crate::net::session_player_packet(guard, mover_id) {
                let colour = crate::pk::session_name_colour(guard, mover_id);
                if let Some(session) = guard.sessions.get_mut(&sid) {
                    session.visible.insert(mover_oid);
                    let _ = session.tx.send(ServerMessage::ObjectPlayer(packet).encode());
                    let _ = session.tx.send(ServerMessage::ObjectColourChanged {
                        object_id: mover_oid, name_colour: colour,
                    }.encode());
                }
            }
        } else if !in_range && known {
            if let Some(session) = guard.sessions.get_mut(&sid) {
                session.visible.remove(&mover_oid);
                let _ = session.tx.send(ServerMessage::ObjectRemove { object_id: mover_oid }.encode());
            }
        }
    }
}

fn direction_towards(dx: i32, dy: i32) -> u8 {
    if dx.abs() >= dy.abs() {
        if dx >= 0 { 2 } else { 6 }
    } else if dy >= 0 { 4 } else { 0 }
}

/// C# `Functions.DirectionFromPoint`：8 方向（含对角线），巡逻路线按格走需要斜向。
fn dir8_from_point(sx: i32, sy: i32, tx: i32, ty: i32) -> u8 {
    if sx < tx {
        if sy < ty { 3 } else if sy > ty { 1 } else { 2 }
    } else if sx > tx {
        if sy < ty { 5 } else if sy > ty { 7 } else { 6 }
    } else if sy < ty {
        4
    } else {
        0
    }
}

fn step(direction: u8) -> (i32, i32) {
    const DX: [i32; 8] = [0, 1, 1, 1, 0, -1, -1, -1];
    const DY: [i32; 8] = [-1, -1, 0, 1, 1, 1, 0, -1];
    let d = (direction % 8) as usize;
    (DX[d], DY[d])
}

/// 巡逻路线单步（对应 C# `MonsterObject.ProcessRoute` + `MoveTo`）：
/// - 每 500ms 尝试一次寻路；
/// - 到达路线点且该点有停留延时时，原地等待 `1000ms + Delay`（`RoamDelay + Delay`）后推进到下一个点；
/// - 否则朝当前路线点走一格；正向被挡时按 `roll` 奇偶在相邻方向里顺时针/逆时针轮流找可走格。
/// 返回移动后的 `(x, y, direction)`（由调用方广播 `ObjectWalk`），未移动返回 None。
fn process_route(
    guard: &mut RuntimeState,
    grid: &MapGrid,
    id: u32,
    players: &[(u64, u32, i32, i32, i32)],
    now: Instant,
    move_ready: bool,
    roll: u32,
) -> Option<(i32, i32, u8)> {
    let (mx, my, route_point, route_len) = {
        let m = guard.world.monsters.get(&id)?;
        (m.x, m.y, m.route_point, m.route.len())
    };
    if route_len == 0 {
        return None;
    }
    let mut next_point = if route_point >= route_len { 0 } else { route_point };
    let point = guard.world.monsters.get(&id)?.route[next_point];
    // C# 进入 ProcessRoute 先按普通间隔推后 RoamTime。
    if let Some(m) = guard.world.monsters.get_mut(&id) {
        m.roam_at = Some(now + ROUTE_STEP_INTERVAL);
    }

    if mx == point.x && my == point.y {
        let waiting = guard.world.monsters.get(&id)?.route_waiting;
        if point.delay_ms > 0 && !waiting {
            if let Some(m) = guard.world.monsters.get_mut(&id) {
                m.route_waiting = true;
                m.roam_at = Some(now + ROUTE_WAIT_BUFFER
                    + Duration::from_millis(point.delay_ms as u64));
            }
            return None;
        }
        if let Some(m) = guard.world.monsters.get_mut(&id) {
            m.route_waiting = false;
        }
        next_point += 1;
        if next_point >= route_len {
            next_point = 0;
        }
        if let Some(m) = guard.world.monsters.get_mut(&id) {
            m.route_point = next_point;
        }
    }

    let target = guard.world.monsters.get(&id)?.route.get(next_point).copied()?;
    // C# `ProcessRoute`：目标点不在可走格就直接跳过本次移动。
    if !grid.is_walkable(target.x, target.y) {
        return None;
    }
    if mx == target.x && my == target.y {
        return None;
    }
    if !move_ready {
        return None;
    }

    let free = |guard: &mut RuntimeState, nx: i32, ny: i32| -> bool {
        grid.is_walkable(nx, ny)
            && !guard.monster_cell_taken(nx, ny)
            && !players.iter().any(|(_, _, x, y, _)| *x == nx && *y == ny)
    };
    let in_range = (target.x - mx).abs() <= 1 && (target.y - my).abs() <= 1;
    if in_range && !free(guard, target.x, target.y) {
        return None;
    }

    // C# `MoveTo`：先朝目标方向走一步，失败后在相邻方向里交替顺/逆时针尝试。
    let base_dir = dir8_from_point(mx, my, target.x, target.y);
    for i in 0..8u32 {
        let direction = if i == 0 {
            base_dir
        } else if (roll & 1) == 0 {
            (base_dir + i as u8) % 8
        } else {
            (base_dir + 8 - i as u8) % 8
        };
        let (dx, dy) = step(direction);
        let (nx, ny) = (mx + dx, my + dy);
        if free(guard, nx, ny) {
            if let Some(m) = guard.world.monsters.get_mut(&id) {
                m.direction = direction;
                m.x = nx;
                m.y = ny;
                m.last_move = Some(now);
            }
            guard.world.occupancy_move((mx, my), (nx, ny));
            return Some((nx, ny, direction));
        }
    }
    None
}

/// 玩家近战攻击：面向格子上的怪物受击，命中后结算经验与复活计时。
/// 武器技能（`Attack.spell`）按 C# `HumanObject.Attack` 解析开关/蓝量并走被动技能修正。
pub fn player_attack(
    state: &SharedState,
    logs: &SharedLog,
    session_id: u64,
    direction: u8,
    spell: u8,
) {
    if direction >= 8 {
        return;
    }
    let mut to_session: Vec<(u64, ServerMessage)> = Vec::new();
    let mut broadcast: Vec<ServerMessage> = Vec::new();

    {
        let mut guard = state.lock_recover();
        let (object_id, account, char_index) = {
            let Some(session) = guard.sessions.get(&session_id) else { return };
            if session.stage != Stage::Game {
                return;
            }
            let now = Instant::now();
            if !session.next_attack_at.map(|at| now >= at).unwrap_or(true) {
                return;
            }
            (session.object_id, session.account.clone(), session.char_index)
        };
        let (px, py, attack_range, effects) = {
            let Some(character) = account.as_ref()
                .and_then(|name| guard.accounts.get(name))
                .and_then(|a| a.characters.iter().find(|c| Some(c.index) == char_index))
            else { return };
            if character.dead { return; } // C# CanAttack：Dead 不可攻击
            let effects = guard.derived_stats(character);
            (character.x, character.y, (effects.min_dc, effects.max_dc), effects)
        };
        // C# `HumanObject.Attack:2937-3042`：武器技能解析（开关/蓝量/攻杀自动开启/隐身加成）。
        let weapon = match crate::magic::resolve_weapon_attack(
            &mut guard, session_id, spell, &mut to_session,
        ) {
            Some(weapon) => weapon,
            None => return,
        };
        let (spell, spell_level, damage_bonus) = (weapon.spell, weapon.level, weapon.damage_bonus);
        // 原版 `AttackTime = CMain.Time + User.AttackSpeed`，最低 550ms。
        let cooldown = Duration::from_millis(effects.attack_speed_ms.max(550) as u64);
        if let Some(session) = guard.sessions.get_mut(&session_id) {
            session.next_attack_at = Some(Instant::now() + cooldown);
        }
        if let Some(map) = guard.character_map(session_id) {
            guard.activate_world(&map);
        }
        let (dx, dy) = step(direction);
        let (tx, ty) = (px + dx, py + dy);

        if let Some(character) = account.as_ref()
            .and_then(|name| guard.accounts.get_mut(name))
            .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == char_index))
        {
            character.direction = direction;
        }
        broadcast.push(ServerMessage::ObjectTurn { object_id, direction });
        broadcast.push(ServerMessage::ObjectAttack {
            object_id, x: px, y: py, direction, spell, level: spell_level, kind: 0,
        });

        let target = guard.world.monsters.iter()
            // C# Guard/ArcherGuard 的 Attacked/Struck 不支持伤害；中立守卫不可被玩家攻击。
            .find(|(_, m)| m.x == tx && m.y == ty && !is_invulnerable_guard_ai(m.ai))
            .map(|(id, _)| *id);
        let player_target = if target.is_none() {
            guard.sessions.values()
                .filter(|s| s.stage == Stage::Game && s.id != session_id)
                .find(|s| {
                    session_player_pos(&guard, s.id).map(|(_, x, y)| (x, y) == (tx, ty)).unwrap_or(false)
                        && crate::pk::is_attack_target(&guard, session_id, s.id)
                })
                .map(|s| s.id)
        } else { None };
        if let Some(target_id) = target {
            let target_ref = crate::state::MagicTargetRef::Monster(target_id);
            let (mx, my) = guard.world.monsters.get(&target_id)
                .map(|m| (m.x, m.y)).unwrap_or((tx, ty));
            let (min_dc, max_dc) = attack_range;
            let hit = if max_dc > min_dc && max_dc < 500 {
                guard.rand_between(min_dc, max_dc)
            } else {
                min_dc.max(1)
            } + damage_bonus;
            // C# `HumanObject.Attack:3080-3253`：不死系圣属性、FatalSword / MPEater /
            // Hemorrhage 与武器技能 `GetDamage` 修正（被动即时生效，DoubleSlash/
            // TwinDrakeBlade 的 +400ms 二段由 `apply_weapon_attack_passives` 内排队）。
            let weapon_hit = crate::magic::apply_weapon_attack_passives(
                &mut guard, session_id, spell, target_ref, hit,
                &mut to_session, &mut broadcast,
            );
            // C# `Attack:3246-3253`：排 `DelayedType.Damage`（+300ms，`ACAgility` +
            // damageWeapon=true），由 `CompleteAttack` 延时结算（扣血/暴击/护甲、
            // 掉落经验、`Fencing/SpiritSword` 训练、武器持久、`GatherElement`）。
            queue_weapon_damage(&mut guard, session_id, &account, char_index, object_id,
                target_ref, mx, my, weapon_hit.power, spell, 300);
        } else if let Some(victim_sid) = player_target {
            // C# 同一 `DelayedType.Damage`：命中玩家同样排 +300ms 延时两段式；
            // 闪避/护甲/PK 结算/死亡掉落全部移入 `apply_magic_damage_player_with` 延时结算。
            let target_ref = crate::state::MagicTargetRef::Player(victim_sid);
            let (vx, vy) = session_player_pos(&guard, victim_sid)
                .map(|(_, x, y)| (x, y)).unwrap_or((tx, ty));
            let (min_dc, max_dc) = attack_range;
            let hit = if max_dc > min_dc && max_dc < 500 {
                guard.rand_between(min_dc, max_dc)
            } else {
                min_dc.max(1)
            } + damage_bonus;
            let weapon_hit = crate::magic::apply_weapon_attack_passives(
                &mut guard, session_id, spell, target_ref, hit,
                &mut to_session, &mut broadcast,
            );
            queue_weapon_damage(&mut guard, session_id, &account, char_index, object_id,
                target_ref, vx, vy, weapon_hit.power, spell, 300);
        } else if spell == 0 && !guard.grid.as_ref()
            .map(|grid| grid.is_walkable(tx, ty)).unwrap_or(false)
        {
            // C# `HumanObject.Attack:3046-3061`：`spell == None` 且目标格 `!ValidPoint`
            // （不可走，即矿墙）→ `Mined = true; goto Mining;`（`Attack:3344-3420`）。
            let account_ref = account.clone();
            let mine_logs = crate::world::mining_attempt(
                &mut guard, session_id, account_ref, char_index, object_id,
                tx, ty, direction, &mut to_session, &mut broadcast,
            );
            for line in mine_logs {
                push_log(logs, line);
            }
        } else if matches!(spell, 3 | 4 | 10) {
            // 前方格无目标：Thrusting(3) / HalfMoon(4) / CrossHalfMoon(10) 剑术范围清扫
            // （C# `HumanObject.Attack:3256-3341`）。
            let (min_dc, max_dc) = attack_range;
            let base = if max_dc > min_dc && max_dc < 500 {
                guard.rand_between(min_dc, max_dc)
            } else {
                min_dc.max(1)
            } + damage_bonus;
            let mut skill_logs: Vec<String> = Vec::new();
            crate::magic::weapon_attack_sweep(
                &mut guard, session_id, spell, direction, base,
                &mut to_session, &mut broadcast, &mut skill_logs,
            );
            for line in skill_logs {
                push_log(logs, line);
            }
        }
        broadcast_locked(&mut guard, broadcast, None);
    }
    for (id, message) in to_session {
        {
        let guard = state.lock_recover();
            if let Some(session) = guard.sessions.get(&id) {
                let _ = session.tx.send(message.encode());
            }
        }
    }
}

/// 该格所属矿区下标（`mine_sets` 下标；`None` = 非矿区）。
/// C# `Map.CreateMine:656-688`：`MapInfo.MineIndex` 覆盖全图，
/// `MINEZONE(X,Y,范围,编号)` 按 `X-Size <= x < X+Size` 半开区间覆盖（编号 0 = 清除）。
fn mine_set_at(guard: &RuntimeState, map_file: &str, x: i32, y: i32) -> Option<usize> {
    let info = guard.maps.iter().find(|m| m.file.eq_ignore_ascii_case(map_file))?;
    let mut mine = info.mine_index as i32;
    for zone in &info.mine_zones {
        let size = zone.size as i32;
        if zone.x - size <= x && x < zone.x + size
            && zone.y - size <= y && y < zone.y + size
        {
            mine = zone.mine as i32;
        }
    }
    if mine <= 0 { None } else { Some((mine - 1) as usize) }
}

/// 挖矿尝试（C# `HumanObject.Attack` 的 `Mining:` 标签 `3344-3420`）。
/// 攻击时即时结算：碎屑生成/刷新、产出入包、武器磨损；`MapEffect` 动画 +400ms 延时广播。
/// 返回战斗日志行。
#[allow(clippy::too_many_arguments)]
pub fn mining_attempt(
    guard: &mut RuntimeState,
    session_id: u64,
    account: Option<String>,
    char_index: Option<i32>,
    _object_id: u32,
    tx: i32,
    ty: i32,
    _direction: u8,
    to_session: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
) -> Vec<String> {
    let mut logs = Vec::new();
    let Some(account) = account.as_deref() else { return logs };
    // C# `Attack:3347-3353`：武器必须装备、`CanMine`（鹤嘴锄）且持久 > 0。
    let weapon = {
        let Some(character) = guard.accounts.get(account)
            .and_then(|a| a.characters.iter().find(|c| Some(c.index) == char_index))
        else { return logs };
        let Some(item) = character.equipment.first().and_then(|e| e.as_ref()) else { return logs };
        if item.current_dura == 0 { return logs; }
        let Some(info) = guard.entities.items.get(&item.item_index) else { return logs };
        if !info.can_mine { return logs; }
        info.accuracy
    };
    // C# `Attack:3355-3357`：当前地图必须有矿区且目标格在矿区内。
    let Some(set_index) = mine_set_at(guard, &guard.current_map, tx, ty) else { return logs };
    let Some(mine_set) = guard.mine_sets.get(set_index).cloned() else { return logs };

    let (px, py) = {
        let character = guard.accounts.get(account)
            .and_then(|a| a.characters.iter().find(|c| Some(c.index) == char_index));
        match character {
            Some(c) => (c.x, c.y),
            None => return logs,
        }
    };

    let key = (guard.current_map.clone(), tx, ty);
    // 先拷出矿点状态再操作，避免 `spot` 借用与 `guard.rand()` 冲突。
    let (mut stones_left, mut regen_tick) = {
        let spot = guard.mine_spots.entry(key).or_default();
        (spot.stones_left, spot.last_regen_tick)
    };
    let key = (guard.current_map.clone(), tx, ty);
    if stones_left > 0 {
        stones_left -= 1;
        // C# `Attack:3361`：`Next(100) < HitRate + 武器准确 * 10` 才产出碎屑。
        let hit_chance = mine_set.hit_rate as i32 + weapon * 10;
        if (guard.rand() as i32 % 100) < hit_chance {
            // 碎屑：脚下刷新/生成（即时），`MapEffect` 动画 +400ms 延时（CompleteMine）。
            let rubble_id = crate::magic::spawn_rubble(guard, session_id, broadcast);
            if rubble_id != 0 {
                let due_ms = guard.time_ms + 400;
                let map = guard.current_map.clone();
                let caster_account = account.to_string();
                let caster_index = char_index.unwrap_or(0);
                let caster_object_id = guard.sessions.get(&session_id)
                    .map(|s| s.object_id).unwrap_or(0);
                guard.pending_magic.push(crate::state::PendingMagic {
                    due_ms,
                    map,
                    caster_session: session_id,
                    caster_account,
                    caster_index,
                    caster_object_id,
                    spell: 0,
                    level: 0,
                    kind: crate::state::PendingMagicKind::Mine { x: px, y: py },
                });
            }
            // C# `Attack:3397-3402`：`Next(100) < DropRate + Stats[Stat.MineRatePercent]` 产出矿石。
            let mine_rate_percent = guard.accounts.get(account)
                .and_then(|a| a.characters.iter().find(|c| Some(c.index) == char_index))
                .map(|c| guard.derived_stats(c).mine_rate_percent)
                .unwrap_or(0);
            if (guard.rand() as i32 % 100) < mine_set.drop_rate as i32 + mine_rate_percent {
                crate::items::mine_payout(
                    guard, account, char_index.unwrap_or(0), session_id, set_index, to_session,
                );
            }
            // C# `Attack:3404`：`DamageItem(weapon, 5 + Random(15))`。
            if let Some((dura, broken)) =
                crate::items::damage_mining_weapon(guard, account, char_index.unwrap_or(0))
            {
                to_session.push((session_id, dura));
                if let Some(stats) = broken {
                    to_session.push((session_id, stats));
                }
            }
            let player_name = guard.accounts.get(account)
                .and_then(|a| a.characters.iter().find(|c| Some(c.index) == char_index))
                .map(|c| c.name.clone())
                .unwrap_or_else(|| format!("玩家{session_id}"));
            logs.push(format!("[挖矿] {player_name} 在 ({tx},{ty}) 挖到了矿石碎屑"));
        }
    } else if guard.time_ms > regen_tick {
        // C# `Attack:3406-3413`：矿点耗尽后按 `SpotRegenRate` 分钟再生随机 `MaxStones` 次。
        regen_tick = guard.time_ms + mine_set.spot_regen_rate as u64 * 60 * 1000;
        stones_left = (guard.rand() % mine_set.max_stones.max(1) as u32) as u8;
    }
    let spot = guard.mine_spots.entry(key).or_default();
    spot.stones_left = stones_left;
    spot.last_regen_tick = regen_tick;
    logs
}

/// 排入武器普攻延时伤害（C# `DelayedType.Damage`）：近战 +300ms、远程 +`distance*50+550`ms，
/// 由 `magic::complete_warrior_magic` 的 `WeaponDamage` 分支按 `CompleteAttack` 结算。
#[allow(clippy::too_many_arguments)]
fn queue_weapon_damage(
    guard: &mut RuntimeState,
    session_id: u64,
    account: &Option<String>,
    char_index: Option<i32>,
    object_id: u32,
    target: crate::state::MagicTargetRef,
    x: i32,
    y: i32,
    damage: i32,
    spell: u8,
    delay_ms: u64,
) {
    let due_ms = guard.time_ms + delay_ms;
    let map = guard.current_map.clone();
    guard.pending_magic.push(crate::state::PendingMagic {
        due_ms,
        map,
        caster_session: session_id,
        caster_account: account.clone().unwrap_or_default(),
        caster_index: char_index.unwrap_or(0),
        caster_object_id: object_id,
        spell,
        level: 0,
        kind: crate::state::PendingMagicKind::WeaponDamage { target, x, y, damage },
    });
}

/// 弓手远程攻击：射程 `Globals.MaxAttackRange`，伤害随距离线性衰减（C# `GetRangeAttackPower`）。
/// 目标坐标以服务端怪物位置为准，避免客户端伪造命中。
#[allow(clippy::too_many_arguments)]
pub fn player_range_attack(
    state: &SharedState,
    _logs: &SharedLog,
    session_id: u64,
    direction: u8,
    _x: i32,
    _y: i32,
    target_id: u32,
    _target_x: i32,
    _target_y: i32,
) {
    if direction >= 8 { return; }
    let mut to_session: Vec<(u64, ServerMessage)> = Vec::new();
    let mut broadcast: Vec<ServerMessage> = Vec::new();

    {
        let mut guard = state.lock_recover();
        let (object_id, account, char_index) = {
            let Some(session) = guard.sessions.get(&session_id) else { return };
            if session.stage != Stage::Game { return; }
            let now = Instant::now();
            if !session.next_attack_at.map(|at| now >= at).unwrap_or(true) { return; }
            (session.object_id, session.account.clone(), session.char_index)
        };
        let (px, py, min_dc, max_dc, luck, attack_speed_ms) = {
            let Some(character) = account.as_ref()
                .and_then(|name| guard.accounts.get(name))
                .and_then(|a| a.characters.iter().find(|c| Some(c.index) == char_index))
            else { return };
            // C# `HumanObject.RangeAttack`：仅弓手且装备弓（Shape / ClassWeaponCount == 2）可远程。
            if character.class_id != 4 { return; }
            let bow = character.equipment.first().and_then(|e| e.as_ref())
                .and_then(|item| guard.entities.items.get(&item.item_index))
                .map(|info| info.shape / 100 == 2)
                .unwrap_or(false);
            if !bow { return; }
            let d = guard.derived_stats(character);
            (character.x, character.y, d.min_dc, d.max_dc,
             d.luck, d.attack_speed_ms)
        };

        let (mx, my) = {
            let Some(monster) = guard.world.monsters.get(&target_id) else { return };
            if is_invulnerable_guard_ai(monster.ai) { return; }
            (monster.x, monster.y)
        };
        let distance = (mx - px).abs().max((my - py).abs());
        if distance > MAX_ATTACK_RANGE { return; }
        // C# `HumanObject.cs:2844-2848`：非精准模式目标格须可飞行到达，否则目标无效。
        if !crate::magic::ranged_target_reachable(&guard, session_id, px, py, mx, my) {
            return;
        }
        let cooldown = Duration::from_millis(attack_speed_ms.max(550) as u64 + 200);
        if let Some(session) = guard.sessions.get_mut(&session_id) {
            session.next_attack_at = Some(Instant::now() + cooldown);
        }
        if let Some(character) = account.as_ref()
            .and_then(|name| guard.accounts.get_mut(name))
            .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == char_index))
        {
            character.direction = direction;
        }
        // C# `HumanObject.RangeAttack`（`HumanObject.cs:2850-2884`）延时弹道两段式：
        // `damage = GetRangeAttackPower(MinDC, MaxDC, distance)`（`MapObject.cs:262`：
        //   min -= floor(min / MaxAttackRange * (MaxAttackRange - distance)) 后 `GetAttackPower`）
        // → `ApplyArcherState`（战斗模式）→ 命中率掷骰（Focus 命中率 ×2）。
        let focus = crate::magic::range_focus_roll(&mut guard, session_id, &mut to_session);
        // C# `GetRangeAttackPower`（`MapObject.cs:262`）：
        // min -= floor(min / MaxAttackRange * (MaxAttackRange - distance)) 后 `GetAttackPower`。
        let damage = crate::magic::range_attack_power(&mut guard, min_dc, max_dc, luck, distance);
        let damage = if let (Some(acc), Some(idx)) = (account.as_deref(), char_index) {
            crate::magic::apply_archer_state(
                &mut guard, acc, idx, object_id, session_id, damage, &mut to_session,
            )
        } else {
            damage
        };
        // `chanceToHit = (100 + RangeAccuracyBonus - (100 / MaxAttackRange) * distance) * (focus ? 2 : 1)`
        //（`RangeAccuracyBonus` 缺省 0）。
        let mut chance_to_hit = (100 - (100 / MAX_ATTACK_RANGE) * distance)
            * if focus { 2 } else { 1 };
        if chance_to_hit < 0 { chance_to_hit = 0; }
        let landed = (guard.rand() as i32) % 100 < chance_to_hit;
        let attack_spell = if focus { crate::magic::spell::FOCUS } else { 0 };
        let dir = direction_towards(mx - px, my - py);
        broadcast.push(ServerMessage::ObjectTurn { object_id, direction: dir });
        broadcast.push(ServerMessage::ObjectRangeAttack {
            object_id, x: px, y: py, direction: dir,
            target_id, target_x: mx, target_y: my, spell: attack_spell,
        });
        // C# `delay = distance * 50 + 500 + 50`（每步 50ms）：命中排
        // `DelayedType.Damage`（`DefenceType.ACAgility` + damageWeapon=true，
        // 由 `CompleteAttack` 结算），未命中排 `DelayedType.DamageIndicator`（Miss 飘字）。
        let kind = if landed {
            crate::state::PendingMagicKind::WeaponDamage {
                target: crate::state::MagicTargetRef::Monster(target_id),
                x: mx, y: my, damage,
            }
        } else {
            crate::state::PendingMagicKind::RangedMiss {
                target: crate::state::MagicTargetRef::Monster(target_id),
                x: mx, y: my,
            }
        };
        let due_ms = guard.time_ms + distance as u64 * 50 + 550;
        let map = guard.current_map.clone();
        guard.pending_magic.push(crate::state::PendingMagic {
            due_ms,
            map,
            caster_session: session_id,
            caster_account: account.clone().unwrap_or_default(),
            caster_index: char_index.unwrap_or(0),
            caster_object_id: object_id,
            spell: attack_spell,
            level: 0,
            kind,
        });
        broadcast_locked(&mut guard, broadcast, None);
    }
    for (id, message) in to_session {
        {
        let guard = state.lock_recover();
            if let Some(session) = guard.sessions.get(&id) { let _ = session.tx.send(message.encode()); }
        }
    }
}

/// 怪物 AI 与刷怪循环：只处理有在线玩家的地图（对应 C# 无玩家地图短路），
/// 每张地图切到活动世界后跑刷怪点补刷与怪物 AI。
pub fn tick(state: &SharedState) -> Vec<String> {
    let mut logs = Vec::new();
    // 全局刷怪波次计时（C# `Envir.RespawnTick.Process`，全服一份、与地图无关）与
    // 临时增益过期（归档不写账号库）。
    {
        let mut guard = state.lock_recover();
        let now = Instant::now();
        // C# `Envir.Time` 逻辑时钟（每 250ms 主循环一跳）与 PK 点衰减 / LastHitter 超时。
        guard.time_ms = guard.time_ms.saturating_add(250);
        let mut direct = Vec::new();
        let mut broadcast = Vec::new();
        crate::pk::process_pk_timers(&mut guard, &mut direct, &mut broadcast);
        // C# `GuildAtWar.Process → EndWar`：行会战到期结算并广播双方行会频道。
        crate::social::process_guild_wars(&mut guard);
        // C# NPCObject.ProcessGoods：买回到期物品转入 NPC 二手商品列表。
        crate::npc::process_goods_timers(&mut guard);
        for (sid, message) in direct {
            crate::net::send_now(&mut guard, sid, message);
        }
        broadcast_locked(&mut guard, broadcast, None);

        let player_count = guard.sessions.values()
            .filter(|s| s.stage == Stage::Game)
            .count() as i32;
        guard.respawn_tick.process(now, player_count);
        // 临时 Buff 的计时/到期由 `magic::process_buffs`（C# `HumanObject.ProcessBuffs`）在
        // 各活动地图 tick 中处理，这里不再按 `Instant` 截断。
    }
    let maps = {
        let guard = state.lock_recover();
        guard.active_maps()
    };
    if maps.is_empty() {
        return logs;
    }
    for map in maps {
        {
        let mut guard = state.lock_recover();
            guard.activate_world(&map);
        }
        logs.extend(tick_active(state));
    }
    logs.extend(process_pending_teleports(state));
    logs
}

/// 执行瞬息移动等已选好落点的延迟传送（必须在活动地图 tick 循环之外调用）。
/// 换图成功后按 C# `HumanObject.cs:6160-6161` 加 30 秒 `TemporalFlux`
/// （`TeleportManaPenaltyPercent = 30`）并 `LevelMagic`。
pub fn process_pending_teleports(state: &SharedState) -> Vec<String> {
    let mut logs = Vec::new();
    let pending = {
        let mut guard = state.lock_recover();
        if guard.pending_teleports.is_empty() {
            return logs;
        }
        std::mem::take(&mut guard.pending_teleports)
    };
    let maps = {
        let guard = state.lock_recover();
        Arc::new(guard.maps.clone())
    };
    for teleport in pending {
        let teleport_logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let moved = crate::net::teleport_player(
            state, &teleport_logs, maps.clone(), teleport.session_id,
            &teleport.map, teleport.x, teleport.y,
        );
        logs.extend(teleport_logs.lock().unwrap().drain(..));
        if !moved {
            continue;
        }
        let mut guard = state.lock_recover();
        if teleport.spell == crate::magic::spell::STORM_ESCAPE {
            // C# `HumanObject.cs:6142`：`CurrentMap.Broadcast(new S.ObjectEffect
            // { ObjectID = ObjectID, Effect = SpellEffect.StormEscape }, CurrentLocation)`。
            broadcast_locked(&mut guard, vec![ServerMessage::ObjectEffect {
                object_id: teleport.object_id,
                effect: crate::magic::spell_effect::STORM_ESCAPE,
                effect_type: 0,
                delay_time: 0,
                time: 0,
            }], None);
        }
        let caster_name = guard.accounts.get(&teleport.account)
            .and_then(|a| a.characters.iter().find(|c| c.index == teleport.char_index))
            .map(|c| c.name.clone())
            .unwrap_or_default();
        let mut direct = Vec::new();
        let mut broadcast = Vec::new();
        crate::magic::add_buff_player(
            &mut guard, &teleport.account, teleport.char_index, &caster_name,
            teleport.object_id,
            rustcrystal_common::data::buff_type::TEMPORAL_FLUX,
            30_000,
            vec![(rustcrystal_common::data::stat::TELEPORT_MANA_PENALTY_PERCENT, 30)],
            Vec::new(), &mut direct, &mut broadcast,
        );
        crate::magic::grant_level(
            &mut guard, &teleport.account, teleport.char_index, teleport.object_id,
            teleport.session_id, teleport.spell, &mut direct,
        );
        for (sid, message) in direct {
            crate::net::send_now(&mut guard, sid, message);
        }
        broadcast_locked(&mut guard, broadcast, None);
    }
    logs
}

/// 怪物 AI 每片处理的怪物数：每片单独获取/释放全局状态锁，限制单次锁持有时间。
const MONSTER_TICK_BATCH: usize = 64;

fn tick_active(state: &SharedState) -> Vec<String> {
    let mut logs = Vec::new();
    let mut direct: Vec<(u64, ServerMessage)> = Vec::new();
    let mut broadcast: Vec<ServerMessage> = Vec::new();
    let now = Instant::now();

    let grid = {
        let guard = state.lock_recover();
        guard.grid.clone()
    };
    let Some(grid) = grid else { return logs };
    // 以下变量在第一段锁内赋值，随后在各怪物分片之间复用（玩家快照与本 tick 开始时的语义一致）。
    let current_map: String;
    let players: Vec<(u64, u32, i32, i32, i32)>;
    let hidden_players: HashSet<u64>;
    let monster_ids: Vec<u32>;
    {
        let mut guard = state.lock_recover();
        // 每个世界 tick 开始时按实际怪物表重建占位索引一次；本 tick 内的移动/增删增量维护，
        // 使怪物移动的占位检查由 O(怪物数) 降到 O(1)，同时兜底任何直接改动 monsters 的路径。
        guard.world.rebuild_occupancy();
        // 只取当前活动地图上的玩家：怪物不能把别的地图同坐标的玩家当成目标。
        current_map = guard.current_map.clone();
        // 技能：重试队列、延时魔法到期结算、`HealAmount` 延时治疗（C# HumanObject.Process / ActionList）。
        crate::magic::process_world_tick(&mut guard, &mut direct, &mut broadcast, &mut logs);
        players = guard.sessions.values()
            .filter(|s| s.stage == Stage::Game && s.world_ready)
            .filter(|s| guard.character_map(s.id).as_deref() == Some(current_map.as_str()))
            .filter_map(|s| {
                let account = s.account.as_ref()?;
                let character = guard.accounts.get(account)?
                    .characters.iter().find(|c| Some(c.index) == s.char_index)?;
                if character.dead { return None; } // C# IsAttackTarget：Dead 不可被选中
                Some((s.id, s.object_id, character.x, character.y, character.pk_points))
            })
            .collect();

        // 隐身玩家不进入怪物索敌目标（C# `HideFromTargets`）。
        hidden_players = guard.sessions.values()
            .filter(|s| s.stage == Stage::Game && s.world_ready)
            .filter(|s| guard.character_map(s.id).as_deref() == Some(current_map.as_str()))
            .filter(|s| {
                s.account.as_ref()
                    .and_then(|a| guard.accounts.get(a))
                    .and_then(|a| a.characters.iter().find(|c| Some(c.index) == s.char_index))
                    .map(|c| c.hidden).unwrap_or(false)
            })
            .map(|s| s.id)
            .collect();

        // 刷怪点到点补刷（先于怪物 AI；新刷出的怪带 2 秒出生保护）。
        process_respawns(&mut guard, &grid, now, &players, &mut broadcast, &mut logs);

        // 中毒/减速/冰冻等状态由 `magic::process_world_tick` 的 `process_poisons` 按
        // `PoisonList` 逐跳结算（C# `HumanObject.ProcessPoison` / `MonsterObject.ProcessPoison`）。

        // 召唤兽 AI：优先攻击身边怪物，没有目标时跟随主人。
        let pet_ids: Vec<u32> = guard.world.monsters.iter()
            .filter(|(_, m)| m.is_pet)
            .map(|(id, _)| *id).collect();
        for id in pet_ids {
            // C# `VampireSpider/SpittingToad/CharmedSnake.Process` 与 `StoneTrap.Process:107-119`：
            // 主人不在同图或 15 格外、或超过 `AliveTime`（石陷阱为 `DieTime`）→ `Die()`。
            let expired = {
                let Some(pet) = guard.world.monsters.get(&id) else { continue };
                let mut self_destruct =
                    pet.alive_until_ms != 0 && guard.time_ms > pet.alive_until_ms;
                if !self_destruct {
                    if let Some(owner_sid) = pet.owner_session {
                        self_destruct = match crate::magic::get_character(&guard, owner_sid) {
                            // 同图 15 格（切比雪夫距离）内有主人才存活；跨图即自毁
                            //（C# `FindObject(Master.ObjectID, 15) == null`）。
                            Some(owner) => owner.map != guard.current_map
                                || (owner.x - pet.x).abs().max((owner.y - pet.y).abs()) > 15,
                            // 主人下线：C# `Master` 已 Despawn，`FindObject` 找不到 → 自毁。
                            None => true,
                        };
                    }
                }
                if self_destruct {
                    Some((pet.x, pet.y, pet.direction, pet.name.clone()))
                } else {
                    None
                }
            };
            if let Some((x, y, dir, name)) = expired {
                remove_monster(&mut guard, id);
                broadcast.push(ServerMessage::ObjectDied {
                    object_id: id, x, y, direction: dir, kind: 0,
                });
                broadcast.push(ServerMessage::ObjectRemove { object_id: id });
                logs.push(format!("[召唤] 召唤兽 {name} 消散"));
                continue;
            }
            let snapshot = {
                let Some(pet) = guard.world.monsters.get(&id) else { continue };
                if crate::magic::monster_incapacitated(pet, guard.time_ms) { continue; }
                (pet.x, pet.y, pet.direction, pet.owner_session,
                 pet.min_dc, pet.max_dc, pet.last_attack)
            };
            let (px, py, _direction, owner, min_dc, max_dc, last_attack) = snapshot;
            let target = guard.world.monsters.values()
                .filter(|m| !m.is_pet)
                .min_by_key(|m| (m.x - px).abs() + (m.y - py).abs())
                .map(|m| (m.object_id, m.x, m.y, m.level));
            if let Some((tid, tx, ty, tlevel)) = target {
                let distance = (tx - px).abs().max((ty - py).abs());
                let dir = direction_towards(tx - px, ty - py);
                if distance <= 1 {
                    let ready = last_attack
                        .map(|last| now.duration_since(last) >= MONSTER_ATTACK_COOLDOWN)
                        .unwrap_or(true);
                    if !ready { continue; }
                    let attack = guard.rand_between(min_dc.max(1), max_dc.max(min_dc));
                    if let Some(monster) = guard.world.monsters.get_mut(&id) {
                        monster.direction = dir;
                        monster.last_attack = Some(now);
                    }
                    let (name, rarity, dead) = {
                        let Some(monster) = guard.world.monsters.get_mut(&tid) else { continue };
                        monster.hp -= attack;
                        let dead = monster.hp <= 0;
                        (monster.name.clone(), monster.rarity, dead)
                    };
                    broadcast.push(ServerMessage::ObjectAttack {
                        object_id: id, x: px, y: py, direction: dir, spell: 0, level: 1, kind: 0,
                    });
                    broadcast.push(ServerMessage::ObjectStruck {
                        object_id: tid, attacker_id: id, x: tx, y: ty, direction: dir,
                    });
                    broadcast.push(ServerMessage::DamageIndicator {
                        damage: attack, kind: 0, object_id: tid,
                    });
                    if dead {
                        remove_monster(&mut guard, tid);
                        broadcast.push(ServerMessage::ObjectDied {
                            object_id: tid, x: tx, y: ty, direction: dir, kind: 0,
                        });
                        broadcast.push(ServerMessage::ObjectRemove { object_id: tid });
                        crate::items::roll_drops(&mut guard, &name, tx, ty, 0, tlevel, rarity, None, &mut broadcast);
                        logs.push(format!("[召唤] 召唤兽击杀了 {name}"));
                    }
                } else {
                    let (dx, dy) = step(dir);
                    let (nx, ny) = (px + dx, py + dy);
                    let occupied = guard.monster_cell_taken(nx, ny)
                        || players.iter().any(|(_, _, x, y, _)| *x == nx && *y == ny);
                    if grid.is_walkable(nx, ny) && !occupied {
                        if let Some(pet) = guard.world.monsters.get_mut(&id) {
                            pet.direction = dir;
                            pet.x = nx;
                            pet.y = ny;
                        }
                        guard.world.occupancy_move((px, py), (nx, ny));
                        broadcast.push(ServerMessage::ObjectWalk {
                            object_id: id, x: nx, y: ny, direction: dir,
                        });
                    }
                }
                continue;
            }
            // C# `PlayerObject.IsAttackTarget(MonsterObject)`：没有怪物目标时，
            // 召唤兽按主人 `AMode` 与主人链攻击玩家（`pet_player_target`）。
            if let Some((vsid, void, vx, vy, _vpk)) =
                pet_player_target(&guard, id, owner, &players, &hidden_players)
            {
                let distance = (vx - px).abs().max((vy - py).abs());
                let dir = direction_towards(vx - px, vy - py);
                if distance > 1 {
                    // 距离不足 1 格：向目标移动一格。
                    let (dx, dy) = step(dir);
                    let (nx, ny) = (px + dx, py + dy);
                    let occupied = guard.monster_cell_taken(nx, ny)
                        || players.iter().any(|(_, _, x, y, _)| *x == nx && *y == ny);
                    if grid.is_walkable(nx, ny) && !occupied {
                        if let Some(pet) = guard.world.monsters.get_mut(&id) {
                            pet.direction = dir;
                            pet.x = nx;
                            pet.y = ny;
                        }
                        guard.world.occupancy_move((px, py), (nx, ny));
                        broadcast.push(ServerMessage::ObjectWalk {
                            object_id: id, x: nx, y: ny, direction: dir,
                        });
                    }
                    continue;
                }
                let ready = last_attack
                    .map(|last| now.duration_since(last) >= MONSTER_ATTACK_COOLDOWN)
                    .unwrap_or(true);
                if !ready { continue; }
                if let Some(pet) = guard.world.monsters.get_mut(&id) {
                    pet.direction = dir;
                    pet.last_attack = Some(now);
                }
                let attack = guard.rand_between(min_dc.max(1), max_dc.max(min_dc));
                broadcast.push(ServerMessage::ObjectAttack {
                    object_id: id, x: px, y: py, direction: dir, spell: 0, level: 1, kind: 0,
                });
                broadcast.push(ServerMessage::ObjectStruck {
                    object_id: void, attacker_id: id, x: vx, y: vy, direction: dir,
                });
                broadcast.push(ServerMessage::DamageIndicator {
                    damage: attack, kind: 0, object_id: void,
                });
                direct.push((vsid, ServerMessage::Struck { attacker_id: id }));
                // C#：宠物（MonsterObject）攻击不设棕名/PK 链——清空 last_hitter，
                // 死亡时不走玩家 PK 结算（C# `Die` 只对 `LastHitter is PlayerObject` 结算）。
                let (acc, idx) = {
                    guard.sessions.get(&vsid).map(|s| (s.account.clone(), s.char_index))
                        .unwrap_or((None, None))
                };
                let mut died = false;
                if let Some(character) = acc.as_ref()
                    .and_then(|name| guard.accounts.get_mut(name))
                    .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == idx))
                {
                    character.hp -= attack;
                    character.active_blizzard = false;
                    character.last_hitter = 0;
                    character.last_hit_at_ms = 0;
                    died = character.hp <= 0;
                    if !died {
                        direct.push((vsid, ServerMessage::HealthChanged {
                            hp: character.hp, mp: character.mp,
                        }));
                    }
                }
                crate::magic::decay_shield_on_hit(&mut guard, vsid, attack, &mut direct, &mut broadcast);
                if died {
                    crate::pk::handle_player_death(&mut guard, vsid, &mut direct, &mut broadcast, &mut logs);
                } else {
                    crate::magic::counter_attack_cast(
                        &mut guard, vsid, crate::state::MagicTargetRef::Monster(id),
                        &mut direct, &mut broadcast,
                    );
                }
                continue;
            }
            // 附近没有怪物时跟随主人（距离超过 3 格才移动）。
            let owner_pos = owner.and_then(|sid| guard.sessions.get(&sid))
                .and_then(|s| {
                    let index = s.char_index;
                    guard.accounts.get(s.account.as_ref()?).map(|a| (a, index))
                })
                .and_then(|(a, index)| a.characters.iter().find(|c| Some(c.index) == index))
                .map(|c| (c.x, c.y));
            if let Some((ox, oy)) = owner_pos {
                if (ox - px).abs().max((oy - py).abs()) > 3 {
                    let dir = direction_towards(ox - px, oy - py);
                    let (dx, dy) = step(dir);
                    let (nx, ny) = (px + dx, py + dy);
                    if grid.is_walkable(nx, ny) && !guard.monster_cell_taken(nx, ny) {
                        if let Some(pet) = guard.world.monsters.get_mut(&id) {
                            pet.direction = dir;
                            pet.x = nx;
                            pet.y = ny;
                        }
                        guard.world.occupancy_move((px, py), (nx, ny));
                        broadcast.push(ServerMessage::ObjectWalk {
                            object_id: id, x: nx, y: ny, direction: dir,
                        });
                    }
                }
            }
        }

        monster_ids = guard.world.monsters.keys().copied().collect();
    }

    // 怪物 AI 分片执行：每片重新获取全局状态锁，片间把已产生的广播发出，
    // 让玩家移动/施法/聊天等网络线程可以在片间获得锁，避免整图 tick 一次性独占全局锁。
    for chunk in monster_ids.chunks(MONSTER_TICK_BATCH) {
        let mut guard = state.lock_recover();
        // 分片之间可能发生玩家切图/激活世界切换；活动地图变化则中止剩余分片，等下个 tick 继续。
        if guard.current_map != current_map {
            break;
        }
        process_monster_batch(
            &mut guard, chunk, now, &grid, &players, &hidden_players, &current_map,
            &mut direct, &mut broadcast, &mut logs,
        );
        if !broadcast.is_empty() {
            broadcast_locked(&mut guard, std::mem::take(&mut broadcast), None);
        }
    }
    // 兜底：召唤兽自毁等宠物段产生的广播在无怪物分片（chunks 为空或提前中止）时
    // 也必须发出，否则 ObjectDied/ObjectRemove 会滞留到下一次 tick。
    // C# `ItemObject.Process`：地面掉落物 `ExpireTime` 到期删除并广播 `ObjectRemove`。
    {
        let expired: Vec<u32> = {
            let mut guard = state.lock_recover();
            if guard.current_map != current_map { Vec::new() } else {
                let now = guard.time_ms;
                let ids: Vec<u32> = guard.world.ground_items.iter()
                    .filter(|(_, item)| item.expire_time_ms != 0 && now >= item.expire_time_ms)
                    .map(|(id, _)| *id).collect();
                for id in &ids {
                    guard.world.ground_items.remove(id);
                }
                ids
            }
        };
        if !expired.is_empty() {
            let mut guard = state.lock_recover();
            if guard.current_map == current_map {
                let messages: Vec<ServerMessage> = expired.into_iter()
                    .map(|id| ServerMessage::ObjectRemove { object_id: id })
                    .collect();
                broadcast_locked(&mut guard, messages, None);
            }
        }
    }
    if !broadcast.is_empty() {
        let mut guard = state.lock_recover();
        if guard.current_map == current_map {
            broadcast_locked(&mut guard, std::mem::take(&mut broadcast), None);
        }
    }
    // 视野同步单独放在一个短锁内完成。
    {
        let mut guard = state.lock_recover();
        if guard.current_map == current_map {
            let map_sessions: Vec<u64> = guard.sessions.values()
                .filter(|s| s.stage == Stage::Game && s.world_ready
                    && guard.character_map(s.id).as_deref() == Some(guard.current_map.as_str()))
                .map(|s| s.id)
                .collect();
            // 一次 tick 只建一份空间桶索引，供同图全部玩家查询邻近实体：
            // 把原来的 O(玩家数 × 全图怪物数) 降为 O(怪物数 + 玩家数 × 附近实体数)。
            sync_map_player_visibility(&mut guard, &map_sessions);
        }
    }

    for (id, message) in direct {
        {
        let guard = state.lock_recover();
            if let Some(session) = guard.sessions.get(&id) {
                let _ = session.tx.send(message.encode());
            }
        }
    }
    logs
}

/// 处理一批怪物 AI（世界 tick 分片执行：每片重新获取全局状态锁，片间让网络/持久化线程插入）。
#[allow(clippy::too_many_arguments)]
fn process_monster_batch(
    guard: &mut RuntimeState,
    ids: &[u32],
    now: Instant,
    grid: &MapGrid,
    players: &[(u64, u32, i32, i32, i32)],
    hidden_players: &HashSet<u64>,
    current_map: &str,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
    logs: &mut Vec<String>,
) {
    for &id in ids {
        let roll = guard.rand();
        // 一次性取出快照，后续随机/查表都不与 monster 的可变借用冲突。
        let snapshot = {
            let Some(m) = guard.world.monsters.get(&id) else { continue };
            if m.is_pet || now < m.wake_at { continue; }
            if crate::magic::monster_incapacitated(m, guard.time_ms) { continue; }
            (m.x, m.y, m.view, m.direction, m.min_dc, m.max_dc, m.level, m.ai,
             m.last_attack, m.spawn.x, m.spawn.y, m.spawn.spread,
             m.last_move, m.attack_speed_ms, m.move_speed_ms,
             !m.route.is_empty(), m.roam_at, m.forced_target_session)
        };
        let (mx, my, view, _old_dir, min_dc, max_dc, monster_level, ai, last_attack,
             sx, sy, spread, last_move, attack_speed_ms, move_speed_ms,
             has_route, roam_at, forced_target_session) = snapshot;

        // C# `MonsterObject.Process:1325-1326`：锁定目标在换图（不在同图玩家列表）、
        // `!Target.IsAttackTarget(this)`（隐身/安全区等）或超出 `DataRange(16)` 时清除；
        // 否则直接锁定该玩家（`ProcessRoam:1954` 有目标不巡逻，`ProcessSearch` 大概率保持）。
        let forced_target = forced_target_session.and_then(|sid| {
            let found = players.iter().find(|(s, ..)| *s == sid).copied();
            let valid = found.map(|(_, _, px, py, pk)| {
                (mx - px).abs().max((my - py).abs()) <= crate::magic::DATA_RANGE
                    && !hidden_players.contains(&sid)
                    && monster_can_target_player(
                        ai, pk, crate::pk::in_safe_zone(guard, current_map, px, py))
            }).unwrap_or(false);
            valid.then_some(found).flatten()
        });
        if forced_target_session.is_some() && forced_target.is_none() {
            if let Some(m) = guard.world.monsters.get_mut(&id) {
                m.forced_target_session = None;
            }
        }
        let target = forced_target.or_else(|| players.iter()
            .filter(|(sid, _, px, py, pk)| !hidden_players.contains(sid)
                && (mx - *px).abs().max((my - *py).abs()) <= view
                && monster_can_target_player(
                    ai, *pk, crate::pk::in_safe_zone(guard, current_map, *px, *py)))
            .min_by_key(|(_, _, px, py, _)| (mx - *px).abs() + (my - *py).abs())
            .copied());
        // 最近玩家距离：远处怪物不做无意义的空闲巡逻（节省全图几千只怪的 AI/广播）。
        let nearest_player = players.iter()
            .map(|(_, _, px, py, _)| (mx - *px).abs().max((my - *py).abs()))
            .min();

        let move_ready = last_move
            .map(|last| now.duration_since(last) >= Duration::from_millis(move_speed_ms as u64))
            .unwrap_or(true);
        let Some((session_id, player_object_id, px, py, _pk)) = target else {
            // 有巡逻路线的怪沿路线行走（C# `ProcessRoam` 优先调用 `ProcessRoute`），
            // 带 ROUTE 的守卫/弓箭护卫按原版 `CanMove` 允许移动；不走随机闲逛。
            if has_route {
                let route_ready = roam_at.map(|at| now >= at).unwrap_or(true);
                if move_speed_ms > 0 && route_ready {
                    if let Some((nx, ny, direction)) =
                        process_route(guard, grid, id, players, now, move_ready, roll)
                    {
                        broadcast.push(ServerMessage::ObjectWalk {
                            object_id: id, x: nx, y: ny, direction,
                        });
                    }
                }
                continue;
            }
            // 附近有玩家时按数据库移动速度小幅巡逻，保持地图有生气；
            // 视野外的怪保持静止，玩家走近后自然恢复巡逻。
            let awake = nearest_player.map(|d| d <= view.max(16) + 4).unwrap_or(false);
            if awake && move_speed_ms > 0 && move_ready && roll.is_multiple_of(8) {
                let direction = ((roll >> 3) % 8) as u8;
                let (dx, dy) = step(direction);
                let (nx, ny) = (mx + dx, my + dy);
                let near_spawn = (nx - sx).abs() <= spread && (ny - sy).abs() <= spread;
                if near_spawn && grid.is_walkable(nx, ny) && !guard.monster_cell_taken(nx, ny) {
                    if let Some(monster) = guard.world.monsters.get_mut(&id) {
                        monster.direction = direction;
                        monster.x = nx;
                        monster.y = ny;
                        monster.last_move = Some(now);
                    }
                    guard.world.occupancy_move((mx, my), (nx, ny));
                    broadcast.push(ServerMessage::ObjectWalk {
                        object_id: id, x: nx, y: ny, direction,
                    });
                }
            }
            continue;
        };

        let distance = (mx - px).abs().max((my - py).abs());
        let direction = direction_towards(px - mx, py - my);
        if let Some(monster) = guard.world.monsters.get_mut(&id) {
            monster.direction = direction;
        }

        let attack_range = monster_attack_range(ai, view);
        if distance <= attack_range {
            let ready = last_attack
                .map(|last| now.duration_since(last) >= Duration::from_millis(attack_speed_ms as u64))
                .unwrap_or(true);
            if !ready {
                continue;
            }
            if let Some(monster) = guard.world.monsters.get_mut(&id) {
                monster.last_attack = Some(now);
            }
            let mut damage = ((monster_attack_damage(min_dc, max_dc, monster_level, ai, roll) as f32)
                * crate::magic::session_damage_rate(guard, session_id)) as i32;
            // C# `HumanObject.Struck`（`HumanObject.cs:7439-7445`）：受击方 DamageReductionPercent
            // 在护甲比较之前套用（MagicShield / ElementalBarrier）。
            let victim_dr = {
                let victim = guard.sessions.get(&session_id)
                    .and_then(|s| s.account.clone().zip(s.char_index));
                match victim {
                    Some((acc, idx)) => guard.accounts.get(&acc)
                        .and_then(|a| a.characters.iter().find(|c| c.index == idx))
                        .map(|c| guard.derived_stats(c).damage_reduction_percent)
                        .unwrap_or(0),
                    None => 0,
                }
            };
            if victim_dr != 0 {
                damage -= (damage * victim_dr) / 100;
            }
            if matches!(ai, 57 | 113) {
                // C# TownArcher/ArcherGuard 用远程动画，不播放近战挥刀。
                broadcast.push(ServerMessage::ObjectRangeAttack {
                    object_id: id, x: mx, y: my, direction,
                    target_id: player_object_id, target_x: px, target_y: py, spell: 0,
                });
            } else {
                broadcast.push(ServerMessage::ObjectAttack {
                    object_id: id, x: mx, y: my, direction, spell: 0, level: 1, kind: 0,
                });
            }
            broadcast.push(ServerMessage::ObjectStruck {
                object_id: player_object_id, attacker_id: id, x: px, y: py, direction,
            });
            broadcast.push(ServerMessage::DamageIndicator {
                damage, kind: 0, object_id: player_object_id,
            });
            direct.push((session_id, ServerMessage::Struck { attacker_id: id }));
            let (account, char_index) = {
                let Some(session) = guard.sessions.get(&session_id) else { continue };
                (session.account.clone(), session.char_index)
            };
            // C# `HumanObject.Attacked`：EnergyShield 概率回血（在扣血前结算）。
            crate::magic::apply_energy_shield_heal(guard, session_id);
            let mut died = false;
            if let Some(character) = account.as_ref()
                .and_then(|name| guard.accounts.get_mut(name))
                .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == char_index))
            {
                character.hp -= damage;
                // C# `HumanObject.cs:7393`：玩家受击后 `ActiveBlizzard = false`。
                character.active_blizzard = false;
                died = character.hp <= 0;
                if !died {
                    direct.push((session_id, ServerMessage::HealthChanged {
                        hp: character.hp, mp: character.mp,
                    }));
                }
            }
            // C# `HumanObject.Struck`：命中后缩短魔法盾/元素屏障剩余时长。
            crate::magic::decay_shield_on_hit(guard, session_id, damage, direct, broadcast);
            // C# `HumanObject.Attacked(MonsterObject)`（`HumanObject.cs:7396`）：
            // 受击者尝试 `CounterAttackCast(GetMagic(CounterAttack), LastHitter)`。
            if !died {
                crate::magic::counter_attack_cast(
                    guard, session_id, crate::state::MagicTargetRef::Monster(id),
                    direct, broadcast,
                );
            }
            if died {
                crate::pk::handle_player_death(guard, session_id, direct, broadcast, logs);
            } else if let Some(acc) = account.as_deref() {
                if let Some((message, stats)) =
                    crate::items::damage_armour(guard, acc, char_index.unwrap_or(0))
                {
                    direct.push((session_id, message));
                    if let Some(stats) = stats {
                        direct.push((session_id, stats));
                    }
                }
            }
        } else if move_speed_ms > 0 && move_ready {
            let (dx, dy) = step(direction);
            let (nx, ny) = (mx + dx, my + dy);
            let occupied = guard.monster_cell_taken(nx, ny)
                || players.iter().any(|(_, _, x, y, _)| *x == nx && *y == ny);
            if grid.is_walkable(nx, ny) && !occupied {
                if let Some(monster) = guard.world.monsters.get_mut(&id) {
                    monster.x = nx;
                    monster.y = ny;
                    monster.last_move = Some(now);
                }
                guard.world.occupancy_move((mx, my), (nx, ny));
                broadcast.push(ServerMessage::ObjectWalk {
                    object_id: id, x: nx, y: ny, direction,
                });
            }
        }
    }
}

/// 供监听线程使用的便捷别名，保持 net.rs 的调用简洁。
pub fn ai_loop(
    state: SharedState,
    logs: SharedLog,
    stop: Arc<AtomicBool>,
    last_tick_ms: Arc<std::sync::atomic::AtomicU64>,
) {
    let mut last = Instant::now();
    while !stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(50));
        if last.elapsed() < Duration::from_millis(250) {
            continue;
        }
        last = Instant::now();
        let tick_started = Instant::now();
        for message in tick(&state) {
            push_log(&logs, message);
        }
        last_tick_ms.store(
            tick_started.elapsed().as_millis().min(u64::MAX as u128) as u64,
            Ordering::Relaxed,
        );
    }
}

#[cfg(test)]
#[path = "world_tests.rs"]
mod tests;
