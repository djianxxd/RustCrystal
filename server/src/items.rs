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
        // C# `PlayerObject.cs:6645..6654`：神秘水（ItemType.Potion.Shape == 2）解锁一次诅咒装备卸下。
        if info.kind == 13 && info.shape == 2 {
            let already = guard.sessions.get(&session_id).map(|s| s.unlock_curse).unwrap_or(false);
            if already {
                to_session.push(ServerMessage::Chat {
                    message: guard.text("CanAlreadyUnequipCursedItem"),
                    chat_type: 3,
                });
                to_session.push(fail());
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
            if let Some(character) = account.as_ref()
                .and_then(|name| guard.accounts.get_mut(name))
                .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == index))
            {
                bag_consume_one(&mut character.inventory, pos);
            }
            to_session.push(ServerMessage::DeleteItem { unique_id, count: 1 });
            guard.save_session(session_id);
            drop(guard);
            deliver(state, session_id, to_session);
            return;
        }
        let (max_hp, max_mp) = {
            let Some(c) = account.as_ref()
                .and_then(|name| guard.accounts.get(name))
                .and_then(|a| a.characters.iter().find(|c| Some(c.index) == index))
            else { return };
            let derived = guard.derived_stats(c);
            (derived.max_hp, derived.max_mp)
        };
        let Some(character) = account.as_ref()
            .and_then(|name| guard.accounts.get_mut(name))
            .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == index))
        else { return };
        let is_hp = info.name.contains("金创药") || info.hp > 0;
        let is_mp = info.name.contains("魔法药") || info.mp > 0;
        if is_hp || is_mp {
            let heal = if is_hp { info.hp.max(1) } else { 0 };
            let mana = if is_mp { info.mp.max(1) } else { 0 };
            character.hp = (character.hp + heal).min(max_hp);
            character.mp = (character.mp + mana).min(max_mp);
            // 消耗一个（堆叠则数量 -1，否则清空槽位）。
            bag_consume_one(&mut character.inventory, pos);
            to_session.push(ServerMessage::DeleteItem { unique_id, count: 1 });
            to_session.push(ServerMessage::HealthChanged { hp: character.hp, mp: character.mp });
            to_session.push(ServerMessage::Chat {
                message: format!("使用 {}，HP+{} MP+{}", info.name, heal, mana), chat_type: 1,
            });
            let snapshot = character.clone();
            to_session.push(ServerMessage::CharacterStats(stats_message(&guard, &snapshot)));
        } else {
            to_session.push(ServerMessage::Chat {
                message: format!("{} 暂不可使用", info.name), chat_type: 1,
            });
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
}
