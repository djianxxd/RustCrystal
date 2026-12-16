//! 地图世界：按 MapInfo 的 RESPAWN 刷怪、NPC 摆放、怪物 AI 与战斗结算。
//! 所有写入都在持有 RuntimeState 锁时完成，发包在放锁后统一发出。

use crate::net::{push_log, SharedLog, SharedState};
use crate::state::{GameWorld, Monster, Npc, RuntimeState, Stage};
use rustcrystal_common::data::{
    is_guard_ai, is_invulnerable_guard_ai, MapGrid, MapInfoEntry, SpawnInfo,
};
use rustcrystal_common::protocol::{ObjectMonsterPacket, ObjectNpcPacket, ServerMessage};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const WORLD_OBJECT_BASE: u32 = 100_000_000;
const MONSTER_ATTACK_COOLDOWN: Duration = Duration::from_millis(1300);
/// 弓手最大射程（C# `Globals.MaxAttackRange`）。
pub const MAX_ATTACK_RANGE: i32 = 9;

/// 进图时构建该地图的怪物/NPC；同一张地图只构建一次。
pub fn ensure_world(guard: &mut RuntimeState, map: &MapInfoEntry, grid: &MapGrid) {
    if guard.world.map_file == map.file && !guard.world.monsters.is_empty() {
        return;
    }
    let mut world = GameWorld {
        map_file: map.file.clone(),
        next_object_id: WORLD_OBJECT_BASE,
        ..Default::default()
    };

    // 原版 RESPAWN 覆盖全图，出生点附近也有怪。若按 MapInfo 顺序刷到上限，
    // 后面的近点会被前面的远点吃光额度，玩家进图一只怪都看不到。
    // 因此先按「离出生点距离」优先，再按原顺序给每个刷怪点保底一只。
    let origin = map.start
        .or_else(|| map.spawns.first().map(|s| (s.x, s.y)))
        .unwrap_or(guard.start_pos);
    let mut ordered: Vec<&SpawnInfo> = map.spawns.iter().collect();
    ordered.sort_by_key(|s| {
        (s.x.abs_diff(origin.0) + s.y.abs_diff(origin.1), s.index)
    });
    let per_spawn = (guard.monster_cap / ordered.len().max(1)).clamp(1, 6) as i32;
    let mut taken = HashSet::new();
    for spawn in &ordered {
        spawn_from(guard, grid, &mut world, &mut taken, spawn, spawn.count.min(per_spawn));
    }
    // 剩余额度再按原配置顺序补齐，保持原版怪物密度分布。
    for spawn in &map.spawns {
        if world.monsters.len() >= guard.monster_cap { break; }
        spawn_from(guard, grid, &mut world, &mut taken, spawn, spawn.count);
    }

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

/// 从单个 RESPAWN 点生成至多 `limit` 只怪，返回实际生成数量。
fn spawn_from(
    guard: &mut RuntimeState,
    grid: &MapGrid,
    world: &mut GameWorld,
    taken: &mut HashSet<(i32, i32)>,
    spawn: &SpawnInfo,
    limit: i32,
) -> usize {
    let Some(info) = guard.entities.monsters.get(&spawn.monster_id).cloned() else {
        return 0;
    };
    let mut spawned = 0;
    for _ in 0..limit {
        if world.monsters.len() >= guard.monster_cap { break; }
        let Some((x, y)) = find_spawn_cell(guard, grid, taken, spawn.x, spawn.y, spawn.spread) else {
            continue;
        };
        let object_id = world.next_object_id;
        world.next_object_id += 1;
        let max_hp = info.max_hp.clamp(1, 100_000);
        world.monsters.insert(object_id, Monster {
            object_id,
            info_id: info.id,
            name: info.name.clone(),
            image: info.image,
            ai: info.ai,
            effect: info.effect,
            light: info.light,
            level: info.level,
            view: info.view.clamp(2, 16),
            exp: info.exp.min(100_000),
            min_ac: info.min_ac,
            max_ac: info.max_ac,
            min_dc: info.min_dc,
            max_dc: info.max_dc,
            x,
            y,
            direction: spawn.direction,
            hp: max_hp,
            max_hp,
            spawn: spawn.clone(),
            respawn_at: None,
            last_attack: None,
            attack_speed_ms: speed_or(info.attack_speed, 2500),
            // C# Guard/TownArcher/ArcherGuard 的 CanMove 恒为 false：守卫固定站在 RESPAWN 点。
            move_speed_ms: if is_guard_ai(info.ai) { 0 } else { speed_or(info.move_speed, 1800) },
            last_move: None,
            buffs: Vec::new(),
            poison_damage: 0,
            poison_ticks: 0,
            is_pet: false,
            owner_session: None,
        });
        taken.insert((x, y));
        spawned += 1;
    }
    spawned
}

fn find_spawn_cell(
    guard: &mut RuntimeState,
    grid: &MapGrid,
    taken: &HashSet<(i32, i32)>,
    cx: i32,
    cy: i32,
    spread: i32,
) -> Option<(i32, i32)> {
    if spread <= 0 {
        return grid.is_walkable(cx, cy).then_some((cx, cy))
            .filter(|(x, y)| !taken.contains(&(*x, *y)));
    }
    for _ in 0..48 {
        let x = cx + guard.rand_between(-spread, spread);
        let y = cy + guard.rand_between(-spread, spread);
        if grid.is_walkable(x, y) && !taken.contains(&(x, y)) {
            return Some((x, y));
        }
    }
    let (x, y) = grid.find_walkable(Some((cx, cy)))?;
    (!taken.contains(&(x, y))).then_some((x, y))
}

pub fn monster_packet(monster: &Monster) -> ServerMessage {
    ServerMessage::ObjectMonster(ObjectMonsterPacket {
        object_id: monster.object_id,
        name: monster.name.clone(),
        // C# `Guard` 构造把 NameColour 设为 SkyBlue；弓箭守卫继承同一颜色。
        name_colour: if is_guard_ai(monster.ai) { 0x87CEEB } else { -1 },
        x: monster.x,
        y: monster.y,
        image: monster.image,
        direction: monster.direction,
        effect: monster.effect,
        ai: monster.ai,
        light: monster.light,
        dead: monster.respawn_at.is_some(),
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

/// C# `PlayerObject.IsAttackTarget(MonsterObject)`：守卫只攻击 PK>=200 的红名玩家。
fn monster_can_target_player(ai: u8, pk_points: i32) -> bool {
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

/// 已持有 state 锁时向同图玩家发包，避免重复加锁。
pub fn broadcast_locked(
    guard: &RuntimeState,
    messages: Vec<ServerMessage>,
    except: Option<u64>,
) {
    if messages.is_empty() {
        return;
    }
    let payloads: Vec<Vec<u8>> = messages.iter().map(|m| m.encode()).collect();
    for session in guard.sessions.values() {
        if session.stage != Stage::Game || Some(session.id) == except {
            continue;
        }
        if guard.character_map(session.id).as_deref() != Some(guard.current_map.as_str()) {
            continue;
        }
        for payload in &payloads {
            let _ = session.tx.send(payload.clone());
        }
    }
}

fn direction_towards(dx: i32, dy: i32) -> u8 {
    if dx.abs() >= dy.abs() {
        if dx >= 0 { 2 } else { 6 }
    } else if dy >= 0 { 4 } else { 0 }
}

fn step(direction: u8) -> (i32, i32) {
    const DX: [i32; 8] = [0, 1, 1, 1, 0, -1, -1, -1];
    const DY: [i32; 8] = [-1, -1, 0, 1, 1, 1, 0, -1];
    let d = (direction % 8) as usize;
    (DX[d], DY[d])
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
        let (px, py, level, exp, attack_range, effects) = {
            let Some(character) = account.as_ref()
                .and_then(|name| guard.accounts.get(name))
                .and_then(|a| a.characters.iter().find(|c| Some(c.index) == char_index))
            else { return };
            let effects = guard.derived_stats(character);
            (character.x, character.y, character.level, character.exp,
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
            .find(|(_, m)| m.respawn_at.is_none() && m.x == tx && m.y == ty
                && !is_invulnerable_guard_ai(m.ai))
            .map(|(id, _)| *id);
        if let Some(target_id) = target {
            let (damage, exp_gain, monster_name, monster_hp, monster_dir, monster_x,
                 monster_y, monster_level, _dead) = {
                let (monster_level, defence) = {
                    let monster = guard.world.monsters.get(&target_id).unwrap();
                    (monster.level, monster.min_ac.max(0).min(30))
                };
                let (min_dc, max_dc) = attack_range;
                let hit = if max_dc > min_dc && max_dc < 500 {
                    guard.rand_between(min_dc, max_dc)
                } else {
                    min_dc.max(1)
                };
                let mut damage = (hit + 2 + level as i32 * 2
                    + guard.rand_between(0, 3) - defence).max(1);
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
                    dead,
                );
                if dead {
                    monster.respawn_at = Some(Instant::now() + Duration::from_secs(monster.spawn.interval.max(3) as u64));
                } else {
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
            if exp_gain > 0 {
                broadcast.push(ServerMessage::ObjectDied {
                    object_id: target_id, x: monster_x, y: monster_y, direction: monster_dir, kind: 0,
                });
                broadcast.push(ServerMessage::ObjectRemove { object_id: target_id });
                // 按怪物的掉落文件掷骰，生成地面物品并广播。
                crate::items::roll_drops(&mut guard, &monster_name, monster_x, monster_y,
                    effects.luck, monster_level, &mut broadcast);
                to_session.push((session_id, ServerMessage::GainExperience { amount: exp_gain }));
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
                character.exp = exp.saturating_add(exp_gain as i64);
                if effects.lifesteal > 0 {
                    let heal = (damage as i64 * effects.lifesteal as i64 / 100).max(1) as i32;
                    character.hp = (character.hp + heal).min(max_hp);
                    to_session.push((session_id, ServerMessage::HealthChanged {
                        hp: character.hp, mp: character.mp,
                    }));
                }
            }
        }
        broadcast_locked(&guard, broadcast, None);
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
        let (px, py, level, min_dc, max_dc, luck, crit, attack_speed_ms, exp) = {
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
             d.luck, d.crit, d.attack_speed_ms, character.exp)
        };

        let (mx, my, monster_dir, defence, monster_level) = {
            let Some(monster) = guard.world.monsters.get(&target_id) else { return };
            if monster.respawn_at.is_some() || is_invulnerable_guard_ai(monster.ai) { return; }
            (monster.x, monster.y, monster.direction,
             monster.min_ac.max(0).min(30), monster.level)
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
        let mut damage = (hit + 2 + level as i32 * 2 + guard.rand_between(0, 3) - defence).max(1);
        if crit > 0 && guard.rand() as i32 % 100 < crit { damage *= 2; }
        let _ = luck;
        let (monster_hp, dead, monster_name, exp_gain) = {
            let Some(monster) = guard.world.monsters.get_mut(&target_id) else { return };
            monster.hp = (monster.hp - damage).max(0);
            let dead = monster.hp <= 0;
            if dead {
                monster.respawn_at = Some(Instant::now()
                    + Duration::from_secs(monster.spawn.interval.max(3) as u64));
            }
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
            broadcast.push(ServerMessage::ObjectDied {
                object_id: target_id, x: mx, y: my, direction: monster_dir, kind: 0,
            });
            broadcast.push(ServerMessage::ObjectRemove { object_id: target_id });
            crate::items::roll_drops(&mut guard, &monster_name, mx, my, luck, monster_level,
                &mut broadcast);
            to_session.push((session_id, ServerMessage::GainExperience { amount: exp_gain }));
            let player_name = account.clone().unwrap_or_else(|| format!("玩家{session_id}"));
            kill_line = Some(format!("[战斗] {player_name} 远程击杀了 {monster_name}，获得 {exp_gain} 经验"));
        } else {
            to_session.push((session_id, ServerMessage::Chat {
                message: format!("远程命中 {monster_name}，造成 {damage} 伤害（剩余 {monster_hp}）"),
                chat_type: 1,
            }));
        }
        if let Some(character) = account.as_ref()
            .and_then(|name| guard.accounts.get_mut(name))
            .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == char_index))
        {
            character.exp = exp.saturating_add(exp_gain as i64);
        }
        broadcast_locked(&guard, broadcast, None);
    }
    for (id, message) in to_session {
        if let Ok(guard) = state.lock() {
            if let Some(session) = guard.sessions.get(&id) { let _ = session.tx.send(message.encode()); }
        }
    }
    if let Some(line) = kill_line { push_log(logs, line); }
}

/// 怪物 AI：逐张地图切换活动世界，追击/攻击附近玩家，死亡后按 RESPAWN 间隔复活。
pub fn tick(state: &SharedState) -> Vec<String> {
    let maps = {
        let guard = state.lock().unwrap();
        guard.active_maps()
    };
    let mut logs = Vec::new();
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
        // 临时增益到期后自动失效，不写入账号库。
        for account in guard.accounts.values_mut() {
            for character in &mut account.characters {
                character.buffs.retain(|buff| buff.until > now);
            }
        }
        let players: Vec<(u64, u32, i32, i32, i32)> = guard.sessions.values()
            .filter(|s| s.stage == Stage::Game)
            .filter_map(|s| {
                let account = s.account.as_ref()?;
                let character = guard.accounts.get(account)?
                    .characters.iter().find(|c| Some(c.index) == s.char_index)?;
                Some((s.id, s.object_id, character.x, character.y, character.pk_points))
            })
            .collect();

        // 先处理复活：find_spawn_cell 需要 &mut guard，不能和 monster 的可变借用并存。
        let mut taken: HashSet<(i32, i32)> = guard.world.monsters.values()
            .filter(|m| m.respawn_at.is_none())
            .map(|m| (m.x, m.y))
            .collect();
        let due: Vec<u32> = guard.world.monsters.iter()
            .filter(|(_, m)| m.respawn_at.map(|at| now >= at).unwrap_or(false))
            .map(|(id, _)| *id)
            .collect();
        for id in due {
            let (sx, sy, spread, max_hp) = {
                let monster = guard.world.monsters.get(&id).unwrap();
                (monster.spawn.x, monster.spawn.y, monster.spawn.spread, monster.max_hp)
            };
            let position = find_spawn_cell(&mut guard, &grid, &taken, sx, sy, spread);
            if let Some(monster) = guard.world.monsters.get_mut(&id) {
                monster.respawn_at = None;
                if let Some((x, y)) = position {
                    monster.x = x;
                    monster.y = y;
                    taken.insert((x, y));
                }
                monster.hp = max_hp;
                broadcast.push(monster_packet(monster));
            }
        }

        // 中毒跳伤：每 tick 结算一次，层数耗尽后移除 Buff。
        let poisoned: Vec<u32> = guard.world.monsters.iter()
            .filter(|(_, m)| m.poison_ticks > 0 && m.respawn_at.is_none()
                && !is_invulnerable_guard_ai(m.ai))
            .map(|(id, _)| *id).collect();
        for id in poisoned {
            let (damage, name, exp, level, x, y, direction) = {
                let Some(monster) = guard.world.monsters.get_mut(&id) else { continue };
                monster.poison_ticks -= 1;
                if monster.poison_ticks == 0 {
                    monster.buffs.retain(|b| *b != 1);
                }
                if monster.hp <= 0 { continue; }
                monster.hp -= monster.poison_damage;
                let dead = monster.hp <= 0;
                if dead {
                    monster.respawn_at = Some(Instant::now()
                        + Duration::from_secs(monster.spawn.interval.max(3) as u64));
                }
                (monster.poison_damage.max(1), monster.name.clone(),
                 if dead { monster.exp } else { 0 }, monster.level,
                 monster.x, monster.y, monster.direction)
            };
            broadcast.push(ServerMessage::DamageIndicator {
                damage, kind: 2, object_id: id,
            });
            if exp > 0 {
                broadcast.push(ServerMessage::ObjectDied {
                    object_id: id, x, y, direction, kind: 2,
                });
                broadcast.push(ServerMessage::ObjectRemove { object_id: id });
                crate::items::roll_drops(&mut guard, &name, x, y, 0, level, &mut broadcast);
                logs.push(format!("[战斗] {name} 中毒身亡"));
            }
        }

        // 召唤兽 AI：优先攻击身边怪物，没有目标时跟随主人。
        let pet_ids: Vec<u32> = guard.world.monsters.iter()
            .filter(|(_, m)| m.is_pet && m.respawn_at.is_none())
            .map(|(id, _)| *id).collect();
        for id in pet_ids {
            let snapshot = {
                let Some(pet) = guard.world.monsters.get(&id) else { continue };
                (pet.x, pet.y, pet.direction, pet.owner_session,
                 pet.min_dc, pet.max_dc, pet.last_attack)
            };
            let (px, py, _direction, owner, min_dc, max_dc, last_attack) = snapshot;
            let target = guard.world.monsters.values()
                .filter(|m| !m.is_pet && m.respawn_at.is_none())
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
                    let (name, exp, dead) = {
                        let Some(monster) = guard.world.monsters.get_mut(&tid) else { continue };
                        monster.hp -= attack;
                        let dead = monster.hp <= 0;
                        if dead {
                            monster.respawn_at = Some(Instant::now()
                                + Duration::from_secs(monster.spawn.interval.max(3) as u64));
                        }
                        (monster.name.clone(), if dead { monster.exp } else { 0 }, dead)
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
                        broadcast.push(ServerMessage::ObjectDied {
                            object_id: tid, x: tx, y: ty, direction: dir, kind: 0,
                        });
                        broadcast.push(ServerMessage::ObjectRemove { object_id: tid });
                        crate::items::roll_drops(&mut guard, &name, tx, ty, 0, tlevel, &mut broadcast);
                        logs.push(format!("[召唤] 召唤兽击杀了 {name}"));
                    }
                    let _ = exp;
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
                if m.respawn_at.is_some() || m.is_pet { continue; }
                (m.x, m.y, m.view, m.direction, m.min_dc, m.max_dc, m.level, m.ai,
                 m.last_attack, m.spawn.x, m.spawn.y, m.spawn.spread,
                 m.last_move, m.attack_speed_ms, m.move_speed_ms)
            };
            let (mx, my, view, _old_dir, min_dc, max_dc, monster_level, ai, last_attack,
                 sx, sy, spread, last_move, attack_speed_ms, move_speed_ms) = snapshot;

            let target = players.iter()
                .filter(|(_, _, px, py, pk)| (mx - *px).abs().max((my - *py).abs()) <= view
                    && monster_can_target_player(ai, *pk))
                .min_by_key(|(_, _, px, py, _)| (mx - *px).abs() + (my - *py).abs())
                .copied();

            let move_ready = last_move
                .map(|last| now.duration_since(last) >= Duration::from_millis(move_speed_ms as u64))
                .unwrap_or(true);
            let Some((session_id, player_object_id, px, py, _pk)) = target else {
                // 无人时按数据库移动速度小幅巡逻，保持地图有生气。
                if move_speed_ms > 0 && move_ready && roll % 8 == 0 {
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
                let damage = monster_attack_damage(min_dc, max_dc, monster_level, ai, roll);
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

                let (account, char_index, start_pos, character_name) = {
                    let Some(session) = guard.sessions.get(&session_id) else { continue };
                    (session.account.clone(), session.char_index, guard.start_pos,
                     session.account.clone().unwrap_or_default())
                };
                let (respawn_hp, respawn_mp) = account.as_ref()
                    .and_then(|name| guard.accounts.get(name))
                    .and_then(|a| a.characters.iter().find(|c| Some(c.index) == char_index))
                    .map(|c| {
                        let d = guard.derived_stats(c);
                        (d.max_hp, d.max_mp)
                    })
                    .unwrap_or((1, 1));
                if let Some(character) = account.as_ref()
                    .and_then(|name| guard.accounts.get_mut(name))
                    .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == char_index))
                {
                    character.hp -= damage;
                    if character.hp <= 0 {
                        character.hp = respawn_hp;
                        character.mp = respawn_mp;
                        character.x = start_pos.0;
                        character.y = start_pos.1;
                        logs.push(format!("[战斗] {character_name} 阵亡，已在出生点复活"));
                        direct.push((session_id, ServerMessage::Death));
                        direct.push((session_id, ServerMessage::UserLocation {
                            x: start_pos.0, y: start_pos.1, direction: 0,
                        }));
                    }
                    direct.push((session_id, ServerMessage::HealthChanged {
                        hp: character.hp, mp: character.mp,
                    }));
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
        broadcast_locked(&guard, broadcast, None);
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
            assert_eq!(monster.max_hp, info.max_hp.clamp(1, 100_000));
            assert_eq!(monster.move_speed_ms, 0, "原版守卫固定在刷怪点，不应巡逻");
            let ServerMessage::ObjectMonster(packet) = monster_packet(monster) else { panic!("应下发怪物包") };
            assert_eq!(packet.name_colour, 0x87CEEB, "守卫名字为 C# Color.SkyBlue");
        }
        assert!(!monster_can_target_player(6, 0), "普通玩家不是守卫目标");
        assert!(monster_can_target_player(6, 200), "红名玩家应被守卫攻击");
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
}
