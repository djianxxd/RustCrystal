//! 背包、装备、技能与怪物掉落：纵切实现。
//! 所有状态写入都在持有 RuntimeState 锁时完成，发包在放锁后统一发出。

use crate::lock_ext::LockExt;
use crate::net::{push_log, SharedLog, SharedState};
use crate::state::{
    bag_consume_one, bag_items, bag_position_by_uid, bag_take,
    Character, CharacterItem, CharacterMagic, RuntimeState, Stage,
};
use rustcrystal_common::data::{bind_mode, is_invulnerable_guard_ai};
use rustcrystal_common::protocol::{
    CharacterStatsView, ClientMagicView, ItemInfoView, ObjectItemPacket, ServerMessage, UserItemView,
};

/// 把角色技能实例转成客户端技能栏视图。
pub fn magic_view(guard: &RuntimeState, m: &CharacterMagic) -> ClientMagicView {
    let info = guard.entities.magics.get(&m.spell);
    ClientMagicView {
        spell: m.spell,
        name: info.map(|i| i.name.clone()).unwrap_or_else(|| format!("技能#{}", m.spell)),
        level: m.level,
        experience: m.experience,
        icon: info.map(|i| i.icon).unwrap_or(0),
        base_cost: info.map(|i| i.base_cost).unwrap_or(0),
        level_cost: info.map(|i| i.level_cost).unwrap_or(0),
        range: info.map(|i| i.range).unwrap_or(0),
        key: m.key,
        need1: info.map(|i| i.need1).unwrap_or(0),
        need2: info.map(|i| i.need2).unwrap_or(0),
        need3: info.map(|i| i.need3).unwrap_or(0),
        level1: info.map(|i| i.level1).unwrap_or(0),
        level2: info.map(|i| i.level2).unwrap_or(0),
        level3: info.map(|i| i.level3).unwrap_or(0),
    }
}

/// 经验结算结果：需要发给本人的消息、需要广播的消息、是否升级。
#[derive(Default)]
pub struct ExpOutcome {
    pub messages: Vec<ServerMessage>,
    pub broadcast: Vec<ServerMessage>,
    pub leveled: bool,
}

/// C# `HumanObject.ReduceExp`（`HumanObject.cs:2410`，`Settings.ExpMobLevelDifference`
/// 默认 true）：玩家等级高出怪物 10 级以上时，每超出 1 级扣 `max(amount/15, 1)` 点，
/// 最低保留 1 点；等级不足 +10 时全额。
fn reduce_exp(amount: u32, player_level: u16, monster_level: u16) -> u32 {
    if (player_level as i64) < monster_level as i64 + 10 {
        return amount;
    }
    let over = player_level as i64 - (monster_level as i64 + 10);
    let per = ((amount as i64) / 15).max(1);
    ((amount as i64) - per * over).max(1) as u32
}

/// C# `PlayerObject.GainExp(amount, targetLevel)` 的组队经验加成表
/// （`PlayerObject.cs:869`）：按 `DataRange(16)` 内成员数取倍率（百分比 ×100）。
const PARTY_EXP_RATE: [i64; 11] = [100, 130, 140, 150, 160, 170, 180, 190, 200, 210, 220];

/// 怪物击杀经验入账（C# `PlayerObject.GainExp(uint, MapObject)`）：
/// 先 `ReduceExp` 按等级差衰减，再按组队分摊——`DataRange(16)` 内同图存活成员
/// 按各自等级 / 成员等级和的比例分享 `exp * partyExpRate[nearCount-1]`，
/// 无组队或 `monster_level=None`（经验来源未知等级，如旧版聚合路径）时全额给击杀者。
/// 每个成员的经验通过 `grant_exp` 入账并路由到对应会话。
pub fn grant_monster_exp(
    guard: &mut RuntimeState,
    session_id: u64,
    amount: u32,
    monster_level: Option<u16>,
    direct: &mut Vec<(u64, ServerMessage)>,
    broadcast: &mut Vec<ServerMessage>,
) {
    // C# `Functions.InRange`：切比雪夫距离 `Globals.DataRange = 16`。
    const DATA_RANGE: i32 = 16;
    let Some((account, index)) = guard.sessions.get(&session_id)
        .and_then(|s| s.account.clone().zip(s.char_index))
    else { return };
    let (killer_level, killer_pos) = guard.accounts.get(&account)
        .and_then(|a| a.characters.iter().find(|c| c.index == index))
        .map(|c| (c.level, (c.x, c.y)))
        .unwrap_or((1, (0, 0)));
    let exp_point = match monster_level {
        Some(ml) => reduce_exp(amount, killer_level, ml),
        None => amount,
    };
    let group = guard.groups.iter().find(|g| g.contains(&session_id)).cloned();
    let Some(members) = group else {
        let oid = guard.sessions.get(&session_id).map(|s| s.object_id).unwrap_or(0);
        let outcome = grant_exp(guard, &account, index, oid, exp_point);
        for message in outcome.messages {
            direct.push((session_id, message));
        }
        broadcast.extend(outcome.broadcast);
        return;
    };
    // 近距成员：同图（Rust 单世界）+ 切比雪夫距离 ≤16 + 存活；等级和用于分摊。
    let mut near: Vec<(u64, String, i32, u32, u16)> = Vec::new(); // (session, account, index, oid, level)
    for &sid in &members {
        let Some((acc, idx, oid)) = guard.sessions.get(&sid)
            .and_then(|s| s.account.clone().zip(s.char_index).map(|v| (v.0, v.1, s.object_id)))
        else { continue };
        let Some(member) = guard.accounts.get(&acc)
            .and_then(|a| a.characters.iter().find(|c| c.index == idx))
        else { continue };
        if member.dead { continue; }
        if (member.x - killer_pos.0).abs().max((member.y - killer_pos.1).abs()) > DATA_RANGE {
            continue;
        }
        near.push((sid, acc, idx, oid, member.level));
    }
    if near.is_empty() {
        let oid = guard.sessions.get(&session_id).map(|s| s.object_id).unwrap_or(0);
        let outcome = grant_exp(guard, &account, index, oid, exp_point);
        for message in outcome.messages {
            direct.push((session_id, message));
        }
        broadcast.extend(outcome.broadcast);
        return;
    }
    let near_count = near.len().min(PARTY_EXP_RATE.len());
    let rate = PARTY_EXP_RATE[near_count - 1];
    let sum_level: i64 = near.iter().map(|m| m.4 as i64).sum::<i64>().max(1);
    for (sid, acc, idx, oid, level) in near {
        // C#：`(uint)((float)expPoint * rate * player.Level / sumLevel)`。
        let share = ((exp_point as i64 * rate) * level as i64 / sum_level / 100) as u32;
        if share == 0 { continue; }
        let outcome = grant_exp(guard, &acc, idx, oid, share);
        for message in outcome.messages {
            direct.push((sid, message));
        }
        broadcast.extend(outcome.broadcast);
    }
}

/// 给角色加经验并按经验表处理连续升级；升级时回满 HP/MP 并附带属性/等级变化包。
pub fn grant_exp(
    guard: &mut RuntimeState,
    account: &str,
    char_index: i32,
    object_id: u32,
    amount: u32,
) -> ExpOutcome {
    let mut out = ExpOutcome::default();
    if amount == 0 {
        return out;
    }
    let Some(mut snapshot) = guard.accounts.get(account)
        .and_then(|a| a.characters.iter().find(|c| c.index == char_index))
        .cloned()
    else { return out };
    let table = guard.exp_table.clone();
    let gain = crate::state::grant_experience(&mut snapshot, &table, amount);
    out.messages.push(ServerMessage::GainExperience { amount });
    if gain.leveled {
        let d = guard.derived_stats(&snapshot);
        snapshot.hp = d.max_hp;
        snapshot.mp = d.max_mp;
        out.messages.push(ServerMessage::LevelChanged {
            level: gain.level,
            experience: gain.exp,
            max_experience: gain.max_experience,
        });
        out.messages.push(ServerMessage::HealthChanged { hp: snapshot.hp, mp: snapshot.mp });
        out.messages.push(ServerMessage::CharacterStats(stats_message(guard, &snapshot)));
        out.messages.push(ServerMessage::Chat {
            message: format!("等级提升至 {} 级！", gain.level),
            chat_type: 1,
        });
        out.broadcast.push(ServerMessage::ObjectLeveled { object_id });
        out.leveled = true;
    }
    if let Some(character) = guard.accounts.get_mut(account)
        .and_then(|a| a.characters.iter_mut().find(|c| c.index == char_index))
    {
        character.level = snapshot.level;
        character.exp = snapshot.exp;
        if gain.leveled {
            character.hp = snapshot.hp;
            character.mp = snapshot.mp;
        }
    }
    out
}

/// 近战命中后按概率消耗武器持久；返回 (DuraChanged, 损坏时的 CharacterStats)。
pub fn damage_weapon(
    guard: &mut RuntimeState,
    account: &str,
    char_index: i32,
) -> Option<(ServerMessage, Option<ServerMessage>)> {
    if !guard.rand().is_multiple_of(7) { return None; }
    let item_index = guard.accounts.get(account)
        .and_then(|a| a.characters.iter().find(|c| c.index == char_index))
        .and_then(|c| c.equipment.first().and_then(|e| e.as_ref()))
        .map(|i| i.item_index)?;
    let info_dura = guard.entities.items.get(&item_index).map(|i| i.durability).unwrap_or(0);
    if info_dura == 0 { return None; }
    let (uid, dura, snapshot) = {
        let character = guard.accounts.get_mut(account)?
            .characters.iter_mut().find(|c| c.index == char_index)?;
        let item = character.equipment.first_mut()?.as_mut()?;
        if item.current_dura == 0 { return None; }
        item.current_dura -= 1;
        let uid = item.unique_id;
        let dura = item.current_dura;
        let snap = if dura == 0 { Some(character.clone()) } else { None };
        (uid, dura, snap)
    };
    Some((
        ServerMessage::DuraChanged { unique_id: uid, current_dura: dura },
        snapshot.map(|c| ServerMessage::CharacterStats(stats_message(guard, &c))),
    ))
}

/// 玩家受击后按概率消耗一件防具持久；返回 (DuraChanged, 损坏时的 CharacterStats)。
pub fn damage_armour(
    guard: &mut RuntimeState,
    account: &str,
    char_index: i32,
) -> Option<(ServerMessage, Option<ServerMessage>)> {
    if !guard.rand().is_multiple_of(8) { return None; }
    let slots: Vec<usize> = {
        let c = guard.accounts.get(account)?.characters.iter().find(|c| c.index == char_index)?;
        c.equipment.iter().enumerate().filter_map(|(slot, e)| {
            let item = e.as_ref()?;
            if slot == 0 || item.current_dura == 0 { return None; }
            let info = guard.entities.items.get(&item.item_index)?;
            if info.durability == 0 { return None; }
            Some(slot)
        }).collect()
    };
    if slots.is_empty() { return None; }
    let slot = slots[guard.rand() as usize % slots.len()];
    let (uid, dura, snapshot) = {
        let character = guard.accounts.get_mut(account)?
            .characters.iter_mut().find(|c| c.index == char_index)?;
        let item = character.equipment.get_mut(slot)?.as_mut()?;
        if item.current_dura == 0 { return None; }
        item.current_dura -= 1;
        let uid = item.unique_id;
        let dura = item.current_dura;
        let snap = if dura == 0 { Some(character.clone()) } else { None };
        (uid, dura, snap)
    };
    Some((
        ServerMessage::DuraChanged { unique_id: uid, current_dura: dura },
        snapshot.map(|c| ServerMessage::CharacterStats(stats_message(guard, &c))),
    ))
}

/// 操作角色物品/技能前，把该角色所在地图切为活动世界。
fn activate_player_world(guard: &mut RuntimeState, session_id: u64) {
    if let Some(map) = guard.character_map(session_id) {
        guard.activate_world(&map);
    }
}

/// 把角色背包里的物品实例转成客户端视图。
pub fn item_view(guard: &RuntimeState, item: &CharacterItem) -> UserItemView {    guard.entities.items.get(&item.item_index).map(|info| UserItemView {
        unique_id: item.unique_id,
        item_index: item.item_index,
        name: info.name.clone(),
        image: info.image,
        count: item.count,
        current_dura: item.current_dura,
        max_dura: item.max_dura,
        grade: info.grade,
        shape: info.shape,
        effect: info.effect,
        soul_bound_id: item.soul_bound_id,
        identified: item.identified,
        cursed: item.cursed,
        wedding_ring: item.wedding_ring,
        added_stats: item.added_stats.clone(),
    }).unwrap_or_else(|| UserItemView {
        unique_id: item.unique_id,
        item_index: item.item_index,
        name: format!("物品#{}", item.item_index),
        image: 0,
        count: item.count,
        current_dura: item.current_dura,
        max_dura: item.max_dura,
        grade: 0,
        shape: 0,
        effect: 0,
        soul_bound_id: item.soul_bound_id,
        identified: item.identified,
        cursed: item.cursed,
        wedding_ring: item.wedding_ring,
        added_stats: item.added_stats.clone(),
    })
}

/// 角色当前纸娃娃外观：`(weapon, weapon_effect, armour, wing_effect)`。
/// 复刻 C# `UserObject.RefreshEquipmentStats`：空手 `weapon = -1`、默认 `armour = 0`；
/// 武器槽（kind=1）取 `Shape/Effect`，衣服槽（kind=2）取 `Shape/Effect`（Effect 即翅膀外观）。
pub fn character_looks(guard: &RuntimeState, character: &Character) -> (i16, i16, i16, u8) {
    let mut weapon: i16 = -1;
    let mut weapon_effect: i16 = 0;
    let mut armour: i16 = 0;
    let mut wing_effect: u8 = 0;
    for item in character.equipment.iter().filter_map(|slot| slot.as_ref()) {
        let Some(info) = guard.entities.items.get(&item.item_index) else { continue };
        // C#：持久为 0 的装备不参与外观/属性计算。
        if item.current_dura == 0 && info.durability > 0 {
            continue;
        }
        match info.kind {
            1 => {
                weapon = info.shape as i16;
                weapon_effect = info.effect as i16;
            }
            2 => {
                armour = info.shape as i16;
                wing_effect = info.effect.min(255) as u8;
            }
            _ => {}
        }
    }
    (weapon, weapon_effect, armour, wing_effect)
}

/// 把角色当前外观广播给同地图的其他在线玩家（C# `S.PlayerUpdate`）。
pub(crate) fn broadcast_looks(guard: &RuntimeState, session_id: u64, object_id: u32,
                   looks: (i16, i16, i16, u8)) {
    let message = ServerMessage::PlayerUpdate {
        object_id,
        weapon: looks.0,
        weapon_effect: looks.1,
        armour: looks.2,
        wing_effect: looks.3,
    };
    let payload = message.encode();
    let my_map = guard.character_map(session_id);
    for session in guard.sessions.values() {
        if session.id != session_id && session.stage == Stage::Game
            && guard.character_map(session.id) == my_map
        {
            let _ = session.tx.send(payload.clone());
        }
    }
}

/// 挖矿产出（C# `HumanObject.GetMinePayout:958-994`）：按 slot 段随机命中一种矿石，
/// 生成带持久（`(min + rand(max-min)) * 1000`，`BonusChance` 追加）的物品入包。
/// 背包满或未命中任何 slot 段则静默返回（与 C# 一致）。
pub fn mine_payout(
    guard: &mut RuntimeState,
    account: &str,
    char_index: i32,
    session_id: u64,
    set_index: usize,
    to_session: &mut Vec<(u64, ServerMessage)>,
) {
    let Some(set) = guard.mine_sets.get(set_index).cloned() else { return };
    if set.drops.is_empty() { return; }
    let slot = (guard.rand() as u64 % set.total_slots.max(1) as u64) as u32;
    let Some(drop) = set.drops.iter().find(|d| {
        (d.min_slot as u32) <= slot && slot <= (d.max_slot as u32)
    }) else { return };
    // C# `MineSet.SetDrops`：物品名去空格、忽略大小写匹配；退化为先精确再扫描。
    let item_index = guard.entities.item_by_name.get(drop.item_name.trim())
        .copied()
        .or_else(|| {
            let key = drop.item_name.replace(' ', "");
            guard.entities.item_by_name.iter()
                .find(|(name, _)| name.replace(' ', "").eq_ignore_ascii_case(&key))
                .map(|(_, id)| *id)
        })
        .unwrap_or(0);
    if item_index == 0 { return; }
    let Some(mut item) = guard.make_item(item_index, 1) else { return };
    // C#：Ore 的 `CurrentDura = (MinDura + Next(MaxDura - MinDura)) * 1000`（上限 u16），
    // `Next(100) <= BonusChance` 时追加 `Next(MaxBonusDura) * 1000`。
    let range = drop.max_dura.saturating_sub(drop.min_dura) as u16;
    let mut dura = ((drop.min_dura as u16)
        + (guard.rand() as u16 % (range + 1).max(1))) as u32 * 1000;
    if drop.bonus_chance > 0 && (guard.rand() as i32 % 100) <= drop.bonus_chance as i32 {
        dura += (guard.rand() as u32 % drop.max_bonus_dura.max(1) as u32) as u32 * 1000;
    }
    item.current_dura = dura.min(u16::MAX as u32) as u16;
    let view = item_view(guard, &item);
    let (kind, effect, stack_size) = guard.entities.items.get(&item_index)
        .map(|i| (i.kind, i.effect, i.stack_size.max(1)))
        .unwrap_or((0, 0, 1));
    let added = guard.accounts.get_mut(account)
        .and_then(|a| a.characters.iter_mut().find(|c| c.index == char_index))
        .map(|character| {
            crate::state::bag_add_item(
                &mut character.inventory, item, kind, effect, stack_size,
            )
        })
        .unwrap_or(false);
    if !added { return; } // C# `FreeSpace == 0` 直接 return。
    to_session.push((session_id, ServerMessage::NewItemInfo(ItemInfoView {
        item_index: view.item_index,
        name: view.name.clone(),
        image: view.image,
        kind,
    })));
    to_session.push((session_id, ServerMessage::GainedItem(view)));
}

/// 挖矿对武器的磨损（C# `DamageItem(weapon, 5 + Random(15))`，`Attack:3403`）。
/// 扣减成功返回 `(DuraChanged, 损坏时的 CharacterStats)`，无武器/已归零返回 `None`。
pub fn damage_mining_weapon(
    guard: &mut RuntimeState,
    account: &str,
    char_index: i32,
) -> Option<(ServerMessage, Option<ServerMessage>)> {
    let amount = 5 + (guard.rand() as i32 % 15);
    let (uid, dura, snapshot) = {
        let character = guard.accounts.get_mut(account)?
            .characters.iter_mut().find(|c| c.index == char_index)?;
        let item = character.equipment.first_mut()?.as_mut()?;
        if item.current_dura == 0 { return None; }
        item.current_dura = item.current_dura.saturating_sub(amount as u16);
        let uid = item.unique_id;
        let dura = item.current_dura;
        let snap = if dura == 0 { Some(character.clone()) } else { None };
        (uid, dura, snap)
    };
    Some((
        ServerMessage::DuraChanged { unique_id: uid, current_dura: dura },
        snapshot.map(|c| ServerMessage::CharacterStats(stats_message(guard, &c))),
    ))
}

/// 进图时把背包、装备、金币和技能下发给客户端。
pub fn send_loadout(state: &SharedState, session_id: u64) {
    let messages: Vec<ServerMessage> = {
        let guard = state.lock_recover();
        let Some(session) = guard.sessions.get(&session_id) else { return };
        let (account, index) = (session.account.clone(), session.char_index);
        let Some(character) = account.as_ref()
            .and_then(|name| guard.accounts.get(name))
            .and_then(|a| a.characters.iter().find(|c| Some(c.index) == index))
        else { return };

        let mut out = Vec::new();
        // 先发本角色实际用到的物品模板信息，方便客户端展示图标。
        let mut sent_info = std::collections::HashSet::new();
        for item in bag_items(&character.inventory)
            .chain(character.equipment.iter().filter_map(|v| v.as_ref()))
        {
            if sent_info.insert(item.item_index) {
                if let Some(info) = guard.entities.items.get(&item.item_index) {
                    out.push(ServerMessage::NewItemInfo(ItemInfoView {
                        item_index: info.id,
                        name: info.name.clone(),
                        image: info.image,
                        kind: info.kind,
                    }));
                }
            }
        }
        for item in bag_items(&character.inventory) {
            out.push(ServerMessage::GainedItem(item_view(&guard, item)));
        }
        for (slot, item) in character.equipment.iter().enumerate() {
            if let Some(item) = item {
                out.push(ServerMessage::EquippedItem {
                    slot: slot as u8,
                    item: item_view(&guard, item),
                });
            }
        }
        for m in &character.magics {
            let info = guard.entities.magics.get(&m.spell);
            out.push(ServerMessage::NewMagic(ClientMagicView {
                spell: m.spell,
                name: info.map(|i| i.name.clone()).unwrap_or_else(|| format!("技能#{}", m.spell)),
                level: m.level,
                experience: m.experience,
                icon: info.map(|i| i.icon).unwrap_or(0),
                base_cost: info.map(|i| i.base_cost).unwrap_or(0),
                level_cost: info.map(|i| i.level_cost).unwrap_or(0),
                range: info.map(|i| i.range).unwrap_or(0),
                key: m.key,
                need1: info.map(|i| i.need1).unwrap_or(0),
                need2: info.map(|i| i.need2).unwrap_or(0),
                need3: info.map(|i| i.need3).unwrap_or(0),
                level1: info.map(|i| i.level1).unwrap_or(0),
                level2: info.map(|i| i.level2).unwrap_or(0),
                level3: info.map(|i| i.level3).unwrap_or(0),
            }));
        }
        out.push(ServerMessage::CharacterStats(stats_message(&guard, character)));
        out
    };
    {
        let guard = state.lock_recover();
        if let Some(session) = guard.sessions.get(&session_id) {
            for message in messages {
                let _ = session.tx.send(message.encode());
            }
        }
    }
}

/// 怪物死亡时按掉落文件掷骰，在原地生成地面物品或金币。
/// 幸运值会直接提高命中概率；稀有装备额外广播提示。
pub fn roll_drops(
    guard: &mut RuntimeState,
    monster_name: &str,
    x: i32,
    y: i32,
    luck: i32,
    monster_level: u16,
    rarity: u8,
    owner_session: Option<u64>,
    messages: &mut Vec<ServerMessage>,
) {
    // C# `MonsterObject.Drop`：地图带 NODROPMONSTER 时怪物死亡/清怪均不掉落。
    if guard.maps.iter()
        .any(|m| m.no_drop_monster && m.file.eq_ignore_ascii_case(&guard.current_map))
    {
        return;
    }
    let Some(entries) = guard.entities.drops.get(monster_name).cloned() else { return };
    let luck_bonus = luck.clamp(0, 20);
    let profile = guard.monster_rarity.profile(rarity);
    let mut spawned = 0;
    for entry in entries {
        if spawned >= 4 {
            break;
        }
        let is_gold = entry.item_name.eq_ignore_ascii_case("gold") || entry.item_name.contains("金币");
        // 稀有度掉落加成（C# `DropInfo.AttemptDrop` 的 percentage offset：提高命中率），
        // 再叠加幸运值；统一放大 100 倍避免浮点误差。
        let bonus = if is_gold { profile.gold_drop_bonus } else { profile.item_drop_bonus };
        let denominator = entry.denominator.max(1) as i64;
        let chance = (entry.numerator.max(1) as i64 * (100 + bonus.max(0) as i64)
            + luck_bonus as i64 * 100).min(denominator * 100);
        // numerator/denominator 是 Crystal 的 1/N 概率写法。
        if guard.rand() as i64 % (denominator * 100) >= chance {
            continue;
        }
        let nx = x + (guard.rand() as i32 % 3) - 1;
        let ny = y + (guard.rand() as i32 % 3) - 1;
        let object_id = guard.world.next_object_id;
        guard.world.next_object_id += 1;

        if is_gold {
            let base_amount = (entry.count.max(1) as u32)
                .saturating_mul(8 + monster_level as u32 * 3)
                .max(10);
            // C# `ApplyGoldModifier`：金币数量再乘以稀有度金币倍率。
            let amount = ((base_amount as f64) * profile.gold.max(0.0))
                .round().clamp(1.0, u32::MAX as f64) as u32;
            let owner_until = guard.time_ms + crate::state::DROP_OWNER_MS;
            let expire_at = guard.time_ms + crate::state::ITEM_TIME_OUT_MS;
            guard.world.ground_items.insert(object_id, crate::state::GroundItem {
                object_id,
                item: CharacterItem::default(),
                name: format!("金币×{amount}"),
                image: 0,
                grade: 0,
                x: nx,
                y: ny,
                from_monster: true,
                is_gold: true,
                gold_amount: amount,
                // C# `MonsterObject.DropGold`：`ItemObject.Owner = EXPOwner`，60 秒归属。
                owner_session,
                owner_until_ms: owner_until,
                expire_time_ms: expire_at,
            });
            messages.push(ServerMessage::ObjectGold { object_id, amount, x: nx, y: ny });
            spawned += 1;
            continue;
        }

        // 掉落文件里的物品名可能带括号后缀或空格，逐级退化匹配。
        let item_index = guard.entities.item_by_name.get(entry.item_name.trim())
            .copied()
            .or_else(|| {
                let base = entry.item_name.split('(').next().unwrap_or("").trim();
                guard.entities.item_by_name.iter()
                    .find(|(name, _)| name.starts_with(base) && !name.is_empty())
                    .map(|(_, id)| *id)
            })
            .unwrap_or(0);
        if item_index == 0 {
            continue;
        }
        let Some(item) = guard.make_item(item_index, entry.count) else { continue };
        let view = item_view(guard, &item);
        let owner_until = guard.time_ms + crate::state::DROP_OWNER_MS;
        let expire_at = guard.time_ms + crate::state::ITEM_TIME_OUT_MS;
        guard.world.ground_items.insert(object_id, crate::state::GroundItem {
            object_id,
            item,
            name: view.name.clone(),
            image: view.image,
            grade: view.grade,
            x: nx,
            y: ny,
            from_monster: true,
            is_gold: false,
            gold_amount: 0,
            // C# `MonsterObject.DropItem`：`ItemObject.Owner = EXPOwner`，60 秒归属。
            owner_session,
            owner_until_ms: owner_until,
            expire_time_ms: expire_at,
        });
        messages.push(ServerMessage::ObjectItem(ObjectItemPacket {
            object_id,
            name: view.name.clone(),
            name_colour: -1,
            x: nx,
            y: ny,
            image: view.image,
            grade: view.grade,
            from_monster: true,
        }));
        if view.grade >= 3 {
            messages.push(ServerMessage::Chat {
                message: format!("稀有装备掉落：{}", view.name), chat_type: 1,
            });
        }
        spawned += 1;
    }
}

/// 玩家拾取地面物品：object_id 为 0 时拾取身边最近的一件。
pub fn pick_up(
    state: &SharedState,
    logs: &SharedLog,
    session_id: u64,
    object_id: u32,
) {
    let mut to_session: Vec<ServerMessage> = Vec::new();
    let mut broadcast: Vec<ServerMessage> = Vec::new();
    let mut log_line = None;
    {
        let mut guard = state.lock_recover();
        let Some(session) = guard.sessions.get(&session_id) else { return };
        if session.stage != Stage::Game { return; }
        activate_player_world(&mut guard, session_id);
        let (account, index, px, py) = {
            let Some(session) = guard.sessions.get(&session_id) else { return };
            let Some(character) = session.account.as_ref()
                .and_then(|name| guard.accounts.get(name))
                .and_then(|a| a.characters.iter().find(|c| Some(c.index) == session.char_index))
            else { return };
            (session.account.clone(), session.char_index, character.x, character.y)
        };
        let target = if object_id != 0 {
            guard.world.ground_items.get(&object_id)
                .filter(|item| (item.x - px).abs() <= 2 && (item.y - py).abs() <= 2)
                .map(|item| item.object_id)
        } else {
            guard.world.ground_items.values()
                .filter(|item| (item.x - px).abs() <= 2 && (item.y - py).abs() <= 2)
                .min_by_key(|item| (item.x - px).abs() + (item.y - py).abs())
                .map(|item| item.object_id)
        };
        if let Some(target_id) = target {
            // C# `PlayerObject.PickUp:8331`：归属校验——`Owner != null && Owner != this
            // && !IsGroupMember(Owner)` 时失败并提示；`OwnerTime` 过期自动无归属。
            let owner_blocked = guard.world.ground_items.get(&target_id)
                .map(|g| {
                    g.owner_session.is_some_and(|owner| {
                        owner != session_id
                            && guard.time_ms < g.owner_until_ms
                            && !crate::pk::same_group(&guard, owner, session_id)
                    })
                })
                .unwrap_or(false);
            if owner_blocked {
                to_session.push(ServerMessage::Chat {
                    message: "无法拾取，该物品不属于你。".into(),
                    chat_type: 2, // ChatType.System
                });
                drop(guard);
                deliver(state, session_id, to_session);
                return;
            }
            let ground = guard.world.ground_items.remove(&target_id).unwrap();
            let name = ground.name.clone();
            let picked = ground.item.clone();
            if ground.is_gold {
                if let Some(character) = account.as_ref()
                    .and_then(|n| guard.accounts.get_mut(n))
                    .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == index))
                {
                    character.gold = character.gold.saturating_add(ground.gold_amount);
                    to_session.push(ServerMessage::GainGold {
                        amount: ground.gold_amount, total: character.gold,
                    });
                }
                broadcast.push(ServerMessage::ObjectRemove { object_id: target_id });
                log_line = Some(format!("[物品] 玩家拾取金币 {}", ground.gold_amount));
                let _ = (name, picked);
            } else {
            // 先算好 view 与模板属性（此时还没有对 guard.accounts 的可变借用）。
            let view = item_view(&guard, &picked);
            let (kind, effect, stack_size, item_kind) = guard.entities.items.get(&picked.item_index)
                .map(|i| (i.kind, i.effect, i.stack_size.max(1), i.kind))
                .unwrap_or((0, 0, 1, 0));
            let added = account.as_ref().and_then(|name| {
                guard.accounts.get_mut(name)
                    .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == index))
                    .map(|character| {
                        crate::state::bag_add_item(
                            &mut character.inventory, picked.clone(), kind, effect, stack_size,
                        )
                    })
            }).unwrap_or(false);
            if !added {
                guard.world.ground_items.insert(target_id, ground);
                to_session.push(ServerMessage::Chat {
                    message: "背包已满，无法拾取".into(), chat_type: 1,
                });
            } else {
                to_session.push(ServerMessage::NewItemInfo(ItemInfoView {
                    item_index: view.item_index,
                    name: view.name.clone(),
                    image: view.image,
                    kind: item_kind,
                }));
                to_session.push(ServerMessage::GainedItem(view));
                broadcast.push(ServerMessage::ObjectRemove { object_id: target_id });
                log_line = Some(format!("[物品] 玩家拾取 {name}"));
            }
            }
            guard.save_session(session_id);
        } else {
            to_session.push(ServerMessage::Chat {
                message: "附近没有可拾取的物品".into(), chat_type: 1,
            });
        }
    }
    for message in to_session {
        {
        let guard = state.lock_recover();
            if let Some(session) = guard.sessions.get(&session_id) {
                let _ = session.tx.send(message.encode());
            }
        }
    }
    if !broadcast.is_empty() {
        {
        let mut guard = state.lock_recover();
            crate::world::broadcast_locked(&mut guard, broadcast, Some(session_id));
        }
    }
    if let Some(line) = log_line {
        push_log(logs, line);
    }
}

/// C# `HumanObject.CanUseItem`（`Server/MirObjects/HumanObject.cs:1051`）：依次校验性别、职业与
/// `RequiredType/RequiredAmount`（等级/攻防上下限等）；返回失败提示对应的 `Localization` 键。
fn can_use_item_block(
    guard: &RuntimeState,
    character: &Character,
    info: &rustcrystal_common::data::ItemInfo,
) -> Option<&'static str> {
    if !info.gender_allowed(character.gender) {
        // C#：男角色不满足 `RequiredGender.Male` → NotFemale；女角色 → NotMale。
        return Some(if character.gender == 0 { "NotFemale" } else { "NotMale" });
    }
    if !info.class_allowed(character.class_id) {
        return Some(match character.class_id {
            0 => "WarriorsCannotUseItem",
            1 => "WizardsCannotUseItem",
            2 => "TaoistsCannotUseItem",
            3 => "AssassinsCannotUseItem",
            4 => "ArchersCannotUseItem",
            _ => "WarriorsCannotUseItem",
        });
    }
    let d = guard.derived_stats(character);
    let need = info.required_level;
    let level = character.level as i32;
    let key = match info.required_type {
        0 if level < need => "LowLevel",
        1 if d.max_ac < need => "YouNotEnoughAC",
        2 if d.max_mac < need => "YouNotEnoughMAC",
        3 if d.max_dc < need => "LowDC",
        4 if d.max_mc < need => "LowMC",
        5 if d.max_sc < need => "LowSC",
        6 if level > need => "YouExceededMaxLevel",
        7 if d.min_ac < need => "YouNoBaseAC",
        8 if d.min_mac < need => "YouNoBaseMAC",
        9 if d.min_dc < need => "YouNoBaseDC",
        10 if d.min_mc < need => "YouNoBaseMC",
        11 if d.min_sc < need => "YouNoBaseSC",
        _ => return None,
    };
    Some(key)
}

/// 使用背包物品（C# `PlayerObject.UseItem`，`Server/MirObjects/PlayerObject.cs:6589`）：
/// 物品存在 → 英雄专用技能书 → `CanUseItem` → 死亡 → 按 `ItemType` 分发；
/// 失败统一回 `S.UseItem { UniqueID, Success = false, Grid = Inventory }`。
/// 技能书：`Item.Shape` 为技能编号，加入技能表（不查重，与 C# 一致）并下发 `S.NewMagic`，消耗 1 本后回成功。
pub fn use_item(state: &SharedState, session_id: u64, unique_id: u64) {
    let mut to_session: Vec<ServerMessage> = Vec::new();
    {
        let mut guard = state.lock_recover();
        let Some(session) = guard.sessions.get(&session_id) else { return };
        let (account, index) = (session.account.clone(), session.char_index);
        // C# `MirGridType.Inventory`。
        let grid = 1u8;
        let fail = || ServerMessage::UseItem { unique_id, success: false, grid };
        // 先用不可变借用取出物品与模板，再获取角色的可变借用。
        let found = {
            let c = account.as_ref()
                .and_then(|name| guard.accounts.get(name))
                .and_then(|a| a.characters.iter().find(|c| Some(c.index) == index));
            c.and_then(|c| {
                bag_position_by_uid(&c.inventory, unique_id)
                    .map(|pos| (pos, c.inventory[pos].clone().unwrap(), c.clone()))
            })
        };
        let Some((pos, item, character)) = found else {
            to_session.push(fail());
            drop(guard);
            deliver(state, session_id, to_session);
            return;
        };
        let Some(info) = guard.entities.items.get(&item.item_index).cloned() else {
            to_session.push(fail());
            drop(guard);
            deliver(state, session_id, to_session);
            return;
        };
        // C# PlayerObject.cs:6612：英雄专用技能书放在 `CanUseItem` 之前，玩家双击只提示、不消耗、不学。
        if info.is_hero_book() {
            to_session.push(ServerMessage::Chat {
                message: "这是英雄技能书，只能由英雄学习。".into(),
                chat_type: 3, // ChatType.Hint
            });
            to_session.push(fail());
            drop(guard);
            deliver(state, session_id, to_session);
            return;
        }
        // C# PlayerObject.cs:6619：CanUseItem 性别/职业/需要条件校验，失败提示走 ChatType.System。
        if let Some(key) = can_use_item_block(&guard, &character, &info) {
            to_session.push(ServerMessage::Chat {
                message: guard.text(key),
                chat_type: 2, // ChatType.System
            });
            to_session.push(fail());
            drop(guard);
            deliver(state, session_id, to_session);
            return;
        }
        // C# PlayerObject.cs:6624：死亡状态不能用物品，复活卷轴（Scroll.Shape == 6）除外。
        if character.dead && !(info.kind == 17 && info.shape == 6) {
            to_session.push(fail());
            drop(guard);
            deliver(state, session_id, to_session);
            return;
        }
        // 技能书（C# `ItemType.Book = 20`）：`Item.Shape` 为技能编号，双击学习并消耗一本。
        if info.kind == 20 {
            let spell = info.shape as u8;
            // C# PlayerObject.cs:6897：`new UserMagic((Spell)Shape)` 后 `magic.Info == null` 直接回失败。
            if !guard.entities.magics.contains_key(&spell) {
                to_session.push(fail());
                drop(guard);
                deliver(state, session_id, to_session);
                return;
            }
            let magic = CharacterMagic { spell, level: 0, experience: 0, key: 0, cast_time_ms: 0 };
            let snapshot = {
                let Some(character) = account.as_ref()
                    .and_then(|name| guard.accounts.get_mut(name))
                    .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == index))
                else {
                    to_session.push(fail());
                    drop(guard);
                    deliver(state, session_id, to_session);
                    return;
                };
                // C# PlayerObject.cs:6903：`Info.Magics.Add(magic); SendMagicInfo(magic); RefreshStats();`
                // 不检查是否已学会（C# 真值源如此），随后统一消耗 1 本并回成功。
                character.magics.push(magic.clone());
                bag_consume_one(&mut character.inventory, pos);
                character.clone()
            };
            to_session.push(ServerMessage::NewMagic(magic_view(&guard, &magic)));
            to_session.push(ServerMessage::CharacterStats(stats_message(&guard, &snapshot)));
            to_session.push(ServerMessage::UseItem { unique_id, success: true, grid });
            guard.save_session(session_id);
            drop(guard);
            deliver(state, session_id, to_session);
            return;
        }
        // C# `switch (item.Info.Type)`（`PlayerObject.cs:6626-7213`）按 ItemType 分发；
        // 未提前 `return` 的分支统一走尾部：扣 1 件 + `S.DeleteItem` + `UseItem{Success=true}`。
        let (max_hp, max_mp) = {
            let Some(c) = account.as_ref()
                .and_then(|name| guard.accounts.get(name))
                .and_then(|a| a.characters.iter().find(|c| Some(c.index) == index))
            else { return };
            let derived = guard.derived_stats(c);
            (derived.max_hp, derived.max_mp)
        };
        let mut success = false;
        let mut buff_broadcast: Vec<ServerMessage> = Vec::new();
        let mut buff_direct: Vec<(u64, ServerMessage)> = Vec::new();
        match info.kind {
            13 => match info.shape { // `ItemType.Potion`
                0 => {
                    // C# PlayerObject.cs:6634-6639：普通药入 `PotHealthAmount`/`PotManaAmount`
                    // 缓冲，由 `ProcessRegen` 按 PotDelay(200ms) 平滑消耗，不立即回血。
                    let hp_gain = info.hp.clamp(0, u16::MAX as i32) as u16;
                    let mp_gain = info.mp.clamp(0, u16::MAX as i32) as u16;
                    if let Some(s) = guard.sessions.get_mut(&session_id) {
                        s.pot_health_amount = s.pot_health_amount.saturating_add(hp_gain);
                        s.pot_mana_amount = s.pot_mana_amount.saturating_add(mp_gain);
                    }
                    success = true;
                }
                1 => {
                    // C# PlayerObject.cs:6641：太阳水 `ChangeHP/ChangeMP` 立即恢复。
                    if let Some(character) = account.as_ref()
                        .and_then(|name| guard.accounts.get_mut(name))
                        .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == index))
                    {
                        character.hp = (character.hp + info.hp.max(0)).min(max_hp);
                        character.mp = (character.mp + info.mp.max(0)).min(max_mp);
                        let (hp, mp) = (character.hp, character.mp);
                        to_session.push(ServerMessage::HealthChanged { hp, mp });
                    }
                    success = true;
                }
                2 => {
                    // C# PlayerObject.cs:6643-6654：神秘水解锁一次诅咒装备卸下。
                    let already = guard.sessions.get(&session_id).map(|s| s.unlock_curse).unwrap_or(false);
                    if already {
                        to_session.push(ServerMessage::Chat {
                            message: guard.text("CanAlreadyUnequipCursedItem"),
                            chat_type: 3, // ChatType.Hint
                        });
                        to_session.push(fail());
                        guard.save_session(session_id);
                        drop(guard);
                        deliver(state, session_id, to_session);
                        return;
                    }
                    to_session.push(ServerMessage::Chat {
                        message: guard.text("CanNowUnequipCursedItem"),
                        chat_type: 3,
                    });
                    if let Some(s) = guard.sessions.get_mut(&session_id) {
                        s.unlock_curse = true;
                    }
                    success = true;
                }
                3 => {
                    // C# PlayerObject.cs:6656-6693：混合 Buff 药——按物品属性加对应 Buff，
                    // 时长 `Durability` 分钟。（Rust 未建模物品附加属性，取模板 Stats。）
                    let duration_ms = info.durability as i64 * 60_000;
                    let buff_groups: [(u8, u8, i32, u8); 9] = [
                        (rustcrystal_common::data::buff_type::IMPACT, rustcrystal_common::data::stat::MAX_DC, info.max_dc, rustcrystal_common::data::stat::MIN_DC),
                        (rustcrystal_common::data::buff_type::MAGIC, rustcrystal_common::data::stat::MAX_MC, info.max_mc, rustcrystal_common::data::stat::MIN_MC),
                        (rustcrystal_common::data::buff_type::TAOIST, rustcrystal_common::data::stat::MAX_SC, info.max_sc, rustcrystal_common::data::stat::MIN_SC),
                        (rustcrystal_common::data::buff_type::STORM, rustcrystal_common::data::stat::ATTACK_SPEED, info.attack_speed, 0),
                        (rustcrystal_common::data::buff_type::HEALTH_AID, rustcrystal_common::data::stat::HP, info.hp, 0),
                        (rustcrystal_common::data::buff_type::MANA_AID, rustcrystal_common::data::stat::MP, info.mp, 0),
                        (rustcrystal_common::data::buff_type::DEFENCE, rustcrystal_common::data::stat::MAX_AC, info.max_ac, rustcrystal_common::data::stat::MIN_AC),
                        (rustcrystal_common::data::buff_type::MAGIC_DEFENCE, rustcrystal_common::data::stat::MAX_MAC, info.max_mac, rustcrystal_common::data::stat::MIN_MAC),
                        (rustcrystal_common::data::buff_type::BAG_WEIGHT, rustcrystal_common::data::stat::BAG_WEIGHT, info.bag_weight, 0),
                    ];
                    let object_id = guard.sessions.get(&session_id).map(|s| s.object_id).unwrap_or(0);
                    let caster_name = character.name.clone();
                    for (kind, key_a, value_a, key_b) in buff_groups {
                        if value_a <= 0 { continue; }
                        let mut stats = vec![(key_a, value_a)];
                        if key_b != 0 {
                            let value_b = match key_b {
                                rustcrystal_common::data::stat::MIN_DC => info.min_dc,
                                rustcrystal_common::data::stat::MIN_MC => info.min_mc,
                                rustcrystal_common::data::stat::MIN_SC => info.min_sc,
                                rustcrystal_common::data::stat::MIN_AC => info.min_ac,
                                rustcrystal_common::data::stat::MIN_MAC => info.min_mac,
                                _ => 0,
                            };
                            if value_b != 0 { stats.push((key_b, value_b)); }
                        }
                        crate::magic::add_buff_player(
                            &mut guard, account.as_deref().unwrap_or(""), index.unwrap_or(0),
                            &caster_name, object_id, kind, duration_ms, stats, vec![],
                            &mut buff_direct, &mut buff_broadcast);
                    }
                    success = true;
                }
                4 => {
                    // C# PlayerObject.cs:6695-6700：经验卷 Buff——`ExpRatePercent = Luck`。
                    let duration_ms = info.durability as i64 * 60_000;
                    let object_id = guard.sessions.get(&session_id).map(|s| s.object_id).unwrap_or(0);
                    crate::magic::add_buff_player(
                        &mut guard, account.as_deref().unwrap_or(""), index.unwrap_or(0),
                        &character.name, object_id, rustcrystal_common::data::buff_type::EXP, duration_ms,
                        vec![(rustcrystal_common::data::stat::EXP_RATE_PERCENT, info.luck)], vec![],
                        &mut buff_direct, &mut buff_broadcast);
                    success = true;
                }
                5 => {
                    // C# PlayerObject.cs:6702-6707：掉落卷 Buff——`ItemDropRatePercent = Luck`。
                    let duration_ms = info.durability as i64 * 60_000;
                    let object_id = guard.sessions.get(&session_id).map(|s| s.object_id).unwrap_or(0);
                    crate::magic::add_buff_player(
                        &mut guard, account.as_deref().unwrap_or(""), index.unwrap_or(0),
                        &character.name, object_id, rustcrystal_common::data::buff_type::DROP, duration_ms,
                        vec![(rustcrystal_common::data::stat::ITEM_DROP_RATE_PERCENT, info.luck)], vec![],
                        &mut buff_direct, &mut buff_broadcast);
                    success = true;
                }
                _ => {
                    // C# 其余 Potion Shape 无内置语义（走脚本，未接入）。
                    to_session.push(ServerMessage::Chat {
                        message: format!("{} 暂不可使用", info.name), chat_type: 1,
                    });
                }
            },
            17 => match info.shape { // `ItemType.Scroll`
                0 | 1 | 2 => {
                    // C# PlayerObject.cs:6697-6729：传送类卷轴——DE 随机逃生（C# 本分叉
                    // `TeleportEscape:5230-5243` 实际取绑定点 ±100、20 次尝试）、
                    // TT 回城（绑定点）、RT 随机传送（全图随机可走格，`TeleportRandom`）。
                    let (bind_map, bx, by) = (character.bind_map.clone(), character.bind_x, character.bind_y);
                    let (cur_map, cx, cy) = (character.map.clone(), character.x, character.y);
                    let _ = (cx, cy);
                    let dest: Option<(String, i32, i32)> = match info.shape {
                        0 => match guard.grid_for_map(&bind_map) {
                            Some(grid) => {
                                let mut found = None;
                                for _ in 0..20 {
                                    let x = bx + (guard.rand() % 200) as i32 - 100;
                                    let y = by + (guard.rand() % 200) as i32 - 100;
                                    if grid.is_walkable(x, y) {
                                        found = Some((bind_map.clone(), x, y));
                                        break;
                                    }
                                }
                                found
                            }
                            None => None,
                        },
                        1 => match guard.grid_for_map(&bind_map) {
                            Some(grid) if grid.is_walkable(bx, by) => Some((bind_map.clone(), bx, by)),
                            _ => None,
                        },
                        _ => match guard.grid_for_map(&cur_map) {
                            Some(grid) => {
                                let mut found = None;
                                for _ in 0..200 {
                                    let x = (guard.rand() % grid.width.max(1) as u32) as i32;
                                    let y = (guard.rand() % grid.height.max(1) as u32) as i32;
                                    if grid.is_walkable(x, y) {
                                        found = Some((cur_map.clone(), x, y));
                                        break;
                                    }
                                }
                                found
                            }
                            None => None,
                        },
                    };
                    let Some((map, x, y)) = dest else {
                        // C# `if (!Teleport...) { Enqueue(p); return; }`：找不到落点不消耗。
                        to_session.push(fail());
                        guard.save_session(session_id);
                        drop(guard);
                        deliver(state, session_id, to_session);
                        return;
                    };
                    let object_id = guard.sessions.get(&session_id).map(|s| s.object_id).unwrap_or(0);
                    guard.pending_teleports.push(crate::state::PendingTeleport {
                        session_id,
                        account: account.clone().unwrap_or_default(),
                        char_index: index.unwrap_or(0),
                        object_id, spell: 0, map, x, y,
                    });
                    success = true;
                }
                3 => {
                    // C# PlayerObject.cs:6727-6733 `case 3: //BenedictionOil`：
                    // `TryLuckWeapon`（`HumanObject.cs:993-1050`）失败路径不消耗。
                    // 先掷骰再取角色可变借用（避免借用冲突；幸运模数在拿到 total 后再取）。
                    let curse_roll = guard.rand() % 20;
                    let luck_roll_raw = guard.rand();
                    let outcome = {
                        let Some(character) = account.as_ref()
                            .and_then(|name| guard.accounts.get_mut(name))
                            .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == index))
                        else { return };
                        match character.equipment[0].as_mut() {
                            // C#：无武器 → `Enqueue(p); return;`（不消耗）。
                            None => None,
                            Some(weapon) => {
                                // C#：`AddedStats[Stat.Luck] >= 7` 或 `Bind.DontUpgrade` → 失败不消耗。
                                let luck_key = rustcrystal_common::data::stat::LUCK;
                                let cur_luck = weapon.added_stat(luck_key);
                                if cur_luck >= 7
                                    || (info.bind & rustcrystal_common::data::bind_mode::DONT_UPGRADE) != 0 {
                                    None
                                } else {
                                    // C# `Settings.MaxLuck = 10`：诅咒下限 -10。
                                    let total_luck = (cur_luck + info.luck).max(1);
                                    let cursed = cur_luck > -10 && curse_roll == 0;
                                    let lucky = !cursed
                                        && (cur_luck <= 0 || luck_roll_raw % (10 * total_luck) as u32 == 0);
                                    if cursed {
                                        weapon.add_stat(luck_key, -1);
                                        Some(("WeaponCurse", 1u8))
                                    } else if lucky {
                                        weapon.add_stat(luck_key, 1);
                                        Some(("WeaponLuck", 3u8))
                                    } else {
                                        Some(("WeaponNoEffect", 3u8))
                                    }
                                }
                            }
                        }
                    };
                    let Some((text_key, chat_type)) = outcome else {
                        to_session.push(fail());
                        guard.save_session(session_id);
                        drop(guard);
                        deliver(state, session_id, to_session);
                        return;
                    };
                    to_session.push(ServerMessage::Chat {
                        message: guard.text(text_key), chat_type,
                    });
                    // C# `Enqueue(new S.RefreshItem { Item = item })`：刷新武器实例（Luck 变化）。
                    if let Some(w) = account.as_ref()
                        .and_then(|name| guard.accounts.get(name))
                        .and_then(|a| a.characters.iter().find(|c| Some(c.index) == index))
                        .and_then(|c| c.equipment[0].as_ref())
                    {
                        let slots_len = guard.entities.items.get(&w.item_index)
                            .map(|i| i.slots as usize).unwrap_or(0);
                        to_session.push(ServerMessage::RefreshItem {
                            item: item_view(&guard, w), slots_len,
                        });
                    }
                    success = true;
                }
                4 | 5 => {
                    // C# PlayerObject.cs:6731-6770：修理油 / 战神油——修复武器并发 `S.ItemRepaired`。
                    let Some(character) = account.as_ref()
                        .and_then(|name| guard.accounts.get_mut(name))
                        .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == index))
                    else { return };
                    let weapon = match character.equipment[0].as_mut() {
                        Some(w) if w.max_dura != w.current_dura => w,
                        // C#：无武器 / 持久已满 → `Enqueue(p); return;`（不消耗）。
                        _ => {
                            to_session.push(fail());
                            guard.save_session(session_id);
                            drop(guard);
                            deliver(state, session_id, to_session);
                            return;
                        }
                    };
                    if info.shape == 4 {
                        // `MaxDura -= Min(5000, MaxDura - CurrentDura) / 30`（部分修理会损上限）。
                        let gap = (weapon.max_dura - weapon.current_dura) as u32;
                        let reduce = (5000u32.min(gap) / 30) as u16;
                        weapon.max_dura = weapon.max_dura.saturating_sub(reduce);
                        weapon.current_dura = weapon.max_dura.min(weapon.current_dura.saturating_add(5000));
                        to_session.push(ServerMessage::Chat {
                            message: "武器部分修理。".into(), chat_type: 3,
                        });
                    } else {
                        weapon.current_dura = weapon.max_dura;
                        to_session.push(ServerMessage::Chat {
                            message: "武器完全修理。".into(), chat_type: 3,
                        });
                    }
                    to_session.push(ServerMessage::ItemRepaired {
                        unique_id: weapon.unique_id,
                        max_dura: weapon.max_dura,
                        current_dura: weapon.current_dura,
                    });
                    success = true;
                }
                6 => {
                    // C# PlayerObject.cs:6772-6783：复活卷轴——禁复活地图提示；
                    // 死亡时原地满血满蓝复活（`Revive(MaxHealth, true)`）。
                    let cur_map = character.map.clone();
                    let no_reincarnation = guard.maps.iter()
                        .find(|m| m.file == cur_map || m.title == cur_map
                            || m.index.to_string() == cur_map)
                        .map(|m| m.no_reincarnation).unwrap_or(false);
                    if no_reincarnation {
                        to_session.push(ServerMessage::Chat {
                            message: guard.text("CannotUseOnMap"), chat_type: 2,
                        });
                        to_session.push(fail());
                        guard.save_session(session_id);
                        drop(guard);
                        deliver(state, session_id, to_session);
                        return;
                    }
                    if character.dead {
                        if let Some(c) = account.as_ref()
                            .and_then(|name| guard.accounts.get_mut(name))
                            .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == index))
                        {
                            c.dead = false;
                            c.hp = max_hp;
                            c.mp = max_mp;
                            c.last_hitter = 0;
                        }
                        let object_id = guard.sessions.get(&session_id).map(|s| s.object_id).unwrap_or(0);
                        to_session.push(ServerMessage::Revived);
                        crate::world::broadcast_locked(&mut guard, vec![ServerMessage::ObjectRevived {
                            object_id, effect: true,
                        }], Some(session_id));
                    }
                    // C# 活着使用也落到底部统一扣件（无 else 分支）。
                    success = true;
                }
                12 => {
                    // C# PlayerObject.cs:6837-6878：彩票按 `Effect` 分级概率发金币
                    // （`Next(Effect*32)==1` 一等奖 100 万，依次 *16/8/4/2/1）。
                    let effect = info.effect.max(1) as u32;
                    let (prize, message) = {
                        let mut roll = |n: u32| n > 0 && guard.rand() % n == 1;
                        if roll(effect * 32) {
                            (1_000_000u32, "恭喜中一等奖：1000000 金币！")
                        } else if roll(effect * 16) {
                            (200_000, "恭喜中二等奖：200000 金币！")
                        } else if roll(effect * 8) {
                            (100_000, "恭喜中三等奖：100000 金币！")
                        } else if roll(effect * 4) {
                            (10_000, "恭喜中四等奖：10000 金币！")
                        } else if roll(effect * 2) {
                            (1_000, "恭喜中五等奖：1000 金币！")
                        } else if roll(effect) {
                            (500, "恭喜中六等奖：500 金币！")
                        } else {
                            (0, "未中奖，谢谢参与。")
                        }
                    };
                    if prize > 0 {
                        if let Some(c) = account.as_ref()
                            .and_then(|name| guard.accounts.get_mut(name))
                            .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == index))
                        {
                            c.gold = c.gold.saturating_add(prize);
                            to_session.push(ServerMessage::GainGold { amount: prize, total: c.gold });
                        }
                    }
                    to_session.push(ServerMessage::Chat { message: message.into(), chat_type: 3 });
                    success = true;
                }
                _ => {
                    // C# default：`CallDefaultNPC(UseItem, Shape)` 脚本段（未接入）；
                    // 祝福油（3）需物品附加属性建模，其余（7-11/13-15）依赖英雄/行会/喊话系统。
                    to_session.push(ServerMessage::Chat {
                        message: format!("{} 暂不可使用", info.name), chat_type: 1,
                    });
                }
            },
            _ => {
                to_session.push(ServerMessage::Chat {
                    message: format!("{} 暂不可使用", info.name), chat_type: 1,
                });
            }
        }
        if !buff_broadcast.is_empty() {
            crate::world::broadcast_locked(&mut guard,
                std::mem::take(&mut buff_broadcast), Some(session_id));
        }
        for (sid, message) in buff_direct {
            if sid == session_id {
                to_session.push(message);
            }
        }
        if success {
            if let Some(character) = account.as_ref()
                .and_then(|name| guard.accounts.get_mut(name))
                .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == index))
            {
                bag_consume_one(&mut character.inventory, pos);
            }
            to_session.push(ServerMessage::DeleteItem { unique_id, count: 1 });
            to_session.push(ServerMessage::UseItem { unique_id, success: true, grid });
        } else {
            to_session.push(ServerMessage::UseItem { unique_id, success: false, grid });
        }
        guard.save_session(session_id);
    }
    deliver(state, session_id, to_session);
}

/// 丢弃背包物品：在角色脚边生成地面物。
pub fn drop_item(state: &SharedState, session_id: u64, unique_id: u64, count: u16) {
    let mut to_session: Vec<ServerMessage> = Vec::new();
    let mut broadcast: Vec<ServerMessage> = Vec::new();
    {
        let mut guard = state.lock_recover();
        if !guard.sessions.contains_key(&session_id) { return; }
        activate_player_world(&mut guard, session_id);
        let (account, index, px, py) = {
            let Some(s) = guard.sessions.get(&session_id) else { return };
            let Some(c) = s.account.as_ref()
                .and_then(|n| guard.accounts.get(n))
                .and_then(|a| a.characters.iter().find(|c| Some(c.index) == s.char_index))
            else { return };
            (s.account.clone(), s.char_index, c.x, c.y)
        };
        // C# PlayerObject.cs:8240 / 8254：不可丢弃 / 丢弃销毁。
        let bind = {
            let Some(c) = account.as_ref()
                .and_then(|n| guard.accounts.get(n))
                .and_then(|a| a.characters.iter().find(|c| Some(c.index) == index))
            else { return };
            let Some(pos) = bag_position_by_uid(&c.inventory, unique_id) else { return };
            let item = c.inventory[pos].as_ref().unwrap();
            guard.entities.items.get(&item.item_index).map(|i| i.bind).unwrap_or(0)
        };
        if (bind & bind_mode::DONT_DROP) != 0 {
            return;
        }
        let destroy_on_drop = (bind & bind_mode::DESTROY_ON_DROP) != 0;
        let Some(character) = account.as_ref()
            .and_then(|n| guard.accounts.get_mut(n))
            .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == index))
        else { return };
        let Some(pos) = bag_position_by_uid(&character.inventory, unique_id) else { return };
        let mut item = character.inventory[pos].clone().unwrap();
        let drop_count = count.max(1).min(item.count);
        if item.count > drop_count {
            character.inventory[pos].as_mut().unwrap().count -= drop_count;
            // 分离出一个新唯一 ID 的堆叠。
            item.count = drop_count;
            item.unique_id = guard.next_item_id();
        } else {
            bag_take(&mut character.inventory, pos);
        }
        if !destroy_on_drop {
            let view = item_view(&guard, &item);
            let object_id = guard.world.next_object_id;
            guard.world.next_object_id += 1;
            let expire_at = guard.time_ms + crate::state::ITEM_TIME_OUT_MS;
            guard.world.ground_items.insert(object_id, crate::state::GroundItem {
                object_id, item, name: view.name.clone(), image: view.image,
                grade: view.grade, x: px, y: py, from_monster: false,
                is_gold: false, gold_amount: 0,
                // C# `ItemObject`（玩家丢弃，非死亡掉落）：无归属，`ItemTimeOut(30)` 分钟消失。
                owner_session: None, owner_until_ms: 0,
                expire_time_ms: expire_at,
            });
            broadcast.push(ServerMessage::ObjectItem(ObjectItemPacket {
                object_id, name: view.name, name_colour: -1, x: px, y: py,
                image: view.image, grade: view.grade, from_monster: false,
            }));
        }
        to_session.push(ServerMessage::DeleteItem { unique_id, count: drop_count });
        guard.save_session(session_id);
    }
    deliver(state, session_id, to_session);
    if !broadcast.is_empty() {
        {
        let mut guard = state.lock_recover();
            crate::world::broadcast_locked(&mut guard, broadcast, Some(session_id));
        }
    }
}

/// 对目标怪物结算一次伤害，处理死亡与掉落。
/// 返回 (怪物名, 经验, 是否死亡, 击杀归属会话)——归属即 C# `EXPOwner`（最后命中者）。
#[allow(clippy::type_complexity)]
pub(crate) fn damage_monster(
    guard: &mut RuntimeState,
    target_id: u32,
    damage: i32,
    attacker_id: u32,
    _direction: u8,
    monster_level: u16,
    luck: i32,
    broadcast: &mut Vec<ServerMessage>,
) -> Option<(String, u32, bool, Option<u64>)> {
    let (tx, ty, tdir, name, exp, max_hp, rarity) = {
        let monster = guard.world.monsters.get(&target_id)?;
        // 城镇守卫（C# Guard/ArcherGuard）的 Attacked/Struck 不接受伤害。
        if monster.is_pet || is_invulnerable_guard_ai(monster.ai) {
            return None;
        }
        (monster.x, monster.y, monster.direction, monster.name.clone(),
         monster.exp, monster.max_hp, monster.rarity)
    };
    // C# `MonsterObject.Attacked`：每次命中更新 `LastHitter`（死亡时成为 `EXPOwner`）。
    let attacker_session = guard.sessions.values()
        .find(|s| s.object_id == attacker_id && s.stage == Stage::Game)
        .map(|s| s.id);
    let (hp_after, dead) = {
        let monster = guard.world.monsters.get_mut(&target_id)?;
        monster.hp -= damage;
        if let Some(sid) = attacker_session {
            monster.exp_owner_session = Some(sid);
        }
        (monster.hp, monster.hp <= 0)
    };
    broadcast.push(ServerMessage::ObjectStruck {
        object_id: target_id, attacker_id, x: tx, y: ty, direction: tdir,
    });
    broadcast.push(ServerMessage::DamageIndicator { damage, kind: 0, object_id: target_id });
    let exp_owner = if dead {
        // 死亡即下榜并归还刷怪点名额；补刷由刷怪点计时器生成新 object_id 的怪物。
        let owner = guard.world.monsters.get(&target_id)
            .and_then(|m| m.exp_owner_session);
        crate::world::remove_monster(guard, target_id);
        broadcast.push(ServerMessage::ObjectDied {
            object_id: target_id, x: tx, y: ty, direction: tdir, kind: 0,
        });
        broadcast.push(ServerMessage::ObjectRemove { object_id: target_id });
        roll_drops(guard, &name, tx, ty, luck, monster_level, rarity, owner, broadcast);
        owner
    } else {
        broadcast.push(ServerMessage::ObjectHealth {
            object_id: target_id,
            percent: (hp_after * 100 / max_hp.max(1)).clamp(0, 100) as u8,
            expire: 0,
        });
        None
    };
    Some((name, if dead { exp } else { 0 }, dead, exp_owner))
}

/// 根据角色当前职业等级基础、装备与 Buff 生成属性面板包。
pub fn stats_message(guard: &RuntimeState, character: &Character) -> CharacterStatsView {
    let d = guard.derived_stats(character);
    CharacterStatsView {
        max_hp: d.max_hp,
        max_mp: d.max_mp,
        min_dc: d.min_dc,
        max_dc: d.max_dc,
        min_mc: d.min_mc,
        max_mc: d.max_mc,
        min_sc: d.min_sc,
        max_sc: d.max_sc,
        min_ac: d.min_ac,
        max_ac: d.max_ac,
        luck: d.luck,
        crit: d.crit,
        lifesteal: d.lifesteal,
        gold: character.gold,
        min_mac: d.min_mac,
        max_mac: d.max_mac,
        attack_speed: d.attack_speed,
        accuracy: d.accuracy,
        agility: d.agility,
        crit_damage: d.crit_damage,
        magic_resist: d.magic_resist,
        poison_resist: d.poison_resist,
        health_recovery: d.health_recovery,
        spell_recovery: d.spell_recovery,
        poison_recovery: d.poison_recovery,
        holy: d.holy,
        freezing: d.freezing,
        poison_attack: d.poison_attack,
        bag_weight: d.bag_weight,
        wear_weight: d.wear_weight,
        hand_weight: d.hand_weight,
        cur_bag_weight: d.cur_bag_weight,
        cur_wear_weight: d.cur_wear_weight,
        cur_hand_weight: d.cur_hand_weight,
        max_experience: d.max_experience,
        exp: d.exp,
        bag_slots: d.bag_slots,
        free_slots: d.free_slots,
    }
}

fn deliver(state: &SharedState, session_id: u64, messages: Vec<ServerMessage>) {
    if messages.is_empty() { return; }
    {
        let guard = state.lock_recover();
        if let Some(session) = guard.sessions.get(&session_id) {
            for message in messages { let _ = session.tx.send(message.encode()); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    /// `use_item` 测试环境：建立账号/会话并注入背包物品，返回消息接收端。
    fn use_item_env(
        state: &SharedState,
        item_index: i32,
        configure: impl FnOnce(&mut Character),
    ) -> std::sync::mpsc::Receiver<Vec<u8>> {
        let (tx, rx) = std::sync::mpsc::sync_channel(256);
        let mut guard = state.lock().unwrap();
        guard.start_map = "0".into();
        guard.current_map = "0".into();
        let mut c = character_with(vec![None; 14]);
        configure(&mut c);
        c.inventory.push(Some(CharacterItem {
            unique_id: 11, item_index, count: 1,
            current_dura: 100, max_dura: 100,
            ..Default::default()
        }));
        guard.accounts.insert("p".into(), crate::state::Account {
            password_hash: 0, characters: vec![c], ..Default::default()
        });
        guard.sessions.insert(1, crate::state::Session {
            id: 1, ip: "127.0.0.1".into(), nonce: String::new(), stage: crate::state::Stage::Game,
            account: Some("p".into()), char_index: Some(1), object_id: 1,
            npc_object_id: None, npc_page: String::new(), npc_input_str: None,
            allow_group: true, group_invite: None, marriage_invite: None,
            divorce_invite: None, mentor_invite: None, world_map_setup_sent: false,
            next_teleport_at: None, next_attack_at: None, visible: Default::default(),
            world_ready: true, allow_trade: true, trade_invite: None, trade_partner: None,
            trade_items: vec![None; 10], trade_gold: 0, trade_locked: false, next_trade_at: None,
            unlock_curse: false, is_gm: false, gm_login: false,
            pot_health_amount: 0, pot_mana_amount: 0, pot_time_ms: 0,
            tx: crate::state::SessionOutbox::for_test(tx),
        });
        rx
    }

    fn drain(rx: &std::sync::mpsc::Receiver<Vec<u8>>) -> Vec<ServerMessage> {
        use rustcrystal_common::protocol::{decode_server, take_frames};
        let mut buffer = Vec::new();
        while let Ok(payload) = rx.try_recv() {
            buffer.extend_from_slice(&payload);
        }
        take_frames(&mut buffer).unwrap().into_iter()
            .filter_map(|(id, body)| decode_server(id, &body).unwrap())
            .collect()
    }

    /// 真实地图 "0" 的第一个可走格（传送类测试的确定性落点）。
    fn first_walkable(state: &SharedState) -> (i32, i32) {
        let mut guard = state.lock().unwrap();
        let grid = guard.grid_for_map("0").expect("测试地图 0");
        for y in 0..grid.height as i32 {
            for x in 0..grid.width as i32 {
                if grid.is_walkable(x, y) {
                    return (x, y);
                }
            }
        }
        unreachable!("地图 0 无可走格");
    }

    fn test_state() -> Arc<Mutex<RuntimeState>> {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let accounts = PathBuf::from("target").join("rustcrystal-test-looks-accounts.txt");
        let _ = std::fs::remove_file(&accounts);
        Arc::new(Mutex::new(RuntimeState::new(&root, accounts, true)))
    }

    fn character_with(equipment: Vec<Option<CharacterItem>>) -> Character {
        Character {
            index: 1, name: "外观测试".into(), gender: 1, class_id: 0, level: 20,
            x: 0, y: 0, direction: 0, map: "0".into(), hp: 100, mp: 100, exp: 0, gold: 0,
            pk_points: 0, a_mode: 0, p_mode: 0, dead: false, brown_until_ms: 0,
            pk_point_at_ms: 0, last_hitter: 0, last_hit_at_ms: 0,
            bind_map: "0".into(), bind_x: 0, bind_y: 0,
            inventory: Vec::new(), equipment, magics: Vec::new(), buffs: Vec::new(),
            lover_index: 0, lover_date: 0, mentor_index: 0, mentee_exp: 0,
            allow_marriage: true, allow_mentor: true,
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
        }
    }

    #[test]
    fn looks_follow_equipped_weapon_and_armour() {
        let state = test_state();
        let guard = state.lock().unwrap();
        // 空装备：空手(-1)、默认布衣外观 0、无特效。
        assert_eq!(character_looks(&guard, &character_with(vec![None; 14])), (-1, 0, 0, 0));
        // 祈祷之刃（id 1，Shape 13）+ 天龙不死圣铠（id 45，Shape 10，Effect 2）。
        let mut equipment = vec![None; 14];
        equipment[0] = Some(CharacterItem {
            unique_id: 1, item_index: 1, count: 1, current_dura: 10, max_dura: 10,
            ..Default::default()
        });
        equipment[1] = Some(CharacterItem {
            unique_id: 2, item_index: 45, count: 1, current_dura: 30, max_dura: 30,
            ..Default::default()
        });
        assert_eq!(character_looks(&guard, &character_with(equipment.clone())), (13, 0, 10, 2));
        // 持久归零的装备不再参与外观（C# RefreshEquipmentStats 的 `CurrentDura == 0` 跳过）。
        equipment[1].as_mut().unwrap().current_dura = 0;
        assert_eq!(character_looks(&guard, &character_with(equipment)), (13, 0, 0, 0));
        // item_view 带上 shape/effect 供客户端纸娃娃使用。
        let view = item_view(&guard, &CharacterItem {
            unique_id: 2, item_index: 45, count: 1, current_dura: 30, max_dura: 30,
            ..Default::default()
        });
        assert_eq!((view.shape, view.effect), (10, 2));
        drop(guard);
        let _ = std::fs::remove_file(PathBuf::from("target").join("rustcrystal-test-looks-accounts.txt"));
    }

    #[test]
    fn can_use_item_follows_csharp_gender_class_and_requirement_order() {
        let state = test_state();
        let guard = state.lock().unwrap();
        // 真实数据：基本剑术 973（战士、7 级）、火球术 990（法师、7 级）、
        // 天龙不死圣衣 51（需要女性）、井中月 245（RequiredType.MaxDC = 30）。
        let book_fencing = guard.entities.items.get(&973).expect("基本剑术技能书");
        let book_fireball = guard.entities.items.get(&990).expect("火球术技能书");
        let armour_f = guard.entities.items.get(&51).expect("天龙不死圣衣");
        let sword = guard.entities.items.get(&245).expect("井中月");
        assert!(!book_fencing.is_hero_book());
        assert!(guard.entities.items.get(&1641).expect("英雄基本剑术").is_hero_book());

        let mut c = character_with(vec![None; 14]);
        c.level = 1;
        c.class_id = 0;
        c.gender = 0;
        // 战士 1 级用基本剑术书 → 等级不足（C# HumanObject.CanUseItem:1114）。
        assert_eq!(can_use_item_block(&guard, &c, book_fencing), Some("LowLevel"));
        // 法师用战士技能书：职业校验在需要条件之前，45 级也仍是「法师不能使用该物品」。
        c.class_id = 1;
        c.level = 45;
        assert_eq!(can_use_item_block(&guard, &c, book_fencing), Some("WizardsCannotUseItem"));
        // 法师学火球术：同职业同等级要求 → 通过。
        assert_eq!(can_use_item_block(&guard, &c, book_fireball), None);
        // 其余职业提示文案。
        for (class_id, key) in [
            (0u8, "WarriorsCannotUseItem"),
            (2, "TaoistsCannotUseItem"),
            (3, "AssassinsCannotUseItem"),
            (4, "ArchersCannotUseItem"),
        ] {
            c.class_id = class_id;
            assert_eq!(can_use_item_block(&guard, &c, book_fireball), Some(key));
        }
        // 性别：男角色用女性专属衣服 → NotFemale（C# 男分支文案）；女角色不再报性别错误。
        c.class_id = 0;
        c.level = 40;
        c.gender = 0;
        assert_eq!(can_use_item_block(&guard, &c, armour_f), Some("NotFemale"));
        c.gender = 1;
        assert_ne!(can_use_item_block(&guard, &c, armour_f), Some("NotFemale"));
        c.gender = 0;
        // RequiredType.MaxDC：井中月要求最大攻击 30；低攻战士被拦（LowDC），满级应通过。
        c.level = 1;
        let low = guard.derived_stats(&c);
        assert!(low.max_dc < 30, "1 级战士最大攻击应低于 30，实际 {}", low.max_dc);
        assert_eq!(can_use_item_block(&guard, &c, sword), Some("LowDC"));
        c.level = 500;
        let high = guard.derived_stats(&c);
        assert!(high.max_dc >= 30, "500 级战士最大攻击应达到 30，实际 {}", high.max_dc);
        assert_eq!(can_use_item_block(&guard, &c, sword), None);
        // 死亡状态由 use_item 单独检查（C# PlayerObject.cs:6624），不在 CanUseItem 内。
        assert_eq!(can_use_item_block(&guard, &c, book_fencing), None);
    }

    /// C# `ItemType.Potion.Shape==0`（PlayerObject.cs:6634-6639）：普通药不立即回血，
    /// 累积进 `PotHealthAmount`/`PotManaAmount`，由 `ProcessRegen` 按 PotDelay 平滑消耗。
    #[test]
    fn use_item_potion_shape0_pools_into_regen_buffer() {
        let state = test_state();
        // 真实数据：金创药(小) 658（Shape 0）。
        let (hp_gain, mp_gain) = {
            let guard = state.lock().unwrap();
            let info = guard.entities.items.get(&658).expect("金创药(小)");
            (info.hp.max(0) as u16, info.mp.max(0) as u16)
        };
        let rx = use_item_env(&state, 658, |c| {
            c.hp = 10;
            c.mp = 10;
        });
        crate::items::use_item(&state, 1, 11);
        let messages = drain(&rx);
        assert!(messages.iter().any(|m| matches!(m,
            ServerMessage::UseItem { success: true, grid: 1, .. })), "UseItem 成功回包：{:?}", messages);
        assert!(messages.iter().any(|m| matches!(m, ServerMessage::DeleteItem { unique_id: 11, count: 1 })));
        {
            let guard = state.lock().unwrap();
            let c = guard.accounts.get("p").unwrap().characters[0].clone();
            assert_eq!(c.hp, 10, "普通药不立即回血");
            let s = guard.sessions.get(&1).unwrap();
            assert_eq!(s.pot_health_amount, hp_gain, "HP 入缓冲");
            assert_eq!(s.pot_mana_amount, mp_gain, "MP 入缓冲");
            assert!(guard.accounts.get("p").unwrap().characters[0].inventory.iter()
                .all(|slot| slot.is_none()), "消耗背包物品");
        }
        // ProcessRegen：PotDelay(200ms) 后按 `5 + Level/10` 平滑消耗缓冲。
        {
            let mut guard = state.lock().unwrap();
            guard.time_ms += 250;
            let mut direct = Vec::new();
            let mut broadcast = Vec::new();
            crate::magic::process_heal_regen(&mut guard, "0", &mut direct, &mut broadcast);
            let c = guard.accounts.get("p").unwrap().characters[0].clone();
            let per_tick = 5 + (c.level as i32 / 10);
            let expect_drain = per_tick.min(hp_gain as i32);
            assert_eq!(c.hp, 10 + expect_drain, "回血 = 缓冲每跳消耗量");
            let s = guard.sessions.get(&1).unwrap();
            assert_eq!(s.pot_health_amount, hp_gain - expect_drain as u16, "缓冲递减");
        }
    }

    /// C# `ItemType.Scroll.Shape==1`（回城卷，PlayerObject.cs:6706-6715）：
    /// 排队传送到绑定点；`Shape==2`（随机传送卷）排队传送到全图随机可走格。
    #[test]
    fn use_item_scroll_teleports_queue_pending_teleport() {
        let state = test_state();
        let (wx, wy) = first_walkable(&state);
        // 1) 回城卷 → 绑定点。
        let rx = use_item_env(&state, 719, |c| {
            c.bind_x = wx;
            c.bind_y = wy;
            c.x = wx + 5;
            c.y = wy + 5;
        });
        crate::items::use_item(&state, 1, 11);
        let messages = drain(&rx);
        assert!(messages.iter().any(|m| matches!(m, ServerMessage::UseItem { success: true, grid: 1, .. })));
        {
            let guard = state.lock().unwrap();
            let tp = guard.pending_teleports.last().expect("回城卷应排队传送");
            assert_eq!((tp.map.as_str(), tp.x, tp.y), ("0", wx, wy), "传送到绑定点");
            assert_eq!(tp.spell, 0, "卷轴传送无 StormEscape 特效");
        }
        // 2) 随机传送卷 → 当前地图随机可走格。
        let rx = use_item_env(&state, 717, |c| {
            c.bind_x = wx;
            c.bind_y = wy;
        });
        crate::items::use_item(&state, 1, 11);
        let _ = drain(&rx);
        {
            let mut guard = state.lock().unwrap();
            let (tp_map, tp_x, tp_y) = {
                let tp = guard.pending_teleports.last().expect("随机传送卷应排队传送");
                (tp.map.clone(), tp.x, tp.y)
            };
            assert_eq!(tp_map, "0");
            let grid = guard.grid_for_map("0").unwrap();
            assert!(grid.is_walkable(tp_x, tp_y), "落点必须可走");
        }
    }

    /// C# `ItemType.Scroll.Shape==4`（修理油，PlayerObject.cs:6741-6754）：
    /// `MaxDura -= Min(5000, MaxDura - CurrentDura) / 30`、`CurrentDura += 5000`，
    /// 发 `S.ItemRepaired`；持久已满时不消耗。
    #[test]
    fn use_item_repair_oil_partial_repair_and_full_oil() {
        let state = test_state();
        // 1) 修理油：部分修理。
        let rx = use_item_env(&state, 706, |c| {
            c.equipment[0] = Some(CharacterItem {
                unique_id: 99, item_index: 1, count: 1,
                current_dura: 2000, max_dura: 10000,
                ..Default::default()
            });
        });
        crate::items::use_item(&state, 1, 11);
        let messages = drain(&rx);
        assert!(messages.iter().any(|m| matches!(m,
            ServerMessage::ItemRepaired { unique_id: 99, max_dura: 9834, current_dura: 7000 })),
            "部分修理：上限 -min(5000,8000)/30、持久 +5000：{:?}", messages);
        // 2) 战神油：完全修理（真实数据 707 战神油 Shape 0？C# WarGodOil 为 Shape 5）。
        let shape5 = {
            let guard = state.lock().unwrap();
            guard.entities.items.iter().find(|(_, i)| i.kind == 17 && i.shape == 5)
                .map(|(id, _)| *id)
        };
        if let Some(item_index) = shape5 {
            let rx = use_item_env(&state, item_index, |c| {
                c.equipment[0] = Some(CharacterItem {
                    unique_id: 99, item_index: 1, count: 1,
                    current_dura: 2000, max_dura: 10000,
                    ..Default::default()
                });
            });
            crate::items::use_item(&state, 1, 11);
            let messages = drain(&rx);
            assert!(messages.iter().any(|m| matches!(m,
                ServerMessage::ItemRepaired { unique_id: 99, max_dura: 10000, current_dura: 10000 })),
                "战神油完全修理：{:?}", messages);
        }
        // 3) 持久已满：不消耗、回失败（C# `MaxDura == CurrentDura` → return）。
        let rx = use_item_env(&state, 706, |c| {
            c.equipment[0] = Some(CharacterItem {
                unique_id: 99, item_index: 1, count: 1,
                current_dura: 10000, max_dura: 10000,
                ..Default::default()
            });
        });
        crate::items::use_item(&state, 1, 11);
        let messages = drain(&rx);
        assert!(messages.iter().any(|m| matches!(m, ServerMessage::UseItem { success: false, .. })));
        {
            let guard = state.lock().unwrap();
            assert!(guard.accounts.get("p").unwrap().characters[0].inventory[0].is_some(),
                "持久已满不消耗修理油");
        }
    }

    /// C# `HumanObject.TryLuckWeapon`（`HumanObject.cs:993-1050`，祝福油 Scroll Shape 3）：
    /// 无武器/已到 +7/`DontUpgrade` 不消耗；其余 1/20 诅咒（下限 -10）、
    /// `Luck<=0` 或 1/(10×总幸运) 幸运，均刷新 `S.RefreshItem`。
    #[test]
    fn use_item_benediction_oil_try_luck_weapon() {
        let state = test_state();
        // 1) 无武器：失败不消耗。
        let rx = use_item_env(&state, 709, |_| {});
        crate::items::use_item(&state, 1, 11);
        let messages = drain(&rx);
        assert!(messages.iter().any(|m| matches!(m, ServerMessage::UseItem { success: false, .. })));
        {
            let guard = state.lock().unwrap();
            assert!(guard.accounts.get("p").unwrap().characters[0].inventory[0].is_some(),
                "无武器不消耗祝福油");
        }
        // 2) 武器 Luck 已到 +7：失败不消耗（C# `>= 7`）。
        let rx = use_item_env(&state, 709, |c| {
            c.equipment[0] = Some(CharacterItem {
                unique_id: 99, item_index: 1, count: 1,
                current_dura: 1000, max_dura: 1000,
                added_stats: vec![(rustcrystal_common::data::stat::LUCK, 7)],
                ..Default::default()
            });
        });
        crate::items::use_item(&state, 1, 11);
        let messages = drain(&rx);
        assert!(messages.iter().any(|m| matches!(m, ServerMessage::UseItem { success: false, .. })));
        {
            let guard = state.lock().unwrap();
            let w = guard.accounts.get("p").unwrap().characters[0].equipment[0].as_ref().unwrap();
            assert_eq!(w.added_stat(rustcrystal_common::data::stat::LUCK), 7);
            assert!(guard.accounts.get("p").unwrap().characters[0].inventory[0].is_some(),
                "+7 上限不消耗祝福油");
        }
        // 3) 反复使用：Luck 只能在 [-10, 7] 区间变化，成功使用会消耗油并刷新 S.RefreshItem。
        let mut changed = false;
        let mut luck = 0i32;
        for _ in 0..300 {
            let cur = luck;
            let rx = use_item_env(&state, 709, |c| {
                // 到 +7 后归零重测（绕开上限失败分支）。
                let start = if cur >= 7 { 0 } else { cur };
                c.equipment[0] = Some(CharacterItem {
                    unique_id: 99, item_index: 1, count: 1,
                    current_dura: 1000, max_dura: 1000,
                    added_stats: if start == 0 {
                        Vec::new()
                    } else {
                        vec![(rustcrystal_common::data::stat::LUCK, start)]
                    },
                    ..Default::default()
                });
            });
            crate::items::use_item(&state, 1, 11);
            let messages = drain(&rx);
            let guard = state.lock().unwrap();
            let c = guard.accounts.get("p").unwrap().characters[0].clone();
            let Some(w) = c.equipment[0].as_ref() else { break };
            luck = w.added_stat(rustcrystal_common::data::stat::LUCK);
            assert!((-10..=7).contains(&luck), "武器幸运应在 [-10,7]：{luck}");
            if luck != 0 {
                changed = true;
                assert!(messages.iter().any(|m| matches!(m, ServerMessage::RefreshItem { .. })),
                    "幸运变化应刷新 S.RefreshItem：{:?}", messages);
                assert!(messages.iter().any(|m| matches!(m, ServerMessage::UseItem { success: true, .. })));
                // 幸运变化后油已被消耗（背包槽 0 为空）。
                assert!(c.inventory[0].is_none(), "成功使用应消耗祝福油");
                break;
            }
        }
        assert!(changed, "300 次内武器幸运应发生变化（原版 1/20 诅咒 + 高概率幸运）");
    }


    /// C# `ItemType.Scroll.Shape==6`（复活卷轴，PlayerObject.cs:6772-6783）：
    /// 死亡时原地满血满蓝复活（`Revive(MaxHealth, true)`），广播 `ObjectRevived`。
    #[test]
    fn use_item_resurrection_scroll_revives_in_place() {
        let state = test_state();
        let rx = use_item_env(&state, 1286, |c| {
            c.dead = true;
            c.hp = 0;
            c.mp = 0;
        });
        crate::items::use_item(&state, 1, 11);
        let messages = drain(&rx);
        assert!(messages.iter().any(|m| matches!(m, ServerMessage::Revived)), "S.Revived");
        assert!(messages.iter().any(|m| matches!(m,
            ServerMessage::UseItem { success: true, grid: 1, .. })));
        {
            let guard = state.lock().unwrap();
            let c = guard.accounts.get("p").unwrap().characters[0].clone();
            assert!(!c.dead, "复活");
            assert!(c.hp > 0 && c.mp > 0, "满血满蓝");
            assert_eq!(c.map, "0", "原地复活不换图");
        }
    }
}
