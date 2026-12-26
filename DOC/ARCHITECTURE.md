# 架构说明

RustCrystal 是一个 Cargo workspace，除服务端、客户端、公共库与工具集外，还包含独立重写的微端网关 crate `microgateway`。整体设计目标是“纵切复刻”：以原 C# Crystal 项目的真实数据为输入，用 Rust 重建服务端、客户端与资源分发链路。服务端和微端网关的管理窗口使用 `eframe/egui`；客户端使用 SDL3，登录/选人直接读取 C# 原版 `.Lib` 图库帧。

## Crate 划分

### `common`（`rustcrystal-common`）

共享库，被服务端与客户端共同依赖。

- `data.rs`：只读加载配置与游戏数据。
  - `IniConfig` 解析 `Configs/Setup.ini`。
  - `MapGrid` 解析 `Maps/*.map`，支持 v0/v1/v6/v7；`load_map_grid()` 按文件名读取。除 `walkable` 外还保存每格的 `MapCell`（`back_index/back_image`、`middle_*`、`front_*`、门与动画字段、`light`），字段与 C# `CellInfo` 对齐，按 `y * width + x` 索引。
  - `MapInfoEntry` / `LoadedData` 解析 `Envir/MapInfo.txt` 及 `RESPAWN(...)` 刷怪点；`RoutePoint` / `parse_route_line` / `load_route` 解析 `Envir/Routes/<路线>.txt` 巡逻路线（`x,y[,停留毫秒]`）。
  - `GameEntities` 聚合怪物、NPC、物品、技能、掉落配置与 NPC 脚本。
  - `ItemInfo::equip_slot()` / `ItemInfo::special()`、`MagicInfo`、`spell_value()`、`MagicEffect` 等玩法数据辅助。
- `protocol.rs`： Crystal 帧格式与所有消息结构。
- `library.rs`：Crystal `.Lib` 图库读取（v2/v3 帧表、GZip BGRA→RGBA、帧锚点偏移）；v3 的 `frameSeek` 处解析内嵌动作帧表为 `LibFrame`（`frame_def(action)` / `frame_defs()`，怪物/NPC 库用）；正式 `.Lib` 不存在时回退读取渐进下载留下的 `X.Lib.partial`；`frame_size()` 按帧缓存宽高，供地图渲染每帧查图块尺寸而不重复寻道。
- `monster.rs`：由 `Shared/Enums.cs` 的 `Monster` 枚举生成的「外观枚举名 → 数值」表（505 项）与 `monster_image_from_name()`；`data.rs` 加载怪物表时用 `db_monster_image()` 还原 `Monsters."外观"` 的枚举名字符串。
- `scripts.rs`：NPC 脚本文档解析，递归扫描 `Envir/NPCs/**/*.txt`。
- `ui.rs`：服务端中文字体加载（`msyh.ttc`）。

### `server`（`rustcrystal-server`）

- `main.rs`：egui 管理窗口，提供数据目录/监听设置、统计面板、连接列表与日志；解析 `--root/--accounts/--ip/--port`。
- `net.rs`：TCP 监听、会话管理、帧收发与消息分发；端到端测试在此文件中。
- `state.rs`：内存状态与账号持久化（含 `RespawnSaveEntry` / `load_respawn_saves` 与 `save_respawn_saves`，对应 C# `RespawnSave` / `SavedSpawns`）。
  - `Character`：坐标、等级、HP/MP/经验、金币、背包、14 格装备、技能、临时 Buff。
  - `RuntimeState`：账号表、会话表、活动地图世界缓存（`worlds`/`grids`）、实体表。
  - `character_effects()`：汇总装备与 Buff 的攻防、幸运、暴击、吸血等。
- `world.rs`：世界构建（按 `RESPAWN` 全量刷怪并建立 `RespawnPoint` 补刷队列，按 `ROUTE[...]` 读取 `Envir/Routes` 路线文件，`SAVETIME` 点恢复 `Configs/RespawnSaves.txt` 进度）、刷怪点计时/波次补刷（`process_respawns`）、路线巡逻（`process_route`，对应 C# `ProcessRoute`/`MoveTo`）、怪物 AI、玩家攻击、NPC 问候、视野同步（`DATA_RANGE=16`，`sync_player_visibility` / `sync_mover_visibility` / `broadcast_events`）；`tick()` 每 250ms 先推进全局 `RespawnTimer`，再只处理有玩家在线的地图。
- `rarity.rs`：怪物稀有度配置与结算（读 `Configs/MonsterRarity.ini`，`MonsterRarity::roll_with` 掷稀有度、`scaled_monster` 缩放属性、`name_colour` 给名字颜色）与 `Setup.ini` 的 `SpawnMultiplier` 读取。
- `items.rs`：物品/装备/技能/掉落逻辑，包括 `send_loadout()`、`roll_drops()`、`pick_up()`、`use_item()`、`equip_item()`/`remove_item()`、`cast_magic()`；`character_looks()` 由装备槽计算外观（武器/武器发光/衣服/翅膀），`broadcast_looks()` 在穿脱装备变化时向同图广播 `PlayerUpdate`。
- `npc.rs`：NPC 脚本执行器，条件判断、动作执行、商店购买与换图调用。

### `client`（`rustcrystal-client`）

SDL3 客户端，两个源文件：

- `main.rs`：事件循环与三个屏幕（Login、Select、Game）。
  - `NetClient`：独立网络线程负责收发 `ServerMessage`，UI 线程通过 `mpsc` 处理事件。
  - `GameState`：地图格子、角色/玩家/怪物/NPC/地面物、背包、装备、技能、Buff、NPC 对话窗口与聊天。
  - `draw_login()` / `draw_select()` / `draw_game()`：SDL3 绘制；登录含注册面板，选人含创建/开始/删除与 `ChrSel` 原版动画；游戏界面包含 HUD、小地图、装备栏、技能快捷栏与聊天/背包/NPC 浮层。
  - 游戏地图渲染：`draw_world()` 拆成 `draw_map_floor()` 与 `draw_map_objects()`，按 C# `GameScene.DrawFloor` / `DrawObjects` 的 48×32 格、视野偏移 `(10, 11)` 与 `ViewRange + 6` 逐行绘制 Back/Middle/Front 图层、前景大物体、叠加混合（Add）和 100ms 的 `map_anim` 动画计数；实体快照按同一格坐标逐行穿插在对象层中。
  - 实体渲染：`snapshot_world_entities()` 收集金币/地面物/NPC/怪物/尸体/其他玩家/自己/伤害数字；`draw_world_entity()` 用 `draw_ground_item()`（`DNItems` 按非透明包围盒居中）、`draw_npc_sprite()`（站立循环）、`draw_monster_sprite()`（动作/方向帧 + 行走插值偏移）、`draw_corpse_sprite()`（Die→Dead）画原版帧；`MonsterView` 记录外观号/方向/当前动作 `MirAction`/动作起始时间/行走起点，`monster_anim_state()` 计算最终动作、已播毫秒与插值偏移，`resolve_frame_def()` / `special_monster_frame()` 复刻 C# 的帧表选择与特殊怪物固定帧表；玩家（自己与其他玩家）用 `draw_player_sprite()` 按 C# `PlayerObject.Draw` 顺序分层叠画身体/头发/武器/武器发光/翅膀，`PlayerLooks` + `draw_player_weapon()` 按职业/装备选库，`AnimState`/`player_anim_state()` 播放 `FrameSet.Player` 动作并插值行走；名字/血条/状态图标叠在精灵上方，缺图时回退色块占位。
  - 坐标换算：`cell_floor_pos()` / `cell_object_pos` 对应地面层与实体锚点（实体比地面多 `offX`），`screen_to_cell_pos()` / `cell_view_offset()` 与 C# 地图坐标公式互逆，供绘制与点选共用。
- `gfx.rs`：加载 `.Lib` 帧为 SDL 纹理（`Rc<Texture>` 缓存），用 `ab_glyph` 栅格化中文文本；`ensure_lib()` 支持带子目录的库键（`Monster/003`、`NPC/00`、`DNItems`），`true_size()` 返回帧的非透明包围盒尺寸（对应 C# `MImage.GetTrueSize`），`frame_def()` / `has_frame_table()` 暴露库内嵌帧表；地图图库按 C# `MapLibs` 槽位映射到 `Data/Map/WemadeMir2`（0=Tiles、1=Smtiles、2=Objects、3..28=Objects2..27、90=Objects_32bit），提供 `map_image()` / `map_image_add()` / `map_size()` / `map_offset()`，纹理缓存超过约 4200 项时清理旧地图纹理；`npc_lib_name()` / `monster_lib_name()` / `gold_item_frame()` 给出与 C# 一致的图库与金币帧映射；玩家纸娃娃命名 `player_body_lib()` / `player_hair_lib()` / `player_weapon_libs()` / `player_weapon_effect_lib()` / `player_wing_lib()` 与帧偏移 `player_layer_offsets()` 复刻 C# `PlayerObject.SetLibraries`。
- `native/`：`SDL3.lib`（MSVC 链接导入库）与 `SDL3.dll`（运行时依赖）。

### `microgateway`（`rustcrystal-microgateway` / `microgateway.exe`）

独立 HTTP 资源分发进程，对应 C# `MicroGateway`，不改动游戏服务端：

- `server.rs`：Axum/Tokio HTTP 外壳；`/`、`/api/health`、`/api/file`（Range 206/416、预压缩 JSON `.gz` 协商）、`/api/libheader`、`/api/libimage`、`POST /api/libimages`，以及 OPTIONS/CORS、访问码、路径穿越三层防护、并发信号量（排队 30 秒、待处理上限 4×）、人工延迟和响应体结束才释放的并发配额。
- `library.rs`：`.Lib` v2/v3 头部解析、帧偏移缓存、单帧/批量原始块读取（含 `shadow & 0x80` 遮罩块），按文件长度 + 修改时间失效；头部响应追加 `.NET LastWriteTimeUtc.Ticks` 指纹。
- `package.rs`：`--build-index` 资源扫描、分包规则（core/data/lib/obj/maps/sound/misc）、SHA-256 并行计算与 `.hash-cache.json` 增量复用、分片清单、`.gz` 旁文件、列表摘要与可选 zip/sidecar。
- `config.rs` / `ini.rs`：默认值 < INI < 命令行、路径解析与回退、`GatewaySettings` 校验与原地 INI 编辑（保留注释顺序）。
- `logging.rs`：访问日志/系统日志（控制台 + 每日 UTF-8 文件）、`code`/`token` 查询脱敏、供 GUI 使用的有界 `LogBuffer`。
- `runtime.rs`：后台 Tokio 运行时与 `start`/`stop`，供 CLI 与 GUI 共用同一套启动逻辑和统计。
- `gui.rs`：egui 管理窗口（设置、启停、状态、日志另存、打开目录、后台重建索引进度条）；默认 `gui` feature，可用 `--no-default-features` 构建纯 CLI。

发布时由 `scripts/build-dist.ps1` 构建 release，并把客户端、服务端与微端网关分别放入 `dist/client`、`dist/server` 与 `dist/microgateway`；客户端目录额外携带从 C# 原版复制的 `Data`、`Fonts`、`Map`、`Sound`，微端网关目录携带 `microgateway.exe`、默认 `MicroGateway.ini` 与说明文档。

## 世界与地图模型

服务端以地图文件名为键维护多张 `GameWorld`，每张地图独立持有怪物、NPC、地面掉落与刷怪点状态 `respawns: Vec<RespawnPoint>`（`spawn` / `alive` / `next_at` / `next_tick` / `error_count` / `route`，对应 C# `MapRespawn`）。`RuntimeState` 还持有 `monster_rarity`（稀有度配置）、`spawn_multiplier`（刷怪数量倍率）、`respawn_saves` / `respawn_saves_path`（`SAVETIME` 进度）。每个 `Session` 用 `visible: HashSet<u32>` 记录客户端已知实体：`broadcast_events` 把 `ObjectMonster`/`ObjectNpc`/`ObjectItem`/`ObjectGold`/`ObjectPlayer` 按发送对象坐标 ±16 格裁剪并写入可见集合；`sync_player_visibility` 在进图/换图/移动/世界 tick 时对比并增量补发或 `ObjectRemove`。`Session.world_ready` 在 `enter_game` / `teleport_player` 完成握手与首次视野同步入队前置为 `false`，期间世界 tick 与其它玩家的广播跳过该会话（避免实体包抢在 `StartGame`/`MapInformation`/`UserInformation`/`MapChanged` 之前），完成后再置 `true`。全局波次状态 `RespawnTimer`（`base_spawn_rate` / `current_tick_counter` / `options`，对应 C# `Envir.RespawnTick`，配置 `Envir/SpawnTick.txt`）挂在 `RuntimeState`，`TICKS(n)` 点按 `current_tick_counter >= next_tick` 判定补刷；`Monster` 携带 `route` / `route_point` / `route_waiting` / `roam_at` 记录巡逻进度。`RuntimeState::activate_world()` 在角色操作时把对应地图设为活动世界；`RuntimeState::active_maps()` 只返回当前有 Game 阶段玩家的地图，`tick()` 逐张切换处理刷怪点补刷、怪物 AI 与召唤兽行为，不再空转无玩家的地图。

跨地图广播按 `Session.map` 过滤，避免一个地图的战斗/移动包泄露到其他地图。换图由 `net.rs::teleport_player()` 完成：解析目标地图 → 保存旧图世界 → 构建新图世界 → 通知旧图玩家移除对象 → 给换图玩家下发 `MapChanged`、`UserLocation` 与视野内对象（±16 格）→ 把玩家广播给新图范围内玩家。

## 数据加载流程

服务端窗口点击「加载数据」后：

1. `load_all(root)` 读取 Setup.ini、MapInfo.txt、`.map` 文件，汇总统计。
2. `load_game_entities(root)` 读取 `GameData.db`（物品/怪物/技能/NPC）与 `Envir/Drops`、`Envir/NPCs`。
3. 找到带出生点的地图作为起始地图，写入 `start_map` / `start_pos`。
4. 清空世界缓存，等待服务启动后按需要构建。

## 协议与网络

帧格式为 `u16 长度 + i16 包 ID + .NET BinaryWriter body`，字符串为 UTF-8 长度前缀。服务端使用 `TcpListener` + 每会话收发线程；会话状态保存在 `Arc<Mutex<RuntimeState>>`。Windows 上 `TcpListener::try_clone()` 不继承 nonblocking，监听线程需再次 `set_nonblocking(true)` 以便 `stop()` 能及时 `join()`。

玩家交易集中在 `server/src/trade.rs`，状态挂在 `Session` 上（`trade_invite` / `trade_partner` / `trade_items` 10 格 / `trade_gold` / `trade_locked` / `allow_trade` / `next_trade_at`）。`request` 校验发起冷却、相邻 1 格与互相面对；`reply` 建立交易并重置双方交易栏；`deposit`/`retrieve` 在角色背包（`Vec<CharacterItem>` 紧凑数组，下标即协议槽位）与交易栏之间移动物品并同步对方 `TradeItem`；`gold` 扣款并同步 `LoseGold`/`TradeGold`；`confirm` 在双方锁定后校验同图、`DATA_RANGE`、面对关系、背包空位与金币上限，成功则交换物品/金币并清理状态；`cancel`/`on_disconnect` 归还双方报价（背包满走 `MailRecord` 系统邮件），失败时通过 `TradeCancel{unlock}` 通知。客户端 `GameState` 维护对应的交易字段，`ui.rs` 的 `trade_origin`/`guest_trade_origin`/`trade_cell_pos` 对齐 C# `TradeDialog`/`GuestTradeDialog` 坐标与列优先格号。

## 测试结构

- `common`：协议回环测试、真实数据加载、地图解析、NPC 脚本解析（含真实传送员脚本）。
- `server`：端到端测试，通过真实 TCP 连接完成登录→建角色→进游戏→移动→聊天→战斗→物品技能→专属效果→NPC 脚本与换图的全链路。

端到端测试中进图会收到大量世界包（比奇省按 RESPAWN 全量约 1900 只怪 + NPC）；只关心后续协议交互的测试可在进图后调用测试辅助 `Peer::discard_world_monsters()` 丢弃已入队的 `ObjectMonster`（其余初始化包保留），新增包的接收循环需容忍所有可能穿插的包类型。
