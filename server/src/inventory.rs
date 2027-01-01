//! 背包与交易栏的格子操作，严格对照 C# `PlayerObject.cs`：
//! - `MoveItem`：`PlayerObject.cs:5932`（含 `CanPutInBeltSlot` `PlayerObject.cs:5909`）
//! - `SplitItem`：`PlayerObject.cs:7169`
//! - `MergeItem`：`PlayerObject.cs:7297`
//! - `SortInventory` / `CompareBagItems`：`PlayerObject.cs:8402` / `8445`
//! - `SendInventoryRefresh`：`PlayerObject.cs:9126`
//! - `EquipItem`：`PlayerObject.cs:6175`（含 `HumanObject.CanEquipItem:7947`、鉴定/装备绑定）
//! - `RemoveItem`：`PlayerObject.cs:5632`（含 `CanRemoveItem:8711`、诅咒/婚戒锁定）
//!
//! 当前未对齐范围（C# 支持而本服务端尚无对应系统）：`Storage`（仓库）、
//! `HeroInventory` / `HeroEquipment`（英雄）、`Fishing`（鱼竿宝石槽）、`Refine`（精炼）、
//! `EquipSlotItem`（坐骑/鱼竿/宝石镶嵌槽）。

use crate::lock_ext::LockExt;
use crate::items;
use crate::net::{push_log, send, SharedLog, SharedState};
use crate::state::{
    bag_free_slots, bag_position_by_uid, CharacterItem, RuntimeState, Stage,
    AMULET_BELT_MAXIMUM, AMULET_BELT_MINIMUM, BAG_SLOTS, BELT_SIZE, POTION_BELT_MAXIMUM,
    POTION_BELT_MINIMUM, VISIBLE_BAG_SLOTS,
};
use rustcrystal_common::data::bind_mode;
use rustcrystal_common::protocol::ids::grid_type;
use rustcrystal_common::protocol::{ServerMessage, UserItemView};

const ITEM_TYPE_AMULET: u8 = 8;
const ITEM_TYPE_POTION: u8 = 13;
const ITEM_TYPE_SCROLL: u8 = 17;
const ITEM_TYPE_SCRIPT: u8 = 21;

type Slots = Vec<Option<CharacterItem>>;

enum GridRef<'a> {
    Bag(&'a mut Slots),
    Trade(&'a mut Slots),
}

impl<'a> GridRef<'a> {
    fn slots(&mut self) -> &mut Slots {
        match self {
            GridRef::Bag(s) | GridRef::Trade(s) => s,
        }
    }
}

fn character_key(guard: &RuntimeState, session_id: u64) -> Option<(String, i32)> {
    let session = guard.sessions.get(&session_id)?;
    if session.stage != Stage::Game { return None; }
    Some((session.account.clone()?, session.char_index?))
}

fn character_mut(guard: &mut RuntimeState, session_id: u64) -> Option<&mut crate::state::Character> {
    let (account, index) = character_key(guard, session_id)?;
    guard.accounts.get_mut(&account)?
        .characters.iter_mut().find(|c| c.index == index)
}

fn character_clone(guard: &RuntimeState, session_id: u64) -> Option<crate::state::Character> {
    character_key(guard, session_id).and_then(|(account, index)| {
        guard.accounts.get(&account)?
            .characters.iter().find(|c| c.index == index).cloned()
    })
}

fn trade_partner(guard: &RuntimeState, session_id: u64) -> Option<u64> {
    guard.sessions.get(&session_id).and_then(|s| s.trade_partner)
}

/// 读取一个物品网格的快照，用于合并前规划与失败时不落半截状态。
fn grid_snapshot(guard: &RuntimeState, session_id: u64, grid: u8) -> Option<Slots> {
    let (account, index) = character_key(guard, session_id)?;
    let character = guard.accounts.get(&account)?
        .characters.iter().find(|c| c.index == index)?;
    match grid {
        grid_type::INVENTORY => Some(character.inventory.clone()),
        grid_type::EQUIPMENT => Some(character.equipment.clone()),
        grid_type::TRADE => Some(guard.sessions.get(&session_id)?.trade_items.clone()),
        _ => None,
    }
}

/// 把规划好的网格写回；调用前须在同一把 `RuntimeState` 锁内完成快照与校验。
fn write_grid(guard: &mut RuntimeState, session_id: u64, grid: u8, slots: Slots) -> bool {
    let Some((account, index)) = character_key(guard, session_id) else { return false };
    match grid {
        grid_type::INVENTORY | grid_type::EQUIPMENT => {
            let Some(character) = guard.accounts.get_mut(&account)
                .and_then(|a| a.characters.iter_mut().find(|c| c.index == index))
            else { return false };
            if grid == grid_type::INVENTORY {
                character.inventory = slots;
            } else {
                character.equipment = slots;
            }
            true
        }
        grid_type::TRADE => {
            let Some(session) = guard.sessions.get_mut(&session_id) else { return false };
            session.trade_items = slots;
            true
        }
        _ => false,
    }
}

fn resolve_grid<'a>(guard: &'a mut RuntimeState, session_id: u64, grid: u8) -> Option<GridRef<'a>> {
    match grid {
        grid_type::INVENTORY => {
            let (account, index) = character_key(guard, session_id)?;
            Some(GridRef::Bag(
                &mut guard.accounts.get_mut(&account)?
                    .characters.iter_mut().find(|c| c.index == index)?.inventory,
            ))
        }
        grid_type::TRADE => {
            if !guard.sessions.contains_key(&session_id) { return None; }
            Some(GridRef::Trade(&mut guard.sessions.get_mut(&session_id)?.trade_items))
        }
        _ => None,
    }
}

/// C# `PlayerObject.CanPutInBeltSlot`（`PlayerObject.cs:5909`）：
/// 背包前 6 格快捷栏中，0..4 仅药品/卷轴/瞬移卷轴，4..6 仅护身符。
fn can_put_in_belt_slot(
    guard: &RuntimeState,
    grid: u8,
    item: &CharacterItem,
    slot: usize,
) -> bool {
    if grid != grid_type::INVENTORY || slot >= BELT_SIZE {
        return true;
    }
    let Some(info) = guard.entities.items.get(&item.item_index) else {
        return true;
    };
    if (AMULET_BELT_MINIMUM..AMULET_BELT_MAXIMUM).contains(&slot) {
        return info.kind == ITEM_TYPE_AMULET;
    }
    if slot < POTION_BELT_MAXIMUM {
        return info.kind == ITEM_TYPE_POTION
            || info.kind == ITEM_TYPE_SCROLL
            || (info.kind == ITEM_TYPE_SCRIPT && info.effect == 1);
    }
    false
}

fn position_uid(slots: &Slots, unique_id: u64) -> Option<usize> {
    slots.iter().position(|slot| slot.as_ref().map(|i| i.unique_id == unique_id).unwrap_or(false))
}

fn system_chat(message: impl Into<String>) -> ServerMessage {
    ServerMessage::Chat { message: message.into(), chat_type: 1 }
}

fn stats_of(guard: &RuntimeState, session_id: u64) -> Option<ServerMessage> {
    character_clone(guard, session_id)
        .map(|c| ServerMessage::CharacterStats(items::stats_message(guard, &c)))
}

/// `C.MoveItem(14)` → `S.MoveItem(37)`（C# `PlayerObject.MoveItem`）。
pub fn move_item(
    state: &SharedState,
    logs: &SharedLog,
    session_id: u64,
    grid: u8,
    from: i32,
    to: i32,
) {
    let mut out: Vec<ServerMessage> = Vec::new();
    let mut partner_out: Option<(u64, ServerMessage)> = None;
    {
        let mut guard = state.lock_recover();
        if character_key(&guard, session_id).is_none() { return; }
        let mut success = false;
        // C#：Trade 分支在 switch 内调用 TradeItem() 同步交易栏。
        let partner_sync = grid == grid_type::TRADE;
        if grid == grid_type::INVENTORY || grid == grid_type::TRADE {
            let belt_check = if grid == grid_type::INVENTORY && from >= 0 && from < BAG_SLOTS as i32 {
                character_clone(&guard, session_id).and_then(|c| {
                    c.inventory[from as usize].clone().map(|item| (item, to))
                })
            } else { None };
            if let Some((item, target)) = belt_check {
                if target >= 0 && (target as usize) < BELT_SIZE
                    && !can_put_in_belt_slot(&guard, grid, &item, target as usize)
                {
                    out.push(system_chat("快捷栏只能放置药品、卷轴等消耗品。"));
                    push_log(logs, "[物品] 快捷栏放置被拒绝");
                    out.push(ServerMessage::MoveItem { grid, from, to, success: false });
                } else {
                    let array = resolve_grid(&mut guard, session_id, grid).map(|mut g| g.slots().len());
                    let len = array.unwrap_or(0);
                    if from >= 0 && to >= 0 && (from as usize) < len && (to as usize) < len {
                        let mut g = resolve_grid(&mut guard, session_id, grid).unwrap();
                        let slots = g.slots();
                        if slots[from as usize].is_none() {
                            out.push(system_chat("物品移动错误，请重新操作。"));
                            out.push(ServerMessage::MoveItem { grid, from, to, success: false });
                        } else {
                            let tmp = slots[to as usize].take();
                            slots[to as usize] = slots[from as usize].take();
                            slots[from as usize] = tmp;
                            success = true;
                            out.push(ServerMessage::MoveItem { grid, from, to, success: true });
                        }
                    } else {
                        out.push(ServerMessage::MoveItem { grid, from, to, success: false });
                    }
                }
            } else {
                out.push(ServerMessage::MoveItem { grid, from, to, success: false });
            }
        } else {
            out.push(ServerMessage::MoveItem { grid, from, to, success: false });
        }
        if success {
            guard.save_session(session_id);
        }
        if partner_sync && trade_partner(&guard, session_id).is_some() {
            partner_out = crate::trade::partner_items_message(&guard, session_id);
        }
    }
    for message in out {
        send(state, session_id, message);
    }
    if let Some((partner, message)) = partner_out {
        send(state, partner, message);
    }
}

/// `C.MergeItem(17)` → `S.MergeItem(39)`（C# `PlayerObject.MergeItem`）。
pub fn merge_item(
    state: &SharedState,
    _logs: &SharedLog,
    session_id: u64,
    grid_from: u8,
    grid_to: u8,
    id_from: u64,
    id_to: u64,
) {
    let mut out: Vec<ServerMessage> = Vec::new();
    let mut partner_out: Option<(u64, ServerMessage)> = None;
    {
        let mut guard = state.lock_recover();
        if character_key(&guard, session_id).is_none() { return; }
        let mut success = false;
        let allowed = |g: u8| matches!(g, grid_type::INVENTORY | grid_type::EQUIPMENT | grid_type::TRADE);
        if allowed(grid_from) && allowed(grid_to) {
            // 先纯计算合并结果，不直接改状态：任一查找/校验失败都不能留下半截物品。
            // 支持 INVENTORY / EQUIPMENT / TRADE，且同网格同槽位必须拒绝，避免把源清空后再
            // 解引用同一槽位导致 panic。
            let plan = (|| -> Option<(Slots, Slots)> {
                let from_slots = grid_snapshot(&guard, session_id, grid_from)?;
                let to_slots = if grid_from == grid_to {
                    from_slots.clone()
                } else {
                    grid_snapshot(&guard, session_id, grid_to)?
                };
                let from_pos = position_uid(&from_slots, id_from)?;
                let to_pos = position_uid(&to_slots, id_to)?;
                if grid_from == grid_to && from_pos == to_pos {
                    return None;
                }
                let from_item = from_slots.get(from_pos)?.clone()?;
                let to_item = to_slots.get(to_pos)?.clone()?;
                let from_stack_size = guard.entities.items.get(&from_item.item_index)
                    .map(|i| i.stack_size.max(1)).unwrap_or(1);
                let to_stack_size = guard.entities.items.get(&to_item.item_index)
                    .map(|i| i.stack_size.max(1)).unwrap_or(1);
                if from_stack_size <= 1
                    || from_item.item_index != to_item.item_index
                    || to_item.count >= to_stack_size
                {
                    return None;
                }
                // C#：若涉及 Equipment 格，目标物品必须是 Amulet 才可合并。
                let to_kind = guard.entities.items.get(&to_item.item_index)
                    .map(|i| i.kind).unwrap_or(0);
                if (grid_from == grid_type::EQUIPMENT || grid_to == grid_type::EQUIPMENT)
                    && to_kind != ITEM_TYPE_AMULET
                {
                    return None;
                }
                let space = to_stack_size - to_item.count;
                let consumed_all = from_item.count <= space;
                let mut next_from = from_slots.clone();
                if consumed_all {
                    next_from[from_pos] = None;
                } else {
                    next_from.get_mut(from_pos)?.as_mut()?.count -= space;
                }
                // 同网格时目标副本必须包含刚完成的源格变化，否则写回后会残留源物品。
                let mut next_to = if grid_from == grid_to {
                    next_from.clone()
                } else {
                    to_slots.clone()
                };
                let target = next_to.get_mut(to_pos)?.as_mut()?;
                if consumed_all {
                    target.count = target.count.checked_add(from_item.count)?;
                } else {
                    target.count = to_stack_size;
                }
                Some((next_from, next_to))
            })();
            if let Some((next_from, next_to)) = plan {
                let committed = if grid_from == grid_to {
                    write_grid(&mut guard, session_id, grid_to, next_to)
                } else {
                    write_grid(&mut guard, session_id, grid_from, next_from)
                        && write_grid(&mut guard, session_id, grid_to, next_to)
                };
                if committed {
                        success = true;
                        out.push(ServerMessage::MergeItem {
                            grid_from, grid_to, id_from, id_to, success: true,
                        });
                        // C#：成功后 TradeUnlock() + RefreshStats()
                        crate::trade::unlock_both(&mut guard, session_id);
                        if let Some(stats) = stats_of(&guard, session_id) {
                            out.push(stats);
                        }
                        guard.save_session(session_id);
                }
            }
        }
        if !success {
            out.push(ServerMessage::MergeItem {
                grid_from, grid_to, id_from, id_to, success: false,
            });
        }
        if trade_partner(&guard, session_id).is_some()
            && (grid_from == grid_type::TRADE || grid_to == grid_type::TRADE)
        {
            partner_out = crate::trade::partner_items_message(&guard, session_id);
        }
    }
    for message in out {
        send(state, session_id, message);
    }
    if let Some((partner, message)) = partner_out {
        send(state, partner, message);
    }
}

/// `C.SplitItem(21)` → `S.SplitItem1(45)` + `S.SplitItem(44)`（C# `PlayerObject.SplitItem`）。
pub fn split_item(
    state: &SharedState,
    _logs: &SharedLog,
    session_id: u64,
    grid: u8,
    unique_id: u64,
    count: u16,
) {
    let mut out: Vec<ServerMessage> = Vec::new();
    {
        let mut guard = state.lock_recover();
        if character_key(&guard, session_id).is_none() { return; }
        let mut success = false;
        if grid == grid_type::INVENTORY {
            let located = character_clone(&guard, session_id).and_then(|c| {
                bag_position_by_uid(&c.inventory, unique_id)
                    .map(|pos| (pos, c.inventory[pos].clone().unwrap()))
            });
            if let Some((pos, item)) = located {
                if count >= 1 && count < item.count && bag_free_slots(&character_clone(&guard, session_id).unwrap().inventory) > 0 {
                    if let Some(mut fresh) = guard.make_item(item.item_index, count) {
                        fresh.current_dura = fresh.max_dura;
                        let view: UserItemView = items::item_view(&guard, &fresh);
                        let (kind, effect) = guard.entities.items.get(&fresh.item_index)
                            .map(|i| (i.kind, i.effect)).unwrap_or((0, 0));
                        {
                            let c = character_mut(&mut guard, session_id).unwrap();
                            c.inventory[pos].as_mut().unwrap().count -= count;
                            place_split_item(&mut c.inventory, fresh, kind, effect);
                        }
                        success = true;
                        out.push(ServerMessage::SplitItem1 { grid, unique_id, count, success: true });
                        out.push(ServerMessage::SplitItem { item: Some(view), grid });
                        if let Some(stats) = stats_of(&guard, session_id) {
                            out.push(stats);
                        }
                        guard.save_session(session_id);
                    }
                }
            }
        }
        if !success {
            out.push(ServerMessage::SplitItem1 { grid, unique_id, count, success: false });
        }
    }
    for message in out {
        send(state, session_id, message);
    }
}

/// C# `PlayerObject.SplitItem` 尾部的新物品找格顺序（`PlayerObject.cs:7256`）。
fn place_split_item(bag: &mut Slots, fresh: CharacterItem, kind: u8, effect: u16) {
    let is_potion = kind == ITEM_TYPE_POTION
        || kind == ITEM_TYPE_SCROLL
        || (kind == ITEM_TYPE_SCRIPT && effect == 1);

    if is_potion {
        for i in POTION_BELT_MINIMUM..POTION_BELT_MAXIMUM {
            if bag[i].is_none() { bag[i] = Some(fresh); return; }
        }
    } else if kind == ITEM_TYPE_AMULET {
        for i in AMULET_BELT_MINIMUM..AMULET_BELT_MAXIMUM {
            if bag[i].is_none() { bag[i] = Some(fresh); return; }
        }
    }
    for i in BELT_SIZE..bag.len().min(BAG_SLOTS as usize) {
        if bag[i].is_none() { bag[i] = Some(fresh); return; }
    }
    for i in 0..BELT_SIZE.min(bag.len()) {
        if bag[i].is_none() { bag[i] = Some(fresh); return; }
    }
}

/// `C.SortInventory(155)` → 多次 `S.MoveItem(37)`（C# `PlayerObject.SortInventory`）。
pub fn sort_inventory(state: &SharedState, _logs: &SharedLog, session_id: u64) {
    let mut out: Vec<ServerMessage> = Vec::new();
    {
        let mut guard = state.lock_recover();
        let Some(mut c) = character_clone(&guard, session_id) else { return };
        let start = BELT_SIZE;
        let end = c.inventory.len().min(BELT_SIZE + VISIBLE_BAG_SLOTS);
        let mut swaps = Vec::new();
        if start < end {
            for i in start..end {
                let mut best = i;
                for j in (i + 1)..end {
                    if compare_bag_items(&guard, &c.inventory[j], &c.inventory[best]) == std::cmp::Ordering::Less {
                        best = j;
                    }
                }
                if best == i { continue; }
                c.inventory.swap(i, best);
                swaps.push((i, best));
            }
        }
        if !swaps.is_empty() {
            if let Some(target) = character_mut(&mut guard, session_id) {
                for (i, best) in &swaps {
                    target.inventory.swap(*i, *best);
                }
            }
            // C#：每交换一次发一个 S.MoveItem（From=i, To=best），客户端顺序镜像。
            for (i, best) in swaps {
                out.push(ServerMessage::MoveItem {
                    grid: grid_type::INVENTORY,
                    from: i as i32,
                    to: best as i32,
                    success: true,
                });
            }
        }
        if let Some(stats) = stats_of(&guard, session_id) {
            out.push(stats);
        }
        guard.save_session(session_id);
    }
    for message in out {
        send(state, session_id, message);
    }
}

/// C# `CompareBagItems`（`PlayerObject.cs:8445`）：空格排最后，按 Type → Index → Name(Ordinal)。
fn compare_bag_items(
    guard: &RuntimeState,
    a: &Option<CharacterItem>,
    b: &Option<CharacterItem>,
) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (a, b) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(a), Some(b)) => {
            let ia = guard.entities.items.get(&a.item_index);
            let ib = guard.entities.items.get(&b.item_index);
            match (ia, ib) {
                (None, None) => a.item_index.cmp(&b.item_index),
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(ia), Some(ib)) => {
                    (ia.kind, ia.id, ia.name.as_str()).cmp(&(ib.kind, ib.id, ib.name.as_str()))
                }
            }
        }
    }
}

/// `S.InventoryRefresh(282)`（C# `PlayerObject.SendInventoryRefresh`）。
pub fn send_inventory_refresh(state: &SharedState, session_id: u64) {
    let message = {
        let guard = state.lock_recover();
        let Some(c) = character_clone(&guard, session_id) else { return };
        let items: Vec<Option<UserItemView>> = c.inventory.iter()
            .map(|slot| slot.as_ref().map(|item| items::item_view(&guard, item)))
            .collect();
        ServerMessage::InventoryRefresh { items }
    };
    send(state, session_id, message);
}

/// `C.EquipItem(18)` → `S.EquipItem(38)`（C# `PlayerObject.EquipItem:6175`），
/// 校验顺序与 `HumanObject.CanEquipItem:7947`、诅咒/灵魂绑定/鉴定/装备绑定完全一致。
pub fn equip_item(
    state: &SharedState,
    logs: &SharedLog,
    session_id: u64,
    grid: u8,
    unique_id: u64,
    to: i32,
) {
    let mut out: Vec<ServerMessage> = Vec::new();
    let mut looks = None;
    {
        let mut guard = state.lock_recover();
        let fail = || ServerMessage::EquipItem { grid, unique_id, to, success: false };
        let Some((account, index)) = character_key(&guard, session_id) else { return };
        let (unlock_curse, object_id) = {
            let Some(s) = guard.sessions.get(&session_id) else { return };
            (s.unlock_curse, s.object_id)
        };
        let Some(mut c) = character_clone(&guard, session_id) else { return };
        // C# EquipItem 仅接受 Inventory（本服务端尚未实现 Storage/HeroInventory）。
        if grid != grid_type::INVENTORY || to < 0 || to as usize >= c.equipment.len() {
            out.push(fail());
        } else {
            let to_slot = to as usize;
            let equip_bind = c.equipment[to_slot].as_ref()
                .and_then(|it| guard.entities.items.get(&it.item_index))
                .map(|info| info.bind)
                .unwrap_or(0);
            let equip_cursed = c.equipment[to_slot].as_ref().map(|it| it.cursed).unwrap_or(false);
            let equip_wedding = c.equipment[to_slot].as_ref().map(|it| it.wedding_ring).unwrap_or(-1);
            // C# PlayerObject.cs:6272 / 6293 / 6299
            if equip_cursed && !unlock_curse || equip_wedding != -1 || (equip_bind & bind_mode::DONT_STORE) != 0 {
                out.push(fail());
            } else {
                let pos = match position_uid(&c.inventory, unique_id) {
                    Some(pos) => pos,
                    None => {
                        crate::net::send_now(&mut guard, session_id, fail());
                        return;
                    }
                };
                let mut temp = c.inventory[pos].clone().unwrap();
                // C# PlayerObject.cs:6287：灵魂绑定他人不可装备。
                if temp.soul_bound_id != -1 && temp.soul_bound_id != c.index {
                    out.push(fail());
                } else if let Some(info) = guard.entities.items.get(&temp.item_index).cloned() {
                    if let Some(_reason) = guard.equip_block_reason(&c, &info, to_slot, info.weight as i32) {
                        out.push(fail()); // C# 玩家穿戴失败只回 S.EquipItem{success:false}。
                    } else {
                        // C# PlayerObject.cs:6308..6317：先鉴定/装备绑定并逐次下发 S.RefreshItem。
                        if info.need_identify && !temp.identified {
                            temp.identified = true;
                            out.push(ServerMessage::RefreshItem {
                                item: items::item_view(&guard, &temp),
                                slots_len: info.slots as usize,
                            });
                        }
                        if (info.bind & bind_mode::BIND_ON_EQUIP) != 0 && temp.soul_bound_id == -1 {
                            temp.soul_bound_id = c.index;
                            out.push(ServerMessage::RefreshItem {
                                item: items::item_view(&guard, &temp),
                                slots_len: info.slots as usize,
                            });
                        }
                        if equip_cursed && unlock_curse {
                            if let Some(s) = guard.sessions.get_mut(&session_id) {
                                s.unlock_curse = false;
                            }
                        }
                        let log_name = c.name.clone();
                        looks = Some((object_id, items::character_looks(&guard, &c)));
                        // C# PlayerObject.cs:6322..6326：旧装备回到原背包格，不压缩背包。
                        let old = c.equipment[to_slot].replace(temp);
                        c.inventory[pos] = old;
                        if let Some(acc) = guard.accounts.get_mut(&account) {
                            if let Some(ch) = acc.characters.iter_mut().find(|ch| ch.index == index) {
                                ch.inventory = c.inventory;
                                ch.equipment = c.equipment;
                            }
                        }
                        push_log(logs, format!("[ItemMoved] {} EquipItem {} -> {}", log_name, unique_id, to_slot));
                        out.push(ServerMessage::EquipItem { grid, unique_id, to, success: true });
                    }
                } else {
                    out.push(fail());
                }
            }
        }
        if let Some(c) = character_clone(&guard, session_id) {
            out.push(ServerMessage::CharacterStats(items::stats_message(&guard, &c)));
        }
        guard.save_session(session_id);
        if let Some((object_id, looks)) = looks {
            items::broadcast_looks(&guard, session_id, object_id, looks);
        }
    }
    for message in out {
        send(state, session_id, message);
    }
}

/// `C.RemoveItem(19)` → `S.RemoveItem(40)`（C# `PlayerObject.RemoveItem:5632`），
/// 含 `CanRemoveItem:8711` 的目标格必须为空、诅咒/婚戒锁定。
pub fn remove_item(
    state: &SharedState,
    logs: &SharedLog,
    session_id: u64,
    grid: u8,
    unique_id: u64,
    to: i32,
) {
    let mut out: Vec<ServerMessage> = Vec::new();
    let mut looks = None;
    {
        let mut guard = state.lock_recover();
        let fail = || ServerMessage::RemoveItem { grid, unique_id, to, success: false };
        let Some((account, index)) = character_key(&guard, session_id) else { return };
        let unlock_curse = guard.sessions.get(&session_id).map(|s| s.unlock_curse).unwrap_or(false);
        let object_id = guard.sessions.get(&session_id).map(|s| s.object_id).unwrap_or(0);
        let Some(mut c) = character_clone(&guard, session_id) else { return };
        let to_slot = to as usize;
        if grid != grid_type::INVENTORY || to < 0 || to_slot >= c.inventory.len() {
            out.push(fail());
        } else {
            let Some(from_slot) = position_uid(&c.equipment, unique_id) else {
                crate::net::send_now(&mut guard, session_id, fail());
                return;
            };
            let temp = c.equipment[from_slot].clone().unwrap();
            // C# PlayerObject.cs:5714 / 5720 / 5732 / 5737
            if (temp.cursed && !unlock_curse)
                || temp.wedding_ring != -1
                || c.inventory[to_slot].is_some()
            {
                out.push(fail());
            } else {
                if temp.cursed {
                    if let Some(s) = guard.sessions.get_mut(&session_id) {
                        s.unlock_curse = false;
                    }
                }
                let log_name = c.name.clone();
                looks = Some((object_id, items::character_looks(&guard, &c)));
                c.equipment[from_slot] = None;
                c.inventory[to_slot] = Some(temp);
                if let Some(acc) = guard.accounts.get_mut(&account) {
                    if let Some(ch) = acc.characters.iter_mut().find(|ch| ch.index == index) {
                        ch.inventory = c.inventory;
                        ch.equipment = c.equipment;
                    }
                }
                push_log(logs, format!("[ItemMoved] {} RemoveItem {} -> {}", log_name, unique_id, to_slot));
                out.push(ServerMessage::RemoveItem { grid, unique_id, to, success: true });
            }
        }
        if let Some(c) = character_clone(&guard, session_id) {
            out.push(ServerMessage::CharacterStats(items::stats_message(&guard, &c)));
        }
        guard.save_session(session_id);
        if let Some((object_id, looks)) = looks {
            items::broadcast_looks(&guard, session_id, object_id, looks);
        }
    }
    for message in out {
        send(state, session_id, message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustcrystal_common::data::ItemInfo;
    use crate::state::{Account, Character, Session, SessionOutbox, Stage};
    use std::collections::HashSet;
    use std::path::{Path, PathBuf};
    use std::sync::{mpsc, Arc, Mutex};

    fn test_state() -> RuntimeState {
        RuntimeState::new(
            std::path::Path::new("target"),
            PathBuf::from("target/rustcrystal-inventory-unit-accounts.txt"),
            false,
        )
    }

    fn info(id: i32, kind: u8, effect: u16, name: &str) -> ItemInfo {
        ItemInfo {
            id,
            kind,
            effect,
            name: name.to_string(),
            ..Default::default()
        }
    }

    fn item(unique_id: u64, item_index: i32) -> CharacterItem {
        CharacterItem { unique_id, item_index, count: 1, current_dura: 10, max_dura: 10, ..Default::default() }
    }

    /// 构造一个进入游戏阶段的单角色状态与消息接收端，用于验证合并包的完整链路。
    fn merge_test_state(account_file: &str) -> (SharedState, mpsc::Receiver<Vec<u8>>, u64) {
        let accounts = PathBuf::from("target").join(account_file);
        let _ = std::fs::remove_file(&accounts);
        let mut guard = RuntimeState::new(Path::new("target"), accounts, false);
        let entities = Arc::make_mut(&mut guard.entities);
        entities.items.insert(4, ItemInfo {
            id: 4, kind: ITEM_TYPE_AMULET, name: "护身符".into(), stack_size: 5, ..Default::default()
        });
        entities.items.insert(5, ItemInfo {
            id: 5, kind: 1, name: "木剑".into(), stack_size: 1, ..Default::default()
        });
        let character = Character {
            index: 1,
            name: "合并测试".into(),
            inventory: vec![None; BAG_SLOTS as usize],
            equipment: vec![None; 14],
            ..Default::default()
        };
        guard.accounts.insert("merger".into(), Account {
            password_hash: 0,
            characters: vec![character],
            ..Default::default()
        });
        let (tx, rx) = mpsc::sync_channel(256);
        let session_id = 1;
        guard.sessions.insert(session_id, Session {
            id: session_id, ip: "127.0.0.1".into(), nonce: String::new(), stage: Stage::Game,
            account: Some("merger".into()), char_index: Some(1), object_id: 7,
            npc_object_id: None, npc_page: String::new(), npc_input_str: None, allow_group: true, group_invite: None,
            marriage_invite: None, divorce_invite: None, mentor_invite: None,
            world_map_setup_sent: false, next_teleport_at: None, next_attack_at: None,
            visible: HashSet::new(), world_ready: true, allow_trade: true, trade_invite: None,
            trade_partner: None, trade_items: vec![None; 10], trade_gold: 0, trade_locked: false,
            next_trade_at: None, unlock_curse: false, is_gm: false, gm_login: false, tx: SessionOutbox::for_test(tx),
pot_health_amount: 0, pot_mana_amount: 0, pot_time_ms: 0,
        });
        (Arc::new(Mutex::new(guard)), rx, session_id)
    }

    fn decoded_messages(rx: &mpsc::Receiver<Vec<u8>>) -> Vec<ServerMessage> {
        use rustcrystal_common::protocol::{decode_server, take_frames};
        let mut bytes = Vec::new();
        while let Ok(payload) = rx.try_recv() {
            bytes.extend_from_slice(&payload);
        }
        if bytes.is_empty() {
            return Vec::new();
        }
        take_frames(&mut bytes).unwrap().into_iter()
            .filter_map(|(id, body)| decode_server(id, &body).unwrap())
            .collect()
    }

    #[test]
    fn belt_slot_rules_follow_csharp_player_object() {
        let mut guard = test_state();
        let entities = std::sync::Arc::make_mut(&mut guard.entities);
        entities.items.insert(1, info(1, ITEM_TYPE_POTION, 0, "金创药"));
        entities.items.insert(2, info(2, ITEM_TYPE_SCROLL, 0, "卷轴"));
        entities.items.insert(3, info(3, ITEM_TYPE_SCRIPT, 1, "瞬移卷轴"));
        entities.items.insert(4, info(4, ITEM_TYPE_AMULET, 0, "护身符"));
        entities.items.insert(5, info(5, 1, 0, "木剑"));

        for slot in 0..4 {
            assert!(can_put_in_belt_slot(&guard, grid_type::INVENTORY, &item(1, 1), slot));
            assert!(can_put_in_belt_slot(&guard, grid_type::INVENTORY, &item(2, 2), slot));
            assert!(can_put_in_belt_slot(&guard, grid_type::INVENTORY, &item(3, 3), slot));
            assert!(!can_put_in_belt_slot(&guard, grid_type::INVENTORY, &item(4, 4), slot));
            assert!(!can_put_in_belt_slot(&guard, grid_type::INVENTORY, &item(5, 5), slot));
        }
        for slot in 4..6 {
            assert!(can_put_in_belt_slot(&guard, grid_type::INVENTORY, &item(4, 4), slot));
            assert!(!can_put_in_belt_slot(&guard, grid_type::INVENTORY, &item(1, 1), slot));
            assert!(!can_put_in_belt_slot(&guard, grid_type::INVENTORY, &item(5, 5), slot));
        }
        assert!(can_put_in_belt_slot(&guard, grid_type::INVENTORY, &item(5, 5), 6));
        assert!(can_put_in_belt_slot(&guard, grid_type::TRADE, &item(5, 5), 0));
    }

    #[test]
    fn sort_comparison_follows_csharp_type_index_name_and_empty_last() {
        let mut guard = test_state();
        let entities = std::sync::Arc::make_mut(&mut guard.entities);
        entities.items.insert(10, info(10, 2, 0, "布衣"));
        entities.items.insert(11, info(11, 1, 0, "木剑"));
        entities.items.insert(12, info(12, 1, 0, "铁剑"));
        entities.items.insert(13, info(13, 1, 0, "铁剑"));

        let a = Some(item(1, 10));
        let b = Some(item(2, 11));
        let c = Some(item(3, 12));
        let d = Some(item(4, 13));
        assert_eq!(compare_bag_items(&guard, &b, &a), std::cmp::Ordering::Less);
        assert_eq!(compare_bag_items(&guard, &c, &b), std::cmp::Ordering::Greater);
        assert_eq!(compare_bag_items(&guard, &d, &c), std::cmp::Ordering::Greater);
        assert_eq!(compare_bag_items(&guard, &Some(item(5, 12)), &c), std::cmp::Ordering::Equal);
        assert_eq!(compare_bag_items(&guard, &None, &a), std::cmp::Ordering::Greater);
        assert_eq!(compare_bag_items(&guard, &a, &None), std::cmp::Ordering::Less);
        assert_eq!(compare_bag_items(&guard, &None, &None), std::cmp::Ordering::Equal);
    }

    #[test]
    fn equip_block_reason_follows_csharp_slot_and_weight_rules() {
        let mut guard = test_state();
        let entities = std::sync::Arc::make_mut(&mut guard.entities);
        // 武器（kind=1，腕力 10）、护身符（kind=8）、头盔（kind=4）。
        entities.items.insert(1, ItemInfo {
            id: 1, kind: 1, name: "木剑".into(), weight: 200, ..Default::default()
        });
        entities.items.insert(2, ItemInfo {
            id: 2, kind: 8, name: "护身符".into(), weight: 1, ..Default::default()
        });
        entities.items.insert(3, ItemInfo {
            id: 3, kind: 4, name: "头盔".into(), weight: 1,
            required_gender: 1, // 男
            ..Default::default()
        });
        let mut c = crate::state::Character {
            index: 1, gender: 1, class_id: 1, level: 10,
            equipment: vec![None; 14],
            inventory: vec![None; BAG_SLOTS as usize],
            ..Default::default()
        };
        // C# HumanObject.CanEquipItem: 槽位类型先判；右手镯槽 6 允许护身符，左手镯槽 5 不允许。
        assert!(guard.equip_block_reason(&c, &guard.entities.items[&1], 2, 200).is_some());
        assert!(guard.equip_block_reason(&c, &guard.entities.items[&2], 5, 1).is_some());
        assert!(guard.equip_block_reason(&c, &guard.entities.items[&2], 6, 1).is_none());
        assert!(guard.equip_block_reason(&c, &guard.entities.items[&2], 9, 1).is_none());
        // 性别限制（C# MirGender.Male=0 / Female=1；required_gender=1 仅男）。
        c.gender = 1;
        assert!(guard.equip_block_reason(&c, &guard.entities.items[&3], 2, 1).is_some());
        c.gender = 0;
        assert!(guard.equip_block_reason(&c, &guard.entities.items[&3], 2, 1).is_none());
        // 腕力校验：武器 weight 200 超出默认腕力；原装备重 195 时差值 5 可通过。
        assert!(guard.equip_block_reason(&c, &guard.entities.items[&1], 0, 200).is_some());
        c.equipment[0] = Some(CharacterItem {
            unique_id: 99, item_index: 1, count: 1, current_dura: 10, max_dura: 10,
            ..Default::default()
        });
        let mut old = guard.entities.items[&1].clone();
        old.weight = 195;
        let entities = std::sync::Arc::make_mut(&mut guard.entities);
        entities.items.insert(99, old);
        c.equipment[0].as_mut().unwrap().item_index = 99;
        assert!(guard.equip_block_reason(&c, &guard.entities.items[&1], 0, 5).is_none());
    }

    #[test]
    fn merging_item_with_itself_is_rejected_without_panic_or_state_change() {
        let (state, rx, sid) = merge_test_state("rustcrystal-inventory-merge-self.txt");
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        {
            let mut guard = state.lock().unwrap();
            guard.accounts.get_mut("merger").unwrap().characters[0].inventory[6] = Some(
                CharacterItem { unique_id: 11, item_index: 4, count: 2, ..Default::default() }
            );
        }
        merge_item(&state, &logs, sid, grid_type::INVENTORY, grid_type::INVENTORY, 11, 11);

        let guard = state.lock().unwrap();
        let source = guard.accounts.get("merger").unwrap().characters[0].inventory[6]
            .as_ref().expect("同格合并失败后原物品应保持不变");
        assert_eq!((source.unique_id, source.count), (11, 2));
        let replies = decoded_messages(&rx);
        assert!(replies.iter().any(|m| matches!(m,
            ServerMessage::MergeItem { grid_from, grid_to, id_from, id_to, success: false }
                if *grid_from == grid_type::INVENTORY && *grid_to == grid_type::INVENTORY
                    && *id_from == 11 && *id_to == 11
        )));
    }

    #[test]
    fn merging_inventory_amulet_into_equipment_slot_works_and_persists() {
        let (state, rx, sid) = merge_test_state("rustcrystal-inventory-merge-equipment.txt");
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        {
            let mut guard = state.lock().unwrap();
            let c = &mut guard.accounts.get_mut("merger").unwrap().characters[0];
            c.inventory[6] = Some(
                CharacterItem { unique_id: 12, item_index: 4, count: 3, ..Default::default() }
            );
            c.equipment[9] = Some(
                CharacterItem { unique_id: 13, item_index: 4, count: 1, ..Default::default() }
            );
        }
        merge_item(&state, &logs, sid, grid_type::INVENTORY, grid_type::EQUIPMENT, 12, 13);

        {
            let guard = state.lock().unwrap();
            let c = &guard.accounts.get("merger").unwrap().characters[0];
            assert!(c.inventory[6].is_none(), "来源护身符应全部并入装备槽");
            let equipped = c.equipment[9].as_ref().expect("装备栏护身符应保留");
            assert_eq!((equipped.unique_id, equipped.count), (13, 4));
        }
        let replies = decoded_messages(&rx);
        assert!(replies.iter().any(|m| matches!(m,
            ServerMessage::MergeItem { grid_from, grid_to, id_from, id_to, success: true }
                if *grid_from == grid_type::INVENTORY && *grid_to == grid_type::EQUIPMENT
                    && *id_from == 12 && *id_to == 13
        )));
    }

    #[test]
    fn merging_two_stacks_in_same_inventory_clears_source_and_updates_target() {
        let (state, rx, sid) = merge_test_state("rustcrystal-inventory-merge-same-grid.txt");
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        {
            let mut guard = state.lock().unwrap();
            let c = &mut guard.accounts.get_mut("merger").unwrap().characters[0];
            c.inventory[6] = Some(
                CharacterItem { unique_id: 14, item_index: 4, count: 2, ..Default::default() }
            );
            c.inventory[7] = Some(
                CharacterItem { unique_id: 15, item_index: 4, count: 3, ..Default::default() }
            );
        }
        merge_item(&state, &logs, sid, grid_type::INVENTORY, grid_type::INVENTORY, 15, 14);

        {
            let guard = state.lock().unwrap();
            let c = &guard.accounts.get("merger").unwrap().characters[0];
            assert_eq!(c.inventory[6].as_ref().map(|it| (it.unique_id, it.count)), Some((14, 5)));
            assert!(c.inventory[7].is_none(), "同网格合并后源格必须清空");
        }
        let replies = decoded_messages(&rx);
        assert!(replies.iter().any(|m| matches!(m,
            ServerMessage::MergeItem { grid_from, grid_to, id_from, id_to, success: true }
                if *grid_from == grid_type::INVENTORY && *grid_to == grid_type::INVENTORY
                    && *id_from == 15 && *id_to == 14
        )));
    }
}
