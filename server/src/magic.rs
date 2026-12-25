//! 释放技能（P0 第 4 项）：严格对照 C# `Crystal` 服务端真值源。
//!
//! - 入口与校验：`MirConnection.Magic`（`Server/MirNetwork/MirConnection.cs:2140`）、
//!   `HumanObject.BeginMagic` / `Magic`（`Server/MirObjects/HumanObject.cs:3458,3488`）、
//!   `CanCast`（`HumanObject.cs:152` / `PlayerObject.cs:101`）。
//! - 蓝耗：`HumanObject.MagicCost`（`HumanObject.cs:3458` 之前 `3468` 区块）。
//! - 伤害/威力：`MagicInfo.GetDamage/GetPower/MPower/DefPower/GetDelay/GetMultiplier`
//!   （`Server/MirDatabase/MagicInfo.cs:180-221`）。
//! - 命中/防御：`MapObject.GetArmour`（`MapObject.cs:476`）、`MonsterObject.Attacked`
//!   （`MonsterObject.cs:2700`）、`HumanObject.Attacked`（`HumanObject.cs:7224`）。
//! - 延时结算：`HumanObject.CompleteMagic`（`HumanObject.cs:5995`）与
//!   `HumanObject.LevelMagic`（`HumanObject.cs:7035`）。
//! - 延时治疗结算：`HumanObject.Process` 中 `HealAmount` 区块（`HumanObject.cs:625-640`）。
//!
//! 本轮已逐条对齐的技能：FireBall(31) / GreatFireBall(34) / ThunderBolt(36) /
//! FlameDisruptor(47) / Healing(61) / SoulFireBall(64)。其余技能仍走下方的
//! `legacy_effect` 纵切近似实现（已在 `DOC/UNFINISHED.md` 报备，后续阶段逐技能替换）。

use crate::net::{push_log, SharedLog, SharedState};
use crate::pk;
use crate::state::{
    Character, CharacterBuff, CharacterDerived, CharacterMagic, MagicTargetRef, PendingMagic,
    PendingMagicKind, RetryCast, RuntimeState, Stage,
};
use crate::world;
use rustcrystal_common::data::{MagicInfo, MagicEffect};
use rustcrystal_common::protocol::ServerMessage;
use std::time::{Duration, Instant};

/// C# `HumanObject.MoveDelay / SpellTime / RegenDelay / HealDelay`（`HumanObject.cs:186`）。
pub const MOVE_DELAY: u64 = 600;
pub const SPELL_DELAY: u64 = 1800;
pub const FLAME_FIELD_SPELL_DELAY: u64 = 2500;
pub const HEAL_DELAY: u64 = 600;
/// C# `Globals.DataRange`：视野/广播半径（`MapObject.Broadcast` 的 `Functions.InRange`）。
pub const DATA_RANGE: i32 = 16;
/// `C.Magic` 的 `Location` 用于范围校验的距离（`FindObject(targetID, 10)`）。
const FIND_TARGET_DIST: i32 = 10;

pub mod spell {
    pub const SHOULDER_DASH: u8 = 5;
    pub const FIREBALL: u8 = 31;
    pub const GREAT_FIREBALL: u8 = 34;
    pub const THUNDERBOLT: u8 = 36;
    pub const FLAME_DISRUPTOR: u8 = 47;
    pub const FLAME_FIELD: u8 = 49;
    pub const HEALING: u8 = 61;
    pub const SOUL_FIREBALL: u8 = 64;
    pub const FLASH_DASH: u8 = 94;
    pub const BACK_STEP: u8 = 127;
}

/// 施法者快照（避免在遍历 `sessions` / `world` 时与 `accounts` 的可变借用冲突）。
#[derive(Clone, Debug)]
struct CasterSnapshot {
    session_id: u64,
    object_id: u32,
    account: String,
    char_index: i32,
    x: i32,
    y: i32,
    direction: u8,
    map: String,
    level: u16,
    hp: i32,
    mp: i32,
}

/// 一次施法请求（`C.Magic` 58 的字段，见 `Shared/ClientPackets.cs:1205`）。
#[derive(Clone, Copy, Debug)]
pub struct CastRequest {
    pub spell: u8,
    pub direction: u8,
    pub target_id: u32,
    pub x: i32,
    pub y: i32,
    pub spell_target_lock: bool,
}

fn in_range(ax: i32, ay: i32, bx: i32, by: i32, range: i32) -> bool {
    (ax - bx).abs() <= range && (ay - by).abs() <= range
}

fn max_distance(ax: i32, ay: i32, bx: i32, by: i32) -> i32 {
    (ax - bx).abs().max((ay - by).abs())
}

/// C# `Functions.DirectionFromPoint`（`Shared/Functions/Functions.cs:180`）。
fn direction_from_point(sx: i32, sy: i32, dx: i32, dy: i32) -> u8 {
    if sx < dx {
        if sy < dy { 3 /* DownRight */ }
        else if sy > dy { 1 /* UpRight */ }
        else { 2 /* Right */ }
    } else if sx > dx {
        if sy < dy { 5 /* DownLeft */ }
        else if sy > dy { 7 /* UpLeft */ }
        else { 6 /* Left */ }
    } else if sy < dy { 4 /* Down */ } else { 0 /* Up */ }
}

/// C# `Functions.PointMove`（`Functions.cs:217`），方向编号与 `MirDirection` 一致。
fn point_move(x: i32, y: i32, dir: u8) -> (i32, i32) {
    match dir % 8 {
        0 => (x, y - 1),
        1 => (x + 1, y - 1),
        2 => (x + 1, y),
        3 => (x + 1, y + 1),
        4 => (x, y + 1),
        5 => (x - 1, y + 1),
        6 => (x - 1, y),
        _ => (x - 1, y - 1),
    }
}

/// C# `MapObject.CanFly`（`MapObject.cs:331`）：逐格按 `DirectionFromPoint` 走向目标，
/// 越界或落到非可走格返回 false。
fn can_fly(guard: &RuntimeState, x: i32, y: i32, tx: i32, ty: i32) -> bool {
    let Some(grid) = guard.grid.as_ref() else { return false };
    let (mut cx, mut cy) = (x, y);
    let mut guard_steps = 0;
    while (cx, cy) != (tx, ty) {
        let d = direction_from_point(cx, cy, tx, ty);
        let (nx, ny) = point_move(cx, cy, d);
        if (nx, ny) == (cx, cy) {
            return false;
        }
        cx = nx;
        cy = ny;
        if !grid.is_walkable(cx, cy) {
            return false;
        }
        guard_steps += 1;
        if guard_steps > 1000 {
            return false;
        }
    }
    true
}

/// `Random.Next(bound)`：`bound <= 0` 返回 0。
fn next_int(guard: &mut RuntimeState, bound: i32) -> i32 {
    if bound <= 0 {
        return 0;
    }
    (guard.rand() % bound as u32) as i32
}

/// .NET `Math.Round(double)`：银行家舍入（四舍六入五取偶）。
fn round_half_even(x: f32) -> i32 {
    let xf = x as f64;
    let floor = xf.floor();
    let diff = xf - floor;
    let r = if (diff - 0.5).abs() < 1e-9 {
        if (floor as i64) % 2 == 0 { floor } else { floor + 1.0 }
    } else {
        xf.round()
    };
    r as i32
}

/// C# `MapObject.GetAttackPower(min, max)`（`MapObject.cs:243`）：幸运值判定 + 闭区间随机。
pub(crate) fn get_attack_power(
    guard: &mut RuntimeState,
    min: i32,
    max: i32,
    luck: i32,
) -> i32 {
    let mut min = min.max(0);
    let mut max = max;
    if min > max {
        max = min;
    }
    let max_luck = guard.max_luck;
    if luck > 0 {
        if luck > next_int(guard, max_luck) {
            return max;
        }
    } else if luck < 0 {
        if luck < -next_int(guard, max_luck) {
            return min;
        }
    }
    min += next_int(guard, max - min + 1);
    min
}

/// C# `MapObject.GetDefencePower(min, max)`（`MapObject.cs:263`）。
pub(crate) fn get_defence_power(guard: &mut RuntimeState, min: i32, max: i32) -> i32 {
    let mut min = min.max(0);
    if min > max {
        min = max;
    }
    min + next_int(guard, max - min + 1)
}

/// C# `MagicInfo.MPower()` / `DefPower()` / `GetPower()`（`MagicInfo.cs:192-206`）。
/// `Random.Next(min, max)` 上界不含，因此 `Bonus > 0` 时取值范围是 `[Base, Base+Bonus)`。
fn magic_power(guard: &mut RuntimeState, info: &MagicInfo, level: u8) -> i32 {
    let mpower = if info.magic_add > 0 {
        info.magic_min + next_int(guard, info.magic_add)
    } else {
        info.magic_min
    };
    let def_power = if info.power_add > 0 {
        info.power_min + next_int(guard, info.power_add)
    } else {
        info.power_min
    };
    let v = (mpower as f32 / 4.0) * (level as f32 + 1.0) + def_power as f32;
    round_half_even(v)
}

/// C# `MagicInfo.GetDamage(DamageBase)`：`(int)((DamageBase + GetPower()) * GetMultiplier())`。
fn magic_damage(
    guard: &mut RuntimeState,
    info: &MagicInfo,
    level: u8,
    damage_base: i32,
) -> i32 {
    let power = magic_power(guard, info, level);
    let multiplier = info.mult_base + info.mult_add * level as f32;
    ((damage_base + power) as f32 * multiplier) as i32
}

/// C# `HumanObject.MagicCost`（`HumanObject.cs:3468`）。
pub(crate) fn magic_cost(info: &MagicInfo, level: u8, spell: u8, stats: &CharacterDerived) -> i32 {
    let mut cost = info.base_cost as i32 + info.level_cost as i32 * level as i32;
    if matches!(spell, 37 | 55 | 151) && stats.teleport_mana_penalty_percent > 0 {
        // Teleport(37) / StormEscape(55) / Blink(151)
        cost += (cost * stats.teleport_mana_penalty_percent) / 100;
    }
    if stats.mana_penalty_percent > 0 {
        cost += (cost * stats.mana_penalty_percent) / 100;
    }
    if spell == 82 {
        // Plague
        cost = stats.max_sc + stats.min_sc;
    }
    cost
}

fn get_character<'a>(guard: &'a RuntimeState, session_id: u64) -> Option<&'a Character> {
    let session = guard.sessions.get(&session_id)?;
    if session.stage != Stage::Game {
        return None;
    }
    let account = session.account.as_ref()?;
    let index = session.char_index?;
    guard.accounts.get(account)?
        .characters.iter().find(|c| c.index == index)
}

fn character_mut<'a>(
    guard: &'a mut RuntimeState,
    account: &str,
    index: i32,
) -> Option<&'a mut Character> {
    guard.accounts.get_mut(account)?
        .characters.iter_mut().find(|c| c.index == index)
}

fn snapshot_caster(guard: &RuntimeState, session_id: u64) -> Option<CasterSnapshot> {
    let session = guard.sessions.get(&session_id)?;
    if session.stage != Stage::Game {
        return None;
    }
    let account = session.account.clone()?;
    let index = session.char_index?;
    let character = guard.accounts.get(&account)?
        .characters.iter().find(|c| c.index == index)?;
    Some(CasterSnapshot {
        session_id,
        object_id: session.object_id,
        account,
        char_index: index,
        x: character.x,
        y: character.y,
        direction: character.direction,
        map: character.map.clone(),
        level: character.level,
        hp: character.hp,
        mp: character.mp,
    })
}

fn target_position(guard: &RuntimeState, target: MagicTargetRef) -> Option<(String, i32, i32)> {
    match target {
        MagicTargetRef::Monster(id) => {
            let monster = guard.world.monsters.get(&id)?;
            Some((guard.current_map.clone(), monster.x, monster.y))
        }
        MagicTargetRef::Player(sid) => {
            let character = get_character(guard, sid)?;
            Some((character.map.clone(), character.x, character.y))
        }
    }
}

/// C# `MapObject.FindObject(targetID, 10)`（`MapObject.cs:395`）：以 `targetID == ObjectID`
/// 判定自己，否则在当前地图 10 格（切比雪夫距离）内查找玩家或怪物。
fn resolve_target_id(
    guard: &RuntimeState,
    session_id: u64,
    self_object_id: u32,
    target_id: u32,
) -> Option<MagicTargetRef> {
    if target_id == 0 {
        return None;
    }
    if target_id == self_object_id {
        return Some(MagicTargetRef::Player(session_id));
    }
    let caster = get_character(guard, session_id)?;
    if let Some(monster) = guard.world.monsters.get(&target_id) {
        if max_distance(caster.x, caster.y, monster.x, monster.y) <= FIND_TARGET_DIST {
            return Some(MagicTargetRef::Monster(target_id));
        }
    }
    for session in guard.sessions.values() {
        if session.stage != Stage::Game || !session.world_ready || session.id == session_id {
            continue;
        }
        if session.object_id != target_id {
            continue;
        }
        let Some(account) = session.account.as_ref() else { continue };
        let Some(index) = session.char_index else { continue };
        let Some(other) = guard.accounts.get(account)
            .and_then(|a| a.characters.iter().find(|c| c.index == index))
        else { continue };
        if other.map == caster.map
            && max_distance(caster.x, caster.y, other.x, other.y) <= FIND_TARGET_DIST
        {
            return Some(MagicTargetRef::Player(session.id));
        }
    }
    None
}

/// C# `MapObject.IsAttackTarget` 包装 + `MonsterObject.IsAttackTarget(HumanObject)`
/// （`MapObject.cs:440`、`MonsterObject.cs:2559`）。
fn monster_is_attack_target(guard: &RuntimeState, caster_sid: u64, monster_id: u32) -> bool {
    let Some(monster) = guard.world.monsters.get(&monster_id) else { return false };
    if monster.hp <= 0 {
        return false;
    }
    let Some(caster) = get_character(guard, caster_sid) else { return false };
    let map = guard.current_map.clone();
    // MapObject.IsAttackTarget：训练假人（AI 56）可在安全区被攻击，其余安全区互不可攻。
    if monster.ai != 56
        && (pk::in_safe_zone(guard, &map, monster.x, monster.y)
            || pk::in_safe_zone(guard, &map, caster.x, caster.y))
    {
        return false;
    }
    // Master == null：普通怪一律可被攻击（Dead 已在上方拦截）。
    if !monster.is_pet || monster.owner_session.is_none() {
        return true;
    }
    let owner = monster.owner_session.unwrap();
    if owner == caster_sid {
        return caster.a_mode == pk::attack_mode::ALL;
    }
    match caster.a_mode {
        pk::attack_mode::PEACE => false,
        pk::attack_mode::ALL => true,
        _ => pk::is_attack_target(guard, caster_sid, owner),
    }
}

fn is_attack_target(guard: &RuntimeState, caster_sid: u64, target: MagicTargetRef) -> bool {
    match target {
        MagicTargetRef::Monster(id) => monster_is_attack_target(guard, caster_sid, id),
        MagicTargetRef::Player(sid) => pk::is_attack_target(guard, caster_sid, sid),
    }
}

/// C# `IsFriendlyTarget`（`PlayerObject.cs:5329` / `5347`）。
fn is_friendly_target(guard: &RuntimeState, caster_sid: u64, target: MagicTargetRef) -> bool {
    match target {
        MagicTargetRef::Player(sid) => pk::is_friendly_target(guard, sid, caster_sid),
        MagicTargetRef::Monster(id) => {
            let Some(monster) = guard.world.monsters.get(&id) else { return false };
            let Some(owner) = monster.owner_session else { return false };
            pk::is_friendly_target(guard, owner, caster_sid)
        }
    }
}

fn nearby_other_sessions(
    guard: &RuntimeState,
    session_id: u64,
    map: &str,
    x: i32,
    y: i32,
) -> Vec<u64> {
    let mut out = Vec::new();
    for session in guard.sessions.values() {
        if session.id == session_id || session.stage != Stage::Game || !session.world_ready {
            continue;
        }
        let Some(account) = session.account.as_ref() else { continue };
        let Some(index) = session.char_index else { continue };
        let Some(character) = guard.accounts.get(account)
            .and_then(|a| a.characters.iter().find(|c| c.index == index))
        else { continue };
        if character.map == map
            && (character.x - x).abs() <= DATA_RANGE
            && (character.y - y).abs() <= DATA_RANGE
        {
            out.push(session.id);
        }
    }
    out
}

/// 发送已收集的定向包（先放锁再发，避免持锁二次加锁）。
fn deliver_direct(state: &SharedState, direct: Vec<(u64, ServerMessage)>) {
    if direct.is_empty() {
        return;
    }
    if let Ok(guard) = state.lock() {
        for (sid, message) in direct {
            if let Some(session) = guard.sessions.get(&sid) {
                let _ = session.tx.send(message.encode());
            }
        }
    }
}

/// 客户端 `C.Magic`(58) 入口（`MirConnection.Magic`：`MirConnection.cs:2140`）。
#[allow(clippy::too_many_arguments)]
pub fn cast_magic(
    state: &SharedState,
    logs: &SharedLog,
    session_id: u64,
    req: CastRequest,
) {
    let mut direct: Vec<(u64, ServerMessage)> = Vec::new();
    let mut broadcast: Vec<ServerMessage> = Vec::new();
    let mut log_lines: Vec<String> = Vec::new();
    {
        let mut guard = match state.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        if let Some(map) = guard.character_map(session_id) {
            guard.activate_world(&map);
        }
        let Some(snap) = snapshot_caster(&guard, session_id) else { return };
        // MirConnection.Magic：`if (actor.Dead) return;`（不排队、不回包）。
        let dead = character_mut(&mut guard, &snap.account, snap.char_index)
            .map(|c| c.dead)
            .unwrap_or(true);
        if dead {
            return;
        }
        // MirConnection.Magic：动作/施法锁定期间进入 `_retryList`，解锁后的 tick 重新处理。
        let now = guard.time_ms;
        let (action_time, spell_time) = character_mut(&mut guard, &snap.account, snap.char_index)
            .map(|c| (c.action_time_ms, c.spell_time_ms))
            .unwrap_or((u64::MAX, u64::MAX));
        if action_time > now || spell_time > now {
            guard.retry_casts.push(RetryCast {
                session_id,
                spell: req.spell,
                direction: req.direction,
                target_id: req.target_id,
                x: req.x,
                y: req.y,
                spell_target_lock: req.spell_target_lock,
            });
            return;
        }
        attempt_cast(
            &mut guard, session_id, req, &mut direct, &mut broadcast, &mut log_lines,
        );
    }
    deliver_direct(state, direct);
    if !broadcast.is_empty() {
        if let Ok(mut guard) = state.lock() {
            world::broadcast_locked(&mut guard, broadcast, None);
        }
    }
    for line in log_lines {
        push_log(logs, line);
    }
}

/// 客户端 `C.MagicKey`(57)：`MirConnection.MagicKey`（`MirConnection.cs:2116`）。
/// `Key`/`OldKey` 超过 16 视为英雄技能键（英雄系统未实现，直接忽略）；其余按 C# 更新
/// 本角色技能栏绑定：`Spell` 匹配的技能设为 `Key`，其他占用 `Key` 的技能清为 0。
pub fn set_magic_key(state: &SharedState, session_id: u64, spell: u8, key: u8, old_key: u8) {
    let mut guard = match state.lock() {
        Ok(g) => g,
        Err(_) => return,
    };
    if key > 16 || old_key > 16 {
        return;
    }
    let Some(snap) = snapshot_caster(&guard, session_id) else { return };
    {
        let Some(character) = character_mut(&mut guard, &snap.account, snap.char_index) else { return };
        for magic in character.magics.iter_mut() {
            if magic.spell != spell {
                if magic.key == key {
                    magic.key = 0;
                }
                continue;
            }
            magic.key = key;
        }
    }
    guard.save();
}

/// 执行一次施法（`CanCast` → 学会/射程 → 时间锁定 → 冷却 → 蓝耗 → 分技能分支 → 发包）。
#[allow(clippy::too_many_arguments)]
fn attempt_cast(
    guard: &mut RuntimeState,
    session_id: u64,
    req: CastRequest,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
    logs: &mut Vec<String>,
) {
    let now = guard.time_ms;
    let Some(snap) = snapshot_caster(guard, session_id) else { return };
    let user_location = ServerMessage::UserLocation {
        x: snap.x, y: snap.y, direction: snap.direction,
    };
    // CanCast：Dead / ActionTime / SpellTime 已由入口与重试队列保证；玩家麻痹/冰冻/眩晕
    // 状态尚未建模（见 DOC/UNFINISHED.md），Mount.CanAttack / Fishing 无对应系统。
    let Some(magic) = snap_magic(guard, &snap, req.spell) else {
        direct.push((session_id, user_location));
        return;
    };
    let Some(info) = guard.entities.magics.get(&req.spell).cloned() else {
        direct.push((session_id, user_location));
        return;
    };

    // `if ((location.X != 0) && (location.Y != 0) && magic.Info.Range != 0 && !InRange(...)) return;`
    if req.x != 0 && req.y != 0 && info.range != 0
        && !in_range(snap.x, snap.y, req.x, req.y, info.range as i32)
    {
        return;
    }

    // AttackTime / SpellTime / ActionTime 在延迟与蓝耗校验之前写入（C# 顺序）。
    let new_attack_time = now + MOVE_DELAY;
    let new_spell_time = now + SPELL_DELAY;
    if let Some(character) = character_mut(guard, &snap.account, snap.char_index) {
        character.attack_time_ms = new_attack_time;
        character.spell_time_ms = new_spell_time;
        if req.spell != spell::SHOULDER_DASH {
            character.action_time_ms = now + MOVE_DELAY;
        }
    }

    let delay = info.delay as i64 - magic.level as i64 * info.delay_reduction as i64;
    // C# `UserMagic.CastTime` 默认 0，但 C# `Envir.Time` 为进程启动以来的毫秒数（远大于默认延迟），
    // 因此「从未施放」不会触发冷却。Rust `time_ms` 从 0 起算，用 0 表示从未施放并跳过冷却判定。
    if magic.cast_time_ms != 0 && (now as i64) < magic.cast_time_ms + delay {
        direct.push((session_id, user_location));
        return;
    }

    let stats = {
        let Some(character) = get_character(guard, session_id) else { return };
        guard.derived_stats(character)
    };
    let cost = magic_cost(&info, magic.level, req.spell, &stats);
    if cost > snap.mp {
        direct.push((session_id, user_location));
        return;
    }

    // `RegenTime = Envir.Time + RegenDelay`（被动回血/回蓝不在本阶段，略）。
    let mp_after = (snap.mp - cost).max(0);
    if let Some(character) = character_mut(guard, &snap.account, snap.char_index) {
        character.mp = mp_after;
        character.direction = req.direction % 8;
    }
    // `ChangeMP(-cost)`：amount == 0 时不发包。
    if cost != 0 {
        direct.push((session_id, ServerMessage::HealthChanged { hp: snap.hp, mp: mp_after }));
    }
    if !matches!(req.spell, spell::SHOULDER_DASH | spell::BACK_STEP | spell::FLASH_DASH) {
        direct.push((session_id, ServerMessage::UserLocation {
            x: snap.x, y: snap.y, direction: req.direction % 8,
        }));
    }

    // 目标解析：`targetID == ObjectID` → 自己；否则 FindObject(targetID, 10)。
    let mut target_id = req.target_id;
    let target = resolve_target_id(guard, session_id, snap.object_id, target_id);
    let target = match target {
        Some(t @ MagicTargetRef::Monster(_)) | Some(t @ MagicTargetRef::Player(_)) => Some(t),
        None => None,
    };

    let mut cast = true;
    let level = magic.level;

    match req.spell {
        spell::FIREBALL | spell::GREAT_FIREBALL => {
            // Fireball(target, magic)：目标非法或不可飞行 → targetID = 0（cast 仍为 true）。
            match build_single_damage(
                guard, &snap, &info, level, &stats, target,
                DamageKind::Fireball,
            ) {
                Some(pending) => guard.pending_magic.push(pending),
                None => target_id = 0,
            }
        }
        spell::THUNDERBOLT => {
            if let Some(t) = target {
                if is_attack_target(guard, session_id, t) {
                    if let Some(pending) = build_single_damage(
                        guard, &snap, &info, level, &stats, Some(t), DamageKind::ThunderBolt,
                    ) {
                        guard.pending_magic.push(pending);
                    }
                }
            }
        }
        spell::FLAME_DISRUPTOR => {
            if let Some(t) = target {
                if is_attack_target(guard, session_id, t) {
                    if let Some(pending) = build_single_damage(
                        guard, &snap, &info, level, &stats, Some(t), DamageKind::FlameDisruptor,
                    ) {
                        guard.pending_magic.push(pending);
                    }
                }
            }
        }
        spell::SOUL_FIREBALL => {
            // SoulFireball(target, magic, out cast)：
            // 无护身符 → cast = false、targetID = 0；有护身符但目标非法 → cast = true、targetID = 0、不扣符。
            match find_amulet(guard, &snap) {
                None => {
                    cast = false;
                    target_id = 0;
                }
                Some((pos, uid)) => {
                    cast = true;
                    match build_single_damage(
                        guard, &snap, &info, level, &stats, target, DamageKind::SoulFireBall,
                    ) {
                        Some(pending) => {
                            guard.pending_magic.push(pending);
                            consume_amulet(guard, &snap, pos, uid, direct);
                        }
                        None => target_id = 0,
                    }
                }
            }
        }
        spell::HEALING => {
            // `if (target == null) { target = DefaultMagicTarget; targetID = ObjectID; }`
            let heal_target = match target {
                Some(t) => t,
                None => {
                    target_id = snap.object_id;
                    MagicTargetRef::Player(session_id)
                }
            };
            if is_friendly_target(guard, session_id, heal_target) {
                if let Some((map, _tx, _ty)) = target_position(guard, heal_target) {
                    if map == snap.map {
                        let max_luck = guard.max_luck;
                        let base = get_attack_power(
                            guard, stats.min_sc, stats.max_sc, stats.luck,
                        ) * 2;
                        let _ = max_luck;
                        let health = magic_damage(guard, &info, level, base) + snap.level as i32;
                        guard.pending_magic.push(PendingMagic {
                            due_ms: now + 500,
                            caster_session: session_id,
                            caster_account: snap.account.clone(),
                            caster_index: snap.char_index,
                            caster_object_id: snap.object_id,
                            spell: req.spell,
                            level,
                            kind: PendingMagicKind::Heal { target: heal_target, amount: health },
                        });
                    }
                }
            }
        }
        _ => {
            // 未对齐技能：保留既有纵切近似实现（已在 UNFINISHED 报备）。
            let legacy_log = legacy_effect(
                guard, &snap, &info, req.spell, level, target_id, req.direction % 8,
                stats, target, direct, broadcast, logs,
            );
            if let Some(line) = legacy_log {
                logs.push(line);
            }
        }
    }

    // `if (spell == Spell.FlameField) SpellTime = Envir.Time + 2500;`（成功走到分支后生效）。
    if cast && req.spell == spell::FLAME_FIELD {
        if let Some(character) = character_mut(guard, &snap.account, snap.char_index) {
            character.spell_time_ms = now + FLAME_FIELD_SPELL_DELAY;
        }
    }

    // `if (cast) magic.CastTime = Envir.Time;`
    if cast {
        if let Some(character) = character_mut(guard, &snap.account, snap.char_index) {
            if let Some(m) = character.magics.iter_mut().find(|m| m.spell == req.spell) {
                m.cast_time_ms = now as i64;
            }
        }
    }

    // 回包：本人 `S.Magic`，同图 DataRange 内其他玩家 `S.ObjectMagic`（MapObject.Broadcast 排除自己）。
    direct.push((session_id, ServerMessage::Magic {
        spell: req.spell,
        target_id: target_id as u32,
        x: req.x,
        y: req.y,
        cast,
        level,
        secondary_target_ids: Vec::new(),
    }));
    let object_magic = ServerMessage::ObjectMagic {
        object_id: snap.object_id,
        x: snap.x,
        y: snap.y,
        direction: req.direction % 8,
        spell: req.spell,
        target_id: target_id as u32,
        target_x: req.x,
        target_y: req.y,
        cast,
        level,
        self_broadcast: false,
        secondary_target_ids: Vec::new(),
    };
    for sid in nearby_other_sessions(guard, session_id, &snap.map, snap.x, snap.y) {
        direct.push((sid, object_magic.clone()));
    }
}

fn snap_magic(guard: &RuntimeState, snap: &CasterSnapshot, spell: u8) -> Option<CharacterMagic> {
    guard.accounts.get(&snap.account)?
        .characters.iter().find(|c| c.index == snap.char_index)?
        .magics.iter().find(|m| m.spell == spell).cloned()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DamageKind {
    Fireball,
    ThunderBolt,
    FlameDisruptor,
    SoulFireBall,
}

/// C# `Fireball` / `ThunderBolt` / `FlameDisruptor` / `SoulFireball` 的延时动作构造。
/// 返回 `None` 表示目标非法（调用方按各技能规则把 `targetID` 置 0）。
fn build_single_damage(
    guard: &mut RuntimeState,
    snap: &CasterSnapshot,
    info: &MagicInfo,
    level: u8,
    stats: &CharacterDerived,
    target: Option<MagicTargetRef>,
    kind: DamageKind,
) -> Option<PendingMagic> {
    let target = target?;
    if !is_attack_target(guard, snap.session_id, target) {
        return None;
    }
    let (map, tx, ty) = target_position(guard, target)?;
    if map != snap.map {
        return None;
    }
    // Fireball / SoulFireball 需要 CanFly；ThunderBolt / FlameDisruptor 不检查飞行路径。
    if matches!(kind, DamageKind::Fireball | DamageKind::SoulFireBall)
        && !can_fly(guard, snap.x, snap.y, tx, ty)
    {
        return None;
    }
    let (min_power, max_power) = match kind {
        DamageKind::SoulFireBall => (stats.min_sc, stats.max_sc),
        _ => (stats.min_mc, stats.max_mc),
    };
    let base = get_attack_power(guard, min_power, max_power, stats.luck);
    let mut damage = magic_damage(guard, info, level, base);
    match kind {
        DamageKind::ThunderBolt => {
            let undead = matches!(target, MagicTargetRef::Monster(id)
                if guard.world.monsters.get(&id).map(|m| m.undead).unwrap_or(false));
            if undead {
                damage = (damage as f32 * 1.5) as i32;
            }
        }
        DamageKind::FlameDisruptor => {
            let undead = matches!(target, MagicTargetRef::Monster(id)
                if guard.world.monsters.get(&id).map(|m| m.undead).unwrap_or(false));
            if !undead {
                damage = (damage as f32 * 1.5) as i32;
            }
        }
        _ => {}
    }
    let delay = match kind {
        DamageKind::Fireball | DamageKind::SoulFireBall => {
            max_distance(snap.x, snap.y, tx, ty) as u64 * 50 + 500
        }
        _ => 500,
    };
    Some(PendingMagic {
        due_ms: guard.time_ms + delay,
        caster_session: snap.session_id,
        caster_account: snap.account.clone(),
        caster_index: snap.char_index,
        caster_object_id: snap.object_id,
        spell: match kind {
            DamageKind::Fireball => spell::FIREBALL,
            DamageKind::ThunderBolt => spell::THUNDERBOLT,
            DamageKind::FlameDisruptor => spell::FLAME_DISRUPTOR,
            DamageKind::SoulFireBall => spell::SOUL_FIREBALL,
        },
        level,
        kind: PendingMagicKind::SingleDamage {
            target,
            target_x: tx,
            target_y: ty,
            damage,
        },
    })
}

/// C# `HumanObject.GetAmulet(1)`（`HumanObject.cs:6960`）：遍历 `Info.Equipment` 的 14 个
/// 装备槽（护身符可放槽 9 或右手镯槽 6），找 `Type == Amulet(8)` 且 `Shape == 0`、数量足够的护身符。
/// 返回 `(装备槽下标, unique_id)`。
fn find_amulet(guard: &RuntimeState, snap: &CasterSnapshot) -> Option<(usize, u64)> {
    let character = guard.accounts.get(&snap.account)?
        .characters.iter().find(|c| c.index == snap.char_index)?;
    for (pos, slot) in character.equipment.iter().enumerate() {
        let Some(item) = slot.as_ref() else { continue };
        let Some(info) = guard.entities.items.get(&item.item_index) else { continue };
        if info.kind == 8 && info.shape == 0 && item.count >= 1 {
            return Some((pos, item.unique_id));
        }
    }
    None
}

/// C# `HumanObject.ConsumeItem(item, 1)`（`HumanObject.cs:1377`）：数量减 1，回 `S.DeleteItem`；
/// 归零时清空所在装备/背包槽位。
fn consume_amulet(
    guard: &mut RuntimeState,
    snap: &CasterSnapshot,
    pos: usize,
    unique_id: u64,
    direct: &mut Vec<(u64, ServerMessage)>,
) {
    if let Some(character) = character_mut(guard, &snap.account, snap.char_index) {
        if let Some(slot) = character.equipment.get_mut(pos) {
            let remove = slot.as_ref().map(|it| it.count <= 1).unwrap_or(false);
            if remove {
                *slot = None;
            } else if let Some(item) = slot.as_mut() {
                item.count -= 1;
            }
        }
    }
    direct.push((snap.session_id, ServerMessage::DeleteItem { unique_id, count: 1 }));
}

/// C# `HumanObject.LevelMagic`（`HumanObject.cs:7035`）：返回需要发给施法者的包。
pub fn level_magic_msgs(
    guard: &mut RuntimeState,
    account: &str,
    index: i32,
    object_id: u32,
    spell: u8,
) -> Vec<ServerMessage> {
    let roll = (next_int(guard, 3) + 1) as u16;
    let Some(info) = guard.entities.magics.get(&spell).cloned() else {
        return Vec::new();
    };
    let Some(character) = guard.accounts.get_mut(account)
        .and_then(|a| a.characters.iter_mut().find(|c| c.index == index))
    else {
        return Vec::new();
    };
    let char_level = character.level;
    let Some(magic) = character.magics.iter_mut().find(|m| m.spell == spell) else {
        return Vec::new();
    };
    let old_level = magic.level;
    // C#：`byte exp = Random.Next(3)+1;` → 师徒/组队加成 → `exp *= Math.Min(255, SkillGainMultiplier)`；
    // SkillGainMultiplier 尚未建模（恒 1）；角色满级（ushort.MaxValue）时 exp = 255。
    let mut exp: u16 = roll;
    if char_level == u16::MAX {
        exp = 255;
    }
    match magic.level {
        0 => {
            if char_level < info.level1 as u16 {
                return Vec::new();
            }
            magic.experience = magic.experience.wrapping_add(exp);
            if magic.experience >= info.need1 {
                magic.level = 1;
                magic.experience = magic.experience.wrapping_sub(info.need1);
            }
        }
        1 => {
            if char_level < info.level2 as u16 {
                return Vec::new();
            }
            magic.experience = magic.experience.wrapping_add(exp);
            if magic.experience >= info.need2 {
                magic.level = 2;
                magic.experience = magic.experience.wrapping_sub(info.need2);
            }
        }
        2 => {
            if char_level < info.level3 as u16 {
                return Vec::new();
            }
            magic.experience = magic.experience.wrapping_add(exp);
            if magic.experience >= info.need3 {
                magic.level = 3;
                magic.experience = 0;
            }
        }
        _ => return Vec::new(),
    }

    let mut messages = Vec::new();
    if old_level != magic.level {
        let delay = info.delay as i64 - magic.level as i64 * info.delay_reduction as i64;
        messages.push(ServerMessage::MagicDelay {
            object_id,
            spell: magic.spell,
            delay,
        });
    }
    messages.push(ServerMessage::MagicLeveled {
        object_id,
        spell: magic.spell,
        level: magic.level,
        experience: magic.experience,
    });
    messages
}

fn grant_level(
    guard: &mut RuntimeState,
    account: &str,
    index: i32,
    object_id: u32,
    session_id: u64,
    spell: u8,
    direct: &mut Vec<(u64, ServerMessage)>,
) {
    for message in level_magic_msgs(guard, account, index, object_id, spell) {
        direct.push((session_id, message));
    }
}

/// 世界 tick 中处理：施法重试队列、延时魔法到期结算、`HealAmount` 延时治疗。
/// 由 `world::tick_active` 持锁调用，只处理 `guard.current_map` 上的会话。
pub fn process_world_tick(
    guard: &mut RuntimeState,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
    logs: &mut Vec<String>,
) {
    let now = guard.time_ms;
    let current_map = guard.current_map.clone();

    // 1. 重试队列（C# `MirConnection.Process` 把 `_retryList` 倒回接收队列，Magic 重新判定）。
    let mut retry_keep = Vec::new();
    let mut retry_ready = Vec::new();
    for entry in std::mem::take(&mut guard.retry_casts) {
        let alive = guard.sessions.get(&entry.session_id)
            .map(|s| s.stage == Stage::Game)
            .unwrap_or(false);
        if !alive {
            continue;
        }
        let map = guard.character_map(entry.session_id);
        if map.as_deref() != Some(current_map.as_str()) {
            retry_keep.push(entry);
            continue;
        }
        let (action_time, spell_time) = snapshot_caster(guard, entry.session_id)
            .and_then(|snap| {
                guard.accounts.get(&snap.account)
                    .and_then(|a| a.characters.iter().find(|c| c.index == snap.char_index))
                    .map(|c| (c.action_time_ms, c.spell_time_ms))
            })
            .unwrap_or((u64::MAX, u64::MAX));
        if action_time <= now && spell_time <= now {
            retry_ready.push(entry);
        } else {
            retry_keep.push(entry);
        }
    }
    guard.retry_casts = retry_keep;
    for entry in retry_ready {
        let req = CastRequest {
            spell: entry.spell,
            direction: entry.direction,
            target_id: entry.target_id,
            x: entry.x,
            y: entry.y,
            spell_target_lock: entry.spell_target_lock,
        };
        attempt_cast(guard, entry.session_id, req, direct, broadcast, logs);
    }

    // 2. 延时魔法到期（C# 各角色 ActionList 的 DelayedType.Magic）。
    let mut pending_keep = Vec::new();
    let mut due = Vec::new();
    for pending in std::mem::take(&mut guard.pending_magic) {
        if pending.due_ms > now {
            pending_keep.push(pending);
            continue;
        }
        let alive = guard.sessions.get(&pending.caster_session)
            .map(|s| s.stage == Stage::Game)
            .unwrap_or(false);
        if !alive {
            continue;
        }
        let map = guard.character_map(pending.caster_session);
        if map.as_deref() != Some(current_map.as_str()) {
            pending_keep.push(pending);
            continue;
        }
        due.push(pending);
    }
    guard.pending_magic = pending_keep;
    due.sort_by_key(|p| p.due_ms);
    for pending in due {
        complete_magic(guard, &pending, direct, broadcast, logs);
    }

    // 3. 延时治疗 `HealAmount` 结算（C# `HumanObject.Process`，`HumanObject.cs:625`）。
    process_heal_regen(guard, &current_map, direct);
}

/// C# `HumanObject.CompleteMagic` 中已对齐的分支（`HumanObject.cs:5995-6075,6118-6131`）。
fn complete_magic(
    guard: &mut RuntimeState,
    pending: &PendingMagic,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
    logs: &mut Vec<String>,
) {
    match &pending.kind {
        PendingMagicKind::SingleDamage { target, target_x, target_y, damage } => {
            let applied = match *target {
                MagicTargetRef::Monster(id) => apply_magic_damage_monster(
                    guard, pending, id, *target_x, *target_y, *damage, direct, broadcast, logs,
                ),
                MagicTargetRef::Player(sid) => apply_magic_damage_player(
                    guard, pending, sid, *target_x, *target_y, *damage, direct, broadcast, logs,
                ),
            };
            if applied > 0 {
                grant_level(
                    guard, &pending.caster_account, pending.caster_index,
                    pending.caster_object_id, pending.caster_session, pending.spell, direct,
                );
            }
        }
        PendingMagicKind::Heal { target, amount } => {
            let MagicTargetRef::Player(tid) = *target else { return };
            // target == null || !IsFriendlyTarget || target.CurrentMap != CurrentMap || target.Node == null
            let Some(caster_map) = guard.character_map(pending.caster_session) else { return };
            let Some(character) = get_character(guard, tid) else { return };
            if character.map != caster_map || !is_friendly_target(guard, pending.caster_session, *target) {
                return;
            }
            let max_hp = guard.derived_stats(character).max_hp;
            if character.hp >= max_hp {
                return;
            }
            // 目标与施法者可能是不同账号；用会话重新定位目标角色并累加 HealAmount。
            if let Some(target_char) = character_mut_by_session(guard, tid) {
                let add = (*amount).clamp(0, u16::MAX as i32) as u16;
                // C#：`(ushort)Math.Min(ushort.MaxValue, target.HealAmount + value)`
                target_char.heal_amount = target_char.heal_amount.saturating_add(add);
            }
            grant_level(
                guard, &pending.caster_account, pending.caster_index,
                pending.caster_object_id, pending.caster_session, pending.spell, direct,
            );
        }
    }
}

fn character_mut_by_session<'a>(
    guard: &'a mut RuntimeState,
    session_id: u64,
) -> Option<&'a mut Character> {
    let (account, index) = {
        let session = guard.sessions.get(&session_id)?;
        (session.account.clone()?, session.char_index?)
    };
    character_mut(guard, &account, index)
}

/// C# `MapObject.GetArmour(DefenceType.MAC)`（`MapObject.cs:506`）：
/// `Random.Next(MagicResistWeight) < MagicResist` → Miss（返回 `None`），否则返回 `MAC` 防御值。
fn mac_armour(
    guard: &mut RuntimeState,
    magic_resist: i32,
    min_mac: i32,
    max_mac: i32,
) -> Option<i32> {
    let weight = guard.magic_resist_weight.max(1);
    if next_int(guard, weight) < magic_resist {
        return None;
    }
    Some(get_defence_power(guard, min_mac, max_mac))
}

/// C# 暴击结算（`MonsterObject.cs:2726` / `HumanObject.cs:7278`）：
/// `Random.Next(100) < CriticalRate * CriticalRateWeight` 时，
/// `damage += floor(damage * ((CriticalDamage / CriticalDamageWeight) * 10))`。
fn roll_critical(guard: &mut RuntimeState, crit: i32, crit_damage: i32, damage: i32) -> (i32, bool) {
    let rate_weight = guard.critical_rate_weight;
    let damage_weight = guard.critical_damage_weight.max(1);
    if rate_weight <= 0 || crit <= 0 || next_int(guard, 100) >= crit * rate_weight {
        return (damage, false);
    }
    let bonus = (damage as f64 * ((crit_damage as f64 / damage_weight as f64) * 10.0)).floor() as i64;
    (((damage as i64 + bonus).min(i32::MAX as i64)) as i32, true)
}

/// `target.Attacked(this, damage, DefenceType.MAC, false)` → `MonsterObject.Attacked`。
/// 返回实际伤害（`damage - armour`，0 表示 Miss/被吸收）。
#[allow(clippy::too_many_arguments)]
fn apply_magic_damage_monster(
    guard: &mut RuntimeState,
    pending: &PendingMagic,
    monster_id: u32,
    target_x: i32,
    target_y: i32,
    damage: i32,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
    logs: &mut Vec<String>,
) -> i32 {
    let Some(monster) = guard.world.monsters.get(&monster_id) else { return 0 };
    if monster.hp <= 0 {
        return 0;
    }
    // `target == null || !IsAttackTarget(this) || target.CurrentMap != CurrentMap || target.Node == null
    //  || !InRange(target.CurrentLocation, targetLocation, 2)`
    let (mx, my, mdir) = (monster.x, monster.y, monster.direction);
    if !in_range(mx, my, target_x, target_y, 2) {
        return 0;
    }
    if !monster_is_attack_target(guard, pending.caster_session, monster_id) {
        return 0;
    }
    let Some(caster) = get_character(guard, pending.caster_session) else { return 0 };
    let caster_stats = guard.derived_stats(caster);

    // GetArmour(DefenceType.MAC)：先魔法躲避，再取 MAC 防御。
    let (magic_resist, min_mac, max_mac) = guard.world.monsters.get(&monster_id)
        .map(|m| (m.magic_resist, m.min_mac, m.max_mac)).unwrap_or((0, 0, 0));
    let Some(armour) = mac_armour(guard, magic_resist, min_mac, max_mac) else {
        broadcast.push(ServerMessage::DamageIndicator { damage: 0, kind: 1, object_id: monster_id });
        return 0;
    };
    if armour >= damage {
        broadcast.push(ServerMessage::DamageIndicator { damage: 0, kind: 1, object_id: monster_id });
        return 0;
    }

    // 暴击：`Random.Next(100) < CriticalRate * CriticalRateWeight`
    let (final_damage, _critical) = roll_critical(
        guard, caster_stats.crit, caster_stats.crit_damage, damage,
    );
    // C# 另广播 `S.ObjectEffect{Effect = SpellEffect.Critical}`；协议尚未接入（见 UNFINISHED）。

    let dealt = final_damage - armour;
    let (name, exp, level, rarity, max_hp, hp_after, dead) = {
        let Some(monster) = guard.world.monsters.get_mut(&monster_id) else { return 0 };
        monster.hp -= dealt;
        (
            monster.name.clone(),
            monster.exp,
            monster.level,
            monster.rarity,
            monster.max_hp,
            monster.hp,
            monster.hp <= 0,
        )
    };

    broadcast.push(ServerMessage::ObjectStruck {
        object_id: monster_id,
        attacker_id: pending.caster_object_id,
        x: mx,
        y: my,
        direction: mdir,
    });
    broadcast.push(ServerMessage::DamageIndicator { damage: dealt, kind: 0, object_id: monster_id });
    if dead {
        world::remove_monster(guard, monster_id);
        broadcast.push(ServerMessage::ObjectDied {
            object_id: monster_id, x: mx, y: my, direction: mdir, kind: 0,
        });
        broadcast.push(ServerMessage::ObjectRemove { object_id: monster_id });
        crate::items::roll_drops(
            guard, &name, mx, my, caster_stats.luck, level, rarity, broadcast,
        );
        let outcome = crate::items::grant_exp(
            guard, &pending.caster_account, pending.caster_index,
            pending.caster_object_id, exp,
        );
        for message in outcome.messages {
            direct.push((pending.caster_session, message));
        }
        broadcast.extend(outcome.broadcast);
        logs.push(format!("[技能] 击杀 {name}"));
    } else {
        broadcast.push(ServerMessage::ObjectHealth {
            object_id: monster_id,
            percent: (hp_after * 100 / max_hp.max(1)).clamp(0, 100) as u8,
            expire: 0,
        });
    }
    dealt
}

/// `target.Attacked(this, damage, DefenceType.MAC, false)` → `HumanObject.Attacked`（玩家目标）。
#[allow(clippy::too_many_arguments)]
fn apply_magic_damage_player(
    guard: &mut RuntimeState,
    pending: &PendingMagic,
    victim_sid: u64,
    target_x: i32,
    target_y: i32,
    damage: i32,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
    logs: &mut Vec<String>,
) -> i32 {
    let Some(victim) = get_character(guard, victim_sid) else { return 0 };
    if victim.dead || victim.map != pending_map(guard, pending) {
        return 0;
    }
    if !in_range(victim.x, victim.y, target_x, target_y, 2) {
        return 0;
    }
    if !pk::is_attack_target(guard, pending.caster_session, victim_sid) {
        return 0;
    }
    let Some(caster) = get_character(guard, pending.caster_session) else { return 0 };
    if caster.dead {
        return 0;
    }
    let caster_stats = guard.derived_stats(caster);
    let victim_stats = guard.derived_stats(victim);
    let victim_oid = guard.sessions.get(&victim_sid).map(|s| s.object_id).unwrap_or(0);
    let (vx, vy, vdir) = (victim.x, victim.y, victim.direction);

    // GetArmour(DefenceType.MAC)
    let Some(armour) = mac_armour(
        guard, victim_stats.magic_resist, victim_stats.min_mac, victim_stats.max_mac,
    ) else {
        broadcast.push(ServerMessage::DamageIndicator { damage: 0, kind: 1, object_id: victim_oid });
        return 0;
    };
    if armour >= damage {
        broadcast.push(ServerMessage::DamageIndicator { damage: 0, kind: 1, object_id: victim_oid });
        return 0;
    }
    let (final_damage, _critical) = roll_critical(
        guard, caster_stats.crit, caster_stats.crit_damage, damage,
    );
    let dealt = final_damage - armour;

    // PK / 棕名 / LastHitter（C# HumanObject.Attacked:7331 与 pk.rs 共用）。
    let old_colour = pk::on_player_hit(
        guard, pending.caster_session, victim_sid, direct, broadcast,
    );
    broadcast.push(ServerMessage::ObjectStruck {
        object_id: victim_oid,
        attacker_id: pending.caster_object_id,
        x: vx,
        y: vy,
        direction: vdir,
    });
    broadcast.push(ServerMessage::DamageIndicator { damage: dealt, kind: 0, object_id: victim_oid });

    let (victim_account, victim_index) = {
        let Some(session) = guard.sessions.get(&victim_sid) else { return 0 };
        match (session.account.clone(), session.char_index) {
            (Some(a), Some(i)) => (a, i),
            _ => return 0,
        }
    };
    let mut died = false;
    if let Some(character) = character_mut(guard, &victim_account, victim_index) {
        character.hp -= dealt;
        died = character.hp <= 0;
        if !died {
            direct.push((victim_sid, ServerMessage::HealthChanged {
                hp: character.hp, mp: character.mp,
            }));
        }
    }
    if died {
        pk::handle_player_death(
            guard, victim_sid, direct, broadcast, logs,
        );
    } else if let Some((message, stats_msg)) =
        crate::items::damage_armour(guard, &victim_account, victim_index)
    {
        direct.push((victim_sid, message));
        if let Some(stats_msg) = stats_msg {
            direct.push((victim_sid, stats_msg));
        }
    }
    if let Some(old) = old_colour {
        pk::sync_name_colour(guard, pending.caster_session, old, direct, broadcast);
    }
    logs.push("[技能] 命中玩家".to_string());
    dealt
}

fn pending_map(guard: &RuntimeState, pending: &PendingMagic) -> String {
    guard.character_map(pending.caster_session).unwrap_or_default()
}

/// C# `HumanObject.Process` 中 `HealAmount` 延时治疗（`HumanObject.cs:625-640`）：
/// `HealTime` 到点后每次结算 `5 + Level/10 + HealAmount/10`，余量不足则全部结算，
/// 满血清空 `HealAmount`。`ChangeHP` 发 `S.HealthChanged`；治疗飘字（`DamageIndicator`）
/// 暂不广播以免与现有客户端 `DamageIndicator` 扣血逻辑冲突（见 UNFINISHED）。
fn process_heal_regen(
    guard: &mut RuntimeState,
    current_map: &str,
    direct: &mut Vec<(u64, ServerMessage)>,
) {
    let now = guard.time_ms;
    let targets: Vec<(u64, String, i32)> = guard.sessions.values()
        .filter(|s| s.stage == Stage::Game && s.world_ready)
        .filter_map(|s| {
            let account = s.account.clone()?;
            let index = s.char_index?;
            Some((s.id, account, index))
        })
        .collect();
    for (sid, account, index) in targets {
        let Some(character) = guard.accounts.get(&account)
            .and_then(|a| a.characters.iter().find(|c| c.index == index))
        else { continue };
        if character.map != current_map || character.dead {
            continue;
        }
        let max_hp = guard.derived_stats(character).max_hp;
        let (level, hp, mp, old_heal_amount, old_heal_time) = (
            character.level, character.hp, character.mp,
            character.heal_amount, character.heal_time_ms,
        );
        let mut heal_amount = old_heal_amount;
        let mut regen = 0i32;
        let mut new_heal_time = old_heal_time;
        if now > old_heal_time {
            new_heal_time = now + HEAL_DELAY;
            let inc = (level as i32 / 10) + (heal_amount as i32 / 10);
            if heal_amount as i32 > 5 + inc {
                regen = 5 + inc;
                heal_amount = heal_amount.saturating_sub((5 + inc).min(u16::MAX as i32) as u16);
            } else {
                regen = heal_amount as i32;
                heal_amount = 0;
            }
        }
        let new_hp = if regen > 0 { (hp + regen).min(max_hp) } else { hp };
        if new_hp >= max_hp {
            heal_amount = 0;
        }
        if new_heal_time != old_heal_time || heal_amount != old_heal_amount || new_hp != hp {
            if let Some(character) = character_mut(guard, &account, index) {
                character.heal_time_ms = new_heal_time;
                character.heal_amount = heal_amount;
                character.hp = new_hp;
            }
            if new_hp != hp {
                direct.push((sid, ServerMessage::HealthChanged { hp: new_hp, mp }));
            }
        }
    }
}

// ============================================================================
// 未对齐技能的既有纵切实现（逐步被上方逐技能分支替换）。
// ============================================================================

fn legacy_dir_step(direction: u8) -> (i32, i32) {
    const DX: [i32; 8] = [0, 1, 1, 1, 0, -1, -1, -1];
    const DY: [i32; 8] = [-1, -1, 0, 1, 1, 1, 0, -1];
    let d = (direction % 8) as usize;
    (DX[d], DY[d])
}

fn legacy_resolve_target(
    guard: &RuntimeState,
    target_id: u32,
    px: i32,
    py: i32,
    direction: u8,
    range: i32,
) -> Option<u32> {
    if target_id != 0 {
        return guard.world.monsters.get(&target_id)
            .filter(|m| !m.is_pet && !rustcrystal_common::data::is_invulnerable_guard_ai(m.ai))
            .map(|_| target_id);
    }
    let (dx, dy) = legacy_dir_step(direction);
    guard.world.monsters.values()
        .find(|m| !m.is_pet
            && !rustcrystal_common::data::is_invulnerable_guard_ai(m.ai)
            && (m.x - px - dx).abs() <= range && (m.y - py - dy).abs() <= range)
        .map(|m| m.object_id)
}

/// 未对齐技能的既有纵切近似实现（伤害/威力公式与部分分支仍为旧逻辑，见 UNFINISHED）。
#[allow(clippy::too_many_arguments)]
fn legacy_effect(
    guard: &mut RuntimeState,
    snap: &CasterSnapshot,
    info: &MagicInfo,
    spell: u8,
    level: u8,
    target_id: u32,
    direction: u8,
    stats: CharacterDerived,
    _target: Option<MagicTargetRef>,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
    logs: &mut Vec<String>,
) -> Option<String> {
    let effect = info.effect();
    let power = if stats.max_mc > stats.min_mc || stats.max_sc > stats.min_sc {
        let a = if stats.max_mc > stats.min_mc {
            stats.min_mc + next_int(guard, stats.max_mc - stats.min_mc + 1)
        } else { 0 };
        let b = if stats.max_sc > stats.min_sc {
            stats.min_sc + next_int(guard, stats.max_sc - stats.min_sc + 1)
        } else { 0 };
        a + b
    } else {
        stats.min_dc + next_int(guard, (stats.max_dc - stats.min_dc + 1).max(1))
    };
    let damage_base = info.power_min + info.power_add * level as i32
        + info.magic_min + info.magic_add * level as i32;
    let multiplier = info.mult_base + info.mult_add * level as f32;
    let mut damage = ((damage_base + power) as f32 * multiplier.max(0.2)) as i32;
    if damage <= 0 {
        damage = 1 + level as i32;
    }
    let critical = stats.crit > 0 && next_int(guard, 100) < stats.crit;
    if critical {
        damage *= 2;
    }
    let max_hp = stats.max_hp;
    let info_name = info.name.clone();
    let player_name = get_character(guard, snap.session_id)
        .map(|c| c.name.clone())
        .unwrap_or_default();
    let (px, py, object_id) = (snap.x, snap.y, snap.object_id);

    // 旧纵切每次施法即结算熟练度；改用已对齐的 `LevelMagic` 规则（可能不发包/发 MagicDelay）。
    grant_level(guard, &snap.account, snap.char_index, object_id, snap.session_id, spell, direct);

    let mut total_exp = 0u32;
    let mut log_line: Option<String> = None;

    match effect {
        MagicEffect::Heal => {}
        MagicEffect::MassHeal => {
            let heal = (damage + level as i32 * 8).max(20);
            let targets: Vec<(u64, u32, String, i32)> = guard.sessions.values()
                .filter(|s| s.stage == Stage::Game
                    && guard.character_map(s.id).as_deref() == Some(guard.current_map.as_str()))
                .filter_map(|s| {
                    let name = s.account.as_ref()?;
                    let character = guard.accounts.get(name)?
                        .characters.iter().find(|c| Some(c.index) == s.char_index)?;
                    if (character.x - px).abs().max((character.y - py).abs()) <= 8 {
                        s.char_index.map(|idx| (s.id, s.object_id, name.clone(), idx))
                    } else {
                        None
                    }
                })
                .collect();
            for (sid, target_object, name, char_index) in targets {
                let Some(character) = guard.accounts.get_mut(&name)
                    .and_then(|a| a.characters.iter_mut().find(|c| c.index == char_index))
                else { continue };
                character.hp = (character.hp + heal).min(max_hp);
                let status = ServerMessage::HealthChanged { hp: character.hp, mp: character.mp };
                direct.push((sid, status));
                broadcast.push(ServerMessage::StatusEffect {
                    target_id: target_object, effect: 5, duration_secs: 0, value: heal,
                });
            }
            direct.push((snap.session_id, ServerMessage::Chat {
                message: format!("{} 为附近队友恢复 {heal} 点生命", info_name), chat_type: 1,
            }));
            log_line = Some(format!("[技能] {player_name} 施放群体治疗 {info_name}"));
        }
        MagicEffect::Buff => {
            let (kind, value, label) = match spell {
                12 | 43 | 84 | 131 => (1u8, 4i32, "护盾"),
                51 | 77 | 129 => (3, 5, "魔力增益"),
                93 | 95 | 139 | 141 => (2, 4, "迅捷"),
                _ => (2, 3, "战意"),
            };
            let now = Instant::now();
            if let Some(character) = character_mut(guard, &snap.account, snap.char_index) {
                character.buffs.retain(|b| b.kind != kind);
                character.buffs.push(CharacterBuff {
                    kind, until: now + Duration::from_secs(30), value,
                });
            }
            direct.push((snap.session_id, ServerMessage::StatusEffect {
                target_id: object_id, effect: kind, duration_secs: 30, value,
            }));
            direct.push((snap.session_id, ServerMessage::Chat {
                message: format!("{info_name} 生效：{label} +{value}（30 秒）"), chat_type: 1,
            }));
            log_line = Some(format!("[技能] {player_name} 获得增益 {label}"));
        }
        MagicEffect::Debuff => {
            if let Some(tid) = legacy_resolve_target(guard, target_id, px, py, direction, 1) {
                let monster_level = guard.world.monsters.get(&tid).map(|m| m.level).unwrap_or(1);
                let poison_damage = (damage / 2).max(1);
                if let Some((mname, exp, dead)) = crate::items::damage_monster(
                    guard, tid, poison_damage, object_id, direction,
                    monster_level, stats.luck, broadcast,
                ) {
                    total_exp = exp;
                    if !dead {
                        if let Some(monster) = guard.world.monsters.get_mut(&tid) {
                            monster.buffs.retain(|b| *b != 1);
                            monster.buffs.push(1);
                            monster.poison_damage = 2 + level as i32;
                            monster.poison_ticks = 6;
                        }
                        broadcast.push(ServerMessage::StatusEffect {
                            target_id: tid, effect: 1, duration_secs: 15,
                            value: 2 + level as i32,
                        });
                    }
                    log_line = Some(format!(
                        "[技能] {player_name} 施放 {info_name} 使 {mname} 中毒，伤害 {poison_damage}"
                    ));
                }
            } else {
                direct.push((snap.session_id, ServerMessage::Chat {
                    message: format!("{info_name} 需要选择一个目标"), chat_type: 1,
                }));
            }
        }
        MagicEffect::Teleport => {
            let (dx, dy) = legacy_dir_step(direction);
            let (mut nx, mut ny) = (px, py);
            if let Some(grid) = guard.grid.clone() {
                for step in 1..=3 {
                    let (cx, cy) = (px + dx * step, py + dy * step);
                    if grid.is_walkable(cx, cy) { nx = cx; ny = cy; } else { break; }
                }
            }
            if let Some(character) = character_mut(guard, &snap.account, snap.char_index) {
                character.x = nx;
                character.y = ny;
            }
            direct.push((snap.session_id, ServerMessage::UserLocation { x: nx, y: ny, direction }));
            broadcast.push(ServerMessage::ObjectWalk {
                object_id, x: nx, y: ny, direction,
            });
            direct.push((snap.session_id, ServerMessage::Chat {
                message: format!("{info_name} 传送到 ({nx}, {ny})"), chat_type: 1,
            }));
            log_line = Some(format!("[技能] {player_name} 施放 {info_name} 传送到 ({nx}, {ny})"));
        }
        MagicEffect::Summon => {
            let pet_count = guard.world.monsters.values()
                .filter(|m| m.is_pet && m.owner_session == Some(snap.session_id)).count();
            if pet_count >= 2 {
                direct.push((snap.session_id, ServerMessage::Chat {
                    message: "最多同时召唤 2 只召唤兽".into(), chat_type: 1,
                }));
            } else {
                let (dx, dy) = legacy_dir_step(direction);
                let (mut sx, mut sy) = (px + dx, py + dy);
                if let Some(grid) = guard.grid.clone() {
                    if !grid.is_walkable(sx, sy) { sx = px; sy = py; }
                }
                let pet_id = guard.world.next_object_id;
                guard.world.next_object_id += 1;
                let hp = (40 + level as i32 * 12 + stats.max_hp / 2).max(20);
                let attack = (power / 2).max(1);
                let pet = crate::state::Monster {
                    object_id: pet_id,
                    info_id: 0,
                    name: format!("{info_name}·宝宝"),
                    image: 60,
                    ai: 1,
                    effect: 0,
                    rarity: 0,
                    light: 0,
                    level: level as u16,
                    view: 8,
                    exp: 0,
                    min_ac: 1,
                    max_ac: 3,
                    min_mac: 0,
                    max_mac: 0,
                    min_dc: attack,
                    max_dc: attack + 2,
                    undead: false,
                    magic_resist: 0,
                    x: sx,
                    y: sy,
                    direction,
                    hp,
                    max_hp: hp,
                    spawn: Default::default(),
                    spawn_slot: None,
                    wake_at: Instant::now(),
                    last_attack: None,
                    attack_speed_ms: 1300,
                    move_speed_ms: 600,
                    last_move: None,
                    buffs: Vec::new(),
                    poison_damage: 0,
                    poison_ticks: 0,
                    is_pet: true,
                    owner_session: Some(snap.session_id),
                    route: Vec::new(),
                    route_point: 0,
                    route_waiting: false,
                    roam_at: None,
                };
                guard.world.monsters.insert(pet_id, pet);
                if let Some(pet) = guard.world.monsters.get(&pet_id) {
                    broadcast.push(world::monster_packet(pet));
                }
                direct.push((snap.session_id, ServerMessage::Chat {
                    message: format!("召唤出 {info_name}"), chat_type: 1,
                }));
                log_line = Some(format!("[技能] {player_name} 召唤了 {info_name}"));
            }
        }
        MagicEffect::Damage | MagicEffect::AreaDamage => {
            let mut targets = Vec::new();
            if let Some(tid) = legacy_resolve_target(guard, target_id, px, py, direction, 1) {
                targets.push(tid);
                if effect == MagicEffect::AreaDamage {
                    let (tx, ty) = guard.world.monsters.get(&tid)
                        .map(|m| (m.x, m.y)).unwrap_or((px, py));
                    let mut extra: Vec<u32> = guard.world.monsters.iter()
                        .filter(|(id, m)| **id != tid && !m.is_pet
                            && (m.x - tx).abs() <= 2 && (m.y - ty).abs() <= 2)
                        .map(|(id, _)| *id).collect();
                    extra.sort_unstable();
                    targets.extend(extra);
                }
            }
            if targets.is_empty() {
                direct.push((snap.session_id, ServerMessage::Chat {
                    message: format!("施放 {info_name}（伤害 {damage}）"), chat_type: 1,
                }));
            } else {
                let mut killed = Vec::new();
                for (i, tid) in targets.iter().enumerate() {
                    let monster_level = guard.world.monsters.get(tid).map(|m| m.level).unwrap_or(1);
                    let hit = if i == 0 { damage } else { (damage / 2).max(1) };
                    if let Some((mname, exp, dead)) = crate::items::damage_monster(
                        guard, *tid, hit, object_id, direction,
                        monster_level, stats.luck, broadcast,
                    ) {
                        total_exp = total_exp.saturating_add(exp);
                        if dead { killed.push(mname); }
                    }
                }
                if stats.lifesteal > 0 {
                    let heal = (damage as i64 * stats.lifesteal as i64 / 100).max(1) as i32;
                    let (new_hp, new_mp) = match character_mut(guard, &snap.account, snap.char_index) {
                        Some(character) => {
                            character.hp = (character.hp + heal).min(max_hp);
                            (character.hp, character.mp)
                        }
                        None => (snap.hp, snap.mp),
                    };
                    direct.push((snap.session_id, ServerMessage::HealthChanged { hp: new_hp, mp: new_mp }));
                    direct.push((snap.session_id, ServerMessage::StatusEffect {
                        target_id: object_id, effect: 6, duration_secs: 0, value: heal,
                    }));
                }
                log_line = if killed.is_empty() {
                    Some(format!("[技能] {player_name} 施放 {info_name} 命中 {} 个目标", targets.len()))
                } else {
                    Some(format!("[技能] {player_name} 以 {info_name} 击杀 {}", killed.join("、")))
                };
            }
        }
    }

    if total_exp > 0 {
        let outcome = crate::items::grant_exp(
            guard, &snap.account, snap.char_index, object_id, total_exp,
        );
        for message in outcome.messages {
            direct.push((snap.session_id, message));
        }
        broadcast.extend(outcome.broadcast);
    }
    let _ = logs;
    log_line
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::SharedLog;
    use crate::state::{empty_bag, Account, Character, CharacterItem, Session};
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
        }
    }

    fn add_character(
        guard: &mut RuntimeState,
        account: &str,
        character: Character,
        session_id: u64,
        object_id: u32,
    ) -> mpsc::Receiver<Vec<u8>> {
        let (tx, rx) = mpsc::channel();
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
            next_trade_at: None, unlock_curse: false, tx,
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
            move_speed_ms: 600, last_move: None, buffs: Vec::new(), poison_damage: 0,
            poison_ticks: 0, is_pet: false, owner_session: None, route: Vec::new(),
            route_point: 0, route_waiting: false, roam_at: None,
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
        process_heal_regen(&mut guard, "0", &mut direct2);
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
        process_heal_regen(&mut guard, "0", &mut direct3);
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
}
