//! 地图世界：按 MapInfo 的 RESPAWN 刷怪、NPC 摆放、怪物 AI 与战斗结算。
//! 所有写入都在持有 RuntimeState 锁时完成，发包在放锁后统一发出。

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
use std::sync::Arc;
use std::time::{Duration, Instant};

const WORLD_OBJECT_BASE: u32 = 100_000_000;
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
                if next_rand(rng) % count == 0 {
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
        next_object_id: WORLD_OBJECT_BASE,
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

    guard.world = world;
}

#[allow(clippy::too_many_arguments)]
#[allow(clippy::too_many_arguments)]
fn build_monster(
    info: &MonsterInfo,
    spawn: &SpawnInfo,
    slot: usize,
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
        spawn_slot: Some(slot),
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
        let mut monster = build_monster(&info, &spawn, slot, object_id, x, y, direction,
            route.clone(), rarity, rarity_cfg, now);
        monster.enter_seq = *next_enter_seq;
        *next_enter_seq = next_enter_seq.saturating_add(1);
        broadcast.push(monster_packet(&monster));
        world.monsters.insert(object_id, monster);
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
    if messages.is_empty() {
        return;
    }
    let map = guard.current_map.clone();
    for message in messages {
        if let Some((object_id, x, y)) = entity_add_target(&message) {
            let payload = message.encode();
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
            let payload = ServerMessage::ObjectRemove { object_id }.encode();
            let ids: Vec<u64> = guard.sessions.values()
                .filter(|s| s.stage == Stage::Game && s.world_ready && Some(s.id) != except)
                .map(|s| s.id)
                .collect();
            for id in ids {
                let on_map = guard.character_map(id).as_deref() == Some(map.as_str());
                let Some(session) = guard.sessions.get_mut(&id) else { continue };
                let had = session.visible.remove(&object_id);
                if had || on_map {
                    let _ = session.tx.send(payload.clone());
                }
            }
            continue;
        }
        if let Some((area_x, area_y)) = event_area(&message) {
            let payload = message.encode();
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
            let payload = message.encode();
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
        let payload = message.encode();
        let ids: Vec<u64> = guard.sessions.values()
            .filter(|s| s.stage == Stage::Game && s.world_ready && Some(s.id) != except
                && guard.character_map(s.id).as_deref() == Some(map.as_str()))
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
                if let Some(session) = guard.sessions.get_mut(&sid) {
                    session.visible.insert(mover_oid);
                    let _ = session.tx.send(ServerMessage::ObjectPlayer(packet).encode());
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

    let free = |guard: &RuntimeState, nx: i32, ny: i32| -> bool {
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
            return Some((nx, ny, direction));
        }
    }
    None
}

/// 玩家近战攻击：面向格子上的怪物受击，命中后结算经验与复活计时。
pub fn player_attack(
    state: &SharedState,
    logs: &SharedLog,
    session_id: u64,
    direction: u8,
    _spell: u8,
) {
    if direction >= 8 {
        return;
    }
    let mut to_session: Vec<(u64, ServerMessage)> = Vec::new();
    let mut broadcast: Vec<ServerMessage> = Vec::new();
    let mut hit_name = None;

    {
        let mut guard = state.lock().unwrap();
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
        let (px, py, level, attack_range, effects) = {
            let Some(character) = account.as_ref()
                .and_then(|name| guard.accounts.get(name))
                .and_then(|a| a.characters.iter().find(|c| Some(c.index) == char_index))
            else { return };
            if character.dead { return; } // C# CanAttack：Dead 不可攻击
            let effects = guard.derived_stats(character);
            (character.x, character.y, character.level,
             (effects.min_dc, effects.max_dc), effects)
        };
        // 原版 `AttackTime = CMain.Time + User.AttackSpeed`，最低 550ms。
        let cooldown = Duration::from_millis(effects.attack_speed_ms.max(550) as u64);
        if let Some(session) = guard.sessions.get_mut(&session_id) {
            session.next_attack_at = Some(Instant::now() + cooldown);
        }
        if let Some(map) = guard.character_map(session_id) {
            guard.activate_world(&map);
        }
        let player_name = account.clone().unwrap_or_else(|| format!("玩家{session_id}"));
        let max_hp = effects.max_hp;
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
            object_id, x: px, y: py, direction, spell: 0, level: 1, kind: 0,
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
            let (damage, exp_gain, monster_name, monster_hp, monster_dir, monster_x,
                 monster_y, monster_level, monster_rarity, dead) = {
                let (monster_level, defence, armour_rate, damage_rate) = {
                    let monster = guard.world.monsters.get(&target_id).unwrap();
                    (monster.level, monster.min_ac.max(0).min(30),
                     crate::magic::monster_armour_rate(&monster.poisons),
                     crate::magic::monster_damage_rate(&monster.poisons))
                };
                let (min_dc, max_dc) = attack_range;
                let hit = if max_dc > min_dc && max_dc < 500 {
                    guard.rand_between(min_dc, max_dc)
                } else {
                    min_dc.max(1)
                };
                let defence = (defence as f32 * armour_rate) as i32;
                let mut damage = (hit + 2 + level as i32 * 2
                    + guard.rand_between(0, 3) - defence).max(1);
                damage = (damage as f32 * damage_rate) as i32;
                if effects.crit > 0 && guard.rand() as i32 % 100 < effects.crit {
                    damage *= 2;
                }
                let monster = guard.world.monsters.get_mut(&target_id).unwrap();
                let max_hp = monster.max_hp;
                monster.hp = (monster.hp - damage).max(0);
                let dead = monster.hp <= 0;
                let info = (
                    damage,
                    if dead { monster.exp } else { 0 },
                    monster.name.clone(),
                    monster.hp,
                    monster.direction,
                    monster.x,
                    monster.y,
                    monster_level,
                    monster.rarity,
                    dead,
                );
                if !dead {
                    // 存活怪物下发当前血量，客户端血条与服务端一致（原版 ObjectHealth 语义）。
                    broadcast.push(ServerMessage::ObjectHealth {
                        object_id: target_id,
                        percent: (monster.hp * 100 / max_hp.max(1)).clamp(0, 100) as u8,
                        expire: 0,
                    });
                }
                info
            };
            broadcast.push(ServerMessage::ObjectStruck {
                object_id: target_id,
                attacker_id: object_id,
                x: monster_x,
                y: monster_y,
                direction: monster_dir,
            });
            broadcast.push(ServerMessage::DamageIndicator {
                damage,
                kind: 0,
                object_id: target_id,
            });
            if dead {
                // 死亡立即下榜并归还刷怪点名额，补刷由该点计时器按新 object_id 生成。
                remove_monster(&mut guard, target_id);
                broadcast.push(ServerMessage::ObjectDied {
                    object_id: target_id, x: monster_x, y: monster_y, direction: monster_dir, kind: 0,
                });
                broadcast.push(ServerMessage::ObjectRemove { object_id: target_id });
                // 按怪物的掉落文件掷骰，生成地面物品并广播。
                crate::items::roll_drops(&mut guard, &monster_name, monster_x, monster_y,
                    effects.luck, monster_level, monster_rarity, &mut broadcast);
                hit_name = Some(format!("{player_name} 击杀了 {monster_name}，获得 {exp_gain} 经验"));
            } else {
                to_session.push((session_id, ServerMessage::Chat {
                    message: format!("命中 {monster_name}，造成 {damage} 伤害（剩余 {monster_hp}）"),
                    chat_type: 1,
                }));
            }
            if let Some(character) = account.as_ref()
                .and_then(|name| guard.accounts.get_mut(name))
                .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == char_index))
            {
                if effects.lifesteal > 0 {
                    let heal = (damage as i64 * effects.lifesteal as i64 / 100).max(1) as i32;
                    character.hp = (character.hp + heal).min(max_hp);
                    to_session.push((session_id, ServerMessage::HealthChanged {
                        hp: character.hp, mp: character.mp,
                    }));
                }
            }
            if exp_gain > 0 {
                if let Some(acc) = account.as_deref() {
                    let outcome = crate::items::grant_exp(
                        &mut guard, acc, char_index.unwrap_or(0), object_id, exp_gain,
                    );
                    for message in outcome.messages {
                        to_session.push((session_id, message));
                    }
                    broadcast.extend(outcome.broadcast);
                }
            }
        } else if let Some(victim_sid) = player_target {
            // C# HumanObject.Attack + HumanObject.Attacked(HumanObject)：命中/Agility 闪避/防御/PK 结算。
            let victim_oid = guard.sessions.get(&victim_sid).map(|s| s.object_id).unwrap_or(0);
            let damage = crate::pk::player_melee_damage(&mut guard, session_id, victim_sid);
            match damage {
                None => {
                    broadcast.push(ServerMessage::DamageIndicator {
                        damage: 0, kind: 1, object_id: victim_oid,
                    });
                }
                Some(damage) => {
                    let attacker_old_colour = crate::pk::on_player_hit(
                        &mut guard, session_id, victim_sid, &mut to_session, &mut broadcast,
                    );
                    broadcast.push(ServerMessage::DamageIndicator {
                        damage, kind: 0, object_id: victim_oid,
                    });
                    let (victim_account, victim_index) = guard.sessions.get(&victim_sid)
                        .map(|s| (s.account.clone(), s.char_index))
                        .unwrap_or((None, None));
                    let mut died = false;
                    if let Some(character) = victim_account.as_ref()
                        .and_then(|name| guard.accounts.get_mut(name))
                        .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == victim_index))
                    {
                        character.hp -= damage;
                        died = character.hp <= 0;
                        if !died {
                            to_session.push((victim_sid, ServerMessage::HealthChanged {
                                hp: character.hp, mp: character.mp,
                            }));
                        }
                    }
                    if died {
                        let mut death_logs = Vec::new();
                        crate::pk::handle_player_death(
                            &mut guard, victim_sid, &mut to_session, &mut broadcast, &mut death_logs,
                        );
                        for line in death_logs {
                            push_log(logs, line);
                        }
                    } else if let Some(acc) = victim_account.as_deref() {
                        if let Some((message, stats)) =
                            crate::items::damage_armour(&mut guard, acc, victim_index.unwrap_or(0))
                        {
                            to_session.push((victim_sid, message));
                            if let Some(stats) = stats {
                                to_session.push((victim_sid, stats));
                            }
                        }
                    }
                    if let Some(old) = attacker_old_colour {
                        crate::pk::sync_name_colour(&mut guard, session_id, old, &mut to_session, &mut broadcast);
                    }
                    hit_name = Some(format!("{player_name} 命中玩家，造成 {damage} 伤害"));
                }
            }
        }
        if let Some(acc) = account.as_deref() {
            if let Some((message, stats)) = crate::items::damage_weapon(&mut guard, acc, char_index.unwrap_or(0)) {
                to_session.push((session_id, message));
                if let Some(stats) = stats {
                    to_session.push((session_id, stats));
                }
            }
        }
        broadcast_locked(&mut guard, broadcast, None);
    }
    for (id, message) in to_session {
        if let Ok(guard) = state.lock() {
            if let Some(session) = guard.sessions.get(&id) {
                let _ = session.tx.send(message.encode());
            }
        }
    }
    if let Some(line) = hit_name {
        push_log(logs, format!("[战斗] {line}"));
    }
}

/// 弓手远程攻击：射程 `Globals.MaxAttackRange`，伤害随距离线性衰减（C# `GetRangeAttackPower`）。
/// 目标坐标以服务端怪物位置为准，避免客户端伪造命中。
#[allow(clippy::too_many_arguments)]
pub fn player_range_attack(
    state: &SharedState,
    logs: &SharedLog,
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
    let mut kill_line = None;

    {
        let mut guard = state.lock().unwrap();
        let (object_id, account, char_index) = {
            let Some(session) = guard.sessions.get(&session_id) else { return };
            if session.stage != Stage::Game { return; }
            let now = Instant::now();
            if !session.next_attack_at.map(|at| now >= at).unwrap_or(true) { return; }
            (session.object_id, session.account.clone(), session.char_index)
        };
        let (px, py, level, min_dc, max_dc, luck, crit, attack_speed_ms) = {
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
            (character.x, character.y, character.level, d.min_dc, d.max_dc,
             d.luck, d.crit, d.attack_speed_ms)
        };

        let (mx, my, monster_dir, defence, monster_level, monster_rarity, armour_rate, damage_rate) = {
            let Some(monster) = guard.world.monsters.get(&target_id) else { return };
            if is_invulnerable_guard_ai(monster.ai) { return; }
            (monster.x, monster.y, monster.direction,
             monster.min_ac.max(0).min(30), monster.level, monster.rarity,
             crate::magic::monster_armour_rate(&monster.poisons),
             crate::magic::monster_damage_rate(&monster.poisons))
        };
        let distance = (mx - px).abs().max((my - py).abs());
        if distance > MAX_ATTACK_RANGE { return; }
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
        // 伤害：min -= floor(min / 9 * (9 - distance))，再掷 [min, max]。
        let min_dc = min_dc - ((min_dc.max(0) as f32 / MAX_ATTACK_RANGE as f32)
            * (MAX_ATTACK_RANGE - distance) as f32).floor() as i32;
        let hit = if max_dc > min_dc && max_dc < 500 {
            guard.rand_between(min_dc, max_dc)
        } else { min_dc.max(1) };
        let defence = (defence as f32 * armour_rate) as i32;
        let mut damage = (hit + 2 + level as i32 * 2 + guard.rand_between(0, 3) - defence).max(1);
        damage = (damage as f32 * damage_rate) as i32;
        if crit > 0 && guard.rand() as i32 % 100 < crit { damage *= 2; }
        let _ = luck;
        let (monster_hp, dead, monster_name, exp_gain) = {
            let Some(monster) = guard.world.monsters.get_mut(&target_id) else { return };
            monster.hp = (monster.hp - damage).max(0);
            let dead = monster.hp <= 0;
            (monster.hp, dead, monster.name.clone(), if dead { monster.exp } else { 0 })
        };
        let dir = direction_towards(mx - px, my - py);
        broadcast.push(ServerMessage::ObjectTurn { object_id, direction: dir });
        broadcast.push(ServerMessage::ObjectRangeAttack {
            object_id, x: px, y: py, direction: dir,
            target_id, target_x: mx, target_y: my, spell: 0,
        });
        if !dead {
            let max_hp = guard.world.monsters.get(&target_id).map(|m| m.max_hp).unwrap_or(1);
            broadcast.push(ServerMessage::ObjectHealth {
                object_id: target_id,
                percent: (monster_hp * 100 / max_hp.max(1)).clamp(0, 100) as u8,
                expire: 0,
            });
        }
        broadcast.push(ServerMessage::ObjectStruck {
            object_id: target_id, attacker_id: object_id, x: mx, y: my, direction: dir,
        });
        broadcast.push(ServerMessage::DamageIndicator {
            damage, kind: 0, object_id: target_id,
        });
        if dead {
            remove_monster(&mut guard, target_id);
            broadcast.push(ServerMessage::ObjectDied {
                object_id: target_id, x: mx, y: my, direction: monster_dir, kind: 0,
            });
            broadcast.push(ServerMessage::ObjectRemove { object_id: target_id });
            crate::items::roll_drops(&mut guard, &monster_name, mx, my, luck, monster_level,
                monster_rarity, &mut broadcast);
            if exp_gain > 0 {
                if let Some(acc) = account.as_deref() {
                    let outcome = crate::items::grant_exp(
                        &mut guard, acc, char_index.unwrap_or(0), object_id, exp_gain,
                    );
                    for message in outcome.messages {
                        to_session.push((session_id, message));
                    }
                    broadcast.extend(outcome.broadcast);
                }
            }
            let player_name = account.clone().unwrap_or_else(|| format!("玩家{session_id}"));
            kill_line = Some(format!("[战斗] {player_name} 远程击杀了 {monster_name}，获得 {exp_gain} 经验"));
        } else {
            to_session.push((session_id, ServerMessage::Chat {
                message: format!("远程命中 {monster_name}，造成 {damage} 伤害（剩余 {monster_hp}）"),
                chat_type: 1,
            }));
        }
        if let Some(acc) = account.as_deref() {
            if let Some((message, stats)) = crate::items::damage_weapon(&mut guard, acc, char_index.unwrap_or(0)) {
                to_session.push((session_id, message));
                if let Some(stats) = stats {
                    to_session.push((session_id, stats));
                }
            }
        }
        broadcast_locked(&mut guard, broadcast, None);
    }
    for (id, message) in to_session {
        if let Ok(guard) = state.lock() {
            if let Some(session) = guard.sessions.get(&id) { let _ = session.tx.send(message.encode()); }
        }
    }
    if let Some(line) = kill_line { push_log(logs, line); }
}

/// 怪物 AI 与刷怪循环：只处理有在线玩家的地图（对应 C# 无玩家地图短路），
/// 每张地图切到活动世界后跑刷怪点补刷与怪物 AI。
pub fn tick(state: &SharedState) -> Vec<String> {
    let mut logs = Vec::new();
    // 全局刷怪波次计时（C# `Envir.RespawnTick.Process`，全服一份、与地图无关）与
    // 临时增益过期（归档不写账号库）。
    if let Ok(mut guard) = state.lock() {
        let now = Instant::now();
        // C# `Envir.Time` 逻辑时钟（每 250ms 主循环一跳）与 PK 点衰减 / LastHitter 超时。
        guard.time_ms = guard.time_ms.saturating_add(250);
        let mut direct = Vec::new();
        let mut broadcast = Vec::new();
        crate::pk::process_pk_timers(&mut guard, &mut direct, &mut broadcast);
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
        let guard = state.lock().unwrap();
        guard.active_maps()
    };
    if maps.is_empty() {
        return logs;
    }
    for map in maps {
        if let Ok(mut guard) = state.lock() {
            guard.activate_world(&map);
        }
        logs.extend(tick_active(state));
    }
    logs
}

fn tick_active(state: &SharedState) -> Vec<String> {
    let mut logs = Vec::new();
    let mut direct: Vec<(u64, ServerMessage)> = Vec::new();
    let mut broadcast: Vec<ServerMessage> = Vec::new();
    let now = Instant::now();

    {
        let mut guard = state.lock().unwrap();
        let Some(grid) = guard.grid.clone() else { return logs };
        // 只取当前活动地图上的玩家：怪物不能把别的地图同坐标的玩家当成目标。
        let current_map = guard.current_map.clone();
        // 技能：重试队列、延时魔法到期结算、`HealAmount` 延时治疗（C# HumanObject.Process / ActionList）。
        crate::magic::process_world_tick(&mut guard, &mut direct, &mut broadcast, &mut logs);
        let players: Vec<(u64, u32, i32, i32, i32)> = guard.sessions.values()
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
        let hidden_players: HashSet<u64> = guard.sessions.values()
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
                        crate::items::roll_drops(&mut guard, &name, tx, ty, 0, tlevel, rarity, &mut broadcast);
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
                        broadcast.push(ServerMessage::ObjectWalk {
                            object_id: id, x: nx, y: ny, direction: dir,
                        });
                    }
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
                        broadcast.push(ServerMessage::ObjectWalk {
                            object_id: id, x: nx, y: ny, direction: dir,
                        });
                    }
                }
            }
        }

        let monster_ids: Vec<u32> = guard.world.monsters.keys().copied().collect();
        for id in monster_ids {
            let roll = guard.rand();
            // 一次性取出快照，后续随机/查表都不与 monster 的可变借用冲突。
            let snapshot = {
                let Some(m) = guard.world.monsters.get(&id) else { continue };
                if m.is_pet || now < m.wake_at { continue; }
                if crate::magic::monster_incapacitated(m, guard.time_ms) { continue; }
                (m.x, m.y, m.view, m.direction, m.min_dc, m.max_dc, m.level, m.ai,
                 m.last_attack, m.spawn.x, m.spawn.y, m.spawn.spread,
                 m.last_move, m.attack_speed_ms, m.move_speed_ms,
                 !m.route.is_empty(), m.roam_at)
            };
            let (mx, my, view, _old_dir, min_dc, max_dc, monster_level, ai, last_attack,
                 sx, sy, spread, last_move, attack_speed_ms, move_speed_ms,
                 has_route, roam_at) = snapshot;

            let target = players.iter()
                .filter(|(sid, _, px, py, pk)| !hidden_players.contains(sid)
                    && (mx - *px).abs().max((my - *py).abs()) <= view
                    && monster_can_target_player(
                        ai, *pk, crate::pk::in_safe_zone(&guard, &current_map, *px, *py)))
                .min_by_key(|(_, _, px, py, _)| (mx - *px).abs() + (my - *py).abs())
                .copied();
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
                            process_route(&mut guard, &grid, id, &players, now, move_ready, roll)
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
                if awake && move_speed_ms > 0 && move_ready && roll % 8 == 0 {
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
                let damage = ((monster_attack_damage(min_dc, max_dc, monster_level, ai, roll) as f32)
                    * crate::magic::session_damage_rate(&guard, session_id)) as i32;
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
                crate::magic::apply_energy_shield_heal(&mut guard, session_id);
                let mut died = false;
                if let Some(character) = account.as_ref()
                    .and_then(|name| guard.accounts.get_mut(name))
                    .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == char_index))
                {
                    character.hp -= damage;
                    died = character.hp <= 0;
                    if !died {
                        direct.push((session_id, ServerMessage::HealthChanged {
                            hp: character.hp, mp: character.mp,
                        }));
                    }
                }
                if died {
                    crate::pk::handle_player_death(&mut guard, session_id, &mut direct, &mut broadcast, &mut logs);
                } else if let Some(acc) = account.as_deref() {
                    if let Some((message, stats)) =
                        crate::items::damage_armour(&mut guard, acc, char_index.unwrap_or(0))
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
                    broadcast.push(ServerMessage::ObjectWalk {
                        object_id: id, x: nx, y: ny, direction,
                    });
                }
            }
        }
        broadcast_locked(&mut guard, broadcast, None);
        // 视野同步：怪物移动/刷出/死亡或者掉落变化后，让同图玩家的可见集合与 ±DATA_RANGE 对齐。
        let map_sessions: Vec<u64> = guard.sessions.values()
            .filter(|s| s.stage == Stage::Game && s.world_ready
                && guard.character_map(s.id).as_deref() == Some(guard.current_map.as_str()))
            .map(|s| s.id)
            .collect();
        // 一次 tick 只建一份空间桶索引，供同图全部玩家查询邻近实体：
        // 把原来的 O(玩家数 × 全图怪物数) 降为 O(怪物数 + 玩家数 × 附近实体数)。
        sync_map_player_visibility(&mut guard, &map_sessions);
    }

    for (id, message) in direct {
        if let Ok(guard) = state.lock() {
            if let Some(session) = guard.sessions.get(&id) {
                let _ = session.tx.send(message.encode());
            }
        }
    }
    logs
}

/// 供监听线程使用的便捷别名，保持 net.rs 的调用简洁。
pub fn ai_loop(state: SharedState, logs: SharedLog, stop: Arc<AtomicBool>) {
    let mut last = Instant::now();
    while !stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(50));
        if last.elapsed() < Duration::from_millis(250) {
            continue;
        }
        last = Instant::now();
        for message in tick(&state) {
            push_log(&logs, message);
        }
    }
}

#[cfg(test)]
mod tests {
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
                friends: Vec::new(),
                mails: Vec::new(),
            });
            let (tx, rx) = mpsc::sync_channel(64);
            guard.sessions.insert(sid, Session {
                id: sid, ip: "127.0.0.1".into(), nonce: String::new(), stage: Stage::Game,
                account: Some(name.into()), char_index: Some(sid as i32), object_id,
                npc_object_id: None, npc_page: String::new(), allow_group: true,
                group_invite: None, marriage_invite: None, divorce_invite: None,
                mentor_invite: None, world_map_setup_sent: false, next_teleport_at: None,
                next_attack_at: None, visible: HashSet::new(), world_ready: true,
                allow_trade: true, trade_invite: None, trade_partner: None,
                trade_items: vec![None; 10], trade_gold: 0, trade_locked: false,
                next_trade_at: None, unlock_curse: false, tx: SessionOutbox::for_test(tx),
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
                friends: Vec::new(),
                mails: Vec::new(),
            });
            let (tx, rx) = mpsc::sync_channel(8192);
            guard.sessions.insert(sid, Session {
                id: sid, ip: "127.0.0.1".into(), nonce: String::new(), stage: Stage::Game,
                account: Some(name), char_index: Some(slot as i32 + 1),
                object_id: 2000 + slot as u32, npc_object_id: None, npc_page: String::new(),
                allow_group: true, group_invite: None, marriage_invite: None,
                divorce_invite: None, mentor_invite: None, world_map_setup_sent: false,
                next_teleport_at: None, next_attack_at: None, visible: HashSet::new(),
                world_ready: true, allow_trade: true, trade_invite: None, trade_partner: None,
                trade_items: vec![None; 10], trade_gold: 0, trade_locked: false,
                next_trade_at: None, unlock_curse: false, tx: SessionOutbox::for_test(tx),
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
}
