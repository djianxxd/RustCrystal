//! 攻击模式、PK 点、红名/棕名、死亡掉落与回城复活。
//!
//! 严格对照 C# `Crystal` 服务端：
//! - `AttackMode` / `PetMode`：`Shared/Enums.cs:992,1002`
//! - `ChangeAMode` / `ChangePMode`：`MirConnection.cs:2005,2013`
//! - `PlayerObject.IsAttackTarget` / `IsFriendlyTarget`：`PlayerObject.cs:5261,5329`
//! - `PlayerObject.Die` / `RedDeathDrop` / `TownRevive` / `GetNameColour`：
//!   `PlayerObject.cs:642,732,1523,1528`
//! - `HumanObject.DeathDrop` / `Attacked` / `GetArmour`：
//!   `HumanObject.cs:1427,7224,7331`、`MapObject.cs:212,476`
//! - 配置：`Setup.ini [Game] PKDelay / [PKTown] / [DropGold]`，`MapInfo.txt SAFEZONE/NOFIGHT/NODROPPLAYER`

use crate::lock_ext::LockExt;
use crate::net::{push_log, send, send_now, SharedLog, SharedState};
use crate::state::{Character, CharacterItem, RuntimeState, Stage};
use rustcrystal_common::data::{bind_mode, IniConfig, MapInfoEntry};
use rustcrystal_common::protocol::{ObjectItemPacket, ServerMessage};
use std::path::Path;

/// C# `AttackMode`（`Shared/Enums.cs:992`）。
pub mod attack_mode {
    pub const PEACE: u8 = 0;
    pub const GROUP: u8 = 1;
    pub const GUILD: u8 = 2;
    pub const ENEMY_GUILD: u8 = 3;
    pub const RED_BROWN: u8 = 4;
    pub const ALL: u8 = 5;
}

/// C# `PetMode`（`Shared/Enums.cs:1002`）；完整枚举保留，宠物 AI 后续接入。
#[allow(dead_code)]
pub mod pet_mode {
    pub const BOTH: u8 = 0;
    pub const MOVE_ONLY: u8 = 1;
    pub const ATTACK_ONLY: u8 = 2;
    pub const NONE: u8 = 3;
    pub const FOCUS_MASTER_TARGET: u8 = 4;
}

/// `.NET Color.ToArgb()`（`0xAARRGGBB`），与 `S.ColourChanged` / `S.ObjectColourChanged` 一致。
pub mod name_colour {
    pub const RED: u32 = 0xFFFF_0000;
    pub const SADDLE_BROWN: u32 = 0xFF8B_4513;
    pub const YELLOW: u32 = 0xFFFF_FF00;
    pub const WHITE: u32 = 0xFFFF_FFFF;
}

/// C# `Settings.PKDelay`（秒）、`Settings.PKTownMapName/PositionX/Y`、`Settings.DropRange`。
#[derive(Clone, Debug)]
pub struct PkConfig {
    pub pk_delay_ms: u64,
    pub pk_town_map: String,
    pub pk_town_x: i32,
    pub pk_town_y: i32,
    pub drop_range: i32,
}

impl Default for PkConfig {
    fn default() -> Self {
        Self {
            pk_delay_ms: 12_000,
            pk_town_map: "3".to_string(),
            pk_town_x: 848,
            pk_town_y: 677,
            drop_range: 4,
        }
    }
}

impl PkConfig {
    pub fn load(root: &Path) -> Self {
        let mut config = Self::default();
        let Ok(ini) = IniConfig::load(&root.join("Configs").join("Setup.ini")) else {
            return config;
        };
        config.pk_delay_ms = (ini.i32("Game", "PKDelay", 12).max(1) as u64) * 1000;
        config.pk_town_map = ini.get_or("PKTown", "PKTownMapName", &config.pk_town_map).to_string();
        config.pk_town_x = ini.i32("PKTown", "PKTownPositionX", config.pk_town_x);
        config.pk_town_y = ini.i32("PKTown", "PKTownPositionY", config.pk_town_y);
        config.drop_range = ini.i32("Game", "DropRange", config.drop_range).clamp(0, 20);
        config
    }
}

/// 角色当前 `MapInfoEntry`（按地图文件名匹配，C# `CurrentMap.Info`）。
pub fn map_entry<'a>(guard: &'a RuntimeState, map: &str) -> Option<&'a MapInfoEntry> {
    guard.maps.iter().find(|m| m.file == map)
}

/// 是否位于安全区（C# `CurrentMap.GetSafeZone(CurrentLocation) != null`）：
/// `SAFEZONE(size,x,y)` 按 `max(|dx|,|dy|) <= size` 判定。
pub fn in_safe_zone(guard: &RuntimeState, map: &str, x: i32, y: i32) -> bool {
    map_entry(guard, map)
        .map(|m| m.safe_zones.iter().any(|(size, sx, sy)| (x - *sx).abs().max((y - *sy).abs()) <= *size))
        .unwrap_or(false)
}

/// 地图是否禁止战斗（C# `Map.Info.NoFight`）。
pub fn map_no_fight(guard: &RuntimeState, map: &str) -> bool {
    map_entry(guard, map).map(|m| m.no_fight).unwrap_or(false)
}

pub(crate) fn character_of(guard: &RuntimeState, session_id: u64) -> Option<&Character> {
    let session = guard.sessions.get(&session_id)?;
    let account = session.account.as_ref()?;
    guard.accounts.get(account)?
        .characters.iter().find(|c| Some(c.index) == session.char_index)
}

pub(crate) fn character_of_mut(guard: &mut RuntimeState, session_id: u64) -> Option<&mut Character> {
    let session = guard.sessions.get(&session_id)?;
    let account = session.account.clone()?;
    let index = session.char_index?;
    guard.accounts.get_mut(&account)?
        .characters.iter_mut().find(|c| c.index == index)
}

pub(crate) fn same_group(guard: &RuntimeState, a: u64, b: u64) -> bool {
    guard.groups.iter().any(|g| g.contains(&a) && g.contains(&b))
}

fn same_guild(guard: &RuntimeState, a: u64, b: u64) -> bool {
    let name_a = character_of(guard, a).map(|c| c.name.as_str());
    let name_b = character_of(guard, b).map(|c| c.name.as_str());
    match (name_a, name_b) {
        (Some(na), Some(nb)) => guard.guilds.iter().any(|guild| {
            guild.members.iter().any(|m| m.name == na) && guild.members.iter().any(|m| m.name == nb)
        }),
        _ => false,
    }
}

/// C# `PlayerObject.GetNameColour`（`PlayerObject.cs:1528`）。
/// 行会战 / WarZone 分支尚无对应系统，只实现 PK 值、棕名与默认白色。
pub fn name_colour(guard: &RuntimeState, character: &Character) -> u32 {
    if character.pk_points >= 200 {
        return name_colour::RED;
    }
    if guard.time_ms < character.brown_until_ms {
        return name_colour::SADDLE_BROWN;
    }
    if character.pk_points >= 100 {
        return name_colour::YELLOW;
    }
    name_colour::WHITE
}

/// 在线会话当前角色的名字颜色。Rust 精简版 `S.ObjectPlayer` 未携带 C# 的 `NameColour`
/// 字段，因此视野同步时给观察者补发 `S.ObjectColourChanged`，保证红/黄/棕名玩家
/// 进入视野时也显示正确颜色（等价于 C# `ObjectPlayer.Load` 读取 `info.NameColour`）。
pub fn session_name_colour(guard: &RuntimeState, session_id: u64) -> u32 {
    character_of(guard, session_id)
        .map(|c| name_colour(guard, c))
        .unwrap_or(name_colour::WHITE)
}

/// C# `PlayerObject.IsAttackTarget(HumanObject attacker)`（`PlayerObject.cs:5261`）。
pub fn is_attack_target(guard: &RuntimeState, attacker_sid: u64, victim_sid: u64) -> bool {
    if attacker_sid == victim_sid {
        return false;
    }
    let (Some(attacker), Some(victim)) = (character_of(guard, attacker_sid), character_of(guard, victim_sid)) else {
        return false;
    };
    if victim.dead || attacker.dead {
        return false;
    }
    let (Some(a_pos), Some(v_pos)) = (
        crate::world::session_player_pos(guard, attacker_sid),
        crate::world::session_player_pos(guard, victim_sid),
    ) else { return false };
    if a_pos.0 != v_pos.0 || map_no_fight(guard, &v_pos.0) {
        return false;
    }
    if in_safe_zone(guard, &a_pos.0, a_pos.1, a_pos.2)
        || in_safe_zone(guard, &v_pos.0, v_pos.1, v_pos.2)
    {
        return false;
    }
    match attacker.a_mode {
        attack_mode::ALL => true,
        attack_mode::GROUP => !same_group(guard, attacker_sid, victim_sid),
        attack_mode::GUILD => !same_guild(guard, attacker_sid, victim_sid),
        // C#：`MyGuild != null && MyGuild.IsEnemy(attacker.MyGuild)`（ victim 行会在战）。
        attack_mode::ENEMY_GUILD => {
            let victim_gi = crate::social::session_guild_index(guard, victim_sid);
            let attacker_gi = crate::social::session_guild_index(guard, attacker_sid);
            matches!((victim_gi, attacker_gi),
                (Some(v), Some(a)) if v != a && guard.guild_at_war(v, a))
        }
        attack_mode::PEACE => false,
        attack_mode::RED_BROWN => victim.pk_points >= 200 || guard.time_ms < victim.brown_until_ms,
        _ => true,
    }
}

/// C# `PlayerObject.IsFriendlyTarget(HumanObject ally)`（`PlayerObject.cs:5329`）。
pub fn is_friendly_target(guard: &RuntimeState, target_sid: u64, ally_sid: u64) -> bool {
    if target_sid == ally_sid {
        return true;
    }
    let (Some(target), Some(ally)) = (character_of(guard, target_sid), character_of(guard, ally_sid)) else {
        return false;
    };
    match ally.a_mode {
        attack_mode::GROUP => same_group(guard, target_sid, ally_sid),
        attack_mode::RED_BROWN => target.pk_points < 200 && guard.time_ms > target.brown_until_ms,
        attack_mode::GUILD => same_guild(guard, target_sid, ally_sid),
        // C#：`MyGuild != null && !MyGuild.IsEnemy(ally.MyGuild)`（目标行会在且未与施法者行会开战）。
        attack_mode::ENEMY_GUILD => {
            let target_gi = crate::social::session_guild_index(guard, target_sid);
            let ally_gi = crate::social::session_guild_index(guard, ally_sid);
            match (target_gi, ally_gi) {
                (Some(t), Some(a)) => t == a || !guard.guild_at_war(t, a),
                // C# `MyGuild.IsEnemy(null)` 恒 false → 无行会一方视为友方。
                (Some(_), None) => true,
                _ => false,
            }
        }
        attack_mode::ALL => false,
        attack_mode::PEACE => true,
        _ => true,
    }
}

/// 若名字颜色变化，则给自己 `S.ColourChanged` 并广播 `S.ObjectColourChanged`（C# `UpdateNameColour`）。
pub fn sync_name_colour(
    guard: &mut RuntimeState,
    session_id: u64,
    old_colour: u32,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
) {
    let Some(character) = character_of(guard, session_id) else { return };
    let new_colour = name_colour(guard, character);
    if new_colour == old_colour {
        return;
    }
    let Some(object_id) = guard.sessions.get(&session_id).map(|s| s.object_id) else { return };
    direct.push((session_id, ServerMessage::ColourChanged { name_colour: new_colour }));
    broadcast.push(ServerMessage::ObjectColourChanged { object_id, name_colour: new_colour });
}

/// C# `HumanObject.Attacked(HumanObject)` 的 `LastHitter` 与棕名设置（`HumanObject.cs:7331`）。
/// 返回攻击者旧名字颜色（供攻击者调用 `sync_name_colour`）。
pub fn on_player_hit(
    guard: &mut RuntimeState,
    attacker_sid: u64,
    victim_sid: u64,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
) -> Option<u32> {
    let attacker_oid = guard.sessions.get(&attacker_sid).map(|s| s.object_id).unwrap_or(0);
    let victim_oid = guard.sessions.get(&victim_sid).map(|s| s.object_id).unwrap_or(0);
    let now = guard.time_ms;
    if let Some(victim) = character_of_mut(guard, victim_sid) {
        victim.last_hitter = attacker_oid;
        victim.last_hit_at_ms = now + 10_000; // C# LastHitTime = Envir.Time + 10000
    }
    let old_colour = character_of(guard, attacker_sid).map(|c| name_colour(guard, c));
    let brown = {
        let victim = character_of(guard, victim_sid);
        victim.map(|v| now > v.brown_until_ms && v.pk_points < 200).unwrap_or(false)
    };
    if brown {
        if let Some(attacker) = character_of_mut(guard, attacker_sid) {
            attacker.brown_until_ms = now + 60_000; // C# Settings.Minute
        }
    }
    direct.push((victim_sid, ServerMessage::Struck { attacker_id: attacker_oid }));
    broadcast.push(ServerMessage::ObjectStruck {
        object_id: victim_oid,
        attacker_id: attacker_oid,
        x: character_of(guard, victim_sid).map(|c| c.x).unwrap_or(0),
        y: character_of(guard, victim_sid).map(|c| c.y).unwrap_or(0),
        direction: character_of(guard, victim_sid).map(|c| c.direction).unwrap_or(0),
    });
    old_colour
}

/// C# `MapObject.Process` 的 PK 点衰减与 `LastHitter` 超时（`MapObject.cs:212`）。
pub fn process_pk_timers(
    guard: &mut RuntimeState,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
) {
    let now = guard.time_ms;
    let delay = guard.pk_config.pk_delay_ms;
    let sessions: Vec<u64> = guard.sessions.values()
        .filter(|s| s.stage == Stage::Game)
        .map(|s| s.id)
        .collect();
    for sid in sessions {
        let old_colour = character_of(guard, sid).map(|c| name_colour(guard, c));
        let changed = {
            if let Some(c) = character_of_mut(guard, sid) {
                let mut changed = false;
                if c.pk_points > 0 && now >= c.pk_point_at_ms.saturating_add(delay) {
                    c.pk_points -= 1;
                    c.pk_point_at_ms = now;
                    changed = true;
                }
                if c.last_hitter != 0 && now >= c.last_hit_at_ms {
                    c.last_hitter = 0;
                }
                changed
            } else { false }
        };
        if changed {
            sync_name_colour(guard, sid, old_colour.unwrap_or(name_colour::WHITE), direct, broadcast);
        }
    }
}

/// C# `Envir.RandomomRange(count, rate)`（`Envir.cs:6104`）：做 `count` 次 `1/rate` 独立试验。
pub fn randomom_range(guard: &mut RuntimeState, count: i32, rate: i32) -> i32 {
    let rate = rate.max(1);
    let mut hits = 0;
    for _ in 0..count.max(0) {
        if (guard.rand() as i32 % rate) == 0 {
            hits += 1;
        }
    }
    hits
}

/// 计算死亡时某个堆叠格子应掉落的物品数量（C# `DeathDrop`/`RedDeathDrop` 的 `percent` 公式）。
pub fn death_drop_count(guard: &mut RuntimeState, count: u16, red: bool, equipment: bool) -> u16 {
    if count <= 1 {
        return 0;
    }
    let (times, rate) = if red && equipment {
        (10, 4) // RedDeathDrop 装备：RandomomRange(10, 4)
    } else if !red && equipment {
        (10, 8) // DeathDrop 装备：RandomomRange(10, 8)
    } else if red {
        return count; // RedDeathDrop 背包：整格掉落
    } else {
        (10, 8) // DeathDrop 背包：RandomomRange(10, 8)
    };
    let percent = randomom_range(guard, times, rate);
    let dropped = ((count as f32 / 10.0) * percent as f32).ceil() as u16;
    dropped.min(count)
}

/// 生成一件地面掉落物并广播（对应 C# `UserItem.Drop(Settings.DropRange)`）。
pub fn drop_character_item(
    guard: &mut RuntimeState,
    mut item: CharacterItem,
    x: i32,
    y: i32,
    range: i32,
    broadcast: &mut Vec<ServerMessage>,
) {
    if item.count == 0 {
        return;
    }
    let nx = x + (guard.rand() as i32 % (range * 2 + 1).max(1)) - range;
    let ny = y + (guard.rand() as i32 % (range * 2 + 1).max(1)) - range;
    let object_id = guard.world.next_object_id;
    guard.world.next_object_id += 1;
    let view = crate::items::item_view(guard, &item);
    item.unique_id = guard.next_item_id();
    guard.world.ground_items.insert(object_id, crate::state::GroundItem {
        object_id,
        item,
        name: view.name.clone(),
        image: view.image,
        grade: view.grade,
        x: nx,
        y: ny,
        from_monster: false,
        is_gold: false,
        gold_amount: 0,
        // C# `ItemObject(deathDrop: true)`：死亡掉落无归属（留给死者跑回来捡），
        // `PlayerDiedItemTimeOut(120)` 分钟消失（普通丢弃为 30 分钟）。
        owner_session: None, owner_until_ms: 0,
        expire_time_ms: guard.time_ms + crate::state::PLAYER_DIED_ITEM_TIME_OUT_MS,
    });
    broadcast.push(ServerMessage::ObjectItem(ObjectItemPacket {
        object_id,
        name: view.name.clone(),
        name_colour: -1,
        x: nx,
        y: ny,
        image: view.image,
        grade: view.grade,
        from_monster: false,
    }));
}

/// C# `HumanObject.DeathDrop` / `PlayerObject.RedDeathDrop`（`HumanObject.cs:1427`、`PlayerObject.cs:732`）。
/// 已按 `BindMode.DontDeathdrop` / `BreakOnDeath` 与 `WeddingRing` 保护；租赁/封印尚未建模。
pub fn death_drop(
    guard: &mut RuntimeState,
    victim_sid: u64,
    red: bool,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
) {
    let Some((map, x, y, mut equipment, mut inventory)) = character_of(guard, victim_sid).map(|c| {
        (c.map.clone(), c.x, c.y, c.equipment.clone(), c.inventory.clone())
    }) else { return };
    if map_entry(guard, &map).map(|m| m.no_drop_player).unwrap_or(false) {
        return;
    }
    let range = guard.pk_config.drop_range;
    let mut delete_items: Vec<(u64, u16)> = Vec::new();

    for slot in equipment.iter_mut() {
        let Some(item) = slot.as_mut() else { continue };
        // C# PlayerObject.cs:743 / 753：死亡不掉落、婚戒保护、死亡破碎。
        let bind = guard.entities.items.get(&item.item_index).map(|i| i.bind).unwrap_or(0);
        if (bind & bind_mode::DONT_DEATHDROP) != 0 || item.wedding_ring != -1 {
            continue;
        }
        if (bind & bind_mode::BREAK_ON_DEATH) != 0 {
            delete_items.push((item.unique_id, item.count));
            *slot = None;
            continue;
        }
        if item.count > 1 {
            let drop = death_drop_count(guard, item.count, red, true);
            if drop == 0 {
                continue;
            }
            let mut dropped = item.clone();
            dropped.count = drop;
            drop_character_item(guard, dropped, x, y, range, broadcast);
            item.count -= drop;
            delete_items.push((item.unique_id, drop));
            if item.count == 0 {
                *slot = None;
            }
        } else {
            let hit = if red { (guard.rand() as i32 % 10) == 0 } else { (guard.rand() as i32 % 30) == 0 };
            if hit {
                drop_character_item(guard, item.clone(), x, y, range, broadcast);
                delete_items.push((item.unique_id, item.count));
                *slot = None;
            }
        }
    }

    for slot in inventory.iter_mut() {
        let Some(item) = slot.as_mut() else { continue };
        let bind = guard.entities.items.get(&item.item_index).map(|i| i.bind).unwrap_or(0);
        if (bind & bind_mode::DONT_DEATHDROP) != 0 || item.wedding_ring != -1 {
            continue;
        }
        if (bind & bind_mode::BREAK_ON_DEATH) != 0 {
            delete_items.push((item.unique_id, item.count));
            *slot = None;
            continue;
        }
        if item.count > 1 {
            let drop = death_drop_count(guard, item.count, red, false);
            if drop == 0 {
                continue;
            }
            let mut dropped = item.clone();
            dropped.count = drop;
            drop_character_item(guard, dropped, x, y, range, broadcast);
            item.count -= drop;
            delete_items.push((item.unique_id, drop));
            if item.count == 0 {
                *slot = None;
            }
        } else if red || (guard.rand() as i32 % 10) == 0 {
            drop_character_item(guard, item.clone(), x, y, range, broadcast);
            delete_items.push((item.unique_id, item.count));
            *slot = None;
        }
    }

    if let Some(character) = character_of_mut(guard, victim_sid) {
        character.equipment = equipment;
        character.inventory = inventory;
    }
    for (unique_id, count) in delete_items {
        direct.push((victim_sid, ServerMessage::DeleteItem { unique_id, count }));
    }
}

/// C# `PlayerObject.Die`（`PlayerObject.cs:642`）：PK 结算 + 掉落 + `S.Death` + `S.ObjectDied`。
pub fn handle_player_death(
    guard: &mut RuntimeState,
    victim_sid: u64,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
    logs: &mut Vec<String>,
) {
    let (victim_name, x, y, direction, victim_oid, last_hitter, last_hit_valid) = {
        let Some(c) = character_of(guard, victim_sid) else { return };
        let oid = guard.sessions.get(&victim_sid).map(|s| s.object_id).unwrap_or(0);
        (c.name.clone(), c.x, c.y, c.direction, oid, c.last_hitter, guard.time_ms < c.last_hit_at_ms)
    };
    let old_colour = character_of(guard, victim_sid).map(|c| name_colour(guard, c));

    // 击杀者的 PK 点结算（C# PlayerObject.Die:662..687）。
    if last_hit_valid && last_hitter != 0 {
        let killer_sid = guard.sessions.values()
            .find(|s| s.object_id == last_hitter && s.stage == Stage::Game)
            .map(|s| s.id);
        if let Some(killer_sid) = killer_sid {
            let killer_old_colour = character_of(guard, killer_sid).map(|c| name_colour(guard, c));
            let protected = {
                let v = character_of(guard, victim_sid);
                v.map(|c| guard.time_ms <= c.brown_until_ms || c.pk_points >= 200).unwrap_or(true)
            };
            if !protected {
                // C# `PlayerObject.Die:667`：`if (AtWar(hitter) || WarZone)` →
                // 行会战双方（或 FIGHT 战争区地图）击杀受法律保护，不加 PK 点。
                let war_exempt = {
                    let victim_map = character_of(guard, victim_sid)
                        .map(|c| c.map.clone()).unwrap_or_default();
                    let map_fight = map_entry(guard, &victim_map).map(|m| m.fight).unwrap_or(false);
                    let killer_gi = crate::social::session_guild_index(guard, killer_sid);
                    let victim_gi = crate::social::session_guild_index(guard, victim_sid);
                    map_fight || matches!((killer_gi, victim_gi),
                        (Some(a), Some(b)) if a != b && guard.guild_at_war(a, b))
                };
                if war_exempt {
                    let text = guard.text("ProtectedByLaw");
                    let text = if text == "ProtectedByLaw" {
                        "你受法律保护。".to_string()
                    } else {
                        text
                    };
                    direct.push((killer_sid, ServerMessage::Chat {
                        message: text, chat_type: 1,
                    }));
                } else {
                    let now = guard.time_ms;
                    if let Some(killer) = character_of_mut(guard, killer_sid) {
                        killer.pk_points = killer.pk_points.saturating_add(100);
                        killer.pk_point_at_ms = now;
                    }
                    // C# `Die:679-686`：击杀时 1/4 概率武器诅咒（`AddedStats[Stat.Luck]--`，
                    // 下限 `Settings.MaxLuck * -1 = -10`）并刷新武器实例。
                    let curse_roll = guard.rand() % 4;
                    let cursed_weapon = match character_of_mut(guard, killer_sid) {
                        Some(killer) => match killer.equipment[0].as_mut() {
                            Some(w) if w.added_stat(rustcrystal_common::data::stat::LUCK) > -10
                                && curse_roll == 0 => {
                                w.add_stat(rustcrystal_common::data::stat::LUCK, -1);
                                Some(w.unique_id)
                            }
                            _ => None,
                        },
                        None => None,
                    };
                    if let Some(uid) = cursed_weapon {
                        let text = guard.text("WeaponHasBeenCursed");
                        let text = if text == "WeaponHasBeenCursed" {
                            "你的武器被诅咒了。".to_string()
                        } else {
                            text
                        };
                        direct.push((killer_sid, ServerMessage::Chat { message: text, chat_type: 1 }));
                        if let Some(w) = character_of(guard, killer_sid)
                            .and_then(|c| c.equipment[0].as_ref())
                            .filter(|w| w.unique_id == uid)
                        {
                            let slots_len = guard.entities.items.get(&w.item_index)
                                .map(|i| i.slots as usize).unwrap_or(0);
                            direct.push((killer_sid, ServerMessage::RefreshItem {
                                item: crate::items::item_view(guard, w), slots_len,
                            }));
                        }
                    }
                    let killer_name = character_of(guard, killer_sid).map(|c| c.name.clone()).unwrap_or_default();
                    direct.push((killer_sid, ServerMessage::Chat {
                        message: format!("你杀了 {victim_name}"), chat_type: 1,
                    }));
                    direct.push((victim_sid, ServerMessage::Chat {
                        message: format!("你被 {killer_name} 杀死"), chat_type: 1,
                    }));
                    logs.push(format!("[PK] {killer_name} 击杀了 {victim_name}（PK +100）"));
                    sync_name_colour(guard, killer_sid, killer_old_colour.unwrap_or(name_colour::WHITE), direct, broadcast);
                }
            }
        }
    }

    let red = character_of(guard, victim_sid).map(|c| c.pk_points > 200).unwrap_or(false);
    let in_safe = in_safe_zone(guard, &character_of(guard, victim_sid).map(|c| c.map.clone()).unwrap_or_default(), x, y);
    if !in_safe {
        death_drop(guard, victim_sid, red, direct, broadcast);
    }

    let now = guard.time_ms;
    if let Some(character) = character_of_mut(guard, victim_sid) {
        character.hp = 0;
        character.dead = true;
        character.brown_until_ms = now;
        character.last_hitter = 0;
    }
    direct.push((victim_sid, ServerMessage::Death { x, y, direction }));
    broadcast.push(ServerMessage::ObjectDied {
        object_id: victim_oid, x, y, direction, kind: 0,
    });
    sync_name_colour(guard, victim_sid, old_colour.unwrap_or(name_colour::WHITE), direct, broadcast);
}

/// C# `MirConnection.ChangeAMode`（`MirConnection.cs:2005`）。
pub fn change_a_mode(state: &SharedState, session_id: u64, mode: u8) {
    if mode > attack_mode::ALL {
        return;
    }
    {
        let mut guard = state.lock_recover();
        if let Some(character) = character_of_mut(&mut guard, session_id) {
            character.a_mode = mode;
        } else { return; }
        guard.save_session(session_id);
    }
    send(state, session_id, ServerMessage::ChangeAMode { mode });
}

/// C# `MirConnection.ChangePMode`（`MirConnection.cs:2013`）。
pub fn change_p_mode(state: &SharedState, session_id: u64, mode: u8) {
    if mode > pet_mode::FOCUS_MASTER_TARGET {
        return;
    }
    {
        let mut guard = state.lock_recover();
        if let Some(character) = character_of_mut(&mut guard, session_id) {
            character.p_mode = mode;
        } else { return; }
        guard.save_session(session_id);
    }
    send(state, session_id, ServerMessage::ChangePMode { mode });
}

/// C# `PlayerObject.TownRevive`（`PlayerObject.cs:1523`）：
/// 红名（PK >= 200）传送到 `[PKTown]`，否则回绑定点；满血满蓝、发 `MapChanged`/`Revived`/`ObjectRevived`。
pub fn town_revive(state: &SharedState, logs: &SharedLog, maps: std::sync::Arc<Vec<MapInfoEntry>>, session_id: u64) {
    let (target_map, tx, ty, object_id, dead) = {
        let mut guard = state.lock_recover();
        let Some(character) = character_of(&guard, session_id) else { return };
        if !character.dead {
            return;
        }
        let pk_town = character.pk_points >= 200;
        let (map, x, y) = if pk_town {
            (guard.pk_config.pk_town_map.clone(), guard.pk_config.pk_town_x, guard.pk_config.pk_town_y)
        } else if !character.bind_map.is_empty() && (character.bind_x != 0 || character.bind_y != 0) {
            (character.bind_map.clone(), character.bind_x, character.bind_y)
        } else {
            (guard.start_map.clone(), guard.start_pos.0, guard.start_pos.1)
        };
        let valid = guard.grid_for_map(&map).map(|g| g.is_walkable(x, y)).unwrap_or(false);
        let (map, x, y) = if valid {
            (map, x, y)
        } else if pk_town {
            // 找不到 PK 监狱时回绑定点（C# TownRevive 的 temp == null 分支）。
            let c = character_of(&guard, session_id).unwrap();
            (c.bind_map.clone(), c.bind_x, c.bind_y)
        } else {
            (guard.start_map.clone(), guard.start_pos.0, guard.start_pos.1)
        };
        let object_id = guard.sessions.get(&session_id).map(|s| s.object_id).unwrap_or(0);
        (map, x, y, object_id, true)
    };
    if !dead {
        return;
    }
    {
        let mut guard = state.lock_recover();
        let full = character_of(&guard, session_id)
            .map(|c| {
                let d = guard.derived_stats(c);
                (d.max_hp, d.max_mp)
            });
        if let (Some((max_hp, max_mp)), Some(character)) =
            (full, character_of_mut(&mut guard, session_id))
        {
            character.dead = false;
            character.hp = max_hp;
            character.mp = max_mp;
            character.last_hitter = 0;
        }
    }
    if !crate::net::teleport_player(state, logs, maps, session_id, &target_map, tx, ty) {
        return;
    }
    {
        let mut guard = state.lock_recover();
        let (hp, mp) = character_of(&guard, session_id)
            .map(|c| (c.hp, c.mp)).unwrap_or((0, 0));
        send_now(&mut guard, session_id, ServerMessage::Revived);
        crate::world::broadcast_locked(&mut guard, vec![ServerMessage::ObjectRevived {
            object_id, effect: true,
        }], Some(session_id));
        send_now(&mut guard, session_id, ServerMessage::HealthChanged { hp, mp });
    }
    push_log(logs, format!("[复活] 玩家在 {target_map}({tx},{ty}) 复活"));
}

/// `C.AcceptReincarnation`（`MirConnection.cs:2519-2533`）：等待复生的玩家若其
/// `ReincarnationHost` 的 `ReincarnationReady` 为真，则以 `Stats[HP] / 2` 原地复活
/// 并清空 `ReincarnationHost`；否则提示复活失败。
pub fn accept_reincarnation(
    state: &SharedState,
    logs: &SharedLog,
    maps: std::sync::Arc<Vec<MapInfoEntry>>,
    session_id: u64,
) {
    let (map, x, y) = {
        let mut guard = state.lock_recover();
        if guard.sessions.get(&session_id).map(|s| s.stage) != Some(Stage::Game) {
            return;
        }
        let host_ready = character_of(&guard, session_id)
            .and_then(|c| c.reincarnation_host)
            .and_then(|host_sid| character_of(&guard, host_sid))
            .map(|host| host.reincarnation_ready)
            .unwrap_or(false);
        if !host_ready {
            send_now(&mut guard, session_id, ServerMessage::Chat {
                message: "复活失败".to_string(),
                chat_type: 1,
            });
            return;
        }
        let max_hp = character_of(&guard, session_id)
            .map(|c| guard.derived_stats(c).max_hp)
            .unwrap_or(1);
        let Some(character) = character_of_mut(&mut guard, session_id) else { return };
        if !character.dead {
            // C# `HumanObject.Revive`：`if (!Dead) return;`（仍清空 Host）。
            character.reincarnation_host = None;
            return;
        }
        character.dead = false;
        character.hp = (max_hp / 2).max(1);
        character.last_hitter = 0;
        character.reincarnation_host = None;
        (character.map.clone(), character.x, character.y)
    };
    // C# `Revive` 会移除并重新加入对象并下发 `MapChanged`，这里复用传送流程原地刷新。
    if !crate::net::teleport_player(state, logs, maps, session_id, &map, x, y) {
        return;
    }
    let mut guard = state.lock_recover();
    let (hp, mp) = character_of(&guard, session_id).map(|c| (c.hp, c.mp)).unwrap_or((0, 0));
    let object_id = guard.sessions.get(&session_id).map(|s| s.object_id).unwrap_or(0);
    send_now(&mut guard, session_id, ServerMessage::Revived);
    crate::world::broadcast_locked(&mut guard, vec![ServerMessage::ObjectRevived {
        object_id, effect: true,
    }], Some(session_id));
    send_now(&mut guard, session_id, ServerMessage::HealthChanged { hp, mp });
    push_log(logs, format!("[复活] 玩家 #{session_id} 被复生（HP {hp}）"));
}

/// `C.CancelReincarnation`（`MirConnection.cs:2533-2539`）：把 `ReincarnationExpireTime`
/// 置为当前时间，下一帧 `Process` 清理复生状态并提示失败。
pub fn cancel_reincarnation(state: &SharedState, session_id: u64) {
    let mut guard = state.lock_recover();
    if guard.sessions.get(&session_id).map(|s| s.stage) != Some(Stage::Game) {
        return;
    }
    let now = guard.time_ms;
    if let Some(character) = character_of_mut(&mut guard, session_id) {
        character.reincarnation_expire_time_ms = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustcrystal_common::protocol::ClientMessage;

    #[test]
    fn pk_config_loads_crystal_setup_ini() {
        let cfg = PkConfig::load(Path::new("F:/code/Mir2/Crystal/Build/Server/Release"));
        assert_eq!(cfg.pk_delay_ms, 12_000);
        assert_eq!(cfg.pk_town_map, "3");
        assert_eq!((cfg.pk_town_x, cfg.pk_town_y), (848, 677));
        assert_eq!(cfg.drop_range, 4);
    }

    #[test]
    fn randomom_range_follows_csharp_binomial() {
        let mut state = RuntimeState::new(
            Path::new("F:/code/Mir2/Crystal/Build/Server/Release"),
            std::path::PathBuf::from("nonexistent-accounts.txt"),
            false,
        );
        for _ in 0..1000 {
            let v = randomom_range(&mut state, 10, 4);
            assert!((0..=10).contains(&v));
        }
    }

    #[test]
    fn name_colour_thresholds_match_csharp_get_name_colour() {
        let mut state = RuntimeState::new(
            Path::new("F:/code/Mir2/Crystal/Build/Server/Release"),
            std::path::PathBuf::from("nonexistent-accounts.txt"),
            false,
        );
        let mut c = Character {
            index: 1, name: "测试".into(), gender: 0, class_id: 0, level: 1,
            x: 0, y: 0, direction: 0, map: "0".into(), hp: 100, mp: 100, exp: 0, gold: 0,
            pk_points: 0, a_mode: 0, p_mode: 0, dead: false, brown_until_ms: 0,
            pk_point_at_ms: 0, last_hitter: 0, last_hit_at_ms: 0,
            bind_map: "0".into(), bind_x: 0, bind_y: 0,
            inventory: crate::state::empty_bag(), equipment: vec![None; 14],
            magics: vec![], buffs: vec![], lover_index: 0, lover_date: 0,
            mentor_index: 0, mentee_exp: 0, allow_marriage: true, allow_mentor: true,
            heal_amount: 0, heal_time_ms: 0, vamp_amount: 0, vamp_time_ms: 0, action_time_ms: 0, spell_time_ms: 0,
            attack_time_ms: 0,
            operate_time_ms: 0,
            enter_seq: 0,
        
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
        };
        assert_eq!(name_colour(&state, &c), name_colour::WHITE);
        c.pk_points = 100;
        assert_eq!(name_colour(&state, &c), name_colour::YELLOW);
        c.brown_until_ms = 5000;
        state.time_ms = 4000;
        assert_eq!(name_colour(&state, &c), name_colour::SADDLE_BROWN);
        c.pk_points = 200;
        assert_eq!(name_colour(&state, &c), name_colour::RED);
    }

    #[test]
    fn safe_zones_and_no_fight_parse_from_real_mapinfo() {
        let maps = rustcrystal_common::data::parse_map_info(
            Path::new("F:/code/Mir2/Crystal/Build/Server/Release/Envir/MapInfo.txt")
        ).unwrap();
        let mut state = RuntimeState::new(
            Path::new("F:/code/Mir2/Crystal/Build/Server/Release"),
            std::path::PathBuf::from("nonexistent-accounts.txt"),
            false,
        );
        state.maps = maps;
        assert!(in_safe_zone(&state, "0", 650, 629), "比奇安全区中心应为安全区");
        assert!(in_safe_zone(&state, "0", 640, 619), "比奇安全区边界(10格)应为安全区");
        assert!(!in_safe_zone(&state, "0", 639, 619), "安全区外一格不应是安全区");
        assert!(!in_safe_zone(&state, "0", 288, 616), "野外出生点不应是安全区");
        assert!(map_no_fight(&state, "0122"), "比奇皇宫应为 NOFIGHT 地图");
    }

    #[test]
    fn pk_points_decay_every_pk_delay_and_last_hitter_expires() {
        let mut state = RuntimeState::new(
            Path::new("F:/code/Mir2/Crystal/Build/Server/Release"),
            std::path::PathBuf::from("nonexistent-accounts.txt"),
            false,
        );
        state.accounts.insert("a".into(), crate::state::Account {
            password_hash: 0,
            characters: vec![Character {
                index: 1, name: "甲".into(), gender: 0, class_id: 0, level: 1,
                x: 0, y: 0, direction: 0, map: "0".into(), hp: 100, mp: 100, exp: 0, gold: 0,
                pk_points: 3, a_mode: 0, p_mode: 0, dead: false, brown_until_ms: 0,
                pk_point_at_ms: 0, last_hitter: 99, last_hit_at_ms: 12_001,
                bind_map: "0".into(), bind_x: 0, bind_y: 0,
                inventory: crate::state::empty_bag(), equipment: vec![None; 14],
                magics: vec![], buffs: vec![], lover_index: 0, lover_date: 0,
                mentor_index: 0, mentee_exp: 0, allow_marriage: true, allow_mentor: true,
                heal_amount: 0, heal_time_ms: 0, vamp_amount: 0, vamp_time_ms: 0, action_time_ms: 0, spell_time_ms: 0,
                attack_time_ms: 0,
                operate_time_ms: 0,
                enter_seq: 0,
            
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
            }],
            ..Default::default()
        });
        state.sessions.insert(1, crate::state::Session {
            id: 1, ip: "127.0.0.1".into(), nonce: String::new(), stage: Stage::Game,
            account: Some("a".into()), char_index: Some(1), object_id: 7,
            npc_object_id: None, npc_page: String::new(), npc_input_str: None, allow_group: true,
            group_invite: None, marriage_invite: None, divorce_invite: None, mentor_invite: None,
            world_map_setup_sent: false, next_teleport_at: None, next_attack_at: None,
            visible: std::collections::HashSet::new(), world_ready: true,
            allow_trade: true, trade_invite: None, trade_partner: None,
            trade_items: vec![None; 10], trade_gold: 0, trade_locked: false, next_trade_at: None, unlock_curse: false, is_gm: false, gm_login: false,
pot_health_amount: 0, pot_mana_amount: 0, pot_time_ms: 0,
            tx: crate::state::SessionOutbox::for_test(std::sync::mpsc::sync_channel(256).0),
        });
        let mut direct = Vec::new();
        let mut broadcast = Vec::new();
        state.time_ms = 11_999;
        process_pk_timers(&mut state, &mut direct, &mut broadcast);
        assert_eq!(character_of(&state, 1).unwrap().pk_points, 3, "未到 12 秒不衰减");
        assert_eq!(character_of(&state, 1).unwrap().last_hitter, 99);
        state.time_ms = 12_000;
        process_pk_timers(&mut state, &mut direct, &mut broadcast);
        assert_eq!(character_of(&state, 1).unwrap().pk_points, 2, "每 12 秒衰减 1 点");
        assert_eq!(character_of(&state, 1).unwrap().last_hitter, 99, "LastHitter 尚未到期");
        state.time_ms = 12_001;
        process_pk_timers(&mut state, &mut direct, &mut broadcast);
        assert_eq!(character_of(&state, 1).unwrap().last_hitter, 0, "LastHitter 到期后失效");
    }

    #[test]
    fn attack_mode_peace_blocks_player_target_and_all_allows() {
        let root = Path::new("F:/code/Mir2/Crystal/Build/Server/Release");
        let mut state = RuntimeState::new(root, std::path::PathBuf::from("nonexistent-accounts.txt"), false);
        state.maps = rustcrystal_common::data::parse_map_info(&root.join("Envir/MapInfo.txt")).unwrap();
        state.start_map = "0".into();
        state.start_pos = (288, 616);
        let mk = |index: i32, name: &str, a_mode: u8, dead: bool| Character {
            index, name: name.into(), gender: 0, class_id: 0, level: 1,
            x: 288 + index - 1, y: 616, direction: 0, map: "0".into(), hp: 100, mp: 100,
            exp: 0, gold: 0, pk_points: 0, a_mode, p_mode: 0, dead, brown_until_ms: 0,
            pk_point_at_ms: 0, last_hitter: 0, last_hit_at_ms: 0,
            bind_map: "0".into(), bind_x: 288, bind_y: 616,
            inventory: crate::state::empty_bag(), equipment: vec![None; 14],
            magics: vec![], buffs: vec![], lover_index: 0, lover_date: 0,
            mentor_index: 0, mentee_exp: 0, allow_marriage: true, allow_mentor: true,
            heal_amount: 0, heal_time_ms: 0, vamp_amount: 0, vamp_time_ms: 0, action_time_ms: 0, spell_time_ms: 0,
            attack_time_ms: 0,
            operate_time_ms: 0,
            enter_seq: 0,
        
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
        };
        state.accounts.insert("a".into(), crate::state::Account {
            password_hash: 0, characters: vec![mk(1, "甲", attack_mode::ALL, false)],
            ..Default::default()
        });
        state.accounts.insert("b".into(), crate::state::Account {
            password_hash: 0, characters: vec![mk(1, "乙", attack_mode::PEACE, false)],
            ..Default::default()
        });
        let (tx1, _) = std::sync::mpsc::sync_channel(256);
        let (tx2, _) = std::sync::mpsc::sync_channel(256);
        state.sessions.insert(10, crate::state::Session {
            id: 10, ip: "127.0.0.1".into(), nonce: String::new(), stage: Stage::Game,
            account: Some("a".into()), char_index: Some(1), object_id: 100,
            npc_object_id: None, npc_page: String::new(), npc_input_str: None, allow_group: true,
            group_invite: None, marriage_invite: None, divorce_invite: None, mentor_invite: None,
            world_map_setup_sent: false, next_teleport_at: None, next_attack_at: None,
            visible: Default::default(), world_ready: true,
            allow_trade: true, trade_invite: None, trade_partner: None,
            trade_items: vec![None; 10], trade_gold: 0, trade_locked: false, next_trade_at: None, unlock_curse: false, is_gm: false, gm_login: false,
pot_health_amount: 0, pot_mana_amount: 0, pot_time_ms: 0,
            tx: crate::state::SessionOutbox::for_test(tx1),
        });
        state.sessions.insert(20, crate::state::Session {
            id: 20, ip: "127.0.0.1".into(), nonce: String::new(), stage: Stage::Game,
            account: Some("b".into()), char_index: Some(1), object_id: 200,
            npc_object_id: None, npc_page: String::new(), npc_input_str: None, allow_group: true,
            group_invite: None, marriage_invite: None, divorce_invite: None, mentor_invite: None,
            world_map_setup_sent: false, next_teleport_at: None, next_attack_at: None,
            visible: Default::default(), world_ready: true,
            allow_trade: true, trade_invite: None, trade_partner: None,
            trade_items: vec![None; 10], trade_gold: 0, trade_locked: false, next_trade_at: None, unlock_curse: false, is_gm: false, gm_login: false,
pot_health_amount: 0, pot_mana_amount: 0, pot_time_ms: 0,
            tx: crate::state::SessionOutbox::for_test(tx2),
        });
        assert!(is_attack_target(&state, 10, 20), "All 模式可攻击野外玩家");
        assert!(!is_attack_target(&state, 20, 10), "Peace 模式不可攻击玩家");
        assert!(!is_attack_target(&state, 10, 10), "不可攻击自己");

        character_of_mut(&mut state, 10).unwrap().a_mode = attack_mode::RED_BROWN;
        assert!(!is_attack_target(&state, 10, 20), "RedBrown 模式只打红名/棕名");
        character_of_mut(&mut state, 20).unwrap().pk_points = 200;
        assert!(is_attack_target(&state, 10, 20), "RedBrown 可打红名");

        character_of_mut(&mut state, 10).unwrap().a_mode = attack_mode::ALL;
        character_of_mut(&mut state, 10).unwrap().x = 650;
        character_of_mut(&mut state, 10).unwrap().y = 629;
        character_of_mut(&mut state, 20).unwrap().x = 651;
        character_of_mut(&mut state, 20).unwrap().y = 629;
        assert!(!is_attack_target(&state, 10, 20), "安全区内禁止 PK");

        character_of_mut(&mut state, 10).unwrap().x = 288;
        character_of_mut(&mut state, 10).unwrap().y = 616;
        character_of_mut(&mut state, 20).unwrap().x = 289;
        character_of_mut(&mut state, 20).unwrap().y = 616;
        character_of_mut(&mut state, 20).unwrap().dead = true;
        assert!(!is_attack_target(&state, 10, 20), "死亡玩家不可被攻击");
    }

    /// 构建双行会双会话的战斗场景；`at_war` 登记行会战、`fight` 把地图标成 FIGHT 战争区。
    fn war_kill_state(at_war: bool, fight: bool) -> RuntimeState {
        let root = Path::new("F:/code/Mir2/Crystal/Build/Server/Release");
        let mut state = RuntimeState::new(
            root, std::path::PathBuf::from("nonexistent-accounts.txt"), false);
        state.maps = rustcrystal_common::data::parse_map_info(&root.join("Envir/MapInfo.txt")).unwrap();
        if fight {
            state.maps[0].fight = true;
        }
        state.start_map = "0".into();
        state.start_pos = (288, 616);
        let mk = |index: i32, name: &str| Character {
            index, name: name.into(), gender: 0, class_id: 0, level: 20,
            x: 400 + index, y: 616, direction: 0, map: "0".into(), hp: 100, mp: 100,
            exp: 0, gold: 0, pk_points: 0, a_mode: attack_mode::ALL, p_mode: 0, dead: false,
            brown_until_ms: 0, pk_point_at_ms: 0, last_hitter: 0, last_hit_at_ms: 0,
            bind_map: "0".into(), bind_x: 288, bind_y: 616,
            inventory: crate::state::empty_bag(), equipment: vec![None; 14],
            magics: vec![], buffs: vec![], lover_index: 0, lover_date: 0,
            mentor_index: 0, mentee_exp: 0, allow_marriage: true, allow_mentor: true,
            heal_amount: 0, heal_time_ms: 0, vamp_amount: 0, vamp_time_ms: 0,
            action_time_ms: 0, spell_time_ms: 0, attack_time_ms: 0, operate_time_ms: 0,
            enter_seq: 0, poisons: Vec::new(), hidden: false, fire_wall_cast_seq: 0,
            active_blizzard: false, rev_time_ms: 0,
            reincarnation_host: None, reincarnation_ready: false, active_reincarnation: false,
            reincarnation_target: None, reincarnation_expire_time_ms: 0,
            current_poison: 0, last_access: 0, pearl_count: 0, flags: Vec::new(),
            current_quests: Vec::new(), completed_quests: Vec::new(),
        };
        state.accounts.insert("a".into(), crate::state::Account {
            password_hash: 0, characters: vec![mk(1, "甲")], ..Default::default()
        });
        state.accounts.insert("b".into(), crate::state::Account {
            password_hash: 0, characters: vec![mk(1, "乙")], ..Default::default()
        });
        for (sid, account, object_id) in [(10u64, "a", 100u32), (20, "b", 200)] {
            let (tx, _) = std::sync::mpsc::sync_channel(256);
            state.sessions.insert(sid, crate::state::Session {
                id: sid, ip: "127.0.0.1".into(), nonce: String::new(), stage: Stage::Game,
                account: Some(account.into()), char_index: Some(1), object_id,
                npc_object_id: None, npc_page: String::new(), npc_input_str: None,
                allow_group: true, group_invite: None, marriage_invite: None,
                divorce_invite: None, mentor_invite: None, world_map_setup_sent: false,
                next_teleport_at: None, next_attack_at: None, visible: Default::default(),
                world_ready: true, allow_trade: true, trade_invite: None, trade_partner: None,
                trade_items: vec![None; 10], trade_gold: 0, trade_locked: false,
                next_trade_at: None, unlock_curse: false, is_gm: false, gm_login: false,
                pot_health_amount: 0, pot_mana_amount: 0, pot_time_ms: 0,
                tx: crate::state::SessionOutbox::for_test(tx),
            });
        }
        state.guilds.push(crate::state::GuildRecord {
            name: "战甲会".into(), gold: 10_000,
            members: vec![crate::state::GuildMemberRecord {
                name: "甲".into(), id: 1, rank: 0, last_login: 0, has_voted: false,
            }],
            ..Default::default()
        });
        state.guilds.push(crate::state::GuildRecord {
            name: "战乙会".into(), gold: 10_000,
            members: vec![crate::state::GuildMemberRecord {
                name: "乙".into(), id: 2, rank: 0, last_login: 0, has_voted: false,
            }],
            ..Default::default()
        });
        if at_war {
            assert!(state.go_to_war(0, 1, 0), "登记行会战");
        }
        state
    }

    /// 行会战 / FIGHT 战争区击杀不加 PK 点并提示受法律保护（C# `Die:667` `AtWar || WarZone`）。
    #[test]
    fn guild_war_and_fight_map_kills_are_law_protected() {
        // 无战争、非 FIGHT：普通击杀 +100 PK 点。
        let mut state = war_kill_state(false, false);
        state.time_ms = 1_000;
        {
            let v = character_of_mut(&mut state, 20).unwrap();
            v.last_hitter = 100;
            v.last_hit_at_ms = 10_000;
        }
        let mut direct = Vec::new();
        let mut broadcast = Vec::new();
        let mut logs = Vec::new();
        handle_player_death(&mut state, 20, &mut direct, &mut broadcast, &mut logs);
        assert_eq!(character_of(&state, 10).unwrap().pk_points, 100, "普通击杀 PK +100");
        assert!(!direct.iter().any(|(_, m)| matches!(m,
            ServerMessage::Chat { message, .. } if message.contains("法律"))),
            "普通击杀不应提示受法律保护");

        // 行会战：击杀不加 PK 点，击杀者收到「你受法律保护。」。
        let mut state = war_kill_state(true, false);
        state.time_ms = 1_000;
        {
            let v = character_of_mut(&mut state, 20).unwrap();
            v.last_hitter = 100;
            v.last_hit_at_ms = 10_000;
        }
        let mut direct = Vec::new();
        handle_player_death(&mut state, 20, &mut direct, &mut broadcast, &mut logs);
        assert_eq!(character_of(&state, 10).unwrap().pk_points, 0, "行会战击杀不加 PK 点");
        assert!(direct.iter().any(|(sid, m)| matches!(m,
            ServerMessage::Chat { message, chat_type: 1 } if message.contains("法律")) && *sid == 10),
            "击杀者应收到受法律保护提示");

        // FIGHT 战争区地图（无行会战）：同样不加 PK 点。
        let mut state = war_kill_state(false, true);
        state.time_ms = 1_000;
        {
            let v = character_of_mut(&mut state, 20).unwrap();
            v.last_hitter = 100;
            v.last_hit_at_ms = 10_000;
        }
        let mut direct = Vec::new();
        handle_player_death(&mut state, 20, &mut direct, &mut broadcast, &mut logs);
        assert_eq!(character_of(&state, 10).unwrap().pk_points, 0, "FIGHT 战争区击杀不加 PK 点");
    }

    /// 宣战流程（C# `GuildWarReturn`）：会长扣金库 3000 金币登记 180 分钟战争，
    /// 重复宣战拒绝，战争到期由 `process_guild_wars` 清理。
    #[test]
    fn guild_war_return_deducts_gold_and_expires() {
        let mut state = war_kill_state(false, false);
        let shared: crate::net::SharedState = std::sync::Arc::new(std::sync::Mutex::new(state));
        let logs: crate::net::SharedLog = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        // 会长「甲」宣战「战乙会」。
        crate::social::handle(
            ClientMessage::GuildWarReturn { name: "战乙会".into() }, 10, &shared, &logs);
        let guard = shared.lock_recover();
        assert!(guard.guild_at_war(0, 1), "宣战后应登记战争");
        assert_eq!(guard.guilds[0].gold, 10_000 - crate::state::GUILD_WAR_COST, "应扣 3000 金币");
        assert_eq!(guard.guild_wars.len(), 1);
        assert_eq!(guard.guild_wars[0].until_ms, crate::state::GUILD_WAR_TIME_MS);
        // 战争中重复宣战 → 拒绝，金币不再扣。
        drop(guard);
        crate::social::handle(
            ClientMessage::GuildWarReturn { name: "战乙会".into() }, 10, &shared, &logs);
        let guard = shared.lock_recover();
        assert_eq!(guard.guilds[0].gold, 10_000 - crate::state::GUILD_WAR_COST);
        drop(guard);
        // 到期 → 战争清理（成员广播在 `process_guild_wars` 内完成）。
        let mut guard = shared.lock_recover();
        guard.time_ms = crate::state::GUILD_WAR_TIME_MS + 1;
        drop(guard);
        let mut guard = shared.lock_recover();
        crate::social::process_guild_wars(&mut guard);
        assert!(guard.guild_wars.is_empty(), "到期战争应清理");
        drop(guard);
        // 再次宣战（新战争）：可以重新开战。
        crate::social::handle(
            ClientMessage::GuildWarReturn { name: "战乙会".into() }, 10, &shared, &logs);
        let guard = shared.lock_recover();
        assert!(guard.guild_at_war(0, 1));
    }

    /// C# `IsAttackTarget/IsFriendlyTarget` 的 `EnemyGuild` 分支：
    /// 仅对「宣战中的行会」成员可攻击；交战期间治疗/增益不可及。
    #[test]
    fn enemy_guild_mode_targets_only_warring_guilds() {
        let mut state = war_kill_state(false, false);
        character_of_mut(&mut state, 10).unwrap().a_mode = attack_mode::ENEMY_GUILD;
        assert!(!is_attack_target(&state, 10, 20), "未开战时 EnemyGuild 不可攻击对方行会");
        assert!(is_friendly_target(&state, 20, 10), "未开战时 EnemyGuild 视对方为友方");
        assert!(state.go_to_war(0, 1, 0), "登记行会战");
        assert!(is_attack_target(&state, 10, 20), "开战后 EnemyGuild 可攻击对方行会");
        assert!(!is_friendly_target(&state, 20, 10), "开战后 EnemyGuild 不再视为友方");
        // 行会战到期 → 恢复未开战状态。
        let mut guard_state = state;
        guard_state.time_ms = crate::state::GUILD_WAR_TIME_MS + 1;
        assert_eq!(guard_state.expire_guild_wars(guard_state.time_ms).len(), 1);
        assert!(!is_attack_target(&guard_state, 10, 20), "战争到期后不可再攻击");
        assert!(is_friendly_target(&guard_state, 20, 10));
    }

    /// C# `Die:679-686`：PK 击杀 1/4 概率武器诅咒（`AddedStats[Stat.Luck]--`，下限 -10）。
    #[test]
    fn pk_kill_can_curse_weapon_luck() {
        let mut state = war_kill_state(false, false);
        state.time_ms = 1_000;
        {
            let k = character_of_mut(&mut state, 10).unwrap();
            k.equipment[0] = Some(crate::state::CharacterItem {
                unique_id: 77, item_index: 1, count: 1,
                current_dura: 1000, max_dura: 1000, ..Default::default()
            });
        }
        let mut cursed = false;
        for _ in 0..60 {
            {
                // 重置受害者：棕名/PK 保护会让诅咒结算整段跳过（与 C# 一致）。
                let now = state.time_ms;
                let v = character_of_mut(&mut state, 20).unwrap();
                v.dead = false;
                v.hp = 100;
                v.brown_until_ms = 0;
                v.pk_points = 0;
                v.last_hitter = 100;
                v.last_hit_at_ms = now + 1;
            }
            let mut direct = Vec::new();
            let mut broadcast = Vec::new();
            let mut logs = Vec::new();
            handle_player_death(&mut state, 20, &mut direct, &mut broadcast, &mut logs);
            let luck = character_of(&state, 10).unwrap()
                .equipment[0].as_ref().unwrap()
                .added_stat(rustcrystal_common::data::stat::LUCK);
            assert!(luck >= -10, "武器幸运下限 -10：{luck}");
            if luck < 0 {
                cursed = true;
                assert!(direct.iter().any(|(_, m)| matches!(m,
                    ServerMessage::Chat { message, .. } if message.contains("诅咒"))),
                    "武器被诅咒应提示：{direct:?}");
                assert!(direct.iter().any(|(_, m)| matches!(m, ServerMessage::RefreshItem { .. })),
                    "武器诅咒应刷新 S.RefreshItem");
                break;
            }
            state.time_ms += 1_000;
        }
        assert!(cursed, "60 次击杀内应出现武器诅咒（1/4 概率）");
    }
}
