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
//! FlameDisruptor(47) / Healing(61) / SoulFireBall(64)；阶段 34 续作补齐
//! HellFire(35) / FireBang(38) / Lightning(40) / ThunderStorm(42) / IceStorm(46) /
//! FlameField(49) / MassHealing(75) 的 `Map.CompleteMagic` 延时结算。
//! 其余技能仍走下方的 `legacy_effect` 纵切近似实现（已在 `DOC/UNFINISHED.md` 报备）。

use crate::net::{push_log, SharedLog, SharedState};
use crate::pk;
use crate::state::{
    Character, CharacterBuff, CharacterDerived, CharacterMagic, MagicTargetRef, Monster,
    MonsterBuff, PendingMagic, PendingMagicKind, Poison, RetryCast, RuntimeState, SpellObject,
    Stage,
};
use crate::world;
use rustcrystal_common::data::{
    buff_property, buff_stack, buff_type, poison_type, stat, MagicEffect, MagicInfo, MonsterInfo,
};
use rustcrystal_common::protocol::{ClientBuffView, ServerMessage};
use std::time::Instant;

/// C# `HumanObject.MoveDelay / SpellTime / RegenDelay / HealDelay`（`HumanObject.cs:186`）。
pub const MOVE_DELAY: u64 = 600;
pub const SPELL_DELAY: u64 = 1800;
pub const FLAME_FIELD_SPELL_DELAY: u64 = 2500;
pub const HEAL_DELAY: u64 = 600;
/// C# `Globals.DataRange`：视野/广播半径（`MapObject.Broadcast` 的 `Functions.InRange`）。
pub const DATA_RANGE: i32 = 16;
/// `C.Magic` 的 `Location` 用于范围校验的距离（`FindObject(targetID, 10)`）。
const FIND_TARGET_DIST: i32 = 10;

#[allow(dead_code)]
pub mod spell {
    pub const SHOULDER_DASH: u8 = 5;
    pub const FIREBALL: u8 = 31;
    pub const GREAT_FIREBALL: u8 = 34;
    pub const HELL_FIRE: u8 = 35;
    pub const THUNDERBOLT: u8 = 36;
    pub const FIRE_BANG: u8 = 38;
    pub const FIRE_WALL: u8 = 39;
    pub const LIGHTNING: u8 = 40;
    pub const THUNDER_STORM: u8 = 42;
    pub const MAGIC_SHIELD: u8 = 43;
    pub const ICE_STORM: u8 = 46;
    pub const FLAME_DISRUPTOR: u8 = 47;
    pub const FLAME_FIELD: u8 = 49;
    pub const BLIZZARD: u8 = 50;
    pub const METEOR_STRIKE: u8 = 52;
    pub const HEALING: u8 = 61;
    pub const POISONING: u8 = 63;
    pub const SOUL_FIREBALL: u8 = 64;
    pub const SUMMON_SKELETON: u8 = 65;
    pub const HIDING: u8 = 67;
    pub const MASS_HIDING: u8 = 68;
    pub const SOUL_SHIELD: u8 = 69;
    pub const REVELATION: u8 = 70;
    pub const BLESSED_ARMOUR: u8 = 71;
    pub const ENERGY_REPULSOR: u8 = 72;
    pub const TRAP_HEXAGON: u8 = 73;
    pub const PURIFICATION: u8 = 74;
    pub const MASS_HEALING: u8 = 75;
    pub const HALLUCINATION: u8 = 76;
    pub const ULTIMATE_ENHANCER: u8 = 77;
    pub const SUMMON_SHINSU: u8 = 78;
    pub const REINCARNATION: u8 = 79;
    pub const SUMMON_HOLY_DEVA: u8 = 80;
    pub const CURSE: u8 = 81;
    pub const PLAGUE: u8 = 82;
    pub const POISON_CLOUD: u8 = 83;
    pub const ENERGY_SHIELD: u8 = 84;
    pub const PET_ENHANCER: u8 = 85;
    pub const HEALING_CIRCLE: u8 = 86;
    pub const FLASH_DASH: u8 = 94;
    pub const TRAP: u8 = 98;
    pub const EXPLOSIVE_TRAP: u8 = 124;
    pub const BACK_STEP: u8 = 127;
    pub const ELEMENTAL_BARRIER: u8 = 131;
    pub const PORTAL: u8 = 152;
}

/// C# `SpellEffect`（`Shared/Enums.cs:1296-1333`）：`S.ObjectEffect.Effect` 的取值。
#[allow(dead_code)]
pub mod spell_effect {
    pub const NONE: u8 = 0;
    pub const FATAL_SWORD: u8 = 1;
    pub const TELEPORT: u8 = 2;
    pub const HEALING: u8 = 3;
    pub const RED_MOON_EVIL: u8 = 4;
    pub const TWIN_DRAKE_BLADE: u8 = 5;
    pub const MAGIC_SHIELD_UP: u8 = 6;
    pub const MAGIC_SHIELD_DOWN: u8 = 7;
    pub const GREAT_FOX_SPIRIT: u8 = 8;
    pub const ENTRAPMENT: u8 = 9;
    pub const REFLECT: u8 = 10;
    pub const CRITICAL: u8 = 11;
    pub const MINE: u8 = 12;
    pub const ELEMENTAL_BARRIER_UP: u8 = 13;
    pub const ELEMENTAL_BARRIER_DOWN: u8 = 14;
    pub const DELAYED_EXPLOSION: u8 = 15;
    pub const MPEATER: u8 = 16;
    pub const HEMORRHAGE: u8 = 17;
    pub const BLEEDING: u8 = 18;
    pub const AWAKENING_SUCCESS: u8 = 19;
    pub const AWAKENING_FAIL: u8 = 20;
    pub const AWAKENING_MISS: u8 = 21;
    pub const AWAKENING_HIT: u8 = 22;
    pub const STORM_ESCAPE: u8 = 23;
    pub const TURTLE_KING: u8 = 24;
    pub const BEHEMOTH: u8 = 25;
    pub const STUNNED: u8 = 26;
    pub const ICE_PILLAR: u8 = 27;
    pub const KING_GUARD: u8 = 28;
    pub const KING_GUARD2: u8 = 29;
    pub const DEATH_CRAWLER_BREATH: u8 = 30;
    pub const FLAMING_MUTANT_WEB: u8 = 31;
    pub const FURBOLG_WARRIOR_CRITICAL: u8 = 32;
    pub const TESTER: u8 = 33;
    pub const MOON_MIST: u8 = 34;
}

/// `S.ObjectEffect` 的构造快捷方式（`DelayTime`/`Time` 默认 0）。
fn object_effect(object_id: u32, effect: u8) -> ServerMessage {
    ServerMessage::ObjectEffect { object_id, effect, effect_type: 0, delay_time: 0, time: 0 }
}

/// 找到账号下角色当前在线的会话 `(session_id, object_id)`。
fn session_of_character(guard: &RuntimeState, account: &str, char_index: i32) -> Option<(u64, u32)> {
    guard.sessions.values()
        .filter(|s| s.stage == Stage::Game)
        .find(|s| s.account.as_deref() == Some(account) && s.char_index == Some(char_index))
        .map(|s| (s.id, s.object_id))
}

/// 会话 → `(账号, 角色下标)`（仅游戏阶段）。
fn session_account_index(guard: &RuntimeState, session_id: u64) -> Option<(String, i32)> {
    let session = guard.sessions.get(&session_id)?;
    if session.stage != Stage::Game {
        return None;
    }
    Some((session.account.clone()?, session.char_index?))
}

/// C# `Stats.Add`：按 `Stat` 键累加（键不在时追加）。
fn merge_stats(target: &mut Vec<(u8, i32)>, source: &[(u8, i32)]) {
    for (key, value) in source {
        if let Some(slot) = target.iter_mut().find(|(k, _)| k == key) {
            slot.1 = slot.1.saturating_add(*value);
        } else {
            target.push((*key, *value));
        }
    }
}

/// C# `Settings.SkeletonName / ShinsuName / AngelName` 默认值（`Server/Settings.cs:415,416,445`）。
const SKELETON_NAME: &str = "变异骷髅";
const SHINSU_NAME: &str = "神兽";
const ANGEL_NAME: &str = "精灵";

/// `PoisonType` 位掩码（`ObjectMonster.Poison`）。
pub fn poison_mask(poisons: &[Poison]) -> u16 {
    poisons.iter().fold(0, |acc, p| acc | p.ptype)
}

fn poison_has_flag(poisons: &[Poison], flag: u16) -> bool {
    poisons.iter().any(|p| p.ptype & flag != 0)
}

/// 阻止行动的状态：麻痹/冰冻/眩晕/昏迷以及 `ShockTime`、`HallucinationTime`（C# `CanMove`/`CanCast`）。
pub fn monster_incapacitated(monster: &Monster, now_ms: u64) -> bool {
    const BLOCK: u16 = poison_type::FROZEN | poison_type::PARALYSIS | poison_type::STUN
        | poison_type::DAZED | poison_type::LR_PARALYSIS;
    poison_has_flag(&monster.poisons, BLOCK)
        || (monster.shock_time_ms != 0 && now_ms < monster.shock_time_ms)
        || (monster.hallucination_time_ms != 0 && now_ms < monster.hallucination_time_ms)
}

/// 玩家被麻痹/冰冻时不能移动（C# `HumanObject.CanMove`：Paralysis/LRParalysis/Frozen）。
pub fn player_blocked_move(guard: &RuntimeState, session_id: u64) -> bool {
    const BLOCK: u16 = poison_type::FROZEN | poison_type::PARALYSIS | poison_type::LR_PARALYSIS;
    get_character(guard, session_id)
        .map(|c| poison_has_flag(&c.poisons, BLOCK))
        .unwrap_or(false)
}

/// 玩家被眩晕/昏迷/麻痹/冰冻时不能施法（C# `HumanObject.CanCast`）。
pub fn player_blocked_cast(guard: &RuntimeState, session_id: u64) -> bool {
    const BLOCK: u16 = poison_type::FROZEN | poison_type::PARALYSIS | poison_type::STUN
        | poison_type::DAZED;
    get_character(guard, session_id)
        .map(|c| poison_has_flag(&c.poisons, BLOCK))
        .unwrap_or(false)
}

/// `C# MagicInfo.GetPower(int power)`（`MagicInfo.cs:214`）：`Round(power / 4 * (Level+1) + DefPower())`。
fn magic_power_with(guard: &mut RuntimeState, info: &MagicInfo, level: u8, power: i32) -> i32 {
    let def_power = if info.power_add > 0 {
        info.power_min + next_int(guard, info.power_add)
    } else {
        info.power_min
    };
    round_half_even(power as f32 / 4.0 * (level as f32 + 1.0) + def_power as f32)
}

/// `GetAttackPower(Stats[Stat.MinSC], Stats[Stat.MaxSC])`。
fn attack_power_sc(guard: &mut RuntimeState, stats: &CharacterDerived) -> i32 {
    get_attack_power(guard, stats.min_sc, stats.max_sc, stats.luck)
}

fn pet_speed(value: i32, default: u32) -> u32 {
    if value <= 0 { default } else { value.clamp(300, 8000) as u32 }
}

fn same_group(guard: &RuntimeState, a: u64, b: u64) -> bool {
    guard.groups.iter().any(|g| g.contains(&a) && g.contains(&b))
}

/// 隐身状态变更并广播 `S.ObjectHidden`（C# `MapObject.Hidden` setter，`MapObject.cs:80-95`）。
pub fn set_player_hidden(
    guard: &mut RuntimeState,
    account: &str,
    char_index: i32,
    hidden: bool,
    broadcast: &mut Vec<ServerMessage>,
) {
    let Some((_, object_id)) = session_of_character(guard, account, char_index) else { return };
    let Some(character) = guard.accounts.get_mut(account)
        .and_then(|a| a.characters.iter_mut().find(|c| c.index == char_index))
    else { return };
    if character.hidden == hidden {
        return;
    }
    character.hidden = hidden;
    broadcast.push(ServerMessage::ObjectHidden { object_id, hidden });
}

/// C# `MapObject.ApplyPoison`（`MapObject.cs:180` 起）公共判定：与已有同类型毒的覆盖规则。
/// 返回 `Some(Some(index))` 替换该下标、`Some(None)` 追加、`None` 表示忽略新毒。
fn should_replace_poison(poisons: &[Poison], p: &Poison) -> Option<Option<usize>> {
    if let Some((i, old)) = poisons.iter().enumerate().find(|(_, old)| old.ptype == p.ptype) {
        if old.ptype == poison_type::GREEN && old.value > p.value {
            return None;
        }
        if old.ptype != poison_type::GREEN && (old.duration - old.time) > p.duration {
            return None;
        }
        if matches!(old.ptype,
            poison_type::FROZEN | poison_type::SLOW | poison_type::PARALYSIS
            | poison_type::LR_PARALYSIS)
        {
            return None;
        }
        if p.ptype == poison_type::DELAYED_EXPLOSION {
            return None;
        }
        return Some(Some(i));
    }
    Some(None)
}

/// C# `HumanObject.ApplyPoison`（`HumanObject.cs:7512-7605`）。
#[allow(clippy::too_many_arguments)]
fn apply_poison_player(
    guard: &mut RuntimeState,
    victim_sid: u64,
    mut p: Poison,
    caster_sid: Option<u64>,
    no_resist: bool,
    ignore_defence: bool,
    broadcast: &mut Vec<ServerMessage>,
) -> bool {
    let Some(victim) = get_character(guard, victim_sid) else { return false };
    let victim_stats = guard.derived_stats(victim);
    let (victim_map, vx, vy) = (victim.map.clone(), victim.x, victim.y);
    let victim_brown = victim.brown_until_ms;
    let victim_pk = victim.pk_points;
    let victim_poisons = victim.poisons.clone();
    // 抗毒：玩家施法且 `PvpCanResistPoison = false` 时跳过（C# Settings 默认 false）。
    if caster_sid.is_none() && !no_resist
        && (next_int(guard, 10) < victim_stats.poison_resist)
    {
        return false;
    }
    if !ignore_defence && p.ptype == poison_type::GREEN {
        let armour = get_attack_power(guard, victim_stats.min_mac, victim_stats.max_mac, 0);
        if p.value < armour {
            p.ptype = poison_type::NONE;
        } else {
            p.value -= armour;
        }
    }
    // 玩家对非棕名/红名玩家施毒会把攻击者染棕（C# HumanObject.ApplyPoison：
    // 判定受害者 `BrownTime/PKPoints`，且施法者不在安全区 `!player.WarZone`）。
    let _ = (victim_map, vx, vy);
    if let Some(owner_sid) = caster_sid {
        let now = guard.time_ms;
        let war = false; // 行会战系统未建模
        let owner_in_safe = get_character(guard, owner_sid)
            .map(|c| pk::in_safe_zone(guard, &c.map, c.x, c.y))
            .unwrap_or(true);
        if !war && now > victim_brown && victim_pk < 200 && !owner_in_safe {
            if let Some(owner) = character_mut_by_session(guard, owner_sid) {
                owner.brown_until_ms = now + 60_000;
            }
        }
    }
    if p.ptype == poison_type::GREEN || p.ptype == poison_type::RED {
        p.duration = (p.duration - victim_stats.poison_recovery as i64).max(0);
    }
    if p.duration == 0 || p.ptype == poison_type::NONE {
        return false;
    }
    let Some(slot) = should_replace_poison(&victim_poisons, &p) else { return false };
    let Some(character) = character_mut_by_session(guard, victim_sid) else { return false };
    match slot {
        Some(i) => character.poisons[i] = p,
        None => character.poisons.push(p),
    }
    let _ = broadcast;
    true
}

/// C# `MonsterObject.ApplyPoison`（`MonsterObject.cs:2917-2971`）。
#[allow(clippy::too_many_arguments)]
fn apply_poison_monster(
    guard: &mut RuntimeState,
    monster_id: u32,
    mut p: Poison,
    caster_sid: Option<u64>,
    no_resist: bool,
    ignore_defence: bool,
    broadcast: &mut Vec<ServerMessage>,
) -> bool {
    let Some(monster) = guard.world.monsters.get(&monster_id) else { return false };
    if monster.hp <= 0 {
        return false;
    }
    let (min_mac, max_mac) = (monster.min_mac, monster.max_mac);
    let monster_poisons = monster.poisons.clone();
    // 抗毒（怪物无 `PvpCanResistPoison` 限制）：毒抗 0 时 `Random.Next(10) < 0` 恒假。
    let poison_resist = 0;
    if !no_resist && next_int(guard, 10) < poison_resist {
        return false;
    }
    if !ignore_defence && p.ptype == poison_type::GREEN {
        let armour = get_attack_power(guard, min_mac, max_mac, 0);
        if p.value < armour {
            p.ptype = poison_type::NONE;
        } else {
            p.value -= armour;
        }
    }
    if p.ptype == poison_type::NONE {
        return false;
    }
    let Some(slot) = should_replace_poison(&monster_poisons, &p) else { return false };
    let old_mask = poison_mask(&monster_poisons);
    // C# `MonsterObject.ApplyPoison`：宠物的主人不是施法者时，施法者被染棕。
    if caster_sid.is_some() {
        let pet_master = guard.world.monsters.get(&monster_id)
            .filter(|m| m.is_pet).and_then(|m| m.owner_session);
        if let Some(master_sid) = pet_master {
            if Some(master_sid) != caster_sid {
                let caster_sid = caster_sid.unwrap();
                let now = guard.time_ms;
                let master_state = get_character(guard, master_sid)
                    .map(|c| (c.brown_until_ms, c.pk_points));
                if let Some((brown, pk)) = master_state {
                    let caster_in_safe = get_character(guard, caster_sid)
                        .map(|c| pk::in_safe_zone(guard, &c.map, c.x, c.y)).unwrap_or(true);
                    if now > brown && pk < 200 && !caster_in_safe {
                        if let Some(owner) = character_mut_by_session(guard, caster_sid) {
                            owner.brown_until_ms = now + 60_000;
                        }
                    }
                }
            }
        }
    }
    let Some(monster) = guard.world.monsters.get_mut(&monster_id) else { return false };
    match slot {
        Some(i) => monster.poisons[i] = p,
        None => monster.poisons.push(p),
    }
    let _ = caster_sid;
    if poison_mask(&monster.poisons) != old_mask {
        broadcast.push(world::monster_packet(monster));
    }
    true
}

#[allow(clippy::too_many_arguments)]
fn apply_poison_target(
    guard: &mut RuntimeState,
    target: MagicTargetRef,
    p: Poison,
    caster_sid: Option<u64>,
    no_resist: bool,
    ignore_defence: bool,
    broadcast: &mut Vec<ServerMessage>,
) -> bool {
    match target {
        MagicTargetRef::Player(sid) => {
            apply_poison_player(guard, sid, p, caster_sid, no_resist, ignore_defence, broadcast)
        }
        MagicTargetRef::Monster(id) => {
            apply_poison_monster(guard, id, p, caster_sid, no_resist, ignore_defence, broadcast)
        }
    }
}

/// 红毒使受害者 `ArmourRate` 降低（C# `ProcessPoison`：玩家每层 -0.10，怪物 -0.5）。
pub fn player_armour_rate(poisons: &[Poison]) -> f32 {
    let red = poisons.iter().filter(|p| p.ptype == poison_type::RED).count() as f32;
    (1.0 - 0.10 * red).max(0.0)
}

/// 麻痹（Stun）使受害者 `DamageRate` 提高（玩家每层 +0.20，怪物 +0.5）。
pub fn player_damage_rate(poisons: &[Poison]) -> f32 {
    let stun = poisons.iter().filter(|p| p.ptype == poison_type::STUN).count() as f32;
    1.0 + 0.20 * stun
}

pub fn monster_armour_rate(poisons: &[Poison]) -> f32 {
    let red = poisons.iter().filter(|p| p.ptype == poison_type::RED).count() as f32;
    (1.0 - 0.5 * red).max(0.0)
}

pub fn monster_damage_rate(poisons: &[Poison]) -> f32 {
    let stun = poisons.iter().filter(|p| p.ptype == poison_type::STUN).count() as f32;
    1.0 + 0.5 * stun
}

/// 按会话取玩家当前 `DamageRate`（怪物攻击玩家时结算伤害用）。
pub fn session_damage_rate(guard: &RuntimeState, session_id: u64) -> f32 {
    get_character(guard, session_id).map(|c| player_damage_rate(&c.poisons)).unwrap_or(1.0)
}

fn owner_for(p: &Poison) -> (Option<u64>, u32) {
    (p.owner_session, p.owner_object_id)
}

/// 玩家/怪物中毒逐跳结算（C# `HumanObject.ProcessPoison` / `MonsterObject.ProcessPoison`）。
pub fn process_poisons(
    guard: &mut RuntimeState,
    current_map: &str,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
    logs: &mut Vec<String>,
) {
    let now = guard.time_ms as i64;
    let online: std::collections::HashSet<u64> = guard.sessions.values()
        .filter(|s| s.stage == Stage::Game)
        .map(|s| s.id)
        .collect();

    // ---- 玩家 ----
    let players: Vec<(u64, String, i32, u32)> = guard.sessions.values()
        .filter(|s| s.stage == Stage::Game && s.world_ready)
        .filter_map(|s| {
            let account = s.account.clone()?;
            let index = s.char_index?;
            Some((s.id, account, index, s.object_id))
        })
        .collect();
    for (sid, account, index, object_id) in players {
        let Some((map, dead)) = guard.accounts.get(&account)
            .and_then(|a| a.characters.iter().find(|c| c.index == index))
            .map(|c| (c.map.clone(), c.dead))
        else { continue };
        if map != current_map || dead {
            continue;
        }
        let mut damage_total = 0i32;
        let mut last_owner: Option<(Option<u64>, u32)> = None;
        let mut died = false;
        let now_ms = guard.time_ms;
        let Some(character) = guard.accounts.get_mut(&account)
            .and_then(|a| a.characters.iter_mut().find(|c| c.index == index))
        else { continue };
        let mut i = character.poisons.len();
        while i > 0 {
            i -= 1;
            let owner_offline = character.poisons[i].owner_session
                .map(|os| !online.contains(&os)).unwrap_or(false);
            let mut remove = owner_offline;
            if !remove {
                let p = &mut character.poisons[i];
                if now > p.tick_time {
                    p.time += 1;
                    p.tick_time = now + p.tick_speed.max(1);
                    let expired = p.time >= p.duration;
                    if p.ptype == poison_type::GREEN || p.ptype == poison_type::BLEEDING {
                        damage_total += p.value;
                        last_owner = Some(owner_for(p));
                    }
                    if expired {
                        remove = true;
                    }
                }
            }
            if remove {
                character.poisons.remove(i);
            }
        }
        if damage_total > 0 {
            character.hp -= damage_total;
            if let Some((_owner_sid, owner_oid)) = last_owner {
                character.last_hitter = owner_oid;
                character.last_hit_at_ms = now_ms + 10_000;
            }
            let hp = character.hp;
            let mp = character.mp;
            died = hp <= 0;
            if !died {
                direct.push((sid, ServerMessage::HealthChanged { hp, mp }));
            }
        }
        let _ = object_id;
        if damage_total > 0 {
            broadcast.push(ServerMessage::DamageIndicator {
                damage: damage_total, kind: 0, object_id,
            });
        }
        if died {
            pk::handle_player_death(guard, sid, direct, broadcast, logs);
        }
    }

    // ---- 怪物 ----
    let monster_ids: Vec<u32> = guard.world.monsters.keys().copied().collect();
    for id in monster_ids {
        let Some(monster) = guard.world.monsters.get(&id) else { continue };
        if monster.hp <= 0 || monster.poisons.is_empty() {
            continue;
        }
        let (base_move, base_atk) = (monster.base_move_speed_ms, monster.base_attack_speed_ms);
        let Some(monster) = guard.world.monsters.get_mut(&id) else { continue };
        let old_mask = poison_mask(&monster.poisons);
        let mut damage = 0i32;
        let mut last_owner: Option<(Option<u64>, u32)> = None;
        let mut has_slow = false;
        let mut i = monster.poisons.len();
        while i > 0 {
            i -= 1;
            let owner_offline = monster.poisons[i].owner_session
                .map(|os| !online.contains(&os)).unwrap_or(false);
            if owner_offline {
                monster.poisons.remove(i);
                continue;
            }
            let ptype = monster.poisons[i].ptype;
            if now > monster.poisons[i].tick_time {
                let p = &mut monster.poisons[i];
                p.time += 1;
                p.tick_time = now + p.tick_speed.max(1);
                if p.time >= p.duration {
                    if ptype == poison_type::SLOW {
                        monster.move_speed_ms = base_move;
                        monster.attack_speed_ms = base_atk;
                    }
                    monster.poisons.remove(i);
                    continue;
                }
                if p.ptype == poison_type::GREEN || p.ptype == poison_type::BLEEDING {
                    damage += p.value;
                    last_owner = Some(owner_for(p));
                }
            }
            if ptype == poison_type::SLOW {
                has_slow = true;
                monster.move_speed_ms = monster.move_speed_ms.saturating_add(100).min(3500);
                monster.attack_speed_ms = monster.attack_speed_ms.saturating_add(100).min(3500);
            }
        }
        if has_slow && !monster.poisons.iter().any(|p| p.ptype == poison_type::SLOW) {
            monster.move_speed_ms = base_move;
            monster.attack_speed_ms = base_atk;
        }
        let new_mask = poison_mask(&monster.poisons);
        let mut dead = false;
        if damage > 0 {
            monster.hp -= damage;
            dead = monster.hp <= 0;
            // 绿色毒：若目标无目标则把毒源当目标（C# MonsterObject.ProcessPoison）。
            let _ = last_owner;
        }
        let percent = (monster.hp.max(0) * 100 / monster.max_hp.max(1)).clamp(0, 100) as u8;
        let snapshot = if damage > 0 || new_mask != old_mask {
            Some((world::monster_packet(monster),
                  monster.name.clone(), monster.x, monster.y,
                  monster.direction, monster.level, monster.rarity, monster.exp))
        } else {
            None
        };
        if let Some((packet, name, x, y, direction, level, rarity, monster_exp)) = snapshot {
            broadcast.push(packet);
            if damage > 0 {
                broadcast.push(ServerMessage::DamageIndicator { damage, kind: 0, object_id: id });
                if !dead {
                    broadcast.push(ServerMessage::ObjectHealth {
                        object_id: id, percent, expire: 0,
                    });
                }
            }
            if dead {
                world::remove_monster(guard, id);
                broadcast.push(ServerMessage::ObjectDied {
                    object_id: id, x, y, direction, kind: 0,
                });
                broadcast.push(ServerMessage::ObjectRemove { object_id: id });
                let owner_sid = last_owner.and_then(|(os, _)| os);
                let owner_info = owner_sid.and_then(|os| {
                    let s = guard.sessions.get(&os)?;
                    Some((s.account.clone()?, s.char_index?, s.object_id))
                });
                if let Some((account, index, oid)) = owner_info {
                    let luck = guard.accounts.get(&account)
                        .and_then(|a| a.characters.iter().find(|c| c.index == index))
                        .map(|c| guard.derived_stats(c).luck)
                        .unwrap_or(0);
                    crate::items::roll_drops(guard, &name, x, y, luck, level, rarity, broadcast);
                    let outcome = crate::items::grant_exp(guard, &account, index, oid, monster_exp);
                    for message in outcome.messages {
                        direct.push((owner_sid.unwrap_or(0), message));
                    }
                    broadcast.extend(outcome.broadcast);
                }
                logs.push(format!("[战斗] {name} 中毒身亡"));
            }
        }
    }
}

/// 数值型 Buff 对怪物基础属性的增量（`sign = 1` 施加 / `-1` 移除）。
fn apply_monster_stat_delta(monster: &mut Monster, stats: &[(u8, i32)], sign: i32) {
    for (key, value) in stats {
        let d = *value * sign;
        match *key {
            stat::MIN_AC => monster.min_ac += d,
            stat::MAX_AC => monster.max_ac += d,
            stat::MIN_MAC => monster.min_mac += d,
            stat::MAX_MAC => monster.max_mac += d,
            stat::MIN_DC => monster.min_dc += d,
            stat::MAX_DC => monster.max_dc += d,
            _ => {}
        }
    }
}

/// C# `MonsterObject.AddBuff`（`MonsterObject.cs:2973-2990`）：施加怪物 Buff，
/// 可见时广播 `S.AddBuff`；`stats` 里的 AC/DC/MAC 直接叠加到怪物属性。
pub fn add_buff_monster(
    guard: &mut RuntimeState,
    monster_id: u32,
    caster_name: &str,
    caster_object_id: u32,
    buff_type: u8,
    duration_ms: i64,
    stats: Vec<(u8, i32)>,
    broadcast: &mut Vec<ServerMessage>,
) -> Option<ClientBuffView> {
    let info = rustcrystal_common::data::buff_info(buff_type)?;
    let now = guard.time_ms as i64;
    let monster = guard.world.monsters.get_mut(&monster_id)?;
    let object_id = monster.object_id;
    if let Some(idx) = monster.monster_buffs.iter().position(|b| b.buff_type == buff_type) {
        match info.stack_type {
            buff_stack::RESET_DURATION => monster.monster_buffs[idx].expire_time_ms = duration_ms,
            buff_stack::STACK_DURATION => {
                monster.monster_buffs[idx].expire_time_ms =
                    monster.monster_buffs[idx].expire_time_ms.saturating_add(duration_ms);
            }
            buff_stack::STACK_STAT => {
                merge_stats(&mut monster.monster_buffs[idx].stats, &stats);
                apply_monster_stat_delta(monster, &stats, 1);
            }
            buff_stack::STACK_STAT_AND_DURATION => {
                merge_stats(&mut monster.monster_buffs[idx].stats, &stats);
                apply_monster_stat_delta(monster, &stats, 1);
                monster.monster_buffs[idx].expire_time_ms =
                    monster.monster_buffs[idx].expire_time_ms.saturating_add(duration_ms);
            }
            buff_stack::RESET_STAT => {
                let old = monster.monster_buffs[idx].stats.clone();
                apply_monster_stat_delta(monster, &old, -1);
                apply_monster_stat_delta(monster, &stats, 1);
                monster.monster_buffs[idx].stats = stats;
            }
            buff_stack::RESET_STAT_AND_DURATION => {
                let old = monster.monster_buffs[idx].stats.clone();
                apply_monster_stat_delta(monster, &old, -1);
                apply_monster_stat_delta(monster, &stats, 1);
                monster.monster_buffs[idx].stats = stats;
                monster.monster_buffs[idx].expire_time_ms = duration_ms;
            }
            _ => {}
        }
        monster.monster_buffs[idx].values = Vec::new();
        let view = monster.monster_buffs[idx].client_view(info.visible);
        if info.visible {
            broadcast.push(ServerMessage::AddBuff(view.clone()));
        }
        if buff_type == buff_type::HIDING {
            monster.hidden = true;
        }
        return Some(view);
    }
    let buff = MonsterBuff {
        buff_type,
        object_id,
        expire_time_ms: duration_ms,
        infinite: info.stack_type == buff_stack::INFINITE,
        paused: false,
        caster_name: caster_name.to_string(),
        caster_object_id,
        stats,
        values: Vec::new(),
        flag_for_removal: false,
        last_time_ms: now,
        next_time_ms: 0,
    };
    apply_monster_stat_delta(monster, &buff.stats, 1);
    let view = buff.client_view(info.visible);
    monster.monster_buffs.push(buff);
    if info.visible {
        broadcast.push(ServerMessage::AddBuff(view.clone()));
    }
    if buff_type == buff_type::HIDING {
        monster.hidden = true;
    }
    Some(view)
}

impl MonsterBuff {
    fn client_view(&self, visible: bool) -> ClientBuffView {
        ClientBuffView {
            buff_type: self.buff_type,
            visible,
            object_id: self.object_id,
            expire_time: self.expire_time_ms,
            infinite: self.infinite,
            paused: self.paused,
            stats: self.stats.clone(),
            values: self.values.clone(),
        }
    }
}

/// C# `MonsterObject` 的 Buff 计时与到期（`ProcessBuffs` 的怪物版）。
fn process_monster_buffs(
    guard: &mut RuntimeState,
    broadcast: &mut Vec<ServerMessage>,
) {
    let now = guard.time_ms as i64;
    let ids: Vec<u32> = guard.world.monsters.keys().copied().collect();
    for id in ids {
        let mut remove_packets: Vec<(u8, u32)> = Vec::new();
        let mut hidden_after = None;
        {
            let Some(monster) = guard.world.monsters.get_mut(&id) else { continue };
            if monster.monster_buffs.is_empty() {
                continue;
            }
            let object_id = monster.object_id;
            let mut i = monster.monster_buffs.len();
            while i > 0 {
                i -= 1;
                {
                    let buff = &mut monster.monster_buffs[i];
                    if buff.next_time_ms > now {
                        continue;
                    }
                    let infinite = rustcrystal_common::data::buff_info(buff.buff_type)
                        .map(|info| info.stack_type == buff_stack::INFINITE)
                        .unwrap_or(false);
                    if !buff.paused && !infinite {
                        buff.expire_time_ms -= now - buff.last_time_ms;
                    }
                    buff.last_time_ms = now;
                    buff.next_time_ms = now + 1000;
                    if (buff.expire_time_ms > 0 || infinite) && !buff.flag_for_removal {
                        continue;
                    }
                }
                let removed = monster.monster_buffs.remove(i);
                apply_monster_stat_delta(monster, &removed.stats, -1);
                let visible = rustcrystal_common::data::buff_info(removed.buff_type)
                    .map(|info| info.visible).unwrap_or(false);
                if visible {
                    remove_packets.push((removed.buff_type, object_id));
                }
                if removed.buff_type == buff_type::HIDING {
                    hidden_after = Some(monster.monster_buffs.iter()
                        .all(|b| b.buff_type != buff_type::HIDING));
                }
            }
            if let Some(still_hidden) = hidden_after {
                if still_hidden {
                    monster.hidden = false;
                    broadcast.push(ServerMessage::ObjectHidden {
                        object_id: monster.object_id, hidden: false,
                    });
                }
            }
        }
        for (buff_type, object_id) in remove_packets {
            broadcast.push(ServerMessage::RemoveBuff { buff_type, object_id });
        }
    }
}

/// C# `HumanObject.Reincarnation` 状态维护（`HumanObject.cs:277-289`）：
/// Ready 超时清标志并提示失败；目标不再死亡时提前清理。
fn process_reincarnation_timeouts(
    guard: &mut RuntimeState,
    direct: &mut Vec<(u64, ServerMessage)>,
    logs: &mut Vec<String>,
) {
    let now = guard.time_ms;
    let sessions: Vec<(u64, String, i32)> = guard.sessions.values()
        .filter(|s| s.stage == Stage::Game)
        .filter_map(|s| Some((s.id, s.account.clone()?, s.char_index?)))
        .collect();
    for (sid, account, index) in sessions {
        let target_dead = guard.accounts.get(&account)
            .and_then(|a| a.characters.iter().find(|c| c.index == index))
            .map(|c| c.reincarnation_target)
            .and_then(|t| t.and_then(|tsid| get_character(guard, tsid).map(|c| c.dead)));
        let Some(character) = guard.accounts.get_mut(&account)
            .and_then(|a| a.characters.iter_mut().find(|c| c.index == index))
        else { continue };
        let mut failed = false;
        if character.reincarnation_ready && now >= character.reincarnation_expire_time_ms {
            failed = true;
            character.reincarnation_ready = false;
            character.active_reincarnation = false;
            character.reincarnation_target = None;
        }
        if (character.reincarnation_ready || character.active_reincarnation)
            && target_dead.map(|dead| !dead).unwrap_or(true)
        {
            character.reincarnation_ready = false;
            character.active_reincarnation = false;
            character.reincarnation_target = None;
        }
        if failed {
            direct.push((sid, ServerMessage::Chat {
                message: "复生失败".to_string(), chat_type: 2,
            }));
            logs.push(format!("[技能] 复生超时失效"));
        }
    }
}

/// C# `HumanObject.Attacked` 的 EnergyShield 吸收/回血（`HumanObject.cs:7276-7287,7394-7402`）：
/// 受击前按 `EnergyShieldPercent` 概率回复 `EnergyShieldHPGain` 点生命（不超上限）。
pub fn apply_energy_shield_heal(guard: &mut RuntimeState, session_id: u64) {
    let Some((account, index)) = session_account_index(guard, session_id) else { return };
    let (percent, gain) = {
        let Some(character) = guard.accounts.get(&account)
            .and_then(|a| a.characters.iter().find(|c| c.index == index))
        else { return };
        let Some(buff) = character.buffs.iter().find(|b| b.buff_type == buff_type::ENERGY_SHIELD && !b.paused)
        else { return };
        let get = |key: u8| buff.stats.iter().find(|(k, _)| *k == key).map(|(_, v)| *v).unwrap_or(0);
        (get(stat::ENERGY_SHIELD_PERCENT), get(stat::ENERGY_SHIELD_HP_GAIN))
    };
    if percent <= 0 || next_int(guard, 100) >= percent {
        return;
    }
    let max_hp = guard.accounts.get(&account)
        .and_then(|a| a.characters.iter().find(|c| c.index == index))
        .map(|c| {
            let derived = guard.derived_stats(c);
            derived.max_hp
        })
        .unwrap_or(0);
    if let Some(character) = character_mut(guard, &account, index) {
        character.hp = (character.hp + gain).min(max_hp.max(character.hp));
    }
}

/// C# `MapObject.AddBuff`（`MapObject.cs:589-687`）：加/叠 Buff 并返回 `(visible, ClientBuff 视图)`。
/// 状态变更与发包分离：调用方在拿到视图后自行下发 `S.AddBuff`。
#[allow(clippy::too_many_arguments)]
pub fn apply_buff_to_character(
    guard: &mut RuntimeState,
    account: &str,
    char_index: i32,
    object_id: u32,
    caster_name: &str,
    caster_object_id: u32,
    buff_type: u8,
    duration_ms: i64,
    stats: Vec<(u8, i32)>,
    values: Vec<i32>,
) -> Option<(bool, rustcrystal_common::protocol::ClientBuffView)> {
    let info = rustcrystal_common::data::buff_info(buff_type)?;
    let now = guard.time_ms as i64;
    let (map, cx, cy) = {
        let c = guard.accounts.get(account)?.characters.iter().find(|c| c.index == char_index)?;
        (c.map.clone(), c.x, c.y)
    };
    let in_safe = pk::in_safe_zone(guard, &map, cx, cy);
    let character = guard.accounts.get_mut(account)?
        .characters.iter_mut().find(|c| c.index == char_index)?;

    if let Some(buff) = character.buffs.iter_mut().find(|b| b.buff_type == buff_type) {
        // 已存在：按 BuffStackType 叠层（C# `switch (buff.StackType)`）。
        match info.stack_type {
            rustcrystal_common::data::buff_stack::RESET_DURATION => buff.expire_time_ms = duration_ms,
            rustcrystal_common::data::buff_stack::STACK_DURATION => {
                buff.expire_time_ms = buff.expire_time_ms.saturating_add(duration_ms);
            }
            rustcrystal_common::data::buff_stack::STACK_STAT => merge_stats(&mut buff.stats, &stats),
            rustcrystal_common::data::buff_stack::STACK_STAT_AND_DURATION => {
                merge_stats(&mut buff.stats, &stats);
                buff.expire_time_ms = buff.expire_time_ms.saturating_add(duration_ms);
            }
            rustcrystal_common::data::buff_stack::RESET_STAT => buff.stats = stats,
            rustcrystal_common::data::buff_stack::RESET_STAT_AND_DURATION => {
                buff.expire_time_ms = duration_ms;
                buff.stats = stats;
            }
            _ => {}
        }
        if info.has_property(rustcrystal_common::data::buff_property::PAUSE_IN_SAFE_ZONE) && in_safe {
            buff.paused = true;
        }
        buff.values = values;
        if buff.caster_object_id == 0 {
            buff.caster_name = caster_name.to_string();
            buff.caster_object_id = caster_object_id;
        }
        let view = buff.client_view(info.visible);
        return Some((info.visible, view));
    }

    let mut buff = CharacterBuff {
        buff_type,
        object_id,
        expire_time_ms: duration_ms,
        infinite: info.stack_type == rustcrystal_common::data::buff_stack::INFINITE,
        paused: false,
        caster_name: caster_name.to_string(),
        caster_object_id,
        stats,
        values,
        flag_for_removal: false,
        last_time_ms: now,
        next_time_ms: 0,
    };
    if info.has_property(rustcrystal_common::data::buff_property::PAUSE_IN_SAFE_ZONE) && in_safe {
        buff.paused = true;
    }
    let view = buff.client_view(info.visible);
    character.buffs.push(buff);
    Some((info.visible, view))
}

/// 给玩家加 Buff 并下发 `S.AddBuff`（本人；`Visible` 时广播），
/// `MagicShield`/`ElementalBarrier` 按 C# `HumanObject.AddBuff`（`HumanObject.cs:7591-7608`）
/// 另广播 `S.ObjectEffect{...Up}`。
#[allow(clippy::too_many_arguments)]
pub fn add_buff_player(
    guard: &mut RuntimeState,
    account: &str,
    char_index: i32,
    caster_name: &str,
    caster_object_id: u32,
    buff_type: u8,
    duration_ms: i64,
    stats: Vec<(u8, i32)>,
    values: Vec<i32>,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
) -> Option<rustcrystal_common::protocol::ClientBuffView> {
    let (sid, object_id) = session_of_character(guard, account, char_index)?;
    let (visible, view) = apply_buff_to_character(
        guard, account, char_index, object_id, caster_name, caster_object_id,
        buff_type, duration_ms, stats, values,
    )?;
    let packet = ServerMessage::AddBuff(view.clone());
    direct.push((sid, packet.clone()));
    if visible {
        broadcast.push(packet);
    }
    match buff_type {
        rustcrystal_common::data::buff_type::MAGIC_SHIELD => {
            broadcast.push(object_effect(object_id, spell_effect::MAGIC_SHIELD_UP));
        }
        rustcrystal_common::data::buff_type::ELEMENTAL_BARRIER => {
            broadcast.push(object_effect(object_id, spell_effect::ELEMENTAL_BARRIER_UP));
        }
        rustcrystal_common::data::buff_type::HIDING => {
            // C# `MapObject.AddBuff`：Hiding 使目标 `Hidden = true` 并广播 `S.ObjectHidden`。
            set_player_hidden(guard, account, char_index, true, broadcast);
        }
        _ => {}
    }
    Some(view)
}

/// C# `MapObject.RemoveBuff`（`MapObject.cs:692-715`）：标记移除并清零剩余时间，
/// 下一次 `process_buffs` 发包 `S.RemoveBuff` 并真正删除。
#[allow(dead_code)]
pub fn remove_buff_player(guard: &mut RuntimeState, account: &str, char_index: i32, buff_type: u8) {
    if let Some(character) = guard.accounts.get_mut(account)
        .and_then(|a| a.characters.iter_mut().find(|c| c.index == char_index))
    {
        for buff in character.buffs.iter_mut().filter(|b| b.buff_type == buff_type) {
            buff.flag_for_removal = true;
            buff.paused = false;
            buff.expire_time_ms = 0;
        }
    }
}

/// C# `HumanObject.ProcessBuffs`（`HumanObject.cs:401-500`）：
/// 每 1000ms 按经过时间扣减 `ExpireTime`；到期或标记移除时删除并下发 `S.RemoveBuff`
/// （`Info.Visible` 时广播），按类型补 `S.ObjectEffect{...Down}` / `S.SetConcentration`；
/// `PauseInSafeZone` 属性的 Buff 进出安全区时切换暂停并发 `S.PauseBuff`。
fn process_buffs(
    guard: &mut RuntimeState,
    current_map: &str,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
    logs: &mut Vec<String>,
) {
    let now = guard.time_ms as i64;
    let targets: Vec<(u64, u32, String, i32)> = guard.sessions.values()
        .filter(|s| s.stage == Stage::Game && s.world_ready)
        .filter_map(|s| {
            Some((s.id, s.object_id, s.account.clone()?, s.char_index?))
        })
        .collect();
    for (sid, object_id, account, index) in targets {
        let Some((map, cx, cy)) = guard.accounts.get(&account)
            .and_then(|a| a.characters.iter().find(|c| c.index == index))
            .map(|c| (c.map.clone(), c.x, c.y))
        else { continue };
        if map != current_map || guard.sessions.get(&sid).map(|s| s.object_id) != Some(object_id) {
            continue;
        }
        let in_safe = pk::in_safe_zone(guard, current_map, cx, cy);
        let Some(character) = guard.accounts.get_mut(&account)
            .and_then(|a| a.characters.iter_mut().find(|c| c.index == index))
        else { continue };
        let mut i = character.buffs.len();
        while i > 0 {
            i -= 1;
            {
                let buff = &mut character.buffs[i];
                // 安全区暂停/恢复（C# HumanObject.cs:370-390 / 7620-7640）。
                if let Some(info) = rustcrystal_common::data::buff_info(buff.buff_type) {
                    if info.has_property(rustcrystal_common::data::buff_property::PAUSE_IN_SAFE_ZONE)
                        && buff.paused != in_safe
                    {
                        buff.paused = in_safe;
                        direct.push((sid, ServerMessage::PauseBuff {
                            buff_type: buff.buff_type, object_id, paused: in_safe,
                        }));
                    }
                }
                if buff.next_time_ms > now {
                    continue;
                }
                let infinite = rustcrystal_common::data::buff_info(buff.buff_type)
                    .map(|info| info.stack_type == rustcrystal_common::data::buff_stack::INFINITE)
                    .unwrap_or(false);
                if !buff.paused && !infinite {
                    let change = now - buff.last_time_ms;
                    buff.expire_time_ms -= change;
                }
                buff.last_time_ms = now;
                buff.next_time_ms = now + 1000;
                if (buff.expire_time_ms > 0 || infinite) && !buff.flag_for_removal {
                    continue;
                }
            }
            let removed = character.buffs.remove(i);
            let visible = rustcrystal_common::data::buff_info(removed.buff_type)
                .map(|info| info.visible).unwrap_or(false);
            direct.push((sid, ServerMessage::RemoveBuff {
                buff_type: removed.buff_type, object_id,
            }));
            if visible {
                broadcast.push(ServerMessage::RemoveBuff {
                    buff_type: removed.buff_type, object_id,
                });
            }
            match removed.buff_type {
                rustcrystal_common::data::buff_type::MAGIC_SHIELD => {
                    broadcast.push(object_effect(object_id, spell_effect::MAGIC_SHIELD_DOWN));
                }
                rustcrystal_common::data::buff_type::ELEMENTAL_BARRIER => {
                    broadcast.push(object_effect(object_id, spell_effect::ELEMENTAL_BARRIER_DOWN));
                }
                rustcrystal_common::data::buff_type::CONCENTRATION => {
                    direct.push((sid, ServerMessage::SetConcentration {
                        object_id, enabled: false, interrupted: false,
                    }));
                }
                rustcrystal_common::data::buff_type::HIDING => {
                    // C# `MapObject.RemoveBuff`：没有其它隐身类 Buff 时 `Hidden = false`。
                    if !character.buffs.iter().any(|b| b.buff_type == buff_type::HIDING) {
                        character.hidden = false;
                        broadcast.push(ServerMessage::ObjectHidden { object_id, hidden: false });
                    }
                }
                _ => {}
            }
            logs.push(format!("[技能] Buff {} 到期移除", removed.buff_type));
        }
    }
}

/// 生成地面法术对象并广播 `S.ObjectSpell`（C# `Map.AddObject(SpellObject)` → `Spawned()`）。
/// `tick_time_ms/start_time_ms` 与 C# 新建 `SpellObject` 的默认 0 一致：下一 tick 立即首次结算。
/// `cast_x/cast_y` 为 C# `SpellObject.CastLocation`：PoisonCloud/HealingCircle 的 `GetInfo`
/// 使用 CastLocation，其余技能用 CurrentLocation（`SpellObject.cs:503-548`）。
#[allow(clippy::too_many_arguments)]
pub fn spawn_spell_object(
    guard: &mut RuntimeState,
    caster: &CasterSnapshot,
    spell: u8,
    x: i32,
    y: i32,
    cast_x: i32,
    cast_y: i32,
    direction: u8,
    param: bool,
    value: i32,
    tick_speed_ms: u64,
    bonus_dmg: i32,
    duration_ms: u64,
    show: bool,
    target_object_id: u32,
    broadcast: &mut Vec<ServerMessage>,
) -> u32 {
    let object_id = guard.next_spell_object_id;
    guard.next_spell_object_id = guard.next_spell_object_id.wrapping_add(1).max(1);
    let now = guard.time_ms;
    let object = SpellObject {
        object_id,
        map: caster.map.clone(),
        x,
        y,
        cast_x,
        cast_y,
        spell,
        direction,
        param,
        target_object_id,
        caster_session: caster.session_id,
        caster_account: caster.account.clone(),
        caster_index: caster.char_index,
        caster_object_id: caster.object_id,
        value,
        tick_speed_ms,
        bonus_dmg,
        tick_time_ms: 0,
        start_time_ms: 0,
        expire_time_ms: now + duration_ms,
        show,
        decoration: false,
    };
    let (mx, my) = if matches!(spell, spell::POISON_CLOUD | spell::HEALING_CIRCLE) {
        (cast_x, cast_y)
    } else {
        (x, y)
    };
    broadcast.push(ServerMessage::ObjectSpell {
        object_id, x: mx, y: my, spell, direction, param,
    });
    guard.spell_objects.push(object);
    object_id
}

/// 以地面法术的施法者为攻击者构造 `PendingMagic`（供复用的 `apply_magic_damage_*` 使用）。
fn spell_object_attacker(so: &SpellObject) -> PendingMagic {
    PendingMagic {
        due_ms: 0,
        map: so.map.clone(),
        caster_session: so.caster_session,
        caster_account: so.caster_account.clone(),
        caster_index: so.caster_index,
        caster_object_id: so.caster_object_id,
        spell: so.spell,
        level: 0,
        kind: PendingMagicKind::SingleDamage {
            target: MagicTargetRef::Player(so.caster_session),
            target_x: so.x,
            target_y: so.y,
            damage: so.value,
        },
    }
}

/// C# `SpellObject.ProcessSpell`（`SpellObject.cs:123-500`）当前已接入的分支。
fn spell_object_process(
    guard: &mut RuntimeState,
    so: &SpellObject,
    target: MagicTargetRef,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
    logs: &mut Vec<String>,
) {
    if guard.time_ms < so.start_time_ms {
        return;
    }
    match so.spell {
        spell::FIRE_WALL => {
            // `SpellObject.cs:140-151`：玩家/怪物、未死亡、`IsAttackTarget(Caster)` → `Attacked(MAC)`。
            let attacker = spell_object_attacker(so);
            match target {
                MagicTargetRef::Monster(id) => {
                    if !monster_is_attack_target(guard, so.caster_session, id) {
                        return;
                    }
                    apply_magic_damage_monster(
                        guard, &attacker, id, so.x, so.y, so.value, direct, broadcast, logs,
                    );
                }
                MagicTargetRef::Player(sid) => {
                    if !pk::is_attack_target(guard, so.caster_session, sid) {
                        return;
                    }
                    apply_magic_damage_player(
                        guard, &attacker, sid, so.x, so.y, so.value, direct, broadcast, logs,
                    );
                }
            }
        }
        spell::POISON_CLOUD => {
            // `SpellObject.cs:152-170`：可攻击玩家/怪物 → `Attacked(Caster, Value, MAC, false)`；
            // 未死亡则 `ApplyPoison(Green, Duration=12, TickSpeed=TickSpeed,
            // Value=(MinSC+MaxSC)/2 + BonusDmg)`。
            let attacker = spell_object_attacker(so);
            let poison_value = get_character(guard, so.caster_session)
                .map(|c| {
                    let d = guard.derived_stats(c);
                    (d.min_sc + d.max_sc) / 2 + so.bonus_dmg
                })
                .unwrap_or(so.bonus_dmg);
            let poison = Poison {
                owner_session: Some(so.caster_session),
                owner_object_id: so.caster_object_id,
                ptype: poison_type::GREEN,
                value: poison_value,
                duration: 12,
                time: 0,
                tick_time: 0,
                tick_speed: so.tick_speed_ms as i64,
            };
            match target {
                MagicTargetRef::Monster(id) => {
                    if !monster_is_attack_target(guard, so.caster_session, id) {
                        return;
                    }
                    apply_magic_damage_monster(
                        guard, &attacker, id, so.x, so.y, so.value, direct, broadcast, logs,
                    );
                    let alive = guard.world.monsters.get(&id).map(|m| m.hp > 0).unwrap_or(false);
                    if alive {
                        apply_poison_monster(guard, id, poison, Some(so.caster_session), false, false, broadcast);
                    }
                }
                MagicTargetRef::Player(sid) => {
                    if !pk::is_attack_target(guard, so.caster_session, sid) {
                        return;
                    }
                    apply_magic_damage_player(
                        guard, &attacker, sid, so.x, so.y, so.value, direct, broadcast, logs,
                    );
                    let alive = get_character(guard, sid).map(|c| !c.dead).unwrap_or(false);
                    if alive {
                        apply_poison_player(guard, sid, poison, Some(so.caster_session), false, false, broadcast);
                    }
                }
            }
        }
        spell::HEALING_CIRCLE => {
            // `SpellObject.cs:379-407`：自身/队友/队友宠物未满血且无 HealAmount → +25 并广播
            // `ObjectEffect{Healing}`；否则可攻击目标 → `Struck(Value, AC)` + 减速毒。
            let caster_sid = so.caster_session;
            match target {
                MagicTargetRef::Player(sid) => {
                    let friendly = sid == caster_sid || same_group(guard, caster_sid, sid);
                    if friendly {
                        let max_hp = get_character(guard, sid)
                            .map(|c| {
                                let d = guard.derived_stats(c);
                                d.max_hp
                            })
                            .unwrap_or(0);
                        let eligible = get_character(guard, sid)
                            .map(|c| !c.dead && c.heal_amount == 0 && c.hp < max_hp)
                            .unwrap_or(false);
                        if eligible {
                            if let Some(c) = character_mut_by_session(guard, sid) {
                                c.heal_amount = 25;
                                let oid = guard.sessions.get(&sid).map(|s| s.object_id).unwrap_or(0);
                                broadcast.push(object_effect(oid, spell_effect::HEALING));
                            }
                        }
                    } else if pk::is_attack_target(guard, caster_sid, sid) {
                        let dead = get_character(guard, sid).map(|c| c.dead).unwrap_or(true);
                        if dead || so.value == 0 {
                            return;
                        }
                        let attacker = spell_object_attacker(so);
                        apply_magic_damage_player(
                            guard, &attacker, sid, so.x, so.y, so.value, direct, broadcast, logs,
                        );
                        let alive = get_character(guard, sid).map(|c| !c.dead).unwrap_or(false);
                        if alive {
                            let slow = Poison {
                                owner_session: Some(caster_sid),
                                owner_object_id: so.caster_object_id,
                                ptype: poison_type::SLOW,
                                value: 0,
                                duration: 4,
                                time: 0,
                                tick_time: 0,
                                tick_speed: 1000,
                            };
                            apply_poison_player(guard, sid, slow, Some(caster_sid), false, true, broadcast);
                            reset_operate_time(guard, MagicTargetRef::Player(sid));
                        }
                    }
                }
                MagicTargetRef::Monster(id) => {
                    let friendly = guard.world.monsters.get(&id)
                        .filter(|m| m.is_pet)
                        .and_then(|m| m.owner_session)
                        .map(|owner| owner == caster_sid || same_group(guard, caster_sid, owner))
                        .unwrap_or(false);
                    if friendly {
                        let eligible = guard.world.monsters.get(&id)
                            .map(|m| m.hp > 0 && m.heal_amount == 0 && m.hp < m.max_hp)
                            .unwrap_or(false);
                        if eligible {
                            if let Some(m) = guard.world.monsters.get_mut(&id) {
                                m.heal_amount = 25;
                            }
                            broadcast.push(object_effect(id, spell_effect::HEALING));
                        }
                    } else if monster_is_attack_target(guard, caster_sid, id) {
                        if so.value == 0 {
                            return;
                        }
                        let attacker = spell_object_attacker(so);
                        apply_magic_damage_monster(
                            guard, &attacker, id, so.x, so.y, so.value, direct, broadcast, logs,
                        );
                        let alive = guard.world.monsters.get(&id).map(|m| m.hp > 0).unwrap_or(false);
                        if alive {
                            let extra = next_int(guard, 5);
                            let slow = Poison {
                                owner_session: Some(caster_sid),
                                owner_object_id: so.caster_object_id,
                                ptype: poison_type::SLOW,
                                value: 0,
                                duration: 5 + extra as i64,
                                time: 0,
                                tick_time: 0,
                                tick_speed: 1000,
                            };
                            apply_poison_monster(guard, id, slow, Some(caster_sid), false, true, broadcast);
                            reset_operate_time(guard, MagicTargetRef::Monster(id));
                        }
                    }
                }
            }
        }
        // 其余地面法术（Blizzard/MeteorStrike/ExplosiveTrap 等）在后续阶段接入（见 UNFINISHED）。
        _ => {}
    }
}

/// C# `SpellObject.Process`（`SpellObject.cs:60-121`）+ `Map.Process` 对 `Spells` 的逐帧处理：
/// 到 `ExpireTime`（或依赖施法者的法术失去施法者/施法者离图）时移除并广播 `S.ObjectRemove`；
/// TrapHexagon 目标存活且未到 `ExpireTime` 时保留；Reincarnation 到期写回施法者状态并发
/// `S.CancelReincarnation`；否则按 `TickSpeed` 对所在格对象执行 `ProcessSpell`。
fn process_spell_objects(
    guard: &mut RuntimeState,
    current_map: &str,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
    logs: &mut Vec<String>,
) {
    let now = guard.time_ms;
    let mut kept = Vec::new();
    for mut so in std::mem::take(&mut guard.spell_objects) {
        if so.map != current_map {
            kept.push(so);
            continue;
        }
        // TrapHexagon / Trap：目标仍被 ShockTime 覆盖且未到 ExpireTime 时保留
        // （`SpellObject.cs:61-66`：`if (Envir.Time < ExpireTime && ob.ShockTime != 0) return;`）。
        if so.spell == spell::TRAP_HEXAGON && so.target_object_id != 0 {
            let target = guard.world.monsters.get(&so.target_object_id);
            let keep = now < so.expire_time_ms
                && target.map(|m| m.shock_time_ms != 0 && m.hp > 0).unwrap_or(false);
            if keep {
                kept.push(so);
                continue;
            }
        }
        let caster_alive = guard.sessions.get(&so.caster_session)
            .map(|s| s.stage == Stage::Game).unwrap_or(false);
        let caster_on_map = caster_alive
            && guard.character_map(so.caster_session).as_deref() == Some(current_map);
        let needs_caster = matches!(so.spell,
            spell::FIRE_WALL | spell::PORTAL | spell::EXPLOSIVE_TRAP
            | spell::REINCARNATION | spell::HEALING_CIRCLE);
        let expired = now > so.expire_time_ms
            || (needs_caster && !caster_alive)
            || (so.spell == spell::FIRE_WALL && !caster_on_map);
        if expired {
            if so.spell == spell::REINCARNATION {
                // 到期：`ReincarnationReady = true`、`ReincarnationExpireTime = now + 6000`；
                // Despawn 时 `ActiveReincarnation = false` 并向施法者发 `S.CancelReincarnation`。
                if let Some(character) = character_mut_by_session(guard, so.caster_session) {
                    character.reincarnation_ready = true;
                    character.reincarnation_expire_time_ms = now + 6000;
                    character.active_reincarnation = false;
                }
                direct.push((so.caster_session, ServerMessage::CancelReincarnation));
            }
            broadcast.push(ServerMessage::ObjectRemove { object_id: so.object_id });
            logs.push(format!("[技能] 地面法术 {} 消失", so.spell));
            continue;
        }
        // C# `SpellObject.Process`：`Spell == Reincarnation && !Caster.ActiveReincarnation`
        // 时移除对象，Despawn 发 `S.CancelReincarnation`。
        if so.spell == spell::REINCARNATION {
            let active = guard.sessions.get(&so.caster_session)
                .and_then(|s| {
                    let account = s.account.clone()?;
                    let index = s.char_index?;
                    guard.accounts.get(&account)?.characters.iter()
                        .find(|c| c.index == index).map(|c| c.active_reincarnation)
                })
                .unwrap_or(false);
            if caster_alive && !active {
                if let Some(c) = character_mut_by_session(guard, so.caster_session) {
                    c.active_reincarnation = false;
                }
                direct.push((so.caster_session, ServerMessage::CancelReincarnation));
                broadcast.push(ServerMessage::ObjectRemove { object_id: so.object_id });
                logs.push(format!("[技能] 复生中断"));
                continue;
            }
        }
        if so.decoration || now < so.tick_time_ms {
            kept.push(so);
            continue;
        }
        so.tick_time_ms = now + so.tick_speed_ms;
        for target in cell_targets(guard, so.x, so.y) {
            spell_object_process(guard, &so, target, direct, broadcast, logs);
        }
        kept.push(so);
    }
    guard.spell_objects = kept;
}

/// C# `target.OperateTime = 0`：把目标的调度时刻清零，使其下一帧立即被处理
/// （`Envir.cs:2338` 的 `Time > OperateTime` 判定）。Rust 每个世界 tick 处理所有怪物/玩家，
/// 这里保留同名字段与清零语义，方便后续技能与 C# 对照。
#[allow(dead_code)]
pub fn reset_operate_time(guard: &mut RuntimeState, target: MagicTargetRef) {
    match target {
        MagicTargetRef::Monster(id) => {
            if let Some(monster) = guard.world.monsters.get_mut(&id) {
                monster.operate_time_ms = 0;
            }
        }
        MagicTargetRef::Player(sid) => {
            let target = guard.sessions.get(&sid)
                .and_then(|s| Some((s.account.clone()?, s.char_index?)));
            if let Some((account, index)) = target {
                if let Some(character) = guard.accounts.get_mut(&account)
                    .and_then(|a| a.characters.iter_mut().find(|c| c.index == index))
                {
                    character.operate_time_ms = 0;
                }
            }
        }
    }
}

/// 施法者快照（避免在遍历 `sessions` / `world` 时与 `accounts` 的可变借用冲突）。
#[derive(Clone, Debug)]
pub struct CasterSnapshot {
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

/// C# `Map.ValidPoint` / `Cell.Valid`（`Map.cs:698,2602`）：地图内且属性为 `Walk` 的格。
/// 群攻/直线/群疗逐格取目标前都先判断它。
fn cell_valid(guard: &RuntimeState, x: i32, y: i32) -> bool {
    guard.grid.as_ref().map(|g| g.is_walkable(x, y)).unwrap_or(false)
}

/// 取指定格上的怪物与玩家（按进入地图顺序，对应 C# `cell.Objects` 追加序；
/// 未分配顺序号的对象（顺序号 0）排在已分配之后，再按对象 ID 兜底）。
fn cell_targets(guard: &RuntimeState, x: i32, y: i32) -> Vec<MagicTargetRef> {
    let mut out: Vec<((u64, u32), MagicTargetRef)> = Vec::new();
    for (&id, monster) in guard.world.monsters.iter() {
        if monster.hp > 0 && monster.x == x && monster.y == y {
            let seq = if monster.enter_seq == 0 { u64::MAX } else { monster.enter_seq };
            out.push(((seq, id), MagicTargetRef::Monster(id)));
        }
    }
    for session in guard.sessions.values() {
        if session.stage != Stage::Game || !session.world_ready {
            continue;
        }
        let Some(account) = session.account.as_ref() else { continue };
        let Some(index) = session.char_index else { continue };
        let Some(character) = guard.accounts.get(account)
            .and_then(|a| a.characters.iter().find(|c| c.index == index))
        else { continue };
        if character.map == guard.current_map && character.x == x && character.y == y {
            let seq = if character.enter_seq == 0 { u64::MAX } else { character.enter_seq };
            out.push(((seq, session.object_id), MagicTargetRef::Player(session.id)));
        }
    }
    out.sort_by_key(|(key, _)| *key);
    out.into_iter().map(|(_, target)| target).collect()
}

/// C# `spellTargetLock ? (target != null ? target.CurrentLocation : location) : location`
///（`HumanObject.cs:3644,3663`）：有合法目标时取目标当前位置，否则退回请求坐标。
fn locked_location(
    guard: &RuntimeState,
    snap: &CasterSnapshot,
    target: Option<MagicTargetRef>,
    req: &CastRequest,
) -> (i32, i32) {
    if req.spell_target_lock {
        if let Some(t) = target {
            if let Some((map, x, y)) = target_position(guard, t) {
                if map == snap.map {
                    return (x, y);
                }
            }
        }
    }
    (req.x, req.y)
}

fn target_is_undead(guard: &RuntimeState, target: MagicTargetRef) -> bool {
    match target {
        MagicTargetRef::Monster(id) => guard.world.monsters.get(&id).map(|m| m.undead).unwrap_or(false),
        MagicTargetRef::Player(_) => false,
    }
}

/// `MagicInfo.GetDamage(GetAttackPower(MinMC, MaxMC))`（法师技能统一取 MC 攻击力）。
fn cast_damage_mc(
    guard: &mut RuntimeState,
    info: &MagicInfo,
    level: u8,
    stats: &CharacterDerived,
) -> i32 {
    let base = get_attack_power(guard, stats.min_mc, stats.max_mc, stats.luck);
    magic_damage(guard, info, level, base)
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
            match find_amulet(guard, &snap, 1, 0) {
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
                            consume_item(guard, &snap, pos, uid, 1, direct);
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
                            map: snap.map.clone(),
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
        spell::MASS_HEALING => {
            // C# `MassHealing(magic, spellTargetLock ? target.CurrentLocation : location)`。
            let (cx, cy) = locked_location(guard, &snap, target, &req);
            let base = get_attack_power(guard, stats.min_sc, stats.max_sc, stats.luck);
            let amount = magic_damage(guard, &info, level, base);
            guard.pending_magic.push(PendingMagic {
                due_ms: now + 500,
                map: snap.map.clone(),
                caster_session: session_id,
                caster_account: snap.account.clone(),
                caster_index: snap.char_index,
                caster_object_id: snap.object_id,
                spell: req.spell,
                level,
                kind: PendingMagicKind::AreaHeal { x: cx, y: cy, amount },
            });
        }
        spell::HELL_FIRE => {
            // C# `HellFire(magic)`（`HumanObject.cs:4192`）：+500ms、4 步；3 级额外 +1/-1 方向两条线。
            let damage = cast_damage_mc(guard, &info, level, &stats);
            let dir = req.direction % 8;
            let mut dirs = vec![dir];
            if level == 3 {
                dirs.push((dir + 1) % 8);
                dirs.push((dir + 7) % 8);
            }
            for d in dirs {
                guard.pending_magic.push(PendingMagic {
                    due_ms: now + 500,
                    map: snap.map.clone(),
                    caster_session: session_id,
                    caster_account: snap.account.clone(),
                    caster_index: snap.char_index,
                    caster_object_id: snap.object_id,
                    spell: req.spell,
                    level,
                    kind: PendingMagicKind::HellFireStep {
                        location_x: snap.x,
                        location_y: snap.y,
                        dir: d,
                        remaining: 4,
                        damage,
                    },
                });
            }
        }
        spell::FIRE_BANG | spell::ICE_STORM => {
            // C# `FireBang(magic, spellTargetLock ? target.CurrentLocation : location)`：
            // 目标点 3×3（`Map.cs:1013-1058`）。
            let (cx, cy) = locked_location(guard, &snap, target, &req);
            let damage = cast_damage_mc(guard, &info, level, &stats);
            guard.pending_magic.push(PendingMagic {
                due_ms: now + 500,
                map: snap.map.clone(),
                caster_session: session_id,
                caster_account: snap.account.clone(),
                caster_index: snap.char_index,
                caster_object_id: snap.object_id,
                spell: req.spell,
                level,
                kind: PendingMagicKind::AreaDamage {
                    x: cx, y: cy, radius: 1, damage, thunder_storm: false,
                },
            });
        }
        spell::LIGHTNING => {
            // C# `Lightning(magic)`：从施法位置沿 Direction 推进 6 格（`Map.cs:1251-1282`）。
            let damage = cast_damage_mc(guard, &info, level, &stats);
            guard.pending_magic.push(PendingMagic {
                due_ms: now + 500,
                map: snap.map.clone(),
                caster_session: session_id,
                caster_account: snap.account.clone(),
                caster_index: snap.char_index,
                caster_object_id: snap.object_id,
                spell: req.spell,
                level,
                kind: PendingMagicKind::LineDamage {
                    x: snap.x,
                    y: snap.y,
                    dir: req.direction % 8,
                    steps: 6,
                    damage,
                },
            });
        }
        spell::THUNDER_STORM | spell::FLAME_FIELD => {
            // C# `ThunderStorm(magic)` / `FlameField`：以施法位置为中心 5×5（`Map.cs:1365-1407`）。
            let damage = cast_damage_mc(guard, &info, level, &stats);
            guard.pending_magic.push(PendingMagic {
                due_ms: now + 500,
                map: snap.map.clone(),
                caster_session: session_id,
                caster_account: snap.account.clone(),
                caster_index: snap.char_index,
                caster_object_id: snap.object_id,
                spell: req.spell,
                level,
                kind: PendingMagicKind::AreaDamage {
                    x: snap.x,
                    y: snap.y,
                    radius: 2,
                    damage,
                    thunder_storm: req.spell == spell::THUNDER_STORM,
                },
            });
        }
        spell::ENERGY_REPULSOR | spell::POISONING | spell::SUMMON_SKELETON
        | spell::SUMMON_SHINSU | spell::SUMMON_HOLY_DEVA | spell::HIDING | spell::MASS_HIDING
        | spell::SOUL_SHIELD | spell::BLESSED_ARMOUR | spell::PURIFICATION | spell::REVELATION
        | spell::POISON_CLOUD | spell::TRAP_HEXAGON | spell::REINCARNATION | spell::HALLUCINATION
        | spell::ENERGY_SHIELD | spell::ULTIMATE_ENHANCER | spell::PLAGUE | spell::CURSE
        | spell::PET_ENHANCER | spell::HEALING_CIRCLE => {
            let ctx = CastCtx {
                snap: &snap, info: &info, level, stats: &stats, req: &req, now,
            };
            cast_taoist_spell(
                guard, &ctx, req.spell, target, &mut cast, &mut target_id,
                direct, broadcast, logs,
            );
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
        map: snap.map.clone(),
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
/// C# `HumanObject.GetAmulet(count, shape)`（`HumanObject.cs:6968-6988`）：
/// 装备栏（含快捷栏，`equipment` 0..14）中 `Type == Amulet`、`Shape == shape`、`Count >= count` 的道具。
fn find_amulet(
    guard: &RuntimeState,
    snap: &CasterSnapshot,
    count: u16,
    shape: u16,
) -> Option<(usize, u64)> {
    let character = guard.accounts.get(&snap.account)?
        .characters.iter().find(|c| c.index == snap.char_index)?;
    for (pos, slot) in character.equipment.iter().enumerate() {
        let Some(item) = slot.as_ref() else { continue };
        let Some(info) = guard.entities.items.get(&item.item_index) else { continue };
        if info.kind == 8 && info.shape == shape && item.count >= count {
            return Some((pos, item.unique_id));
        }
    }
    None
}

/// C# `HumanObject.GetPoison(count, shape)`（`HumanObject.cs:6990-7015`）：
/// `shape == 0` 时匹配毒药 shape 1/2 任意一个；返回 `(槽位, unique_id, 实际 shape)`。
fn find_poison(
    guard: &RuntimeState,
    snap: &CasterSnapshot,
    count: u16,
    shape: u16,
) -> Option<(usize, u64, u8)> {
    let character = guard.accounts.get(&snap.account)?
        .characters.iter().find(|c| c.index == snap.char_index)?;
    for (pos, slot) in character.equipment.iter().enumerate() {
        let Some(item) = slot.as_ref() else { continue };
        let Some(info) = guard.entities.items.get(&item.item_index) else { continue };
        if info.kind != 8 || item.count < count {
            continue;
        }
        let matched = if shape == 0 {
            info.shape == 1 || info.shape == 2
        } else {
            info.shape == shape
        };
        if matched {
            return Some((pos, item.unique_id, info.shape as u8));
        }
    }
    None
}

/// C# `HumanObject.ConsumeItem(item, count)`（`HumanObject.cs:1377`）：数量减 `count`，
/// 回 `S.DeleteItem { UniqueID, Count: count }`；归零时清空所在槽位。
fn consume_item(
    guard: &mut RuntimeState,
    snap: &CasterSnapshot,
    pos: usize,
    unique_id: u64,
    count: u16,
    direct: &mut Vec<(u64, ServerMessage)>,
) {
    if let Some(character) = character_mut(guard, &snap.account, snap.char_index) {
        if let Some(slot) = character.equipment.get_mut(pos) {
            let remove = slot.as_ref().map(|it| it.count <= count).unwrap_or(false);
            if remove {
                *slot = None;
            } else if let Some(item) = slot.as_mut() {
                item.count -= count;
            }
        }
    }
    direct.push((snap.session_id, ServerMessage::DeleteItem { unique_id, count }));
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
        // C# 延时动作挂在施法时的 `CurrentMap.ActionList` 上，按施法地图结算。
        if pending.map != current_map {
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

    // 3. Buff 计时与到期移除（C# `HumanObject.ProcessBuffs`，`HumanObject.cs:401-500`）。
    process_buffs(guard, &current_map, direct, broadcast, logs);

    // 4. 地面法术对象（C# `Map.Process` 的 `Spells` 逐帧处理）。
    process_spell_objects(guard, &current_map, direct, broadcast, logs);

    // 5. 延时治疗 `HealAmount` 结算（C# `HumanObject.Process`，`HumanObject.cs:625`）。
    process_heal_regen(guard, &current_map, direct, broadcast);

    // 6. 中毒逐跳结算（C# `HumanObject.ProcessPoison` / `MonsterObject.ProcessPoison`）。
    process_poisons(guard, &current_map, direct, broadcast, logs);

    // 7. 怪物 Buff 计时与到期（C# `MonsterObject` 的 `ProcessBuffs`）。
    process_monster_buffs(guard, broadcast);

    // 8. 复生状态超时/失效清理（C# `HumanObject.Process`，`HumanObject.cs:277-289`）。
    process_reincarnation_timeouts(guard, direct, logs);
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
        PendingMagicKind::HellFireStep { location_x, location_y, dir, remaining, damage } => {
            // C# `Map.CompleteMagic` HellFire 分支（`Map.cs:937-980`）：
            // `location = PointMove(data[3], dir, 1); count = data[5] - 1; if (!ValidPoint) return;`
            // `if (count > 0) 重排 +100ms；再对当前格内可攻击目标 Attacked(value, MAC)`。
            let (nx, ny) = point_move(*location_x, *location_y, *dir);
            let remaining = remaining.saturating_sub(1);
            if !cell_valid(guard, nx, ny) {
                return;
            }
            if remaining > 0 {
                guard.pending_magic.push(PendingMagic {
                    due_ms: guard.time_ms + 100,
                    map: pending.map.clone(),
                    caster_session: pending.caster_session,
                    caster_account: pending.caster_account.clone(),
                    caster_index: pending.caster_index,
                    caster_object_id: pending.caster_object_id,
                    spell: pending.spell,
                    level: pending.level,
                    kind: PendingMagicKind::HellFireStep {
                        location_x: nx,
                        location_y: ny,
                        dir: *dir,
                        remaining,
                        damage: *damage,
                    },
                });
            }
            let mut train = false;
            for target in cell_targets(guard, nx, ny) {
                if !is_attack_target(guard, pending.caster_session, target) {
                    continue;
                }
                let dealt = apply_magic_damage_target(
                    guard, pending, target, nx, ny, *damage, direct, broadcast, logs,
                );
                if dealt > 0 {
                    train = true;
                }
            }
            if train {
                grant_level(
                    guard, &pending.caster_account, pending.caster_index,
                    pending.caster_object_id, pending.caster_session, pending.spell, direct,
                );
            }
        }
        PendingMagicKind::AreaDamage { x, y, radius, damage, thunder_storm } => {
            // C# FireBang/IceStorm（`Map.cs:1013-1058`）与 ThunderStorm/FlameField（`Map.cs:1365-1407`）：
            // 逐格跳过 `!cell.Valid`；FireBang/IceStorm 仅 `Attacked > 0` 训练，
            // ThunderStorm 非不死系 `/10` 且命中任意可攻击目标即 `train = true`。
            let mut train = false;
            let radius = *radius;
            for dy in -radius..=radius {
                for dx in -radius..=radius {
                    let (cx, cy) = (*x + dx, *y + dy);
                    if !cell_valid(guard, cx, cy) {
                        continue;
                    }
                    for target in cell_targets(guard, cx, cy) {
                        if !is_attack_target(guard, pending.caster_session, target) {
                            continue;
                        }
                        let value = if *thunder_storm && !target_is_undead(guard, target) {
                            *damage / 10
                        } else {
                            *damage
                        };
                        let dealt = apply_magic_damage_target(
                            guard, pending, target, cx, cy, value, direct, broadcast, logs,
                        );
                        if *thunder_storm || dealt > 0 {
                            train = true;
                        }
                    }
                }
            }
            if train {
                grant_level(
                    guard, &pending.caster_account, pending.caster_index,
                    pending.caster_object_id, pending.caster_session, pending.spell, direct,
                );
            }
        }
        PendingMagicKind::LineDamage { x, y, dir, steps, damage } => {
            // C# Lightning（`Map.cs:1251-1282`）：沿 dir 每步前进 1 格，`!ValidPoint` 继续前进；
            // 每格只打第一个 `IsAttackTarget` 目标（之后 `break` 出对象循环）。
            let (mut lx, mut ly) = (*x, *y);
            let mut train = false;
            for _ in 0..*steps {
                let (nx, ny) = point_move(lx, ly, *dir);
                lx = nx;
                ly = ny;
                if !cell_valid(guard, lx, ly) {
                    continue;
                }
                for target in cell_targets(guard, lx, ly) {
                    if !is_attack_target(guard, pending.caster_session, target) {
                        continue;
                    }
                    let dealt = apply_magic_damage_target(
                        guard, pending, target, lx, ly, *damage, direct, broadcast, logs,
                    );
                    if dealt > 0 {
                        train = true;
                    }
                    break;
                }
            }
            if train {
                grant_level(
                    guard, &pending.caster_account, pending.caster_index,
                    pending.caster_object_id, pending.caster_session, pending.spell, direct,
                );
            }
        }
        PendingMagicKind::AreaHeal { x, y, amount } => {
            // C# MassHealing（`Map.cs:1317-1363`）：3×3 可走格内友方未满血目标
            // `HealAmount = min(ushort.MaxValue, HealAmount + value)`，命中即 `train = true`。
            let mut train = false;
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let (cx, cy) = (*x + dx, *y + dy);
                    if !cell_valid(guard, cx, cy) {
                        continue;
                    }
                    for target in cell_targets(guard, cx, cy) {
                        if !is_friendly_target(guard, pending.caster_session, target) {
                            continue;
                        }
                        match target {
                            MagicTargetRef::Player(sid) => {
                                let Some(character) = get_character(guard, sid) else { continue };
                                let max_hp = guard.derived_stats(character).max_hp;
                                if character.hp >= max_hp {
                                    continue;
                                }
                                if let Some(character) = character_mut_by_session(guard, sid) {
                                    let total = character.heal_amount as i64 + *amount as i64;
                                    character.heal_amount = total.clamp(0, u16::MAX as i64) as u16;
                                }
                            }
                            // 友方宠物（C# `MapObject.HealAmount` 同样挂在 MonsterObject 上）。
                            MagicTargetRef::Monster(id) => {
                                let Some(monster) = guard.world.monsters.get(&id) else { continue };
                                if monster.hp <= 0 || monster.hp >= monster.max_hp {
                                    continue;
                                }
                                if let Some(monster) = guard.world.monsters.get_mut(&id) {
                                    let total = monster.heal_amount as i64 + *amount as i64;
                                    monster.heal_amount = total.clamp(0, u16::MAX as i64) as u16;
                                }
                            }
                        }
                        train = true;
                    }
                }
            }
            if train {
                grant_level(
                    guard, &pending.caster_account, pending.caster_index,
                    pending.caster_object_id, pending.caster_session, pending.spell, direct,
                );
            }
        }
        PendingMagicKind::Poisoning { .. }
        | PendingMagicKind::SummonPet { .. }
        | PendingMagicKind::RecallPet { .. }
        | PendingMagicKind::Hiding { .. }
        | PendingMagicKind::MassHiding { .. }
        | PendingMagicKind::ShieldBuff { .. }
        | PendingMagicKind::Purification { .. }
        | PendingMagicKind::Revelation { .. }
        | PendingMagicKind::PoisonCloud { .. }
        | PendingMagicKind::TrapHexagon { .. }
        | PendingMagicKind::ReincarnationComplete { .. }
        | PendingMagicKind::Hallucination { .. }
        | PendingMagicKind::Curse { .. }
        | PendingMagicKind::PetEnhancer { .. }
        | PendingMagicKind::Plague { .. }
        | PendingMagicKind::HealingCircle { .. } => {
            complete_taoist_magic(guard, pending, direct, broadcast, logs);
        }
    }
}

/// 道士技能延时结算（`HumanObject.CompleteMagic` / `Map.CompleteMagic` 对应分支）。
fn complete_taoist_magic(
    guard: &mut RuntimeState,
    pending: &PendingMagic,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
    logs: &mut Vec<String>,
) {
    let level = pending.level as i32;
    match &pending.kind {
        PendingMagicKind::Poisoning { target, value, shape } => {
            let (target, value, shape) = (*target, *value, *shape);
            if !pending_target_valid(guard, pending, target) {
                return;
            }
            let poison = match shape {
                1 => {
                    let pa = get_character(guard, pending.caster_session)
                        .map(|c| guard.derived_stats(c).poison_attack)
                        .unwrap_or(0);
                    Poison {
                        owner_session: Some(pending.caster_session),
                        owner_object_id: pending.caster_object_id,
                        ptype: poison_type::GREEN,
                        value: value / 15 + level + 1 + next_int(guard, pa),
                        duration: (value * 2 + (level + 1) * 7) as i64,
                        time: 0,
                        tick_time: 0,
                        tick_speed: 2000,
                    }
                }
                2 => Poison {
                    owner_session: Some(pending.caster_session),
                    owner_object_id: pending.caster_object_id,
                    ptype: poison_type::RED,
                    value: 0,
                    duration: (value * 2 + (level + 1) * 7) as i64,
                    time: 0,
                    tick_time: 0,
                    tick_speed: 2000,
                },
                _ => return,
            };
            apply_poison_target(
                guard, target, poison, Some(pending.caster_session), false, true, broadcast,
            );
            reset_operate_time(guard, target);
            grant_level_for_pending(guard, pending, direct);
        }
        PendingMagicKind::SummonPet { pet, front_x, front_y } => {
            let (fx, fy) = (*front_x, *front_y);
            if get_character(guard, pending.caster_session).map(|c| c.dead).unwrap_or(true) {
                return;
            }
            let mut pet = (**pet).clone();
            let (sx, sy) = if cell_valid(guard, fx, fy) {
                (fx, fy)
            } else {
                get_character(guard, pending.caster_session)
                    .map(|c| (c.x, c.y))
                    .unwrap_or((fx, fy))
            };
            pet.x = sx;
            pet.y = sy;
            pet.wake_at = Instant::now() + std::time::Duration::from_millis(1000);
            pet.enter_seq = guard.alloc_enter_seq();
            pet.operate_time_ms = 0;
            let object_id = guard.world.next_object_id;
            guard.world.next_object_id += 1;
            pet.object_id = object_id;
            let packet = world::monster_packet(&pet);
            guard.world.monsters.insert(object_id, pet);
            broadcast.push(packet);
            logs.push(format!("[技能] 召唤兽在 ({sx},{sy}) 出现"));
        }
        PendingMagicKind::RecallPet { pet_id } => {
            let pet_id = *pet_id;
            let Some(pet) = guard.world.monsters.get(&pet_id) else { return };
            let Some(owner_sid) = pet.owner_session else { return };
            let Some(owner) = get_character(guard, owner_sid) else { return };
            // C# `MonsterObject.PetRecall`：主人所在地图为 `NoPets` 时宠物冻结原地，不召回。
            if guard.maps.iter().find(|m| m.file == owner.map)
                .map(|m| m.no_pets).unwrap_or(false)
            {
                let sid = owner_sid;
                direct.push((sid, ServerMessage::Chat {
                    message: format!("{} 无法在此地图召唤宠物。", pet.name), chat_type: 1,
                }));
                return;
            }
            let (ox, oy, odir) = (owner.x, owner.y, owner.direction);
            let (bx, by) = point_move(ox, oy, (odir + 4) % 8);
            let (tx, ty) = if cell_valid(guard, bx, by) { (bx, by) } else { (ox, oy) };
            if pet.x == tx && pet.y == ty {
                return;
            }
            broadcast.push(ServerMessage::ObjectRemove { object_id: pet_id });
            if let Some(pet) = guard.world.monsters.get_mut(&pet_id) {
                pet.x = tx;
                pet.y = ty;
                pet.direction = odir;
            }
            if let Some(pet) = guard.world.monsters.get(&pet_id) {
                broadcast.push(world::monster_packet(pet));
            }
        }
        PendingMagicKind::Hiding { value } => {
            let duration = 1000i64 * (*value as i64);
            let caster_name = caster_display_name(guard, pending);
            add_buff_player(
                guard, &pending.caster_account, pending.caster_index,
                &caster_name, pending.caster_object_id, buff_type::HIDING,
                duration, Vec::new(), Vec::new(), direct, broadcast,
            );
            grant_level_for_pending(guard, pending, direct);
        }
        PendingMagicKind::MassHiding { x, y, value } => {
            let (x, y, value) = (*x, *y, *value);
            let caster_name = caster_display_name(guard, pending);
            let mut train = false;
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let (cx, cy) = (x + dx, y + dy);
                    if !cell_valid(guard, cx, cy) {
                        continue;
                    }
                    for t in cell_targets(guard, cx, cy) {
                        if !is_friendly_target(guard, pending.caster_session, t) {
                            continue;
                        }
                        if add_buff_target(
                            guard, t, &caster_name, pending.caster_object_id,
                            buff_type::HIDING, 1000 * value as i64, Vec::new(), direct, broadcast,
                        ) {
                            reset_operate_time(guard, t);
                            train = true;
                        }
                    }
                }
            }
            if train {
                grant_level_for_pending(guard, pending, direct);
            }
        }
        PendingMagicKind::ShieldBuff { spell, x, y, value } => {
            let (spell, x, y, value) = (*spell, *x, *y, *value);
            let buff = if spell == spell::SOUL_SHIELD {
                buff_type::SOUL_SHIELD
            } else {
                buff_type::BLESSED_ARMOUR
            };
            let stat_key = if spell == spell::SOUL_SHIELD { stat::MAX_MAC } else { stat::MAX_AC };
            let caster_name = caster_display_name(guard, pending);
            let mut train = false;
            for dy in -3..=3 {
                for dx in -3..=3 {
                    let (cx, cy) = (x + dx, y + dy);
                    if !cell_valid(guard, cx, cy) {
                        continue;
                    }
                    for t in cell_targets(guard, cx, cy) {
                        if !is_friendly_target(guard, pending.caster_session, t) {
                            continue;
                        }
                        let lv = target_level(guard, t);
                        let stats = vec![(stat_key, lv / 7 + 4)];
                        if add_buff_target(
                            guard, t, &caster_name, pending.caster_object_id,
                            buff, 1000 * value as i64, stats, direct, broadcast,
                        ) {
                            reset_operate_time(guard, t);
                            train = true;
                        }
                    }
                }
            }
            if train {
                grant_level_for_pending(guard, pending, direct);
            }
        }
        PendingMagicKind::Purification { target } => {
            let t = *target;
            if !is_friendly_target(guard, pending.caster_session, t)
                || !target_on_same_map_alive(guard, pending, t)
            {
                return;
            }
            if next_int(guard, 4) > level {
                return;
            }
            match t {
                MagicTargetRef::Player(sid) => {
                    let debuffs: Vec<u8> = get_character(guard, sid)
                        .map(|c| {
                            c.buffs.iter()
                                .filter(|b| rustcrystal_common::data::buff_info(b.buff_type)
                                    .map(|i| i.has_property(buff_property::DEBUFF))
                                    .unwrap_or(false))
                                .map(|b| b.buff_type)
                                .collect()
                        })
                        .unwrap_or_default();
                    if let Some((account, index)) = session_account_index(guard, sid) {
                        for b in debuffs {
                            remove_buff_player(guard, &account, index, b);
                        }
                    }
                    if let Some(c) = character_mut_by_session(guard, sid) {
                        c.poisons.clear();
                    }
                }
                MagicTargetRef::Monster(id) => {
                    if let Some(m) = guard.world.monsters.get_mut(&id) {
                        for b in m.monster_buffs.iter_mut() {
                            let is_debuff = rustcrystal_common::data::buff_info(b.buff_type)
                                .map(|i| i.has_property(buff_property::DEBUFF))
                                .unwrap_or(false);
                            if is_debuff {
                                b.flag_for_removal = true;
                                b.expire_time_ms = 0;
                            }
                        }
                        m.poisons.clear();
                    }
                }
            }
            reset_operate_time(guard, t);
            grant_level_for_pending(guard, pending, direct);
        }
        PendingMagicKind::Revelation { target, value } => {
            let (t, value) = (*target, *value);
            if !target_on_same_map_alive(guard, pending, t) {
                return;
            }
            if next_int(guard, 4) > level {
                return;
            }
            let now = guard.time_ms;
            match t {
                MagicTargetRef::Player(sid) => {
                    let rev = get_character(guard, sid).map(|c| c.rev_time_ms).unwrap_or(0);
                    if now < rev {
                        return;
                    }
                    if let Some(c) = character_mut_by_session(guard, sid) {
                        c.rev_time_ms = now + value.max(0) as u64 * 1000;
                    }
                }
                MagicTargetRef::Monster(id) => {
                    let rev = guard.world.monsters.get(&id).map(|m| m.rev_time_ms).unwrap_or(0);
                    if now < rev {
                        return;
                    }
                    if let Some(m) = guard.world.monsters.get_mut(&id) {
                        m.rev_time_ms = now + value.max(0) as u64 * 1000;
                    }
                }
            }
            reset_operate_time(guard, t);
            if let MagicTargetRef::Monster(id) = t {
                if let Some(m) = guard.world.monsters.get(&id) {
                    broadcast.push(world::monster_packet(m));
                }
            }
            grant_level_for_pending(guard, pending, direct);
        }
        PendingMagicKind::PoisonCloud { x, y, damage, bonus } => {
            let (x, y, damage, bonus) = (*x, *y, *damage, *bonus);
            let Some(caster) = snapshot_caster(guard, pending.caster_session) else { return };
            let mut show = true;
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let (cx, cy) = (x + dx, y + dy);
                    if !cell_valid(guard, cx, cy) {
                        continue;
                    }
                    let exists = guard.spell_objects.iter().any(|s| {
                        s.map == pending.map && s.x == cx && s.y == cy
                            && s.spell == spell::POISON_CLOUD
                    });
                    if exists {
                        continue;
                    }
                    spawn_spell_object(
                        guard, &caster, spell::POISON_CLOUD, cx, cy, x, y, 0, false,
                        damage, 1000, bonus as i32, 6000, show, 0, broadcast,
                    );
                    show = false;
                }
            }
            grant_level_for_pending(guard, pending, direct);
        }
        PendingMagicKind::TrapHexagon { x, y, value } => {
            let (x, y, value) = (*x, *y, *value);
            let now = guard.time_ms;
            let caster_level = get_character(guard, pending.caster_session)
                .map(|c| c.level as i32)
                .unwrap_or(0);
            let mut center_target = 0u32;
            let mut center_candidate = 0u32;
            let mut all: Vec<(u32, bool)> = Vec::new();
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let (cx, cy) = (x + dx, y + dy);
                    if !cell_valid(guard, cx, cy) {
                        continue;
                    }
                    for t in cell_targets(guard, cx, cy) {
                        if let MagicTargetRef::Monster(id) = t {
                            all.push((id, cx == x && cy == y));
                        }
                    }
                }
            }
            let mut shocked: Vec<u32> = Vec::new();
            for (id, is_center) in all {
                if is_center && center_candidate == 0 {
                    center_candidate = id;
                }
                let eligible = match guard.world.monsters.get(&id) {
                    Some(m) => {
                        m.hp > 0 && m.level as i32 <= caster_level + 2
                            && monster_is_attack_target(guard, pending.caster_session, id)
                    }
                    None => false,
                };
                if eligible {
                    if let Some(m) = guard.world.monsters.get_mut(&id) {
                        m.shock_time_ms = now + value.max(0) as u64;
                    }
                    shocked.push(id);
                    if center_target == 0 {
                        center_target = id;
                    }
                }
            }
            if center_target == 0 {
                center_target = center_candidate;
            }
            if center_target == 0 {
                return;
            }
            for id in shocked {
                if let Some(m) = guard.world.monsters.get(&id) {
                    broadcast.push(world::monster_packet(m));
                }
            }
            let width = guard.grid.as_ref().map(|g| g.width as i32).unwrap_or(0);
            let height = guard.grid.as_ref().map(|g| g.height as i32).unwrap_or(0);
            let Some(caster) = snapshot_caster(guard, pending.caster_session) else { return };
            for i in [0u8, 2, 4, 6] {
                let start = point_step(x, y, i, 2);
                for j in [0u8, 4] {
                    let spawndir = if i == 0 || i == 4 { 2u8 } else { 0u8 };
                    let sp = point_step(start.0, start.1, (spawndir + j) % 8, 1);
                    if sp.0 <= 0 || sp.0 > width {
                        continue;
                    }
                    if sp.1 <= 0 || sp.1 > height {
                        continue;
                    }
                    spawn_spell_object(
                        guard, &caster, spell::TRAP_HEXAGON, sp.0, sp.1, x, y, 0, false,
                        0, 100, 0, value.max(0) as u64, false, center_target, broadcast,
                    );
                }
            }
        }
        PendingMagicKind::ReincarnationComplete { target } => {
            let ready = get_character(guard, pending.caster_session)
                .map(|c| c.reincarnation_ready)
                .unwrap_or(false);
            if ready {
                direct.push((*target, ServerMessage::RequestReincarnation));
                grant_level_for_pending(guard, pending, direct);
            }
        }
        PendingMagicKind::Hallucination { target } => {
            let MagicTargetRef::Monster(id) = *target else { return };
            let (tx, ty, tlevel, alive) = match guard.world.monsters.get(&id) {
                Some(m) => (m.x, m.y, m.level as i32, m.hp > 0),
                None => return,
            };
            if !alive || !monster_is_attack_target(guard, pending.caster_session, id) {
                return;
            }
            let (cx, cy, clevel) = match get_character(guard, pending.caster_session) {
                Some(c) => (c.x, c.y, c.level as i32),
                None => return,
            };
            if max_distance(cx, cy, tx, ty) > 7 {
                return;
            }
            if next_int(guard, clevel + 20 + level * 5) <= tlevel + 10 {
                return;
            }
            let Some(snap) = snapshot_caster(guard, pending.caster_session) else { return };
            let Some((pos, uid)) = find_amulet(guard, &snap, 1, 0) else { return };
            let duration = (next_int(guard, 20) + 10) as u64 * 1000;
            let now = guard.time_ms;
            if let Some(m) = guard.world.monsters.get_mut(&id) {
                m.hallucination_time_ms = now + duration;
            }
            consume_item(guard, &snap, pos, uid, 1, direct);
            grant_level_for_pending(guard, pending, direct);
        }
        PendingMagicKind::Curse { x, y, value, value2 } => {
            let (x, y, value, value2) = (*x, *y, *value, *value2);
            let caster_name = caster_display_name(guard, pending);
            let mut train = false;
            for dy in -3..=3 {
                for dx in -3..=3 {
                    let (cx, cy) = (x + dx, y + dy);
                    if !cell_valid(guard, cx, cy) {
                        continue;
                    }
                    for t in cell_targets(guard, cx, cy) {
                        if next_int(guard, 10) >= 4 {
                            continue;
                        }
                        if !is_attack_target(guard, pending.caster_session, t) {
                            continue;
                        }
                        let poison = Poison {
                            owner_session: Some(pending.caster_session),
                            owner_object_id: pending.caster_object_id,
                            ptype: poison_type::SLOW,
                            value: value2,
                            duration: value.max(0) as i64,
                            time: 0,
                            tick_time: 0,
                            tick_speed: 1000,
                        };
                        apply_poison_target(
                            guard, t, poison, Some(pending.caster_session), false, true, broadcast,
                        );
                        let is_player = matches!(t, MagicTargetRef::Player(_));
                        let stats = vec![
                            (stat::MAX_DC_RATE_PERCENT, -value2),
                            (stat::MAX_MC_RATE_PERCENT, -value2),
                            (stat::MAX_SC_RATE_PERCENT, -value2),
                            (stat::ATTACK_SPEED_RATE_PERCENT, if is_player { -value2 } else { 0 }),
                        ];
                        if add_buff_target(
                            guard, t, &caster_name, pending.caster_object_id,
                            buff_type::CURSE, value as i64 * 1000, stats, direct, broadcast,
                        ) {
                            reset_operate_time(guard, t);
                            train = true;
                        }
                    }
                }
            }
            if train {
                grant_level_for_pending(guard, pending, direct);
            }
        }
        PendingMagicKind::PetEnhancer { target, duration } => {
            let (MagicTargetRef::Monster(id), duration) = (*target, *duration) else { return };
            let (mlevel, alive) = match guard.world.monsters.get(&id) {
                Some(m) => (m.level as i32, m.hp > 0),
                None => return,
            };
            if !alive {
                return;
            }
            let dc_inc = 2 + mlevel * 2;
            let ac_inc = 4 + mlevel;
            let stats = vec![
                (stat::MIN_DC, dc_inc),
                (stat::MAX_DC, dc_inc),
                (stat::MIN_AC, ac_inc),
                (stat::MAX_AC, ac_inc),
            ];
            add_buff_monster(
                guard, id, &caster_display_name(guard, pending), pending.caster_object_id,
                buff_type::PET_ENHANCER, duration as i64 * 1000, stats, broadcast,
            );
            grant_level_for_pending(guard, pending, direct);
        }
        PendingMagicKind::Plague { x, y, damage, ptype } => {
            let (x, y, damage, ptype_in) = (*x, *y, *damage, *ptype);
            let max_sc = get_character(guard, pending.caster_session)
                .map(|c| guard.derived_stats(c).max_sc)
                .unwrap_or(0);
            let mut train = false;
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let (cx, cy) = (x + dx, y + dy);
                    if !cell_valid(guard, cx, cy) {
                        continue;
                    }
                    for t in cell_targets(guard, cx, cy) {
                        if !is_attack_target(guard, pending.caster_session, t) {
                            continue;
                        }
                        let chance = next_int(guard, 15);
                        let poison = match chance {
                            0..=2 => poison_type::SLOW,
                            3..=4 => poison_type::FROZEN,
                            5..=9 => ptype_in,
                            _ => poison_type::NONE,
                        };
                        let temp_value = if poison == poison_type::RED {
                            damage / 15 + level + 1
                        } else {
                            damage + (level + 1) * 2
                        };
                        if poison != poison_type::NONE {
                            let p = Poison {
                                owner_session: Some(pending.caster_session),
                                owner_object_id: pending.caster_object_id,
                                ptype: poison,
                                value: temp_value,
                                duration: (2 * (level as i64 + 1)) + (damage / 10) as i64,
                                time: 0,
                                tick_time: 0,
                                tick_speed: 1000,
                            };
                            apply_poison_target(
                                guard, t, p, Some(pending.caster_session), false, true, broadcast,
                            );
                        }
                        if let MagicTargetRef::Player(sid) = t {
                            if let Some(c) = character_mut_by_session(guard, sid) {
                                c.mp = (c.mp - temp_value).max(0);
                                let (hp, mp) = (c.hp, c.mp);
                                direct.push((sid, ServerMessage::HealthChanged { hp, mp }));
                            }
                        }
                        apply_magic_damage_target(
                            guard, pending, t, cx, cy, max_sc * 2, direct, broadcast, logs,
                        );
                        train = true;
                    }
                }
            }
            if train {
                grant_level_for_pending(guard, pending, direct);
            }
        }
        PendingMagicKind::HealingCircle { x, y, damage } => {
            let (x, y, damage) = (*x, *y, *damage);
            let Some(caster) = snapshot_caster(guard, pending.caster_session) else { return };
            let mut show = true;
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let (cx, cy) = (x + dx, y + dy);
                    if !cell_valid(guard, cx, cy) {
                        continue;
                    }
                    let exists = guard.spell_objects.iter().any(|s| {
                        s.map == pending.map && s.x == cx && s.y == cy
                            && s.spell == spell::HEALING_CIRCLE
                    });
                    if exists {
                        continue;
                    }
                    spawn_spell_object(
                        guard, &caster, spell::HEALING_CIRCLE, cx, cy, x, y, 0, false,
                        damage, 400, 0, 10_000 + 5_000 * level as u64, show, 0, broadcast,
                    );
                    show = false;
                }
            }
            grant_level_for_pending(guard, pending, direct);
        }
        _ => {}
    }
}

/// 延时技能公共校验：目标存活、在施法地图且为攻击目标。
fn pending_target_valid(guard: &RuntimeState, pending: &PendingMagic, target: MagicTargetRef) -> bool {
    match target {
        MagicTargetRef::Monster(id) => {
            guard.world.monsters.get(&id).map(|m| m.hp > 0).unwrap_or(false)
                && monster_is_attack_target(guard, pending.caster_session, id)
        }
        MagicTargetRef::Player(sid) => {
            get_character(guard, sid)
                .map(|c| !c.dead && c.map == pending.map)
                .unwrap_or(false)
                && pk::is_attack_target(guard, pending.caster_session, sid)
        }
    }
}

/// 延时技能公共校验：目标存活且与施法者同图（不要求攻击/友好关系）。
fn target_on_same_map_alive(guard: &RuntimeState, pending: &PendingMagic, target: MagicTargetRef) -> bool {
    match target {
        MagicTargetRef::Monster(id) => guard.world.monsters.get(&id)
            .map(|m| m.hp > 0).unwrap_or(false),
        MagicTargetRef::Player(sid) => get_character(guard, sid)
            .map(|c| !c.dead && c.map == pending.map).unwrap_or(false),
    }
}

fn caster_display_name(guard: &RuntimeState, pending: &PendingMagic) -> String {
    get_character(guard, pending.caster_session)
        .map(|c| c.name.clone())
        .unwrap_or_default()
}

fn grant_level_for_pending(
    guard: &mut RuntimeState,
    pending: &PendingMagic,
    direct: &mut Vec<(u64, ServerMessage)>,
) {
    grant_level(
        guard, &pending.caster_account, pending.caster_index,
        pending.caster_object_id, pending.caster_session, pending.spell, direct,
    );
}

/// 多步 `PointMove`（C# `Functions.PointMove(location, dir, count)`）。
fn point_step(x: i32, y: i32, dir: u8, count: i32) -> (i32, i32) {
    let (mut cx, mut cy) = (x, y);
    for _ in 0..count.max(0) {
        let (nx, ny) = point_move(cx, cy, dir);
        cx = nx;
        cy = ny;
    }
    (cx, cy)
}

fn target_level(guard: &RuntimeState, target: MagicTargetRef) -> i32 {
    match target {
        MagicTargetRef::Player(sid) => get_character(guard, sid).map(|c| c.level as i32).unwrap_or(0),
        MagicTargetRef::Monster(id) => guard.world.monsters.get(&id).map(|m| m.level as i32).unwrap_or(0),
    }
}

/// 按目标类型施加 Buff（玩家走 `add_buff_player`，怪物走 `add_buff_monster`）。
#[allow(clippy::too_many_arguments)]
fn add_buff_target(
    guard: &mut RuntimeState,
    target: MagicTargetRef,
    caster_name: &str,
    caster_object_id: u32,
    buff_type: u8,
    duration_ms: i64,
    stats: Vec<(u8, i32)>,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
) -> bool {
    match target {
        MagicTargetRef::Player(sid) => {
            let Some((account, index)) = session_account_index(guard, sid) else { return false };
            add_buff_player(
                guard, &account, index, caster_name, caster_object_id, buff_type,
                duration_ms, stats, Vec::new(), direct, broadcast,
            ).is_some()
        }
        MagicTargetRef::Monster(id) => {
            if !guard.world.monsters.contains_key(&id) {
                return false;
            }
            add_buff_monster(
                guard, id, caster_name, caster_object_id, buff_type,
                duration_ms, stats, broadcast,
            ).is_some()
        }
    }
}

/// 道士召唤兽构造（C# `MonsterObject.GetMonster(info)` + `RefreshAll` 的 PetLevel 加成）。
fn build_pet(info: &MonsterInfo, owner_session: u64, level: u8, direction: u8) -> Monster {
    let pet_level = level;
    let max_pet_level = if info.name == SKELETON_NAME { 4 + level } else { 1 + level * 2 };
    let max_hp = (info.max_hp + pet_level as i32 * 20).max(1);
    let mut attack_speed_ms = pet_speed(info.attack_speed, 2500);
    let mut move_speed_ms = pet_speed(info.move_speed, 1800);
    if info.name == SKELETON_NAME || info.name == SHINSU_NAME || info.name == ANGEL_NAME {
        move_speed_ms = move_speed_ms.saturating_sub(max_pet_level as u32 * 130).max(400);
        attack_speed_ms = attack_speed_ms.saturating_sub(max_pet_level as u32 * 70).max(400);
    }
    let plev = pet_level as i32;
    Monster {
        object_id: 0,
        info_id: info.id,
        name: info.name.clone(),
        image: info.image,
        ai: info.ai,
        effect: info.effect,
        rarity: 0,
        light: info.light,
        level: info.level,
        view: info.view.clamp(2, 16),
        exp: 0,
        min_ac: info.min_ac + plev * 2,
        max_ac: info.max_ac + plev * 2,
        min_mac: info.min_mac + plev * 2,
        max_mac: info.max_mac + plev * 2,
        min_dc: info.min_dc + plev,
        max_dc: info.max_dc + plev,
        undead: info.undead,
        magic_resist: info.magic_resist,
        x: 0,
        y: 0,
        direction,
        hp: max_hp,
        max_hp,
        spawn: Default::default(),
        spawn_slot: None,
        wake_at: Instant::now(),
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
        is_pet: true,
        owner_session: Some(owner_session),
        pet_level,
        max_pet_level,
        pet_experience: 0,
        route: Vec::new(),
        route_point: 0,
        route_waiting: false,
        roam_at: None,
        enter_seq: 0,
        heal_amount: 0,
        heal_time_ms: 0,
        operate_time_ms: 0,
    }
}

/// 一次道士施法的上下文（快照 + 技能信息 + 派生属性 + 请求）。
struct CastCtx<'a> {
    snap: &'a CasterSnapshot,
    info: &'a MagicInfo,
    level: u8,
    stats: &'a CharacterDerived,
    req: &'a CastRequest,
    now: u64,
}

fn push_cast_pending(guard: &mut RuntimeState, ctx: &CastCtx, kind: PendingMagicKind, due_ms: u64) {
    guard.pending_magic.push(PendingMagic {
        due_ms,
        map: ctx.snap.map.clone(),
        caster_session: ctx.snap.session_id,
        caster_account: ctx.snap.account.clone(),
        caster_index: ctx.snap.char_index,
        caster_object_id: ctx.snap.object_id,
        spell: ctx.info.spell,
        level: ctx.level,
        kind,
    });
}

fn grant_cast_level(
    guard: &mut RuntimeState,
    ctx: &CastCtx,
    direct: &mut Vec<(u64, ServerMessage)>,
) {
    grant_level(
        guard, &ctx.snap.account, ctx.snap.char_index, ctx.snap.object_id,
        ctx.snap.session_id, ctx.info.spell, direct,
    );
}

fn cast_attacker(ctx: &CastCtx) -> PendingMagic {
    PendingMagic {
        due_ms: 0,
        map: ctx.snap.map.clone(),
        caster_session: ctx.snap.session_id,
        caster_account: ctx.snap.account.clone(),
        caster_index: ctx.snap.char_index,
        caster_object_id: ctx.snap.object_id,
        spell: ctx.info.spell,
        level: ctx.level,
        kind: PendingMagicKind::SingleDamage {
            target: MagicTargetRef::Player(ctx.snap.session_id),
            target_x: ctx.snap.x,
            target_y: ctx.snap.y,
            damage: 0,
        },
    }
}

fn sessions_in_range(
    guard: &RuntimeState,
    map: &str,
    x: i32,
    y: i32,
    range: i32,
) -> Vec<u64> {
    let mut out = Vec::new();
    for session in guard.sessions.values() {
        if session.stage != Stage::Game || !session.world_ready {
            continue;
        }
        let Some(account) = session.account.as_ref() else { continue };
        let Some(index) = session.char_index else { continue };
        let Some(character) = guard.accounts.get(account)
            .and_then(|a| a.characters.iter().find(|c| c.index == index))
        else { continue };
        if character.map == map
            && (character.x - x).abs() <= range
            && (character.y - y).abs() <= range
        {
            out.push(session.id);
        }
    }
    out
}

/// C# `MapObject.Pushed(pusher, dir, distance)`（`MapObject.cs`）：逐格推动，返回实际移动格数。
fn push_target(
    guard: &mut RuntimeState,
    target: MagicTargetRef,
    dir: u8,
    distance: i32,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
) -> i32 {
    let mut moved = 0;
    match target {
        MagicTargetRef::Monster(id) => {
            for _ in 0..distance.max(0) {
                let Some(m) = guard.world.monsters.get(&id) else { break };
                let (x, y) = (m.x, m.y);
                let (nx, ny) = point_move(x, y, dir);
                let walkable = guard.grid.as_ref().map(|g| g.is_walkable(nx, ny)).unwrap_or(false);
                if !walkable || guard.monster_cell_taken(nx, ny) {
                    break;
                }
                if let Some(m) = guard.world.monsters.get_mut(&id) {
                    m.x = nx;
                    m.y = ny;
                }
                broadcast.push(ServerMessage::ObjectWalk { object_id: id, x: nx, y: ny, direction: dir });
                moved += 1;
            }
        }
        MagicTargetRef::Player(sid) => {
            let Some((account, index)) = session_account_index(guard, sid) else { return 0 };
            for _ in 0..distance.max(0) {
                let Some((x, y)) = guard.accounts.get(&account)
                    .and_then(|a| a.characters.iter().find(|c| c.index == index))
                    .map(|c| (c.x, c.y))
                else { break };
                let (nx, ny) = point_move(x, y, dir);
                let walkable = guard.grid.as_ref().map(|g| g.is_walkable(nx, ny)).unwrap_or(false);
                if !walkable || guard.monster_cell_taken(nx, ny) {
                    break;
                }
                let object_id = guard.sessions.get(&sid).map(|s| s.object_id).unwrap_or(0);
                if let Some(c) = guard.accounts.get_mut(&account)
                    .and_then(|a| a.characters.iter_mut().find(|c| c.index == index))
                {
                    c.x = nx;
                    c.y = ny;
                }
                direct.push((sid, ServerMessage::UserLocation { x: nx, y: ny, direction: dir }));
                broadcast.push(ServerMessage::ObjectWalk { object_id, x: nx, y: ny, direction: dir });
                moved += 1;
            }
        }
    }
    moved
}

/// 道士 21 个技能的施法分支（`HumanObject.Magic` 对应 case）。
#[allow(clippy::too_many_arguments)]
fn cast_taoist_spell(
    guard: &mut RuntimeState,
    ctx: &CastCtx,
    spell: u8,
    target: Option<MagicTargetRef>,
    cast: &mut bool,
    target_id: &mut u32,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
    logs: &mut Vec<String>,
) {
    let snap = ctx.snap;
    let info = ctx.info;
    let level = ctx.level;
    let stats = ctx.stats;
    let now = ctx.now;
    let player_name = get_character(guard, snap.session_id)
        .map(|c| c.name.clone())
        .unwrap_or_default();
    match spell {
        spell::ENERGY_REPULSOR => {
            // C# `Repulsion`（`HumanObject.cs:4041-4099`）
            let mut result = false;
            for d in 0..=1i32 {
                let mut y = snap.y - d;
                while y <= snap.y + d {
                    if y >= 0 {
                        let mut x = snap.x - d;
                        while x <= snap.x + d {
                            if x >= 0 {
                                let step = if (y - snap.y).abs() == d { 1 } else { (d * 2).max(1) };
                                for t in cell_targets(guard, x, y) {
                                    if t == MagicTargetRef::Player(snap.session_id) {
                                        continue;
                                    }
                                    let ob_level = target_level(guard, t);
                                    if ob_level >= snap.level as i32 {
                                        continue;
                                    }
                                    if !is_attack_target(guard, snap.session_id, t) {
                                        continue;
                                    }
                                    if next_int(guard, 20) >= 6 + level as i32 * 3 + snap.level as i32 - ob_level {
                                        continue;
                                    }
                                    let distance = 1 + (level as i32 - 1).max(0) + next_int(guard, 2);
                                    let Some((tx, ty)) = target_xy(guard, t) else { continue };
                                    let dir = direction_from_point(snap.x, snap.y, tx, ty);
                                    if push_target(guard, t, dir, distance, direct, broadcast) == 0 {
                                        continue;
                                    }
                                    if let MagicTargetRef::Player(sid) = t {
                                        let Some((nx, ny)) = get_character(guard, sid).map(|c| (c.x, c.y)) else { continue };
                                        let map = snap.map.clone();
                                        let zone = guard.maps.iter()
                                            .find(|m| m.file == map)
                                            .and_then(|m| m.safe_zones.iter()
                                                .find(|(size, sx, sy)| (nx - sx).abs().max((ny - sy).abs()) <= *size)
                                                .copied());
                                        if let Some((_, zx, zy)) = zone {
                                            if let Some(c) = character_mut_by_session(guard, sid) {
                                                c.bind_map = map.clone();
                                                c.bind_x = zx;
                                                c.bind_y = zy;
                                            }
                                        }
                                        let attacker = cast_attacker(ctx);
                                        let dmg = magic_damage(guard, info, level, 0);
                                        apply_magic_damage_player(
                                            guard, &attacker, sid, nx, ny, dmg, direct, broadcast, logs,
                                        );
                                    }
                                    result = true;
                                    x += step;
                                    continue;
                                }
                            }
                            let step = if (y - snap.y).abs() == d { 1 } else { (d * 2).max(1) };
                            x += step;
                        }
                    }
                    y += 1;
                }
            }
            if result {
                grant_cast_level(guard, ctx, direct);
            }
        }
        spell::POISONING => {
            let valid = target
                .map(|t| is_attack_target(guard, snap.session_id, t))
                .unwrap_or(false);
            if !valid {
                *cast = false;
                return;
            }
            let Some((pos, uid, shape)) = find_poison(guard, snap, 1, 0) else {
                *cast = false;
                return;
            };
            let base = attack_power_sc(guard, stats);
            let value = magic_damage(guard, info, level, base);
            consume_item(guard, snap, pos, uid, 1, direct);
            push_cast_pending(
                guard, ctx,
                PendingMagicKind::Poisoning { target: target.unwrap(), value, shape },
                now + 500,
            );
        }
        spell::SUMMON_SKELETON | spell::SUMMON_SHINSU | spell::SUMMON_HOLY_DEVA => {
            // C# `CurrentMap.Info.NoPets`：地图禁止召唤，直接提示（不扣符、cast=false）。
            if let Some(entry) = guard.maps.iter().find(|m| m.file == snap.map) {
                if entry.no_pets {
                    *cast = false;
                    direct.push((snap.session_id, ServerMessage::Chat {
                        message: "无法在此地图召唤宠物。".to_string(), chat_type: 1,
                    }));
                    return;
                }
            }
            let (pet_name, amulet_count, delay_ms) = match spell {
                spell::SUMMON_SKELETON => (SKELETON_NAME, 1u16, 500u64),
                spell::SUMMON_SHINSU => (SHINSU_NAME, 5, 500),
                _ => (ANGEL_NAME, 2, 1500),
            };
            let existing = guard.world.monsters.values()
                .find(|m| m.is_pet && m.owner_session == Some(snap.session_id)
                    && m.hp > 0 && m.name == pet_name)
                .map(|m| m.object_id);
            if let Some(pet_id) = existing {
                push_cast_pending(guard, ctx, PendingMagicKind::RecallPet { pet_id }, now + 500);
                return;
            }
            let pet_count = guard.world.monsters.values()
                .filter(|m| m.is_pet && m.owner_session == Some(snap.session_id) && m.hp > 0)
                .count();
            if pet_count >= 2 {
                return;
            }
            let Some((pos, uid)) = find_amulet(guard, snap, amulet_count, 0) else { return };
            let Some(pet_info) = guard.entities.monsters.values()
                .find(|m| m.name == pet_name)
                .cloned()
            else { return };
            grant_cast_level(guard, ctx, direct);
            consume_item(guard, snap, pos, uid, amulet_count, direct);
            let pet = build_pet(&pet_info, snap.session_id, level, snap.direction);
            let (fx, fy) = point_move(snap.x, snap.y, snap.direction % 8);
            push_cast_pending(
                guard, ctx,
                PendingMagicKind::SummonPet { pet: Box::new(pet), front_x: fx, front_y: fy },
                now + delay_ms,
            );
        }
        spell::HIDING => {
            let Some((pos, uid)) = find_amulet(guard, snap, 1, 0) else { return };
            consume_item(guard, snap, pos, uid, 1, direct);
            let value = attack_power_sc(guard, stats) + (level as i32 + 1) * 5;
            push_cast_pending(guard, ctx, PendingMagicKind::Hiding { value }, now + 500);
        }
        spell::MASS_HIDING => {
            *cast = false;
            // C# 原样：只检查护身符存在、不扣符（`HumanObject.cs:4589-4599`）。
            if find_amulet(guard, snap, 1, 0).is_none() {
                return;
            }
            *cast = true;
            let (cx, cy) = locked_location(guard, snap, target, ctx.req);
            let value = attack_power_sc(guard, stats) / 2 + (level as i32 + 1) * 2;
            let delay = max_distance(snap.x, snap.y, cx, cy) as u64 * 50 + 500;
            push_cast_pending(guard, ctx, PendingMagicKind::MassHiding { x: cx, y: cy, value }, now + delay);
        }
        spell::SOUL_SHIELD | spell::BLESSED_ARMOUR => {
            *cast = false;
            let Some((pos, uid)) = find_amulet(guard, snap, 1, 0) else { return };
            *cast = true;
            let (cx, cy) = locked_location(guard, snap, target, ctx.req);
            let value = attack_power_sc(guard, stats) * 4 + (level as i32 + 1) * 50;
            let delay = max_distance(snap.x, snap.y, cx, cy) as u64 * 50 + 500;
            push_cast_pending(
                guard, ctx,
                PendingMagicKind::ShieldBuff { spell, x: cx, y: cy, value },
                now + delay,
            );
            consume_item(guard, snap, pos, uid, 1, direct);
        }
        spell::PURIFICATION => {
            let tgt = match target {
                Some(t) => t,
                None => {
                    *target_id = snap.object_id;
                    MagicTargetRef::Player(snap.session_id)
                }
            };
            push_cast_pending(guard, ctx, PendingMagicKind::Purification { target: tgt }, now + 500);
        }
        spell::REVELATION => {
            let Some(t) = target else { return };
            let base = attack_power_sc(guard, stats);
            let value = base + magic_power(guard, info, level);
            push_cast_pending(
                guard, ctx,
                PendingMagicKind::Revelation { target: t, value },
                now + 500,
            );
        }
        spell::POISON_CLOUD => {
            *cast = false;
            let Some((apos, auid)) = find_amulet(guard, snap, 5, 0) else { return };
            let Some((ppos, puid, _)) = find_poison(guard, snap, 5, 1) else { return };
            // C# `PoisonCloud(magic, location, out cast)`：直接取请求坐标，不读目标锁定。
            let (cx, cy) = (ctx.req.x, ctx.req.y);
            let base = attack_power_sc(guard, stats);
            let damage = magic_damage(guard, info, level, base);
            let bonus = next_int(guard, stats.poison_attack) as u8;
            consume_item(guard, snap, apos, auid, 5, direct);
            consume_item(guard, snap, ppos, puid, 5, direct);
            let delay = max_distance(snap.x, snap.y, cx, cy) as u64 * 50 + 500;
            push_cast_pending(
                guard, ctx,
                PendingMagicKind::PoisonCloud { x: cx, y: cy, damage, bonus },
                now + delay,
            );
            *cast = true;
        }
        spell::TRAP_HEXAGON => {
            *cast = false;
            let (cx, cy) = locked_location(guard, snap, target, ctx.req);
            let mut any = false;
            // C# 两处 y 循环都是 `y < location.Y + 1`（只扫 2 行：Y-1 与 Y）。
            for x in (cx - 1)..=(cx + 1) {
                for y in (cy - 1)..(cy + 1) {
                    if !cell_valid(guard, x, y) {
                        continue;
                    }
                    for t in cell_targets(guard, x, y) {
                        if let MagicTargetRef::Monster(id) = t {
                            let ok = guard.world.monsters.get(&id)
                                .map(|m| m.hp > 0 && m.level as i32 <= snap.level as i32 + 2)
                                .unwrap_or(false)
                                && monster_is_attack_target(guard, snap.session_id, id);
                            if ok {
                                any = true;
                            }
                        }
                    }
                }
            }
            if !any {
                return;
            }
            let Some((pos, uid)) = find_amulet(guard, snap, 1, 0) else { return };
            grant_cast_level(guard, ctx, direct);
            let value = (level as i32 * 5 + 10) * 1000;
            push_cast_pending(
                guard, ctx,
                PendingMagicKind::TrapHexagon { x: cx, y: cy, value },
                now + 500,
            );
            consume_item(guard, snap, pos, uid, 1, direct);
            *cast = true;
        }
        spell::REINCARNATION => {
            // C# `case Spell.Reincarnation: if (!CurrentMap.Info.NoReincarnation) ...`。
            if guard.maps.iter().find(|m| m.file == snap.map).map(|m| m.no_reincarnation).unwrap_or(false) {
                return;
            }
            // C# `Reincarnation`（`HumanObject.cs:4731-4786`）：实际开始施放时 `cast = false`。
            if let Some(MagicTargetRef::Player(tid)) = target {
                let target_dead = get_character(guard, tid).map(|c| c.dead).unwrap_or(false);
                if target_dead {
                    if find_amulet(guard, snap, 1, 3).is_some() {
                        let state = get_character(guard, snap.session_id)
                            .map(|c| (c.reincarnation_ready, c.active_reincarnation));
                        if state == Some((false, false)) {
                            *cast = false;
                            let cast_time = (((level as i64 + 1) * 1000) - 9000).abs() as u64;
                            let expire = now + cast_time;
                            if let Some(c) = character_mut(guard, &snap.account, snap.char_index) {
                                c.reincarnation_ready = true;
                                c.active_reincarnation = true;
                                c.reincarnation_target = Some(tid);
                                c.reincarnation_expire_time_ms = expire + 5000;
                            }
                            if let Some(t) = character_mut_by_session(guard, tid) {
                                t.reincarnation_host = Some(snap.session_id);
                            }
                            let caster = snap.clone();
                            spawn_spell_object(
                                guard, &caster, spell::REINCARNATION, snap.x, snap.y,
                                snap.x, snap.y, snap.direction, false, 0, 1000, 0,
                                cast_time, true, 0, broadcast,
                            );
                            let target_name = get_character(guard, tid)
                                .map(|c| c.name.clone())
                                .unwrap_or_default();
                            let msg = ServerMessage::Chat {
                                message: format!("{} 正在复活 {}", player_name, target_name),
                                chat_type: 1,
                            };
                            for sid in sessions_in_range(guard, &snap.map, snap.x, snap.y, DATA_RANGE * 2) {
                                direct.push((sid, msg.clone()));
                            }
                            let Some((pos, uid)) = find_amulet(guard, snap, 1, 3) else { return };
                            consume_item(guard, snap, pos, uid, 1, direct);
                            if next_int(guard, 30) > (1 + level as i32) * 10 {
                                return;
                            }
                            push_cast_pending(
                                guard, ctx,
                                PendingMagicKind::ReincarnationComplete { target: tid },
                                expire,
                            );
                        }
                    }
                }
            }
        }
        spell::HALLUCINATION => {
            let Some(t @ MagicTargetRef::Monster(id)) = target else { return };
            if !monster_is_attack_target(guard, snap.session_id, id) {
                return;
            }
            // C# 怪癖：`new DelayedAction(DelayedType.Magic, delay, ...)` 传相对 `delay`
            // 而非 `Envir.Time + delay`，等价下一帧立即触发；这里用 `due_ms = now` 复刻。
            push_cast_pending(guard, ctx, PendingMagicKind::Hallucination { target: t }, now);
        }
        spell::ENERGY_SHIELD => {
            *cast = false;
            let tgt = match target {
                Some(t) if is_friendly_target(guard, snap.session_id, t) => t,
                _ => {
                    *target_id = snap.object_id;
                    MagicTargetRef::Player(snap.session_id)
                }
            };
            let duration = 30 + 50 * level as i32;
            let base = attack_power_sc(guard, stats);
            let power = magic_power_with(guard, info, level, base);
            let mut chance = 10 - (stats.luck / 3 + level as i32 + 1);
            if chance < 2 {
                chance = 2;
            }
            let percent = round_half_even(100.0 / chance as f32);
            let stats_vec = vec![
                (stat::ENERGY_SHIELD_PERCENT, percent),
                (stat::ENERGY_SHIELD_HP_GAIN, power),
            ];
            if let MagicTargetRef::Player(sid) = tgt {
                if is_friendly_target(guard, snap.session_id, tgt)
                    && add_buff_target(
                        guard, tgt, &player_name, snap.object_id, buff_type::ENERGY_SHIELD,
                        duration as i64 * 1000, stats_vec, direct, broadcast,
                    )
                {
                    reset_operate_time(guard, MagicTargetRef::Player(sid));
                    grant_cast_level(guard, ctx, direct);
                    *cast = true;
                }
            }
        }
        spell::ULTIMATE_ENHANCER => {
            *cast = false;
            let Some(t) = target else { return };
            if !is_friendly_target(guard, snap.session_id, t) {
                return;
            }
            let Some((pos, uid)) = find_amulet(guard, snap, 1, 0) else { return };
            let expire = attack_power_sc(guard, stats) * 4 + (level as i32 + 1) * 50;
            let value = if stats.max_sc >= 5 { (stats.max_sc / 5).min(8) } else { 1 };
            let key = match t {
                MagicTargetRef::Monster(_) => stat::MAX_DC,
                MagicTargetRef::Player(sid) => {
                    let class_id = get_character(guard, sid).map(|c| c.class_id).unwrap_or(0);
                    match class_id {
                        0 | 3 => stat::MAX_DC,
                        1 | 4 => stat::MAX_MC,
                        2 => stat::MAX_SC,
                        _ => stat::MAX_DC,
                    }
                }
            };
            if add_buff_target(
                guard, t, &player_name, snap.object_id, buff_type::ULTIMATE_ENHANCER,
                expire as i64 * 1000, vec![(key, value)], direct, broadcast,
            ) {
                reset_operate_time(guard, t);
                grant_cast_level(guard, ctx, direct);
                consume_item(guard, snap, pos, uid, 1, direct);
                *cast = true;
            }
        }
        spell::PLAGUE => {
            *cast = false;
            let Some((pos, uid)) = find_amulet(guard, snap, 1, 0) else { return };
            *cast = true;
            let mut poison_item: Option<(usize, u64)> = None;
            let ptype = if let Some((ppos, puid, _)) = find_poison(guard, snap, 1, 1) {
                poison_item = Some((ppos, puid));
                poison_type::GREEN
            } else if let Some((ppos, puid, _)) = find_poison(guard, snap, 1, 2) {
                poison_item = Some((ppos, puid));
                poison_type::RED
            } else {
                poison_type::NONE
            };
            let base = attack_power_sc(guard, stats);
            let damage = magic_damage(guard, info, level, base);
            let (cx, cy) = locked_location(guard, snap, target, ctx.req);
            consume_item(guard, snap, pos, uid, 1, direct);
            if let Some((ppos, puid)) = poison_item {
                consume_item(guard, snap, ppos, puid, 1, direct);
            }
            let delay = max_distance(snap.x, snap.y, cx, cy) as u64 * 50 + 500;
            push_cast_pending(
                guard, ctx,
                PendingMagicKind::Plague { x: cx, y: cy, damage, ptype },
                now + delay,
            );
        }
        spell::CURSE => {
            *cast = false;
            let Some((pos, uid)) = find_amulet(guard, snap, 1, 0) else { return };
            *cast = true;
            consume_item(guard, snap, pos, uid, 1, direct);
            if next_int(guard, 10 - (level as i32 + 1) * 2) > 2 {
                return;
            }
            let base = attack_power_sc(guard, stats);
            let damage = magic_damage(guard, info, level, base);
            let value2 = 1 + (level as i32 + 1) * 2;
            let (cx, cy) = locked_location(guard, snap, target, ctx.req);
            let delay = max_distance(snap.x, snap.y, cx, cy) as u64 * 50 + 500;
            push_cast_pending(
                guard, ctx,
                PendingMagicKind::Curse { x: cx, y: cy, value: damage, value2 },
                now + delay,
            );
        }
        spell::PET_ENHANCER => {
            *cast = false;
            let Some(t @ MagicTargetRef::Monster(_)) = target else { return };
            if !is_friendly_target(guard, snap.session_id, t) {
                return;
            }
            let base = attack_power_sc(guard, stats);
            let duration = base + magic_power(guard, info, level);
            *cast = true;
            push_cast_pending(
                guard, ctx,
                PendingMagicKind::PetEnhancer { target: t, duration },
                now + 500,
            );
        }
        spell::HEALING_CIRCLE => {
            let base = attack_power_sc(guard, stats);
            let damage = magic_damage(guard, info, level, base);
            let (cx, cy) = locked_location(guard, snap, target, ctx.req);
            push_cast_pending(
                guard, ctx,
                PendingMagicKind::HealingCircle { x: cx, y: cy, damage },
                now + 500 + 1200,
            );
        }
        _ => {}
    }
}

/// 目标当前坐标（怪物取当前地图世界，玩家取角色表）。
fn target_xy(guard: &RuntimeState, target: MagicTargetRef) -> Option<(i32, i32)> {
    match target {
        MagicTargetRef::Monster(id) => guard.world.monsters.get(&id).map(|m| (m.x, m.y)),
        MagicTargetRef::Player(sid) => get_character(guard, sid).map(|c| (c.x, c.y)),
    }
}

/// 按目标类型分派 `Attacked(this, value, DefenceType.MAC, false)`（怪物/玩家）。
#[allow(clippy::too_many_arguments)]
fn apply_magic_damage_target(
    guard: &mut RuntimeState,
    pending: &PendingMagic,
    target: MagicTargetRef,
    target_x: i32,
    target_y: i32,
    damage: i32,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
    logs: &mut Vec<String>,
) -> i32 {
    match target {
        MagicTargetRef::Monster(id) => apply_magic_damage_monster(
            guard, pending, id, target_x, target_y, damage, direct, broadcast, logs,
        ),
        MagicTargetRef::Player(sid) => apply_magic_damage_player(
            guard, pending, sid, target_x, target_y, damage, direct, broadcast, logs,
        ),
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

    // GetArmour(DefenceType.MAC)：先魔法躲避，再取 MAC 防御；红毒/麻痹按 C# 乘 ArmourRate/DamageRate。
    let (magic_resist, min_mac, max_mac, armour_rate, damage_rate) = guard.world.monsters.get(&monster_id)
        .map(|m| (m.magic_resist, m.min_mac, m.max_mac,
                  monster_armour_rate(&m.poisons), monster_damage_rate(&m.poisons)))
        .unwrap_or((0, 0, 0, 1.0, 1.0));
    let Some(armour) = mac_armour(guard, magic_resist, min_mac, max_mac) else {
        broadcast.push(ServerMessage::DamageIndicator { damage: 0, kind: 1, object_id: monster_id });
        return 0;
    };
    let armour = (armour as f32 * armour_rate) as i32;
    let damage = (damage as f32 * damage_rate) as i32;
    if armour >= damage {
        broadcast.push(ServerMessage::DamageIndicator { damage: 0, kind: 1, object_id: monster_id });
        return 0;
    }

    // 暴击：`Random.Next(100) < CriticalRate * CriticalRateWeight`
    let (final_damage, critical) = roll_critical(
        guard, caster_stats.crit, caster_stats.crit_damage, damage,
    );
    if critical {
        // C# `MonsterObject.Attacked` 暴击广播 `S.ObjectEffect{Effect = SpellEffect.Critical}`。
        broadcast.push(object_effect(monster_id, spell_effect::CRITICAL));
    }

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
    let (victim_armour_rate, victim_damage_rate) = (
        player_armour_rate(&victim.poisons), player_damage_rate(&victim.poisons),
    );
    let victim_oid = guard.sessions.get(&victim_sid).map(|s| s.object_id).unwrap_or(0);
    let (vx, vy, vdir) = (victim.x, victim.y, victim.direction);

    // GetArmour(DefenceType.MAC)
    let Some(armour) = mac_armour(
        guard, victim_stats.magic_resist, victim_stats.min_mac, victim_stats.max_mac,
    ) else {
        broadcast.push(ServerMessage::DamageIndicator { damage: 0, kind: 1, object_id: victim_oid });
        return 0;
    };
    let armour = (armour as f32 * victim_armour_rate) as i32;
    let damage = (damage as f32 * victim_damage_rate) as i32;
    if armour >= damage {
        broadcast.push(ServerMessage::DamageIndicator { damage: 0, kind: 1, object_id: victim_oid });
        return 0;
    }
    let (final_damage, critical) = roll_critical(
        guard, caster_stats.crit, caster_stats.crit_damage, damage,
    );
    if critical {
        // C# `HumanObject.Attacked` 暴击广播 `S.ObjectEffect{Effect = SpellEffect.Critical}`。
        broadcast.push(object_effect(victim_oid, spell_effect::CRITICAL));
    }
    let dealt = final_damage - armour;
    // C# `HumanObject.Attacked`：EnergyShield 概率回血在扣血前结算。
    apply_energy_shield_heal(guard, victim_sid);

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

fn pending_map(_guard: &RuntimeState, pending: &PendingMagic) -> String {
    pending.map.clone()
}

/// C# `HumanObject.Process` 中 `HealAmount` 延时治疗（`HumanObject.cs:625-640`）：
/// `HealTime` 到点后每次结算 `5 + Level/10 + HealAmount/10`，余量不足则全部结算，
/// 满血清空 `HealAmount`。`ChangeHP` 发 `S.HealthChanged`；治疗飘字（`DamageIndicator`）
/// 暂不广播以免与现有客户端 `DamageIndicator` 扣血逻辑冲突（见 UNFINISHED）。
fn process_heal_regen(
    guard: &mut RuntimeState,
    current_map: &str,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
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

    // 宠物（C# `MapObject.Process` 同一 HealAmount 区块也作用于 `MonsterObject`；
    // Rust 宠物是 `Monster`，血量同步走 `S.ObjectHealth`）。
    let pet_ids: Vec<u32> = guard.world.monsters.iter()
        .filter(|(_, m)| m.hp > 0 && (m.heal_amount > 0 || m.heal_time_ms != 0))
        .map(|(id, _)| *id)
        .collect();
    for id in pet_ids {
        let Some(monster) = guard.world.monsters.get(&id) else { continue };
        let (level, hp, max_hp, old_amount, old_time) = (
            monster.level, monster.hp, monster.max_hp,
            monster.heal_amount, monster.heal_time_ms,
        );
        let mut heal_amount = old_amount;
        let mut regen = 0i32;
        let mut new_time = old_time;
        if now > old_time {
            new_time = now + HEAL_DELAY;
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
        if new_time != old_time || heal_amount != old_amount || new_hp != hp {
            if let Some(monster) = guard.world.monsters.get_mut(&id) {
                monster.heal_time_ms = new_time;
                monster.heal_amount = heal_amount;
                monster.hp = new_hp;
            }
            if new_hp != hp {
                broadcast.push(ServerMessage::ObjectHealth {
                    object_id: id,
                    percent: (new_hp * 100 / max_hp.max(1)).clamp(0, 100) as u8,
                    expire: 5,
                });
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
                broadcast.push(object_effect(target_object, spell_effect::HEALING));
            }
            direct.push((snap.session_id, ServerMessage::Chat {
                message: format!("{} 为附近队友恢复 {heal} 点生命", info_name), chat_type: 1,
            }));
            log_line = Some(format!("[技能] {player_name} 施放群体治疗 {info_name}"));
        }
        MagicEffect::Buff => {
            // 纵切回退：按旧分类映射到真实 `BuffType`，走 `add_buff_player` 下发 `S.AddBuff`。
            let (buff, value, label) = match spell {
                12 | 43 | 84 | 131 => (buff_type::MAGIC_SHIELD, 4i32, "护盾"),
                51 | 77 | 129 => (buff_type::MAGIC_BOOSTER, 5, "魔力增益"),
                93 | 95 | 139 | 141 => (buff_type::SWIFT_FEET, 4, "迅捷"),
                _ => (buff_type::FURY, 3, "战意"),
            };
            let stats = match buff {
                buff_type::MAGIC_SHIELD => vec![(stat::MIN_AC, value), (stat::MAX_AC, value)],
                buff_type::MAGIC_BOOSTER => vec![(stat::MIN_MC, value), (stat::MAX_MC, value)],
                buff_type::SWIFT_FEET => vec![(stat::ATTACK_SPEED, value)],
                _ => vec![(stat::MIN_DC, value), (stat::MAX_DC, value)],
            };
            add_buff_player(
                guard, &snap.account, snap.char_index, &player_name, object_id,
                buff, 30_000, stats, Vec::new(), direct, broadcast,
            );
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
                        // 旧 Debuff 分类统一走真实中毒（绿色毒，3 跳）。
                        let poison = Poison {
                            owner_session: Some(snap.session_id),
                            owner_object_id: object_id,
                            ptype: poison_type::GREEN,
                            value: (2 + level as i32).max(1),
                            duration: 3,
                            time: 0,
                            tick_time: 0,
                            tick_speed: 2000,
                        };
                        apply_poison_monster(guard, tid, poison, Some(snap.session_id), false, true, broadcast);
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
                    poisons: Vec::new(),
                    shock_time_ms: 0,
                    hallucination_time_ms: 0,
                    hidden: false,
                    rev_time_ms: 0,
                    monster_buffs: Vec::new(),
                    base_move_speed_ms: 600,
                    base_attack_speed_ms: 1300,
                    is_pet: true,
                    owner_session: Some(snap.session_id),
                    pet_level: 0,
                    max_pet_level: 0,
                    pet_experience: 0,
                    route: Vec::new(),
                    route_point: 0,
                    route_waiting: false,
                    roam_at: None,
                    enter_seq: guard.alloc_enter_seq(),
                    heal_amount: 0,
                    heal_time_ms: 0,
                    operate_time_ms: 0,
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
                    direct.push((snap.session_id, object_effect(object_id, spell_effect::HEALING)));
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

}
