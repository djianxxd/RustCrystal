//! NPC 脚本执行器：把 Envir/NPCs 的页/段/条件/动作接到 CallNpc 协议上。
//! 支持对话按钮、条件分支、金币/物品/经验/技能奖励、商店与 MOVE 换图。

use crate::items;
use crate::net::{push_log, SharedLog, SharedState};
use crate::state::{
    bag_add_item, bag_free_slots, bag_items, bag_position_by_uid, bag_take,
    Character, CharacterMagic, RuntimeState, Stage,
};
use rustcrystal_common::data::{bind_mode, MapInfoEntry};
use rustcrystal_common::protocol::{
    ids::panel_type, CharacterStatsView, ItemInfoView, ServerMessage, UserItemView,
};
use rustcrystal_common::scripts::{self, NpcScript, ScriptAction, ScriptCheck};
use std::collections::HashMap;
use std::sync::Arc;

/// NPC 价格系数（C# `NPCScript.PriceRate` 取 `NPCInfo.Rate / 100F`，当前数据无 Rate 字段时按 1.0）。
const NPC_RATE: f32 = 1.0;

#[derive(Clone, Debug, Default)]
struct PlayerSnapshot {
    level: i64,
    gold: i64,
    class_id: i64,
    gender: i64,
    pk_point: i64,
    map: String,
    free_slots: usize,
    /// 背包内各物品模板的合计数量（CHECKITEM 用）。
    items: HashMap<i32, i64>,
}

/// 玩家点击 NPC 或对话按钮时的入口。
pub fn call(
    state: &SharedState,
    logs: &SharedLog,
    maps: Arc<Vec<MapInfoEntry>>,
    session_id: u64,
    npc_object_id: u32,
    key: &str,
) {
    let key_normal = scripts::normalize_key(key);

    let mut to_session: Vec<ServerMessage> = Vec::new();
    let mut teleport: Option<(String, i32, i32)> = None;
    let mut log_line = None;
    let mut final_page = key_normal.clone();
    let mut close = false;

    {
        let mut guard = state.lock().unwrap();
        let Some(session) = guard.sessions.get(&session_id) else { return };
        if session.stage != Stage::Game {
            return;
        }
        if let Some(map) = guard.character_map(session_id) {
            guard.activate_world(&map);
        }
        let Some(npc) = guard.world.npcs.get(&npc_object_id).cloned() else {
            to_session.push(ServerMessage::NpcResponse { lines: vec!["找不到这个 NPC".into()] });
            deliver(state, session_id, to_session);
            return;
        };
        let script_name = guard.entities.npcs.get(&npc.info_id)
            .map(|info| info.script.clone()).unwrap_or_default();
        let Some(script) = scripts::lookup(&guard.entities.scripts, &script_name).cloned() else {
            to_session.push(ServerMessage::NpcResponse { lines: vec![
                format!("{}：你好，旅人。", npc.name),
                "（这个 NPC 还没有脚本文本）".to_string(),
            ] });
            deliver(state, session_id, to_session);
            return;
        };

        if key_normal == "@EXIT" {
            close = true;
            final_page.clear();
        } else {
            let player = match player_snapshot(&guard, session_id) {
                Some(player) => player,
                None => return,
            };
            let mut lines = Vec::new();
            let mut current = key_normal.clone();
            for _ in 0..8 {
                let Some(page) = script.page(&current) else {
                    lines.push(format!("[脚本页面 {current} 不存在]"));
                    break;
                };
                let mut goto = None;
                for segment in &page.segments {
                    if !checks_pass(&segment.checks, &player, &guard) {
                        lines.extend(segment.else_say.iter().cloned());
                        apply_actions(
                            &mut guard, state, session_id, npc_object_id, &npc.name, &script,
                            &segment.else_acts, &mut to_session, &mut teleport, &mut goto, &mut lines,
                        );
                    } else {
                        lines.extend(segment.say.iter().cloned());
                        apply_actions(
                            &mut guard, state, session_id, npc_object_id, &npc.name, &script,
                            &segment.acts, &mut to_session, &mut teleport, &mut goto, &mut lines,
                        );
                    }
                    if goto.is_some() {
                        break;
                    }
                }
                match goto {
                    Some(next) if next != current => {
                        current = next;
                        continue;
                    }
                    _ => break,
                }
            }
            final_page = current.clone();

            // 文本变量替换：`<$USERNAME>` / `<$LEVEL>`。
            let player_name = player_name(&guard, session_id);
            for line in lines.iter_mut() {
                *line = line.replace("<$USERNAME>", &player_name)
                    .replace("<$LEVEL>", &player.level.to_string());
            }

            if let Some(stats) = stats_for_session(&guard, session_id) {
                to_session.push(ServerMessage::CharacterStats(stats));
            }
            to_session.push(ServerMessage::NpcResponse { lines });
            // 商店/出售/修理页：按 C# `NPCScript.ProcessSpecial` 下发对应面板包。
            match current.as_str() {
                "@BUY" | "@BUYNEW" | "@BUYSELL" | "@BUYSELLNEW" | "@PEARLBUY" => {
                    to_session.push(ServerMessage::NpcGoods {
                        items: goods_views(&guard, &script),
                        rate: NPC_RATE,
                        panel_type: panel_type::BUY,
                        hide_added_stats: false,
                    });
                    if matches!(current.as_str(), "@BUYSELL" | "@BUYSELLNEW") {
                        to_session.push(ServerMessage::NpcSell);
                    }
                }
                "@SELL" => to_session.push(ServerMessage::NpcSell),
                "@REPAIR" => to_session.push(ServerMessage::NpcRepair { rate: NPC_RATE }),
                "@SREPAIR" => to_session.push(ServerMessage::NpcSRepair { rate: NPC_RATE }),
                _ => {}
            }
            log_line = Some(format!("[NPC脚本] {} 与 {} 对话 -> {}", player_name, npc.name, current));
        }

        if let Some(session) = guard.sessions.get_mut(&session_id) {
            session.npc_object_id = if close { None } else { Some(npc_object_id) };
            session.npc_page = final_page.clone();
        }
        guard.save();
    }

    if let Some((map, x, y)) = teleport {
        crate::net::teleport_player(state, logs, maps, session_id, &map, x, y);
    }
    deliver(state, session_id, to_session);
    if let Some(line) = log_line {
        push_log(logs, line);
    }
}

fn player_snapshot(guard: &RuntimeState, session_id: u64) -> Option<PlayerSnapshot> {
    let session = guard.sessions.get(&session_id)?;
    let account = session.account.as_ref()?;
    let character = guard.accounts.get(account)?
        .characters.iter().find(|c| Some(c.index) == session.char_index)?;
    let mut items = HashMap::new();
    for item in bag_items(&character.inventory) {
        *items.entry(item.item_index).or_insert(0i64) += item.count as i64;
    }
    Some(PlayerSnapshot {
        level: character.level as i64,
        gold: character.gold as i64,
        class_id: character.class_id as i64,
        gender: character.gender as i64,
        pk_point: character.pk_points as i64,
        map: character.map.clone(),
        free_slots: bag_free_slots(&character.inventory),
        items,
    })
}

fn player_name(guard: &RuntimeState, session_id: u64) -> String {
    let index = guard.sessions.get(&session_id).and_then(|s| s.char_index);
    guard.sessions.get(&session_id)
        .and_then(|s| s.account.as_ref())
        .and_then(|name| guard.accounts.get(name))
        .and_then(|a| a.characters.iter().find(|c| Some(c.index) == index))
        .map(|c| c.name.clone())
        .unwrap_or_else(|| format!("玩家{session_id}"))
}

fn character_mut<'a>(guard: &'a mut RuntimeState, session_id: u64) -> Option<&'a mut Character> {
    let (account, index) = {
        let session = guard.sessions.get(&session_id)?;
        (session.account.clone(), session.char_index)
    };
    guard.accounts.get_mut(account.as_ref()?)?
        .characters.iter_mut().find(|c| Some(c.index) == index)
}

fn stats_for_session(guard: &RuntimeState, session_id: u64) -> Option<CharacterStatsView> {
    let (account, index) = {
        let session = guard.sessions.get(&session_id)?;
        (session.account.clone(), session.char_index)
    };
    let character = guard.accounts.get(account.as_ref()?)?
        .characters.iter().find(|c| Some(c.index) == index)?;
    Some(items::stats_message(guard, character))
}

fn checks_pass(checks: &[ScriptCheck], player: &PlayerSnapshot, guard: &RuntimeState) -> bool {
    checks.iter().all(|check| match check {
        ScriptCheck::Level { op, value } => op.matches(player.level, *value),
        ScriptCheck::Gold { op, value } => op.matches(player.gold, *value),
        ScriptCheck::PkPoint { op, value } => op.matches(player.pk_point, *value),
        ScriptCheck::Class { op, value } => op.matches(player.class_id, *value),
        ScriptCheck::ClassId(id) => player.class_id == *id as i64,
        ScriptCheck::Gender(gender) => player.gender == *gender as i64,
        ScriptCheck::Random { op, value } => {
            // 条件求值时 guard 是不可变借用，用当前 rng 派生一个稳定随机数。
            let value_rand = (guard.rng.rotate_right(17) >> 16) as i64 % 101;
            op.matches(value_rand, *value)
        }
        ScriptCheck::Map(map) => map.eq_ignore_ascii_case(&player.map),
        ScriptCheck::Item { name, count } => {
            let Some(index) = find_item_index(guard, name) else { return false };
            let have = player.items.get(&index).copied().unwrap_or(0);
            have >= *count
        }
        ScriptCheck::BagSpace => player.free_slots > 0,
    })
}

fn find_item_index(guard: &RuntimeState, name: &str) -> Option<i32> {
    guard.entities.item_by_name.get(name.trim()).copied().or_else(|| {
        let base = name.split('(').next().unwrap_or("").trim();
        guard.entities.item_by_name.iter()
            .find(|(key, _)| key.starts_with(base) && !key.is_empty())
            .map(|(_, id)| *id)
    })
}

/// 清空全部面板/获得新技能/升级时，按 C# 的 `<$USERNAME>`、GIVESKILL 语义处理。
fn apply_actions(
    guard: &mut RuntimeState,
    state: &SharedState,
    session_id: u64,
    npc_object_id: u32,
    npc_name: &str,
    script: &NpcScript,
    actions: &[ScriptAction],
    to_session: &mut Vec<ServerMessage>,
    teleport: &mut Option<(String, i32, i32)>,
    goto: &mut Option<String>,
    lines: &mut Vec<String>,
) {
    let _ = (state, npc_object_id, npc_name, script);
    for action in actions {
        match action {
            ScriptAction::Break => break,
            ScriptAction::Goto(target) => {
                if *goto == None {
                    *goto = Some(target.clone());
                }
            }
            ScriptAction::Move { map, x, y } => {
                *teleport = Some((map.clone(), *x, *y));
            }
            ScriptAction::GiveGold(amount) => {
                if let Some(character) = character_mut(guard, session_id) {
                    character.gold = character.gold.saturating_add((*amount).max(0) as u32);
                }
            }
            ScriptAction::TakeGold(amount) => {
                if let Some(character) = character_mut(guard, session_id) {
                    character.gold = character.gold.saturating_sub((*amount).max(0) as u32);
                }
            }
            ScriptAction::GiveExp(amount) => {
                let (acc, idx, object_id) = {
                    let Some(session) = guard.sessions.get(&session_id) else { continue };
                    (session.account.clone(), session.char_index.unwrap_or(0), session.object_id)
                };
                if *amount > 0 {
                    if let Some(acc) = acc {
                        let amt = (*amount).min(u32::MAX as i64) as u32;
                        let outcome = items::grant_exp(guard, &acc, idx, object_id, amt);
                        to_session.extend(outcome.messages);
                    }
                }
            }
            ScriptAction::GiveHp(value) | ScriptAction::GiveMp(value) => {
                if let Some(character) = character_mut(guard, session_id) {
                    if matches!(action, ScriptAction::GiveHp(_)) {
                        character.hp = (character.hp + *value).max(1);
                    } else {
                        character.mp = (character.mp + *value).max(0);
                    }
                }
                if let Some(character) = character_mut(guard, session_id) {
                    to_session.push(ServerMessage::HealthChanged {
                        hp: character.hp, mp: character.mp,
                    });
                }
            }
            ScriptAction::GiveItem { name, count } => {
                let Some(index) = find_item_index(guard, name) else {
                    lines.push(format!("脚本物品「{name}」不存在"));
                    continue;
                };
                let info = guard.entities.items.get(&index).cloned();
                let Some(item) = guard.make_item(index, (*count).max(1)) else { continue };
                if let Some(ref info) = info {
                    to_session.push(ServerMessage::NewItemInfo(ItemInfoView {
                        item_index: info.id, name: info.name.clone(),
                        image: info.image, kind: info.kind,
                    }));
                }
                if let Some(character) = character_mut(guard, session_id) {
                    let (kind, effect, stack_size) = info.as_ref()
                        .map(|i| (i.kind, i.effect, i.stack_size.max(1)))
                        .unwrap_or((0, 0, 1));
                    bag_add_item(&mut character.inventory, item.clone(), kind, effect, stack_size);
                }
                if let Some(view) = {
                    let item = item.clone();
                    Some(items::item_view(guard, &item))
                } {
                    to_session.push(ServerMessage::GainedItem(view));
                }
            }
            ScriptAction::TakeItem { name, count } => {
                let Some(index) = find_item_index(guard, name) else { continue };
                let mut need = (*count).max(1) as u32;
                if let Some(character) = character_mut(guard, session_id) {
                    let mut removed = Vec::new();
                    for slot in 0..character.inventory.len() {
                        if need == 0 { break; }
                        let Some(item) = character.inventory[slot].as_mut() else { continue };
                        if item.item_index != index { continue; }
                        let take = need.min(item.count as u32);
                        need -= take;
                        if take < item.count as u32 {
                            item.count -= take as u16;
                        } else {
                            removed.push(item.unique_id);
                            character.inventory[slot] = None;
                        }
                    }
                    for unique_id in removed {
                        to_session.push(ServerMessage::DeleteItem { unique_id, count: *count });
                    }
                }
            }
            ScriptAction::PlaySound(sound) => {
                to_session.push(ServerMessage::PlaySound { sound: *sound });
            }
            ScriptAction::LocalMessage(message) => {
                lines.push(message.clone());
            }
            ScriptAction::GiveSkill { name, level } => {
                let Some(spell) = rustcrystal_common::data::resolve_spell_name(
                    name, &guard.entities.magics,
                ) else {
                    lines.push(format!("未知技能「{name}」"));
                    continue;
                };
                let object_id = guard.sessions.get(&session_id).map(|s| s.object_id).unwrap_or(0);
                let key = guard.entities.magics.get(&spell).map(|_| ()).is_some();
                if !key { continue; }
                let change = {
                    let Some(character) = character_mut(guard, session_id) else { continue };
                    if let Some(existing) = character.magics.iter_mut().find(|m| m.spell == spell) {
                        if (*level).min(3) > existing.level {
                            existing.level = (*level).min(3);
                            existing.experience = 0;
                            Some((existing.clone(), false, true))
                        } else {
                            None
                        }
                    } else {
                        let mut slot = 0u8;
                        for candidate in 1..=24u8 {
                            if !character.magics.iter().any(|m| m.key == candidate) {
                                slot = candidate;
                                break;
                            }
                        }
                        let magic = CharacterMagic {
                            spell,
                            level: (*level).min(3),
                            experience: 0,
                            key: slot,
                        };
                        character.magics.push(magic.clone());
                        Some((magic, true, true))
                    }
                };
                if let Some((magic, is_new, _changed)) = change {
                    if is_new {
                        to_session.push(ServerMessage::NewMagic(items::magic_view(guard, &magic)));
                        let name = guard.entities.magics.get(&spell)
                            .map(|m| m.name.clone()).unwrap_or_else(|| format!("技能#{spell}"));
                        lines.push(format!("学会了新技能：{name}"));
                    } else {
                        to_session.push(ServerMessage::MagicLeveled {
                            object_id,
                            spell: magic.spell,
                            level: magic.level,
                            experience: magic.experience,
                        });
                    }
                }
            }
        }
    }
}

/// 把 `[TRADE]` 商品列表转成客户端商店格子（unique_id 为商品表下标，购买时原样回传）。
fn goods_views(guard: &RuntimeState, script: &NpcScript) -> Vec<UserItemView> {
    script.goods.iter().enumerate().filter_map(|(index, good)| {
        let item_index = find_item_index(guard, &good.name)?;
        let info = guard.entities.items.get(&item_index)?;
        Some(UserItemView {
            unique_id: index as u64,
            item_index: info.id,
            name: info.name.clone(),
            image: info.image,
            count: good.count.max(1),
            current_dura: info.durability,
            max_dura: info.durability,
            grade: info.grade,
            shape: info.shape,
            effect: info.effect,
            ..Default::default()
        })
    }).collect()
}

/// 当前 NPC 页是否允许购买（C# `PlayerObject.BuyItem` 的页键白名单）。
fn buy_page_allows(page: &str) -> bool {
    matches!(
        page.to_ascii_uppercase().as_str(),
        "@BUY" | "@BUYSELL" | "@BUYBACK" | "@BUYUSED" | "@PEARLBUY" | "@BUYNEW" | "@BUYSELLNEW"
    )
}

fn sell_page_allows(page: &str) -> bool {
    matches!(page.to_ascii_uppercase().as_str(), "@BUYSELL" | "@SELL")
}

fn repair_page_allows(page: &str, special: bool) -> bool {
    page.eq_ignore_ascii_case(if special { "@SREPAIR" } else { "@REPAIR" })
}

fn active_script(guard: &RuntimeState, npc_object_id: u32) -> Option<NpcScript> {
    let npc = guard.world.npcs.get(&npc_object_id)?;
    let script_name = guard.entities.npcs.get(&npc.info_id)?.script.clone();
    scripts::lookup(&guard.entities.scripts, &script_name).cloned()
}

fn types_allows(script: &NpcScript, kind: u8) -> bool {
    script.types.is_empty() || script.types.contains(&kind)
}

/// 客户端购买商品：`C.BuyItem { ItemIndex = 商品 UniqueID, Count, Type }`。
pub fn buy(
    state: &SharedState,
    session_id: u64,
    item_index: u64,
    count: u16,
    panel_type: u8,
) {
    let mut to_session: Vec<ServerMessage> = Vec::new();
    {
        let mut guard = state.lock().unwrap();
        let Some(session) = guard.sessions.get(&session_id) else { return };
        if session.stage != Stage::Game { return; }
        if panel_type != panel_type::BUY && panel_type != panel_type::BUY_SUB { return; }
        let Some(npc_object_id) = session.npc_object_id else { return };
        if !buy_page_allows(&session.npc_page) { return; }
        if count == 0 { return; }
        if let Some(map) = guard.character_map(session_id) { guard.activate_world(&map); }
        let Some(script) = active_script(&guard, npc_object_id) else { return };
        let Some(good) = script.goods.get(item_index as usize).cloned() else { return };
        let Some(tpl_index) = find_item_index(&guard, &good.name) else { return };
        let Some(info) = guard.entities.items.get(&tpl_index).cloned() else { return };
        let stack = info.stack_size.max(1);
        if count > stack { return; }
        let unit = info.price as u64;
        let cost = ((unit.saturating_mul(count as u64) as f64) * NPC_RATE as f64).round() as u64;
        let cost = cost.min(u32::MAX as u64) as u32;
        let (gold, free_slots) = {
            let Some(character) = character_mut(&mut guard, session_id) else { return };
            (character.gold, bag_free_slots(&character.inventory))
        };
        if gold < cost {
            to_session.push(ServerMessage::Chat { message: "金币不足".into(), chat_type: 1 });
        } else if free_slots == 0 {
            to_session.push(ServerMessage::Chat { message: "背包已满".into(), chat_type: 1 });
        } else {
            let item = match guard.make_item(tpl_index, count) {
                Some(item) => item,
                None => return,
            };
            let view = items::item_view(&guard, &item);
            let (kind, effect, stack_size) = guard.entities.items.get(&item.item_index)
                .map(|i| (i.kind, i.effect, i.stack_size.max(1)))
                .unwrap_or((0, 0, 1));
            if let Some(character) = character_mut(&mut guard, session_id) {
                character.gold -= cost;
                bag_add_item(&mut character.inventory, item, kind, effect, stack_size);
            }
            to_session.push(ServerMessage::LoseGold { gold: cost });
            to_session.push(ServerMessage::NewItemInfo(ItemInfoView {
                item_index: info.id, name: info.name.clone(), image: info.image, kind: info.kind,
            }));
            to_session.push(ServerMessage::GainedItem(view));
            to_session.push(ServerMessage::Chat {
                message: format!("购买 {} ×{}，花费 {cost} 金币", info.name, count),
                chat_type: 1,
            });
        }
        if let Some(stats) = stats_for_session(&guard, session_id) {
            to_session.push(ServerMessage::CharacterStats(stats));
        }
        guard.save();
    }
    deliver(state, session_id, to_session);
}

/// 客户端出售背包物品：`C.SellItem { UniqueID, Count }`。
pub fn sell(state: &SharedState, session_id: u64, unique_id: u64, count: u16) {
    let mut to_session: Vec<ServerMessage> = Vec::new();
    {
        let mut guard = state.lock().unwrap();
        let Some(session) = guard.sessions.get(&session_id) else { return };
        if session.stage != Stage::Game { return; }
        let Some(npc_object_id) = session.npc_object_id else { return };
        if !sell_page_allows(&session.npc_page) || count == 0 {
            to_session.push(ServerMessage::SellItem { unique_id, count, success: false });
            drop(guard);
            deliver(state, session_id, to_session);
            return;
        }
        if let Some(map) = guard.character_map(session_id) { guard.activate_world(&map); }
        let Some(script) = active_script(&guard, npc_object_id) else {
            to_session.push(ServerMessage::SellItem { unique_id, count, success: false });
            drop(guard);
            deliver(state, session_id, to_session);
            return;
        };
        let located = character_mut(&mut guard, session_id).and_then(|c| {
            bag_position_by_uid(&c.inventory, unique_id).map(|pos| {
                let it = c.inventory[pos].as_ref().unwrap();
                (pos, it.item_index, it.count)
            })
        });
        let Some((pos, tpl_index, have)) = located else {
            to_session.push(ServerMessage::SellItem { unique_id, count, success: false });
            drop(guard);
            deliver(state, session_id, to_session);
            return;
        };
        let Some(info) = guard.entities.items.get(&tpl_index).cloned() else {
            to_session.push(ServerMessage::SellItem { unique_id, count, success: false });
            drop(guard);
            deliver(state, session_id, to_session);
            return;
        };
        // C# PlayerObject.cs:9404：BindMode.DontSell 的物品不可出售。
        let ok = count <= have && types_allows(&script, info.kind)
            && (info.bind & bind_mode::DONT_SELL) == 0;
        if !ok {
            if !types_allows(&script, info.kind) {
                to_session.push(ServerMessage::Chat { message: "这里不收这种物品".into(), chat_type: 1 });
            }
            to_session.push(ServerMessage::SellItem { unique_id, count, success: false });
        } else {
            let unit = info.price / 2;
            let total = ((unit as u64).saturating_mul(count as u64) as f64 * NPC_RATE as f64).round() as u64;
            let total = total.min(u32::MAX as u64) as u32;
            let new_gold = {
                let Some(character) = character_mut(&mut guard, session_id) else { return };
                if count < character.inventory[pos].as_ref().unwrap().count {
                    character.inventory[pos].as_mut().unwrap().count -= count;
                } else {
                    bag_take(&mut character.inventory, pos);
                }
                character.gold = character.gold.saturating_add(total);
                character.gold
            };
            to_session.push(ServerMessage::SellItem { unique_id, count, success: true });
            to_session.push(ServerMessage::GainGold { amount: total, total: new_gold });
            to_session.push(ServerMessage::Chat {
                message: format!("出售 {} ×{}，获得 {total} 金币", info.name, count),
                chat_type: 1,
            });
        }
        if let Some(stats) = stats_for_session(&guard, session_id) {
            to_session.push(ServerMessage::CharacterStats(stats));
        }
        guard.save();
    }
    deliver(state, session_id, to_session);
}

/// 客户端修理背包物品：`C.RepairItem` / `C.SRepairItem`（特殊修理费用 ×3 且不掉耐久上限）。
pub fn repair(state: &SharedState, session_id: u64, unique_id: u64, special: bool) {
    let mut to_session: Vec<ServerMessage> = Vec::new();
    to_session.push(ServerMessage::RepairItem { unique_id });
    {
        let mut guard = state.lock().unwrap();
        'work: {
            let Some(session) = guard.sessions.get(&session_id) else { break 'work };
            if session.stage != Stage::Game { break 'work; }
            let Some(npc_object_id) = session.npc_object_id else { break 'work };
            if !repair_page_allows(&session.npc_page, special) { break 'work; }
            if let Some(map) = guard.character_map(session_id) { guard.activate_world(&map); }
            let Some(script) = active_script(&guard, npc_object_id) else { break 'work };
            let located = character_mut(&mut guard, session_id).and_then(|c| {
                bag_position_by_uid(&c.inventory, unique_id).map(|pos| {
                    let it = c.inventory[pos].as_ref().unwrap();
                    (pos, it.item_index, it.count, it.current_dura, it.max_dura, c.gold)
                })
            });
            let Some((pos, tpl_index, count, cur_dura, max_dura, gold)) = located else { break 'work };
            let Some(info) = guard.entities.items.get(&tpl_index).cloned() else { break 'work };
            if !types_allows(&script, info.kind) {
                to_session.push(ServerMessage::Chat { message: "这里不能修理这种物品".into(), chat_type: 1 });
                break 'work;
            }
            if info.durability == 0 || max_dura == 0 || cur_dura >= max_dura {
                break 'work;
            }
            let missing = max_dura.saturating_sub(cur_dura) as f64;
            let base = ((missing / info.durability.max(1) as f64) * (info.price as f64 / 2.0)).ceil();
            let mut cost = (base.max(0.0) * count as f64).round() as u64;
            if special { cost = cost.saturating_mul(3); }
            cost = ((cost as f64) * NPC_RATE as f64).round() as u64;
            let cost = cost.min(u32::MAX as u64) as u32;
            if gold < cost {
                to_session.push(ServerMessage::Chat { message: "金币不足，无法修理".into(), chat_type: 1 });
                break 'work;
            }
            let (new_max, new_cur) = {
                let Some(character) = character_mut(&mut guard, session_id) else { break 'work };
                character.gold -= cost;
                let item = character.inventory[pos].as_mut().unwrap();
                if !special {
                    // C#：普通修理后耐久上限按损耗的 1/30 永久下降。
                    let loss = (item.max_dura - item.current_dura) / 30;
                    item.max_dura = item.max_dura.saturating_sub(loss);
                }
                item.current_dura = item.max_dura;
                (item.max_dura, item.current_dura)
            };
            if cost > 0 {
                to_session.push(ServerMessage::LoseGold { gold: cost });
            }
            to_session.push(ServerMessage::DuraChanged { unique_id, current_dura: new_cur });
            to_session.push(ServerMessage::ItemRepaired {
                unique_id,
                max_dura: new_max,
                current_dura: new_cur,
            });
            to_session.push(ServerMessage::Chat {
                message: format!("修理 {} 完成，花费 {cost} 金币", info.name),
                chat_type: 1,
            });
            if let Some(stats) = stats_for_session(&guard, session_id) {
                to_session.push(ServerMessage::CharacterStats(stats));
            }
            guard.save();
        }
    }
    deliver(state, session_id, to_session);
}

fn deliver(state: &SharedState, session_id: u64, messages: Vec<ServerMessage>) {
    if messages.is_empty() { return; }
    if let Ok(guard) = state.lock() {
        if let Some(session) = guard.sessions.get(&session_id) {
            for message in messages { let _ = session.tx.send(message.encode()); }
        }
    }
}
