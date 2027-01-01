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
//! FlameField(49) / MassHealing(75) 的 `Map.CompleteMagic` 延时结算；
//! 2027-01-01 补齐圣言术(44) / 吸血术(45)，随后补齐法师抗拒火环(32)（复用
//! `Repulsion`）/ 诱惑之光(33) / 分身术(48)，再补齐战士(1-17) / 刺客(91-107) /
//! 弓手(121-141)全部技能分支与 `complete_warrior_magic` 延时结算；同时把
//! `HumanObject.Attack` 的武器技能解析/被动（`FatalSword`/`MPEater`/`Hemorrhage`）与
//! 剑术范围清扫接入普攻（`resolve_weapon_attack` / `apply_weapon_attack_passives` /
//! `confirm_weapon_hit` / `weapon_attack_sweep` / `spell_toggle`）。
//! 2027-01-01 续作补齐剩余 5 项：`FastMove(54)` 按 C# `default: cast=false` 显式空处理、
//! `Focus(121)` 接入远程普攻命中判定、`Meditation(126)` 命中后 `GatherElement` 收集元素球、
//! `Portal(152)` 双传送门 `SpellObject` 配对传送（`SpellObject.ProcessSpell` / Despawn 联动）、
//! `BattleCry(153)` 5×5 阈值判定（`CoolEye == 100` 免疫），并接入战士 `CounterAttack` 被击反击
//! （`counter_attack_cast`，怪物/玩家攻击命中时触发）；`legacy_effect` 仅作为未知技能号兜底。

use crate::lock_ext::LockExt;
use crate::net::{push_log, SharedLog, SharedState};
use crate::pk;
use crate::state::{
    Character, CharacterBuff, CharacterDerived, CharacterMagic, MagicTargetRef, Monster,
    MonsterBuff, PendingMagic, PendingMagicKind, PendingTeleport, Poison, RetryCast, RuntimeState,
    SpellObject, Stage,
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
/// C# `HumanObject.VampDelay`（`HumanObject.cs:186`）：吸血回复每 500ms 结算一次。
pub const VAMP_DELAY: u64 = 500;
/// C# `HumanObject.PotDelay`（`HumanObject.cs:186`）：普通药缓冲每 200ms 消耗一跳。
pub const POT_DELAY: u64 = 200;
/// C# `Globals.DataRange`：视野/广播半径（`MapObject.Broadcast` 的 `Functions.InRange`）。
pub const DATA_RANGE: i32 = 16;
/// `C.Magic` 的 `Location` 用于范围校验的距离（`FindObject(targetID, 10)`）。
const FIND_TARGET_DIST: i32 = 10;

#[allow(dead_code)]
pub mod spell {
    // ---- 战士 ----
    pub const FENCING: u8 = 1;
    pub const SLAYING: u8 = 2;
    pub const THRUSTING: u8 = 3;
    pub const HALF_MOON: u8 = 4;
    pub const SHOULDER_DASH: u8 = 5;
    pub const TWIN_DRAKE_BLADE: u8 = 6;
    pub const ENTRAPMENT: u8 = 7;
    pub const FLAMING_SWORD: u8 = 8;
    pub const LION_ROAR: u8 = 9;
    pub const CROSS_HALF_MOON: u8 = 10;
    pub const BLADE_AVALANCHE: u8 = 11;
    pub const PROTECTION_FIELD: u8 = 12;
    pub const RAGE: u8 = 13;
    pub const COUNTER_ATTACK: u8 = 14;
    pub const SLASHING_BURST: u8 = 15;
    pub const FURY: u8 = 16;
    pub const IMMORTAL_SKIN: u8 = 17;
    // ---- 法师 ----
    pub const FIREBALL: u8 = 31;
    pub const REPULSION: u8 = 32;
    pub const ELECTRIC_SHOCK: u8 = 33;
    pub const TELEPORT: u8 = 37;
    pub const FROST_CRUNCH: u8 = 41;
    pub const TURN_UNDEAD: u8 = 44;
    pub const VAMPIRISM: u8 = 45;
    pub const MIRRORING: u8 = 48;
    pub const GREAT_FIREBALL: u8 = 34;
    pub const HELL_FIRE: u8 = 35;
    pub const THUNDERBOLT: u8 = 36;
    pub const FIRE_BANG: u8 = 38;
    pub const FIRE_WALL: u8 = 39;
    pub const LIGHTNING: u8 = 40;
    pub const THUNDER_STORM: u8 = 42;
    pub const MAGIC_SHIELD: u8 = 43;
    pub const MAGIC_BOOSTER: u8 = 51;
    pub const ICE_THRUST: u8 = 53;
    pub const ICE_STORM: u8 = 46;
    pub const FLAME_DISRUPTOR: u8 = 47;
    pub const FLAME_FIELD: u8 = 49;
    pub const BLIZZARD: u8 = 50;
    pub const METEOR_STRIKE: u8 = 52;
    pub const FAST_MOVE: u8 = 54;
    pub const STORM_ESCAPE: u8 = 55;
    // ---- 道士 ----
    pub const HEALING: u8 = 61;
    pub const SPIRIT_SWORD: u8 = 62;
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
    // ---- 刺客 ----
    pub const FATAL_SWORD: u8 = 91;
    pub const DOUBLE_SLASH: u8 = 92;
    pub const HASTE: u8 = 93;
    pub const FLASH_DASH: u8 = 94;
    pub const LIGHT_BODY: u8 = 95;
    pub const HEAVENLY_SWORD: u8 = 96;
    pub const FIRE_BURST: u8 = 97;
    pub const TRAP: u8 = 98;
    pub const POISON_SWORD: u8 = 99;
    pub const MOON_LIGHT: u8 = 100;
    pub const MPEATER: u8 = 101;
    pub const SWIFT_FEET: u8 = 102;
    pub const DARK_BODY: u8 = 103;
    pub const HEMORRHAGE: u8 = 104;
    pub const CRESCENT_SLASH: u8 = 105;
    pub const MOON_MIST: u8 = 106;
    pub const CAT_TONGUE: u8 = 107;
    // ---- 弓手 ----
    pub const FOCUS: u8 = 121;
    pub const STRAIGHT_SHOT: u8 = 122;
    pub const DOUBLE_SHOT: u8 = 123;
    pub const EXPLOSIVE_TRAP: u8 = 124;
    pub const DELAYED_EXPLOSION: u8 = 125;
    pub const MEDITATION: u8 = 126;
    pub const BACK_STEP: u8 = 127;
    pub const ELEMENTAL_SHOT: u8 = 128;
    pub const CONCENTRATION: u8 = 129;
    pub const STONETRAP: u8 = 130;
    pub const ELEMENTAL_BARRIER: u8 = 131;
    pub const SUMMON_VAMPIRE: u8 = 132;
    pub const VAMPIRE_SHOT: u8 = 133;
    pub const SUMMON_TOAD: u8 = 134;
    pub const POISON_SHOT: u8 = 135;
    pub const CRIPPLE_SHOT: u8 = 136;
    pub const SUMMON_SNAKES: u8 = 137;
    pub const NAPALM_SHOT: u8 = 138;
    pub const ONE_WITH_NATURE: u8 = 139;
    pub const BINDING_SHOT: u8 = 140;
    pub const MENTAL_STATE: u8 = 141;
    // ---- 自定义 ----
    pub const BATTLE_CRY: u8 = 153;
    pub const PORTAL: u8 = 152;
    /// C# `Spell.Rubble`（`Shared/Enums.cs:1276`）：挖矿碎屑地面法术对象。
    pub const RUBBLE: u8 = 201;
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
/// C# `Settings.CloneName` 默认值（`Server/Settings.cs:447`）：分身术召唤的怪物名。
const CLONE_NAME: &str = "分身";
/// C# `Globals.MaxPets` 默认值（`Shared/Globals.cs:23`）：诱惑之光宠物上限基数。
const MAX_PETS: i32 = 5;
/// C# `Settings.MaxBossTames` 默认值（`Server/Settings.cs:398`）：可驯服 Boss 数量上限。
const MAX_BOSS_TAMES: usize = 1;
/// C# `Settings.AssassinCloneName` / `VampireName` / `ToadName` / `SnakeTotemName` / `StoneName`
/// 默认值（`Server/Settings.cs`）。
const ASSASSIN_CLONE_NAME: &str = "刺客分身";
const VAMPIRE_NAME: &str = "吸血蜘蛛";
const TOAD_NAME: &str = "蟾蜍";
const SNAKE_TOTEM_NAME: &str = "蛇图腾";
const STONE_NAME: &str = "石陷阱";
/// C# `Settings.OrbsExpList / OrbsDefList / OrbsDmgList`（`Configs/OrbsExpList.ini` 默认值）：
/// 1~4 级珠子所需经验、防御/攻击加成。
const ORBS_EXP: [i32; 4] = [50, 100, 150, 200];
const ORBS_DEF: [i32; 4] = [2, 4, 6, 8];
const ORBS_DMG: [i32; 4] = [4, 8, 12, 16];
/// C# `Settings.GatherOrbsPerLevel` 默认值：珠子按冥想等级累积。
const GATHER_ORBS_PER_LEVEL: bool = true;
/// C# `Settings.PoisonAttackWeight` 默认值（`Setup.ini [Items]`）。
const POISON_ATTACK_WEIGHT: i32 = 10;
/// C# `Settings.PvpCanFreeze` 默认值（`Setup.ini [Items]`，默认关闭）。
const PVP_CAN_FREEZE: bool = false;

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
        broadcast.push(ServerMessage::ObjectPoisoned {
            object_id: monster.object_id,
            poison: poison_mask(&monster.poisons),
        });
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
        // C# `HumanObject.ProcessPoison`：`type != CurrentPoison` 时下发 `S.Poisoned` 并广播 `S.ObjectPoisoned`。
        let new_mask = poison_mask(&character.poisons);
        if new_mask != character.current_poison {
            character.current_poison = new_mask;
            direct.push((sid, ServerMessage::Poisoned { poison: new_mask }));
            broadcast.push(ServerMessage::ObjectPoisoned {
                object_id, poison: new_mask,
            });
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
        if new_mask != old_mask {
            broadcast.push(ServerMessage::ObjectPoisoned {
                object_id: id, poison: new_mask,
            });
        }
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
                    Some((s.account.clone()?, s.char_index?))
                });
                if let Some((account, index)) = owner_info {
                    let luck = guard.accounts.get(&account)
                        .and_then(|a| a.characters.iter().find(|c| c.index == index))
                        .map(|c| guard.derived_stats(c).luck)
                        .unwrap_or(0);
                    crate::items::roll_drops(guard, &name, x, y, luck, level, rarity,
                        owner_sid, broadcast);
                    crate::items::grant_monster_exp(
                        guard, owner_sid.unwrap_or(0), monster_exp, Some(level),
                        direct, broadcast);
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
            logs.push("[技能] 复生超时失效".to_string());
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
    cast_instance_id: u32,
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
        cast_instance_id,
        explosive_trap_id: 0,
        explosive_trap_count: 0,
    };
    let (mx, my) = if matches!(spell,
        spell::POISON_CLOUD | spell::HEALING_CIRCLE | spell::BLIZZARD | spell::METEOR_STRIKE)
    {
        (cast_x, cast_y)
    } else {
        (x, y)
    };
    // C# `SpellObject.GetInfo`（`SpellObject.cs:509-531`）：Blizzard/MeteorStrike 只有 `Show` 的那个
    // 对象会产生 `S.ObjectSpell`（5×5 其余格静默存在）；PoisonCloud/HealingCircle 维持既有全量广播。
    let broadcast_info = show || !matches!(spell, spell::BLIZZARD | spell::METEOR_STRIKE);
    if broadcast_info {
        broadcast.push(ServerMessage::ObjectSpell {
            object_id, x: mx, y: my, spell, direction, param,
        });
    }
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
    so: &mut SpellObject,
    target: MagicTargetRef,
    all_portals: &[(u32, u64, String, i32, i32)],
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
        spell::BLIZZARD | spell::METEOR_STRIKE => {
            // C# `SpellObject.cs:168-193`：可攻击的玩家/怪物受伤；施法者 `ActiveBlizzard == false`
            // 时不结算；冰咆哮未死亡且 `Random.Next(8) == 0` 时附 SLOW 毒
            // `Duration = 5 + Random.Next(Freezing)`、`TickSpeed = 2000`。
            let active = get_character(guard, so.caster_session)
                .map(|c| c.active_blizzard)
                .unwrap_or(false);
            if !active {
                return;
            }
            let attacker = spell_object_attacker(so);
            let blizzard = so.spell == spell::BLIZZARD;
            match target {
                MagicTargetRef::Monster(id) => {
                    if !monster_is_attack_target(guard, so.caster_session, id) {
                        return;
                    }
                    apply_magic_damage_monster(
                        guard, &attacker, id, so.x, so.y, so.value, direct, broadcast, logs,
                    );
                    if blizzard {
                        let alive = guard.world.monsters.get(&id).map(|m| m.hp > 0).unwrap_or(false);
                        if alive && next_int(guard, 8) == 0 {
                            let freezing = get_character(guard, so.caster_session)
                                .map(|c| guard.derived_stats(c).freezing)
                                .unwrap_or(0);
                            let duration = 5 + next_int(guard, freezing.max(0)) as i64;
                            let slow = Poison {
                                owner_session: Some(so.caster_session),
                                owner_object_id: so.caster_object_id,
                                ptype: poison_type::SLOW,
                                value: 0,
                                duration,
                                time: 0,
                                tick_time: 0,
                                tick_speed: 2000,
                            };
                            apply_poison_monster(guard, id, slow, Some(so.caster_session), false, false, broadcast);
                        }
                    }
                }
                MagicTargetRef::Player(sid) => {
                    if !pk::is_attack_target(guard, so.caster_session, sid) {
                        return;
                    }
                    apply_magic_damage_player(
                        guard, &attacker, sid, so.x, so.y, so.value, direct, broadcast, logs,
                    );
                    if blizzard {
                        let alive = get_character(guard, sid).map(|c| !c.dead).unwrap_or(false);
                        if alive && next_int(guard, 8) == 0 {
                            let freezing = get_character(guard, so.caster_session)
                                .map(|c| guard.derived_stats(c).freezing)
                                .unwrap_or(0);
                            let duration = 5 + next_int(guard, freezing.max(0)) as i64;
                            let slow = Poison {
                                owner_session: Some(so.caster_session),
                                owner_object_id: so.caster_object_id,
                                ptype: poison_type::SLOW,
                                value: 0,
                                duration,
                                time: 0,
                                tick_time: 0,
                                tick_speed: 2000,
                            };
                            apply_poison_player(guard, sid, slow, Some(so.caster_session), false, false, broadcast);
                        }
                    }
                }
            }
        }
        spell::PORTAL => {
            // C# `SpellObject.cs:304-327`：只对玩家生效；施法者本人或同队成员可传送；
            // 目标是同一施法者的另一座传送门朝向前方一格，传送后 `Value -= 1`、`< 1` 即到期。
            let MagicTargetRef::Player(sid) = target else { return };
            if sid != so.caster_session && !same_group(guard, so.caster_session, sid) {
                return;
            }
            let other = all_portals.iter()
                .find(|(oid, caster, ..)| *oid != so.object_id && *caster == so.caster_session)
                .map(|(_, _, map, x, y)| (map.clone(), *x, *y));
            if let Some((omap, ox, oy)) = other {
                let dir = get_character(guard, sid).map(|c| c.direction).unwrap_or(0);
                let (ex, ey) = point_move(ox, oy, dir);
                let valid = if omap == so.map {
                    cell_valid(guard, ex, ey)
                } else {
                    guard.grids.get(&omap).map(|g| g.is_walkable(ex, ey)).unwrap_or(false)
                };
                if !valid {
                    return;
                }
                let pending = guard.sessions.get(&sid).and_then(|s| {
                    Some((s.account.clone()?, s.char_index?, s.object_id))
                });
                if let Some((account, char_index, object_id)) = pending {
                    guard.pending_teleports.push(PendingTeleport {
                        session_id: sid, account, char_index, object_id,
                        spell: spell::PORTAL, map: omap, x: ex, y: ey,
                    });
                }
            }
            so.value -= 1;
            if so.value < 1 {
                so.expire_time_ms = 0;
            }
        }
        // 其余地面法术（如未接入的 ExplosiveTrap 非触发态）保持空处理。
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
    // C# `SpellObject.cs:599-609`（Despawn）：Portal 消失时同一施法者的另一座传送门一并到期。
    let mut expired_portal_casters: Vec<u64> = Vec::new();
    // `Envir.Spells` 在 Rust 里会被 `mem::take` 借走，这里先快照所有传送门供 `ProcessSpell` 配对。
    let all_portals: Vec<(u32, u64, String, i32, i32)> = guard.spell_objects.iter()
        .filter(|so| so.spell == spell::PORTAL)
        .map(|so| (so.object_id, so.caster_session, so.map.clone(), so.x, so.y))
        .collect();
    for mut so in std::mem::take(&mut guard.spell_objects) {
        if so.map != current_map {
            kept.push(so);
            continue;
        }
        // TrapHexagon / Trap：目标仍被 ShockTime 覆盖且未到 ExpireTime 时保留
        // （`SpellObject.cs:61-66`：`if (Envir.Time < ExpireTime && ob.ShockTime != 0) return;`）。
        if (so.spell == spell::TRAP || so.spell == spell::TRAP_HEXAGON) && so.target_object_id != 0 {
            let target = guard.world.monsters.get(&so.target_object_id);
            let keep = now < so.expire_time_ms
                && target.map(|m| m.shock_time_ms != 0 && m.hp > 0).unwrap_or(false);
            if keep {
                kept.push(so);
                continue;
            }
            broadcast.push(ServerMessage::ObjectRemove { object_id: so.object_id });
            continue;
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
            // C# `SpellObject.cs:72-75`：Blizzard/MeteorStrike 任一对象到期时把施法者
            // `ActiveBlizzard` 置回 false（同批其余格随后到期，重复置 false 无害）。
            if matches!(so.spell, spell::BLIZZARD | spell::METEOR_STRIKE) && caster_alive {
                if let Some(character) = character_mut_by_session(guard, so.caster_session) {
                    character.active_blizzard = false;
                }
            }
            broadcast.push(ServerMessage::ObjectRemove { object_id: so.object_id });
            logs.push(format!("[技能] 地面法术 {} 消失", so.spell));
            if so.spell == spell::PORTAL {
                expired_portal_casters.push(so.caster_session);
            }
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
                logs.push("[技能] 复生中断".to_string());
                continue;
            }
        }
        if so.decoration || now < so.tick_time_ms {
            kept.push(so);
            continue;
        }
        so.tick_time_ms = now + so.tick_speed_ms;
        if so.spell == spell::EXPLOSIVE_TRAP && !so.param {
            // C# `SpellObject.ProcessSpell`（`SpellObject.cs:194-201,411-417`）：
            // 首个踏入的可攻击目标触发 `DetonateTrapNow`（广播 `Param=true`、1 秒后消失）并受 MAC 伤害。
            let first = cell_targets(guard, so.x, so.y).into_iter().find(|t| match t {
                MagicTargetRef::Monster(id) => {
                    monster_is_attack_target(guard, so.caster_session, *id)
                        && guard.world.monsters.get(id).map(|m| m.hp > 0).unwrap_or(false)
                }
                MagicTargetRef::Player(sid) => {
                    pk::is_attack_target(guard, so.caster_session, *sid)
                        && get_character(guard, *sid).map(|c| !c.dead).unwrap_or(false)
                }
            });
            if let Some(target) = first {
                so.param = true;
                so.expire_time_ms = now + 1000;
                broadcast.push(ServerMessage::ObjectSpell {
                    object_id: so.object_id, x: so.x, y: so.y, spell: so.spell,
                    direction: so.direction, param: true,
                });
                let attacker = spell_object_attacker(&so);
                apply_magic_damage_target_with(
                    guard, &attacker, target, so.x, so.y, so.value, DefenceKind::Mac,
                    direct, broadcast, logs,
                );
            }
            kept.push(so);
            continue;
        }
        for target in cell_targets(guard, so.x, so.y) {
            spell_object_process(guard, &mut so, target, &all_portals, direct, broadcast, logs);
        }
        kept.push(so);
    }
    guard.spell_objects = kept;
    if !expired_portal_casters.is_empty() {
        let mut removed_ids: Vec<u32> = Vec::new();
        guard.spell_objects.retain(|so| {
            let linked = so.spell == spell::PORTAL
                && expired_portal_casters.contains(&so.caster_session);
            if linked {
                removed_ids.push(so.object_id);
            }
            !linked
        });
        for oid in removed_ids {
            broadcast.push(ServerMessage::ObjectRemove { object_id: oid });
        }
    }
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
    } else if luck < 0
        && luck < -next_int(guard, max_luck) {
            return min;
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

pub(crate) fn get_character(guard: &RuntimeState, session_id: u64) -> Option<&Character> {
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
    {
        let guard = state.lock_recover();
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
        let mut guard = state.lock_recover();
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
        {
        let mut guard = state.lock_recover();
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
    let mut guard = state.lock_recover();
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
    guard.save_account(&snap.account);
}

/// 客户端 `C.SpellToggle`(69)：`MirConnection.SpellToggle` → `HumanObject.SpellToggle`
/// （`HumanObject.cs:8785-8865`）。`toggle_state` 按 `SpellToggleState`：
/// `0xFF`(-1)=切换、`0`=关、`1`=开。
pub fn spell_toggle(state: &SharedState, session_id: u64, spell: u8, toggle_state: u8) {
    let mut direct: Vec<(u64, ServerMessage)> = Vec::new();
    let mut broadcast: Vec<ServerMessage> = Vec::new();
    {
        let mut guard = state.lock_recover();
        let Some(snap) = snapshot_caster(&guard, session_id) else { return };
        if get_character(&guard, session_id).map(|c| c.dead).unwrap_or(true) {
            return;
        }
        let Some(magic) = snap_magic(&guard, &snap, spell) else { return };
        let level = magic.level;
        let st = toggle_state as i8;
        let enable = |current: bool| if st == -1 { !current } else { st == 1 };
        match spell {
            spell::THRUSTING | spell::HALF_MOON | spell::CROSS_HALF_MOON | spell::DOUBLE_SLASH => {
                let skill = guard.player_skills.entry(session_id).or_default();
                match spell {
                    spell::THRUSTING => skill.thrusting = enable(skill.thrusting),
                    spell::HALF_MOON => skill.half_moon = enable(skill.half_moon),
                    spell::CROSS_HALF_MOON => skill.cross_half_moon = enable(skill.cross_half_moon),
                    _ => skill.double_slash = enable(skill.double_slash),
                }
            }
            spell::TWIN_DRAKE_BLADE => {
                let on = guard.player_skills.get(&session_id).map(|s| s.twin_drake_blade).unwrap_or(false);
                if on {
                    return;
                }
                let Some(info) = guard.entities.magics.get(&spell).cloned() else { return };
                let cost = info.base_cost as i32 + level as i32 * info.level_cost as i32;
                let mp = get_character(&guard, session_id).map(|c| c.mp).unwrap_or(0);
                if cost >= mp {
                    return;
                }
                guard.player_skills.entry(session_id).or_default().twin_drake_blade = true;
                if let Some(c) = character_mut(&mut guard, &snap.account, snap.char_index) {
                    c.mp -= cost;
                }
                direct.push((session_id, ServerMessage::HealthChanged { hp: snap.hp, mp: mp - cost }));
                direct.push((session_id, ServerMessage::ObjectMagic {
                    object_id: snap.object_id, x: snap.x, y: snap.y, direction: snap.direction,
                    spell, target_id: 0, target_x: 0, target_y: 0, cast: true, level,
                    self_broadcast: false, secondary_target_ids: Vec::new(),
                }));
            }
            spell::FLAMING_SWORD => {
                let now = guard.time_ms;
                let (on, until) = guard.player_skills.get(&session_id)
                    .map(|s| (s.flaming_sword, s.flaming_sword_until_ms))
                    .unwrap_or((false, 0));
                if on || now < until {
                    return;
                }
                let Some(info) = guard.entities.magics.get(&spell).cloned() else { return };
                let cost = info.base_cost as i32 + level as i32 * info.level_cost as i32;
                let mp = get_character(&guard, session_id).map(|c| c.mp).unwrap_or(0);
                if cost >= mp {
                    return;
                }
                if let Some(s) = guard.player_skills.get_mut(&session_id) {
                    s.flaming_sword = true;
                    s.flaming_sword_until_ms = now + 10_000;
                }
                direct.push((session_id, ServerMessage::SpellToggle {
                    object_id: snap.object_id, spell, can_use: true,
                }));
                if let Some(c) = character_mut(&mut guard, &snap.account, snap.char_index) {
                    c.mp -= cost;
                }
                direct.push((session_id, ServerMessage::HealthChanged { hp: snap.hp, mp: mp - cost }));
            }
            spell::COUNTER_ATTACK => {
                let now = guard.time_ms;
                let (on, until) = guard.player_skills.get(&session_id)
                    .map(|s| (s.counter_attack, s.counter_attack_until_ms))
                    .unwrap_or((false, 0));
                if on || now < until {
                    return;
                }
                let Some(info) = guard.entities.magics.get(&spell).cloned() else { return };
                let cost = info.base_cost as i32 + level as i32 * info.level_cost as i32;
                let mp = get_character(&guard, session_id).map(|c| c.mp).unwrap_or(0);
                if cost >= mp {
                    return;
                }
                if let Some(s) = guard.player_skills.get_mut(&session_id) {
                    s.counter_attack = true;
                    s.counter_attack_until_ms = now + 7_000;
                }
                let bonus = 11 + level as i32 * 3;
                caster_buff(
                    &mut guard, &snap.account, snap.char_index, session_id, snap.object_id,
                    buff_type::COUNTER_ATTACK, 7_000,
                    vec![
                        (stat::MIN_AC, bonus), (stat::MAX_AC, bonus),
                        (stat::MIN_MAC, bonus), (stat::MAX_MAC, bonus),
                    ],
                    Vec::new(), &mut direct, &mut broadcast,
                );
                if let Some(c) = character_mut(&mut guard, &snap.account, snap.char_index) {
                    c.mp -= cost;
                }
                direct.push((session_id, ServerMessage::HealthChanged { hp: snap.hp, mp: mp - cost }));
            }
            spell::MENTAL_STATE => {
                let next = {
                    let s = guard.player_skills.entry(session_id).or_default();
                    s.mental_state = (s.mental_state + 1) % 3;
                    s.mental_state
                };
                let hint = match next {
                    0 => "攻击模式：强攻",
                    1 => "攻击模式：精准",
                    _ => "攻击模式：群攻",
                };
                direct.push((session_id, ServerMessage::Chat {
                    message: hint.to_string(), chat_type: 1,
                }));
                caster_buff(
                    &mut guard, &snap.account, snap.char_index, session_id, snap.object_id,
                    buff_type::MENTAL_STATE, 0, Vec::new(), vec![next as i32],
                    &mut direct, &mut broadcast,
                );
            }
            _ => {}
        }
    }
    let guard = state.lock_recover();
    for (id, message) in direct {
        if let Some(session) = guard.sessions.get(&id) {
            let _ = session.tx.send(message.encode());
        }
    }
    drop(guard);
    if !broadcast.is_empty() {
        let mut guard = state.lock_recover();
        world::broadcast_locked(&mut guard, broadcast, None);
    }
}

/// `HumanObject.Attack(dir, spell)` 的武器技能解析结果（C# `HumanObject.cs:2937-3042`）。
pub(crate) struct WeaponAttack {
    /// 实际生效的武器技能（0 = 普通攻击）。
    pub spell: u8,
    /// 生效技能的 `UserMagic.Level`（普通攻击为 0）。
    pub level: u8,
    /// 隐身状态下 `MoonLight / DarkBody` 的攻击加成（`magic.GetPower()`）。
    pub damage_bonus: i32,
}

/// C# `HumanObject.Attack` 开头（`HumanObject.cs:2918-3014`）：
/// - 隐身时取 `MoonLight / DarkBody` 加成并移除对应 Buff；
/// - 按 `spell` 校验开关/魔法/蓝量并扣蓝（`Slaying` 清标记、`FlamingSword` 清标记）；
/// - 未开启攻杀剑术时按 `Random.Next(12) <= Level` 自动开启并下发 `S.SpellToggle`。
pub(crate) fn resolve_weapon_attack(
    guard: &mut RuntimeState,
    session_id: u64,
    requested_spell: u8,
    direct: &mut Vec<(u64, ServerMessage)>,
) -> Option<WeaponAttack> {
    let snap = snapshot_caster(guard, session_id)?;
    let (hidden, mut mp, magics) = {
        let c = get_character(guard, session_id)?;
        (
            c.hidden,
            c.mp,
            c.magics.iter().map(|m| (m.spell, m.level)).collect::<Vec<_>>(),
        )
    };
    let level_of = |spell: u8| magics.iter().find(|(s, _)| *s == spell).map(|(_, l)| *l);

    // 隐身：`MoonLight / DarkBody` 参与攻击后立即移除（`HumanObject.cs:2918-2935`）。
    let mut damage_bonus = 0;
    if hidden {
        let moon = has_buff_player(guard, &snap.account, snap.char_index, buff_type::MOON_LIGHT);
        let dark = has_buff_player(guard, &snap.account, snap.char_index, buff_type::DARK_BODY);
        if moon || dark {
            let (buff, ms) = if moon {
                (buff_type::MOON_LIGHT, spell::MOON_LIGHT)
            } else {
                (buff_type::DARK_BODY, spell::DARK_BODY)
            };
            remove_buff_player(guard, &snap.account, snap.char_index, buff);
            if let (Some(lv), Some(info)) = (level_of(ms), guard.entities.magics.get(&ms).cloned()) {
                damage_bonus = magic_power(guard, &info, lv);
            }
        }
    }

    let mut spell = requested_spell;
    let mut level: u8 = 0;
    let cost_of = |guard: &RuntimeState, sp: u8, lv: u8| -> Option<i32> {
        guard.entities.magics.get(&sp)
            .map(|info| info.base_cost as i32 + lv as i32 * info.level_cost as i32)
    };
    match spell {
        spell::SLAYING => {
            let armed = guard.player_skills.get(&session_id).map(|s| s.slaying).unwrap_or(false);
            if !armed {
                spell = 0;
            } else if let Some(lv) = level_of(spell::SLAYING) {
                level = lv;
            }
            guard.player_skills.entry(session_id).or_default().slaying = false;
        }
        spell::DOUBLE_SLASH => {
            let lv = level_of(spell);
            let cost = lv.and_then(|lv| cost_of(guard, spell, lv));
            match (lv, cost) {
                (Some(lv), Some(cost)) if cost <= mp => {
                    level = lv;
                    mp -= cost;
                }
                _ => spell = 0,
            }
        }
        spell::THRUSTING | spell::FLAMING_SWORD => {
            let armed = guard.player_skills.get(&session_id)
                .map(|s| s.flaming_sword).unwrap_or(false);
            let valid = level_of(spell).is_some()
                && (spell != spell::FLAMING_SWORD || armed);
            if valid {
                level = level_of(spell).unwrap_or(0);
            } else {
                spell = 0;
            }
        }
        spell::HALF_MOON | spell::CROSS_HALF_MOON => {
            let lv = level_of(spell);
            let cost = lv.and_then(|lv| cost_of(guard, spell, lv));
            match (lv, cost) {
                (Some(lv), Some(cost)) if cost <= mp => {
                    level = lv;
                    mp -= cost;
                }
                _ => spell = 0,
            }
        }
        spell::TWIN_DRAKE_BLADE => {
            let armed = guard.player_skills.get(&session_id)
                .map(|s| s.twin_drake_blade).unwrap_or(false);
            let lv = level_of(spell);
            let cost = lv.and_then(|lv| cost_of(guard, spell, lv));
            match (armed, lv, cost) {
                (true, Some(lv), Some(cost)) if cost <= mp => {
                    level = lv;
                    mp -= cost;
                }
                _ => spell = 0,
            }
        }
        _ => spell = 0,
    }

    // 蓝耗结算（`ChangeMP`）。
    let cur_mp = get_character(guard, session_id).map(|c| c.mp).unwrap_or(mp);
    if cur_mp != mp {
        if let Some(c) = character_mut_by_session(guard, session_id) {
            c.mp = mp;
        }
        let (hp, mp_now) = get_character(guard, session_id)
            .map(|c| (c.hp, c.mp)).unwrap_or((snap.hp, mp));
        direct.push((session_id, ServerMessage::HealthChanged { hp, mp: mp_now }));
    }

    // 攻杀剑术自动开启（`HumanObject.cs:3005-3014`）。
    if !guard.player_skills.get(&session_id).map(|s| s.slaying).unwrap_or(false) {
        if let Some(lv) = level_of(spell::SLAYING) {
            if next_int(guard, 12) <= lv as i32 {
                guard.player_skills.entry(session_id).or_default().slaying = true;
                direct.push((session_id, ServerMessage::SpellToggle {
                    object_id: snap.object_id, spell: spell::SLAYING, can_use: true,
                }));
            }
        }
    }

    Some(WeaponAttack { spell, level, damage_bonus })
}

/// 武器技能追加一击（DoubleSlash / TwinDrakeBlade 的 +400ms 二段伤害）。
fn push_weapon_final_hit(
    guard: &mut RuntimeState,
    snap: &CasterSnapshot,
    spell: u8,
    level: u8,
    target: MagicTargetRef,
    damage: i32,
) {
    let (x, y) = target_position(guard, target)
        .map(|(_, x, y)| (x, y))
        .unwrap_or((snap.x, snap.y));
    guard.pending_magic.push(PendingMagic {
        due_ms: guard.time_ms + 400,
        map: snap.map.clone(),
        caster_session: snap.session_id,
        caster_account: snap.account.clone(),
        caster_index: snap.char_index,
        caster_object_id: snap.object_id,
        spell,
        level,
        kind: PendingMagicKind::WeaponFinalHit { target, x, y, damage },
    });
}

/// 武器攻击单体修正结果（C# `HumanObject.Attack:3080-3253`）。
pub(crate) struct WeaponHit {
    /// 最终攻击力（`damageFinal`，调用方继续走防御与伤害结算）。
    pub power: i32,
    /// 本击 `FatalSword` 生效：防御按 Agility 处理，命中后需广播特效并清标记。
    pub fatal_sword: bool,
}

/// C# `HumanObject.Attack` 对单个目标的被动技能与武器技能修正：
/// 不死系圣属性加成 → `FatalSword` → `MPEater` → `Hemorrhage` → 技能 `GetDamage`。
/// 命中/未命中收尾由 [`confirm_weapon_hit`] 处理。
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_weapon_attack_passives(
    guard: &mut RuntimeState,
    session_id: u64,
    spell: u8,
    target: MagicTargetRef,
    damage_base: i32,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
) -> WeaponHit {
    let Some(snap) = snapshot_caster(guard, session_id) else {
        return WeaponHit { power: damage_base, fatal_sword: false };
    };
    let (magics, stats) = match get_character(guard, session_id) {
        Some(c) => {
            let magics: Vec<(u8, u8)> = c.magics.iter().map(|m| (m.spell, m.level)).collect();
            (magics, guard.derived_stats(c))
        }
        None => return WeaponHit { power: damage_base, fatal_sword: false },
    };
    let level_of = |sp: u8| magics.iter().find(|(s, _)| *s == sp).map(|(_, l)| *l);
    let (target_oid, target_undead) = match target {
        MagicTargetRef::Monster(id) => (
            id,
            guard.world.monsters.get(&id).map(|m| m.undead).unwrap_or(false),
        ),
        MagicTargetRef::Player(sid) => (
            guard.sessions.get(&sid).map(|s| s.object_id).unwrap_or(0),
            false,
        ),
    };

    let mut damage_base = damage_base;
    if target_undead {
        damage_base = damage_base.saturating_add(stats.holy);
    }
    let mut damage_final = damage_base;

    // FatalSword（`HumanObject.cs:3112-3124`）：`Random.Next(10) == 0` 激活，激活期间 `GetDamage`。
    let mut fatal_sword_hit = false;
    if let Some(info) = guard.entities.magics.get(&spell::FATAL_SWORD).cloned() {
        if let Some(lv) = level_of(spell::FATAL_SWORD) {
            let already = guard.player_skills.get(&session_id)
                .map(|s| s.fatal_sword).unwrap_or(false);
            if !already && next_int(guard, 10) == 0 {
                guard.player_skills.entry(session_id).or_default().fatal_sword = true;
            }
            if guard.player_skills.get(&session_id).map(|s| s.fatal_sword).unwrap_or(false) {
                damage_base = magic_damage(guard, &info, lv, damage_base);
                damage_final = damage_base;
                fatal_sword_hit = true;
            }
        }
    }

    // MPEater（`HumanObject.cs:3127-3158`）：累计计数满 100 后在下一击吸蓝并造成 `GetDamage`。
    if let Some(info) = guard.entities.magics.get(&spell::MPEATER).cloned() {
        if let Some(lv) = level_of(spell::MPEATER) {
            let base_count = 1 + stats.accuracy / 2;
            let max_count = base_count + lv as i32 * 5;
            let inc = base_count + next_int(guard, max_count - base_count);
            guard.player_skills.entry(session_id).or_default().mpeater_count += inc;
            let active = guard.player_skills.get(&session_id)
                .map(|s| s.mpeater).unwrap_or(false);
            if active {
                grant_level(
                    guard, &snap.account, snap.char_index, snap.object_id,
                    session_id, spell::MPEATER, direct,
                );
                damage_final = magic_damage(guard, &info, lv, damage_base);
                broadcast.push(ServerMessage::ObjectEffect {
                    object_id: target_oid,
                    effect: spell_effect::MPEATER,
                    effect_type: snap.object_id,
                    delay_time: 0,
                    time: 0,
                });
                let add_mp = 5 * (lv as i32 + stats.accuracy / 4);
                if let MagicTargetRef::Player(victim_sid) = target {
                    if let Some(victim) = character_mut_by_session(guard, victim_sid) {
                        victim.mp = (victim.mp - add_mp).max(0);
                    }
                }
                if let Some(c) = character_mut_by_session(guard, session_id) {
                    c.mp = (c.mp + add_mp).min(stats.max_mp);
                }
                if let Some(c) = get_character(guard, session_id) {
                    direct.push((session_id, ServerMessage::HealthChanged { hp: c.hp, mp: c.mp }));
                }
                if let MagicTargetRef::Player(victim_sid) = target {
                    if let Some(v) = get_character(guard, victim_sid) {
                        direct.push((victim_sid, ServerMessage::HealthChanged { hp: v.hp, mp: v.mp }));
                    }
                }
                let st = guard.player_skills.entry(session_id).or_default();
                st.mpeater_count = 0;
                st.mpeater = false;
            } else if guard.player_skills.get(&session_id)
                .map(|s| s.mpeater_count >= 100).unwrap_or(false)
            {
                guard.player_skills.entry(session_id).or_default().mpeater = true;
            }
        }
    }

    // Hemorrhage（`HumanObject.cs:3160-3193`）：累计计数满 55 后下一击造成 `GetDamage` 并施加流血毒。
    if let Some(info) = guard.entities.magics.get(&spell::HEMORRHAGE).cloned() {
        if let Some(lv) = level_of(spell::HEMORRHAGE) {
            let inc = 1 + next_int(guard, lv as i32 * 2);
            guard.player_skills.entry(session_id).or_default().hemorrhage_count += inc;
            let active = guard.player_skills.get(&session_id)
                .map(|s| s.hemorrhage).unwrap_or(false);
            if active {
                damage_final = magic_damage(guard, &info, lv, damage_base);
                grant_level(
                    guard, &snap.account, snap.char_index, snap.object_id,
                    session_id, spell::HEMORRHAGE, direct,
                );
                broadcast.push(object_effect(target_oid, spell_effect::HEMORRHAGE));
                let calc_duration = lv as i64 * 2 + stats.luck as i64 / 6;
                let duration = if calc_duration <= 0 { 1 } else { calc_duration };
                let poison = Poison {
                    owner_session: Some(session_id),
                    owner_object_id: snap.object_id,
                    ptype: poison_type::BLEEDING,
                    value: stats.max_dc + 1,
                    duration,
                    time: 0,
                    tick_time: 0,
                    tick_speed: 1000,
                };
                apply_poison_target(
                    guard, target, poison, Some(session_id), false, false, broadcast,
                );
                reset_operate_time(guard, target);
                let st = guard.player_skills.entry(session_id).or_default();
                st.hemorrhage_count = 0;
                st.hemorrhage = false;
            } else if guard.player_skills.get(&session_id)
                .map(|s| s.hemorrhage_count >= 55).unwrap_or(false)
            {
                guard.player_skills.entry(session_id).or_default().hemorrhage = true;
            }
        }
    }

    // switch (spell)（`HumanObject.cs:3196-3248`）。
    match spell {
        spell::SLAYING => {
            if let Some(info) = guard.entities.magics.get(&spell::SLAYING).cloned() {
                if let Some(lv) = level_of(spell::SLAYING) {
                    damage_final = magic_damage(guard, &info, lv, damage_base);
                    grant_level(
                        guard, &snap.account, snap.char_index, snap.object_id,
                        session_id, spell::SLAYING, direct,
                    );
                }
            }
        }
        spell::DOUBLE_SLASH => {
            if let Some(info) = guard.entities.magics.get(&spell::DOUBLE_SLASH).cloned() {
                if let Some(lv) = level_of(spell::DOUBLE_SLASH) {
                    damage_final = magic_damage(guard, &info, lv, damage_base);
                    push_weapon_final_hit(guard, &snap, spell, lv, target, damage_final);
                    grant_level(
                        guard, &snap.account, snap.char_index, snap.object_id,
                        session_id, spell::DOUBLE_SLASH, direct,
                    );
                }
            }
        }
        spell::THRUSTING | spell::HALF_MOON | spell::CROSS_HALF_MOON => {
            grant_level(
                guard, &snap.account, snap.char_index, snap.object_id,
                session_id, spell, direct,
            );
        }
        spell::TWIN_DRAKE_BLADE => {
            if let Some(info) = guard.entities.magics.get(&spell::TWIN_DRAKE_BLADE).cloned() {
                if let Some(lv) = level_of(spell::TWIN_DRAKE_BLADE) {
                    damage_final = magic_damage(guard, &info, lv, damage_base);
                    guard.player_skills.entry(session_id).or_default().twin_drake_blade = false;
                    push_weapon_final_hit(guard, &snap, spell, lv, target, damage_final);
                    grant_level(
                        guard, &snap.account, snap.char_index, snap.object_id,
                        session_id, spell::TWIN_DRAKE_BLADE, direct,
                    );
                }
            }
        }
        spell::FLAMING_SWORD => {
            if let Some(info) = guard.entities.magics.get(&spell::FLAMING_SWORD).cloned() {
                if let Some(lv) = level_of(spell::FLAMING_SWORD) {
                    damage_final = magic_damage(guard, &info, lv, damage_base);
                    guard.player_skills.entry(session_id).or_default().flaming_sword = false;
                    grant_level(
                        guard, &snap.account, snap.char_index, snap.object_id,
                        session_id, spell::FLAMING_SWORD, direct,
                    );
                }
            }
        }
        _ => {}
    }

    WeaponHit { power: damage_final, fatal_sword: fatal_sword_hit }
}

/// 近战命中收尾（C# `HumanObject.CompleteAttack:6843-6885`）：
/// 命中时广播 `FatalSword` 特效清标记，并训练 `Fencing / SpiritSword`；未命中只清 `FatalSword`。
pub(crate) fn confirm_weapon_hit(
    guard: &mut RuntimeState,
    session_id: u64,
    target: MagicTargetRef,
    fatal_sword_hit: bool,
    hit: bool,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
) {
    if fatal_sword_hit {
        guard.player_skills.entry(session_id).or_default().fatal_sword = false;
        if hit {
            let target_oid = match target {
                MagicTargetRef::Monster(id) => id,
                MagicTargetRef::Player(sid) => guard.sessions.get(&sid)
                    .map(|s| s.object_id).unwrap_or(0),
            };
            broadcast.push(object_effect(target_oid, spell_effect::FATAL_SWORD));
            if let Some(snap) = snapshot_caster(guard, session_id) {
                grant_level(
                    guard, &snap.account, snap.char_index, snap.object_id,
                    session_id, spell::FATAL_SWORD, direct,
                );
            }
        }
    }
    if !hit {
        return;
    }
    let (account, index, object_id, magics) = match guard.sessions.get(&session_id)
        .and_then(|s| Some((s.account.clone()?, s.char_index?, s.object_id)))
    {
        Some((account, index, object_id)) => {
            let magics: Vec<u8> = guard.accounts.get(&account)
                .and_then(|a| a.characters.iter().find(|c| c.index == index))
                .map(|c| c.magics.iter().map(|m| m.spell).collect())
                .unwrap_or_default();
            (account, index, object_id, magics)
        }
        None => return,
    };
    for sp in magics {
        if sp == spell::FENCING || sp == spell::SPIRIT_SWORD {
            grant_level(guard, &account, index, object_id, session_id, sp, direct);
        }
    }
}

/// 剑术范围清扫（C# `HumanObject.Attack:3256-3341`）：
/// 前方格无目标时 `Thrusting` 打正前 2 格首个目标（`AI==49` 用 Repulsion，否则 Agility）；
/// `HalfMoon` 从 `PreviousDir(dir)` 起顺时针检查 4 格；`CrossHalfMoon` 检查 8 格；
/// 两者都跳过正前格，每格只打首个可攻击目标。
#[allow(clippy::too_many_arguments)]
pub(crate) fn weapon_attack_sweep(
    guard: &mut RuntimeState,
    session_id: u64,
    spell: u8,
    direction: u8,
    damage_base: i32,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
    logs: &mut Vec<String>,
) {
    let Some(snap) = snapshot_caster(guard, session_id) else { return };
    let magic_of = |guard: &RuntimeState, sp: u8| -> Option<(u8, MagicInfo)> {
        let lv = guard.accounts.get(&snap.account)
            .and_then(|a| a.characters.iter().find(|c| c.index == snap.char_index))
            .and_then(|c| c.magics.iter().find(|m| m.spell == sp))
            .map(|m| m.level)?;
        guard.entities.magics.get(&sp).cloned().map(|info| (lv, info))
    };
    let (cx, cy) = (snap.x, snap.y);
    let front = point_move(cx, cy, direction);

    let single = |guard: &mut RuntimeState,
                  x: i32, y: i32, defence_for: &dyn Fn(&RuntimeState, u32) -> DefenceKind,
                  magic: &Option<(u8, MagicInfo)>,
                  direct: &mut Vec<(u64, ServerMessage)>,
                  broadcast: &mut Vec<ServerMessage>,
                  logs: &mut Vec<String>| {
        for target in cell_targets(guard, x, y) {
            if !is_attack_target(guard, session_id, target) {
                continue;
            }
            if let MagicTargetRef::Player(sid) = target {
                if sid == session_id { continue; }
            }
            let Some((lv, info)) = magic.as_ref() else { break };
            let damage = magic_damage(guard, info, *lv, damage_base);
            let defence = match target {
                MagicTargetRef::Monster(id) => defence_for(guard, id),
                MagicTargetRef::Player(_) => DefenceKind::Agility,
            };
            let _ = direct_hit(
                guard, &snap, spell, *lv, target, damage, defence, direct, broadcast, logs,
            );
            break;
        }
    };

    match spell {
        spell::THRUSTING => {
            let (tx, ty) = point_move(front.0, front.1, direction);
            if !cell_valid(guard, tx, ty) {
                return;
            }
            let magic = magic_of(guard, spell);
            let defence_for = |guard: &RuntimeState, id: u32| -> DefenceKind {
                let ai = guard.world.monsters.get(&id)
                    .and_then(|m| guard.entities.monsters.get(&m.info_id))
                    .map(|i| i.ai)
                    .unwrap_or(0);
                if ai == 49 { DefenceKind::None } else { DefenceKind::Agility }
            };
            single(guard, tx, ty, &defence_for, &magic, direct, broadcast, logs);
        }
        spell::HALF_MOON => {
            let magic = magic_of(guard, spell);
            let defence_for = |_: &RuntimeState, _: u32| DefenceKind::Agility;
            let mut dir = (direction + 7) % 8;
            for _ in 0..4 {
                let (tx, ty) = point_move(cx, cy, dir);
                dir = (dir + 1) % 8;
                if (tx, ty) == front || !cell_valid(guard, tx, ty) {
                    continue;
                }
                single(guard, tx, ty, &defence_for, &magic, direct, broadcast, logs);
            }
        }
        spell::CROSS_HALF_MOON => {
            let magic = magic_of(guard, spell);
            let defence_for = |_: &RuntimeState, _: u32| DefenceKind::Agility;
            let mut dir = direction;
            for _ in 0..8 {
                let (tx, ty) = point_move(cx, cy, dir);
                dir = (dir + 1) % 8;
                if (tx, ty) == front || !cell_valid(guard, tx, ty) {
                    continue;
                }
                single(guard, tx, ty, &defence_for, &magic, direct, broadcast, logs);
            }
        }
        _ => {}
    }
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
    let Some(mut snap) = snapshot_caster(guard, session_id) else { return };
    let user_location = ServerMessage::UserLocation {
        x: snap.x, y: snap.y, direction: snap.direction,
    };
    // CanCast：Dead / ActionTime / SpellTime 由入口与重试队列保证；玩家麻痹/冰冻/眩晕
    // 由 `net::handle` 入口的 `player_blocked_cast` 拦截（C# `HumanObject.CanCast`）；
    // Mount.CanAttack / Fishing 无对应系统。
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
    // C# `BeginMagic`：`Direction = dir;` 发生在分支之前，后续技能（召唤朝向格等）都读新朝向。
    if let Some(character) = character_mut(guard, &snap.account, snap.char_index) {
        character.mp = mp_after;
        character.direction = req.direction % 8;
    }
    snap.direction = req.direction % 8;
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
        spell::FIREBALL | spell::GREAT_FIREBALL | spell::FROST_CRUNCH => {
            // Fireball(target, magic)：目标非法或不可飞行 → targetID = 0（cast 仍为 true）。
            let kind = if req.spell == spell::FROST_CRUNCH {
                DamageKind::FrostCrunch
            } else {
                DamageKind::Fireball
            };
            match build_single_damage(
                guard, &snap, &info, level, &stats, target,
                kind,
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
        spell::VAMPIRISM => {
            // C# `Vampirism(target, magic)`（`HumanObject.cs:4183-4191`）：目标为攻击目标时
            // 排入 +500ms 延时动作；目标非法直接返回（`targetID` 不清零）。
            if let Some(t) = target {
                if let Some(pending) = build_single_damage(
                    guard, &snap, &info, level, &stats, Some(t), DamageKind::Vampirism,
                ) {
                    guard.pending_magic.push(pending);
                }
            }
        }
        spell::TURN_UNDEAD => {
            // C# `TurnUndead(target, magic)`（`HumanObject.cs:4267-4292`）：仅对不死系怪物、
            // 且 `IsAttackTarget` 成立时判定；宠物主人按条件染棕；两级随机都通过才排入
            // +500ms 的 `CompleteMagic` 击杀动作。
            let monster = match target {
                Some(MagicTargetRef::Monster(mid)) => guard.world.monsters.get(&mid)
                    .map(|m| (mid, m.level, m.undead, m.is_pet, m.owner_session, m.hp > 0)),
                _ => None,
            };
            if let Some((mid, mlevel, undead, is_pet, owner, alive)) = monster {
                if alive && undead && is_attack_target(guard, session_id, MagicTargetRef::Monster(mid)) {
                    if is_pet {
                        if let Some(master_sid) = owner {
                            if master_sid != session_id {
                                let now = guard.time_ms;
                                let master_state = get_character(guard, master_sid)
                                    .map(|c| (c.brown_until_ms, c.pk_points));
                                if let Some((brown, pk)) = master_state {
                                    // `master.PKPoints < 200 && master.BrownTime == 0 && !AtWar`（行会战未建模）。
                                    if pk < 200 && now >= brown {
                                        if let Some(caster) = character_mut_by_session(guard, session_id) {
                                            caster.brown_until_ms = now + 60_000;
                                        }
                                    }
                                }
                            }
                        }
                    }
                    // `Random.Next(2) + Level - 1 <= target.Level` → 失败（怪物转向施法者）。
                    let first_fail = next_int(guard, 2) + snap.level as i32 - 1 <= mlevel as i32;
                    if !first_fail {
                        let dif = snap.level as i32 - mlevel as i32 + 15;
                        let threshold = ((level as i32 + 1) << 3) + dif;
                        // `Random.Next(100) >= (magic.Level + 1 << 3) + dif` → 失败。
                        if next_int(guard, 100) < threshold {
                            guard.pending_magic.push(PendingMagic {
                                due_ms: now + 500,
                                map: snap.map.clone(),
                                caster_session: session_id,
                                caster_account: snap.account.clone(),
                                caster_index: snap.char_index,
                                caster_object_id: snap.object_id,
                                spell: req.spell,
                                level,
                                kind: PendingMagicKind::TurnUndead { target: mid },
                            });
                        }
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
        spell::TELEPORT => {
            // C# `HumanObject.cs:3587-3590`：`DelayedAction(..., Envir.Time + 200, magic, location)`；
            // 落点不取 `C.Magic.Location`，由 `PlayerObject.MagicTeleport` 在绑定地图随机寻点。
            guard.pending_magic.push(PendingMagic {
                due_ms: now + 200,
                map: snap.map.clone(),
                caster_session: session_id,
                caster_account: snap.account.clone(),
                caster_index: snap.char_index,
                caster_object_id: snap.object_id,
                spell: req.spell,
                level,
                kind: PendingMagicKind::Teleport,
            });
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
        spell::FIRE_WALL => {
            // C# `HumanObject.FireWall`（`HumanObject.cs:4200-4233`）：先按地图 `FIREWALLLIMIT/COUNT`
            // 回收最旧一批自己的火墙，回收失败只提示并中止；成功后计算伤害、批次号 +1、+500ms 生成。
            if fire_wall_limit_abort(guard, &snap, broadcast) {
                direct.push((session_id, ServerMessage::Chat {
                    message: "无法回收现有火墙，请稍候。".into(), chat_type: 1,
                }));
            } else {
                let damage = cast_damage_mc(guard, &info, level, &stats);
                let (cx, cy) = locked_location(guard, &snap, target, &req);
                let cast_id = character_mut(guard, &snap.account, snap.char_index)
                    .map(|c| {
                        c.fire_wall_cast_seq = c.fire_wall_cast_seq.wrapping_add(1);
                        c.fire_wall_cast_seq
                    })
                    .unwrap_or(0);
                guard.pending_magic.push(PendingMagic {
                    due_ms: now + 500,
                    map: snap.map.clone(),
                    caster_session: session_id,
                    caster_account: snap.account.clone(),
                    caster_index: snap.char_index,
                    caster_object_id: snap.object_id,
                    spell: req.spell,
                    level,
                    kind: PendingMagicKind::FireWall { x: cx, y: cy, damage, cast_id },
                });
            }
        }
        spell::MAGIC_SHIELD => {
            // C# `HumanObject.cs:3640`：`DelayedAction(..., +500, magic,
            // magic.GetPower(GetAttackPower(Stats[MinMC], Stats[MaxMC]) + 15))`。
            let base = get_attack_power(guard, stats.min_mc, stats.max_mc, stats.luck) + 15;
            let value = magic_power_with(guard, &info, level, base);
            guard.pending_magic.push(PendingMagic {
                due_ms: now + 500,
                map: snap.map.clone(),
                caster_session: session_id,
                caster_account: snap.account.clone(),
                caster_index: snap.char_index,
                caster_object_id: snap.object_id,
                spell: req.spell,
                level,
                kind: PendingMagicKind::MagicShield { value },
            });
        }
        spell::MAGIC_BOOSTER => {
            // C# `HumanObject.MagicBooster`（`HumanObject.cs:4396-4401`）：
            // `bonus = 6 + magic.Level * 6`，+500ms 由 `CompleteMagic` 加 Buff。
            let bonus = 6 + level as i32 * 6;
            guard.pending_magic.push(PendingMagic {
                due_ms: now + 500,
                map: snap.map.clone(),
                caster_session: session_id,
                caster_account: snap.account.clone(),
                caster_index: snap.char_index,
                caster_object_id: snap.object_id,
                spell: req.spell,
                level,
                kind: PendingMagicKind::MagicBooster { bonus },
            });
        }
        spell::BLIZZARD | spell::METEOR_STRIKE => {
            // C# `HumanObject.Blizzard` / `MeteorStrike`（`HumanObject.cs:4357-4380`）：
            // `ActiveBlizzard = true`、伤害 `GetDamage(MC)`，+500ms 后在落点 5×5 逐格生成
            // （`Map.cs:1696-1812`，`ExpireTime=now+3000`、`TickSpeed=440`、`StartTime=now+800`）。
            let (cx, cy) = locked_location(guard, &snap, target, &req);
            let damage = cast_damage_mc(guard, &info, level, &stats);
            if let Some(character) = character_mut(guard, &snap.account, snap.char_index) {
                character.active_blizzard = true;
            }
            let kind = if req.spell == spell::BLIZZARD {
                PendingMagicKind::Blizzard { x: cx, y: cy, damage }
            } else {
                PendingMagicKind::MeteorStrike { x: cx, y: cy, damage }
            };
            guard.pending_magic.push(PendingMagic {
                due_ms: now + 500,
                map: snap.map.clone(),
                caster_session: session_id,
                caster_account: snap.account.clone(),
                caster_index: snap.char_index,
                caster_object_id: snap.object_id,
                spell: req.spell,
                level,
                kind,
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
        spell::ICE_THRUST => {
            // C# `HumanObject.IceThrust`（`HumanObject.cs:4382-4394`）：
            // 基础 `GetAttackPower(MinMC,MaxMC)`，`Random.Next(100) < 1+Luck` 时翻倍，
            // 再 `magic.GetDamage(...)`；+1500ms 在正前 3×3 结算，远排伤害为 `(int)(damage*0.6)`。
            let damage_base = get_attack_power(
                guard, stats.min_mc, stats.max_mc, stats.luck,
            );
            let damage_base = if next_int(guard, 100) < 1 + stats.luck {
                damage_base.saturating_mul(2)
            } else {
                damage_base
            };
            let damage = magic_damage(guard, &info, level, damage_base);
            let dir = req.direction % 8;
            let (cx, cy) = point_move(snap.x, snap.y, dir);
            guard.pending_magic.push(PendingMagic {
                due_ms: now + 1_500,
                map: snap.map.clone(),
                caster_session: session_id,
                caster_account: snap.account.clone(),
                caster_index: snap.char_index,
                caster_object_id: snap.object_id,
                spell: req.spell,
                level,
                kind: PendingMagicKind::IceThrust {
                    x: cx, y: cy, direction: dir,
                    near: damage,
                    far: (damage as f64 * 0.6) as i32,
                },
            });
        }
        spell::THUNDER_STORM | spell::FLAME_FIELD | spell::STORM_ESCAPE => {
            // C# `ThunderStorm(magic)` / `FlameField` / `StormEscape`：以施法位置为中心 5×5
            // （`Map.cs:1365-1407`）。StormEscape 不把伤害 `/10`，但额外排入 +750ms 传送动作。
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
            if req.spell == spell::STORM_ESCAPE {
                // C# `HumanObject.cs:3632-3638`：`ActionList.Add(DelayedAction(..., +750, magic, location))`。
                guard.pending_magic.push(PendingMagic {
                    due_ms: now + 750,
                    map: snap.map.clone(),
                    caster_session: session_id,
                    caster_account: snap.account.clone(),
                    caster_index: snap.char_index,
                    caster_object_id: snap.object_id,
                    spell: req.spell,
                    level,
                    kind: PendingMagicKind::StormEscape { x: req.x, y: req.y },
                });
            }
        }
        spell::ELECTRIC_SHOCK => {
            // C# `HumanObject.cs:3569-3571`：`ActionList.Add(new DelayedAction(DelayedType.Magic,
            // Envir.Time + 500, magic, target as MonsterObject));`
            // 目标不是怪物（空或玩家）时 C# 的 `data[1]` 为 null，延时结算直接 return，这里不排入。
            if let Some(MagicTargetRef::Monster(mid)) = target {
                guard.pending_magic.push(PendingMagic {
                    due_ms: now + 500,
                    map: snap.map.clone(),
                    caster_session: session_id,
                    caster_account: snap.account.clone(),
                    caster_index: snap.char_index,
                    caster_object_id: snap.object_id,
                    spell: req.spell,
                    level,
                    kind: PendingMagicKind::ElectricShock { target: mid },
                });
            }
        }
        spell::MIRRORING => {
            // C# `HumanObject.Mirroring`（`HumanObject.cs:4322-4355`）：`NoPets` 地图只提示；
            // 已存在存活分身则 +500ms 让它 `Die()`（不训练）；否则 `LevelMagic` 并创建新分身，
            // +500ms 在 `Front`（施法瞬间朝向前一格）出现，非法格落回施法者当前位置。
            let no_pets = guard.maps.iter()
                .find(|m| m.file == snap.map)
                .map(|m| m.no_pets)
                .unwrap_or(false);
            if no_pets {
                direct.push((session_id, ServerMessage::Chat {
                    message: "无法在此地图召唤宠物。".to_string(), chat_type: 1,
                }));
            } else {
                let existing = guard.world.monsters.values()
                    .filter(|m| m.is_pet && m.owner_session == Some(session_id)
                        && m.hp > 0 && m.name == CLONE_NAME)
                    .map(|m| m.object_id)
                    .min();
                if let Some(pet_id) = existing {
                    guard.pending_magic.push(PendingMagic {
                        due_ms: now + 500,
                        map: snap.map.clone(),
                        caster_session: session_id,
                        caster_account: snap.account.clone(),
                        caster_index: snap.char_index,
                        caster_object_id: snap.object_id,
                        spell: req.spell,
                        level,
                        kind: PendingMagicKind::MirroringKill { pet_id },
                    });
                } else if let Some(clone_info) = guard.entities.monsters.values()
                    .find(|m| m.name == CLONE_NAME)
                    .cloned()
                {
                    grant_level(
                        guard, &snap.account, snap.char_index, snap.object_id,
                        session_id, req.spell, direct,
                    );
                    // C# `MonsterObject.GetMonster(info)` 的 `PetLevel` 为 0（未经过宠物等级加成），
                    // 因此按 0 级构造，仅带 `Master = this`。
                    let pet = build_pet(&clone_info, session_id, 0, snap.direction % 8);
                    let (fx, fy) = point_move(snap.x, snap.y, snap.direction % 8);
                    guard.pending_magic.push(PendingMagic {
                        due_ms: now + 500,
                        map: snap.map.clone(),
                        caster_session: session_id,
                        caster_account: snap.account.clone(),
                        caster_index: snap.char_index,
                        caster_object_id: snap.object_id,
                        spell: req.spell,
                        level,
                        kind: PendingMagicKind::MirroringSpawn {
                            pet: Box::new(pet), front_x: fx, front_y: fy,
                        },
                    });
                }
            }
        }
        // ================= 战士 1-17 =================
        spell::PROTECTION_FIELD => {
            let duration = (45 + 15 * level as i64) * 1000;
            let add = round_half_even(stats.max_ac as f32 * (0.2 + 0.03 * level as f32));
            caster_buff(
                guard, &snap.account, snap.char_index, session_id, snap.object_id,
                buff_type::PROTECTION_FIELD, duration,
                vec![(stat::MAX_AC, add), (stat::MIN_AC, add)], Vec::new(), direct, broadcast,
            );
            if let Some(c) = character_mut(guard, &snap.account, snap.char_index) {
                c.operate_time_ms = 0;
            }
            grant_level(guard, &snap.account, snap.char_index, snap.object_id, session_id, req.spell, direct);
        }
        spell::RAGE => {
            let duration = (18 + 6 * level as i64) * 1000;
            let add = round_half_even(stats.max_dc as f32 * (0.12 + 0.03 * level as f32));
            caster_buff(
                guard, &snap.account, snap.char_index, session_id, snap.object_id,
                buff_type::RAGE, duration,
                vec![(stat::MAX_DC, add), (stat::MIN_DC, add)], Vec::new(), direct, broadcast,
            );
            if let Some(c) = character_mut(guard, &snap.account, snap.char_index) {
                c.operate_time_ms = 0;
            }
            grant_level(guard, &snap.account, snap.char_index, snap.object_id, session_id, req.spell, direct);
        }
        spell::FURY | spell::IMMORTAL_SKIN => {
            push_pending(
                guard, &snap, req.spell, level,
                PendingMagicKind::WarriorBuff { spell: req.spell }, now + 500,
            );
        }
        spell::LION_ROAR => {
            push_pending(
                guard, &snap, req.spell, level,
                PendingMagicKind::LionRoar { x: snap.x, y: snap.y, battle_cry: false }, now + 500,
            );
        }
        spell::BATTLE_CRY => {
            // C# `HumanObject.Magic:3667-3669`：`case Spell.LionRoar: case Spell.BattleCry:`
            // 共用 +500ms `DelayedType.Magic`，结算走 `Map.cs:2313` 的战吼分支。
            push_pending(
                guard, &snap, req.spell, level,
                PendingMagicKind::LionRoar { x: snap.x, y: snap.y, battle_cry: true }, now + 500,
            );
        }
        spell::PORTAL => {
            // C# `HumanObject.Portal`（`HumanObject.cs:5844-5862`）：
            // 目标格必须 `ValidPoint`；自己已有 2 个传送门时失败；`CanFly` 通过才成功。
            let (px, py) = (req.x, req.y);
            let portal_count = guard.spell_objects.iter()
                .filter(|so| so.spell == spell::PORTAL && so.caster_session == session_id)
                .count();
            if cell_valid(guard, px, py) && portal_count < 2 {
                if can_fly(guard, snap.x, snap.y, px, py) {
                    let duration = 30 + level as i32 * 30;
                    let passthrough = level as i32 * 2 - 1;
                    push_pending(
                        guard, &snap, req.spell, level,
                        PendingMagicKind::Portal { x: px, y: py, duration, passthrough },
                        now + 500,
                    );
                    cast = true;
                }
            }
        }
        spell::FAST_MOVE => {
            // C# `HumanObject.Magic` 无 `Spell.FastMove` 分支，落入 `default: cast = false; break;`
            // （`Envir.cs:1048` 该技能定义已被注释），不产生任何效果。
            cast = false;
        }
        spell::ENTRAPMENT => {
            if let Some(t @ MagicTargetRef::Monster(mid)) = target {
                if is_attack_target(guard, session_id, t) {
                    push_pending(
                        guard, &snap, req.spell, level,
                        PendingMagicKind::Entrapment { target: mid }, now + 500,
                    );
                }
            }
        }
        spell::BLADE_AVALANCHE => {
            let damage_base = get_attack_power(guard, stats.min_dc, stats.max_dc, stats.luck);
            let damage_base = if next_int(guard, 100) <= 1 + stats.luck {
                damage_base.saturating_mul(2)
            } else {
                damage_base
            };
            let damage = magic_damage(guard, &info, level, damage_base);
            let dir = snap.direction;
            let locs = [
                point_move(snap.x, snap.y, (dir + 7) % 8),
                point_move(snap.x, snap.y, dir),
                point_move(snap.x, snap.y, (dir + 1) % 8),
            ];
            let mut train = false;
            for start in locs {
                for j in 0..3 {
                    let (hx, hy) = point_step(start.0, start.1, dir, j);
                    if !cell_valid(guard, hx, hy) {
                        continue;
                    }
                    let value = if j <= 1 { damage } else { (damage as f64 * 0.6) as i32 };
                    for t in cell_targets(guard, hx, hy) {
                        if !matches!(t, MagicTargetRef::Monster(_) | MagicTargetRef::Player(_)) {
                            continue;
                        }
                        if !is_attack_target(guard, session_id, t) {
                            continue;
                        }
                        let dealt = direct_hit(
                            guard, &snap, req.spell, level, t, value, DefenceKind::Mac,
                            direct, broadcast, logs,
                        );
                        if dealt > 0 {
                            train = true;
                        }
                    }
                }
            }
            if train {
                grant_level(guard, &snap.account, snap.char_index, snap.object_id, session_id, req.spell, direct);
            }
        }
        spell::SLASHING_BURST => {
            let damage_base = get_attack_power(guard, stats.min_dc, stats.max_dc, stats.luck);
            let damage = magic_damage(guard, &info, level, damage_base);
            let dir = snap.direction;
            push_pending(
                guard, &snap, req.spell, level,
                PendingMagicKind::SlashingBurst {
                    x: snap.x, y: snap.y, direction: dir, damage,
                },
                now + 500,
            );
            let location = point_step(snap.x, snap.y, dir, 2);
            if cell_valid(guard, location.0, location.1) && !cell_has_blocking(guard, location.0, location.1) {
                if let Some(c) = character_mut(guard, &snap.account, snap.char_index) {
                    c.x = location.0;
                    c.y = location.1;
                }
                broadcast.push(ServerMessage::ObjectRemove { object_id: snap.object_id });
                direct.push((session_id, ServerMessage::UserLocation {
                    x: location.0, y: location.1, direction: dir,
                }));
            }
        }
        spell::SHOULDER_DASH => {
            // C# `ShoulderDash`（`HumanObject.cs:5026-5210`）：含提前 `return`，不再下发 `S.Magic`。
            if player_blocked_move(guard, session_id) {
                return;
            }
            let dir = snap.direction;
            let dist = next_int(guard, 2) + level as i32 + 2;
            let mut dash_target: Option<MagicTargetRef> = None;
            let mut blocking = false;
            let mut travelled = 0i32;
            let (mut cur_x, mut cur_y) = (snap.x, snap.y);
            for i in 0..dist {
                if blocking {
                    break;
                }
                let (nx, ny) = point_move(cur_x, cur_y, dir);
                if !cell_valid(guard, nx, ny) || pk::in_safe_zone(guard, &snap.map, nx, ny) {
                    break;
                }
                if i == 0 {
                    for t in cell_targets(guard, nx, ny) {
                        if is_attack_target(guard, session_id, t)
                            && target_level(guard, t) < snap.level as i32
                        {
                            dash_target = Some(t);
                            break;
                        }
                        // 阻挡对象直接截停（C# `ob.Blocking`）
                        if cell_has_blocking(guard, nx, ny) {
                            blocking = true;
                            break;
                        }
                    }
                    if blocking {
                        break;
                    }
                }
                let mut can_dash = false;
                if dash_target.is_none() {
                    if cell_has_blocking(guard, nx, ny) {
                        blocking = true;
                    } else {
                        can_dash = true;
                    }
                } else {
                    let moved = push_target(guard, dash_target.unwrap(), dir, 1, direct, broadcast);
                    if moved == 0 {
                        blocking = true;
                    } else {
                        can_dash = true;
                    }
                }
                if can_dash {
                    if let Some(c) = character_mut(guard, &snap.account, snap.char_index) {
                        c.x = nx;
                        c.y = ny;
                    }
                    direct.push((session_id, ServerMessage::UserDash { x: nx, y: ny, direction: dir }));
                    broadcast.push(ServerMessage::ObjectDash {
                        object_id: snap.object_id, x: nx, y: ny, direction: dir,
                    });
                    cur_x = nx;
                    cur_y = ny;
                    travelled += 1;
                }
            }
            if travelled == 0 {
                direct.push((session_id, ServerMessage::UserDashFail {
                    x: snap.x, y: snap.y, direction: dir,
                }));
                broadcast.push(ServerMessage::ObjectDashFail {
                    object_id: snap.object_id, x: snap.x, y: snap.y, direction: dir,
                });
                let msg = if pk::in_safe_zone(guard, &snap.map, snap.x, snap.y) {
                    "安全区内不能推人"
                } else {
                    "推人力量不足"
                };
                direct.push((session_id, ServerMessage::Chat {
                    message: msg.to_string(), chat_type: 1,
                }));
            } else {
                if let Some(t) = dash_target {
                    let damage = magic_damage(guard, &info, level, 0);
                    direct_hit(
                        guard, &snap, req.spell, level, t, damage, DefenceKind::None,
                        direct, broadcast, logs,
                    );
                }
                grant_level(guard, &snap.account, snap.char_index, snap.object_id, session_id, req.spell, direct);
            }
            if let Some(c) = character_mut(guard, &snap.account, snap.char_index) {
                c.action_time_ms = now + MOVE_DELAY;
                if let Some(m) = c.magics.iter_mut().find(|m| m.spell == req.spell) {
                    m.cast_time_ms = now as i64;
                }
            }
            direct.push((session_id, ServerMessage::MagicCast { spell: req.spell }));
            return;
        }
        // ================= 刺客 91-107 =================
        spell::FIRE_BURST => {
            let ctx = CastCtx {
                snap: &snap, info: &info, level, stats: &stats, req: &req, now,
            };
            cast_taoist_spell(
                guard, &ctx, req.spell, target, &mut cast, &mut target_id,
                direct, broadcast, logs,
            );
        }
        spell::HASTE | spell::LIGHT_BODY => {
            push_pending(
                guard, &snap, req.spell, level,
                PendingMagicKind::Haste { spell: req.spell }, now + 500,
            );
        }
        spell::HEAVENLY_SWORD => {
            let base = get_attack_power(guard, stats.min_dc, stats.max_dc, stats.luck);
            let damage = magic_damage(guard, &info, level, base);
            push_pending(
                guard, &snap, req.spell, level,
                PendingMagicKind::HeavenlySword {
                    x: snap.x, y: snap.y, direction: snap.direction, damage,
                },
                now + 500,
            );
        }
        spell::SWIFT_FEET => {
            guard.player_skills.entry(session_id).or_default().active_swift_feet = true;
            let duration = 25_000 + level as i64 * 5_000;
            caster_buff(
                guard, &snap.account, snap.char_index, session_id, snap.object_id,
                buff_type::SWIFT_FEET, duration, Vec::new(), Vec::new(), direct, broadcast,
            );
            grant_level(guard, &snap.account, snap.char_index, snap.object_id, session_id, req.spell, direct);
        }
        spell::MOON_LIGHT => {
            let time = get_attack_power(guard, stats.min_ac, stats.max_ac, stats.luck);
            let duration = (time as i64 + (level as i64 + 1) * 5) * 500;
            caster_buff(
                guard, &snap.account, snap.char_index, session_id, snap.object_id,
                buff_type::MOON_LIGHT, duration, Vec::new(), Vec::new(), direct, broadcast,
            );
            grant_level(guard, &snap.account, snap.char_index, snap.object_id, session_id, req.spell, direct);
        }
        spell::MOON_MIST => {
            let has_moon_light = has_buff_player(guard, &snap.account, snap.char_index, buff_type::MOON_LIGHT);
            if !has_moon_light {
                let time = get_attack_power(guard, stats.min_ac, stats.max_ac, stats.luck);
                let duration = (time as i64 + (level as i64 + 1) * 5) * 500;
                caster_buff(
                    guard, &snap.account, snap.char_index, session_id, snap.object_id,
                    buff_type::MOON_LIGHT, duration, Vec::new(), Vec::new(), direct, broadcast,
                );
                broadcast.push(object_effect(snap.object_id, spell_effect::MOON_MIST));
                let base = get_attack_power(guard, stats.min_dc, stats.max_dc, stats.luck);
                let damage = magic_damage(guard, &info, level, base);
                push_pending(
                    guard, &snap, req.spell, level,
                    PendingMagicKind::MoonMist { x: snap.x, y: snap.y, damage }, now + 500,
                );
                grant_level(guard, &snap.account, snap.char_index, snap.object_id, session_id, req.spell, direct);
            }
        }
        spell::DARK_BODY => {
            let no_pets = guard.maps.iter()
                .find(|m| m.file == snap.map)
                .map(|m| m.no_pets)
                .unwrap_or(false);
            if no_pets {
                direct.push((session_id, ServerMessage::Chat {
                    message: "无法在此地图召唤宠物。".into(), chat_type: 1,
                }));
            } else if let Some(t) = target {
                let _ = t;
                let existing = guard.world.monsters.values()
                    .filter(|m| m.is_pet && m.owner_session == Some(session_id)
                        && m.hp > 0 && m.name == ASSASSIN_CLONE_NAME)
                    .map(|m| m.object_id)
                    .min();
                if let Some(pet_id) = existing {
                    if let Some((x, y, d)) = guard.world.monsters.get(&pet_id)
                        .map(|m| (m.x, m.y, m.direction))
                    {
                        world::remove_monster(guard, pet_id);
                        broadcast.push(ServerMessage::ObjectDied {
                            object_id: pet_id, x, y, direction: d, kind: 0,
                        });
                        broadcast.push(ServerMessage::ObjectRemove { object_id: pet_id });
                    }
                } else if let Some(clone_info) = guard.entities.monsters.values()
                    .find(|m| m.name == ASSASSIN_CLONE_NAME)
                    .cloned()
                {
                    let mut pet = build_pet(&clone_info, session_id, 0, snap.direction);
                    pet.max_pet_level = 0;
                    spawn_pet_at(
                        guard, session_id, pet, (snap.x, snap.y), (snap.x, snap.y), broadcast,
                    );
                    if !has_buff_player(guard, &snap.account, snap.char_index, buff_type::DARK_BODY) {
                        grant_level(guard, &snap.account, snap.char_index, snap.object_id, session_id, req.spell, direct);
                    }
                    let time = get_attack_power(guard, stats.min_ac, stats.max_ac, stats.luck);
                    let duration = (time as i64 + (level as i64 + 1) * 5) * 500;
                    caster_buff(
                        guard, &snap.account, snap.char_index, session_id, snap.object_id,
                        buff_type::DARK_BODY, duration, Vec::new(), Vec::new(), direct, broadcast,
                    );
                }
            }
        }
        spell::TRAP => {
            let mut allowed = false;
            if let Some(MagicTargetRef::Monster(mid)) = target {
                if is_attack_target(guard, session_id, MagicTargetRef::Monster(mid)) {
                    let mlevel = guard.world.monsters.get(&mid).map(|m| m.level as i32).unwrap_or(0);
                    if mlevel < snap.level as i32 + 2 {
                        allowed = true;
                    }
                }
            }
            if allowed {
                if let Some(MagicTargetRef::Monster(mid)) = target {
                    grant_level(guard, &snap.account, snap.char_index, snap.object_id, session_id, req.spell, direct);
                    push_pending(
                        guard, &snap, req.spell, level,
                        PendingMagicKind::Trap { target: mid, value: 60000 }, now + 500,
                    );
                    cast = true;
                }
            } else {
                cast = false;
            }
        }
        spell::POISON_SWORD => {
            match find_poison(guard, &snap, 1, 0) {
                None => {
                    cast = false;
                }
                Some((pos, uid, _shape)) => {
                    let base = get_attack_power(guard, stats.min_dc, stats.max_dc, stats.luck);
                    let power = magic_damage(guard, &info, level, base);
                    let mut dir = (snap.direction + 7) % 8;
                    for _ in 0..5 {
                        let (hx, hy) = point_move(snap.x, snap.y, dir);
                        dir = (dir + 1) % 8;
                        if !cell_valid(guard, hx, hy) {
                            continue;
                        }
                        for t in cell_targets(guard, hx, hy) {
                            if !matches!(t, MagicTargetRef::Monster(_) | MagicTargetRef::Player(_)) {
                                continue;
                            }
                            if !is_attack_target(guard, session_id, t) {
                                continue;
                            }
                            let pv = power / 10 + level as i32 + 1
                                + next_int(guard, stats.poison_attack);
                            let poison = Poison {
                                owner_session: Some(session_id),
                                owner_object_id: snap.object_id,
                                ptype: poison_type::GREEN,
                                value: pv,
                                duration: 3 + power as i64 / 10 + level as i64 * 3,
                                time: 0,
                                tick_time: 0,
                                tick_speed: 1000,
                            };
                            apply_poison_target(
                                guard, t, poison, Some(session_id), false, true, broadcast,
                            );
                            reset_operate_time(guard, t);
                            break;
                        }
                    }
                    grant_level(guard, &snap.account, snap.char_index, snap.object_id, session_id, req.spell, direct);
                    consume_item(guard, &snap, pos, uid, 1, direct);
                }
            }
        }
        spell::CRESCENT_SLASH => {
            let damage_base = get_attack_power(guard, stats.min_dc, stats.max_dc, stats.luck);
            let damage_base = if next_int(guard, 100) <= stats.accuracy {
                damage_base.saturating_mul(2)
            } else {
                damage_base
            };
            let damage = magic_damage(guard, &info, level, damage_base);
            let due = now + stats.attack_speed_ms.max(0) as u64;
            push_pending(
                guard, &snap, req.spell, level,
                PendingMagicKind::CrescentSlash { direction: snap.direction, damage },
                due,
            );
        }
        spell::CAT_TONGUE => {
            let mut ok = false;
            if let Some(t) = target {
                if is_attack_target(guard, session_id, t) {
                    if let Some((map, tx, ty)) = target_position(guard, t) {
                        if map == snap.map && can_fly(guard, snap.x, snap.y, tx, ty) {
                            let base = get_attack_power(guard, stats.min_dc, stats.max_dc, stats.luck);
                            let damage = magic_damage(guard, &info, level, base);
                            let dist = max_distance(snap.x, snap.y, tx, ty);
                            push_pending(
                                guard, &snap, req.spell, level,
                                PendingMagicKind::CatTongue { target: t, x: tx, y: ty, damage },
                                now + dist as u64 * 50 + 500,
                            );
                            ok = true;
                        }
                    }
                }
            }
            if !ok {
                target_id = 0;
            }
        }
        spell::FLASH_DASH => {
            let dir = snap.direction;
            let mut travel = 0i32;
            let mut blocked = false;
            let jump_distance = if level <= 1 { 0 } else { 1 };
            let mut location = (snap.x, snap.y);
            for _ in 0..jump_distance {
                location = point_move(location.0, location.1, dir);
                if !cell_valid(guard, location.0, location.1) {
                    break;
                }
                if cell_has_blocking(guard, location.0, location.1) {
                    blocked = true;
                }
                if blocked {
                    break;
                }
                travel += 1;
            }
            if travel > 0 {
                if let Some(c) = character_mut(guard, &snap.account, snap.char_index) {
                    c.x = location.0;
                    c.y = location.1;
                }
                direct.push((session_id, ServerMessage::UserDashAttack {
                    x: location.0, y: location.1, direction: dir,
                }));
                broadcast.push(ServerMessage::ObjectDashAttack {
                    object_id: snap.object_id, x: location.0, y: location.1,
                    direction: dir, distance: travel,
                });
            } else {
                broadcast.push(ServerMessage::ObjectAttack {
                    object_id: snap.object_id, x: snap.x, y: snap.y,
                    direction: dir, spell: 0, level: 0, kind: 0,
                });
            }
            let attack_delay = (stats.attack_speed_ms - 120).max(300);
            if let Some(c) = character_mut(guard, &snap.account, snap.char_index) {
                c.action_time_ms = now;
                c.attack_time_ms = now + attack_delay as u64;
                c.spell_time_ms = now + 300;
                if let Some(m) = c.magics.iter_mut().find(|m| m.spell == req.spell) {
                    m.cast_time_ms = now as i64;
                }
            }
            let hit_cell = point_move(location.0, location.1, dir);
            let mut success = false;
            if cell_valid(guard, hit_cell.0, hit_cell.1) {
                let base = get_attack_power(guard, stats.min_dc, stats.max_dc, stats.luck);
                let damage = magic_damage(guard, &info, level, base);
                let hit_targets = cell_targets(guard, hit_cell.0, hit_cell.1);
                for t in hit_targets {
                    if !matches!(t, MagicTargetRef::Monster(_) | MagicTargetRef::Player(_)) {
                        continue;
                    }
                    if !is_attack_target(guard, session_id, t) {
                        continue;
                    }
                    direct_hit(
                        guard, &snap, req.spell, level, t, damage, DefenceKind::Ac,
                        direct, broadcast, logs,
                    );
                    success = true;
                    // C#：`(Race != Player || PvpCanResistPoison) && Random.Next(PoisonAttackWeight)
                    //      >= PoisonResist && Random.Next(15) <= Level + 1` → 眩晕（默认配置仅怪物生效）
                    let is_player = matches!(t, MagicTargetRef::Player(_));
                    if !is_player {
                        if next_int(guard, POISON_ATTACK_WEIGHT) >= 0
                            && next_int(guard, 15) <= level as i32 + 1
                        {
                            let poison = Poison {
                                owner_session: Some(session_id),
                                owner_object_id: snap.object_id,
                                ptype: poison_type::STUN,
                                value: 0,
                                duration: level as i64 + 1,
                                time: 0,
                                tick_time: 0,
                                tick_speed: 1000,
                            };
                            apply_poison_target(
                                guard, t, poison, Some(session_id), false, true, broadcast,
                            );
                            reset_operate_time(guard, t);
                        }
                    }
                }
            }
            if success {
                grant_level(guard, &snap.account, snap.char_index, snap.object_id, session_id, req.spell, direct);
            }
            direct.push((session_id, ServerMessage::MagicCast { spell: req.spell }));
            return;
        }
        // ================= 弓手 121-141 =================
        spell::STRAIGHT_SHOT | spell::DOUBLE_SHOT | spell::VAMPIRE_SHOT
        | spell::POISON_SHOT | spell::CRIPPLE_SHOT => {
            let mut ok = false;
            if let Some(t) = target {
                if is_attack_target(guard, session_id, t) {
                    if let Some((map, tx, ty)) = target_position(guard, t) {
                        let mental = guard.player_skills.get(&session_id).map(|s| s.mental_state).unwrap_or(0);
                        if map == snap.map && (mental == 1 || can_fly(guard, snap.x, snap.y, tx, ty)) {
                            let dist = max_distance(snap.x, snap.y, tx, ty);
                            let base = range_attack_power(guard, stats.min_mc, stats.max_mc, stats.luck, dist);
                            let damage = magic_damage(guard, &info, level, base);
                            let damage = apply_archer_state(
                                guard, &snap.account, snap.char_index, snap.object_id, session_id, damage, direct,
                            );
                            let delay = dist as u64 * 50 + 500;
                            push_pending(
                                guard, &snap, req.spell, level,
                                PendingMagicKind::ArrowShot {
                                    target: t, x: tx, y: ty, damage, kind: 0,
                                },
                                now + delay,
                            );
                            if req.spell == spell::DOUBLE_SHOT {
                                push_pending(
                                    guard, &snap, req.spell, level,
                                    PendingMagicKind::ArrowShot {
                                        target: t, x: tx, y: ty, damage, kind: 0,
                                    },
                                    now + delay + 50,
                                );
                            }
                            ok = true;
                        }
                    }
                }
            }
            if !ok {
                target_id = 0;
            }
        }
        spell::NAPALM_SHOT => {
            let mut ok = false;
            if let Some(t) = target {
                if is_attack_target(guard, session_id, t) {
                    if let Some((map, tx, ty)) = target_position(guard, t) {
                        let mental = guard.player_skills.get(&session_id).map(|s| s.mental_state).unwrap_or(0);
                        if map == snap.map && (mental == 1 || can_fly(guard, snap.x, snap.y, tx, ty)) {
                            let dist = max_distance(snap.x, snap.y, tx, ty);
                            let base = range_attack_power(guard, stats.min_mc, stats.max_mc, stats.luck, dist);
                            let damage = magic_damage(guard, &info, level, base);
                            let damage = apply_archer_state(
                                guard, &snap.account, snap.char_index, snap.object_id, session_id, damage, direct,
                            );
                            push_pending(
                                guard, &snap, req.spell, level,
                                PendingMagicKind::ArrowShot {
                                    target: t, x: tx, y: ty, damage, kind: 1,
                                },
                                now + dist as u64 * 50 + 500,
                            );
                            ok = true;
                        }
                    }
                }
            }
            if !ok {
                target_id = 0;
            }
        }
        spell::EXPLOSIVE_TRAP => {
            let dir = snap.direction;
            let (fx, fy) = point_move(snap.x, snap.y, dir);
            let mut trap_ids: Vec<i32> = guard.spell_objects.iter()
                .filter(|so| so.map == snap.map && so.spell == spell::EXPLOSIVE_TRAP
                    && so.caster_session == session_id)
                .map(|so| so.explosive_trap_id)
                .collect();
            trap_ids.sort_unstable();
            trap_ids.dedup();
            let max = level as i32 + 1;
            if trap_ids.len() < max as usize {
                let mut free: Option<i32> = None;
                for i in 0..max {
                    if !trap_ids.contains(&i) {
                        free = Some(i);
                        break;
                    }
                }
                if let Some(trap_id) = free {
                    let base = get_attack_power(guard, stats.min_mc, stats.max_mc, stats.luck);
                    let damage = magic_damage(guard, &info, level, base);
                    push_pending(
                        guard, &snap, req.spell, level,
                        PendingMagicKind::ExplosiveTrap {
                            x: fx, y: fy, direction: dir, damage, trap_id,
                        },
                        now + 500,
                    );
                }
            }
        }
        spell::DELAYED_EXPLOSION => {
            let mut ok = false;
            if let Some(t) = target {
                if is_attack_target(guard, session_id, t) {
                    if let Some((map, tx, ty)) = target_position(guard, t) {
                        if map == snap.map && can_fly(guard, snap.x, snap.y, tx, ty) {
                            let base = get_attack_power(guard, stats.min_mc, stats.max_mc, stats.luck);
                            let damage = magic_damage(guard, &info, level, base);
                            let dist = max_distance(snap.x, snap.y, tx, ty);
                            push_pending(
                                guard, &snap, req.spell, level,
                                PendingMagicKind::DelayedExplosion {
                                    target: t, x: tx, y: ty, damage,
                                },
                                now + dist as u64 * 50 + 500,
                            );
                            ok = true;
                        }
                    }
                }
            }
            if !ok {
                target_id = 0;
            }
        }
        spell::CONCENTRATION => {
            let duration = (45 + 15 * level as i64) * 1000;
            caster_buff(
                guard, &snap.account, snap.char_index, session_id, snap.object_id,
                buff_type::CONCENTRATION, duration, Vec::new(), Vec::new(), direct, broadcast,
            );
            if let Some(c) = character_mut(guard, &snap.account, snap.char_index) {
                c.operate_time_ms = 0;
            }
            direct.push((session_id, ServerMessage::SetConcentration {
                object_id: snap.object_id, enabled: true, interrupted: false,
            }));
            broadcast.push(ServerMessage::SetConcentration {
                object_id: snap.object_id, enabled: true, interrupted: false,
            });
            grant_level(guard, &snap.account, snap.char_index, snap.object_id, session_id, req.spell, direct);
        }
        spell::ELEMENTAL_SHOT => {
            let has_elemental = guard.player_skills.get(&session_id).map(|s| s.has_elemental).unwrap_or(false);
            if has_elemental {
                let mut ok = false;
                if let Some(t) = target {
                    if is_attack_target(guard, session_id, t) {
                        if let Some((map, tx, ty)) = target_position(guard, t) {
                            let mental = guard.player_skills.get(&session_id).map(|s| s.mental_state).unwrap_or(0);
                            if map == snap.map && (mental == 1 || can_fly(guard, snap.x, snap.y, tx, ty)) {
                                let orb = player_orbs_power(guard, session_id, false);
                                let base = get_attack_power(guard, stats.min_mc, stats.max_mc, stats.luck) + orb;
                                let damage = magic_damage(guard, &info, level, base);
                                let dist = max_distance(snap.x, snap.y, tx, ty);
                                push_pending(
                                    guard, &snap, req.spell, level,
                                    PendingMagicKind::ElementalShot { target: t, x: tx, y: ty, damage },
                                    now + dist as u64 * 50 + 500,
                                );
                                ok = true;
                            }
                        }
                    }
                }
                if !ok {
                    target_id = 0;
                }
            } else {
                obtain_element(guard, &snap, true, direct, broadcast);
                grant_level(guard, &snap.account, snap.char_index, snap.object_id, session_id, req.spell, direct);
                target_id = 0;
            }
        }
        spell::ELEMENTAL_BARRIER => {
            let base = get_attack_power(guard, stats.min_mc, stats.max_mc, stats.luck);
            let barrier_power = magic_power_with(guard, &info, level, base);
            push_pending(
                guard, &snap, req.spell, level,
                PendingMagicKind::ElementalBarrier { barrier_power }, now + 500,
            );
        }
        spell::BINDING_SHOT => {
            cast = false;
            let mut ok = false;
            if let Some(t @ MagicTargetRef::Monster(mid)) = target {
                if is_attack_target(guard, session_id, t) {
                    let (mlevel, shock, pos) = guard.world.monsters.get(&mid)
                        .map(|m| (m.level as i32, m.shock_time_ms, (m.x, m.y)))
                        .unwrap_or((i32::MAX, u64::MAX, (snap.x, snap.y)));
                    let mental = guard.player_skills.get(&session_id).map(|s| s.mental_state).unwrap_or(0);
                    if mlevel <= snap.level as i32 + 2
                        && shock < now
                        && (mental == 1 || can_fly(guard, snap.x, snap.y, pos.0, pos.1))
                    {
                        let value = ((level as i64 * 5 + 10) * 1000) as i32;
                        let dist = max_distance(snap.x, snap.y, pos.0, pos.1);
                        push_pending(
                            guard, &snap, req.spell, level,
                            PendingMagicKind::BindingShot {
                                target: t, x: pos.0, y: pos.1, value,
                            },
                            now + dist as u64 * 50 + 500,
                        );
                        ok = true;
                    }
                }
            }
            if ok {
                cast = true;
            } else {
                target_id = 0;
            }
        }
        spell::SUMMON_VAMPIRE | spell::SUMMON_TOAD | spell::SUMMON_SNAKES => {
            let no_pets = guard.maps.iter()
                .find(|m| m.file == snap.map)
                .map(|m| m.no_pets)
                .unwrap_or(false);
            if no_pets {
                direct.push((session_id, ServerMessage::Chat {
                    message: "无法在此地图召唤宠物。".into(), chat_type: 1,
                }));
            } else {
                let mut loc = (req.x, req.y);
                if let Some(t) = target {
                    if is_attack_target(guard, session_id, t) {
                        if let Some((map, tx, ty)) = target_position(guard, t) {
                            if map == snap.map {
                                loc = (tx, ty);
                            }
                        }
                    }
                }
                if can_fly(guard, snap.x, snap.y, loc.0, loc.1) {
                    let name = match req.spell {
                        spell::SUMMON_VAMPIRE => VAMPIRE_NAME,
                        spell::SUMMON_TOAD => TOAD_NAME,
                        _ => SNAKE_TOTEM_NAME,
                    };
                    if let Some(info_m) = guard.entities.monsters.values()
                        .find(|m| m.name == name)
                        .cloned()
                    {
                        let pet = build_pet(&info_m, session_id, level, snap.direction);
                        let alive_until = now + match req.spell {
                            spell::SUMMON_VAMPIRE => level as u64 * 1500 + 15000,
                            spell::SUMMON_TOAD => level as u64 * 2000 + 25000,
                            _ => level as u64 * 1500 + 20000,
                        };
                        let delay = max_distance(snap.x, snap.y, loc.0, loc.1) as u64 * 50 + 500;
                        push_pending(
                            guard, &snap, req.spell, level,
                            PendingMagicKind::ArcherSummon {
                                pet: Box::new(pet), front_x: loc.0, front_y: loc.1,
                                alive_until_ms: alive_until, stonetrap_until_ms: 0,
                                target,
                            },
                            now + delay + 500,
                        );
                    }
                }
            }
        }
        spell::STONETRAP => {
            cast = false;
            let no_pets = guard.maps.iter()
                .find(|m| m.file == snap.map)
                .map(|m| m.no_pets)
                .unwrap_or(false);
            if no_pets {
                direct.push((session_id, ServerMessage::Chat {
                    message: "无法在此地图召唤宠物。".into(), chat_type: 1,
                }));
            } else {
                let (lx, ly) = locked_location(guard, &snap, target, &req);
                if cell_valid(guard, lx, ly) && can_fly(guard, snap.x, snap.y, lx, ly) {
                    let stone_alive = guard.world.monsters.values().any(|m| {
                        m.is_pet && m.owner_session == Some(session_id)
                            && m.hp > 0 && m.name == STONE_NAME
                    });
                    if stone_alive {
                        direct.push((session_id, ServerMessage::Chat {
                            message: format!("只能存在一个存活的{STONE_NAME}"), chat_type: 1,
                        }));
                    } else if let Some(info_m) = guard.entities.monsters.values()
                        .find(|m| m.name == STONE_NAME)
                        .cloned()
                    {
                        let mut pet = build_pet(&info_m, session_id, 0, snap.direction);
                        pet.max_pet_level = 1 + level * 2;
                        let duration = (level as u64 * 5 + 10) * 1000;
                        let delay = max_distance(snap.x, snap.y, lx, ly) as u64 * 50 + 500;
                        push_pending(
                            guard, &snap, req.spell, level,
                            PendingMagicKind::ArcherSummon {
                                pet: Box::new(pet), front_x: lx, front_y: ly,
                                alive_until_ms: 0, stonetrap_until_ms: now + duration,
                                target: None,
                            },
                            now + delay + 500,
                        );
                        cast = true;
                    }
                }
            }
        }
        spell::ONE_WITH_NATURE => {
            let base = get_attack_power(guard, stats.min_mc, stats.max_mc, stats.luck);
            let damage = magic_damage(guard, &info, level, base);
            push_pending(
                guard, &snap, req.spell, level,
                PendingMagicKind::OneWithNature { x: snap.x, y: snap.y, damage },
                now + 500,
            );
        }
        spell::BACK_STEP => {
            let dir = snap.direction;
            if let Some(c) = character_mut(guard, &snap.account, snap.char_index) {
                c.action_time_ms = now;
            }
            if player_blocked_move(guard, session_id) {
                return;
            }
            let jump_dir = (dir + 4) % 8;
            let jump_distance = if level == 0 { 1 } else { level as i32 };
            let mut travel = 0i32;
            let mut location = (snap.x, snap.y);
            for _ in 0..jump_distance {
                let next = point_move(location.0, location.1, jump_dir);
                if !cell_valid(guard, next.0, next.1) {
                    break;
                }
                if cell_has_blocking(guard, next.0, next.1) {
                    break;
                }
                location = next;
                travel += 1;
            }
            if travel > 0 {
                if let Some(c) = character_mut(guard, &snap.account, snap.char_index) {
                    c.x = location.0;
                    c.y = location.1;
                }
                direct.push((session_id, ServerMessage::UserBackStep {
                    x: location.0, y: location.1, direction: dir,
                }));
                broadcast.push(ServerMessage::ObjectBackStep {
                    object_id: snap.object_id, x: location.0, y: location.1,
                    direction: dir, distance: travel,
                });
                grant_level(guard, &snap.account, snap.char_index, snap.object_id, session_id, req.spell, direct);
            } else {
                broadcast.push(ServerMessage::ObjectBackStep {
                    object_id: snap.object_id, x: snap.x, y: snap.y,
                    direction: dir, distance: 0,
                });
                direct.push((session_id, ServerMessage::Chat {
                    message: "没有足够的跳跃力".into(), chat_type: 1,
                }));
            }
            if let Some(c) = character_mut(guard, &snap.account, snap.char_index) {
                if let Some(m) = c.magics.iter_mut().find(|m| m.spell == req.spell) {
                    m.cast_time_ms = now as i64;
                }
            }
            direct.push((session_id, ServerMessage::MagicCast { spell: req.spell }));
            return;
        }
        spell::REPULSION | spell::ENERGY_REPULSOR | spell::POISONING | spell::SUMMON_SKELETON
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
        target_id,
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
        target_id,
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
    FrostCrunch,
    ThunderBolt,
    FlameDisruptor,
    SoulFireBall,
    Vampirism,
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
    if matches!(kind, DamageKind::Fireball | DamageKind::FrostCrunch | DamageKind::SoulFireBall)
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
        DamageKind::Fireball | DamageKind::FrostCrunch | DamageKind::SoulFireBall => {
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
            DamageKind::FrostCrunch => spell::FROST_CRUNCH,
            DamageKind::ThunderBolt => spell::THUNDERBOLT,
            DamageKind::FlameDisruptor => spell::FLAME_DISRUPTOR,
            DamageKind::SoulFireBall => spell::SOUL_FIREBALL,
            DamageKind::Vampirism => spell::VAMPIRISM,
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
    // C# `Stats[Stat.SkillGainMultiplier]`：基础 1 + 佩戴 `特殊_技能` 物品置 3 +
    // `BuffType.Skill`（行会技能 Buff）累加（`state::derived_stats` 聚合）。
    let multiplier = guard.accounts.get(account)
        .and_then(|a| a.characters.iter().find(|c| c.index == index))
        .map(|c| guard.derived_stats(c).skill_gain_multiplier)
        .unwrap_or(1)
        .clamp(1, 255) as u8;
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
    // 角色满级（ushort.MaxValue）时 exp = 255。
    // 师徒加成要求 `Info.IsMentor && HasBuff(BuffType.Mentee)`（`HumanObject.cs:7001`），而导师身上
    // 只加 `BuffType.Mentor`（`HumanObject.cs:522`）——原版该分支恒假（dead code），此处保持一致不实现。
    let mut exp: u16 = roll;
    if char_level == u16::MAX {
        exp = 255;
    }
    // C# `exp *= (byte)Math.Min(byte.MaxValue, SkillGainMultiplier)`：byte 溢出回绕。
    exp = (exp as u8).wrapping_mul(multiplier) as u16;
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

pub(crate) fn grant_level(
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
                // C# `HumanObject.cs:6022-6048`：寒冰掌命中 (`Attacked > 0`) 后才判定
                // SLOW/FROZEN（等级与概率同冰刺术），随后 `LevelMagic`。
                if pending.spell == spell::FROST_CRUNCH {
                    apply_frost_control(guard, pending, *target, broadcast);
                }
                // C# `HumanObject.cs:6056-6067`：吸血术命中后累加 `VampAmount`
                // (`value * (magic.Level + 1) * 0.25F`)，首次累加时把 `VampTime` 设为 1 秒后。
                if pending.spell == spell::VAMPIRISM {
                    apply_vampirism(guard, pending, applied);
                }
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
            // ThunderStorm/FlameField/StormEscape 命中任意可攻击目标即 `train = true`
            // （StormEscape 还需在 +750ms 传送成功后再单独训练一次）。
            let mut train = false;
            let train_on_any_target = *thunder_storm
                || matches!(pending.spell, spell::FLAME_FIELD | spell::STORM_ESCAPE);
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
                        if train_on_any_target || dealt > 0 {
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
        PendingMagicKind::FireWall { .. }
        | PendingMagicKind::MagicShield { .. }
        | PendingMagicKind::MagicBooster { .. }
        | PendingMagicKind::Teleport
        | PendingMagicKind::StormEscape { .. }
        | PendingMagicKind::IceThrust { .. }
        | PendingMagicKind::Blizzard { .. }
        | PendingMagicKind::MeteorStrike { .. }
        | PendingMagicKind::TurnUndead { .. }
        | PendingMagicKind::ElectricShock { .. }
        | PendingMagicKind::MirroringKill { .. }
        | PendingMagicKind::MirroringSpawn { .. } => {
            complete_wizard_magic(guard, pending, direct, broadcast, logs);
        }
        PendingMagicKind::Entrapment { .. }
        | PendingMagicKind::LionRoar { .. }
        | PendingMagicKind::SlashingBurst { .. }
        | PendingMagicKind::WarriorBuff { .. }
        | PendingMagicKind::Haste { .. }
        | PendingMagicKind::HeavenlySword { .. }
        | PendingMagicKind::MoonMist { .. }
        | PendingMagicKind::Trap { .. }
        | PendingMagicKind::CatTongue { .. }
        | PendingMagicKind::CrescentSlash { .. }
        | PendingMagicKind::ArrowShot { .. }
        | PendingMagicKind::ElementalShot { .. }
        | PendingMagicKind::DelayedExplosion { .. }
        | PendingMagicKind::ElementalBarrier { .. }
        | PendingMagicKind::BindingShot { .. }
        | PendingMagicKind::OneWithNature { .. }
        | PendingMagicKind::ArcherSummon { .. }
        | PendingMagicKind::ExplosiveTrap { .. }
        | PendingMagicKind::Portal { .. }
        | PendingMagicKind::CounterAttack { .. }
        | PendingMagicKind::WeaponDamage { .. }
        | PendingMagicKind::RangedMiss { .. }
        | PendingMagicKind::WeaponFinalHit { .. }
        | PendingMagicKind::Mine { .. } => {
            complete_warrior_magic(guard, pending, direct, broadcast, logs);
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

/// 法师技能延时结算（`HumanObject.CompleteMagic` / `Map.CompleteMagic` 对应分支）。
fn complete_wizard_magic(
    guard: &mut RuntimeState,
    pending: &PendingMagic,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
    logs: &mut Vec<String>,
) {
    match &pending.kind {
        PendingMagicKind::FireWall { x, y, damage, cast_id } => {
            // C# `Map.cs:1167-1245`：`LevelMagic` 在 ValidPoint 之前无条件执行；
            // 落点与上/右/下/左四格逐格生成（同格已有火墙则跳过），每格
            // `ExpireTime = now + (10 + value/2)*1000`、`TickSpeed = 2000`。
            let (x, y, damage, cast_id) = (*x, *y, *damage, *cast_id);
            grant_level_for_pending(guard, pending, direct);
            let Some(caster) = snapshot_caster(guard, pending.caster_session) else { return };
            let duration = ((10 + damage / 2).max(0) as u64) * 1000;
            let mut cells = vec![(x, y)];
            for i in 0..4u8 {
                cells.push(point_move(x, y, (i * 2) % 8));
            }
            for (cx, cy) in cells {
                if !cell_valid(guard, cx, cy) {
                    continue;
                }
                let exists = guard.spell_objects.iter().any(|s| {
                    s.map == pending.map && s.x == cx && s.y == cy
                        && s.spell == spell::FIRE_WALL
                });
                if exists {
                    continue;
                }
                spawn_spell_object(
                    guard, &caster, spell::FIRE_WALL, cx, cy, cx, cy, 0, false,
                    damage, 2000, 0, duration, true, 0, cast_id, broadcast,
                );
            }
            logs.push(format!(
                "[技能] 火墙在 ({x},{y}) 生成，伤害 {damage}，持续 {duration}ms"
            ));
        }
        PendingMagicKind::MagicShield { value } => {
            // C# `HumanObject.cs:6252-6259`：已有 MagicShield 直接返回（不训练、不重加）；
            // 否则 `LevelMagic` 并加 Buff：时长 `Settings.Second * value`，
            // 属性 `DamageReductionPercent = (Level + 2) * 10`（下标为 0 的等级）。
            let value = *value;
            let has = get_character(guard, pending.caster_session)
                .map(|c| c.buffs.iter().any(|b| b.buff_type == buff_type::MAGIC_SHIELD))
                .unwrap_or(false);
            if has {
                return;
            }
            let level = pending.level as i32;
            let stats = vec![(stat::DAMAGE_REDUCTION_PERCENT, (level + 2) * 10)];
            let caster_name = caster_display_name(guard, pending);
            add_buff_player(
                guard, &pending.caster_account, pending.caster_index, &caster_name,
                pending.caster_object_id, buff_type::MAGIC_SHIELD,
                (value as i64) * 1000, stats, Vec::new(), direct, broadcast,
            );
            grant_level_for_pending(guard, pending, direct);
        }
        PendingMagicKind::MagicBooster { bonus } => {
            // C# `HumanObject.cs:6282-6294`：`MinMC = MaxMC = data[1]`、
            // `ManaPenaltyPercent = 6 + magic.Level`，持续 60 秒、`visible=true`。
            let level = pending.level as i32;
            let stats = vec![
                (stat::MIN_MC, *bonus),
                (stat::MAX_MC, *bonus),
                (stat::MANA_PENALTY_PERCENT, 6 + level),
            ];
            let caster_name = caster_display_name(guard, pending);
            add_buff_player(
                guard, &pending.caster_account, pending.caster_index, &caster_name,
                pending.caster_object_id, buff_type::MAGIC_BOOSTER,
                60_000, stats, Vec::new(), direct, broadcast,
            );
            grant_level_for_pending(guard, pending, direct);
        }
        PendingMagicKind::TurnUndead { target } => {
            // C# `HumanObject.CompleteMagic`（`HumanObject.cs:6265-6276`）：
            // 目标须仍为同图存活的可攻击目标；设置 `LastHitter/EXPOwner` 后 `monster.Die()`，
            // 最后 `LevelMagic(magic)`。普通怪按 `Die()` 掉落并给 `EXPOwner` 经验；宠物无掉落/经验。
            if pending.map != guard.current_map {
                return;
            }
            let Some((mx, my, mdir, name, exp, monster_level, rarity, is_pet)) =
                guard.world.monsters.get(target).map(|m| (
                    m.x, m.y, m.direction, m.name.clone(), m.exp, m.level, m.rarity, m.is_pet,
                ))
            else { return };
            if !is_attack_target(guard, pending.caster_session, MagicTargetRef::Monster(*target)) {
                return;
            }
            world::remove_monster(guard, *target);
            broadcast.push(ServerMessage::ObjectDied {
                object_id: *target, x: mx, y: my, direction: mdir, kind: 0,
            });
            broadcast.push(ServerMessage::ObjectRemove { object_id: *target });
            if !is_pet {
                let luck = get_character(guard, pending.caster_session)
                    .map(|c| guard.derived_stats(c).luck)
                    .unwrap_or(0);
                crate::items::roll_drops(
                    guard, &name, mx, my, luck, monster_level, rarity,
                    Some(pending.caster_session), broadcast,
                );
                crate::items::grant_monster_exp(
                    guard, pending.caster_session, exp, Some(monster_level),
                    direct, broadcast);
                logs.push(format!("[技能] 圣言术击杀了 {name}"));
            }
            grant_level(
                guard, &pending.caster_account, pending.caster_index,
                pending.caster_object_id, pending.caster_session, pending.spell, direct,
            );
        }
        PendingMagicKind::ElectricShock { target } => {
            // C# `CompleteMagic` ElectricShock（`HumanObject.cs:6087-6091`）：目标须仍存活且
            // `IsAttackTarget` 成立，随后执行 `ElectricShock(monster, magic)`。
            let target = *target;
            if pending.map != guard.current_map {
                return;
            }
            let alive = guard.world.monsters.get(&target).map(|m| m.hp > 0).unwrap_or(false);
            if !alive {
                return;
            }
            if !is_attack_target(guard, pending.caster_session, MagicTargetRef::Monster(target)) {
                return;
            }
            complete_electric_shock(guard, pending, target, direct, broadcast, logs);
        }
        PendingMagicKind::MirroringKill { pet_id } => {
            // C# `Map.CompleteMagic` Mirroring `finish == true`（`Map.cs:1675-1687`）：`monster.Die(); return;`
            let pet_id = *pet_id;
            if pending.map != guard.current_map {
                return;
            }
            let Some((x, y, dir)) = guard.world.monsters.get(&pet_id)
                .filter(|m| m.hp > 0)
                .map(|m| (m.x, m.y, m.direction))
            else { return };
            world::remove_monster(guard, pet_id);
            broadcast.push(ServerMessage::ObjectDied {
                object_id: pet_id, x, y, direction: dir, kind: 0,
            });
            broadcast.push(ServerMessage::ObjectRemove { object_id: pet_id });
            logs.push("[技能] 分身术解散已有分身".to_string());
        }
        PendingMagicKind::MirroringSpawn { pet, front_x, front_y } => {
            // C# `Map.CompleteMagic` Mirroring `finish == false`（`Map.cs:1675-1687`）：
            // `ValidPoint(front)` 时 `monster.Spawn(this, front)`，
            // 否则 `monster.Spawn(player.CurrentMap, player.CurrentLocation)`。
            let (fx, fy) = (*front_x, *front_y);
            if pending.map != guard.current_map {
                return;
            }
            let (sx, sy) = if cell_valid(guard, fx, fy) {
                (fx, fy)
            } else {
                match get_character(guard, pending.caster_session) {
                    Some(c) => (c.x, c.y),
                    None => return,
                }
            };
            let mut pet = (**pet).clone();
            // `Spawn` 内 `RefreshAll()` + `SetHP(Stats[HP])`：满血、属性按 0 级宠物（无加成）已由 build_pet 给出。
            pet.hp = pet.max_hp;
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
            guard.world.occupancy_add(sx, sy);
            broadcast.push(packet);
            logs.push(format!("[技能] 分身术在 ({sx},{sy}) 生成分身"));
        }
        PendingMagicKind::StormEscape { x, y } => {
            // C# `HumanObject.cs:6134-6146`：当前地图 `NoTeleport` → 本地化提示并 return；
            // `!CurrentMap.ValidPoint(location) || Random.Next(4) >= magic.Level+1` 则失败返回；
            // 通过后 `Teleport(CurrentMap, location, false)`，广播 StormEscape 特效，
            // 加 30 秒 TemporalFlux（传送蓝耗 +30%）并 `LevelMagic`。
            let current_map = pending.map.clone();
            let no_teleport = guard.maps.iter()
                .find(|m| m.file == current_map)
                .map(|m| m.no_teleport)
                .unwrap_or(false);
            if no_teleport {
                direct.push((pending.caster_session, ServerMessage::Chat {
                    message: guard.text("YouCannotTeleportOnMap"),
                    chat_type: 1,
                }));
                return;
            }
            if !cell_valid(guard, *x, *y) {
                return;
            }
            if next_int(guard, 4) >= pending.level as i32 + 1 {
                return;
            }
            guard.pending_teleports.push(PendingTeleport {
                session_id: pending.caster_session,
                account: pending.caster_account.clone(),
                char_index: pending.caster_index,
                object_id: pending.caster_object_id,
                spell: pending.spell,
                map: current_map,
                x: *x,
                y: *y,
            });
            logs.push(format!(
                "[技能] 风暴逃脱选点 ({x},{y})，等待世界 tick 结束换点",
            ));
        }
        PendingMagicKind::Teleport => {
            // C# `HumanObject.cs:6150-6163`：当前地图 `NoTeleport` 时提示并返回；
            // 否则 `PlayerObject.MagicTeleport` 在 `BindMapIndex` 的绑定坐标周围
            // `Width/(Level+1)`、`Height/(Level+1)` 范围随机 200 次，选到 `ValidPoint` 即传送。
            // 换图延后到 world tick 结束（见 `PendingTeleport`），成功后由
            // `world::process_pending_teleports` 加 `TemporalFlux` 30 秒 Buff 并 `LevelMagic`。
            let current_map = pending.map.clone();
            let no_teleport = guard.maps.iter()
                .find(|m| m.file == current_map)
                .map(|m| m.no_teleport)
                .unwrap_or(false);
            if no_teleport {
                direct.push((pending.caster_session, ServerMessage::Chat {
                    message: guard.text("YouCannotTeleportOnMap"),
                    chat_type: 1,
                }));
                return;
            }
            let (bind_map, bind_x, bind_y) = match get_character(guard, pending.caster_session) {
                Some(c) => (c.bind_map.clone(), c.bind_x, c.bind_y),
                None => return,
            };
            let bind_entry = guard.maps.iter().find(|m| {
                m.file == bind_map || m.index.to_string() == bind_map || m.title == bind_map
            }).cloned();
            let Some(bind_entry) = bind_entry else { return };
            let Some(grid) = guard.grid_for_map(&bind_entry.file) else { return };
            let divisor = pending.level as i32 + 1;
            let map_size_x = grid.width as i32 / divisor;
            let map_size_y = grid.height as i32 / divisor;
            let mut destination = None;
            for _ in 0..200 {
                // .NET `Random.Next(-n, n)`：n<=0 时返回 0，否则 [ -n, n )。
                let jitter = |guard: &mut RuntimeState, n: i32| -> i32 {
                    if n <= 0 { 0 } else { (guard.rand() % (n as u32 * 2)) as i32 - n }
                };
                let x = bind_x + jitter(guard, map_size_x);
                let y = bind_y + jitter(guard, map_size_y);
                if grid.is_walkable(x, y) {
                    destination = Some((x, y));
                    break;
                }
            }
            let Some((x, y)) = destination else { return };
            guard.pending_teleports.push(PendingTeleport {
                session_id: pending.caster_session,
                account: pending.caster_account.clone(),
                char_index: pending.caster_index,
                object_id: pending.caster_object_id,
                spell: pending.spell,
                map: bind_entry.file.clone(),
                x,
                y,
            });
            logs.push(format!(
                "[技能] 瞬息移动选点 {} ({x},{y})，等待世界 tick 结束换图",
                bind_entry.title,
            ));
        }
        PendingMagicKind::IceThrust { x, y, direction, near, far } => {
            // C# `Map.cs:1561-1636`：以 `location`（施法前一格）为基准，
            // `loc[0/1/2] = PointMove(location, PreviousDir/Dir/NextDir, 1)`，
            // 每列再沿 Dir 推 3 格；第 1/2 排近伤害、第 3 排远伤害。
            // 命中的目标按等级与技能等级判定 SLOW（玩家 4 回合、怪物 5+Next(5)）
            // 与 FROZEN（玩家 2 回合、怪物 5+Next(Freezing)），tick=1000ms。
            let (x, y, direction, near, far) =
                (*x, *y, *direction % 8, *near, *far);
            let prev = (direction + 7) % 8;
            let next = (direction + 1) % 8;
            let starts = [
                point_move(x, y, prev),
                point_move(x, y, direction),
                point_move(x, y, next),
            ];
            let mut train = false;
            for start in starts {
                // C# `Functions.PointMove(startPoint, direction, j)`：j=0 为 startPoint 本身，
                // j=1 前进一步，j=2 前进两步（不是从 startPoint 先走一步再累加）。
                let (s1x, s1y) = point_move(start.0, start.1, direction);
                let (s2x, s2y) = point_move(s1x, s1y, direction);
                let row = [(start.0, start.1), (s1x, s1y), (s2x, s2y)];
                for j in 0..3i32 {
                    let (hx, hy) = row[j as usize];
                    if !cell_valid(guard, hx, hy) {
                        continue;
                    }
                    let value = if j <= 1 { near } else { far };
                    for target in cell_targets(guard, hx, hy) {
                        if !is_attack_target(guard, pending.caster_session, target) {
                            continue;
                        }
                        let dealt = apply_magic_damage_target(
                            guard, pending, target, hx, hy, value, direct, broadcast, logs,
                        );
                        if dealt <= 0 {
                            continue;
                        }
                        train = true;
                        apply_frost_control(guard, pending, target, broadcast);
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
        PendingMagicKind::Blizzard { x, y, damage }
        | PendingMagicKind::MeteorStrike { x, y, damage } => {
            // C# `Map.cs:1696-1812`：`train = true; show = true;`，以落点为中心 5×5 逐格生成；
            // 同格已有同类法术对象则跳过；仅第一个对象 `Show=true`（对应 GetInfo 的 S.ObjectSpell）；
            // 每格 `ExpireTime=now+3000`、`TickSpeed=440`、`CastLocation=落点`、`StartTime=now+800`。
            let (x, y, damage) = (*x, *y, *damage);
            let spell_id = if matches!(&pending.kind, PendingMagicKind::Blizzard { .. }) {
                spell::BLIZZARD
            } else {
                spell::METEOR_STRIKE
            };
            let Some(caster) = snapshot_caster(guard, pending.caster_session) else { return };
            let now = guard.time_ms;
            let mut show = true;
            for dy in -2..=2i32 {
                for dx in -2..=2i32 {
                    let (cx, cy) = (x + dx, y + dy);
                    if !cell_valid(guard, cx, cy) {
                        continue;
                    }
                    let exists = guard.spell_objects.iter().any(|s| {
                        s.map == pending.map && s.x == cx && s.y == cy && s.spell == spell_id
                    });
                    if exists {
                        continue;
                    }
                    let object_id = spawn_spell_object(
                        guard, &caster, spell_id, cx, cy, x, y, 0, false,
                        damage, 440, 0, 3000, show, 0, 0, broadcast,
                    );
                    if let Some(so) = guard.spell_objects.iter_mut()
                        .find(|s| s.object_id == object_id)
                    {
                        so.start_time_ms = now + 800;
                    }
                    show = false;
                }
            }
            grant_level_for_pending(guard, pending, direct);
        }
        _ => {}
    }
}

/// C# `HumanObject.ElectricShock(MonsterObject target, UserMagic magic)`（`HumanObject.cs:4060-4154`）：
/// 诱惑之光(33)。先以 `Random.Next(4 - magic.Level) == 0` 作为本次生效门槛（未通过时仍有一半概率
/// `LevelMagic`），通过后立刻 `LevelMagic`，再依次判定：目标是自己宠物 / 50% 麻痹 →
/// `target.Level <= Level + 2` 且 `Info.CanTame` → Boss 驯服上限 → 二次概率（失败可能狂暴）→
/// 宠物数量上限（`magic.Level + Globals.MaxPets - 3`）→ `Random.Next(rate)` 决定是否驯服成功。
/// 成功后目标转为施法者宠物（`Master = this`、`MaxPetLevel = 1 + Level * 2`）。
fn complete_electric_shock(
    guard: &mut RuntimeState,
    pending: &PendingMagic,
    target: u32,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
    logs: &mut Vec<String>,
) {
    let level = pending.level as i32;
    // `if (CurrentMap.Info.NoPets) { ReceiveChat("无法在此地图召唤宠物。"); return; }`
    let no_pets = guard.maps.iter()
        .find(|m| m.file == pending.map)
        .map(|m| m.no_pets)
        .unwrap_or(false);
    if no_pets {
        direct.push((pending.caster_session, ServerMessage::Chat {
            message: "无法在此地图召唤宠物。".to_string(), chat_type: 1,
        }));
        return;
    }
    let Some(caster_level) = get_character(guard, pending.caster_session).map(|c| c.level as i32)
    else { return };
    // `if (Envir.Random.Next(4 - magic.Level) > 0) { if (Envir.Random.Next(2) == 0) LevelMagic(magic); return; }`
    if next_int(guard, 4 - level) > 0 {
        if next_int(guard, 2) == 0 {
            grant_level_for_pending(guard, pending, direct);
        }
        return;
    }
    grant_level_for_pending(guard, pending, direct);
    let now = guard.time_ms;
    let shock_ms = now + ((level * 5 + 10) as u64) * 1000;
    let (t_level, t_max_hp, t_owner, t_spawn_slot, t_info_id, t_name) = {
        let Some(m) = guard.world.monsters.get(&target) else { return };
        (m.level, m.max_hp, m.owner_session, m.spawn_slot, m.info_id, m.name.clone())
    };
    // `if (target.Master == this) { ShockTime = ...; Target = null; return; }`
    if t_owner == Some(pending.caster_session) {
        if let Some(m) = guard.world.monsters.get_mut(&target) {
            m.shock_time_ms = shock_ms;
        }
        return;
    }
    // `if (Envir.Random.Next(2) > 0) { ShockTime = ...; Target = null; return; }`
    if next_int(guard, 2) > 0 {
        if let Some(m) = guard.world.monsters.get_mut(&target) {
            m.shock_time_ms = shock_ms;
        }
        return;
    }
    let info = guard.entities.monsters.get(&t_info_id).cloned();
    let can_tame = info.as_ref().map(|i| i.can_tame).unwrap_or(true);
    // `if (target.Level > Level + 2 || !target.Info.CanTame) return;`
    if t_level as i32 > caster_level + 2 || !can_tame {
        return;
    }
    // `if (target.Info.IsBoss) { int limit = Settings.MaxBossTames; ... }`
    if info.as_ref().map(|i| i.is_boss).unwrap_or(false) {
        if MAX_BOSS_TAMES == 0 {
            return;
        }
        let boss_pets = guard.world.monsters.values()
            .filter(|m| {
                m.is_pet && m.hp > 0 && m.owner_session == Some(pending.caster_session)
                    && guard.entities.monsters.get(&m.info_id)
                        .map(|i| i.is_boss).unwrap_or(false)
            })
            .count();
        if boss_pets >= MAX_BOSS_TAMES {
            return;
        }
    }
    // `if (Envir.Random.Next(Level + 20 + magic.Level * 5) <= target.Level + 10)`
    if next_int(guard, caster_level + 20 + level * 5) <= t_level as i32 + 10 {
        // `if (Envir.Random.Next(5) > 0 && target.Master == null)` → 设 `RageTime`（狂暴）。
        // Rust 怪物 AI 无跨 tick 目标/狂暴状态，随机数仍按原版顺序消耗。
        let _rage = next_int(guard, 5) > 0 && t_owner.is_none();
        return;
    }
    // `if (Pets.Count(t => !t.Dead && t.Race != ObjectType.Creature) >= magic.Level + (Globals.MaxPets - 3)) return;`
    let pet_cap = level + (MAX_PETS - 3);
    let pet_count = guard.world.monsters.values()
        .filter(|m| m.is_pet && m.hp > 0 && m.owner_session == Some(pending.caster_session))
        .count() as i32;
    if pet_count >= pet_cap {
        return;
    }
    // `int rate = (int)(target.Stats[Stat.HP] / 100); if (rate <= 2) rate = 2; else rate *= 2;`
    let mut rate = t_max_hp / 100;
    if rate <= 2 {
        rate = 2;
    } else {
        rate *= 2;
    }
    if next_int(guard, rate) != 0 {
        return;
    }
    // 驯服成功：旧主人的目标 `SetHP(Stats[Stat.HP] / 10)`；野生怪解除刷怪点并扣减 `Respawn.Count`。
    if t_owner.is_some() {
        let new_hp = (t_max_hp / 10).max(1);
        if let Some(m) = guard.world.monsters.get_mut(&target) {
            m.hp = new_hp;
        }
    } else if let Some(slot) = t_spawn_slot {
        if let Some(point) = guard.world.respawns.get_mut(slot) {
            point.alive = (point.alive - 1).max(0);
        }
    }
    let percent = {
        let Some(m) = guard.world.monsters.get_mut(&target) else { return };
        m.is_pet = true;
        m.owner_session = Some(pending.caster_session);
        m.spawn_slot = None;
        m.pet_level = 0;
        m.max_pet_level = 1 + pending.level * 2;
        m.shock_time_ms = 0;
        m.operate_time_ms = 0;
        (m.hp * 100 / m.max_hp.max(1)).clamp(0, 100) as u8
    };
    // `target.BroadcastHealthChange()`；`S.ObjectName`（宠物名带主人后缀）Rust 协议未实现，略。
    broadcast.push(ServerMessage::ObjectHealth {
        object_id: target, percent, expire: 5,
    });
    logs.push(format!("[技能] 诱惑之光驯服了 {t_name}"));
}

/// C# `HumanObject.FireWall` + `TryReplaceOldestFireWallCast`（`HumanObject.cs:4200-4259`）：
/// 当地图 `FIREWALLLIMIT && FireWallCount > 0` 且自己在该图的活动火墙批次数（空集按 1 计）
/// `>= FireWallCount` 时回收 `CastInstanceId` 最小的那一批（0 视为最小，同 `int.MinValue`）。
/// 返回 `true` 表示无法回收（C# 直接 return，调用方提示“无法回收现有火墙，请稍候。”）。
fn fire_wall_limit_abort(
    guard: &mut RuntimeState,
    snap: &CasterSnapshot,
    broadcast: &mut Vec<ServerMessage>,
) -> bool {
    let Some(entry) = guard.maps.iter().find(|m| m.file == snap.map) else { return false };
    if !entry.fire_wall_limit || entry.fire_wall_count <= 0 {
        return false;
    }
    let active: Vec<(u32, u32)> = guard.spell_objects.iter()
        .filter(|so| so.map == snap.map && so.spell == spell::FIRE_WALL
            && so.caster_session == snap.session_id)
        .map(|so| (so.cast_instance_id, so.object_id))
        .collect();
    // `.Select(CastInstanceId).DefaultIfEmpty(0).Distinct().Count()`
    let active_casts = if active.is_empty() {
        1
    } else {
        let mut ids: Vec<u32> = active.iter().map(|(id, _)| *id).collect();
        ids.sort_unstable();
        ids.dedup();
        ids.len()
    };
    if active_casts < entry.fire_wall_count as usize {
        return false;
    }
    // `.GroupBy(CastInstanceId).OrderBy(g => g.Key == 0 ? int.MinValue : g.Key).First()`
    let Some(oldest) = active.iter().map(|(id, _)| *id)
        .min_by_key(|id| if *id == 0 { i64::MIN } else { *id as i64 })
    else {
        return true;
    };
    let removed: Vec<u32> = active.iter()
        .filter(|(id, _)| *id == oldest).map(|(_, oid)| *oid).collect();
    guard.spell_objects.retain(|so| !removed.contains(&so.object_id));
    for object_id in removed {
        broadcast.push(ServerMessage::ObjectRemove { object_id });
    }
    false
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
            guard.world.occupancy_add(sx, sy);
            broadcast.push(packet);
            logs.push(format!("[技能] 召唤兽在 ({sx},{sy}) 出现"));
        }
        PendingMagicKind::RecallPet { pet_id, to } => {
            let pet_id = *pet_id;
            // C# 弓手召唤同名分支的 `PetRecall(target)`：直接传送到目标位置（无 NoPets 检查）。
            if let Some((tx, ty)) = *to {
                let Some(pet) = guard.world.monsters.get(&pet_id) else { return };
                let Some(owner_sid) = pet.owner_session else { return };
                let Some(owner) = get_character(guard, owner_sid) else { return };
                if owner.map != guard.current_map { return; }
                let (ox, oy) = (pet.x, pet.y);
                if let Some(pet) = guard.world.monsters.get_mut(&pet_id) {
                    pet.x = tx;
                    pet.y = ty;
                }
                guard.world.occupancy_move((ox, oy), (tx, ty));
                if let Some(pet) = guard.world.monsters.get(&pet_id) {
                    broadcast.push(world::monster_packet(pet));
                }
                return;
            }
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
            let (old_x, old_y) = (pet.x, pet.y);
            broadcast.push(ServerMessage::ObjectRemove { object_id: pet_id });
            if let Some(pet) = guard.world.monsters.get_mut(&pet_id) {
                pet.x = tx;
                pet.y = ty;
                pet.direction = odir;
            }
            guard.world.occupancy_move((old_x, old_y), (tx, ty));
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
                        damage, 1000, bonus as i32, 6000, show, 0, 0, broadcast,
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
                        0, 100, 0, value.max(0) as u64, false, center_target, 0, broadcast,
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
                        damage, 400, 0, 10_000 + 5_000 * level as u64, show, 0, 0, broadcast,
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
/// 战士 / 刺客 / 弓手技能的延时结算（`HumanObject.CompleteMagic` / `Map.CompleteMagic` 对应分支）。
fn complete_warrior_magic(
    guard: &mut RuntimeState,
    pending: &PendingMagic,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
    logs: &mut Vec<String>,
) {
    let now = guard.time_ms;
    match &pending.kind {
        PendingMagicKind::WarriorBuff { spell: buff_spell } => {
            let Some(character) = get_character(guard, pending.caster_session) else { return };
            let stats = guard.derived_stats(character);
            let level = pending.level as i32;
            match *buff_spell {
                spell::FURY => {
                    caster_buff(
                        guard, &pending.caster_account, pending.caster_index,
                        pending.caster_session, pending.caster_object_id,
                        buff_type::FURY, 60_000 + level as i64 * 10_000,
                        vec![(stat::ATTACK_SPEED, 4)], Vec::new(), direct, broadcast,
                    );
                    grant_level_for_pending(guard, pending, direct);
                }
                spell::IMMORTAL_SKIN => {
                    let max_dc = -round_half_even(stats.max_dc as f32 * (0.05 + 0.01 * level as f32));
                    let max_ac = round_half_even(stats.max_ac as f32 * (0.10 + 0.07 * level as f32));
                    caster_buff(
                        guard, &pending.caster_account, pending.caster_index,
                        pending.caster_session, pending.caster_object_id,
                        buff_type::IMMORTAL_SKIN, 60_000 + level as i64 * 1_000,
                        vec![(stat::MAX_DC, max_dc), (stat::MAX_AC, max_ac)], Vec::new(),
                        direct, broadcast,
                    );
                    grant_level_for_pending(guard, pending, direct);
                }
                _ => {}
            }
        }
        PendingMagicKind::Haste { spell: buff_spell } => {
            let level = pending.level as i32;
            match *buff_spell {
                spell::HASTE => {
                    caster_buff(
                        guard, &pending.caster_account, pending.caster_index,
                        pending.caster_session, pending.caster_object_id,
                        buff_type::HASTE, 25_000 + level as i64 * 15_000,
                        vec![(stat::ATTACK_SPEED, level * 2 + 2)], Vec::new(), direct, broadcast,
                    );
                    grant_level_for_pending(guard, pending, direct);
                }
                spell::LIGHT_BODY => {
                    let lv = level + 1;
                    caster_buff(
                        guard, &pending.caster_account, pending.caster_index,
                        pending.caster_session, pending.caster_object_id,
                        buff_type::LIGHT_BODY, lv as i64 * 30_000,
                        vec![(stat::AGILITY, lv * 2)], Vec::new(), direct, broadcast,
                    );
                    grant_level_for_pending(guard, pending, direct);
                }
                _ => {}
            }
        }
        PendingMagicKind::Entrapment { target } => {
            let mid = *target;
            let Some((cx, cy, cdir, clevel)) = get_character(guard, pending.caster_session)
                .map(|c| (c.x, c.y, c.direction, c.level as i32))
            else { return };
            if !monster_is_attack_target(guard, pending.caster_session, mid) {
                return;
            }
            let Some((mx, my, mlevel)) = guard.world.monsters.get(&mid)
                .filter(|m| m.hp > 0)
                .map(|m| (m.x, m.y, m.level as i32))
            else { return };
            if max_distance(cx, cy, mx, my) > 7 {
                return;
            }
            if mlevel >= clevel + 5 + next_int(guard, 8) {
                return;
            }
            let pulldir = ((cdir as i32 - 4).rem_euclid(8)) as u8;
            let dx = (cx - mx).abs();
            let dy = (cy - my).abs();
            let pulldist = if pulldir % 2 == 1 {
                dx.min(dy)
            } else if pulldir == 0 || pulldir == 4 {
                dy - 2
            } else {
                dx - 2
            };
            let levelgap = clevel - mlevel + 9;
            if next_int(guard, 30) >= (pending.level as i32 + 1) * 3 + levelgap {
                return;
            }
            let pulldist = pulldist.max(0);
            let duration = round_half_even((pending.level as f32 + 1.0) * 0.8) as i64;
            if duration > 0 {
                let poison = Poison {
                    owner_session: Some(pending.caster_session),
                    owner_object_id: pending.caster_object_id,
                    ptype: poison_type::PARALYSIS,
                    value: 0,
                    duration,
                    time: 0,
                    tick_time: 0,
                    tick_speed: 1000,
                };
                apply_poison_monster(
                    guard, mid, poison, Some(pending.caster_session), false, true, broadcast,
                );
            }
            broadcast.push(object_effect(mid, spell_effect::ENTRAPMENT));
            let moved = push_target(
                guard, MagicTargetRef::Monster(mid), pulldir, pulldist, direct, broadcast,
            );
            if moved > 0 {
                grant_level_for_pending(guard, pending, direct);
            }
        }
        PendingMagicKind::LionRoar { x, y, battle_cry } => {
            if *battle_cry {
                // C# `Map.cs:2313-2352`：只掷一次 `Random.Next(100)`，按技能等级阈值
                // （0:90 / 1:70 / 2:50 / 3:30）决定是否生效；`Info.CoolEye == 100` 的怪物免疫。
                let random_value = next_int(guard, 100);
                let threshold = match pending.level {
                    0 => 90,
                    1 => 70,
                    2 => 50,
                    3 => 30,
                    _ => 100,
                };
                let mut train = false;
                for dy in -2..=2 {
                    for dx in -2..=2 {
                        let (cx, cy) = (*x + dx, *y + dy);
                        if !cell_valid(guard, cx, cy) {
                            continue;
                        }
                        for target in cell_targets(guard, cx, cy) {
                            let MagicTargetRef::Monster(id) = target else { continue };
                            if random_value > threshold {
                                continue;
                            }
                            let info_id = guard.world.monsters.get(&id).map(|m| m.info_id);
                            let cool_eye = info_id
                                .and_then(|iid| guard.entities.monsters.get(&iid))
                                .map(|info| info.cool_eye)
                                .unwrap_or(0);
                            if cool_eye == 100 {
                                continue;
                            }
                            // C# `target.Target = player; target.OperateTime = 0;`：
                            // 强制锁定施法者（AI 侧按 `MonsterObject.Process:1325-1326` 校验，
                            // 换图/不可攻/超 DataRange 时清除），并唤醒怪物立即行动。
                            if let Some(m) = guard.world.monsters.get_mut(&id) {
                                m.forced_target_session = Some(pending.caster_session);
                            }
                            reset_operate_time(guard, target);
                            train = true;
                        }
                    }
                }
                if train {
                    grant_level_for_pending(guard, pending, direct);
                }
                return;
            }
            let caster_level = get_character(guard, pending.caster_session)
                .map(|c| c.level as i32)
                .unwrap_or(0);
            let mut train = false;
            for dy in -2..=2 {
                for dx in -2..=2 {
                    let (cx, cy) = (*x + dx, *y + dy);
                    if !cell_valid(guard, cx, cy) {
                        continue;
                    }
                    for target in cell_targets(guard, cx, cy) {
                        let MagicTargetRef::Monster(id) = target else { continue };
                        if !monster_is_attack_target(guard, pending.caster_session, id) {
                            continue;
                        }
                        let lvl = guard.world.monsters.get(&id)
                            .map(|m| m.level as i32)
                            .unwrap_or(0);
                        if caster_level + 3 < lvl {
                            continue;
                        }
                        let poison = Poison {
                            owner_session: Some(pending.caster_session),
                            owner_object_id: pending.caster_object_id,
                            ptype: poison_type::LR_PARALYSIS,
                            value: 0,
                            duration: pending.level as i64 + 2,
                            time: 0,
                            tick_time: 0,
                            tick_speed: 1000,
                        };
                        apply_poison_monster(
                            guard, id, poison, Some(pending.caster_session), false, true, broadcast,
                        );
                        reset_operate_time(guard, target);
                        train = true;
                    }
                }
            }
            if train {
                grant_level_for_pending(guard, pending, direct);
            }
        }
        PendingMagicKind::SlashingBurst { x, y, direction, damage } => {
            let mut train = false;
            let (mut lx, mut ly) = (*x, *y);
            for _ in 0..1 {
                let (nx, ny) = point_move(lx, ly, *direction);
                lx = nx;
                ly = ny;
                if !cell_valid(guard, lx, ly) {
                    continue;
                }
                for target in cell_targets(guard, lx, ly) {
                    if !matches!(target, MagicTargetRef::Monster(_) | MagicTargetRef::Player(_)) {
                        continue;
                    }
                    if !is_attack_target(guard, pending.caster_session, target) {
                        continue;
                    }
                    let dealt = hit_target(
                        guard, pending, target, *damage, DefenceKind::Ac, direct, broadcast, logs,
                    );
                    if dealt > 0 {
                        train = true;
                    }
                    break;
                }
            }
            if train {
                grant_level_for_pending(guard, pending, direct);
            }
        }
        PendingMagicKind::HeavenlySword { x, y, direction, damage } => {
            let mut train = false;
            let (mut lx, mut ly) = (*x, *y);
            for _ in 0..3 {
                let (nx, ny) = point_move(lx, ly, *direction);
                lx = nx;
                ly = ny;
                if !cell_valid(guard, lx, ly) {
                    continue;
                }
                for target in cell_targets(guard, lx, ly) {
                    if !matches!(target, MagicTargetRef::Monster(_) | MagicTargetRef::Player(_)) {
                        continue;
                    }
                    if !is_attack_target(guard, pending.caster_session, target) {
                        continue;
                    }
                    let dealt = hit_target(
                        guard, pending, target, *damage, DefenceKind::Mac, direct, broadcast, logs,
                    );
                    if dealt > 0 {
                        train = true;
                    }
                    break;
                }
            }
            if train {
                grant_level_for_pending(guard, pending, direct);
            }
        }
        PendingMagicKind::MoonMist { x, y, damage } => {
            let mut train = false;
            for dy in -2..=2 {
                for dx in -2..=2 {
                    let (cx, cy) = (*x + dx, *y + dy);
                    if !cell_valid(guard, cx, cy) {
                        continue;
                    }
                    for target in cell_targets(guard, cx, cy) {
                        if !is_attack_target(guard, pending.caster_session, target) {
                            continue;
                        }
                        let dealt = hit_target(
                            guard, pending, target, *damage, DefenceKind::Ac, direct, broadcast, logs,
                        );
                        if dealt <= 0 {
                            if target_is_undead(guard, target) {
                                let poison = Poison {
                                    owner_session: Some(pending.caster_session),
                                    owner_object_id: pending.caster_object_id,
                                    ptype: poison_type::STUN,
                                    value: 0,
                                    duration: pending.level as i64 + 2,
                                    time: 0,
                                    tick_time: 0,
                                    tick_speed: 1000,
                                };
                                apply_poison_target(
                                    guard, target, poison, Some(pending.caster_session),
                                    false, true, broadcast,
                                );
                                reset_operate_time(guard, target);
                            }
                            continue;
                        }
                        train = true;
                    }
                }
            }
            if train {
                grant_level_for_pending(guard, pending, direct);
            }
        }
        PendingMagicKind::Trap { target, value } => {
            let mid = *target;
            let Some(heal_level) = get_character(guard, pending.caster_session).map(|c| c.level as i32) else {
                return;
            };
            let Some((mx, my, mlevel)) = guard.world.monsters.get(&mid)
                .filter(|m| m.hp > 0)
                .map(|m| (m.x, m.y, m.level as i32))
            else { return };
            if !monster_is_attack_target(guard, pending.caster_session, mid) {
                return;
            }
            if mlevel >= heal_level + 2 {
                return;
            }
            if !cell_valid(guard, mx, my) {
                return;
            }
            if let Some(m) = guard.world.monsters.get_mut(&mid) {
                m.shock_time_ms = now + *value as u64;
            }
            if let Some(snap) = snapshot_caster(guard, pending.caster_session) {
                spawn_spell_object(
                    guard, &snap, spell::TRAP, mx, my, mx, my, snap.direction,
                    false, 0, 100, 0, *value as u64, true, mid, 0, broadcast,
                );
            }
            grant_level_for_pending(guard, pending, direct);
        }
        PendingMagicKind::CatTongue { target, x, y, damage } => {
            let target = *target;
            if !pending_target_valid(guard, pending, target) {
                return;
            }
            if let Some((map, tx, ty)) = target_position(guard, target) {
                if map != pending.map || !in_range(tx, ty, *x, *y, 2) {
                    return;
                }
            } else {
                return;
            }
            let dealt = hit_target(
                guard, pending, target, *damage, DefenceKind::Ac, direct, broadcast, logs,
            );
            if dealt <= 0 {
                return;
            }
            let mut rnd = next_int(guard, 10);
            let is_player = matches!(target, MagicTargetRef::Player(_));
            let duration = (pending.level as i64 + 1) * 3;
            if rnd >= 8 {
                if is_player && PVP_CAN_FREEZE {
                    let poison = Poison {
                        owner_session: Some(pending.caster_session),
                        owner_object_id: pending.caster_object_id,
                        ptype: poison_type::FROZEN,
                        value: 0,
                        duration,
                        time: 0,
                        tick_time: 0,
                        tick_speed: 1000,
                    };
                    apply_poison_target(
                        guard, target, poison, Some(pending.caster_session), false, true, broadcast,
                    );
                    reset_operate_time(guard, target);
                    grant_level_for_pending(guard, pending, direct);
                    return;
                }
                rnd -= 4;
            }
            if rnd <= 4 {
                let poison = Poison {
                    owner_session: Some(pending.caster_session),
                    owner_object_id: pending.caster_object_id,
                    ptype: poison_type::STUN,
                    value: 0,
                    duration,
                    time: 0,
                    tick_time: 0,
                    tick_speed: 1000,
                };
                apply_poison_target(
                    guard, target, poison, Some(pending.caster_session), false, true, broadcast,
                );
                reset_operate_time(guard, target);
            } else if rnd <= 7 {
                let poison = Poison {
                    owner_session: Some(pending.caster_session),
                    owner_object_id: pending.caster_object_id,
                    ptype: poison_type::SLOW,
                    value: 0,
                    duration,
                    time: 0,
                    tick_time: 0,
                    tick_speed: 1000,
                };
                apply_poison_target(
                    guard, target, poison, Some(pending.caster_session), false, true, broadcast,
                );
                reset_operate_time(guard, target);
            }
            grant_level_for_pending(guard, pending, direct);
        }
        PendingMagicKind::CrescentSlash { direction, damage } => {
            let Some((cx, cy)) = get_character(guard, pending.caster_session).map(|c| (c.x, c.y)) else {
                return;
            };
            let back = (*direction + 4) % 8;
            let pre_back = (back + 7) % 8;
            let next_back = (back + 1) % 8;
            for dir in 0..8u8 {
                if dir == back || dir == pre_back || dir == next_back {
                    continue;
                }
                let (hx, hy) = point_move(cx, cy, dir);
                if !cell_valid(guard, hx, hy) {
                    continue;
                }
                let targets = cell_targets(guard, hx, hy);
                if targets.is_empty() {
                    continue;
                }
                for target in targets {
                    if !matches!(target, MagicTargetRef::Monster(_) | MagicTargetRef::Player(_)) {
                        continue;
                    }
                    if !is_attack_target(guard, pending.caster_session, target) {
                        continue;
                    }
                    hit_target(
                        guard, pending, target, *damage, DefenceKind::Ac, direct, broadcast, logs,
                    );
                }
                grant_level_for_pending(guard, pending, direct);
            }
        }
        PendingMagicKind::ArrowShot { target, x, y, damage, kind } => {
            if *kind == 1 {
                // NapalmShot（C# `Map.CompleteMagic` ThunderStorm 组）：5×5 范围 MAC 伤害。
                let mut train = false;
                for dy in -2..=2 {
                    for dx in -2..=2 {
                        let (cx, cy) = (*x + dx, *y + dy);
                        if !cell_valid(guard, cx, cy) {
                            continue;
                        }
                        for t in cell_targets(guard, cx, cy) {
                            if !is_attack_target(guard, pending.caster_session, t) {
                                continue;
                            }
                            hit_target(
                                guard, pending, t, *damage, DefenceKind::Mac,
                                direct, broadcast, logs,
                            );
                            train = true;
                        }
                    }
                }
                if train {
                    grant_level_for_pending(guard, pending, direct);
                }
                return;
            }
            let target = *target;
            if !pending_target_valid(guard, pending, target) {
                return;
            }
            let Some((map, tx, ty)) = target_position(guard, target) else { return };
            if map != pending.map || !in_range(tx, ty, *x, *y, 2) {
                return;
            }
            let value = *damage;
            let dealt = hit_target(
                guard, pending, target, value, DefenceKind::Mac, direct, broadcast, logs,
            );
            if dealt <= 0 {
                return;
            }
            match pending.spell {
                spell::STRAIGHT_SHOT | spell::DOUBLE_SHOT => {
                    grant_level_for_pending(guard, pending, direct);
                }
                spell::VAMPIRE_SHOT | spell::POISON_SHOT | spell::CRIPPLE_SHOT => {
                    let has_vamp = has_buff_player(
                        guard, &pending.caster_account, pending.caster_index, buff_type::VAMPIRE_SHOT,
                    );
                    let has_poison = has_buff_player(
                        guard, &pending.caster_account, pending.caster_index, buff_type::POISON_SHOT,
                    );
                    let buff_time = (5 + 5 * pending.level as i64) * 1000;
                    match pending.spell {
                        spell::VAMPIRE_SHOT => {
                            if !has_vamp && !has_poison && next_int(guard, 20) >= 8 {
                                caster_buff(
                                    guard, &pending.caster_account, pending.caster_index,
                                    pending.caster_session, pending.caster_object_id,
                                    buff_type::VAMPIRE_SHOT, buff_time, Vec::new(), Vec::new(),
                                    direct, broadcast,
                                );
                            }
                        }
                        spell::POISON_SHOT => {
                            if !has_poison && !has_vamp && next_int(guard, 20) >= 8 {
                                caster_buff(
                                    guard, &pending.caster_account, pending.caster_index,
                                    pending.caster_session, pending.caster_object_id,
                                    buff_type::POISON_SHOT, buff_time, Vec::new(), Vec::new(),
                                    direct, broadcast,
                                );
                            }
                        }
                        spell::CRIPPLE_SHOT => {
                            if has_vamp || has_poison {
                                let poison_attack = caster_poison_attack(guard, pending.caster_session);
                                for dy in -1..=1 {
                                    for dx in -1..=1 {
                                        let (cx, cy) = (tx + dx, ty + dy);
                                        if !cell_valid(guard, cx, cy) {
                                            continue;
                                        }
                                        for t2 in cell_targets(guard, cx, cy) {
                                            if !is_attack_target(guard, pending.caster_session, t2) {
                                                continue;
                                            }
                                            if !target_on_same_map_alive(guard, pending, t2) {
                                                continue;
                                            }
                                            if has_vamp {
                                                remove_buff_player(
                                                    guard, &pending.caster_account,
                                                    pending.caster_index, buff_type::VAMPIRE_SHOT,
                                                );
                                                hit_target(
                                                    guard, pending, target, value, DefenceKind::Mac,
                                                    direct, broadcast, logs,
                                                );
                                                apply_vampirism(guard, pending, value);
                                            }
                                            if has_poison {
                                                remove_buff_player(
                                                    guard, &pending.caster_account,
                                                    pending.caster_index, buff_type::POISON_SHOT,
                                                );
                                                let pv = value / 25 + pending.level as i32 + 1
                                                    + next_int(guard, poison_attack);
                                                let poison = Poison {
                                                    owner_session: Some(pending.caster_session),
                                                    owner_object_id: pending.caster_object_id,
                                                    ptype: poison_type::GREEN,
                                                    value: pv,
                                                    duration: value as i64 * 2
                                                        + (pending.level as i64 + 1) * 7,
                                                    time: 0,
                                                    tick_time: 0,
                                                    tick_speed: 2000,
                                                };
                                                apply_poison_target(
                                                    guard, t2, poison,
                                                    Some(pending.caster_session), false, true, broadcast,
                                                );
                                                reset_operate_time(guard, t2);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                    if pending.spell != spell::CRIPPLE_SHOT {
                        if pending.spell == spell::VAMPIRE_SHOT {
                            apply_vampirism(guard, pending, value);
                        }
                        if pending.spell == spell::POISON_SHOT {
                            let poison_attack = caster_poison_attack(guard, pending.caster_session);
                            let pv = value / 25 + pending.level as i32 + 1
                                + next_int(guard, poison_attack);
                            let poison = Poison {
                                owner_session: Some(pending.caster_session),
                                owner_object_id: pending.caster_object_id,
                                ptype: poison_type::GREEN,
                                value: pv,
                                duration: value as i64 * 2 + (pending.level as i64 + 1) * 7,
                                time: 0,
                                tick_time: 0,
                                tick_speed: 2000,
                            };
                            apply_poison_target(
                                guard, target, poison, Some(pending.caster_session),
                                false, true, broadcast,
                            );
                            reset_operate_time(guard, target);
                        }
                    }
                    grant_level_for_pending(guard, pending, direct);
                }
                _ => {
                    grant_level_for_pending(guard, pending, direct);
                }
            }
        }
        PendingMagicKind::ElementalShot { target, x, y, damage } => {
            let target = *target;
            let valid = pending_target_valid(guard, pending, target)
                && target_position(guard, target)
                    .map(|(map, tx, ty)| map == pending.map && in_range(tx, ty, *x, *y, 2))
                    .unwrap_or(false);
            if !valid {
                if let Some(s) = guard.player_skills.get_mut(&pending.caster_session) {
                    s.elements_level = 0;
                }
                if let Some(snap) = snapshot_caster(guard, pending.caster_session) {
                    obtain_element(guard, &snap, false, direct, broadcast);
                }
                return;
            }
            let dealt = hit_target(
                guard, pending, target, *damage, DefenceKind::Mac, direct, broadcast, logs,
            );
            if dealt > 0 {
                grant_level_for_pending(guard, pending, direct);
            }
            // DoKnockback
            let elements_level = guard.player_skills
                .get(&pending.caster_session)
                .map(|s| s.elements_level)
                .unwrap_or(0);
            if let (Some((cx, cy, clevel)), Some((tx, ty, tlevel))) = (
                get_character(guard, pending.caster_session).map(|c| (c.x, c.y, c.level as i32)),
                target_position(guard, target).map(|(_, tx, ty)| {
                    (tx, ty, target_level(guard, target))
                }),
            ) {
                if is_attack_target(guard, pending.caster_session, target)
                    && tlevel < clevel
                    && next_int(guard, 20)
                        < 6 + pending.level as i32 * 3 + elements_level + clevel - tlevel
                {
                    let distance = 1 + (pending.level as i32 - 1).max(0) + next_int(guard, 2);
                    let dir = direction_from_point(cx, cy, tx, ty);
                    push_target(guard, target, dir, distance, direct, broadcast);
                }
            }
            if let Some(s) = guard.player_skills.get_mut(&pending.caster_session) {
                s.elements_level = 0;
            }
            if let Some(snap) = snapshot_caster(guard, pending.caster_session) {
                obtain_element(guard, &snap, false, direct, broadcast);
            }
        }
        PendingMagicKind::DelayedExplosion { target, x, y, damage } => {
            let target = *target;
            if !pending_target_valid(guard, pending, target) {
                return;
            }
            let Some((map, tx, ty)) = target_position(guard, target) else { return };
            if map != pending.map || !in_range(tx, ty, *x, *y, 2) {
                return;
            }
            let dealt = hit_target(
                guard, pending, target, *damage, DefenceKind::Mac, direct, broadcast, logs,
            );
            if dealt > 0 {
                grant_level_for_pending(guard, pending, direct);
            }
            let value = *damage;
            let poison = Poison {
                owner_session: Some(pending.caster_session),
                owner_object_id: pending.caster_object_id,
                ptype: poison_type::DELAYED_EXPLOSION,
                value,
                duration: value as i64 * 2 + (pending.level as i64 + 1) * 7,
                time: 0,
                tick_time: 0,
                tick_speed: 2000,
            };
            apply_poison_target(
                guard, target, poison, Some(pending.caster_session), false, true, broadcast,
            );
            reset_operate_time(guard, target);
            grant_level_for_pending(guard, pending, direct);
        }
        PendingMagicKind::ElementalBarrier { barrier_power } => {
            if has_buff_player(
                guard, &pending.caster_account, pending.caster_index, buff_type::ELEMENTAL_BARRIER,
            ) {
                return;
            }
            let has_elemental = guard.player_skills
                .get(&pending.caster_session)
                .map(|s| s.has_elemental)
                .unwrap_or(false);
            if !has_elemental {
                if let Some(snap) = snapshot_caster(guard, pending.caster_session) {
                    obtain_element(guard, &snap, true, direct, broadcast);
                }
                grant_level_for_pending(guard, pending, direct);
                return;
            }
            let orb_power = player_orbs_power(guard, pending.caster_session, true);
            if let Some(s) = guard.player_skills.get_mut(&pending.caster_session) {
                s.elements_level = 0;
            }
            if let Some(snap) = snapshot_caster(guard, pending.caster_session) {
                obtain_element(guard, &snap, false, direct, broadcast);
            }
            grant_level_for_pending(guard, pending, direct);
            let duration = (*barrier_power as i64 + orb_power as i64) * 1000;
            let dr = (pending.level as i32 + 1) * 10;
            caster_buff(
                guard, &pending.caster_account, pending.caster_index,
                pending.caster_session, pending.caster_object_id,
                buff_type::ELEMENTAL_BARRIER, duration,
                vec![(stat::DAMAGE_REDUCTION_PERCENT, dr)], Vec::new(), direct, broadcast,
            );
        }
        PendingMagicKind::BindingShot { target, x, y, value } => {
            let MagicTargetRef::Monster(mid) = *target else { return };
            if !pending_target_valid(guard, pending, *target) {
                return;
            }
            let Some((map, tx, ty)) = target_position(guard, *target) else { return };
            if map != pending.map || !in_range(tx, ty, *x, *y, 2) {
                return;
            }
            let Some((place_x, place_y, shock)) = guard.world.monsters.get(&mid)
                .filter(|m| m.hp > 0)
                .map(|m| (m.x, m.y, m.shock_time_ms))
            else { return };
            let clevel = get_character(guard, pending.caster_session)
                .map(|ch| ch.level as i32)
                .unwrap_or(0);
            if shock >= now {
                return;
            }
            let mut center_target: Option<u32> = None;
            for cy in (place_y - 1)..=(place_y + 1) {
                if cy < 0 {
                    continue;
                }
                for cx in (place_x - 1)..=(place_x + 1) {
                    if cx < 0 {
                        continue;
                    }
                    for t in cell_targets(guard, cx, cy) {
                        let MagicTargetRef::Monster(id) = t else { continue };
                        if cx == place_x && cy == place_y {
                            center_target = Some(id);
                        }
                        if !monster_is_attack_target(guard, pending.caster_session, id) {
                            continue;
                        }
                        let level_ok = guard.world.monsters.get(&id)
                            .map(|m| m.hp > 0 && (m.level as i32) <= clevel + 2)
                            .unwrap_or(false);
                        if !level_ok {
                            continue;
                        }
                        if center_target.is_none() {
                            center_target = Some(id);
                        }
                        if let Some(m) = guard.world.monsters.get_mut(&id) {
                            m.shock_time_ms = now + *value as u64;
                        }
                    }
                }
            }
            let Some(center) = center_target else { return };
            if let Some(s) = guard.player_skills.get_mut(&pending.caster_session) {
                s.binding_shot_target = Some(center);
            }
            broadcast.push(ServerMessage::SetBindingShot {
                object_id: center, enabled: true, value: *value as i64,
            });
            grant_level_for_pending(guard, pending, direct);
        }
        PendingMagicKind::OneWithNature { x, y, damage } => {
            let has_vamp = has_buff_player(
                guard, &pending.caster_account, pending.caster_index, buff_type::VAMPIRE_SHOT,
            );
            let has_poison = has_buff_player(
                guard, &pending.caster_account, pending.caster_index, buff_type::POISON_SHOT,
            );
            let value = *damage;
            let mut train = false;
            for dy in -2..=2 {
                for dx in -2..=2 {
                    let (cx, cy) = (*x + dx, *y + dy);
                    if !cell_valid(guard, cx, cy) {
                        continue;
                    }
                    for t in cell_targets(guard, cx, cy) {
                        if !is_attack_target(guard, pending.caster_session, t) {
                            continue;
                        }
                        if !target_on_same_map_alive(guard, pending, t) {
                            continue;
                        }
                        let dealt = hit_target(
                            guard, pending, t, value, DefenceKind::Mac, direct, broadcast, logs,
                        );
                        if dealt <= 0 {
                            continue;
                        }
                        if has_vamp {
                            apply_vampirism(guard, pending, value);
                        }
                        if has_poison {
                            let poison_attack = caster_poison_attack(guard, pending.caster_session);
                            let pv = value / 15 + pending.level as i32 + 1
                                + next_int(guard, poison_attack);
                            let poison = Poison {
                                owner_session: Some(pending.caster_session),
                                owner_object_id: pending.caster_object_id,
                                ptype: poison_type::GREEN,
                                value: pv,
                                duration: value as i64 * 2 + (pending.level as i64 + 1) * 7,
                                time: 0,
                                tick_time: 0,
                                tick_speed: 2000,
                            };
                            apply_poison_target(
                                guard, t, poison, Some(pending.caster_session),
                                false, true, broadcast,
                            );
                            reset_operate_time(guard, t);
                        }
                        train = true;
                    }
                }
            }
            if has_vamp {
                caster_buff(
                    guard, &pending.caster_account, pending.caster_index,
                    pending.caster_session, pending.caster_object_id,
                    buff_type::VAMPIRE_SHOT, 1000, Vec::new(), Vec::new(), direct, broadcast,
                );
            }
            if has_poison {
                caster_buff(
                    guard, &pending.caster_account, pending.caster_index,
                    pending.caster_session, pending.caster_object_id,
                    buff_type::POISON_SHOT, 1000, Vec::new(), Vec::new(), direct, broadcast,
                );
            }
            if train {
                grant_level_for_pending(guard, pending, direct);
            }
        }
        PendingMagicKind::ArcherSummon {
            pet, front_x, front_y, stonetrap_until_ms, alive_until_ms, target,
        } => {
            let Some((cx, cy)) = get_character(guard, pending.caster_session)
                .filter(|c| !c.dead)
                .map(|c| (c.x, c.y))
            else { return };
            let pet_count = guard.world.monsters.values()
                .filter(|m| m.is_pet && m.owner_session == Some(pending.caster_session))
                .count();
            let is_stone = *stonetrap_until_ms != 0 || pending.spell == spell::STONETRAP;
            if is_stone {
                if pet_count >= pending.level as usize + 1 {
                    return;
                }
            } else {
                let name = pet.name.clone();
                let exists = guard.world.monsters.values().any(|m| {
                    m.is_pet && m.owner_session == Some(pending.caster_session)
                        && m.hp > 0 && m.name == name
                });
                if exists {
                    // C# `HumanObject.cs:6744-6746`：同名召唤兽在场 → `DelayedType.Recall`
                    // +500ms（`PetRecall(target)` 传送到目标位置）并 `monster.Target = target`。
                    let existing_id = guard.world.monsters.values()
                        .find(|m| m.is_pet && m.owner_session == Some(pending.caster_session)
                            && m.hp > 0 && m.name == name)
                        .map(|m| m.object_id);
                    let recall_to = target.as_ref().and_then(|t| target_position(guard, *t))
                        .filter(|(map, _, _)| *map == guard.current_map)
                        .map(|(_, x, y)| (x, y));
                    if let Some(existing_id) = existing_id {
                        guard.pending_magic.push(PendingMagic {
                            due_ms: guard.time_ms + 500,
                            map: pending.map.clone(),
                            caster_session: pending.caster_session,
                            caster_account: pending.caster_account.clone(),
                            caster_index: pending.caster_index,
                            caster_object_id: pending.caster_object_id,
                            spell: pending.spell,
                            level: pending.level,
                            kind: PendingMagicKind::RecallPet { pet_id: existing_id, to: recall_to },
                        });
                    }
                    return;
                }
                if pet_count >= 2 {
                    return;
                }
            }
            let (sx, sy) = if cell_valid(guard, *front_x, *front_y) {
                (*front_x, *front_y)
            } else {
                (cx, cy)
            };
            let mut p = (**pet).clone();
            p.x = sx;
            p.y = sy;
            // C# `HumanObject.cs:6770-6774`：Vampire/Toad/Snake 的 `AliveTime`；
            // StoneTrap 复用为 `DieTime`（`StoneTrap.Process:113` 超时自毁）。
            p.alive_until_ms = if is_stone { *stonetrap_until_ms } else { *alive_until_ms };
            p.wake_at = Instant::now() + std::time::Duration::from_millis(1000);
            p.enter_seq = guard.alloc_enter_seq();
            let oid = guard.world.next_object_id;
            guard.world.next_object_id += 1;
            p.object_id = oid;
            // C# `HumanObject.cs:6748` 新召唤时 `monster.Target = target`：玩家目标以
            // `forced_target_session` 承接（怪物目标由召唤兽 AI 就近攻击近似）。
            if let Some(MagicTargetRef::Player(sid)) = target {
                p.forced_target_session = Some(*sid);
            }
            broadcast.push(world::monster_packet(&p));
            guard.world.monsters.insert(oid, p);
            guard.world.occupancy_add(sx, sy);
            grant_level_for_pending(guard, pending, direct);
        }
        PendingMagicKind::ExplosiveTrap { x, y, direction, damage, trap_id } => {
            if !cell_valid(guard, *x, *y) {
                return;
            }
            let front_blocked = guard.spell_objects.iter().any(|so| {
                so.map == pending.map && so.x == *x && so.y == *y
                    && (so.spell == spell::FIRE_WALL || so.spell == spell::EXPLOSIVE_TRAP)
            });
            if front_blocked {
                return;
            }
            grant_level_for_pending(guard, pending, direct);
            let traps = [
                (*x, *y),
                point_move(*x, *y, (*direction + 6) % 8),
                point_move(*x, *y, (*direction + 2) % 8),
            ];
            for (i, (tx, ty)) in traps.iter().enumerate() {
                if i > 0 {
                    let occupied = guard.spell_objects.iter().any(|so| {
                        so.map == pending.map && so.x == *tx && so.y == *ty
                            && (so.spell == spell::FIRE_WALL || so.spell == spell::EXPLOSIVE_TRAP)
                    });
                    if occupied {
                        continue;
                    }
                }
                let duration_ms = ((10 + *damage / 2).max(0) as u64) * 1000;
                if let Some(snap) = snapshot_caster(guard, pending.caster_session) {
                    let oid = spawn_spell_object(
                        guard, &snap, spell::EXPLOSIVE_TRAP, *tx, *ty, *tx, *ty,
                        snap.direction, false, *damage, 500, 0, duration_ms, true, 0, 0, broadcast,
                    );
                    if let Some(so) = guard.spell_objects.iter_mut().find(|so| so.object_id == oid) {
                        so.explosive_trap_id = *trap_id;
                        so.explosive_trap_count = i as u8;
                    }
                }
            }
        }
        PendingMagicKind::WeaponFinalHit { target, x, y, damage } => {
            // C# `HumanObject.CompleteAttack:6841-6873`：DoubleSlash / TwinDrakeBlade 的第二击
            // （`DefenceType.Agility`，`TwinDrakeBlade` 命中后追加麻痹判定）。
            let target = *target;
            if !pending_target_valid(guard, pending, target) {
                return;
            }
            let fatal = guard.player_skills.get(&pending.caster_session)
                .map(|s| s.fatal_sword).unwrap_or(false);
            let dealt = apply_magic_damage_target_with(
                guard, pending, target, *x, *y, *damage, DefenceKind::Agility,
                direct, broadcast, logs,
            );
            if fatal {
                guard.player_skills.entry(pending.caster_session).or_default().fatal_sword = false;
            }
            if dealt <= 0 {
                return;
            }
            if pending.spell == spell::TWIN_DRAKE_BLADE {
                let caster_level = get_character(guard, pending.caster_session)
                    .map(|c| c.level as i32).unwrap_or(0);
                let (is_player, target_level, poison_resist) = match target {
                    MagicTargetRef::Monster(id) => (
                        false,
                        guard.world.monsters.get(&id).map(|m| m.level as i32).unwrap_or(0),
                        0,
                    ),
                    MagicTargetRef::Player(sid) => {
                        let (lv, resist) = get_character(guard, sid)
                            .map(|c| (c.level as i32, guard.derived_stats(c).poison_resist))
                            .unwrap_or((0, 0));
                        (true, lv, resist)
                    }
                };
                if !is_player
                    && next_int(guard, POISON_ATTACK_WEIGHT) >= poison_resist
                    && target_level < caster_level + 10
                    && next_int(guard, 20) <= pending.level as i32 + 1
                {
                    let poison = Poison {
                        owner_session: Some(pending.caster_session),
                        owner_object_id: pending.caster_object_id,
                        ptype: poison_type::STUN,
                        value: 0,
                        duration: 2 + pending.level as i64,
                        time: 0,
                        tick_time: 0,
                        tick_speed: 1000,
                    };
                    apply_poison_target(
                        guard, target, poison, Some(pending.caster_session), false, true, broadcast,
                    );
                    let target_oid = match target {
                        MagicTargetRef::Monster(id) => id,
                        MagicTargetRef::Player(sid) => guard.sessions.get(&sid)
                            .map(|s| s.object_id).unwrap_or(0),
                    };
                    broadcast.push(object_effect(target_oid, spell_effect::TWIN_DRAKE_BLADE));
                }
            }
        }
        PendingMagicKind::Portal { x, y, duration, passthrough } => {
            // C# `Map.cs:2244-2266`：`Value = passthroughCount`、`ExpireTime = now + duration*1000`、
            // `TickSpeed = 2000`，添加到地图并 `Spawned()`，成功则 `train = true`。
            if let Some(snap) = snapshot_caster(guard, pending.caster_session) {
                let duration_ms = (*duration).max(0) as u64 * 1000;
                spawn_spell_object(
                    guard, &snap, spell::PORTAL, *x, *y, *x, *y, snap.direction,
                    false, *passthrough, 2000, 0, duration_ms, true, 0, 0, broadcast,
                );
                grant_level_for_pending(guard, pending, direct);
            }
        }
        PendingMagicKind::CounterAttack { target, x, y, damage } => {
            // C# `CounterAttackCast:5283-5286`：`DelayedType.Damage` 到 `AttackTime` 对攻击者
            // 结算 `Attacked(this, damageFinal, DefenceType.AC, true)`。
            let target = *target;
            let _ = (x, y);
            hit_target(
                guard, pending, target, *damage, DefenceKind::Ac, direct, broadcast, logs,
            );
        }
        PendingMagicKind::Mine { x, y } => {
            // C# `HumanObject.CompleteMine:6819-6826`（`DelayedType.Mine` +400ms）：
            // 广播 `S.MapEffect{SpellEffect.Mine=12, 碎屑位置, 玩家方向}`；
            // 脚下碎屑（`Spell.Rubble=201`）方向 +1（<6 时，客户端按层数渲染碎屑堆），
            // 并广播碎屑 `GetInfo()`（`S.ObjectSpell`）。
            let (x, y) = (*x, *y);
            let direction = get_character(guard, pending.caster_session)
                .map(|c| c.direction)
                .unwrap_or(0);
            broadcast.push(ServerMessage::MapEffect {
                x, y, effect: spell_effect::MINE, value: direction,
            });
            if let Some(so) = guard.spell_objects.iter_mut().find(|so| {
                so.map == pending.map && so.x == x && so.y == y && so.spell == spell::RUBBLE
            }) {
                if so.direction < 6 {
                    so.direction += 1;
                }
                broadcast.push(ServerMessage::ObjectSpell {
                    object_id: so.object_id, x: so.x, y: so.y,
                    spell: so.spell, direction: so.direction, param: so.param,
                });
            }
        }
        PendingMagicKind::WeaponDamage { target, x, y, damage } => {
            // C# `HumanObject.CompleteAttack:6829-6887`（近战 `Attack:3246-3253` +300ms 与
            // 远程 `RangeAttack:2880-2882` +distance*50+550ms 共用）：`FatalSword` 激活时
            // 防御按 Agility，结算 `Attacked(this, damage, DefenceType.ACAgility, damageWeapon=true)`；
            // 命中（dealt > 0）才训练剑术并扣武器持久，未命中只清 `FatalSword` 标记。
            let target = *target;
            let _ = (x, y);
            if !pending_target_valid(guard, pending, target) {
                return;
            }
            let fatal_hit = guard.player_skills.get(&pending.caster_session)
                .map(|s| s.fatal_sword).unwrap_or(false);
            let defence = if fatal_hit { DefenceKind::Agility } else { DefenceKind::AcAgility };
            let dealt = hit_target(
                guard, pending, target, *damage, defence, direct, broadcast, logs,
            );
            let hit = dealt > 0;
            confirm_weapon_hit(guard, pending.caster_session, target, fatal_hit, hit, direct, broadcast);
            if hit {
                // C# `MapObject.Attacked` 的 `damageWeapon`：命中扣一件武器持久。
                if let Some((message, stats)) =
                    crate::items::damage_weapon(guard, &pending.caster_account, pending.caster_index)
                {
                    direct.push((pending.caster_session, message));
                    if let Some(stats) = stats {
                        direct.push((pending.caster_session, stats));
                    }
                }
                // 装备吸血（Rust 扩展 `hp_steal`）：按实际结算伤害比例回复。
                let lifesteal = get_character(guard, pending.caster_session)
                    .map(|c| guard.derived_stats(c).lifesteal).unwrap_or(0);
                if lifesteal > 0 {
                    let Some((acc, idx)) = guard.sessions.get(&pending.caster_session)
                        .and_then(|s| s.account.clone().zip(s.char_index)) else { return };
                    let max_hp = guard.accounts.get(&acc)
                        .and_then(|a| a.characters.iter().find(|c| c.index == idx))
                        .map(|c| guard.derived_stats(c).max_hp).unwrap_or(0);
                    let heal = ((dealt as i64 * lifesteal as i64) / 100).max(1) as i32;
                    if let Some(c) = character_mut(guard, &acc, idx) {
                        c.hp = (c.hp + heal).min(max_hp);
                        direct.push((pending.caster_session, ServerMessage::HealthChanged {
                            hp: c.hp, mp: c.mp,
                        }));
                    }
                }
            }
        }
        PendingMagicKind::RangedMiss { target, x, y } => {
            // C# `HumanObject.CompleteDamageIndicator:6915-6922`：
            // 目标有效（可攻击/同图/存活）才广播 `DamageIndicator(DamageType.Miss)`。
            let target = *target;
            let _ = (x, y);
            if pending_target_valid(guard, pending, target) {
                let oid = match target {
                    MagicTargetRef::Monster(id) => id,
                    MagicTargetRef::Player(sid) => guard.sessions.get(&sid)
                        .map(|s| s.object_id).unwrap_or(0),
                };
                broadcast.push(ServerMessage::DamageIndicator {
                    damage: 0, kind: 1, object_id: oid,
                });
            }
        }
        _ => {}
    }
}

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

/// 吸血术(45) 命中后的吸血池累加（C# `HumanObject.cs:6061-6066`）：
/// `value = target.Attacked(this, damage, MAC, false)`，命中值 > 0 时
/// 首次累加把 `VampTime` 设为 `now + 1000`，随后按 `(ushort)(value * (magic.Level + 1) * 0.25F)`
/// 累加到 `VampAmount`（`MapObject.VampAmount`，由回复结算每 500ms 扣减 10 转为生命）。
fn apply_vampirism(guard: &mut RuntimeState, pending: &PendingMagic, value: i32) {
    let add = ((value as f32) * (pending.level as f32 + 1.0) * 0.25) as u16;
    let now = guard.time_ms;
    if let Some(caster) = character_mut_by_session(guard, pending.caster_session) {
        if caster.vamp_amount == 0 {
            caster.vamp_time_ms = now + 1000;
        }
        caster.vamp_amount = caster.vamp_amount.wrapping_add(add);
    }
}

/// 冰刺术(53) 与寒冰掌(41) 共用的命中后控制（C# `Map.cs:1602-1624` / `HumanObject.cs:6024-6046`）：
/// `Level + (玩家2/怪物10) >= target.Level` 时，
/// SLOW 概率 `Random.Next(玩家100/怪物20) <= magic.Level`（玩家 4、怪物 `5+Next(5)` 回合），
/// FROZEN 概率 `Random.Next(玩家100/怪物40) <= magic.Level`（玩家 2、怪物 `5+Next(Freezing)` 回合），
/// 两者 `TickSpeed=1000`，施加后 `OperateTime=0`。调用方负责确认本次伤害 >0。
fn apply_frost_control(
    guard: &mut RuntimeState,
    pending: &PendingMagic,
    target: MagicTargetRef,
    broadcast: &mut Vec<ServerMessage>,
) {
    let is_player = matches!(target, MagicTargetRef::Player(_));
    let caster_level = get_character(guard, pending.caster_session)
        .map(|c| c.level as i32)
        .unwrap_or(0);
    if caster_level + if is_player { 2 } else { 10 } < target_level(guard, target) {
        return;
    }
    if next_int(guard, if is_player { 100 } else { 20 }) <= pending.level as i32 {
        let duration = if is_player {
            4
        } else {
            5 + next_int(guard, 5) as i64
        };
        let slow = Poison {
            owner_session: Some(pending.caster_session),
            owner_object_id: pending.caster_object_id,
            ptype: poison_type::SLOW,
            value: 0,
            duration,
            time: 0,
            tick_time: 0,
            tick_speed: 1000,
        };
        match target {
            MagicTargetRef::Monster(id) => {
                apply_poison_monster(
                    guard, id, slow, Some(pending.caster_session), false, true, broadcast,
                );
            }
            MagicTargetRef::Player(sid) => {
                apply_poison_player(
                    guard, sid, slow, Some(pending.caster_session), false, true, broadcast,
                );
            }
        }
        reset_operate_time(guard, target);
    }
    if next_int(guard, if is_player { 100 } else { 40 }) <= pending.level as i32 {
        let freezing = get_character(guard, pending.caster_session)
            .map(|c| guard.derived_stats(c).freezing)
            .unwrap_or(0);
        let duration = if is_player {
            2
        } else {
            5 + next_int(guard, freezing.max(0)) as i64
        };
        let frozen = Poison {
            owner_session: Some(pending.caster_session),
            owner_object_id: pending.caster_object_id,
            ptype: poison_type::FROZEN,
            value: 0,
            duration,
            time: 0,
            tick_time: 0,
            tick_speed: 1000,
        };
        match target {
            MagicTargetRef::Monster(id) => {
                apply_poison_monster(
                    guard, id, frozen, Some(pending.caster_session), false, true, broadcast,
                );
            }
            MagicTargetRef::Player(sid) => {
                apply_poison_player(
                    guard, sid, frozen, Some(pending.caster_session), false, true, broadcast,
                );
            }
        }
        reset_operate_time(guard, target);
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
pub(crate) fn build_pet(info: &MonsterInfo, owner_session: u64, level: u8, direction: u8) -> Monster {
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
        forced_target_session: None,
        alive_until_ms: 0,
        exp_owner_session: None,
    }
}

/// C# `NPCSegment.Act ActionType.GivePet`：按真实怪物表生成宠物并放入主人所在地图。
/// 返回是否找到对应怪物并成功生成；生成的 `ObjectMonster` 包追加到 `to_session`。
pub(crate) fn spawn_npc_pet(
    guard: &mut RuntimeState,
    session_id: u64,
    name: &str,
    level: u8,
    to_session: &mut Vec<ServerMessage>,
) -> bool {
    let Some(info) = guard.entities.monsters.values()
        .find(|info| info.name.eq_ignore_ascii_case(name.trim()))
        .cloned()
    else { return false };

    let (ox, oy, direction) = {
        let session = guard.sessions.get(&session_id);
        let account = session.and_then(|s| s.account.as_ref());
        let index = session.and_then(|s| s.char_index);
        let Some(character) = account.and_then(|a| guard.accounts.get(a))
            .and_then(|a| a.characters.iter().find(|c| Some(c.index) == index))
        else { return false };
        (character.x, character.y, character.direction)
    };
    let (sx, sy) = point_move(ox, oy, direction);
    let (sx, sy) = if cell_valid(guard, sx, sy) { (sx, sy) } else { (ox, oy) };

    let mut pet = build_pet(&info, session_id, level, direction);
    pet.x = sx;
    pet.y = sy;
    pet.wake_at = Instant::now() + std::time::Duration::from_millis(1000);
    pet.enter_seq = guard.alloc_enter_seq();
    pet.operate_time_ms = 0;
    let object_id = guard.world.next_object_id;
    guard.world.next_object_id += 1;
    pet.object_id = object_id;
    to_session.push(world::monster_packet(&pet));
    guard.world.monsters.insert(object_id, pet);
    guard.world.occupancy_add(sx, sy);
    true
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
    // 推击可能发生在世界 tick 之外（施法请求线程），先按实际怪物表同步一次占位索引，
    // 避免测试注入或其它直接改动 monsters 后索引过期。
    guard.world.rebuild_occupancy();
    let mut moved = 0;
    match target {
        MagicTargetRef::Monster(id) => {
            // C# `MonsterObject.Pushed`（`MonsterObject.cs:1036-1038`）：`if (!Info.CanPush) return 0;`
            let can_push = guard.world.monsters.get(&id)
                .and_then(|m| guard.entities.monsters.get(&m.info_id))
                .map(|i| i.can_push)
                .unwrap_or(true);
            if !can_push {
                return 0;
            }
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
                guard.world.occupancy_move((x, y), (nx, ny));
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
        spell::REPULSION | spell::ENERGY_REPULSOR => {
            // C# `Repulsion`（`HumanObject.cs:4041-4099`）：法师抗拒火环(32)与道士能量抗拒(72)共用。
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
                push_cast_pending(guard, ctx, PendingMagicKind::RecallPet { pet_id, to: None }, now + 500);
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
                if target_dead
                    && find_amulet(guard, snap, 1, 3).is_some() {
                        let state = get_character(guard, snap.session_id)
                            .map(|c| (c.reincarnation_ready, c.active_reincarnation));
                        if state == Some((false, false)) {
                            *cast = false;
                            let cast_time = (((level as i64 + 1) * 1000) - 9000).unsigned_abs();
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
                                cast_time, true, 0, 0, broadcast,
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
    apply_magic_damage_target_with(
        guard, pending, target, target_x, target_y, damage, DefenceKind::Mac,
        direct, broadcast, logs,
    )
}

/// 指定 `DefenceType` 的 `Attacked` 分派（战士/刺客/弓手技能使用 AC/MAC/ACAgility/Agility/None）。
#[allow(clippy::too_many_arguments)]
fn apply_magic_damage_target_with(
    guard: &mut RuntimeState,
    pending: &PendingMagic,
    target: MagicTargetRef,
    target_x: i32,
    target_y: i32,
    damage: i32,
    defence: DefenceKind,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
    logs: &mut Vec<String>,
) -> i32 {
    match target {
        MagicTargetRef::Monster(id) => apply_magic_damage_monster_with(
            guard, pending, id, target_x, target_y, damage, defence, direct, broadcast, logs,
        ),
        MagicTargetRef::Player(sid) => apply_magic_damage_player_with(
            guard, pending, sid, target_x, target_y, damage, defence, direct, broadcast, logs,
        ),
    }
}

/// 近战/范围技能命中：以目标当前位置作为 `targetLocation` 直接调用 `Attacked`
/// （C# 这些分支直接从命中格取目标对象，不再做 `InRange(targetLocation, 2)` 校验）。
#[allow(clippy::too_many_arguments)]
fn hit_target(
    guard: &mut RuntimeState,
    pending: &PendingMagic,
    target: MagicTargetRef,
    damage: i32,
    defence: DefenceKind,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
    logs: &mut Vec<String>,
) -> i32 {
    let Some((_, tx, ty)) = target_position(guard, target) else { return 0 };
    apply_magic_damage_target_with(
        guard, pending, target, tx, ty, damage, defence, direct, broadcast, logs,
    )
}

/// 当前角色是否持有某个未标记移除的 Buff（C# `HasBuff(BuffType, out _)`）。
fn has_buff_player(guard: &RuntimeState, account: &str, char_index: i32, buff_type: u8) -> bool {
    guard.accounts.get(account)
        .and_then(|a| a.characters.iter().find(|c| c.index == char_index))
        .map(|c| c.buffs.iter().any(|b| b.buff_type == buff_type && !b.flag_for_removal))
        .unwrap_or(false)
}

/// 给自己加 Buff 的简写（自动取角色名作为 `CasterName`）。
#[allow(clippy::too_many_arguments)]
fn caster_buff(
    guard: &mut RuntimeState,
    account: &str,
    char_index: i32,
    caster_session: u64,
    caster_object_id: u32,
    buff_type: u8,
    duration_ms: i64,
    stats: Vec<(u8, i32)>,
    values: Vec<i32>,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
) -> bool {
    let name = get_character(guard, caster_session)
        .map(|c| c.name.clone())
        .unwrap_or_default();
    add_buff_player(
        guard, account, char_index, &name, caster_object_id, buff_type,
        duration_ms, stats, values, direct, broadcast,
    ).is_some()
}

/// 元素球属性（C# `HumanObject.GetElementalOrbPower(defensive)`）。
fn player_orbs_power(guard: &RuntimeState, session_id: u64, defensive: bool) -> i32 {
    let Some(skill) = guard.player_skills.get(&session_id) else { return 0 };
    if !skill.has_elemental {
        return 0;
    }
    let mut count = 0usize;
    for i in (0..ORBS_EXP.len()).rev() {
        if skill.elements_level >= ORBS_EXP[i] {
            count = i + 1;
            break;
        }
    }
    if count == 0 {
        return 0;
    }
    if defensive { ORBS_DEF[count - 1] } else { ORBS_DMG[count - 1] }
}

/// C# `HumanObject.ObtainElement(bool cast)`（`HumanObject.cs:3904-3960`）：
/// 收集/消耗元素球并下发 `S.SetElemental`（本人 `Enqueue` + 同图广播）。
fn obtain_element(
    guard: &mut RuntimeState,
    snap: &CasterSnapshot,
    cast: bool,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
) {
    let Some(meditate_level) = snap_magic(guard, snap, spell::MEDITATION).map(|m| m.level) else {
        direct.push((snap.session_id, ServerMessage::Chat {
            message: "技能需要冥想术".to_string(), chat_type: 1,
        }));
        return;
    };
    let max_orbs = ORBS_EXP[ORBS_EXP.len() - 1] as u32;
    let mut has_elemental;
    let mut elements_level;
    let mut orb_type: u32;
    if cast {
        elements_level = ORBS_EXP[0];
        orb_type = 1;
        if GATHER_ORBS_PER_LEVEL && meditate_level == 3 {
            let own = ServerMessage::SetElemental {
                object_id: snap.object_id,
                enabled: true, casted: false,
                value: ORBS_EXP[0] as u32, element_type: 1, exp_last: max_orbs,
            };
            direct.push((snap.session_id, own));
            broadcast.push(ServerMessage::SetElemental {
                object_id: snap.object_id,
                enabled: true, casted: true,
                value: ORBS_EXP[0] as u32, element_type: 1, exp_last: max_orbs,
            });
            elements_level = ORBS_EXP[1];
            orb_type = 2;
        }
        has_elemental = true;
    } else {
        has_elemental = false;
        let current = guard.player_skills.get(&snap.session_id).map(|s| s.elements_level).unwrap_or(0);
        elements_level = current + 1;
        if GATHER_ORBS_PER_LEVEL && elements_level > ORBS_EXP[meditate_level as usize] {
            let skill = guard.player_skills.entry(snap.session_id).or_default();
            skill.has_elemental = true;
            skill.elements_level = ORBS_EXP[meditate_level as usize];
            return;
        }
        if elements_level >= ORBS_EXP[0] {
            has_elemental = true;
            orb_type = 0;
            for (i, exp) in ORBS_EXP.iter().enumerate() {
                if *exp == elements_level {
                    orb_type = i as u32 + 1;
                    break;
                }
            }
        } else {
            orb_type = 0;
            for (i, exp) in ORBS_EXP.iter().enumerate() {
                if *exp == elements_level {
                    orb_type = i as u32 + 1;
                    break;
                }
            }
        }
    }
    let skill = guard.player_skills.entry(snap.session_id).or_default();
    skill.has_elemental = has_elemental;
    skill.elements_level = elements_level;
    direct.push((snap.session_id, ServerMessage::SetElemental {
        object_id: snap.object_id,
        enabled: has_elemental, casted: false,
        value: elements_level as u32, element_type: orb_type, exp_last: max_orbs,
    }));
    broadcast.push(ServerMessage::SetElemental {
        object_id: snap.object_id,
        enabled: has_elemental, casted: cast,
        value: elements_level as u32, element_type: orb_type, exp_last: max_orbs,
    });
}

/// C# `HumanObject.GatherElement()`（`HumanObject.cs:3875-3902`）：弓手近战命中时，
/// 按冥想术等级与集中的 `ConcentrateChance` 概率收集元素球（`Random.Next(10) >= 8 - 等级 - 加持`）。
pub(crate) fn gather_element(
    guard: &mut RuntimeState,
    session_id: u64,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
) {
    let Some(snap) = snapshot_caster(guard, session_id) else { return };
    let Some(meditation) = snap_magic(guard, &snap, spell::MEDITATION) else { return };
    let meditation_lvl = meditation.level as i32;
    // C# `HasBuff(Concentration) && !concentration.Get<bool>("Interrupted")`。
    let mut concentrate_chance = 0;
    if has_buff_player(guard, &snap.account, snap.char_index, buff_type::CONCENTRATION) {
        if let Some(conc) = snap_magic(guard, &snap, spell::CONCENTRATION) {
            concentrate_chance = conc.level as i32 + 1;
        }
    }
    if meditation_lvl >= 0 {
        let rnd = next_int(guard, 10);
        if rnd >= 8 - meditation_lvl - concentrate_chance {
            obtain_element(guard, &snap, false, direct, broadcast);
            grant_level(
                guard, &snap.account, snap.char_index, snap.object_id,
                session_id, spell::MEDITATION, direct,
            );
        }
    }
}

/// C# `HumanObject.CounterAttackCast(UserMagic magic, MapObject target)`（`HumanObject.cs:5266-5291`）：
/// 战士开启反击后被近战/技能命中时，倒转朝向并概率触发一次延时到 `AttackTime` 的 AC 反击。
pub(crate) fn counter_attack_cast(
    guard: &mut RuntimeState,
    session_id: u64,
    target: MagicTargetRef,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
) {
    let _ = &broadcast;
    let now = guard.time_ms;
    {
        let Some(skill) = guard.player_skills.get(&session_id) else { return };
        if !skill.counter_attack || now >= skill.counter_attack_until_ms {
            return;
        }
    }
    let Some(snap) = snapshot_caster(guard, session_id) else { return };
    let Some(magic) = snap_magic(guard, &snap, spell::COUNTER_ATTACK) else { return };
    let Some(info) = guard.entities.magics.get(&spell::COUNTER_ATTACK).cloned() else { return };
    let stats = {
        let Some(character) = get_character(guard, session_id) else { return };
        guard.derived_stats(character)
    };
    let mut damage_base = get_attack_power(guard, stats.min_dc, stats.max_dc, stats.luck);
    if next_int(guard, 100) <= stats.accuracy {
        damage_base = damage_base.saturating_mul(2);
    }
    let damage_final = magic_damage(guard, &info, magic.level, damage_base);
    let (tx, ty, target_oid, target_dir) = match target {
        MagicTargetRef::Monster(id) => match guard.world.monsters.get(&id) {
            Some(m) => (m.x, m.y, id, m.direction),
            None => return,
        },
        MagicTargetRef::Player(sid) => {
            let Some(character) = get_character(guard, sid) else { return };
            let oid = guard.sessions.get(&sid).map(|s| s.object_id).unwrap_or(0);
            (character.x, character.y, oid, character.direction)
        }
    };
    // `MirDirection dir = Functions.ReverseDirection(target.Direction); Direction = dir;`
    let dir = (target_dir + 4) % 8;
    if let Some(character) = character_mut(guard, &snap.account, snap.char_index) {
        character.direction = dir;
    }
    if !in_range(snap.x, snap.y, tx, ty, 1) {
        return;
    }
    if next_int(guard, 10) > magic.level as i32 + 6 {
        return;
    }
    let object_magic = ServerMessage::ObjectMagic {
        object_id: snap.object_id,
        x: snap.x,
        y: snap.y,
        direction: dir,
        spell: spell::COUNTER_ATTACK,
        target_id: target_oid,
        target_x: tx,
        target_y: ty,
        cast: true,
        level: magic.level,
        self_broadcast: true,
        secondary_target_ids: Vec::new(),
    };
    direct.push((session_id, object_magic.clone()));
    for sid in nearby_other_sessions(guard, session_id, &snap.map, snap.x, snap.y) {
        direct.push((sid, object_magic.clone()));
    }
    // `DelayedAction(Damage, AttackTime, target, damageFinal, DefenceType.AC, true)`。
    let attack_time = get_character(guard, session_id).map(|c| c.attack_time_ms).unwrap_or(0);
    guard.pending_magic.push(PendingMagic {
        due_ms: attack_time.max(now),
        map: snap.map.clone(),
        caster_session: session_id,
        caster_account: snap.account.clone(),
        caster_index: snap.char_index,
        caster_object_id: snap.object_id,
        spell: spell::COUNTER_ATTACK,
        level: magic.level,
        kind: PendingMagicKind::CounterAttack {
            target, x: tx, y: ty, damage: damage_final,
        },
    });
    grant_level(
        guard, &snap.account, snap.char_index, snap.object_id,
        session_id, spell::COUNTER_ATTACK, direct,
    );
    if let Some(skill) = guard.player_skills.get_mut(&session_id) {
        skill.counter_attack = false;
    }
}

/// 挖矿碎屑（C# `HumanObject.Attack:3359-3392`）：在施法者脚下找 `Spell.Rubble`
/// 地面法术对象，有则刷新过期时间（5 分钟），无则生成（`Value=1`、`TickSpeed=2000`）。
/// 返回对象 ID（0 = 施法者不存在）。
pub(crate) fn spawn_rubble(
    guard: &mut RuntimeState,
    session_id: u64,
    broadcast: &mut Vec<ServerMessage>,
) -> u32 {
    let Some(snap) = snapshot_caster(guard, session_id) else { return 0 };
    let duration_ms = 5 * 60 * 1000;
    if let Some(so) = guard.spell_objects.iter_mut().find(|so| {
        so.map == snap.map && so.x == snap.x && so.y == snap.y && so.spell == spell::RUBBLE
    }) {
        so.expire_time_ms = guard.time_ms + duration_ms;
        return so.object_id;
    }
    spawn_spell_object(
        guard, &snap, spell::RUBBLE, snap.x, snap.y, snap.x, snap.y, 0, false, 1,
        2000, 0, duration_ms, true, 0, 0, broadcast,
    )
}

/// C# `HumanObject.RangeAttack`（`HumanObject.cs:2852-2860`）：专注（Focus）判定。
/// 学会 Focus 且 `Random.Next(5) <= Level` 时本击触发专注（命中率翻倍、广播 `Spell=Focus`、
/// 并 `LevelMagic` 训练技能）。
pub(crate) fn range_focus_roll(
    guard: &mut RuntimeState,
    session_id: u64,
    direct: &mut Vec<(u64, ServerMessage)>,
) -> bool {
    let Some(snap) = snapshot_caster(guard, session_id) else { return false };
    let Some(magic) = snap_magic(guard, &snap, spell::FOCUS) else { return false };
    if next_int(guard, 5) <= magic.level as i32 {
        grant_level(
            guard, &snap.account, snap.char_index, snap.object_id,
            session_id, spell::FOCUS, direct,
        );
        true
    } else {
        false
    }
}

/// C# `HumanObject.RangeAttack` 目标有效性（`HumanObject.cs:2844-2848`）：
/// 非「精准（MentalState=1）」模式下目标格必须可飞行到达（`CanFly`）。
pub(crate) fn ranged_target_reachable(
    guard: &RuntimeState,
    session_id: u64,
    px: i32,
    py: i32,
    tx: i32,
    ty: i32,
) -> bool {
    let mental = guard.player_skills.get(&session_id).map(|s| s.mental_state).unwrap_or(0);
    mental == 1 || can_fly(guard, px, py, tx, ty)
}

/// 取角色当前冥想术等级（没有冥想术技能返回 0，用于元素球相关判定）。
/// C# `HumanObject.GetRangeAttackPower(min, max, range)`（`MapObject.cs:262`）。
pub(crate) fn range_attack_power(
    guard: &mut RuntimeState,
    min: i32,
    max: i32,
    luck: i32,
    range: i32,
) -> i32 {
    let x = ((min.max(0) as f32 / world::MAX_ATTACK_RANGE as f32)
        * (world::MAX_ATTACK_RANGE - range) as f32).floor() as i32;
    get_attack_power(guard, min - x, max, luck)
}

/// C# `HumanObject.ApplyArcherState(damage)`（`HumanObject.cs:5558-5578`）：
/// 有 `MentalState` 技能则 `LevelMagic(MentalState)`；按 `MentalState`（0 强攻/1 精准/2 群攻）
/// 与 `MentalStateLvl` 扣减伤害百分比。
pub(crate) fn apply_archer_state(
    guard: &mut RuntimeState,
    account: &str,
    char_index: i32,
    object_id: u32,
    session_id: u64,
    damage: i32,
    direct: &mut Vec<(u64, ServerMessage)>,
) -> i32 {
    let has_mental = guard.accounts.get(account)
        .and_then(|a| a.characters.iter().find(|c| c.index == char_index))
        .map(|c| c.magics.iter().any(|m| m.spell == spell::MENTAL_STATE))
        .unwrap_or(false);
    if has_mental {
        grant_level(guard, account, char_index, object_id, session_id, spell::MENTAL_STATE, direct);
    }
    let state = guard.player_skills.get(&session_id).map(|s| s.mental_state).unwrap_or(0);
    let lvl = guard.accounts.get(account)
        .and_then(|a| a.characters.iter().find(|c| c.index == char_index))
        .and_then(|c| c.magics.iter().find(|m| m.spell == spell::MENTAL_STATE))
        .map(|m| m.level as i32)
        .unwrap_or(0);
    let penalty = match state {
        1 => 55 + lvl * 5,
        2 => 80,
        _ => 100,
    };
    (damage * penalty) / 100
}

/// 弓手施法者 `Stats[Stat.PoisonAttack]`。
fn caster_poison_attack(guard: &RuntimeState, session_id: u64) -> i32 {
    guard.sessions.get(&session_id)
        .and_then(|s| {
            let account = s.account.clone()?;
            let index = s.char_index?;
            let c = guard.accounts.get(&account)?.characters.iter().find(|c| c.index == index)?;
            Some(guard.derived_stats(c).poison_attack)
        })
        .unwrap_or(0)
}

/// 立刻施放的近战/范围技能用的 `PendingMagic` 攻击者上下文。
fn push_pending(
    guard: &mut RuntimeState,
    snap: &CasterSnapshot,
    spell: u8,
    level: u8,
    kind: PendingMagicKind,
    due_ms: u64,
) {
    guard.pending_magic.push(PendingMagic {
        due_ms,
        map: snap.map.clone(),
        caster_session: snap.session_id,
        caster_account: snap.account.clone(),
        caster_index: snap.char_index,
        caster_object_id: snap.object_id,
        spell,
        level,
        kind,
    });
}

fn direct_attacker(snap: &CasterSnapshot, spell: u8, level: u8) -> PendingMagic {
    PendingMagic {
        due_ms: 0,
        map: snap.map.clone(),
        caster_session: snap.session_id,
        caster_account: snap.account.clone(),
        caster_index: snap.char_index,
        caster_object_id: snap.object_id,
        spell,
        level,
        kind: PendingMagicKind::SingleDamage {
            target: MagicTargetRef::Player(snap.session_id),
            target_x: snap.x,
            target_y: snap.y,
            damage: 0,
        },
    }
}

/// 立刻结算一次 `Attacked`（供 BladeAvalanche / ShoulderDash / FlashDash 等同步技能复用）。
#[allow(clippy::too_many_arguments)]
fn direct_hit(
    guard: &mut RuntimeState,
    snap: &CasterSnapshot,
    spell: u8,
    level: u8,
    target: MagicTargetRef,
    damage: i32,
    defence: DefenceKind,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
    logs: &mut Vec<String>,
) -> i32 {
    let pending = direct_attacker(snap, spell, level);
    let Some((_, tx, ty)) = target_position(guard, target) else { return 0 };
    apply_magic_damage_target_with(
        guard, &pending, target, tx, ty, damage, defence, direct, broadcast, logs,
    )
}

/// 某格上是否有存活的可阻挡对象（玩家/怪物）。
fn cell_has_blocking(guard: &RuntimeState, x: i32, y: i32) -> bool {
    for target in cell_targets(guard, x, y) {
        match target {
            MagicTargetRef::Monster(id) => {
                if guard.world.monsters.get(&id).map(|m| m.hp > 0).unwrap_or(false) {
                    return true;
                }
            }
            MagicTargetRef::Player(sid) => {
                if get_character(guard, sid).map(|c| !c.dead).unwrap_or(false) {
                    return true;
                }
            }
        }
    }
    false
}

/// 固定位置生成宠物（`front` 非法时落在 `fallback`），返回新对象 ID。
fn spawn_pet_at(
    guard: &mut RuntimeState,
    session_id: u64,
    mut pet: Monster,
    front: (i32, i32),
    fallback: (i32, i32),
    broadcast: &mut Vec<ServerMessage>,
) -> u32 {
    let (sx, sy) = if cell_valid(guard, front.0, front.1) { front } else { fallback };
    pet.x = sx;
    pet.y = sy;
    pet.is_pet = true;
    pet.owner_session = Some(session_id);
    pet.wake_at = Instant::now() + std::time::Duration::from_millis(1000);
    pet.enter_seq = guard.alloc_enter_seq();
    let oid = guard.world.next_object_id;
    guard.world.next_object_id += 1;
    pet.object_id = oid;
    broadcast.push(world::monster_packet(&pet));
    guard.world.monsters.insert(oid, pet);
    guard.world.occupancy_add(sx, sy);
    oid
}

fn character_mut_by_session(
    guard: &mut RuntimeState,
    session_id: u64,
) -> Option<&mut Character> {
    let (account, index) = {
        let session = guard.sessions.get(&session_id)?;
        (session.account.clone()?, session.char_index?)
    };
    character_mut(guard, &account, index)
}

/// C# `MapObject.GetArmour(DefenceType.MAC)` 的独立辅助（保留给单元测试与旧语义对照）。
#[allow(dead_code)]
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

/// C# `DefenceType`（`Shared/Enums.cs`）：`Attacked` 的防御类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DefenceKind {
    /// `DefenceType.ACAgility`：敏捷闪避 + AC 防御。
    #[allow(dead_code)]
    AcAgility,
    /// `DefenceType.AC`：仅 AC 防御。
    Ac,
    /// `DefenceType.MACAgility`：魔法躲避 + 敏捷闪避 + MAC 防御。
    #[allow(dead_code)]
    MacAgility,
    /// `DefenceType.MAC`：魔法躲避 + MAC 防御。
    Mac,
    /// `DefenceType.Agility`：仅敏捷闪避，无护甲。
    Agility,
    /// `DefenceType.None`：无闪避、无护甲。
    None,
}

/// C# `MapObject.GetArmour(type, attacker, out hit)`（`MapObject.cs:476-523`）对怪物目标：
/// 返回 `Some(armour)`；`None` 表示 Miss（调用方广播 `DamageIndicator{kind=1}`）。
fn get_armour_monster(
    guard: &mut RuntimeState,
    monster_id: u32,
    defence: DefenceKind,
    attacker_accuracy: i32,
) -> Option<i32> {
    let (agility, magic_resist, min_ac, max_ac, min_mac, max_mac) = {
        let monster = guard.world.monsters.get(&monster_id)?;
        let info = guard.entities.monsters.get(&monster.info_id);
        (
            info.map(|i| i.agility).unwrap_or(0),
            monster.magic_resist,
            monster.min_ac, monster.max_ac, monster.min_mac, monster.max_mac,
        )
    };
    let dodge = |guard: &mut RuntimeState| next_int(guard, agility.max(0) + 1) > attacker_accuracy;
    let resist = |guard: &mut RuntimeState| {
        let weight = guard.magic_resist_weight.max(1);
        next_int(guard, weight) < magic_resist
    };
    match defence {
        DefenceKind::AcAgility => {
            if dodge(guard) { return None; }
            Some(get_defence_power(guard, min_ac, max_ac))
        }
        DefenceKind::Ac => Some(get_defence_power(guard, min_ac, max_ac)),
        DefenceKind::MacAgility => {
            // C# 两项判定都会消耗一次随机数（无短路返回）。
            let res = resist(guard);
            let dod = dodge(guard);
            if res || dod { return None; }
            Some(get_defence_power(guard, min_mac, max_mac))
        }
        DefenceKind::Mac => {
            if resist(guard) { return None; }
            Some(get_defence_power(guard, min_mac, max_mac))
        }
        DefenceKind::Agility => {
            if dodge(guard) { return None; }
            Some(0)
        }
        DefenceKind::None => Some(0),
    }
}

/// 玩家目标的 C# `GetArmour`（属性取自 `derived_stats`）。
fn get_armour_player(
    guard: &mut RuntimeState,
    stats: &CharacterDerived,
    defence: DefenceKind,
    attacker_accuracy: i32,
) -> Option<i32> {
    let agility = stats.agility;
    let magic_resist = stats.magic_resist;
    let dodge = |guard: &mut RuntimeState| next_int(guard, agility.max(0) + 1) > attacker_accuracy;
    let resist = |guard: &mut RuntimeState| {
        let weight = guard.magic_resist_weight.max(1);
        next_int(guard, weight) < magic_resist
    };
    match defence {
        DefenceKind::AcAgility => {
            if dodge(guard) { return None; }
            Some(get_defence_power(guard, stats.min_ac, stats.max_ac))
        }
        DefenceKind::Ac => Some(get_defence_power(guard, stats.min_ac, stats.max_ac)),
        DefenceKind::MacAgility => {
            let res = resist(guard);
            let dod = dodge(guard);
            if res || dod { return None; }
            Some(get_defence_power(guard, stats.min_mac, stats.max_mac))
        }
        DefenceKind::Mac => {
            if resist(guard) { return None; }
            Some(get_defence_power(guard, stats.min_mac, stats.max_mac))
        }
        DefenceKind::Agility => {
            if dodge(guard) { return None; }
            Some(0)
        }
        DefenceKind::None => Some(0),
    }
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

/// 旧 MAC 调用点的兼容包装：`Attacked(this, damage, DefenceType.MAC, false)`。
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
    apply_magic_damage_monster_with(
        guard, pending, monster_id, target_x, target_y, damage, DefenceKind::Mac,
        direct, broadcast, logs,
    )
}

/// `target.Attacked(this, damage, defence, false)` → `MonsterObject.Attacked`。
/// 返回实际伤害（`damage - armour`，0 表示 Miss/被吸收）。
#[allow(clippy::too_many_arguments)]
fn apply_magic_damage_monster_with(
    guard: &mut RuntimeState,
    pending: &PendingMagic,
    monster_id: u32,
    target_x: i32,
    target_y: i32,
    damage: i32,
    defence: DefenceKind,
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

    // GetArmour(defence)：按 C# 类型做闪避/魔法躲避与 AC/MAC 防御；红毒/麻痹按 C# 乘 ArmourRate/DamageRate。
    let Some(armour) = get_armour_monster(guard, monster_id, defence, caster_stats.accuracy) else {
        broadcast.push(ServerMessage::DamageIndicator { damage: 0, kind: 1, object_id: monster_id });
        return 0;
    };
    let (armour_rate, damage_rate) = guard.world.monsters.get(&monster_id)
        .map(|m| (monster_armour_rate(&m.poisons), monster_damage_rate(&m.poisons)))
        .unwrap_or((1.0, 1.0));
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
    // C# `MonsterObject.Attacked`：每次命中更新 `LastHitter`（死亡时成为 `EXPOwner`，
    // 决定掉落物归属与经验归属）。
    let (name, exp, level, rarity, max_hp, hp_after, dead, exp_owner) = {
        let Some(monster) = guard.world.monsters.get_mut(&monster_id) else { return 0 };
        monster.hp -= dealt;
        monster.exp_owner_session = Some(pending.caster_session);
        (
            monster.name.clone(),
            monster.exp,
            monster.level,
            monster.rarity,
            monster.max_hp,
            monster.hp,
            monster.hp <= 0,
            monster.exp_owner_session,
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
            guard, &name, mx, my, caster_stats.luck, level, rarity,
            exp_owner.or(Some(pending.caster_session)), broadcast,
        );
        crate::items::grant_monster_exp(
            guard, exp_owner.unwrap_or(pending.caster_session), exp, Some(level),
            direct, broadcast);
        logs.push(format!("[技能] 击杀 {name}"));
    } else {
        broadcast.push(ServerMessage::ObjectHealth {
            object_id: monster_id,
            percent: (hp_after * 100 / max_hp.max(1)).clamp(0, 100) as u8,
            expire: 0,
        });
    }
    // C# `MonsterObject.Attacked`（`MonsterObject.cs:2783`）：攻击者命中后收集元素球（冥想术）。
    gather_element(guard, pending.caster_session, direct, broadcast);
    dealt
}

/// `target.Attacked(this, damage, DefenceType.MAC, false)` → `HumanObject.Attacked`（玩家目标）。
#[allow(clippy::too_many_arguments)]
/// C# `HumanObject.Attacked` / `Struck`：玩家实际受击后按 `(damage - armour) * 60ms`
/// 缩短 MagicShield / ElementalBarrier 的剩余时长（`AddBuff(type, this, duration, null)`）。
pub(crate) fn decay_shield_on_hit(
    guard: &mut RuntimeState,
    victim_session: u64,
    damage_after_armour: i32,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
) {
    if damage_after_armour <= 0 {
        return;
    }
    let Some((account, index)) = guard.sessions.get(&victim_session)
        .and_then(|s| s.account.clone().zip(s.char_index))
    else {
        return;
    };
    let shields: Vec<(u8, i64)> = match guard.accounts.get(&account)
        .and_then(|a| a.characters.iter().find(|c| c.index == index))
    {
        Some(c) => c.buffs.iter()
            .filter(|b| b.buff_type == buff_type::MAGIC_SHIELD
                || b.buff_type == buff_type::ELEMENTAL_BARRIER)
            .map(|b| (b.buff_type, b.expire_time_ms))
            .collect(),
        None => return,
    };
    if shields.is_empty() {
        return;
    }
    let caster_name = guard.accounts.get(&account)
        .and_then(|a| a.characters.iter().find(|c| c.index == index))
        .map(|c| c.name.clone())
        .unwrap_or_default();
    let object_id = guard.sessions.get(&victim_session).map(|s| s.object_id).unwrap_or(0);
    for (shield_type, remain) in shields {
        let duration = remain.saturating_sub((damage_after_armour as i64) * 60);
        add_buff_player(
            guard, &account, index, &caster_name, object_id, shield_type,
            duration, Vec::new(), Vec::new(), direct, broadcast,
        );
    }
}

/// 旧 MAC 调用点的兼容包装。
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
    apply_magic_damage_player_with(
        guard, pending, victim_sid, target_x, target_y, damage, DefenceKind::Mac,
        direct, broadcast, logs,
    )
}

fn apply_magic_damage_player_with(
    guard: &mut RuntimeState,
    pending: &PendingMagic,
    victim_sid: u64,
    target_x: i32,
    target_y: i32,
    damage: i32,
    defence: DefenceKind,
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

    // GetArmour(defence)
    let Some(armour) = get_armour_player(guard, &victim_stats, defence, caster_stats.accuracy) else {
        broadcast.push(ServerMessage::DamageIndicator { damage: 0, kind: 1, object_id: victim_oid });
        return 0;
    };
    let armour = (armour as f32 * victim_armour_rate) as i32;
    let damage = (damage as f32 * victim_damage_rate) as i32;
    // C# `HumanObject.cs:7338-7342`：MagicShield/ElementalBarrier 的 DamageReductionPercent
    // 在护甲比较与暴击之前结算。
    let dr = victim_stats.damage_reduction_percent;
    let damage = if dr != 0 { damage - (damage * dr) / 100 } else { damage };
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
    // C# `HumanObject.cs:7257-7266`：每次实际命中缩短魔法盾/元素屏障剩余时长。
    decay_shield_on_hit(guard, victim_sid, dealt, direct, broadcast);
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
        // C# `HumanObject.cs:7303`：玩家受击后 `ActiveBlizzard = false`。
        character.active_blizzard = false;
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
    // C# `HumanObject.Attacked(HumanObject)`：攻击者 `GatherElement()`；受击者尝试 `CounterAttackCast`。
    gather_element(guard, pending.caster_session, direct, broadcast);
    if !died {
        counter_attack_cast(
            guard, victim_sid, MagicTargetRef::Player(pending.caster_session), direct, broadcast,
        );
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
pub(crate) fn process_heal_regen(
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
        let (level, hp, mp, old_heal_amount, old_heal_time, old_vamp_amount, old_vamp_time) = (
            character.level, character.hp, character.mp,
            character.heal_amount, character.heal_time_ms,
            character.vamp_amount, character.vamp_time_ms,
        );
        // C# `HumanObject.ProcessRegen:601-625`：普通药缓冲按 `PotDelay(200ms)` 每跳
        // `5 + Level/10` 平滑转入 healthRegen / manaRegen（`PotHealthAmount`/`PotManaAmount`）。
        let (old_pot_health, old_pot_mana, old_pot_time) = guard.sessions.get(&sid)
            .map(|s| (s.pot_health_amount, s.pot_mana_amount, s.pot_time_ms))
            .unwrap_or((0, 0, 0));
        let mut pot_health = old_pot_health;
        let mut pot_mana = old_pot_mana;
        let mut new_pot_time = old_pot_time;
        let mut mana_regen = 0i32;
        let mut heal_amount = old_heal_amount;
        let mut vamp_amount = old_vamp_amount;
        let mut regen = 0i32;
        let mut new_heal_time = old_heal_time;
        let mut new_vamp_time = old_vamp_time;
        if now > old_pot_time {
            new_pot_time = now + POT_DELAY;
            let per_tick = 5 + (level as i32 / 10);
            if pot_health as i32 > per_tick {
                regen += per_tick;
                pot_health -= per_tick as u16;
            } else {
                regen += pot_health as i32;
                pot_health = 0;
            }
            if pot_mana as i32 > per_tick {
                mana_regen += per_tick;
                pot_mana -= per_tick as u16;
            } else {
                mana_regen += pot_mana as i32;
                pot_mana = 0;
            }
        }
        if now > old_heal_time {
            new_heal_time = now + HEAL_DELAY;
            let inc = (level as i32 / 10) + (heal_amount as i32 / 10);
            if heal_amount as i32 > 5 + inc {
                // C# `healthRegen += ...`：多来源（药效缓冲/治疗/吸血）累加而非覆盖。
                regen += 5 + inc;
                heal_amount = heal_amount.saturating_sub((5 + inc).min(u16::MAX as i32) as u16);
            } else {
                regen += heal_amount as i32;
                heal_amount = 0;
            }
        }
        // C# `HumanObject.Process`：`if (Envir.Time > VampTime) { VampTime = Envir.Time + VampDelay;
        //   if (VampAmount > 10) { healthRegen += 10; VampAmount -= 10; } else { healthRegen += VampAmount; VampAmount = 0; } }`
        if now > old_vamp_time {
            new_vamp_time = now + VAMP_DELAY;
            if vamp_amount > 10 {
                regen += 10;
                vamp_amount -= 10;
            } else {
                regen += vamp_amount as i32;
                vamp_amount = 0;
            }
        }
        let new_hp = if regen > 0 { (hp + regen).min(max_hp) } else { hp };
        let max_mp = guard.derived_stats(character).max_mp;
        let new_mp = if mana_regen > 0 { (mp + mana_regen).min(max_mp) } else { mp };
        if new_hp >= max_hp {
            heal_amount = 0;
        }
        if new_heal_time != old_heal_time || heal_amount != old_heal_amount
            || new_vamp_time != old_vamp_time || vamp_amount != old_vamp_amount
            || new_pot_time != old_pot_time || pot_health != old_pot_health
            || pot_mana != old_pot_mana
            || new_hp != hp || new_mp != mp
        {
            if let Some(character) = character_mut(guard, &account, index) {
                character.heal_time_ms = new_heal_time;
                character.heal_amount = heal_amount;
                character.vamp_time_ms = new_vamp_time;
                character.vamp_amount = vamp_amount;
                character.hp = new_hp;
                character.mp = new_mp;
            }
            if let Some(s) = guard.sessions.get_mut(&sid) {
                s.pot_health_amount = pot_health;
                s.pot_mana_amount = pot_mana;
                s.pot_time_ms = new_pot_time;
            }
            if new_hp != hp || new_mp != mp {
                direct.push((sid, ServerMessage::HealthChanged { hp: new_hp, mp: new_mp }));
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
    // 击杀归属（C# `EXPOwner`）与击杀怪物等级：经验入账用（等级差衰减 + 组队分摊）。
    let mut exp_owner_sid = 0u64;
    let mut exp_monster_level = None;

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
                if let Some((mname, exp, dead, exp_owner)) = crate::items::damage_monster(
                    guard, tid, poison_damage, object_id, direction,
                    monster_level, stats.luck, broadcast,
                ) {
                    if dead {
                        total_exp = exp;
                        exp_owner_sid = exp_owner.unwrap_or(snap.session_id);
                        exp_monster_level = Some(monster_level);
                    }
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
                    forced_target_session: None,
                    alive_until_ms: 0,
                    exp_owner_session: None,
                };
                guard.world.monsters.insert(pet_id, pet);
                guard.world.occupancy_add(sx, sy);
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
                    if let Some((mname, exp, dead, exp_owner)) = crate::items::damage_monster(
                        guard, *tid, hit, object_id, direction,
                        monster_level, stats.luck, broadcast,
                    ) {
                        if dead {
                            total_exp = total_exp.saturating_add(exp);
                            exp_owner_sid = exp_owner.unwrap_or(snap.session_id);
                            exp_monster_level = Some(monster_level);
                            killed.push(mname);
                        }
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
        crate::items::grant_monster_exp(
            guard,
            if exp_owner_sid != 0 { exp_owner_sid } else { snap.session_id },
            total_exp, exp_monster_level, direct, broadcast,
        );
    }
    let _ = logs;
    log_line
}


#[cfg(test)]
#[path = "magic_tests.rs"]
mod tests;
