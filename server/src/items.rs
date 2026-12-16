//! 背包、装备、技能与怪物掉落：纵切实现。
//! 所有状态写入都在持有 RuntimeState 锁时完成，发包在放锁后统一发出。

use crate::net::{push_log, SharedLog, SharedState};
use crate::state::{Character, CharacterBuff, CharacterItem, RuntimeState, Stage};
use rustcrystal_common::data::{is_invulnerable_guard_ai, MagicEffect};
use rustcrystal_common::protocol::{
    CharacterStatsView, ClientMagicView, ItemInfoView, ObjectItemPacket, ServerMessage, UserItemView,
};
use std::time::{Duration, Instant};

/// 操作角色物品/技能前，把该角色所在地图切为活动世界。
fn activate_player_world(guard: &mut RuntimeState, session_id: u64) {
    if let Some(map) = guard.character_map(session_id) {
        guard.activate_world(&map);
    }
}

/// 把角色背包里的物品实例转成客户端视图。
pub fn item_view(guard: &RuntimeState, item: &CharacterItem) -> UserItemView {
    guard.entities.items.get(&item.item_index).map(|info| UserItemView {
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
fn broadcast_looks(guard: &RuntimeState, session_id: u64, object_id: u32,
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

/// 进图时把背包、装备、金币和技能下发给客户端。
pub fn send_loadout(state: &SharedState, session_id: u64) {
    let messages: Vec<ServerMessage> = {
        let guard = state.lock().unwrap();
        let Some(session) = guard.sessions.get(&session_id) else { return };
        let (account, index) = (session.account.clone(), session.char_index);
        let Some(character) = account.as_ref()
            .and_then(|name| guard.accounts.get(name))
            .and_then(|a| a.characters.iter().find(|c| Some(c.index) == index))
        else { return };

        let mut out = Vec::new();
        // 先发本角色实际用到的物品模板信息，方便客户端展示图标。
        let mut sent_info = std::collections::HashSet::new();
        for item in character.inventory.iter()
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
        for item in &character.inventory {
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
    if let Ok(guard) = state.lock() {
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
    messages: &mut Vec<ServerMessage>,
) {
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
        let mut guard = state.lock().unwrap();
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
            // 先算好 view 与堆叠属性（此时还没有对 guard.accounts 的可变借用）。
            let view = item_view(&guard, &picked);
            let stackable = guard.entities.items.get(&picked.item_index)
                .map(|i| i.stack_size > 1).unwrap_or(false);
            if let (Some(account), Some(index)) = (account, index) {
                if let Some(character) = guard.accounts.get_mut(&account)
                    .and_then(|a| a.characters.iter_mut().find(|c| c.index == index))
                {
                    // 可堆叠物品先尝试合并已有堆叠。
                    if stackable {
                        if let Some(slot) = character.inventory.iter_mut()
                            .find(|it| it.item_index == picked.item_index)
                        {
                            slot.count = slot.count.saturating_add(picked.count);
                        } else {
                            character.inventory.push(picked.clone());
                        }
                    } else {
                        character.inventory.push(picked.clone());
                    }
                }
            }
            to_session.push(ServerMessage::NewItemInfo(ItemInfoView {
                item_index: view.item_index,
                name: view.name.clone(),
                image: view.image,
                kind: guard.entities.items.get(&picked.item_index).map(|i| i.kind).unwrap_or(0),
            }));
            to_session.push(ServerMessage::GainedItem(view));
            broadcast.push(ServerMessage::ObjectRemove { object_id: target_id });
            log_line = Some(format!("[物品] 玩家拾取 {name}"));
            }
            guard.save();
        } else {
            to_session.push(ServerMessage::Chat {
                message: "附近没有可拾取的物品".into(), chat_type: 1,
            });
        }
    }
    for message in to_session {
        if let Ok(guard) = state.lock() {
            if let Some(session) = guard.sessions.get(&session_id) {
                let _ = session.tx.send(message.encode());
            }
        }
    }
    if !broadcast.is_empty() {
        if let Ok(mut guard) = state.lock() {
            crate::world::broadcast_locked(&mut guard, broadcast, Some(session_id));
        }
    }
    if let Some(line) = log_line {
        push_log(logs, line);
    }
}

/// 使用背包物品：消耗品回复 HP/MP，其他物品仅提示。
pub fn use_item(state: &SharedState, session_id: u64, unique_id: u64) {
    let mut to_session: Vec<ServerMessage> = Vec::new();
    {
        let mut guard = state.lock().unwrap();
        let Some(session) = guard.sessions.get(&session_id) else { return };
        let (account, index) = (session.account.clone(), session.char_index);
        // 先用不可变借用取出物品与模板，再获取角色的可变借用。
        let (pos, item) = {
            let Some(c) = account.as_ref()
                .and_then(|name| guard.accounts.get(name))
                .and_then(|a| a.characters.iter().find(|c| Some(c.index) == index))
            else { return };
            let Some(pos) = c.inventory.iter().position(|i| i.unique_id == unique_id) else { return };
            (pos, c.inventory[pos].clone())
        };
        let Some(info) = guard.entities.items.get(&item.item_index).cloned() else { return };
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
            // 消耗一个（堆叠则数量 -1，否则移除整件）。
            if item.count > 1 {
                character.inventory[pos].count -= 1;
                to_session.push(ServerMessage::DeleteItem { unique_id, count: 1 });
            } else {
                character.inventory.remove(pos);
                to_session.push(ServerMessage::DeleteItem { unique_id, count: 1 });
            }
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
        guard.save();
    }
    deliver(&state, session_id, to_session);
}

/// 丢弃背包物品：在角色脚边生成地面物。
pub fn drop_item(state: &SharedState, session_id: u64, unique_id: u64, count: u16) {
    let mut to_session: Vec<ServerMessage> = Vec::new();
    let mut broadcast: Vec<ServerMessage> = Vec::new();
    {
        let mut guard = state.lock().unwrap();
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
        let Some(character) = account.as_ref()
            .and_then(|n| guard.accounts.get_mut(n))
            .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == index))
        else { return };
        let Some(pos) = character.inventory.iter().position(|i| i.unique_id == unique_id) else { return };
        let mut item = character.inventory[pos].clone();
        let drop_count = count.max(1).min(item.count);
        if item.count > drop_count {
            character.inventory[pos].count -= drop_count;
            // 分离出一个新唯一 ID 的堆叠。
            item.count = drop_count;
            item.unique_id = guard.next_item_id();
        } else {
            character.inventory.remove(pos);
        }
        let view = item_view(&guard, &item);
        let object_id = guard.world.next_object_id;
        guard.world.next_object_id += 1;
        guard.world.ground_items.insert(object_id, crate::state::GroundItem {
            object_id, item, name: view.name.clone(), image: view.image,
            grade: view.grade, x: px, y: py, from_monster: false,
            is_gold: false, gold_amount: 0,
        });
        to_session.push(ServerMessage::DeleteItem { unique_id, count: drop_count });
        broadcast.push(ServerMessage::ObjectItem(ObjectItemPacket {
            object_id, name: view.name, name_colour: -1, x: px, y: py,
            image: view.image, grade: view.grade, from_monster: false,
        }));
        guard.save();
    }
    deliver(&state, session_id, to_session);
    if !broadcast.is_empty() {
        if let Ok(mut guard) = state.lock() {
            crate::world::broadcast_locked(&mut guard, broadcast, Some(session_id));
        }
    }
}

/// 穿戴：把背包物品放到装备槽；槽位须与物品类型匹配。
pub fn equip_item(state: &SharedState, session_id: u64, unique_id: u64, slot: u8) {
    let mut to_session: Vec<ServerMessage> = Vec::new();
    {
        let mut guard = state.lock().unwrap();
        let Some(session) = guard.sessions.get(&session_id) else { return };
        let (account, index, object_id) = (session.account.clone(), session.char_index, session.object_id);
        let Some(account_name) = account.clone() else { return };
        let (pos, item_index) = {
            let Some(character) = guard.accounts.get(&account_name)
                .and_then(|a| a.characters.iter().find(|c| Some(c.index) == index))
            else { return };
            let Some(pos) = character.inventory.iter().position(|i| i.unique_id == unique_id) else { return };
            (pos, character.inventory[pos].item_index)
        };
        let Some(info) = guard.entities.items.get(&item_index).cloned() else {
            to_session.push(ServerMessage::Chat { message: "物品数据缺失".into(), chat_type: 1 });
            return;
        };
        // 槽位匹配、性别、职业与条件校验（对应 C# `MirItemCell.CheckItem`）。
        let block = {
            let Some(character) = guard.accounts.get(&account_name)
                .and_then(|a| a.characters.iter().find(|c| Some(c.index) == index))
            else { return };
            if slot as usize >= character.equipment.len() {
                Some("无效装备槽".to_string())
            } else if let Some(expected) = info.equip_slot() {
                if expected != slot {
                    Some("装备位置不匹配".to_string())
                } else {
                    guard.equip_block_reason(character, &info)
                }
            } else {
                Some(format!("{} 不能穿戴", info.name))
            }
        };
        let mut changed = false;
        if let Some(reason) = block {
            to_session.push(ServerMessage::Chat { message: reason, chat_type: 1 });
        } else {
            let Some(character) = guard.accounts.get_mut(&account_name)
                .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == index))
            else { return };
            changed = true;
            let item = character.inventory.remove(pos);
            if let Some(old) = character.equipment[slot as usize].take() {
                character.inventory.push(old);
            }
            character.equipment[slot as usize] = Some(item);
            to_session.push(ServerMessage::EquipResult { unique_id, slot, success: true });
            to_session.push(ServerMessage::Chat { message: "装备成功".into(), chat_type: 1 });
        }
        guard.save();
        let looks = if changed {
            guard.accounts.get(&account_name)
                .and_then(|a| a.characters.iter().find(|c| Some(c.index) == index))
                .map(|c| character_looks(&guard, c))
        } else {
            None
        };
        if let Some(character) = guard.accounts.get(&account_name)
            .and_then(|a| a.characters.iter().find(|c| Some(c.index) == index))
        {
            to_session.push(ServerMessage::CharacterStats(stats_message(&guard, character)));
        }
        if let Some(looks) = looks {
            broadcast_looks(&guard, session_id, object_id, looks);
        }
    }
    deliver(&state, session_id, to_session);
}

/// 卸下装备槽里的物品回背包。
pub fn remove_item(state: &SharedState, session_id: u64, slot: u8) {
    let mut to_session: Vec<ServerMessage> = Vec::new();
    {
        let mut guard = state.lock().unwrap();
        let Some(session) = guard.sessions.get(&session_id) else { return };
        let (account, index, object_id) = (session.account.clone(), session.char_index, session.object_id);
        let Some(character) = account.as_ref()
            .and_then(|n| guard.accounts.get_mut(n))
            .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == index))
        else { return };
        let mut changed = false;
        if slot as usize >= character.equipment.len() || character.equipment[slot as usize].is_none() {
            to_session.push(ServerMessage::Chat { message: "该槽位没有装备".into(), chat_type: 1 });
        } else {
            changed = true;
            let item = character.equipment[slot as usize].take().unwrap();
            character.inventory.push(item);
            to_session.push(ServerMessage::EquipResult { unique_id: 0, slot, success: false });
            to_session.push(ServerMessage::Chat { message: "已卸下装备".into(), chat_type: 1 });
        }
        guard.save();
        let looks = if changed {
            account.as_ref()
                .and_then(|n| guard.accounts.get(n))
                .and_then(|a| a.characters.iter().find(|c| Some(c.index) == index))
                .map(|c| character_looks(&guard, c))
        } else {
            None
        };
        if let Some(character) = account.as_ref()
            .and_then(|n| guard.accounts.get(n))
            .and_then(|a| a.characters.iter().find(|c| Some(c.index) == index))
        {
            to_session.push(ServerMessage::CharacterStats(stats_message(&guard, character)));
        }
        if let Some(looks) = looks {
            broadcast_looks(&guard, session_id, object_id, looks);
        }
    }
    deliver(&state, session_id, to_session);
}

/// 对目标怪物结算一次伤害，处理死亡、经验与掉落。返回 (怪物名, 经验, 是否死亡)。
fn damage_monster(
    guard: &mut RuntimeState,
    target_id: u32,
    damage: i32,
    attacker_id: u32,
    _direction: u8,
    monster_level: u16,
    luck: i32,
    broadcast: &mut Vec<ServerMessage>,
) -> Option<(String, u32, bool)> {
    let (tx, ty, tdir, name, exp, max_hp, rarity) = {
        let monster = guard.world.monsters.get(&target_id)?;
        // 城镇守卫（C# Guard/ArcherGuard）的 Attacked/Struck 不接受伤害。
        if monster.is_pet || is_invulnerable_guard_ai(monster.ai) {
            return None;
        }
        (monster.x, monster.y, monster.direction, monster.name.clone(),
         monster.exp, monster.max_hp, monster.rarity)
    };
    let (hp_after, dead) = {
        let monster = guard.world.monsters.get_mut(&target_id)?;
        monster.hp -= damage;
        (monster.hp, monster.hp <= 0)
    };
    broadcast.push(ServerMessage::ObjectStruck {
        object_id: target_id, attacker_id, x: tx, y: ty, direction: tdir,
    });
    broadcast.push(ServerMessage::DamageIndicator { damage, kind: 0, object_id: target_id });
    if dead {
        // 死亡即下榜并归还刷怪点名额；补刷由刷怪点计时器生成新 object_id 的怪物。
        crate::world::remove_monster(guard, target_id);
        broadcast.push(ServerMessage::ObjectDied {
            object_id: target_id, x: tx, y: ty, direction: tdir, kind: 0,
        });
        broadcast.push(ServerMessage::ObjectRemove { object_id: target_id });
        roll_drops(guard, &name, tx, ty, luck, monster_level, rarity, broadcast);
    } else {
        broadcast.push(ServerMessage::ObjectHealth {
            object_id: target_id,
            percent: (hp_after * 100 / max_hp.max(1)).clamp(0, 100) as u8,
            expire: 0,
        });
    }
    Some((name, if dead { exp } else { 0 }, dead))
}

fn resolve_target(
    guard: &RuntimeState,
    target_id: u32,
    px: i32,
    py: i32,
    direction: u8,
    range: i32,
) -> Option<u32> {
    if target_id != 0 {
        return guard.world.monsters.get(&target_id)
            .filter(|m| !m.is_pet && !is_invulnerable_guard_ai(m.ai))
            .map(|_| target_id);
    }
    let (dx, dy) = dir_step(direction);
    guard.world.monsters.values()
        .find(|m| !m.is_pet
            && !is_invulnerable_guard_ai(m.ai)
            && (m.x - px - dx).abs() <= range && (m.y - py - dy).abs() <= range)
        .map(|m| m.object_id)
}

/// 释放技能：按技能专属效果分类结算治疗/增益/减益/传送/召唤/范围伤害，并广播特效。
pub fn cast_magic(
    state: &SharedState,
    logs: &SharedLog,
    session_id: u64,
    spell: u8,
    target_id: u32,
) {
    let mut to_session: Vec<ServerMessage> = Vec::new();
    let mut direct: Vec<(u64, ServerMessage)> = Vec::new();
    let mut broadcast: Vec<ServerMessage> = Vec::new();
    let mut log_line = None;
    // 阶段一：全部用不可变借用读取数据并计算伤害。
    let calc = {
        let mut guard = state.lock().unwrap();
        let (object_id, account, index) = {
            let Some(session) = guard.sessions.get(&session_id) else { return };
            if session.stage != Stage::Game { return; }
            (session.object_id, session.account.clone(), session.char_index)
        };
        activate_player_world(&mut guard, session_id);
        let (px, py, direction) = {
            let c = account.as_ref()
                .and_then(|n| guard.accounts.get(n))
                .and_then(|a| a.characters.iter().find(|c| Some(c.index) == index));
            (c.map(|c| c.x).unwrap_or(0), c.map(|c| c.y).unwrap_or(0),
             c.map(|c| c.direction).unwrap_or(0))
        };
        let Some(character) = account.as_ref()
            .and_then(|n| guard.accounts.get(n))
            .and_then(|a| a.characters.iter().find(|c| Some(c.index) == index))
        else { return };
        let Some(magic) = character.magics.iter().find(|m| m.spell == spell).cloned() else {
            to_session.push(ServerMessage::Chat { message: "尚未学会该技能".into(), chat_type: 1 });
            deliver(&state, session_id, to_session);
            return;
        };
        let Some(info) = guard.entities.magics.get(&spell).cloned() else {
            to_session.push(ServerMessage::Chat { message: "技能数据缺失".into(), chat_type: 1 });
            deliver(&state, session_id, to_session);
            return;
        };
        let cost = info.base_cost as i32 + info.level_cost as i32 * magic.level as i32;
        if character.mp < cost {
            to_session.push(ServerMessage::Chat { message: "魔法值不足".into(), chat_type: 1 });
            deliver(&state, session_id, to_session);
            return;
        }
        let level = magic.level;
        let stats = guard.derived_stats(character);
        // 随机数在不可变借用期间用本地 xorshift 生成，避免与 guard 的可变借用冲突。
        let mut rng = guard.rng;
        let mut next_rand = move || {
            rng ^= rng << 13; rng ^= rng >> 7; rng ^= rng << 17;
            ((rng >> 16) as u32) as i32
        };
        let power = if stats.max_mc > stats.min_mc || stats.max_sc > stats.min_sc {
            let a = if stats.max_mc > stats.min_mc {
                stats.min_mc + next_rand().unsigned_abs() as i32 % (stats.max_mc - stats.min_mc + 1)
            } else { 0 };
            let b = if stats.max_sc > stats.min_sc {
                stats.min_sc + next_rand().unsigned_abs() as i32 % (stats.max_sc - stats.min_sc + 1)
            } else { 0 };
            a + b
        } else {
            stats.min_dc + next_rand().unsigned_abs() as i32
                % (stats.max_dc - stats.min_dc + 1).max(1)
        };
        let damage_base = info.power_min + info.power_add as i32 * level as i32
            + info.magic_min + info.magic_add as i32 * level as i32;
        let multiplier = info.mult_base + info.mult_add * level as f32;
        let mut damage = ((damage_base + power) as f32 * multiplier.max(0.2)) as i32;
        if damage <= 0 { damage = 1 + level as i32; }
        let critical = stats.crit > 0 && next_rand().unsigned_abs() as i32 % 100 < stats.crit;
        if critical { damage *= 2; }
        let max_hp = stats.max_hp;
        let max_mp = stats.max_mp;
        let (name, hp, mp) = (character.name.clone(), character.hp, character.mp);
        Some((object_id, account, index, px, py, direction, cost, level, damage,
              power, info.effect(), stats, max_hp, max_mp,
              info.name.clone(), name, hp, mp))
    };
    let Some((object_id, account, index, px, py, direction, cost, level, damage,
              power, effect, stats, max_hp, _max_mp, info_name, player_name,
              old_hp, old_mp)) = calc else { return };

    let mp_after_cast = (old_mp - cost).max(0);
    to_session.push(ServerMessage::HealthChanged { hp: old_hp, mp: mp_after_cast });
    to_session.push(ServerMessage::MagicCast { object_id, spell, target_id });
    broadcast.push(ServerMessage::ObjectMagic {
        object_id, x: px, y: py, direction, spell, target_id,
    });

    // 阶段二：按专属效果写入状态。
    let mut total_exp = 0u32;
    {
        let mut guard = state.lock().unwrap();
        if let Some(character) = account.as_ref()
            .and_then(|n| guard.accounts.get_mut(n))
            .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == index))
        {
            character.mp = mp_after_cast;
        }

        match effect {
            MagicEffect::Heal => {
                let heal = (damage * 2 + level as i32 * 5).max(20);
                let (new_hp, new_mp) = match account.as_ref()
                    .and_then(|n| guard.accounts.get_mut(n))
                    .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == index))
                {
                    Some(character) => {
                        character.hp = (character.hp + heal).min(max_hp);
                        (character.hp, character.mp)
                    }
                    None => (old_hp, mp_after_cast),
                };
                to_session.push(ServerMessage::HealthChanged { hp: new_hp, mp: new_mp });
                to_session.push(ServerMessage::StatusEffect {
                    target_id: object_id, effect: 5, duration_secs: 0, value: heal,
                });
                to_session.push(ServerMessage::Chat {
                    message: format!("{} 恢复 {heal} 点生命", info_name), chat_type: 1,
                });
                log_line = Some(format!("[技能] {player_name} 施放 {info_name}，恢复 {heal} HP"));
            }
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
                    if sid == session_id { to_session.push(status); } else { direct.push((sid, status)); }
                    broadcast.push(ServerMessage::StatusEffect {
                        target_id: target_object, effect: 5, duration_secs: 0, value: heal,
                    });
                }
                to_session.push(ServerMessage::Chat {
                    message: format!("{} 为附近队友恢复 {heal} 点生命", info_name), chat_type: 1,
                });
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
                if let Some(character) = account.as_ref()
                    .and_then(|n| guard.accounts.get_mut(n))
                    .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == index))
                {
                    character.buffs.retain(|b| b.kind != kind);
                    character.buffs.push(CharacterBuff {
                        kind, until: now + Duration::from_secs(30), value,
                    });
                }
                to_session.push(ServerMessage::StatusEffect {
                    target_id: object_id, effect: kind, duration_secs: 30, value,
                });
                to_session.push(ServerMessage::Chat {
                    message: format!("{info_name} 生效：{label} +{value}（30 秒）"), chat_type: 1,
                });
                log_line = Some(format!("[技能] {player_name} 获得增益 {label}"));
            }
            MagicEffect::Debuff => {
                if let Some(tid) = resolve_target(&guard, target_id, px, py, direction, 1) {
                    let monster_level = guard.world.monsters.get(&tid).map(|m| m.level).unwrap_or(1);
                    let poison_damage = (damage / 2).max(1);
                    if let Some((mname, exp, dead)) = damage_monster(
                        &mut guard, tid, poison_damage, object_id, direction,
                        monster_level, stats.luck, &mut broadcast,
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
                    to_session.push(ServerMessage::Chat {
                        message: format!("{info_name} 需要选择一个目标"), chat_type: 1,
                    });
                }
            }
            MagicEffect::Teleport => {
                let (dx, dy) = dir_step(direction);
                let (mut nx, mut ny) = (px, py);
                if let Some(grid) = guard.grid.clone() {
                    for step in 1..=3 {
                        let (cx, cy) = (px + dx * step, py + dy * step);
                        if grid.is_walkable(cx, cy) { nx = cx; ny = cy; } else { break; }
                    }
                }
                if let Some(character) = account.as_ref()
                    .and_then(|n| guard.accounts.get_mut(n))
                    .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == index))
                {
                    character.x = nx;
                    character.y = ny;
                }
                to_session.push(ServerMessage::UserLocation { x: nx, y: ny, direction });
                broadcast.push(ServerMessage::ObjectWalk {
                    object_id, x: nx, y: ny, direction,
                });
                to_session.push(ServerMessage::Chat {
                    message: format!("{info_name} 传送到 ({nx}, {ny})"), chat_type: 1,
                });
                log_line = Some(format!("[技能] {player_name} 施放 {info_name} 传送到 ({nx}, {ny})"));
            }
            MagicEffect::Summon => {
                let pet_count = guard.world.monsters.values()
                    .filter(|m| m.is_pet && m.owner_session == Some(session_id)).count();
                if pet_count >= 2 {
                    to_session.push(ServerMessage::Chat {
                        message: "最多同时召唤 2 只召唤兽".into(), chat_type: 1,
                    });
                } else {
                    let (dx, dy) = dir_step(direction);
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
                        min_dc: attack,
                        max_dc: attack + 2,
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
                        owner_session: Some(session_id),
                        route: Vec::new(),
                        route_point: 0,
                        route_waiting: false,
                        roam_at: None,
                    };
                    guard.world.monsters.insert(pet_id, pet);
                    if let Some(pet) = guard.world.monsters.get(&pet_id) {
                        broadcast.push(crate::world::monster_packet(pet));
                    }
                    to_session.push(ServerMessage::Chat {
                        message: format!("召唤出 {}", info_name), chat_type: 1,
                    });
                    log_line = Some(format!("[技能] {player_name} 召唤了 {info_name}"));
                }
            }
            MagicEffect::Damage | MagicEffect::AreaDamage => {
                let mut targets = Vec::new();
                if let Some(tid) = resolve_target(&guard, target_id, px, py, direction, 1) {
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
                    to_session.push(ServerMessage::Chat {
                        message: format!("施放 {info_name}（伤害 {damage}）"), chat_type: 1,
                    });
                } else {
                    let mut killed = Vec::new();
                    for (i, tid) in targets.iter().enumerate() {
                        let monster_level = guard.world.monsters.get(tid).map(|m| m.level).unwrap_or(1);
                        let hit = if i == 0 { damage } else { (damage / 2).max(1) };
                        if let Some((mname, exp, dead)) = damage_monster(
                            &mut guard, *tid, hit, object_id, direction,
                            monster_level, stats.luck, &mut broadcast,
                        ) {
                            total_exp = total_exp.saturating_add(exp);
                            if dead { killed.push(mname); }
                        }
                    }
                    if stats.lifesteal > 0 {
                        let heal = (damage as i64 * stats.lifesteal as i64 / 100).max(1) as i32;
                        let (new_hp, new_mp) = match account.as_ref()
                            .and_then(|n| guard.accounts.get_mut(n))
                            .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == index))
                        {
                            Some(character) => {
                                character.hp = (character.hp + heal).min(max_hp);
                                (character.hp, character.mp)
                            }
                            None => (old_hp, mp_after_cast),
                        };
                        to_session.push(ServerMessage::HealthChanged { hp: new_hp, mp: new_mp });
                        to_session.push(ServerMessage::StatusEffect {
                            target_id: object_id, effect: 6, duration_secs: 0, value: heal,
                        });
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
            if let Some(character) = account.as_ref()
                .and_then(|n| guard.accounts.get_mut(n))
                .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == index))
            {
                character.exp = character.exp.saturating_add(total_exp as i64);
            }
            to_session.push(ServerMessage::GainExperience { amount: total_exp });
        }
        guard.save();
    }
    deliver(&state, session_id, to_session);
    for (sid, message) in direct {
        if let Ok(guard) = state.lock() {
            if let Some(session) = guard.sessions.get(&sid) {
                let _ = session.tx.send(message.encode());
            }
        }
    }
    if !broadcast.is_empty() {
        if let Ok(mut guard) = state.lock() {
            crate::world::broadcast_locked(&mut guard, broadcast, None);
        }
    }
    if let Some(line) = log_line {
        push_log(logs, line);
    }
}

fn dir_step(direction: u8) -> (i32, i32) {
    const DX: [i32; 8] = [0, 1, 1, 1, 0, -1, -1, -1];
    const DY: [i32; 8] = [-1, -1, 0, 1, 1, 1, 0, -1];
    let d = (direction % 8) as usize;
    (DX[d], DY[d])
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
    if let Ok(guard) = state.lock() {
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
            pk_points: 0, inventory: Vec::new(), equipment, magics: Vec::new(), buffs: Vec::new(),
            lover_index: 0, lover_date: 0, mentor_index: 0, mentee_exp: 0,
            allow_marriage: true, allow_mentor: true,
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
        });
        equipment[1] = Some(CharacterItem {
            unique_id: 2, item_index: 45, count: 1, current_dura: 30, max_dura: 30,
        });
        assert_eq!(character_looks(&guard, &character_with(equipment.clone())), (13, 0, 10, 2));
        // 持久归零的装备不再参与外观（C# RefreshEquipmentStats 的 `CurrentDura == 0` 跳过）。
        equipment[1].as_mut().unwrap().current_dura = 0;
        assert_eq!(character_looks(&guard, &character_with(equipment)), (13, 0, 0, 0));
        // item_view 带上 shape/effect 供客户端纸娃娃使用。
        let view = item_view(&guard, &CharacterItem {
            unique_id: 2, item_index: 45, count: 1, current_dura: 30, max_dura: 30,
        });
        assert_eq!((view.shape, view.effect), (10, 2));
        drop(guard);
        let _ = std::fs::remove_file(PathBuf::from("target").join("rustcrystal-test-looks-accounts.txt"));
    }
}
