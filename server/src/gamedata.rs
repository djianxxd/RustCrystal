//! 服务端读取数据的对外下发：客户端 `C.RequestGameData` 到达后，把服务端从
//! `GameData.db` / `MapInfo.txt` 读取的怪物定义、物品定义和指定地图刷怪点
//! 批量推送给客户端，客户端据此建立本地数据表（对应原版逐条
//! `S.NewMonsterInfo` / `S.NewItemInfo` 的纵切合并版本）。
//!
//! 采用「按种类分批」而不是逐条发包：全部物品约 1700 条、刷怪点数千条，
//! 逐条发会在进图瞬间产生数千帧，既慢又会干扰进图包的顺序。每批控制在
//! 单帧 60KB 以内（`protocol::framed` 上限 64KB）。

use crate::lock_ext::LockExt;
use crate::net::{push_log, send, SharedLog, SharedState};
use rustcrystal_common::data::MapInfoEntry;
use rustcrystal_common::protocol::{
    game_data_kind, GameData, ItemDataView, MonsterDataView, NpcDataView, ServerMessage,
    SpawnPointView,
};
use std::sync::Arc;

/// 每批上限：怪物/刷怪点每条约 30~60 字节，物品约 120 字节，取 128 条足以
/// 把单帧压在 60KB 以下（128 × 120 ≈ 15KB）。
const BATCH: usize = 128;

/// 从 `MapInfoEntry` 列表取指定地图的刷怪点，附上地图文件名供客户端识别。
fn spawns_for_map(maps: &[MapInfoEntry], map_file: &str) -> Vec<SpawnPointView> {
    let Some(map) = maps.iter().find(|m| m.file == map_file) else {
        return Vec::new();
    };
    map.spawns.iter().map(|s| SpawnPointView {
        map_file: map.file.clone(), x: s.x, y: s.y, monster_id: s.monster_id,
        count: s.count, spread: s.spread, interval: s.interval,
        random_delay: s.random_delay, direction: s.direction, index: s.index,
        respawn_ticks: s.respawn_ticks, route: s.route.clone(),
    }).collect()
}

/// 处理 `C.RequestGameData`。`map_file` 为空表示只发怪物/物品定义；
/// 指定地图名时附带该地图的 RESPAWN 刷怪点（避免一次下发全部 6000+ 点）。
pub fn handle_request(
    map_file: &str,
    session_id: u64,
    state: &SharedState,
    logs: &SharedLog,
    maps: &Arc<Vec<MapInfoEntry>>,
) {
    // 快照数据：持锁把定义拷贝出来后分批发送，避免长时间占用主状态锁。
    let (monsters, items, npcs) = {
        let guard = state.lock_recover();
        let monsters: Vec<MonsterDataView> = guard.entities.monsters.values()
            .map(|m| MonsterDataView {
                id: m.id, name: m.name.clone(), image: m.image, ai: m.ai, effect: m.effect,
                level: m.level, view: m.view, exp: m.exp, max_hp: m.max_hp,
                attack_speed: m.attack_speed, move_speed: m.move_speed,
                min_ac: m.min_ac, max_ac: m.max_ac, min_mac: m.min_mac, max_mac: m.max_mac,
                min_dc: m.min_dc, max_dc: m.max_dc,
            })
            .collect();
        let items: Vec<ItemDataView> = guard.entities.items.values()
            .map(|i| ItemDataView {
                id: i.id, name: i.name.clone(), kind: i.kind, grade: i.grade,
                image: i.image, shape: i.shape, effect: i.effect,
                stack_size: i.stack_size, durability: i.durability, price: i.price,
                required_type: i.required_type, required_gender: i.required_gender,
                required_class: i.required_class, required_level: i.required_level,
                min_ac: i.min_ac, max_ac: i.max_ac, min_mac: i.min_mac, max_mac: i.max_mac,
                min_dc: i.min_dc, max_dc: i.max_dc, min_mc: i.min_mc, max_mc: i.max_mc,
                min_sc: i.min_sc, max_sc: i.max_sc,
            })
            .collect();
        let npcs: Vec<NpcDataView> = guard.entities.npcs.values()
            .map(|n| NpcDataView {
                id: n.id, name: n.name.clone(), image: n.image,
                map_index: n.map_index, map_file: n.map_file.clone(), x: n.x, y: n.y,
            })
            .collect();
        (monsters, items, npcs)
    };
    let spawns = spawns_for_map(maps, map_file);

    let (monster_count, item_count, npc_count) = (monsters.len(), items.len(), npcs.len());
    let spawn_count = spawns.len();

    send_monster_batches(monsters, session_id, state);
    send_item_batches(items, session_id, state);
    send_spawn_batches(spawns, session_id, state);
    send(state, session_id, ServerMessage::NpcInfoList { npcs });

    push_log(logs, format!(
        "[数据库] #{session_id} 下发服务端读取的数据：怪物 {monster_count} / 物品 {item_count} / NPC {npc_count} / 地图 {map_file} 刷怪点 {spawn_count}"
    ));
}

fn send_monster_batches(data: Vec<MonsterDataView>, session_id: u64, state: &SharedState) {
    let chunks = data.len().div_ceil(BATCH).max(1) as u16;
    if data.is_empty() {
        send(state, session_id, ServerMessage::GameData(GameData {
            kind: game_data_kind::MONSTERS, chunk: 0, chunks: 1,
            monsters: vec![], items: vec![], spawns: vec![],
        }));
        return;
    }
    for (index, part) in data.chunks(BATCH).enumerate() {
        send(state, session_id, ServerMessage::GameData(GameData {
            kind: game_data_kind::MONSTERS, chunk: index as u16, chunks,
            monsters: part.to_vec(), items: vec![], spawns: vec![],
        }));
    }
}

fn send_item_batches(data: Vec<ItemDataView>, session_id: u64, state: &SharedState) {
    let chunks = data.len().div_ceil(BATCH).max(1) as u16;
    if data.is_empty() {
        send(state, session_id, ServerMessage::GameData(GameData {
            kind: game_data_kind::ITEMS, chunk: 0, chunks: 1,
            monsters: vec![], items: vec![], spawns: vec![],
        }));
        return;
    }
    for (index, part) in data.chunks(BATCH).enumerate() {
        send(state, session_id, ServerMessage::GameData(GameData {
            kind: game_data_kind::ITEMS, chunk: index as u16, chunks,
            monsters: vec![], items: part.to_vec(), spawns: vec![],
        }));
    }
}

fn send_spawn_batches(data: Vec<SpawnPointView>, session_id: u64, state: &SharedState) {
    let chunks = data.len().div_ceil(BATCH).max(1) as u16;
    if data.is_empty() {
        send(state, session_id, ServerMessage::GameData(GameData {
            kind: game_data_kind::SPAWNS, chunk: 0, chunks: 1,
            monsters: vec![], items: vec![], spawns: vec![],
        }));
        return;
    }
    for (index, part) in data.chunks(BATCH).enumerate() {
        send(state, session_id, ServerMessage::GameData(GameData {
            kind: game_data_kind::SPAWNS, chunk: index as u16, chunks,
            monsters: vec![], items: vec![], spawns: part.to_vec(),
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{RuntimeState, Session, SessionOutbox, Stage};
    use rustcrystal_common::data::load_all;
    use rustcrystal_common::protocol::decode_server;
    use std::path::{Path, PathBuf};
    use std::sync::mpsc::sync_channel;
    use std::sync::Mutex;

    fn setup() -> (Arc<Mutex<RuntimeState>>, Arc<Mutex<Vec<String>>>, Arc<Vec<MapInfoEntry>>, std::sync::mpsc::Receiver<Vec<u8>>, u64) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..").join("Crystal").join("Build").join("Server").join("Release");
        let maps = Arc::new(load_all(&root).unwrap().maps);
        let state = Arc::new(Mutex::new(RuntimeState::new(
            &root, PathBuf::from("gamedata_test_accounts.txt"), true,
        )));
        let logs: SharedLog = Arc::new(Mutex::new(Vec::new()));
        let (tx, rx) = sync_channel::<Vec<u8>>(256);
        let session_id = {
            let mut guard = state.lock().unwrap();
            let id = guard.next_session_id;
            guard.next_session_id += 1;
            guard.sessions.insert(id, Session {
                id, ip: "127.0.0.1".into(), nonce: String::new(), stage: Stage::Game,
                account: None, char_index: None, object_id: 1,
                npc_object_id: None, npc_page: String::new(), npc_input_str: None, allow_group: true,
                group_invite: None, marriage_invite: None, divorce_invite: None,
                mentor_invite: None, world_map_setup_sent: false,
                next_teleport_at: None, next_attack_at: None,
                visible: std::collections::HashSet::new(), world_ready: true,
                allow_trade: true, trade_invite: None, trade_partner: None,
                trade_items: vec![None; crate::state::TRADE_SLOTS], trade_gold: 0,
                trade_locked: false, next_trade_at: None, unlock_curse: false, is_gm: false, gm_login: false,
pot_health_amount: 0, pot_mana_amount: 0, pot_time_ms: 0,
                tx: SessionOutbox::for_test(tx),
            });
            id
        };
        // 清理测试账号文件，避免污染源码目录。
        let _ = std::fs::remove_file(root.join("gamedata_test_accounts.txt"));
        (state, logs, maps, rx, session_id)
    }

    #[test]
    fn request_game_data_sends_database_monsters_items_and_map_spawns() {
        let (state, logs, maps, rx, session_id) = setup();
        // 数据库真实数量作为期望基准。
        let expect_monsters = state.lock().unwrap().entities.monsters.len();
        let expect_items = state.lock().unwrap().entities.items.len();
        let expect_npcs = state.lock().unwrap().entities.npcs.len();
        assert!(expect_monsters > 100 && expect_items > 100, "GameData.db 应读到大量怪物/物品");

        handle_request("0", session_id, &state, &logs, &maps);

        // 收齐所有帧并解析。
        let mut monster_total = 0usize;
        let mut item_total = 0usize;
        let mut spawn_total = 0usize;
        let mut npc_total = 0usize;
        let mut saw_name = false;
        while let Ok(bytes) = rx.try_recv() {
            let frames = rustcrystal_common::protocol::take_frames(&mut bytes.clone()).unwrap();
            for (id, body) in frames {
                match decode_server(id, &body).unwrap().unwrap() {
                    ServerMessage::GameData(data) => {
                        match data.kind {
                            game_data_kind::MONSTERS => {
                                assert!(data.monsters.len() <= BATCH);
                                monster_total += data.monsters.len();
                                if data.monsters.iter().any(|m| !m.name.is_empty()) { saw_name = true; }
                            }
                            game_data_kind::ITEMS => {
                                assert!(data.items.len() <= BATCH);
                                item_total += data.items.len();
                            }
                            game_data_kind::SPAWNS => {
                                assert!(data.spawns.iter().all(|s| s.map_file == "0"));
                                spawn_total += data.spawns.len();
                            }
                            _ => {}
                        }
                    }
                    ServerMessage::NpcInfoList { npcs } => npc_total += npcs.len(),
                    other => panic!("期望 GameData/NpcInfoList 包，收到 {other:?}"),
                }
            }
        }
        assert_eq!(monster_total, expect_monsters, "怪物定义应完整下发");
        assert_eq!(item_total, expect_items, "物品定义应完整下发");
        assert_eq!(npc_total, expect_npcs, "NPC 定义表应完整下发");
        assert!(saw_name, "怪物定义应带数据库里的名字");
        assert!(spawn_total > 0, "比奇省应有 RESPAWN 刷怪点下发");

        let log = logs.lock().unwrap();
        assert!(log.iter().any(|l| l.contains("[数据库]") && l.contains("刷怪点")),
            "应记录下发日志");
    }

    use std::sync::Arc;
}
