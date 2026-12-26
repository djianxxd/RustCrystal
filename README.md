# RustCrystal

用 Rust 重写经典《传奇 2》C# 服务端（Crystal）与客户端的纵切实现，并包含独立的微端资源分发网关与原生界面编辑器 GuiEdit。项目从原始数据文件读取配置与游戏数据，复刻登录选人、地图、战斗、技能、装备、掉落、NPC 脚本与地图切换等核心链路。服务端保留 egui 管理窗口；客户端已改为 SDL3，登录/选人界面、游戏内地图、NPC、怪物、尸体、地面物品与玩家纸娃娃均直接读取 C# 原版 `.Lib` 图库与动画帧。

> 当前状态：可运行纵切版本。原有各 crate 共 280 项测试已通过（client 83、common 50、server 105、tools 13、microgateway 29）；新增 `guiedit` 24 项测试全部通过（含真实 `LoginScene` 渲染与 headless 桌面循环）。服务端端到端测试请串行运行，默认并行会因多个真实世界实例争抢 CPU 导致 PK 等时序用例长时间等待。

## 目录结构

```
rustcrystal/
├── Cargo.toml            # workspace 定义（common / server / client）
├── common/               # 共享库：协议、数据加载、Lib 图库、怪物枚举、NPC 脚本
│   └── src/{lib,data,library,monster,protocol,scripts,ui}.rs
├── server/               # 服务端：egui 管理窗口 + TCP 服务 + 世界逻辑
│   └── src/{main,state,net,world,items,inventory,trade,pk,npc,social,rarity,mapinfo}.rs
├── client/               # SDL3 客户端：登录/选人/游戏画面 + 原版资源纹理
│   ├── src/{main,ui,gfx}.rs
│   └── native/           # Windows MSVC 链接用 SDL3.lib 与运行用 SDL3.dll
├── scripts/              # 发布脚本
│   └── build-dist.ps1    # 构建 release 并组装 dist/client、dist/server 与 dist/microgateway
├── microgateway/         # 微端资源分发网关（C# MicroGateway 的 Rust 重写）
│   ├── src/{main,lib,config,ini,logging,library,server,package,runtime,gui}.rs
│   ├── tests/http_gateway.rs
│   ├── MicroGateway.ini  # 默认配置模板
│   └── README.md         # 协议、索引格式与兼容性说明
├── guiedit/              # Crystal GuiEdit 的原生 Rust 重写（兼容 UiDump / Data\UI 布局）
│   ├── src/{model,edit,names,library,render,text,publish,sync,builder,cli,app}.rs
│   └── README.md         # 功能、性能设计、CLI 与快捷键
├── dist/                 # 分离后的发布目录（由脚本生成）
│   ├── client/           # exe + SDL3.dll + Data/Fonts/Map/Sound
│   ├── server/           # exe
│   ├── microgateway/     # 微端网关 exe、默认 ini 与说明
│   └── guiedit/          # 原生界面编辑器 guiedit.exe 与说明
├── DOC/                  # 项目文档（架构、协议、玩法、开发说明）
└── data/                 # 运行时生成的账号库（accounts.txt）
```

## 快速开始

### 前置条件

- Rust 稳定版（edition 2021，依赖在首次构建时联网拉取）。
- 原始 Crystal 数据目录。默认路径为工作区同级的 `../Crystal/Build/Server/Release`，即
  `F:/code/Mir2/Crystal/Build/Server/Release`，可用 `--root` / `--maps` 参数覆盖。

### 构建与测试

```bash
cargo build --workspace
cargo test  --workspace -- --test-threads=1 --nocapture
```

### 生成分离的发布目录

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-dist.ps1
```

脚本会构建 release 版本，并把客户端、服务端与微端网关分别放到 `dist/client`、`dist/server` 与 `dist/microgateway`。客户端目录包含 `rustcrystal-client.exe`、`SDL3.dll`，以及从 C# 原版复制的 `Data/ChrSel.Lib`、`Data/Title.Lib`、`Data/Prguse*.Lib`、界面图库（`Items.Lib`、`StateItem.Lib`、`MagIcon.Lib`、`MagIcon2.Lib`、`MMap.Lib`、`UI_32bit.Lib`、`Magic.Lib`、`Magic2.Lib`、`Magic3.Lib`，优先取自完整的 `Build/ClientData/Data`）、`Data/Map/WemadeMir2` 地图图块库（`Tiles`、`Smtiles`、`Objects*`，优先取自完整的 `Build/ClientData/Data/Map/WemadeMir2`）、实体图库（`DNItems.Lib`、`Dragon.Lib` 与 `Monster/`、`NPC/`、`Flag/`、`Gate/`、`Siege/`、`Pet/`）、玩家纸娃娃图库（`CArmour/`、`CHair/`、`CWeapon/`、`CWeaponEffect/`、`CHumEffect/` 为必需，`AArmour/`、`ARArmour/`、`AHair/`、`ARHair/`、`AWeapon/`、`ARWeapon/` 按目录可用则复制）、`Map/*.map`、`Sound/*` 和 `Fonts/simhei.ttf`；服务端目录包含 `rustcrystal-server.exe`、`data/accounts.txt`，以及从原版服务端复制的 `Configs/`、`Envir/GameData.db`、`Envir/MapInfo.txt`、`Envir/NPCs/*.txt` 和客户端已有的 `.map`，可直接独立加载 NPC 脚本；微端网关目录包含 `microgateway.exe`、`MicroGateway.ini` 与说明文档。若原版服务端目录不在默认位置，可用 `-ServerRoot` 指定。

也可手动指定原版客户端资源根目录：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-dist.ps1 -CrystalRoot F:\code\Mir2\Crystal\Build\Client\Release
```

### 启动服务端

```bash
cargo run -p rustcrystal-server -- \
  --root  F:/code/Mir2/Crystal/Build/Server/Release \
  --ip    127.0.0.1 \
  --port  7000
```

在服务端窗口点击「加载数据」读取 `Configs/Setup.ini`、`Envir/GameData.db`、`Envir/MapInfo.txt`、`Envir/Drops` 与 `Maps/*.map`，再点击「启动服务」。
服务端默认允许进游戏且不校验客户端版本；首次登录不会自动建号，请在客户端登录框点 Account 注册（服务端控制台仍可手动开启“首次登录自动建号（演示）”，账号保存在 `data/accounts.txt`）。

可选参数：`--accounts <路径>` 指定账号库文件。

### 启动客户端

发布目录下的资源按可执行文件所在目录解析，直接运行即可：

```powershell
cd .\dist\client
.\rustcrystal-client.exe --host 127.0.0.1 --port 7000
```

开发模式运行（需显式指定地图目录）：

```bash
cargo run -p rustcrystal-client -- \
  --host 127.0.0.1 \
  --port 7000 \
  --maps F:/code/Mir2/Crystal/Build/Server/Release/Maps
```

可用参数：`--host`、`--port`、`--resources <目录>`（默认 exe 所在目录）、`--maps <目录>`（默认 exe 同级的 `Map`）。客户端依次进入登录（含注册按钮）、选人（创建/开始/删除角色，使用 `ChrSel` 原版动画）、游戏画面。

### 启动微端网关（C# MicroGateway 的 Rust 重写）

原版 `F:\code\Mir2\Crystal\MicroGateway` 已在本工作区重写为独立 crate `microgateway`，与原版客户端协议兼容：

```powershell
# 图形界面（默认；直接双击或 cargo run）
cargo run -p rustcrystal-microgateway

# 控制台模式，指向完整客户端资源目录
cargo run -p rustcrystal-microgateway -- --console --root F:\code\Mir2\Crystal\Build\ClientData

# 生成资源包索引（增量 SHA-256 缓存、分片清单、.gz、可选 zip）
cargo run -p rustcrystal-microgateway -- --build-index --root F:\code\Mir2\Crystal\Build\ClientData
```

支持 `/api/file`（Range/gzip）、`/api/libheader`、`/api/libimage`、`POST /api/libimages`、`/api/health`、访问码、CORS、并发限流、人工延迟、每日日志与高密度紧凑 egui 管理界面（默认 820×480，设置区可折叠）。发布脚本会把 `microgateway.exe` 放到 `dist/microgateway`；该目录未复制 12 GB 资源，部署时编辑 `MicroGateway.ini` 的 `ResourceRoot` 或传入 `--root`。完整协议、索引字段与差异说明见 [microgateway/README.md](microgateway/README.md)。

### 启动 GuiEdit（Crystal 界面编辑器的 Rust 重写）

`F:\code\Mir2\Crystal\GuiEdit` 已在本工作区重写为独立 crate `guiedit`（发布名 `rustcrystal-guiedit`，可执行文件 `guiedit.exe`），直接读写 Crystal 的 `UiDump\*.json` / `Data\UI\*.json` 布局与 `.Lib` v2/v3 图库，不需要 .NET 运行时：

```powershell
# 图形界面（自动猜测 Build\Client\Debug，也可显式传客户端目录）
cargo run -p rustcrystal-guiedit -- F:\code\Mir2\Crystal\Build\Client\Debug

# 免界面预览 / 自检 / 同步 / 发布生成
cargo run -p rustcrystal-guiedit -- --shot --client F:\code\Mir2\Crystal\Build\Client\Debug --scene F:\code\Mir2\Crystal\Build\Client\Debug\UiDump\LoginScene@1024x768.json --out preview.png
cargo run -p rustcrystal-guiedit -- --selftest --scene F:\code\Mir2\Crystal\Build\Client\Debug\UiDump\LoginScene@1024x768.json --log selftest.log
```

支持中文控件树、按面板过滤、隐藏其他、画布拖动/方向键微调/Shift 吸附、属性表改坐标/宽高/帧号/可见性、异步换图对话框、撤销、保存（自动 `.orig.json` 基线）、发布、多分辨率幂等同步、导出布局与按需编译客户端。启动性能上采用 JSON 先行 + 后台 `mmap` 解码 `.Lib` + 共享纹理 LRU + 虚拟化控件树 + 视口裁剪，release 开启 thin LTO。发布脚本会把 `guiedit.exe`（无黑框 GUI）与 `guiedit-cli.exe`（脚本/CI）放到 `dist/guiedit`。完整说明见 [guiedit/README.md](guiedit/README.md)。

## 已实现功能

| 阶段 | 内容 |
| --- | --- |
| 1 | 服务端窗口加载真实数据、协议帧格式、登录/建号/选人/进游戏、地图绘制与移动聊天 |
| 2 | 怪物/NPC 刷新、怪物 AI、攻击/受击/伤害/死亡/经验 |
| 3 | 背包、装备、技能、掉落、拾取、用药、技能释放 |
| 4 | 技能专属效果（治疗/群疗/增益/减益/传送/召唤/范围）、装备专属属性、金币掉落、幸运加成 |
| 5 | NPC 脚本引擎（对话/条件/动作/商店）、多地图世界与传送换图 |
| 6 | SDL3 客户端、原版 `.Lib` 图库读取、登录/注册/选人动画、游戏 HUD/小地图/装备栏/技能快捷栏、客户端与服务端发布目录分离 |
| 7 | 登录背景/开门动画、选人界面原版背景与职业性别动画、创建人物对话框与按钮原版帧 |
| 8 | 游戏内地图接入原版图块渲染：`MapCell` 解析、WemadeMir2 图库槽位、48×32 地面/中层/前景/动画图层与坐标反算 |
| 9 | 游戏内实体原版帧动画：NPC/怪物/尸体/地面物品/金币、内嵌帧表、动作/方向/行走插值与状态同步 |
| 10 | 玩家纸娃娃：自己与其他玩家按职业/性别/发型/装备叠画 `CArmour`/`CHair`/`CWeapon`/`CWeaponEffect`/`CHumEffect` 等分层与 `FrameSet.Player` 动作动画；服务端下发外观并在装备/卸装时广播 `PlayerUpdate` |
| 11 | 原版 UI 面板：系统设置 / 主菜单 / 聊天设置 / 小地图折叠 / 装备持久；大地图（BigMapDialog）、帮助（HelpDialog，45 页）、好友与黑名单、组队、师徒、婚姻、行会面板，以及通用输入框/确认框；协议与服务端补齐地图信息、世界地图配置、好友/组队/行会状态 |
| 12 | 补齐剩余协议与客户端：世界地图链接图标与传送到 NPC（校验可传送标记与金币）、邮件系统（收件/写信/回复/锁定/删除/附件领取与邮费）、婚姻与师徒请求/回复/解除完整链路；消除客户端相关“暂未开放”占位 |
| 13 | 大地图自动寻路与坐标传送：客户端 8 方向 A* 寻路 + AutoPath 逐格行走与路径点预览，右键坐标传送 `C.TeleportTo`（传送戒指 + 可走格 + 1 秒冷却服务端校验） |
| 14 | 装备/怪物/砍怪完善：新角色初始发放布衣（按性别 317/318）直接穿戴，进图纸娃娃即有衣服；怪物实体包携带真实 HP，`S.ObjectHealth` 百分比同步血条；点怪锁定后按原版 `AttackTime` 节拍连续近战攻击（远距自动寻路靠近），服务端 540ms 攻击冷却 |
| 15 | 服务端数据下发与可见化：怪物/物品定义与当前地图刷怪点批量同步到客户端；物品提示显示真实攻防魔道与穿戴需求，小地图/大地图橙点标刷怪点，`D` 键浏览三张下发数据表 |
| 16 | 技能施法表现：`MagicCast` / `ObjectMagic` 驱动施法动作（C# `MirAction.Spell` 6 帧）与 `PlayerObject` 施法特效表（`Magic`/`Magic2`/`Magic3` 图库、方向偏移、地图格特效、延迟与去重），并播放原版施法音效（含性别偏移与借用音效） |
| 17 | 怪物刷怪与补刷：按 `RESPAWN` 全量生成（去 180 上限），每点独立计时（Delay±RandomDelay 分钟）、范围内均匀随机可走空格、死亡即下榜并按新 `object_id` 补刷广播；修复带 `ROUTE[...]` 的刷怪点被地图解析吞掉、跨地图同坐标玩家被误当目标、无玩家地图空转 AI |
| 18 | 巡逻路线与 TICKS 波次：读取 `Envir/Routes/<路线>.txt` 让带 `ROUTE[...]` 的守卫/巡逻怪按 8 方向逐格巡逻并在路线点停留延时；全局 `RespawnTimer` 按 `Envir/SpawnTick.txt`（BASERATE + 玩家数倍率）推进波次，`TICKS(n)` 刷怪点按波次计数器补刷；协议/客户端数据窗口显示波次与路线 |
| 19 | 刷怪收尾：`SAVETIME` 跨重启保存 `TICKS` 刷怪进度（`Configs/RespawnSaves.txt`）；进图/换图/移动按 `Globals.DataRange`（±16 格）增量同步实体并移除视野外对象；读取 `MonsterRarity.ini` 掷稀有度（HP/防御/攻击/经验/掉落/金币倍率与名字颜色）；`Setup.ini` 的 `SpawnMultiplier` 作用于刷怪数量 |
| 20 | 玩家交易：协议 `C.DepositTradeItem/RetrieveTradeItem/ChangeTrade/TradeRequest/TradeReply/TradeGold/TradeConfirm/TradeCancel` 与 `S.DepositTradeItem/RetrieveTradeItem/LoseGold/TradeRequest/TradeAccept/TradeGold/TradeItem/TradeConfirm/TradeCancel`；服务端按 C# `PlayerObject` 交易校验（相邻 1 格互相面对、2 秒发起冷却、允许交易开关、背包/交易栏 10 格、金币与背包容量校验、双方锁定后交换、取消/断线归还、背包满走系统邮件）；客户端 `TradeDialog`/`GuestTradeDialog` 原版窗口与交互 |
| 21 | 服务端背包与交易栏格子操作（仅服务端）：背包改为定长 86 格槽位数组并保持存档向后兼容；按 C# `PlayerObject` 对齐 `C.MoveItem(14)`/`MergeItem(17)`/`SplitItem(21)`/`SortInventory(155)`/`RefreshInventory(158)` 与 `S.MoveItem(37)`/`MergeItem(39)`/`SplitItem(44)`/`SplitItem1(45)`/`InventoryRefresh(282)`，含快捷栏药品/护身符限制、堆叠上限与部分合并、拆分新唯一 ID 与找格顺序、`Type→Index→Name` 选择排序与逐次交换回包、交易栏变更同步对方 |
| 22 | 服务端攻击模式、PK 与死亡复活（仅服务端）：`C.ChangeAMode(44)`/`ChangePMode(45)`/`TownRevive(68)` 与 `S.ChangeAMode(62)`/`ChangePMode(63)`/`ColourChanged(82)`/`ObjectColourChanged(83)`/`Revived(136)`/`ObjectRevived(137)`，修正 `S.Death(80)` 坐标与朝向；按 C# 对齐六分支 `IsAttackTarget`、`ACAgility` 玩家近战伤害、击杀 +100 PK、棕/黄/红名与 12 秒衰减、`SAFEZONE`/`NOFIGHT`/`NODROPPLAYER`、`DeathDrop`/`RedDeathDrop` 概率掉落、守卫攻击红名与红名 PK 监狱复活 |
| 23 | 服务端装备穿戴/卸下与绑定保护（仅服务端）：按 C# 修正 `C.EquipItem(18)`/`C.RemoveItem(19)` 与 `S.EquipItem(38)`，新增 `S.RemoveItem(40)`/`S.RefreshItem(148)`；`UserItem` 的鉴定/装备绑定/诅咒/婚戒字段与 `SoulBoundId`/`Bools`/`WeddingRing` 字节布局对齐；从真实 `GameData.db` 读取 `需要鉴定`、`镶嵌孔数` 与全部 `绑定_*` 列；穿戴/卸下按 `CanEquipItem` 校验槽位（右手镯可放护身符）、性别/职业/条件与腕力/负重，支持 `NeedIdentify`/`BindOnEquip` 的 `S.RefreshItem`、诅咒装备与神水解锁、他人灵魂绑定拒绝、目标格必须为空，并在死亡掉落/出售/交易/丢弃中应用 `BindMode` 保护；定长背包存档用 `-` 占位保留空格并兼容旧紧凑档 |
| 24 | 服务端学习技能与物品使用前置校验（仅服务端）：新增 `S.UseItem(52)` 与 `S.RemoveMagic(118)`；按 C# `HumanObject.CanUseItem` 校验性别/职业/`RequiredType` 并从真实 `Localization/Chinese.json` 取提示；技能书先拦英雄专用书（`IsHeroBook`）、成功加入技能表（不查重）发 `S.NewMagic` 并消耗一本回 `S.UseItem{true}`；`GIVESKILL` 改为已学会跳过且 `Key=0`；新增 NPC 脚本 `REMOVESKILL`/`CHANGECLASS` 与 `MagicClassRules`（按 `Envir.GetBook` 技能书需要职业与 `SpellClasses` 判定，逐个补发 `S.RemoveMagic`） |
| 25 | 服务端释放技能（仅服务端，阶段 33）：按 C# `MirConnection.Magic`/`HumanObject.Magic`/`CanCast`/`MagicCost`/`CompleteMagic`/`LevelMagic` 对齐施法全链路——死亡丢弃、`ActionTime`/`SpellTime` 锁定进入重试队列并在世界 tick 解锁重放、射程与冷却 `CastTime+GetDelay`、蓝耗惩罚与 `Plague`、延迟伤害（`GetPower` 银行家舍入/`CanFly`/`Undead` ±1.5）与 `MAC` 魔法躲避/防御/暴击、`Healing` 延时累加 `HealAmount` 并回血、`LevelMagic` 升级 `S.MagicDelay`+`S.MagicLeveled`、`S.Magic`+DataRange 内 `S.ObjectMagic`、`C.MagicKey` 快捷栏绑定；FireBall/GreatFireBall/ThunderBolt/FlameDisruptor/SoulFireBall（`GetAmulet` 读装备栏并 `DeleteItem` 扣符）/Healing 逐条对齐，其余技能暂保留纵切近似 |
| 26 | 服务端释放技能续作（仅服务端，阶段 34）：按 C# `HumanObject.Magic`/`Map.CompleteMagic` 把 7 个群攻/直线/群疗技能从 `legacy_effect` 替换为延时结算——HellFire 4 步每步 +100ms、3 级三线、`ValidPoint` 落点非法终止；FireBang/IceStorm 目标点 3×3 仅可走格；Lightning 沿方向 6 格每格只打首个可攻击目标；ThunderStorm/FlameField 5×5 且 ThunderStorm 非不死 `/10`；MassHealing 3×3 友方未满血累加 `HealAmount`；`spellTargetLock` 取目标当前位置、空目标回退请求坐标；`train` 汇入 `LevelMagic`；协议无变更 |
| 27 | 持续法术与 Buff 基础设施（仅服务端，阶段 35）：修正 Rust 扩展包号冲突（删除 `StatusEffect(127)`，`CharacterStats`/`GainGold`/`ObjectGold`/`EquippedItem`/`GameData` 迁移至 287–291），补齐 C# 原版 `ObjectEffect(124)`/`ObjectProjectile(125)`/`AddBuff(144)`/`RemoveBuff(145)`/`PauseBuff(146)`/`ObjectSpell(149)`/`SetConcentration(216)`/`SetElemental(217)` 及 `ClientBuff` 字节布局；新增完整 `BuffType`/59 项 `BuffInfo`/`CharacterBuff`/叠层/1000ms 计时/安全区暂停 `PauseBuff`/`RefreshBuffs` 属性叠加并接入世界 tick；新增 `SpellObject` 框架（`ObjectSpell` 广播、逐跳火墙 tick、到期/施法者离线移除）；暴击/治疗广播 `ObjectEffect`；群攻群疗纳入宠物目标、AoE 按 `enter_seq` 排序；角色/怪物新增 `OperateTime` 字段与清零辅助；客户端最小解码适配（Buff 列表与 `ObjectEffect` 飘字） |
| 28 | 微端资源网关（独立 crate `microgateway`）：用 Rust/Axum 重写 C# `MicroGateway`——`/api/file` 静态下载与 Range、预压缩 JSON gzip 协商、`.Lib` v2/v3 头/单帧/批量帧协议、路径穿越三层校验、访问码与 CORS、并发限流/人工延迟、每日访问日志、资源包索引（增量 SHA-256 缓存、分片清单、`.gz`、zip 与 sidecar）、INI 配置与 egui 桌面管理界面；CLI 参数与原版对齐，索引字段/摘要/缓存经原版可执行文件对照验证 |
| 29 | 登录/选角/开门动画与 NPC 对话/商店重做：登录握手门控、Account/Pass/ViewKey/Close/OK 全功能（8 字段注册、改密协议、软键盘、校验框、镜像风格提示、19 帧×100ms 开门）；选角排序/最后在线/渐显/16 帧×250ms、完整创建人物（5 职业×2 性别）、删除二确认、开始游戏转圈；NPC 原版 384/385 对话框、行内按钮/命名颜色/大按钮、8 行商品（去重/包装子列表/滚轮/数量框）、出售/普通修理/特殊修理面板、买回、`Price()/RepairPrice()` 原版计价、`DataRange` 校验、真实 `GameData.db` 与 `Envir/NPCs` 集成测试 |
| 30 | 道士技能、中毒/复生与召唤宠物（仅服务端，阶段 36）：把剩余 21 个道士技能从 `legacy_effect` 替换为真实实现（EnergyRepulsor 72、Poisoning 63、SummonSkeleton 65/SummonShinsu 78/SummonHolyDeva 80、Hiding 67/MassHiding 68/SoulShield 69/BlessedArmour 71、Purification 74、Revelation 70、PoisonCloud 83、TrapHexagon 73、Reincarnation 79、Hallucination 76、EnergyShield 84、UltimateEnhancer 77、Plague 82、Curse 81、PetEnhancer 85、HealingCircle 86）；新增真实 `PoisonList` 中毒位掩码/速率/SLOW 减速恢复与 `S.Poisoned(96)`/`S.ObjectPoisoned(97)`、`MonsterBuff` 与 `player_blocked_move`/`player_blocked_cast`/`monster_incapacitated`、`GetAmulet/GetPoison/ConsumeItem` 14 槽道具读取、真实 `Monsters` 表召唤宠物与 `RecallPet`/`NoPets` 地图限制、PoisonCloud/HealingCircle/TrapHexagon/Reincarnation 的 `SpellObject` 分支与复生全流程（108/109/147/207/208 协议、半血原地复活 `ObjectRevived`、取消/超时清理）；`attempt_cast` 修正召唤朝向格快照；新增 12 项 magic 单测与 2 项协议布局测试 |

详细设计见 [DOC/ARCHITECTURE.md](DOC/ARCHITECTURE.md)、[DOC/PROTOCOL.md](DOC/PROTOCOL.md)、[DOC/GAMEPLAY.md](DOC/GAMEPLAY.md)；对照原版 C# 服务端/客户端的已完成与未完成矩阵见 [DOC/PARITY_AUDIT.md](DOC/PARITY_AUDIT.md)。
本轮 NPC/商店与登录选角工作交接见 [DOC/HANDOFF_NPC.md](DOC/HANDOFF_NPC.md)。

## 操作说明

- 移动：鼠标左键按住行走、鼠标右键按住奔跑（人物朝光标方向 8 方向移动；界面点击不会触发移动）
- 普通攻击：空格；点击怪物锁定目标后连续攻击（远距自动寻路靠近，目标死亡/离开范围自动解除），服务端 540ms 攻击冷却
- 交互：点击 NPC 对话，点击地面物品/金币拾取
- 面板快捷键：`B` 背包、`C` 人物、`N` 技能页、`F12`/`O` 设置、`R` 技能栏、`H` 帮助、`F` 好友、`P` 组队、`L` 婚姻、`G` 行会、`T` 师徒、`V` 大地图、`M` 邮件（原版大地图为 `B`，本客户端 `B` 已用于背包）；`Esc` 逐层关闭最上层窗口
- 聊天命令：`@createguild` 申请创建行会；`@allowtrade` 切换是否允许他人向自己发起交易；小地图底栏邮件/大地图按钮与主菜单也可打开邮件/大地图/帮助/社交面板
- 交易：与目标玩家相邻 1 格且互相面对，点击聊天控制条的交易按钮发起；对方在确认框同意后弹出双方交易窗口：左键选中背包物品再点自己交易栏格子放入（右键背包物品也可直接放入首个空格），右键交易栏物品取回，点击金币标签输入要放入的金币数；点确认按钮锁定（再点解锁），双方锁定后自动校验并交换物品与金币；关闭按钮或 `Esc` 取消并归还物品金币（背包满时邮件退回）；对方断线、离开范围或不再面对时自动取消
- 大地图：左键在当前地图自动寻路（A*，逐格走并在地图显示路径点）；右键坐标传送需佩戴传送戒指（服务端校验可走格与 1 秒冷却），任意手动移动会中断自动寻路
- 背包：`B` 键开关；背包内可使用、装备、丢弃；装备栏可卸下
- PK（服务端已按 C# 对齐，客户端模式切换按钮/死亡界面未接入）：默认和平模式不可攻击其他玩家；可用协议 `C.ChangeAMode` 切换六模式（Peace/Group/Guild/EnemyGuild/RedBrown/All），安全区与 `NOFIGHT` 地图禁止战斗；击杀玩家 +100 PK 点（每 12 秒衰减 1 点），PK≥200 为红名并会被守卫攻击；死亡后按普通或红名规则掉落，回城复活发 `C.TownRevive`，红名会被送往 `[PKTown]` 地图 3 的 `(848,677)`
- 技能：数字键 `1`–`8` 施放；技能栏 `F1`–`F8`（第二栏默认 `Ctrl+F1`–`F8`，可在设置中切换为按住 `~` + `F1`–`F8`）
- 系统设置：主界面设置按钮或 `F12` / `O`（技能模式、技能栏/特效/掉落名/角色名/HP 文本开关、音量条、窗口缩放）
- 主菜单：主界面菜单按钮（退出游戏 / 登出）
- NPC 对话：点击 NPC 打开原版样式对话框；点击 `<文字/@KEY>` / 大按钮跳转脚本页，`@exit` 关闭。商店页点击「购买」打开商品面板，单击选中、双击或购买按钮购买（堆叠商品在数量框输入数量）；出售/修理页从背包或腰带点选物品后确认，Hold 按钮可连续确认；`@BuyBack` 页可买回刚卖出的物品（保留原耐久）

## 数据来源

- `Configs/Setup.ini`：监听地址、端口等配置
- `Envir/GameData.db`：物品、怪物、技能、NPC 表（只读）。服务端读取后经 `C.RequestGameData` / `S.GameData` 批量下发给客户端，客户端加载为本地怪物/物品数据表；`Envir/MapInfo.txt` 的 `RESPAWN(...)` 刷怪点按当前地图一并下发。客户端内按 `D` 打开「服务端下发数据」窗口可浏览怪物/物品/刷怪点三张表，物品提示显示服务端下发的真实攻防属性，怪物名字旁显示下发等级，小地图与大地图用橙点标出当前地图刷怪点
- `Envir/MapInfo.txt`：地图索引与 `RESPAWN(...)` 刷怪点（含 `ROUTE[...]` / `TICKS(n)` / `SAVETIME` 后缀）
- `Envir/Routes/<路线>.txt`：巡逻路线点（`x,y[,停留毫秒]`），由 `ROUTE[...]` 引用
- `Envir/SpawnTick.txt`：刷怪波次配置（`BASERATE=分钟`、`OPTION 玩家数 倍率`，缺失时按默认 20 分钟）
- `Configs/MonsterRarity.ini`：怪物稀有度（开关、概率、倍率与掉落加成）
- `Configs/RespawnSaves.txt`：`SAVETIME` 刷怪进度存档（服务端自动读写）
- `Envir/Drops/<怪物名>.txt`：怪物掉落概率表
- `Envir/NPCs/**/*.txt`：NPC 脚本文档
- `Maps/*.map`：地图格子数据，支持 v0/v1/v6/v7
- 客户端资源：`Data/ChrSel.Lib`、`Data/Title.Lib`、`Data/Prguse*.Lib`、界面图库 `Data/Items.Lib`、`Data/StateItem.Lib`、`Data/MagIcon.Lib`、`Data/MagIcon2.Lib`、`Data/MMap.Lib`、`Data/UI_32bit.Lib`、`Data/Magic.Lib`、`Data/Magic2.Lib`、`Data/Magic3.Lib`、`Data/Monster/*.Lib`、`Data/NPC/*.Lib`、`Data/DNItems.Lib`（以及 `Flag/Gate/Siege/Pet/Dragon.Lib`）、纸娃娃图库 `Data/CArmour/`、`Data/CHair/`、`Data/CWeapon/`、`Data/CWeaponEffect/`、`Data/CHumEffect/`（以及 `AArmour/ARArmour/AHair/ARHair/AWeapon/ARWeapon`）、`Data/Map/WemadeMir2/`、`Sound/`、`Fonts/simhei.ttf`，全部取自 C# 客户端数据目录（`Build/ClientData`）并复制到 `dist/client`

## 已知边界

- 登录、选人界面、游戏内地图、NPC、怪物、尸体、地面物品/金币以及玩家自己与其他玩家的纸娃娃均使用原版 `.Lib` 帧与动画；音效已按原版 `SoundList.lst` + `.wav` 接入（脚步/挥砍/受击/拾取/死亡/施法及服务端 `PlaySound`）；施法动作与施法瞬间特效已按 C# `PlayerObject` 施法分支接入 `Magic`/`Magic2`/`Magic3`（含地图格特效、延迟与方向偏移），但施法后的常驻状态光效（魔法盾、元素屏障、护盾等重复播放特效）与投掷物飞行轨迹尚未接入；骑乘/垂钓/弓箭专属动作段尚未接入，刺客/弓手专属图库稀疏缺号时回退到普通 `CArmour`。
- 技能脚本按 Spell 值分类的纵切实现；召唤兽无独立技能。
- 装备专属效果依赖名称关键词与属性列，未覆盖完整 Crystal 装备特效表。
- NPC 基础对话、商品购买/数量框、出售、普通/特殊修理和买回已按原版接通；尚未支持 `#INSERT/#INCLUDE`、Lua、任务系统、`NPCRequestInput/NPCConfirmInput`、`[MONSTER/NPC/ITEM]` 富链接悬浮提示、二手商品/珍珠商店、限购补货、合成/精炼/觉醒/仓库/寄售/任务等特殊页和全部脚本变量/复杂指令。
- 刷怪点按 C# `MapRespawn` 全量生成并逐点计时补刷；`ROUTE[...]` 巡逻路线行走（含路线点停留延时、8 方向逐格靠近）、`TICKS(n)` 全局波次补刷（`Envir/SpawnTick.txt` 玩家数倍率）与 `SAVETIME` 跨重启进度（`Configs/RespawnSaves.txt`）均已接入；进图/换图/移动按 `Globals.DataRange`（±16 格）增量同步怪物/NPC/掉落/其他玩家并移除视野外对象；怪物稀有度（`Configs/MonsterRarity.ini`）与 `SpawnMultiplier` 已生效。非实体事件包（移动/受击等）仍广播给同图全部玩家，客户端忽略未知 object_id；当前 MapInfo 数据未配置 `TICKS`/`SAVETIME` 刷怪点（功能由测试覆盖）。
- 多地图通过「活动世界切换」保存状态，单线程事件下可用，不是按地图并行锁的架构。
- 玩家交易已覆盖面对面 1 格发起、10 格交易栏、金币、锁定交换、取消/断线与背包满邮件退回；`C.ChangeTrade` 仅由 `@allowtrade` 聊天命令驱动，尚未提供图形开关；交易栏内互换/合并格子的 `MoveItem/MergeItem` 服务端已实现，客户端界面未接入（需先取回再重新放入）。
- 背包与交易栏格子操作按 C# `PlayerObject` 在服务端完成（定长 86 格、交换、合并、拆分、整理、全量刷新）；穿戴/卸下已按 C# 对齐 `EquipItem`/`RemoveItem`、`S.RefreshItem`、腕力/负重、鉴定、装备绑定、诅咒与神水解锁及 `BindMode` 保护；客户端尚未接入拖拽交互，`Storage`/`HeroInventory`/`Fishing`/`Refine` 网格与 `EquipSlotItem` 未实现。玩家存档向后兼容旧紧凑背包格式。
- 学习技能与物品使用前置校验在服务端按 C# 对齐（`IsHeroBook` 前置拦截、`CanUseItem` 性别/职业/需要条件与真实中文文案、技能书不查重并回 `S.UseItem`、`GIVESKILL`/`REMOVESKILL`/`CHANGECLASS`、`MagicClassRules` 与 `S.RemoveMagic`）；其他物品使用（药品/卷轴等）仍为旧纵切实现，未统一 `S.UseItem` 回包与 `CanUseItem` 全量校验；GM `@DELSKILL` 与英雄系统未实现。
- 攻击模式、PK 与死亡复活在服务端按 C# 对齐（六分支目标判定、玩家近战伤害、PK 点/棕黄红名/12 秒衰减、安全区与 `NOFIGHT`、`DeathDrop`/`RedDeathDrop`、`TownRevive` 与红名监狱及 `DontDeathdrop`/`BreakOnDeath`/`WeddingRing` 保护）；客户端未提供切换模式按钮与死亡界面，行会敌对/宠物模式 AI、武器诅咒与祝福油数值机制、租赁/封印保护、掉落归属与组队分配均未实现。
