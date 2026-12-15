# 架构说明

RustCrystal 是一个 Cargo workspace，包含三个 crate。整体设计目标是“纵切复刻”：以原 C# Crystal 项目的真实数据为输入，用 Rust 重建服务端与客户端的关键链路，UI 层用 `eframe/egui` 实现。

## Crate 划分

### `common`（`rustcrystal-common`）

共享库，被服务端与客户端共同依赖。

- `data.rs`：只读加载配置与游戏数据。
  - `IniConfig` 解析 `Configs/Setup.ini`。
  - `MapGrid` 解析 `Maps/*.map`，支持 v0/v1/v6/v7；`load_map_grid()` 按文件名读取。
  - `MapInfoEntry` / `LoadedData` 解析 `Envir/MapInfo.txt` 及 `RESPAWN(...)` 刷怪点。
  - `GameEntities` 聚合怪物、NPC、物品、技能、掉落配置与 NPC 脚本。
  - `ItemInfo::equip_slot()` / `ItemInfo::special()`、`MagicInfo`、`spell_value()`、`MagicEffect` 等玩法数据辅助。
- `protocol.rs`： Crystal 帧格式与所有消息结构。
- `scripts.rs`：NPC 脚本文档解析，递归扫描 `Envir/NPCs/**/*.txt`。
- `ui.rs`：中文字体加载（`msyh.ttc`）。

### `server`（`rustcrystal-server`）

- `main.rs`：egui 管理窗口，提供数据目录/监听设置、统计面板、连接列表与日志；解析 `--root/--accounts/--ip/--port`。
- `net.rs`：TCP 监听、会话管理、帧收发与消息分发；端到端测试在此文件中。
- `state.rs`：内存状态与账号持久化。
  - `Character`：坐标、等级、HP/MP/经验、金币、背包、14 格装备、技能、临时 Buff。
  - `RuntimeState`：账号表、会话表、活动地图世界缓存（`worlds`/`grids`）、实体表。
  - `character_effects()`：汇总装备与 Buff 的攻防、幸运、暴击、吸血等。
- `world.rs`：世界构建、怪物 AI、玩家攻击、NPC 问候；`tick()` 每 250ms 逐图处理。
- `items.rs`：物品/装备/技能/掉落逻辑，包括 `send_loadout()`、`roll_drops()`、`pick_up()`、`use_item()`、`equip_item()`/`remove_item()`、`cast_magic()`。
- `npc.rs`：NPC 脚本执行器，条件判断、动作执行、商店购买与换图调用。

### `client`（`rustcrystal-client`）

单文件 `main.rs`，包含三个屏幕：Login、Select、Game。

- `NetClient`：独立网络线程负责收发 `ServerMessage`，UI 线程通过 `mpsc` 处理事件。
- `GameState`：地图格子、角色/玩家/怪物/NPC/地面物、背包、装备、技能、Buff、NPC 对话窗口与聊天。
- `game_ui()`：绘制地图与对象、键盘/鼠标交互、背包/装备/技能/NPC 对话窗口。

## 世界与地图模型

服务端以地图文件名为键维护多张 `GameWorld`，每张地图独立持有怪物、NPC、地面掉落。`RuntimeState::activate_world()` 在角色操作时把对应地图设为活动世界；`tick()` 会逐张地图切换处理怪物 AI、Buff 到期与召唤兽行为。

跨地图广播按 `Session.map` 过滤，避免一个地图的战斗/移动包泄露到其他地图。换图由 `net.rs::teleport_player()` 完成：解析目标地图 → 保存旧图世界 → 构建新图世界 → 通知旧图玩家移除对象 → 给换图玩家下发 `MapChanged`、`UserLocation` 与新图全部对象 → 把玩家广播给新图玩家。

## 数据加载流程

服务端窗口点击「加载数据」后：

1. `load_all(root)` 读取 Setup.ini、MapInfo.txt、`.map` 文件，汇总统计。
2. `load_game_entities(root)` 读取 `GameData.db`（物品/怪物/技能/NPC）与 `Envir/Drops`、`Envir/NPCs`。
3. 找到带出生点的地图作为起始地图，写入 `start_map` / `start_pos`。
4. 清空世界缓存，等待服务启动后按需要构建。

## 协议与网络

帧格式为 `u16 长度 + i16 包 ID + .NET BinaryWriter body`，字符串为 UTF-8 长度前缀。服务端使用 `TcpListener` + 每会话收发线程；会话状态保存在 `Arc<Mutex<RuntimeState>>`。Windows 上 `TcpListener::try_clone()` 不继承 nonblocking，监听线程需再次 `set_nonblocking(true)` 以便 `stop()` 能及时 `join()`。

## 测试结构

- `common`：协议回环测试、真实数据加载、地图解析、NPC 脚本解析（含真实传送员脚本）。
- `server`：端到端测试，通过真实 TCP 连接完成登录→建角色→进游戏→移动→聊天→战斗→物品技能→专属效果→NPC 脚本与换图的全链路。

端到端测试中进图会收到大量世界包（约 180 怪 + NPC），新增包的接收循环需要容忍所有可能穿插的包类型。
