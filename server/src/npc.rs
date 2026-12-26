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
    let mut requested_input: Option<(u32, String)> = None;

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
        } else if scripts::is_input_page(&key_normal) && guard.sessions.get(&session_id)
            .and_then(|s| s.npc_input_str.as_ref()).is_none()
        {
            // C# NPCScript.Call:1274：`[@@` 页首次进入时先向客户端请求输入，
            // 收到 C.NPCConfirmInput 后再携带 NPCInputStr 重新进入本页。
            // C# NPCScript.Call:1277 直接回传大写的 `[@@KEY]`（客户端原样填回 PageName）。
            // deliver 必须在释放 state 锁之后调用。
            requested_input = Some((npc_object_id, key_normal.clone()));
            if let Some(session) = guard.sessions.get_mut(&session_id) {
                session.npc_object_id = Some(npc_object_id);
                session.npc_page = key_normal.clone();
                session.npc_input_str = None;
            }
        } else {
            let player = match player_snapshot(&guard, session_id) {
                Some(player) => player,
                None => return,
            };
            let input_str = guard.sessions.get(&session_id)
                .and_then(|s| s.npc_input_str.clone());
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
                            &segment.else_acts, input_str.as_deref(),
                            &mut to_session, &mut teleport, &mut goto, &mut lines,
                        );
                    } else {
                        lines.extend(segment.say.iter().cloned());
                        apply_actions(
                            &mut guard, state, session_id, npc_object_id, &npc.name, &script,
                            &segment.acts, input_str.as_deref(),
                            &mut to_session, &mut teleport, &mut goto, &mut lines,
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

            // 文本变量替换：`<$USERNAME>` / `<$LEVEL>` / `%INPUTSTR`。
            let player_name = player_name(&guard, session_id);
            for line in lines.iter_mut() {
                *line = line.replace("<$USERNAME>", &player_name)
                    .replace("<$LEVEL>", &player.level.to_string())
                    .replace("<$NPCNAME>", &npc.name)
                    .replace("%INPUTSTR", input_str.as_deref().unwrap_or(""));
            }

            if let Some(stats) = stats_for_session(&guard, session_id) {
                to_session.push(ServerMessage::CharacterStats(stats));
            }
            to_session.push(ServerMessage::NpcResponse { lines });
            // 商店/出售/修理页：按 C# `NPCScript.ProcessSpecial` 下发对应面板包。
            let goods_on = guard.goods_config.on;
            let hide_added_stats = guard.goods_config.hide_added_stats;
            match current.as_str() {
                "@BUY" | "@BUYNEW" | "@BUYSELL" | "@BUYSELLNEW" => {
                    let mut items = goods_views(&guard, &script);
                    // C# NPCScript.cs:1345：`Settings.GoodsOn` 时把 NPC 的 UsedGoods 追加到普通商店。
                    if goods_on && matches!(current.as_str(), "@BUY" | "@BUYSELL") {
                        items.extend(used_goods_views(&guard, npc_object_id));
                    }
                    to_session.push(ServerMessage::NpcGoods {
                        items,
                        rate: NPC_RATE,
                        panel_type: panel_type::BUY,
                        hide_added_stats,
                    });
                    if matches!(current.as_str(), "@BUYSELL" | "@BUYSELLNEW") {
                        to_session.push(ServerMessage::NpcSell);
                    }
                }
                "@PEARLBUY" => {
                    to_session.push(ServerMessage::NpcPearlGoods {
                        items: goods_views(&guard, &script),
                        rate: NPC_RATE,
                        panel_type: panel_type::BUY,
                    });
                }
                "@BUYUSED" => {
                    if goods_on {
                        to_session.push(ServerMessage::NpcGoods {
                            items: used_goods_views(&guard, npc_object_id),
                            rate: NPC_RATE,
                            panel_type: panel_type::BUY_SUB,
                            hide_added_stats,
                        });
                    }
                }
                "@STORAGE" => {
                    // C# NPCScript.ProcessSpecial:1413 → PlayerObject.SendStorage() + S.NPCStorage。
                    if let Some(items) = storage_views(&guard, session_id) {
                        to_session.push(ServerMessage::UserStorage { items });
                        to_session.push(ServerMessage::NpcStorage);
                    }
                }
                "@SELL" => to_session.push(ServerMessage::NpcSell),
                "@REPAIR" => to_session.push(ServerMessage::NpcRepair { rate: NPC_RATE }),
                "@SREPAIR" => to_session.push(ServerMessage::NpcSRepair { rate: NPC_RATE }),
                "@BUYBACK" => {
                    if goods_on {
                        let items = guard.npc_buyback.get(&(npc_object_id, session_id))
                            .map(|list| list.iter()
                                .map(|item| items::item_view(&guard, item))
                                .collect())
                            .unwrap_or_default();
                        to_session.push(ServerMessage::NpcGoods {
                            items, rate: NPC_RATE, panel_type: panel_type::BUY,
                            hide_added_stats: false,
                        });
                    }
                }
                _ => {}
            }
            log_line = Some(format!("[NPC脚本] {} 与 {} 对话 -> {}", player_name, npc.name, current));
        }

        if let Some(session) = guard.sessions.get_mut(&session_id) {
            session.npc_object_id = if close { None } else { Some(npc_object_id) };
            session.npc_page = final_page.clone();
            // C# NPCScript.Call:1303：页面执行结束即移除 NPCInputStr。
            session.npc_input_str = None;
        }
        guard.save();
    }

    if let Some((npc_id, page)) = requested_input {
        deliver(state, session_id, vec![ServerMessage::NpcRequestInput {
            npc_id, page_name: format!("[{page}]"),
        }]);
        return;
    }

    if let Some((map, x, y)) = teleport {
        crate::net::teleport_player(state, logs, maps, session_id, &map, x, y);
    }
    deliver(state, session_id, to_session);
    if let Some(line) = log_line {
        push_log(logs, line);
    }
}

/// C# `MirConnection.NPCConfirmInput`（`MirConnection.cs:2729`）：
/// 写入 `Player.NPCData["NPCInputStr"]` 后重新调用当前 NPC 的输入页。
pub fn confirm_input(
    state: &SharedState,
    logs: &SharedLog,
    maps: Arc<Vec<MapInfoEntry>>,
    session_id: u64,
    npc_id: u32,
    page_name: &str,
    value: &str,
) {
    let key = scripts::normalize_key(page_name);
    if !scripts::is_input_page(&key) {
        return;
    }
    {
        let guard = state.lock().unwrap();
        let Some(session) = guard.sessions.get(&session_id) else { return };
        if session.stage != Stage::Game || session.npc_object_id != Some(npc_id) {
            return;
        }
        // 只有先收到 S.NPCRequestInput 的输入页才允许确认，防止伪造 %INPUTSTR。
        if session.npc_page != key {
            return;
        }
    }
    {
        let mut guard = state.lock().unwrap();
        if let Some(session) = guard.sessions.get_mut(&session_id) {
            session.npc_input_str = Some(value.to_string());
        }
    }
    call(state, logs, maps, session_id, npc_id, page_name);
}

/// C# `PlayerObject.CanUseStoragePage`：仅在当前 NPC 页为 `@STORAGE` 时允许使用账号仓储。
fn can_use_storage_page(guard: &RuntimeState, session_id: u64) -> bool {
    guard.sessions.get(&session_id)
        .map(|s| s.npc_page.eq_ignore_ascii_case("@STORAGE"))
        .unwrap_or(false)
}

fn storage_views(guard: &RuntimeState, session_id: u64) -> Option<Vec<Option<UserItemView>>> {
    let account_name = guard.sessions.get(&session_id)?.account.as_ref()?;
    let account = guard.accounts.get(account_name)?;
    Some(account.storage.iter()
        .map(|slot| slot.as_ref().map(|item| items::item_view(guard, item)))
        .collect())
}

/// 仓储操作共用的会话与 NPC 距离校验（C# `PlayerObject.StoreItem` / `TakeBackItem`）。
fn storage_access_ok(guard: &RuntimeState, session_id: u64) -> bool {
    if !can_use_storage_page(guard, session_id) {
        return false;
    }
    let Some(npc_id) = guard.sessions.get(&session_id).and_then(|s| s.npc_object_id) else {
        return false;
    };
    npc_in_range(guard, session_id, npc_id)
}

/// C# `C.StoreItem(15)` → `S.StoreItem(43)`（`PlayerObject.StoreItem`）。
/// 只把物品移入空的合法仓储格，背包空槽下标保持不动。
pub fn store_item(state: &SharedState, session_id: u64, from: i32, to: i32) {
    let response = {
        let mut guard = state.lock().unwrap();
        let mut success = false;
        if storage_access_ok(&guard, session_id) && from >= 0 && to >= 0 {
            let account_name = guard.sessions.get(&session_id).and_then(|s| s.account.clone());
            let char_index = guard.sessions.get(&session_id).and_then(|s| s.char_index);
            if let (Some(account_name), Some(char_index)) = (account_name, char_index) {
                let from = from as usize;
                let to = to as usize;
                let allowed = if let Some(account) = guard.accounts.get(&account_name) {
                    let valid_slot = to < account.storage.len()
                        && crate::state::is_valid_storage_index(to, account.has_expanded_storage);
                    let can_store = account.characters.iter()
                        .find(|c| c.index == char_index)
                        .and_then(|c| c.inventory.get(from))
                        .and_then(|slot| slot.as_ref())
                        .map(|item| {
                            let bind = guard.entities.items.get(&item.item_index)
                                .map(|info| info.bind).unwrap_or(0);
                            (bind & bind_mode::DONT_STORE) == 0
                        })
                        .unwrap_or(false);
                    valid_slot && can_store && account.storage[to].is_none()
                } else {
                    false
                };
                if allowed {
                    if let Some(account) = guard.accounts.get_mut(&account_name) {
                        if let Some(character) = account.characters.iter_mut()
                            .find(|c| c.index == char_index)
                        {
                            if from < character.inventory.len() {
                                if let Some(item) = character.inventory[from].take() {
                                    account.storage[to] = Some(item);
                                    success = true;
                                }
                            }
                        }
                    }
                }
                if success {
                    guard.save();
                }
            }
        }
        ServerMessage::StoreItem { from, to, success }
    };
    crate::net::send(state, session_id, response);
}

/// C# `C.TakeBackItem(16)` → `S.TakeBackItem(42)`（`PlayerObject.TakeBackItem`）。
pub fn take_back_item(state: &SharedState, session_id: u64, from: i32, to: i32) {
    let response = {
        let mut guard = state.lock().unwrap();
        let mut success = false;
        if storage_access_ok(&guard, session_id) && from >= 0 && to >= 0 {
            let account_name = guard.sessions.get(&session_id).and_then(|s| s.account.clone());
            let char_index = guard.sessions.get(&session_id).and_then(|s| s.char_index);
            if let (Some(account_name), Some(char_index)) = (account_name, char_index) {
                if let Some(account) = guard.accounts.get_mut(&account_name) {
                    let from = from as usize;
                    let to = to as usize;
                    let valid_slot = from < account.storage.len()
                        && crate::state::is_valid_storage_index(from, account.has_expanded_storage);
                    let target_empty = account.characters.iter()
                        .find(|c| c.index == char_index)
                        .and_then(|c| c.inventory.get(to))
                        .map(|slot| slot.is_none())
                        .unwrap_or(false);
                    if valid_slot && target_empty && account.storage[from].is_some() {
                        let item = account.storage[from].take().unwrap();
                        if let Some(character) = account.characters.iter_mut()
                            .find(|c| c.index == char_index)
                        {
                            character.inventory[to] = Some(item);
                            success = true;
                        }
                    }
                }
                if success {
                    guard.save();
                }
            }
        }
        ServerMessage::TakeBackItem { from, to, success }
    };
    crate::net::send(state, session_id, response);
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

/// C# `Enum.TryParse<MirClass>(param, true)` 后只接受 5 个有效职业（`NPCSegment.cs:3926`）。
fn parse_mir_class(name: &str) -> Option<u8> {
    match name.trim().to_ascii_lowercase().as_str() {
        "warrior" | "0" => Some(0),
        "wizard" | "1" => Some(1),
        "taoist" | "2" => Some(2),
        "assassin" | "3" => Some(3),
        "archer" | "4" => Some(4),
        _ => None,
    }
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
    input_str: Option<&str>,
    to_session: &mut Vec<ServerMessage>,
    teleport: &mut Option<(String, i32, i32)>,
    goto: &mut Option<String>,
    lines: &mut Vec<String>,
) {
    let _ = (state, npc_object_id, npc_name, script);
    for action in actions {
        // C# NPCSegment.Act：动作参数按 %INPUTSTR 替换后再分派。
        let Some(action) = scripts::expand_script_action(action, input_str) else { continue };
        match &action {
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
                // C# NPCSegment.cs:3977：技能名解析不到、已学会、技能表无定义都直接跳过（不升级已有技能）；
                // 新技能 `Key = 0`、`Level = min(3, 脚本等级)`，只下发 S.NewMagic。
                let Some(spell) = rustcrystal_common::data::resolve_spell_name(
                    name, &guard.entities.magics,
                ) else {
                    continue;
                };
                if !guard.entities.magics.contains_key(&spell) { continue; }
                let already = character_mut(guard, session_id)
                    .map(|c| c.magics.iter().any(|m| m.spell == spell))
                    .unwrap_or(true);
                if already { continue; }
                let magic = CharacterMagic {
                    spell,
                    level: (*level).min(3),
                    experience: 0,
                    key: 0,
                    cast_time_ms: 0,
                };
                let Some(character) = character_mut(guard, session_id) else { continue };
                character.magics.push(magic.clone());
                to_session.push(ServerMessage::NewMagic(items::magic_view(guard, &magic)));
            }
            ScriptAction::RemoveSkill { name } => {
                // C# NPCSegment.cs:3994：从后往前删掉所有匹配技能，每删一个按原下标下发 S.RemoveMagic。
                let Some(spell) = rustcrystal_common::data::resolve_spell_name(
                    name, &guard.entities.magics,
                ) else {
                    continue;
                };
                let Some(character) = character_mut(guard, session_id) else { continue };
                for i in (0..character.magics.len()).rev() {
                    if character.magics[i].spell != spell { continue; }
                    character.magics.remove(i);
                    to_session.push(ServerMessage::RemoveMagic { place_id: i as i32 });
                }
            }
            ScriptAction::ChangeClass { class_name } => {
                // C# NPCSegment.cs:3926：接受 Warrior/Wizard/Taoist/Assassin/Archer（含数字 0..4），
                // 改职业后删掉新职业用不了的技能并逐个补发 S.RemoveMagic，再重算属性、压低超限 HP/MP。
                let Some(class_id) = parse_mir_class(class_name) else { continue };
                let entities = guard.entities.clone();
                let snapshot = {
                    let Some(character) = character_mut(guard, session_id) else { continue };
                    character.class_id = class_id;
                    for i in (0..character.magics.len()).rev() {
                        let spell = character.magics[i].spell;
                        if entities.class_can_use_spell(class_id, spell) { continue; }
                        character.magics.remove(i);
                        to_session.push(ServerMessage::RemoveMagic { place_id: i as i32 });
                    }
                    character.clone()
                };
                let derived = guard.derived_stats(&snapshot);
                let (hp, mp) = (snapshot.hp.min(derived.max_hp), snapshot.mp.min(derived.max_mp));
                if hp != snapshot.hp || mp != snapshot.mp {
                    if let Some(character) = character_mut(guard, session_id) {
                        character.hp = hp;
                        character.mp = mp;
                    }
                    to_session.push(ServerMessage::HealthChanged { hp, mp });
                }
                let stats_source = character_mut(guard, session_id)
                    .map(|c| c.clone())
                    .unwrap_or(snapshot);
                to_session.push(ServerMessage::CharacterStats(items::stats_message(guard, &stats_source)));
            }
            // 展开后的 Raw 已重新解析为具体动作；此处仅作穷尽匹配。
            ScriptAction::Raw(_) => {}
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

/// NPC 的二手商品列表视图（C# `callingNPC.UsedGoods`）。
fn used_goods_views(guard: &RuntimeState, npc_object_id: u32) -> Vec<UserItemView> {
    guard.npc_used_goods.get(&npc_object_id)
        .map(|list| list.iter().map(|item| items::item_view(guard, item)).collect())
        .unwrap_or_default()
}

/// 到期买回物品转入 NPC 二手商品列表（C# `NPCObject.ProcessGoods`）。
/// 每 `Settings.GoodsBuyBackTime` 分钟执行一次，受 `Settings.GoodsOn` / `GoodsMaxStored` 限制。
pub fn process_goods_timers(guard: &mut RuntimeState) {
    if !guard.goods_config.on { return; }
    let interval = (guard.goods_config.buy_back_time_minutes as u64).saturating_mul(60_000).max(60_000);
    let now = guard.time_ms;
    if now < guard.next_goods_process_ms { return; }
    guard.next_goods_process_ms = now.saturating_add(interval);

    let buy_back_time = interval;
    let max_stored = guard.goods_config.max_stored as usize;
    let mut keys_to_remove: Vec<(u32, u64)> = Vec::new();
    let mut collected: Vec<(u32, crate::state::CharacterItem)> = Vec::new();
    for (&key, list) in guard.npc_buyback.iter_mut() {
        let mut expired = Vec::new();
        list.retain(|item| {
            if item.buyback_expiry_date_ms.saturating_add(buy_back_time) <= now {
                expired.push(item.clone());
                false
            } else {
                true
            }
        });
        for item in expired {
            collected.push((key.0, item));
        }
        if list.is_empty() {
            keys_to_remove.push(key);
        }
    }
    for key in keys_to_remove {
        guard.npc_buyback.remove(&key);
    }
    for (npc_id, item) in collected {
        // C# NPCObject.cs:108：脚本 [USEDTYPES] 非空时过滤不接受的类型。
        let used_types = active_script(guard, npc_id)
            .map(|s| s.used_types).unwrap_or_default();
        if !used_types.is_empty() {
            let kind = guard.entities.items.get(&item.item_index).map(|i| i.kind).unwrap_or(0);
            if !used_types.contains(&kind) {
                continue;
            }
        }
        let list = guard.npc_used_goods.entry(npc_id).or_default();
        let same = list.iter().filter(|e| e.item_index == item.item_index).count();
        if max_stored > 0 && same >= max_stored {
            if let Some(pos) = list.iter().position(|e| e.item_index == item.item_index) {
                list.remove(pos);
            } else if !list.is_empty() {
                list.remove(0);
            }
        }
        list.push(item);
    }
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

/// 原版 `Functions.InRange(NPC, Player, Globals.DataRange)`：当前地图且切比雪夫距离 ≤16。
fn npc_in_range(guard: &RuntimeState, session_id: u64, npc_object_id: u32) -> bool {
    let Some(session) = guard.sessions.get(&session_id) else { return false };
    let Some(account) = session.account.as_ref() else { return false };
    let Some(character) = guard.accounts.get(account).and_then(|a| {
        a.characters.iter().find(|c| Some(c.index) == session.char_index)
    }) else { return false };
    let Some(npc) = guard.world.npcs.get(&npc_object_id) else { return false };
    if guard.character_map(session_id).as_deref() != Some(guard.current_map.as_str()) {
        return false;
    }
    const DATA_RANGE: i32 = 16;
    (npc.x - character.x).abs() <= DATA_RANGE && (npc.y - character.y).abs() <= DATA_RANGE
}

fn types_allows(script: &NpcScript, kind: u8) -> bool {
    script.types.is_empty() || script.types.contains(&kind)
}

/// 原版 `UserItem.Price()`：按当前/最大持久折算物品价值并乘数量。
fn original_item_price(info: &rustcrystal_common::data::ItemInfo, max_dura: u16,
                       current_dura: u16, count: u16) -> u64 {
    let price = info.price as f32;
    let durability = info.durability as f32;
    let mut p = price;
    if durability > 0.0 && max_dura > 0 {
        let mut cur = max_dura as f32 * ((price / 2.0) / durability);
        cur = (cur / 2.0 + (cur / 2.0) * (current_dura as f32 / max_dura as f32)
            + price / 2.0).floor();
        p = cur;
    }
    (p * count.max(1) as f32) as u64
}

/// 原版 `UserItem.RepairPrice()`（不含 NPC Rate 和特殊修理 ×3）。
fn original_repair_price(info: &rustcrystal_common::data::ItemInfo, max_dura: u16,
                         current_dura: u16, count: u16) -> u64 {
    if info.durability == 0 || max_dura == 0 {
        return 0;
    }
    let price = info.price as f32;
    let durability = info.durability as f32;
    let p = (max_dura as f32 * ((price / 2.0) / durability) + price / 2.0).floor() as u64;
    let cost = p.saturating_mul(count.max(1) as u64)
        .saturating_sub(original_item_price(info, max_dura, current_dura, count));
    cost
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
        let is_pearl = session.npc_page.eq_ignore_ascii_case("@PEARLBUY");
        let is_used_page = session.npc_page.eq_ignore_ascii_case("@BUYUSED");
        if count == 0 { return; }
        if let Some(map) = guard.character_map(session_id) { guard.activate_world(&map); }
        if !npc_in_range(&guard, session_id, npc_object_id) { return; }
        let Some(script) = active_script(&guard, npc_object_id) else { return };
        let buyback_item: Option<super::state::CharacterItem>;
        let used_item: Option<super::state::CharacterItem>;
        let tpl_index = if let Some(good) = script.goods.get(item_index as usize).cloned() {
            buyback_item = None;
            used_item = None;
            let Some(index) = find_item_index(&guard, &good.name) else { return };
            index
        } else if let Some(entry) = guard.npc_used_goods.get(&npc_object_id)
            .and_then(|list| list.iter().find(|it| it.unique_id == item_index).cloned())
        {
            buyback_item = None;
            used_item = Some(entry.clone());
            entry.item_index
        } else if let Some(entry) = guard.npc_buyback.get(&(npc_object_id, session_id))
            .and_then(|list| list.iter().find(|it| it.unique_id == item_index).cloned())
        {
            buyback_item = Some(entry.clone());
            used_item = None;
            entry.item_index
        } else {
            return;
        };
        let existing = buyback_item.as_ref().or(used_item.as_ref());
        let Some(info) = guard.entities.items.get(&tpl_index).cloned() else { return };
        let stack = info.stack_size.max(1);
        let max_count = existing.map(|it| it.count.min(stack)).unwrap_or(stack);
        if count > max_count { return; }
        let base = match existing {
            Some(it) => original_item_price(&info, it.max_dura, it.current_dura, count),
            None => original_item_price(&info, info.durability, info.durability, count),
        };
        let cost = (base as f64 * NPC_RATE as f64) as u64;
        let cost = cost.min(u32::MAX as u64) as u32;
        let (balance, free_slots) = {
            let Some(character) = character_mut(&mut guard, session_id) else { return };
            let balance = if is_pearl { character.pearl_count.max(0) as u64 } else { character.gold as u64 };
            (balance, bag_free_slots(&character.inventory))
        };
        if balance < cost as u64 {
            to_session.push(ServerMessage::Chat {
                message: if is_pearl { "你的珍珠不足。".into() } else { "金币不足".into() },
                chat_type: 1,
            });
        } else if free_slots == 0 {
            to_session.push(ServerMessage::Chat { message: "背包已满".into(), chat_type: 1 });
        } else {
            let item = if let Some(mut purchased) = existing.cloned() {
                purchased.count = count;
                purchased
            } else {
                match guard.make_item(tpl_index, count) {
                    Some(item) => item,
                    None => return,
                }
            };
            let view = items::item_view(&guard, &item);
            let (kind, effect, stack_size) = guard.entities.items.get(&item.item_index)
                .map(|i| (i.kind, i.effect, i.stack_size.max(1)))
                .unwrap_or((0, 0, 1));
            if let Some(character) = character_mut(&mut guard, session_id) {
                if is_pearl {
                    character.pearl_count = (character.pearl_count.saturating_sub(cost as i32)).max(0);
                } else {
                    character.gold -= cost;
                }
                bag_add_item(&mut character.inventory, item, kind, effect, stack_size);
            }
            if is_pearl {
                to_session.push(ServerMessage::UpdateIntelligentCreatureList {
                    pearl_count: character_mut(&mut guard, session_id)
                        .map(|c| c.pearl_count).unwrap_or(0),
                });
            } else {
                to_session.push(ServerMessage::LoseGold { gold: cost });
            }
            to_session.push(ServerMessage::NewItemInfo(ItemInfoView {
                item_index: info.id, name: info.name.clone(), image: info.image, kind: info.kind,
            }));
            to_session.push(ServerMessage::GainedItem(view));
            if used_item.is_some() {
                // C# NPCScript.cs:1630：二手商品购买后移除整条，并按当前页刷新商品列表。
                if let Some(list) = guard.npc_used_goods.get_mut(&npc_object_id) {
                    list.retain(|it| it.unique_id != item_index);
                }
                let mut remaining = goods_views(&guard, &script);
                remaining.extend(used_goods_views(&guard, npc_object_id));
                let refresh_panel = if is_used_page { panel_type::BUY_SUB } else { panel_type::BUY };
                to_session.push(ServerMessage::NpcGoods {
                    items: remaining, rate: NPC_RATE, panel_type: refresh_panel,
                    hide_added_stats: guard.goods_config.hide_added_stats,
                });
            } else if buyback_item.is_some() {
                if let Some(list) = guard.npc_buyback.get_mut(&(npc_object_id, session_id)) {
                    list.retain(|it| it.unique_id != item_index);
                }
                let remaining = guard.npc_buyback.get(&(npc_object_id, session_id))
                    .map(|list| list.iter().map(|it| items::item_view(&guard, it)).collect())
                    .unwrap_or_default();
                to_session.push(ServerMessage::NpcGoods {
                    items: remaining, rate: NPC_RATE, panel_type: panel_type::BUY,
                    hide_added_stats: false,
                });
            }
            to_session.push(ServerMessage::Chat {
                message: if is_pearl {
                    format!("购买 {} ×{}，花费 {cost} 珍珠", info.name, count)
                } else {
                    format!("购买 {} ×{}，花费 {cost} 金币", info.name, count)
                },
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
        if !npc_in_range(&guard, session_id, npc_object_id) {
            to_session.push(ServerMessage::SellItem { unique_id, count, success: false });
            drop(guard);
            deliver(state, session_id, to_session);
            return;
        }
        let Some(script) = active_script(&guard, npc_object_id) else {
            to_session.push(ServerMessage::SellItem { unique_id, count, success: false });
            drop(guard);
            deliver(state, session_id, to_session);
            return;
        };
        let located = character_mut(&mut guard, session_id).and_then(|c| {
                bag_position_by_uid(&c.inventory, unique_id).map(|pos| {
                    let it = c.inventory[pos].as_ref().unwrap();
                    (pos, it.item_index, it.count, it.current_dura, it.max_dura)
                })
            });
        let Some((pos, tpl_index, have, current_dura, max_dura)) = located else {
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
            let full_price = original_item_price(&info, max_dura, current_dura, count);
            let total = ((full_price / 2) as f64 * NPC_RATE as f64) as u64;
            let total = total.min(u32::MAX as u64) as u32;
            let sold_item = character_mut(&mut guard, session_id)
                .and_then(|c| c.inventory[pos].as_ref().cloned());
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
            if guard.goods_config.on {
                if let Some(mut back) = sold_item {
                    back.count = count;
                    back.buyback_expiry_date_ms = guard.time_ms;
                    if count < have {
                        back.unique_id = guard.next_item_unique_id;
                        guard.next_item_unique_id = guard.next_item_unique_id.saturating_add(1);
                    }
                    let limit = guard.goods_config.buy_back_max_stored as usize;
                    let list = guard.npc_buyback.entry((npc_object_id, session_id)).or_default();
                    if limit > 0 && list.len() >= limit { list.remove(0); }
                    list.push(back);
                }
            }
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
            if !npc_in_range(&guard, session_id, npc_object_id) { break 'work; }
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
            let base = original_repair_price(&info, max_dura, cur_dura, count);
            let cost = if special {
                ((base.saturating_mul(3)) as f64 * NPC_RATE as f64) as u64
            } else {
                (base as f64 * NPC_RATE as f64) as u64
            };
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{Account, Session, Stage};
    use std::sync::{Arc, Mutex};

    fn state_with_character(class_id: u8, magics: Vec<CharacterMagic>) -> Arc<Mutex<RuntimeState>> {
        let root = std::path::Path::new("F:/code/Mir2/Crystal/Build/Server/Release");
        let mut state = RuntimeState::new(
            root,
            std::path::PathBuf::from("nonexistent-skill-accounts.txt"),
            false,
        );
        state.accounts.insert("a".into(), Account {
            password_hash: 0,
            characters: vec![Character {
                index: 1, name: "技能测试".into(), gender: 0, class_id, level: 1,
                x: 0, y: 0, direction: 0, map: "0".into(), hp: 9999, mp: 9999, exp: 0, gold: 0,
                pk_points: 0, a_mode: 0, p_mode: 0, dead: false, brown_until_ms: 0,
                pk_point_at_ms: 0, last_hitter: 0, last_hit_at_ms: 0,
                bind_map: "0".into(), bind_x: 0, bind_y: 0,
                inventory: crate::state::empty_bag(), equipment: vec![None; 14],
                magics, buffs: vec![], lover_index: 0, lover_date: 0,
                mentor_index: 0, mentee_exp: 0, allow_marriage: true, allow_mentor: true,
                heal_amount: 0, heal_time_ms: 0, action_time_ms: 0, spell_time_ms: 0,
                attack_time_ms: 0,
                operate_time_ms: 0,
                enter_seq: 0,
            
                poisons: Vec::new(),
                hidden: false,
                rev_time_ms: 0,
                reincarnation_host: None,
                reincarnation_ready: false,
                active_reincarnation: false,
                reincarnation_target: None,
                reincarnation_expire_time_ms: 0,
                current_poison: 0,
                last_access: 0,
                pearl_count: 0,
            }],
            ..Default::default()
        });
        state.sessions.insert(1, Session {
            id: 1, ip: "127.0.0.1".into(), nonce: String::new(), stage: Stage::Game,
            account: Some("a".into()), char_index: Some(1), object_id: 7,
            npc_object_id: None, npc_page: String::new(), npc_input_str: None, allow_group: true,
            group_invite: None, marriage_invite: None, divorce_invite: None, mentor_invite: None,
            world_map_setup_sent: false, next_teleport_at: None, next_attack_at: None,
            visible: std::collections::HashSet::new(), world_ready: true,
            allow_trade: true, trade_invite: None, trade_partner: None,
            trade_items: vec![None; 10], trade_gold: 0, trade_locked: false, next_trade_at: None,
            unlock_curse: false,
            tx: crate::state::SessionOutbox::for_test(std::sync::mpsc::sync_channel(256).0),
        });
        Arc::new(Mutex::new(state))
    }

    fn run_actions(state: &Arc<Mutex<RuntimeState>>, actions: &[ScriptAction]) -> Vec<ServerMessage> {
        let mut guard = state.lock().unwrap();
        let script = NpcScript::default();
        let mut to_session = Vec::new();
        let mut teleport = None;
        let mut goto = None;
        let mut lines = Vec::new();
        apply_actions(
            &mut guard, state, 1, 0, "测试NPC", &script, actions, None,
            &mut to_session, &mut teleport, &mut goto, &mut lines,
        );
        to_session
    }

    fn character(state: &Arc<Mutex<RuntimeState>>) -> Character {
        state.lock().unwrap().accounts.get("a").unwrap()
            .characters.iter().find(|c| c.index == 1).unwrap().clone()
    }

    #[test]
    fn giveskill_skips_known_spells_and_uses_zero_key_like_csharp() {
        let state = state_with_character(0, vec![]);
        // C# NPCSegment.cs:3977：新技能 Level = min(3, 等级)、Key = 0，只发 S.NewMagic。
        let msgs = run_actions(&state, &[ScriptAction::GiveSkill { name: "Fencing".into(), level: 3 }]);
        assert_eq!(msgs.len(), 1);
        match &msgs[0] {
            ServerMessage::NewMagic(m) => {
                assert_eq!(m.spell, 1);
                assert_eq!(m.level, 3);
                assert_eq!(m.key, 0);
                assert_eq!(m.name, "基本剑术");
            }
            other => panic!("期望 NewMagic，收到 {other:?}"),
        }
        assert_eq!(character(&state).magics.len(), 1);
        // 已学会时直接跳过：既不下发 MagicLeveled，也不改等级（C# `Any(e => e.Spell == skill) → break`）。
        let msgs = run_actions(&state, &[ScriptAction::GiveSkill { name: "Fencing".into(), level: 1 }]);
        assert!(msgs.is_empty(), "已学会不应再发包：{msgs:?}");
        let c = character(&state);
        assert_eq!(c.magics.len(), 1);
        assert_eq!(c.magics[0].level, 3, "已学会不应被脚本改等级");
        // 中文技能名按数据库名解析（C# Envir.TryGetSpell 同样支持）。
        let msgs = run_actions(&state, &[ScriptAction::GiveSkill { name: "火球术".into(), level: 9 }]);
        assert!(matches!(&msgs[0], ServerMessage::NewMagic(m) if m.spell == 31 && m.level == 3 && m.key == 0));
        // 未知技能名无效果。
        assert!(run_actions(&state, &[ScriptAction::GiveSkill { name: "NoSuchSpell".into(), level: 3 }]).is_empty());
        assert_eq!(character(&state).magics.len(), 2);
    }

    #[test]
    fn removeskill_removes_all_matches_back_to_front_with_place_ids() {
        let magic = |spell: u8, key: u8| CharacterMagic { spell, level: 1, experience: 0, key, cast_time_ms: 0 };
        let state = state_with_character(0, vec![magic(1, 1), magic(31, 2), magic(1, 3)]);
        // C# NPCSegment.cs:3994：从后往前删掉所有匹配项，逐个按删除前下标下发 S.RemoveMagic。
        let msgs = run_actions(&state, &[ScriptAction::RemoveSkill { name: "Fencing".into() }]);
        let place_ids: Vec<i32> = msgs.iter().filter_map(|m| match m {
            ServerMessage::RemoveMagic { place_id } => Some(*place_id),
            _ => None,
        }).collect();
        assert_eq!(place_ids, vec![2, 0]);
        assert_eq!(msgs.len(), 2, "RemoveSkill 只下发 RemoveMagic：{msgs:?}");
        let c = character(&state);
        assert_eq!(c.magics.len(), 1);
        assert_eq!(c.magics[0].spell, 31);
        // 没有该技能时不发包。
        assert!(run_actions(&state, &[ScriptAction::RemoveSkill { name: "Fencing".into() }]).is_empty());
    }

    #[test]
    fn changeclass_removes_invalid_magics_recalculates_and_clamps_hp_mp() {
        let magic = |spell: u8, key: u8| CharacterMagic { spell, level: 1, experience: 0, key, cast_time_ms: 0 };
        // 战士：基本剑术(1，战士书) + 火球术(31，法师书)。
        let state = state_with_character(0, vec![magic(1, 1), magic(31, 2)]);
        let msgs = run_actions(&state, &[ScriptAction::ChangeClass { class_name: "Wizard".into() }]);
        // 改职业：只保留法师能用的火球术（C# MagicClassRules.CanUse 以技能书「需要职业」为准），
        // 删掉基本剑术并按原下标补发 S.RemoveMagic，随后压低超限 HP/MP 并刷新属性。
        assert!(matches!(msgs[0], ServerMessage::RemoveMagic { place_id: 0 }));
        let c = character(&state);
        assert_eq!(c.class_id, 1);
        assert_eq!(c.magics.len(), 1);
        assert_eq!(c.magics[0].spell, 31);
        let guard = state.lock().unwrap();
        let derived = guard.derived_stats(&c);
        assert!(c.hp <= derived.max_hp, "HP 应压回新职业上限：{} > {}", c.hp, derived.max_hp);
        assert!(c.mp <= derived.max_mp);
        assert!(matches!(msgs[1], ServerMessage::HealthChanged { hp, .. } if hp == c.hp));
        assert!(matches!(msgs.last(), Some(ServerMessage::CharacterStats(_))));
        drop(guard);
        // 非法职业名：一个字段都不改（C# Enum.TryParse 失败 / 不在 5 个职业内直接 return）。
        let before = character(&state);
        let msgs = run_actions(&state, &[ScriptAction::ChangeClass { class_name: "Bogus".into() }]);
        assert!(msgs.is_empty());
        assert_eq!(character(&state).class_id, before.class_id);
        // 数字写法（C# Enum.TryParse 接受 "2" → Taoist）：道士保留技能书属道士的治愈术(61)。
        let state = state_with_character(0, vec![magic(1, 1), magic(61, 2)]);
        let msgs = run_actions(&state, &[ScriptAction::ChangeClass { class_name: "2".into() }]);
        assert!(matches!(msgs[0], ServerMessage::RemoveMagic { place_id: 0 }));
        let c = character(&state);
        assert_eq!(c.class_id, 2);
        assert_eq!(c.magics.iter().map(|m| m.spell).collect::<Vec<_>>(), vec![61]);
    }

    #[test]
    fn original_item_price_and_repair_price_match_csharp() {
        let info = rustcrystal_common::data::ItemInfo {
            price: 1000, durability: 10000, ..Default::default()
        };
        // 满持久：Price() = 模板单价 × 数量。
        assert_eq!(original_item_price(&info, 10000, 10000, 5), 5000);
        // 半持久：C# ItemData.cs Price() = floor(125+125*0.5+500)=875，再 ×2。
        assert_eq!(original_item_price(&info, 10000, 5000, 2), 1750);
        // RepairPrice() = 1000*2 - Price()。
        assert_eq!(original_repair_price(&info, 10000, 5000, 2), 250);
        // 满持久不需要修理。
        assert_eq!(original_repair_price(&info, 10000, 10000, 1), 0);
    }
}
