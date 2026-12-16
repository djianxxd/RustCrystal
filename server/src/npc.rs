//! NPC 脚本执行器：把 Envir/NPCs 的页/段/条件/动作接到 CallNpc 协议上。
//! 支持对话按钮、条件分支、金币/物品/经验奖励与 MOVE 换图。

use crate::items;
use crate::net::{push_log, SharedLog, SharedState};
use crate::state::{Character, RuntimeState, Stage};
use rustcrystal_common::data::MapInfoEntry;
use rustcrystal_common::protocol::{CharacterStatsView, ItemInfoView, ServerMessage};
use rustcrystal_common::scripts::{self, NpcScript, ScriptAction, ScriptCheck};
use std::sync::Arc;

#[derive(Clone, Debug, Default)]
struct PlayerSnapshot {
    level: i64,
    gold: i64,
    class_id: i64,
    pk_point: i64,
    map: String,
    inventory_count: usize,
    free_slots: usize,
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
    if let Some(index) = key_normal.strip_prefix("@BUY:").and_then(|v| v.parse::<usize>().ok()) {
        buy_good(state, session_id, npc_object_id, index);
        return;
    }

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

            if lines.is_empty() && is_shop_page(&current) {
                lines.extend(shop_lines(&guard, &script));
            }
            if let Some(stats) = stats_for_session(&guard, session_id) {
                to_session.push(ServerMessage::CharacterStats(stats));
            }
            to_session.push(ServerMessage::NpcResponse { lines });
            log_line = Some(format!("[NPC脚本] {} 与 {} 对话 -> {}", player_name(&guard, session_id), npc.name, current));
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
    Some(PlayerSnapshot {
        level: character.level as i64,
        gold: character.gold as i64,
        class_id: character.class_id as i64,
        pk_point: character.pk_points as i64,
        map: character.map.clone(),
        inventory_count: character.inventory.len(),
        free_slots: 40usize.saturating_sub(character.inventory.len()),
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
        ScriptCheck::Random { op, value } => {
            // 条件求值时 guard 是不可变借用，用当前 rng 派生一个稳定随机数。
            let value_rand = (guard.rng.rotate_right(17) >> 16) as i64 % 101;
            op.matches(value_rand, *value)
        }
        ScriptCheck::Map(map) => map.eq_ignore_ascii_case(&player.map),
        ScriptCheck::Item { name, count } => {
            let Some(index) = find_item_index(guard, name) else { return false };
            let _ = index;
            // 纵切实现只校验背包数量，具体物品匹配由 TAKEITEM 动作完成。
            *count <= player.inventory_count as i64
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
                if let Some(character) = character_mut(guard, session_id) {
                    character.exp = character.exp.saturating_add((*amount).max(0) as i64);
                }
                if *amount > 0 {
                    to_session.push(ServerMessage::GainExperience { amount: *amount as u32 });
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
                to_session.push(ServerMessage::HealthChanged {
                    hp: character_mut(guard, session_id).map(|c| c.hp).unwrap_or(0),
                    mp: character_mut(guard, session_id).map(|c| c.mp).unwrap_or(0),
                });
            }
            ScriptAction::GiveItem { name, count } => {
                let Some(index) = find_item_index(guard, name) else {
                    lines.push(format!("脚本物品「{name}」不存在"));
                    continue;
                };
                let info = guard.entities.items.get(&index).cloned();
                let Some(item) = guard.make_item(index, (*count).max(1)) else { continue };
                if let Some(info) = info {
                    to_session.push(ServerMessage::NewItemInfo(ItemInfoView {
                        item_index: info.id, name: info.name.clone(),
                        image: info.image, kind: info.kind,
                    }));
                }
                if let Some(character) = character_mut(guard, session_id) {
                    character.inventory.push(item.clone());
                }
                to_session.push(ServerMessage::GainedItem(items::item_view(guard, &item)));
            }
            ScriptAction::TakeItem { name, count } => {
                let Some(index) = find_item_index(guard, name) else { continue };
                let mut need = (*count).max(1) as u32;
                if let Some(character) = character_mut(guard, session_id) {
                    let mut removed = Vec::new();
                    character.inventory.retain_mut(|item| {
                        if need == 0 || item.item_index != index { return true; }
                        let take = need.min(item.count as u32);
                        need -= take;
                        if take < item.count as u32 {
                            item.count -= take as u16;
                            true
                        } else {
                            removed.push(item.unique_id);
                            false
                        }
                    });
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
        }
    }
}

fn is_shop_page(key: &str) -> bool {
    matches!(key, "@BUY" | "@SELL" | "@BUYSELL" | "@BUYNEW" | "@BUYSELLNEW" | "@PEARLBUY")
}

fn shop_lines(guard: &RuntimeState, script: &NpcScript) -> Vec<String> {
    script.goods.iter().enumerate().filter_map(|(index, good)| {
        let item_index = find_item_index(guard, &good.name)?;
        let info = guard.entities.items.get(&item_index)?;
        let price = (info.price as u64).saturating_mul(good.count as u64).min(u32::MAX as u64) as u32;
        Some(format!("<{} ×{}｜{}金币/@buy:{}>", info.name, good.count, price, index))
    }).collect()
}

fn buy_good(state: &SharedState, session_id: u64, npc_object_id: u32, goods_index: usize) {
    let mut to_session = Vec::new();
    {
        let mut guard = state.lock().unwrap();
        let Some(session) = guard.sessions.get(&session_id) else { return };
        if session.stage != Stage::Game || session.npc_object_id != Some(npc_object_id) { return; }
        if let Some(map) = guard.character_map(session_id) { guard.activate_world(&map); }
        let Some(npc) = guard.world.npcs.get(&npc_object_id).cloned() else { return };
        let script_name = guard.entities.npcs.get(&npc.info_id).map(|i| i.script.clone()).unwrap_or_default();
        let Some(script) = scripts::lookup(&guard.entities.scripts, &script_name).cloned() else { return };
        let Some(good) = script.goods.get(goods_index).cloned() else { return };
        let Some(item_index) = find_item_index(&guard, &good.name) else { return };
        let Some(info) = guard.entities.items.get(&item_index).cloned() else { return };
        let price = (info.price as u64).saturating_mul(good.count as u64).min(u32::MAX as u64) as u32;
        let (gold, inventory_len) = {
            let Some(character) = character_mut(&mut guard, session_id) else { return };
            (character.gold, character.inventory.len())
        };
        if gold < price {
            to_session.push(ServerMessage::Chat { message: "金币不足".into(), chat_type: 1 });
        } else if inventory_len >= crate::state::BAG_SLOTS as usize {
            to_session.push(ServerMessage::Chat { message: "背包已满".into(), chat_type: 1 });
        } else {
            let item = match guard.make_item(item_index, good.count) {
                Some(item) => item,
                None => return,
            };
            let view = items::item_view(&guard, &item);
            if let Some(character) = character_mut(&mut guard, session_id) {
                character.gold -= price;
                character.inventory.push(item);
                to_session.push(ServerMessage::NewItemInfo(ItemInfoView {
                    item_index: info.id, name: info.name.clone(), image: info.image, kind: info.kind,
                }));
                to_session.push(ServerMessage::GainedItem(view));
                to_session.push(ServerMessage::Chat {
                    message: format!("购买 {} ×{}，花费 {price} 金币", info.name, good.count),
                    chat_type: 1,
                });
            }
        }
        if let Some(stats) = stats_for_session(&guard, session_id) {
            to_session.push(ServerMessage::CharacterStats(stats));
        }
        guard.save();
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
