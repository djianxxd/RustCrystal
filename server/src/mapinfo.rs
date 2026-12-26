//! 大地图 / 地图搜索：按 C# `PlayerObject.CheckMapInfo` / `SearchMap` 生成
//! `S.NewMapInfo`、`S.WorldMapSetupInfo` 与 `S.SearchMapResult`。

use crate::lock_ext::LockExt;
use crate::net::{send, send_now, SharedLog, SharedState};
use crate::state::RuntimeState;
use rustcrystal_common::data::MapInfoEntry;
use std::time::{Duration, Instant};
use rustcrystal_common::protocol::{
    MapNpcView, MapRecordView, ServerMessage, WorldMapIconView, WorldMapSetupView,
};
use std::sync::Arc;

/// 传送到 NPC 的金币费用（原版 `Settings.TeleportToNPCCost`，当前 NPC 均不可传送）。
pub const TELEPORT_TO_NPC_COST: i32 = 1000;

/// 构造指定地图的大地图记录；NPC 位置优先取世界内实际摆放坐标。
pub fn map_info_message(
    guard: &mut RuntimeState,
    map_index: i32,
    maps: &[MapInfoEntry],
) -> Option<ServerMessage> {
    let map = maps.iter().find(|m| m.index == map_index)?.clone();
    let grid = guard.grid_for_map(&map.file);
    let (width, height) = grid
        .map(|g| (g.width as i32, g.height as i32))
        .unwrap_or((0, 0));

    let npc_ids = guard.entities.npcs_by_map.get(&map.file).cloned().unwrap_or_default();
    let current_world = guard.current_map == map.file;
    let mut npcs = Vec::new();
    for id in npc_ids {
        let Some(info) = guard.entities.npcs.get(&id).cloned() else { continue };
        let placed = if current_world {
            guard.world.npcs.values().find(|n| n.info_id == info.id)
                .map(|n| (n.x, n.y, n.object_id))
        } else {
            guard.worlds.get(&map.file)
                .and_then(|w| w.npcs.values().find(|n| n.info_id == info.id))
                .map(|n| (n.x, n.y, n.object_id))
        };
        // 大地图点位始终用 NPCs 表的原始坐标（C# `ClientNPCInfo.Location`），
        // 不用世界内实际摆放位置，避免远处未建图/随机偏移导致标点漂移。
        let object_id = placed.map(|(_, _, object_id)| object_id).unwrap_or(0);
        let (x, y) = (info.x, info.y);
        npcs.push(MapNpcView {
            index: info.id,
            file_name: info.script.clone(),
            name: info.name.clone(),
            map_index: map.index,
            x,
            y,
            image: info.image,
            rate: 100,
            show_on_big_map: info.show_on_big_map,
            big_map_icon: info.big_map_icon,
            object_id,
            icon: 0,
            can_teleport_to: info.can_teleport_to,
        });
    }

    Some(ServerMessage::NewMapInfo {
        map_index,
        info: MapRecordView {
            title: map.title,
            width,
            height,
            big_map: map.big_map as i32,
            movements: Vec::new(),
            npcs,
        },
    })
}

/// 下发 `S.WorldMapSetupInfo`（每个会话只发一次）。
///
/// 原版从 `Configs/WorldMap.ini` 的 `[Layout] ButtonN*` 读图标；本数据目录未配置
/// Layout，因此按 `MapInfo.txt` 中带 `BIGMAP` 的地图生成等价图标，让世界地图可导航。
pub fn maybe_send_world_setup(guard: &mut RuntimeState, session_id: u64, maps: &[MapInfoEntry]) {
    let Some(session) = guard.sessions.get_mut(&session_id) else { return };
    if session.world_map_setup_sent {
        return;
    }
    session.world_map_setup_sent = true;
    let icons: Vec<WorldMapIconView> = maps.iter()
        .filter(|m| m.big_map > 0)
        .enumerate()
        .map(|(i, m)| WorldMapIconView {
            image_index: i as i32,
            title: m.title.clone(),
            map_index: m.index,
        })
        .collect();
    let setup = WorldMapSetupView { enabled: !icons.is_empty(), icons };
    send_now(
        guard,
        session_id,
        ServerMessage::WorldMapSetupInfo { setup, teleport_to_npc_cost: TELEPORT_TO_NPC_COST },
    );
}

/// 处理 `C.TeleportToNPC`：校验 NPC 的可传送标记与金币，扣费后传送到 NPC 前方
/// （对应 C# `PlayerObject.TeleportToNPC`）。
pub fn teleport_to_npc(
    state: &SharedState,
    logs: &SharedLog,
    maps: Arc<Vec<MapInfoEntry>>,
    session_id: u64,
    object_id: u32,
) {
    let plan = {
        let mut guard = state.lock_recover();
        let Some(account_name) = guard.sessions.get(&session_id)
            .and_then(|s| s.account.clone()) else { return };
        let Some(map) = guard.character_map(session_id) else { return };
        let npc = if guard.current_map == map {
            guard.world.npcs.get(&object_id).cloned()
        } else {
            guard.worlds.get(&map).and_then(|w| w.npcs.get(&object_id).cloned())
        };
        let Some(npc) = npc else {
            crate::net::send_now(&mut guard, session_id, ServerMessage::Chat {
                message: "找不到该 NPC".into(), chat_type: 1,
            });
            return;
        };
        let can_teleport = guard.entities.npcs.get(&npc.info_id)
            .map(|i| i.can_teleport_to).unwrap_or(false);
        if !can_teleport {
            crate::net::send_now(&mut guard, session_id, ServerMessage::Chat {
                message: "该 NPC 不支持传送".into(), chat_type: 1,
            });
            return;
        }
        let index = guard.sessions.get(&session_id).and_then(|s| s.char_index);
        let gold = guard.accounts.get(&account_name)
            .and_then(|a| a.characters.iter().find(|c| Some(c.index) == index))
            .map(|c| c.gold).unwrap_or(0);
        if gold < TELEPORT_TO_NPC_COST as u32 {
            crate::net::send_now(&mut guard, session_id, ServerMessage::Chat {
                message: "金币不足，无法传送到该 NPC".into(), chat_type: 1,
            });
            return;
        }
        const DIRS: [(i32, i32); 8] = [
            (0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1),
        ];
        let (dx, dy) = DIRS.get(npc.direction as usize).copied().unwrap_or((0, 1));
        (account_name, index, map, npc.x + dx, npc.y + dy)
    };
    let (account_name, index, map, x, y) = plan;
    {
        let mut guard = state.lock_recover();
        if let Some(character) = guard.accounts.get_mut(&account_name)
            .and_then(|a| a.characters.iter_mut().find(|c| Some(c.index) == index))
        {
            character.gold = character.gold.saturating_sub(TELEPORT_TO_NPC_COST as u32);
        }
        guard.save_account(&account_name);
        if let Some(character) = guard.accounts.get(&account_name)
            .and_then(|a| a.characters.iter().find(|c| Some(c.index) == index))
        {
            let stats = crate::items::stats_message(&guard, character);
            send_now(&mut guard, session_id, ServerMessage::CharacterStats(stats));
        }
    }
    crate::net::push_log(logs, format!("[大地图] #{session_id} 花费 {TELEPORT_TO_NPC_COST} 传送到 NPC #{object_id}"));
    crate::net::teleport_player(state, logs, maps, session_id, &map, x, y);
}

/// 传送戒指冷却（原版 `PlayerObject._nextTeleportTime`，1 秒）。
pub const TELEPORT_COOLDOWN: Duration = Duration::from_millis(1000);

/// 是否佩戴传送戒指（原版 `SpecialItemMode.Teleport`；本实现按装备名判定）。
fn has_teleport_ring(guard: &RuntimeState, session_id: u64) -> bool {
    let Some(account) = guard.sessions.get(&session_id).and_then(|s| s.account.clone()) else {
        return false;
    };
    let Some(character) = guard.accounts.get(&account)
        .and_then(|a| a.characters.iter().find(|c| Some(c.index) == guard.sessions.get(&session_id).and_then(|s| s.char_index))) else {
        return false;
    };
    character.equipment.iter().flatten().any(|item| {
        guard.entities.items.get(&item.item_index)
            .map(|info| info.name.contains("传送") || info.name.contains("瞬间移动"))
            .unwrap_or(false)
    })
}

/// 处理 `C.TeleportTo`：大地图右键坐标传送（对应 C# `PlayerObject.TeleportTo`）。
/// 校验传送戒指、冷却、当前地图范围内可走格，成功后换坐标（同图不换地图）。
pub fn teleport_to(
    state: &SharedState,
    logs: &SharedLog,
    maps: Arc<Vec<MapInfoEntry>>,
    session_id: u64,
    x: i32,
    y: i32,
) {
    let fail = |guard: &mut RuntimeState, text: &str| {
        send_now(guard, session_id, ServerMessage::Chat {
            message: text.into(), chat_type: 1,
        });
    };
    let plan = {
        let mut guard = state.lock_recover();
        let Some(map) = guard.character_map(session_id) else { return };
        guard.activate_world(&map);
        if !has_teleport_ring(&guard, session_id) {
            fail(&mut guard, "需要佩戴传送戒指才能传送。");
            return;
        }
        if guard.sessions.get(&session_id)
            .and_then(|s| s.next_teleport_at)
            .map(|t| Instant::now() < t).unwrap_or(false)
        {
            fail(&mut guard, "传送冷却中，请稍候。");
            return;
        }
        let Some(grid) = guard.grid.clone() else { return };
        if !grid.in_bounds(x, y) {
            return;
        }
        if !grid.is_walkable(x, y) {
            fail(&mut guard, "该位置无法传送。");
            return;
        }
        if let Some(session) = guard.sessions.get_mut(&session_id) {
            session.next_teleport_at = Some(Instant::now() + TELEPORT_COOLDOWN);
        }
        (map, x, y)
    };
    let (map, x, y) = plan;
    crate::net::push_log(logs, format!("[传送] #{session_id} 使用传送戒指传送到 ({x}, {y})"));
    crate::net::teleport_player(state, logs, maps, session_id, &map, x, y);
}

/// 处理 `C.RequestMapInfo`。
pub fn request(
    state: &SharedState,
    session_id: u64,
    map_index: i32,
    maps: &[MapInfoEntry],
) {
    let message = {
        let mut guard = state.lock_recover();
        if !guard.sessions.contains_key(&session_id) {
            return;
        }
        map_info_message(&mut guard, map_index, maps)
    };
    if let Some(message) = message {
        send(state, session_id, message);
    }
}

/// 处理 `C.SearchMap`：先按地图名匹配，再按当前地图 NPC 名匹配（同 C# 顺序）。
pub fn search(
    state: &SharedState,
    logs: &SharedLog,
    session_id: u64,
    text: &str,
    maps: &[MapInfoEntry],
) {
    let query = text.trim();
    if query.chars().count() < 2 {
        return;
    }
    crate::net::push_log(logs, format!("[地图搜索] #{session_id} 搜索「{query}」"));

    let found_map = maps.iter().find(|m| m.title.contains(query)).cloned();
    if let Some(map) = found_map {
        let info = {
            let mut guard = state.lock_recover();
            if !guard.sessions.contains_key(&session_id) {
                return;
            }
            map_info_message(&mut guard, map.index, maps)
        };
        if let Some(info) = info {
            send(state, session_id, info);
        }
        send(state, session_id, ServerMessage::SearchMapResult {
            map_index: map.index,
            npc_index: 0,
        });
        return;
    }

    let found_npc = {
        let guard = state.lock_recover();
        guard.world.npcs.values()
            .find(|n| n.name.contains(query))
            .map(|n| (n.object_id, guard.character_map(session_id)))
    };
    let Some((object_id, Some(map_file))) = found_npc else {
        send(state, session_id, ServerMessage::SearchMapResult { map_index: -1, npc_index: 0 });
        return;
    };
    let Some(map) = maps.iter().find(|m| m.file == map_file).cloned() else {
        send(state, session_id, ServerMessage::SearchMapResult { map_index: -1, npc_index: 0 });
        return;
    };
    let info = {
        let mut guard = state.lock_recover();
        if !guard.sessions.contains_key(&session_id) {
            return;
        }
        map_info_message(&mut guard, map.index, maps)
    };
    if let Some(info) = info {
        send(state, session_id, info);
    }
    send(state, session_id, ServerMessage::SearchMapResult {
        map_index: map.index,
        npc_index: object_id,
    });
}
