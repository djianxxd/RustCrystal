//! 玩家间交易（对应 C# `PlayerObject` 的 `TradeRequest / TradeReply / TradeGold /
//! TradeItem / TradeConfirm / TradeCancel` 与 `DepositTradeItem / RetrieveTradeItem`）。
//!
//! 状态挂在 `Session` 上：`trade_invite`（向自己发起的邀请）、`trade_partner`、
//! `trade_items`（10 格）、`trade_gold`、`trade_locked`、`allow_trade` 与 `next_trade_at`。
//! 放入交易栏的物品会先从角色背包移除；取消交易时按原格 `RetrieveTradeItem` 退回背包
//! （背包满则走邮件，同 C# `GainItemMail`）；双方都锁定后校验背包空间与金币上限并交换。

use crate::items::{item_view, stats_message};
use crate::net::{push_log, SharedLog, SharedState};
use crate::state::{
    bag_add_item, bag_first_free, bag_free_slots, bag_take, Character, CharacterItem, MailRecord,
    RuntimeState, Stage, BELT_SIZE, TRADE_SLOTS,
};
use rustcrystal_common::data::bind_mode;
use rustcrystal_common::protocol::{ServerMessage, UserItemView};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// 交易请求冷却（C# `Setup.ini [Game] TradeDelay`，默认 2000ms）。
const TRADE_DELAY: Duration = Duration::from_millis(2000);

fn now_secs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn send(guard: &RuntimeState, session_id: u64, message: ServerMessage) {
    if let Some(session) = guard.sessions.get(&session_id) {
        let _ = session.tx.send(message.encode());
    }
}

/// 交易提示统一走系统聊天（客户端把 chat_type=1 显示为红底系统消息）。
fn chat(guard: &RuntimeState, session_id: u64, text: impl Into<String>) {
    send(guard, session_id, ServerMessage::Chat { message: text.into(), chat_type: 1 });
}

fn character_key(guard: &RuntimeState, session_id: u64) -> Option<(String, i32)> {
    let session = guard.sessions.get(&session_id)?;
    if session.stage != Stage::Game {
        return None;
    }
    Some((session.account.clone()?, session.char_index?))
}

fn character<'a>(guard: &'a RuntimeState, session_id: u64) -> Option<&'a Character> {
    let (account, index) = character_key(guard, session_id)?;
    guard.accounts.get(&account)?
        .characters.iter().find(|c| c.index == index)
}

fn character_mut<'a>(guard: &'a mut RuntimeState, session_id: u64) -> Option<&'a mut Character> {
    let (account, index) = character_key(guard, session_id)?;
    guard.accounts.get_mut(&account)?
        .characters.iter_mut().find(|c| c.index == index)
}

fn character_name(guard: &RuntimeState, session_id: u64) -> Option<String> {
    character(guard, session_id).map(|c| c.name.clone())
}

/// 角色当前位置与朝向：(地图文件名, x, y, direction)。
fn character_pos(guard: &RuntimeState, session_id: u64) -> Option<(String, i32, i32, u8)> {
    let c = character(guard, session_id)?;
    Some((c.map.clone(), c.x, c.y, c.direction))
}

fn step_dir(direction: u8) -> (i32, i32) {
    const DX: [i32; 8] = [0, 1, 1, 1, 0, -1, -1, -1];
    const DY: [i32; 8] = [-1, -1, 0, 1, 1, 1, 0, -1];
    let d = (direction % 8) as usize;
    (DX[d], DY[d])
}

/// C# `Functions.DirectionFromPoint`：8 方向（含对角）。
fn dir_from_point(from: (i32, i32), to: (i32, i32)) -> u8 {
    if from.0 < to.0 {
        if from.1 < to.1 { 3 } else if from.1 > to.1 { 1 } else { 2 }
    } else if from.0 > to.0 {
        if from.1 < to.1 { 5 } else if from.1 > to.1 { 7 } else { 6 }
    } else if from.1 < to.1 {
        4
    } else {
        0
    }
}

/// C# `Functions.FacingEachOther`：双方朝向都正对对方。
fn facing_each_other(a: (i32, i32, u8), b: (i32, i32, u8)) -> bool {
    a.2 == dir_from_point((a.0, a.1), (b.0, b.1))
        && b.2 == dir_from_point((b.0, b.1), (a.0, a.1))
}

fn within_data_range(ax: i32, ay: i32, bx: i32, by: i32) -> bool {
    (ax - bx).abs() <= crate::world::DATA_RANGE && (ay - by).abs() <= crate::world::DATA_RANGE
}

fn find_player_at(guard: &RuntimeState, map: &str, x: i32, y: i32, except: u64) -> Option<u64> {
    for s in guard.sessions.values() {
        if s.id == except || s.stage != Stage::Game {
            continue;
        }
        let Some(account) = s.account.as_ref() else { continue };
        let Some(c) = guard.accounts.get(account)
            .and_then(|a| a.characters.iter().find(|c| Some(c.index) == s.char_index))
        else { continue };
        if c.map == map && c.x == x && c.y == y {
            return Some(s.id);
        }
    }
    None
}

fn ensure_offer_slots(guard: &mut RuntimeState, session_id: u64) {
    if let Some(session) = guard.sessions.get_mut(&session_id) {
        if session.trade_items.len() != TRADE_SLOTS {
            session.trade_items.resize(TRADE_SLOTS, None);
        }
    }
}

fn reset_offer(guard: &mut RuntimeState, session_id: u64) {
    if let Some(session) = guard.sessions.get_mut(&session_id) {
        session.trade_invite = None;
        session.trade_items = vec![None; TRADE_SLOTS];
        session.trade_gold = 0;
        session.trade_locked = false;
    }
}

/// 解除双方锁定（放入/取出物品或金币时由 C# `TradeUnlock` 触发）。
pub(crate) fn unlock_both(guard: &mut RuntimeState, session_id: u64) {
    let partner = guard.sessions.get(&session_id).and_then(|s| s.trade_partner);
    if let Some(session) = guard.sessions.get_mut(&session_id) {
        session.trade_locked = false;
    }
    if let Some(pid) = partner {
        if let Some(session) = guard.sessions.get_mut(&pid) {
            session.trade_locked = false;
        }
    }
}

/// 取出某会话交易栏里的全部物品与金币并清空（不负责归还/转移）。
fn take_offer(guard: &mut RuntimeState, session_id: u64) -> (Vec<Option<CharacterItem>>, u32) {
    let Some(session) = guard.sessions.get_mut(&session_id) else {
        return (vec![None; TRADE_SLOTS], 0);
    };
    if session.trade_items.len() != TRADE_SLOTS {
        session.trade_items.resize(TRADE_SLOTS, None);
    }
    let items = std::mem::replace(&mut session.trade_items, vec![None; TRADE_SLOTS]);
    let gold = std::mem::replace(&mut session.trade_gold, 0);
    (items, gold)
}

fn send_stats(guard: &RuntimeState, session_id: u64) {
    let Some((account, index)) = character_key(guard, session_id) else { return };
    let Some(c) = guard.accounts.get(&account)
        .and_then(|a| a.characters.iter().find(|c| c.index == index))
    else { return };
    send(guard, session_id, ServerMessage::CharacterStats(stats_message(guard, c)));
}

/// 把发起者交易栏的当前内容（10 格视图）同步给交易伙伴（C# `S.TradeItem`）。
pub(crate) fn notify_partner_items(guard: &RuntimeState, session_id: u64) {
    if let Some((partner, message)) = partner_items_message(guard, session_id) {
        send(guard, partner, message);
    }
}

/// 构造同步给交易伙伴的 `S.TradeItem`（可在持锁状态下调用，不含二次加锁）。
pub(crate) fn partner_items_message(guard: &RuntimeState, session_id: u64) -> Option<(u64, ServerMessage)> {
    let partner = guard.sessions.get(&session_id)?.trade_partner?;
    let mut views: Vec<Option<UserItemView>> = guard.sessions.get(&session_id)
        .map(|s| {
            let mut slots = s.trade_items.clone();
            slots.resize(TRADE_SLOTS, None);
            slots.iter().map(|slot| slot.as_ref().map(|it| item_view(guard, it))).collect()
        })
        .unwrap_or_default();
    views.resize(TRADE_SLOTS, None);
    Some((partner, ServerMessage::TradeItem { trade_items: views }))
}

/// 背包已满时把交易栏物品通过系统邮件退回（对应 C# `GainItemMail`）。
fn mail_item(guard: &mut RuntimeState, account: &str, item: CharacterItem) {
    let mail_id = guard.next_mail_id;
    guard.next_mail_id = guard.next_mail_id.saturating_add(1);
    let record = MailRecord {
        mail_id,
        sender_name: "系统".to_string(),
        message: "交易取消时背包已满，物品已通过邮件退回。".to_string(),
        opened: false,
        locked: false,
        can_reply: false,
        collected: false,
        date_sent: now_secs(),
        gold: 0,
        items: vec![item],
    };
    if let Some(target) = guard.accounts.get_mut(account) {
        target.mails.push(record);
    }
}

/// 归还某一方的交易栏物品与金币，并下发 `RetrieveTradeItem` / `GainGold`。
fn return_offer(guard: &mut RuntimeState, session_id: u64) {
    let (items, gold) = take_offer(guard, session_id);
    let Some((account, _index)) = character_key(guard, session_id) else { return };
    let mut mailed = false;
    for (slot, item) in items.into_iter().enumerate() {
        let Some(item) = item else { continue };
        let can_hold = character(guard, session_id)
            .map(|c| bag_free_slots(&c.inventory) > 0)
            .unwrap_or(false);
        if can_hold {
            let to = if let Some(c) = character_mut(guard, session_id) {
                let Some(to) = bag_first_free(&c.inventory, BELT_SIZE) else { continue };
                c.inventory[to] = Some(item);
                to as i32
            } else {
                continue;
            };
            send(guard, session_id, ServerMessage::RetrieveTradeItem {
                from: slot as i32,
                to,
                success: true,
            });
        } else {
            mail_item(guard, &account, item);
            mailed = true;
            send(guard, session_id, ServerMessage::RetrieveTradeItem {
                from: slot as i32,
                to: 0,
                success: false,
            });
        }
    }
    if gold > 0 {
        let total = character_mut(guard, session_id)
            .map(|c| {
                c.gold = c.gold.saturating_add(gold);
                c.gold
            })
            .unwrap_or(0);
        send(guard, session_id, ServerMessage::GainGold { amount: gold, total });
    }
    if mailed {
        chat(guard, session_id, "背包已满，部分交易物品已通过邮件退回");
    }
    send_stats(guard, session_id);
}

fn unlock_trade_cancel(guard: &mut RuntimeState, session_id: u64, partner: u64) {
    for sid in [session_id, partner] {
        if let Some(session) = guard.sessions.get_mut(&sid) {
            session.trade_locked = false;
        }
        send(guard, sid, ServerMessage::TradeCancel { unlock: true });
    }
}

/// 取消交易（C# `TradeCancel`）：归还双方物品与金币，再下发 `TradeCancel{unlock=false}`。
fn cancel_pair(guard: &mut RuntimeState, session_id: u64) {
    let Some(partner) = guard.sessions.get(&session_id).and_then(|s| s.trade_partner) else {
        if let Some(session) = guard.sessions.get_mut(&session_id) {
            session.trade_locked = false;
            session.trade_items = vec![None; TRADE_SLOTS];
            session.trade_gold = 0;
        }
        send(guard, session_id, ServerMessage::TradeCancel { unlock: false });
        return;
    };
    let partner_exists = guard.sessions.contains_key(&partner);
    for sid in [session_id, partner] {
        if let Some(session) = guard.sessions.get_mut(&sid) {
            session.trade_partner = None;
            session.trade_locked = false;
        }
    }
    // 先按 C# 顺序下发 RetrieveTradeItem（客户端把物品从交易栏放回背包），再 TradeCancel 清空界面。
    return_offer(guard, session_id);
    if partner_exists {
        return_offer(guard, partner);
    }
    send(guard, session_id, ServerMessage::TradeCancel { unlock: false });
    if partner_exists {
        send(guard, partner, ServerMessage::TradeCancel { unlock: false });
    }
    guard.save();
}

/// C# `PlayerObject.TradeRequest`：面向 1 格内、互相面对的玩家发起交易邀请。
pub fn request(state: &SharedState, logs: &SharedLog, session_id: u64) {
    let mut guard = state.lock().unwrap();
    let now = Instant::now();
    {
        let Some(session) = guard.sessions.get(&session_id) else { return };
        if session.stage != Stage::Game { return; }
        if session.next_trade_at.map(|at| now < at).unwrap_or(false) { return; }
        if session.trade_partner.is_some() {
            chat(&guard, session_id, "你已经处于交易中");
            return;
        }
    }
    let Some((map, x, y, dir)) = character_pos(&guard, session_id) else { return };
    if let Some(session) = guard.sessions.get_mut(&session_id) {
        session.next_trade_at = Some(now + TRADE_DELAY);
    }
    let (dx, dy) = step_dir(dir);
    let Some(target_id) = find_player_at(&guard, &map, x + dx, y + dy, session_id) else {
        chat(&guard, session_id, "请面向要交易的玩家");
        return;
    };
    let Some(tpos) = character_pos(&guard, target_id) else { return };
    if !facing_each_other((x, y, dir), (tpos.1, tpos.2, tpos.3)) {
        chat(&guard, session_id, "请面对对方后再发起交易");
        return;
    }
    let Some(session) = guard.sessions.get(&target_id) else { return };
    if session.trade_invite.is_some() {
        chat(&guard, session_id, "对方已有待处理的交易邀请");
        return;
    }
    if !session.allow_trade {
        chat(&guard, session_id, "对方不允许交易");
        return;
    }
    if session.trade_partner.is_some() {
        chat(&guard, session_id, "对方正在交易中");
        return;
    }
    let Some(actor_name) = character_name(&guard, session_id) else { return };
    if let Some(session) = guard.sessions.get_mut(&target_id) {
        session.trade_invite = Some(session_id);
    }
    send(&guard, target_id, ServerMessage::TradeRequest { name: actor_name });
    let _ = logs;
}

/// C# `PlayerObject.TradeReply`：接受后双方进入交易状态并互相收到 `TradeAccept`。
pub fn reply(state: &SharedState, logs: &SharedLog, session_id: u64, accept: bool) {
    let mut guard = state.lock().unwrap();
    let Some(inviter) = guard.sessions.get(&session_id).and_then(|s| s.trade_invite) else { return };
    if let Some(session) = guard.sessions.get_mut(&session_id) {
        session.trade_invite = None;
    }
    let Some(me_name) = character_name(&guard, session_id) else { return };
    if !accept {
        if guard.sessions.contains_key(&inviter) {
            chat(&guard, inviter, format!("{me_name} 拒绝了交易"));
        }
        return;
    }
    let my_free = guard.sessions.get(&session_id).map(|s| s.trade_partner.is_none()).unwrap_or(false);
    if !my_free {
        chat(&guard, session_id, "你已经处于交易中");
        return;
    }
    if !guard.sessions.contains_key(&inviter) {
        return;
    }
    if guard.sessions.get(&inviter).and_then(|s| s.trade_partner).is_some() {
        chat(&guard, session_id, "对方正在交易中");
        return;
    }
    let Some(inviter_name) = character_name(&guard, inviter) else { return };
    reset_offer(&mut guard, session_id);
    reset_offer(&mut guard, inviter);
    if let Some(session) = guard.sessions.get_mut(&session_id) {
        session.trade_partner = Some(inviter);
    }
    if let Some(session) = guard.sessions.get_mut(&inviter) {
        session.trade_partner = Some(session_id);
    }
    send(&guard, session_id, ServerMessage::TradeAccept { name: inviter_name });
    send(&guard, inviter, ServerMessage::TradeAccept { name: me_name });
    let _ = logs;
}

/// `C.DepositTradeItem`：把背包 `from` 槽物品放入自己的交易栏 `to` 格（C# `PlayerObject.DepositTradeItem`）。
pub fn deposit(state: &SharedState, logs: &SharedLog, session_id: u64, from: i32, to: i32) {
    let mut guard = state.lock().unwrap();
    let fail = |guard: &RuntimeState| {
        send(guard, session_id, ServerMessage::DepositTradeItem { from, to, success: false });
    };
    if from < 0 || to < 0 || to as usize >= TRADE_SLOTS {
        fail(&guard);
        return;
    }
    let in_trade = guard.sessions.get(&session_id)
        .map(|s| s.stage == Stage::Game && s.trade_partner.is_some())
        .unwrap_or(false);
    if !in_trade {
        fail(&guard);
        return;
    }
    let item = {
        let Some(c) = character(&guard, session_id) else { fail(&guard); return };
        if from < 0 || from as usize >= c.inventory.len() || c.inventory[from as usize].is_none() {
            fail(&guard);
            return;
        }
        let it = c.inventory[from as usize].clone().unwrap();
        // C# PlayerObject.cs:11959：BindMode.DontTrade 不可放入交易栏。
        let bind = guard.entities.items.get(&it.item_index).map(|i| i.bind).unwrap_or(0);
        if (bind & bind_mode::DONT_TRADE) != 0 {
            fail(&guard);
            return;
        }
        it
    };
    ensure_offer_slots(&mut guard, session_id);
    let slot_used = guard.sessions.get(&session_id)
        .and_then(|s| s.trade_items.get(to as usize))
        .map(|slot| slot.is_some())
        .unwrap_or(true);
    if slot_used {
        fail(&guard);
        return;
    }
    // 先从背包移除（与原版一致：物品进入交易栏后不再占用背包格）。
    if let Some(c) = character_mut(&mut guard, session_id) {
        bag_take(&mut c.inventory, from as usize);
    }
    if let Some(session) = guard.sessions.get_mut(&session_id) {
        session.trade_items[to as usize] = Some(item);
    }
    unlock_both(&mut guard, session_id);
    send(&guard, session_id, ServerMessage::DepositTradeItem { from, to, success: true });
    notify_partner_items(&guard, session_id);
    send_stats(&guard, session_id);
    guard.save();
    let _ = logs;
}

/// `C.RetrieveTradeItem`：把自己交易栏 `from` 格物品放回背包（C# `PlayerObject.RetrieveTradeItem`）。
pub fn retrieve(state: &SharedState, logs: &SharedLog, session_id: u64, from: i32, to: i32) {
    let mut guard = state.lock().unwrap();
    let fail = |guard: &RuntimeState, to: i32| {
        send(guard, session_id, ServerMessage::RetrieveTradeItem { from, to, success: false });
    };
    if from < 0 || from as usize >= TRADE_SLOTS {
        fail(&guard, to);
        return;
    }
    let in_trade = guard.sessions.get(&session_id)
        .map(|s| s.stage == Stage::Game && s.trade_partner.is_some())
        .unwrap_or(false);
    if !in_trade {
        fail(&guard, to);
        return;
    }
    let Some(item) = guard.sessions.get(&session_id)
        .and_then(|s| s.trade_items.get(from as usize))
        .and_then(|slot| slot.clone())
    else {
        fail(&guard, to);
        return;
    };
    // C# PlayerObject.RetrieveTradeItem：目标格必须在背包范围内且为空，否则整包失败。
    let Some(c) = character_mut(&mut guard, session_id) else { fail(&guard, to); return };
    if to < 0 || to as usize >= c.inventory.len() || c.inventory[to as usize].is_some() {
        fail(&guard, to);
        return;
    }
    let pos = to as usize;
    c.inventory[pos] = Some(item);
    if let Some(session) = guard.sessions.get_mut(&session_id) {
        if let Some(slot) = session.trade_items.get_mut(from as usize) {
            *slot = None;
        }
    }
    unlock_both(&mut guard, session_id);
    send(&guard, session_id, ServerMessage::RetrieveTradeItem {
        from, to: pos as i32, success: true,
    });
    notify_partner_items(&guard, session_id);
    send_stats(&guard, session_id);
    guard.save();
    let _ = logs;
}

/// `C.TradeGold`：向交易栏追加金币（C# `PlayerObject.TradeGold`）。
pub fn gold(state: &SharedState, logs: &SharedLog, session_id: u64, amount: u32) {
    let mut guard = state.lock().unwrap();
    if amount == 0 { return; }
    let Some(partner) = guard.sessions.get(&session_id).and_then(|s| s.trade_partner) else { return };
    let have = character(&guard, session_id).map(|c| c.gold).unwrap_or(0);
    if have < amount {
        chat(&guard, session_id, "金币不足");
        return;
    }
    if let Some(c) = character_mut(&mut guard, session_id) {
        c.gold -= amount;
    }
    let trade_gold = if let Some(session) = guard.sessions.get_mut(&session_id) {
        session.trade_gold = session.trade_gold.saturating_add(amount);
        session.trade_gold
    } else {
        return;
    };
    unlock_both(&mut guard, session_id);
    send(&guard, session_id, ServerMessage::LoseGold { gold: amount });
    send(&guard, partner, ServerMessage::TradeGold { amount: trade_gold });
    send_stats(&guard, session_id);
    guard.save();
    let _ = logs;
}

/// `C.TradeConfirm`：锁定/解锁交易；双方都锁定后校验并交换物品与金币（C# `PlayerObject.TradeConfirm`）。
pub fn confirm(state: &SharedState, logs: &SharedLog, session_id: u64, locked: bool) {
    let mut guard = state.lock().unwrap();
    if !locked {
        if let Some(session) = guard.sessions.get_mut(&session_id) {
            session.trade_locked = false;
        }
        return;
    }
    let Some(partner) = guard.sessions.get(&session_id).and_then(|s| s.trade_partner) else {
        cancel_pair(&mut guard, session_id);
        return;
    };
    if !guard.sessions.contains_key(&partner) {
        cancel_pair(&mut guard, session_id);
        return;
    }
    // 确认时仍须同图、在 DataRange 内且互相面对（否则取消交易）。
    let same_place = match (character_pos(&guard, session_id), character_pos(&guard, partner)) {
        (Some(a), Some(b)) => {
            a.0 == b.0
                && within_data_range(a.1, a.2, b.1, b.2)
                && facing_each_other((a.1, a.2, a.3), (b.1, b.2, b.3))
        }
        _ => false,
    };
    if !same_place {
        cancel_pair(&mut guard, session_id);
        return;
    }
    if let Some(session) = guard.sessions.get_mut(&session_id) {
        session.trade_locked = true;
    }
    let partner_locked = guard.sessions.get(&partner).map(|s| s.trade_locked).unwrap_or(false);
    if !partner_locked {
        if let Some(name) = character_name(&guard, session_id) {
            chat(&guard, partner, format!("{name} 正在等待你确认交易"));
        }
        return;
    }

    // 双方都锁定：检查对方能否收下自己的物品与金币（同 C# CanGainItems / CanGainGold）。
    let count_items = |guard: &RuntimeState, sid: u64| -> usize {
        guard.sessions.get(&sid)
            .map(|s| s.trade_items.iter().filter(|slot| slot.is_some()).count())
            .unwrap_or(0)
    };
    let my_items_count = count_items(&guard, session_id);
    let other_items_count = count_items(&guard, partner);
    let my_offer_gold = guard.sessions.get(&session_id).map(|s| s.trade_gold).unwrap_or(0);
    let other_offer_gold = guard.sessions.get(&partner).map(|s| s.trade_gold).unwrap_or(0);
    let my_free = character(&guard, session_id).map(|c| bag_free_slots(&c.inventory)).unwrap_or(0);
    let other_free = character(&guard, partner).map(|c| bag_free_slots(&c.inventory)).unwrap_or(0);
    let my_gold = character(&guard, session_id).map(|c| c.gold).unwrap_or(u32::MAX);
    let other_gold = character(&guard, partner).map(|c| c.gold).unwrap_or(u32::MAX);
    if other_items_count > my_free {
        chat(&guard, session_id, "对方的物品过多，你的背包无法全部接受");
        chat(&guard, partner, "你的背包无法接受对方的全部物品");
        unlock_trade_cancel(&mut guard, session_id, partner);
        return;
    }
    if my_items_count > other_free {
        chat(&guard, partner, "对方的物品过多，你的背包无法全部接受");
        chat(&guard, session_id, "你的背包无法接受对方的全部物品");
        unlock_trade_cancel(&mut guard, session_id, partner);
        return;
    }
    if my_offer_gold > 0 && other_gold.checked_add(my_offer_gold).is_none() {
        chat(&guard, partner, "对方无法接受更多金币");
        chat(&guard, session_id, "对方无法接受你的金币");
        unlock_trade_cancel(&mut guard, session_id, partner);
        return;
    }
    if other_offer_gold > 0 && my_gold.checked_add(other_offer_gold).is_none() {
        chat(&guard, session_id, "对方无法接受更多金币");
        chat(&guard, partner, "对方无法接受你的金币");
        unlock_trade_cancel(&mut guard, session_id, partner);
        return;
    }

    // 交换物品与金币。
    let Some((me_account, me_index)) = character_key(&guard, session_id) else {
        cancel_pair(&mut guard, session_id);
        return;
    };
    let Some((other_account, other_index)) = character_key(&guard, partner) else {
        cancel_pair(&mut guard, session_id);
        return;
    };
    let (my_items, my_gold_offer) = take_offer(&mut guard, session_id);
    let (other_items, other_gold_offer) = take_offer(&mut guard, partner);
    let views_for_me: Vec<UserItemView> = other_items.iter().flatten()
        .map(|item| item_view(&guard, item)).collect();
    let views_for_other: Vec<UserItemView> = my_items.iter().flatten()
        .map(|item| item_view(&guard, item)).collect();
    let my_gold_after = {
        let Some(c) = guard.accounts.get_mut(&me_account)
            .and_then(|a| a.characters.iter_mut().find(|c| c.index == me_index))
        else { return };
        for item in other_items.iter().flatten() {
            bag_add_item(&mut c.inventory, item.clone(), 0, 0, 1);
        }
        c.gold = c.gold.saturating_add(other_gold_offer);
        c.gold
    };
    let other_gold_after = {
        let Some(c) = guard.accounts.get_mut(&other_account)
            .and_then(|a| a.characters.iter_mut().find(|c| c.index == other_index))
        else { return };
        for item in my_items.iter().flatten() {
            bag_add_item(&mut c.inventory, item.clone(), 0, 0, 1);
        }
        c.gold = c.gold.saturating_add(my_gold_offer);
        c.gold
    };
    {
        let me = guard.sessions.get_mut(&session_id);
        if let Some(s) = me {
            s.trade_partner = None;
            s.trade_locked = false;
        }
        let other = guard.sessions.get_mut(&partner);
        if let Some(s) = other {
            s.trade_partner = None;
            s.trade_locked = false;
        }
    }
    let mut to_me: Vec<ServerMessage> = Vec::new();
    let mut to_other: Vec<ServerMessage> = Vec::new();
    for view in views_for_me { to_me.push(ServerMessage::GainedItem(view)); }
    for view in views_for_other { to_other.push(ServerMessage::GainedItem(view)); }
    if other_gold_offer > 0 {
        to_me.push(ServerMessage::GainGold { amount: other_gold_offer, total: my_gold_after });
    }
    if my_gold_offer > 0 {
        to_other.push(ServerMessage::GainGold { amount: my_gold_offer, total: other_gold_after });
    }
    for messages in [&mut to_me, &mut to_other] {
        messages.push(ServerMessage::Chat { message: "交易成功".into(), chat_type: 1 });
        messages.push(ServerMessage::TradeConfirm);
    }
    let me_stats = character(&guard, session_id).map(|c| stats_message(&guard, c));
    let other_stats = character(&guard, partner).map(|c| stats_message(&guard, c));
    for message in to_me { send(&guard, session_id, message); }
    for message in to_other { send(&guard, partner, message); }
    if let Some(stats) = me_stats { send(&guard, session_id, ServerMessage::CharacterStats(stats)); }
    if let Some(stats) = other_stats { send(&guard, partner, ServerMessage::CharacterStats(stats)); }
    guard.save();
    if let (Some(a), Some(b)) = (character_name(&guard, session_id), character_name(&guard, partner)) {
        push_log(logs, format!("[交易] {a} 与 {b} 交易成功"));
    }
}

/// `C.TradeCancel`：主动取消交易。
pub fn cancel(state: &SharedState, logs: &SharedLog, session_id: u64) {
    let mut guard = state.lock().unwrap();
    if !guard.sessions.contains_key(&session_id) { return; }
    cancel_pair(&mut guard, session_id);
    let _ = logs;
}

/// `C.ChangeTrade`：设置是否允许他人向自己发起交易（C# `PlayerObject.AllowTrade`）。
pub fn change_trade(state: &SharedState, session_id: u64, allow: bool) {
    let mut guard = state.lock().unwrap();
    if let Some(session) = guard.sessions.get_mut(&session_id) {
        session.allow_trade = allow;
    }
}

/// 玩家掉线：清除指向他的邀请，并取消进行中的交易（物品/金币归还对方）。
pub fn on_disconnect(guard: &mut RuntimeState, session_id: u64) {
    for session in guard.sessions.values_mut() {
        if session.trade_invite == Some(session_id) {
            session.trade_invite = None;
        }
    }
    let has_partner = guard.sessions.get(&session_id)
        .map(|s| s.trade_partner.is_some())
        .unwrap_or(false);
    if has_partner {
        cancel_pair(guard, session_id);
    } else if let Some(session) = guard.sessions.get_mut(&session_id) {
        session.trade_invite = None;
        session.trade_locked = false;
        session.trade_items = vec![None; TRADE_SLOTS];
        session.trade_gold = 0;
    }
}
