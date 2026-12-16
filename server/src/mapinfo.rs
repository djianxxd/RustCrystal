//! 大地图 / 地图搜索：按 C# `PlayerObject.CheckMapInfo` / `SearchMap` 生成
//! `S.NewMapInfo`、`S.WorldMapSetupInfo` 与 `S.SearchMapResult`。

use crate::net::{send, SharedLog, SharedState};
use crate::state::RuntimeState;
use rustcrystal_common::data::MapInfoEntry;
use rustcrystal_common::protocol::{
    MapNpcView, MapRecordView, ServerMessage, WorldMapSetupView,
};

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
        let (x, y, object_id) = placed.unwrap_or((info.x, info.y, 0));
        npcs.push(MapNpcView {
            index: info.id,
            file_name: info.script.clone(),
            name: info.name.clone(),
            map_index: map.index,
            x,
            y,
            image: info.image,
            rate: 100,
            show_on_big_map: true,
            big_map_icon: 0,
            object_id,
            icon: 0,
            can_teleport_to: false,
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
pub fn maybe_send_world_setup(guard: &mut RuntimeState, session_id: u64) {
    let Some(session) = guard.sessions.get_mut(&session_id) else { return };
    if session.world_map_setup_sent {
        return;
    }
    session.world_map_setup_sent = true;
    let setup = WorldMapSetupView { enabled: false, icons: Vec::new() };
    crate::net::send_now(
        guard,
        session_id,
        ServerMessage::WorldMapSetupInfo { setup, teleport_to_npc_cost: TELEPORT_TO_NPC_COST },
    );
}

/// 处理 `C.RequestMapInfo`。
pub fn request(
    state: &SharedState,
    session_id: u64,
    map_index: i32,
    maps: &[MapInfoEntry],
) {
    let message = {
        let mut guard = state.lock().unwrap();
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
            let mut guard = state.lock().unwrap();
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
        let guard = state.lock().unwrap();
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
        let mut guard = state.lock().unwrap();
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
