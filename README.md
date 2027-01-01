# RustCrystal

用 Rust 重写经典《传奇 2》C# 服务端（Crystal）与客户端的纵切实现，并包含独立的微端资源分发网关与原生界面编辑器 GuiEdit。项目从原始数据文件读取配置与游戏数据，复刻登录选人、地图、战斗、技能、装备、掉落、NPC 脚本与地图切换等核心链路。服务端保留 egui 管理窗口，浅色界面按 C# `SMain` 对齐（顶部菜单/工具栏、日志/调试日志/聊天日志/在线玩家/行会分页、底部状态栏），并提供独立的系统级「服务端设置」窗体（打开自动读取 `Setup.ini`、关闭自动保存）；客户端已改为 SDL3，登录/选人界面、游戏内地图、NPC、怪物、尸体、地面物品与玩家纸娃娃均直接读取 C# 原版 `.Lib` 图库与动画帧。

> 当前状态：可运行纵切版本。workspace 共 373 项测试通过（client 102、common 55、server 148、tools 14、microgateway 30、guiedit 24，含真实 `LoginScene` 渲染与 headless 桌面循环）。服务端端到端测试请串行运行；PK 等依赖逻辑时钟与闪避掷骰的用例已固定逻辑时钟并按原版命中规则重试。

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

服务端窗体打开后会自动读取 `Configs/Setup.ini`、`Envir/GameData.db`、`Envir/MapInfo.txt`、`Envir/Drops` 与 `Maps/*.map`；配置 `[Server] AutoStartServer=True` 时会自动启动，否则点击工具栏「▶ 启动」。停服后可从「重载」菜单或「重载数据」按钮重新读取数据。点击「设置」或「配置 → 服务器」打开独立的服务端设置窗体：打开时自动读取 `Configs/Setup.ini`，点「保存」写盘不关窗，点「关闭」或标题栏关闭时自动校验并保存；「重新加载」放弃未保存修改。设置写入会保留原 INI 注释与未知键，未接入 Rust 运行时的原版参数仅做配置兼容。
服务端默认允许进游戏且不校验客户端版本；首次登录不会自动建号，请在客户端登录框点 Account 注册（服务端控制台的「账号」菜单仍可手动开启“首次登录自动建号（演示）”，账号保存在 `data/accounts.txt`）。「权限 → 账号注册」即时控制新账号注册；聊天日志页底部的「全服公告」会向所有已进入游戏世界的角色发送原版 Announcement 聊天包。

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
| 31 | 客户端 P0 断点与设置持久化：`Ctrl + H` / `Ctrl + A` 原版键位循环切换攻击/宠物模式并显示原版提示；`S.Death` 后 Die→Dead 动画结束弹 DiedTip 城镇复活确认（Yes 发 `C.TownRevive`）、死亡期间禁移动/攻击/施法；`S.RequestReincarnation` 复生确认（Yes 发 `C.AcceptReincarnation`）与 `S.CancelReincarnation` 关闭；`S.Revived` / `S.ObjectRevived` 复活动作与 `Magic2/1220` 光效；`S.ColourChanged` / `S.ObjectColourChanged` 名字颜色与 `S.ObjectHidden` 半透明隐身（服务端进游戏补发自身 `ColourChanged`、视野同步补发其他玩家 `ObjectColourChanged`）；`client/src/config.rs` 读写 `Mir2Config.ini`（`DoorAnimation`、音量、游戏与聊天过滤开关、`UIScalePercent`，保留注释/未知键/BOM/CRLF，账号密码与 `[Network]` 只读，退出与切换缩放时保存），`AccountID/Password` 非空时握手后自动登录，`[Network] UseConfig=True` 可覆盖未显式传入的 host/port |
| 32 | 法师技能补齐与客户端施法落点：**火墙(39)** 按 C# `HumanObject.FireWall`/`Map.CompleteMagic`——伤害 `GetDamage(MC)`、批次号 `_fireWallCastSeq`、+500ms 后在落点与上/右/下/左生成 5 格 `SpellObject`（`TickSpeed=2000`、`ExpireTime=now+(10+value/2)*1000`、同格已有火墙跳过）、`FIREWALLLIMIT`+`FIREWALLCOUNT(n)` 回收最旧批次（`CastInstanceId` 最小，空集按 1 批，无法回收提示“无法回收现有火墙，请稍候。”）；**魔法盾(43)** 按 C# `HumanObject.cs:3640,6252`——+500ms 加 `MagicShield` Buff，时长 `GetPower(GetAttackPower(MinMC,MaxMC)+15)` 秒、`DamageReductionPercent=(Level+2)*10`，已有盾不重加不刷新；玩家受击伤害（玩家近战 `player_melee_damage`、法术 `apply_magic_damage_player`、怪物普攻）在护甲比较与暴击前套用 `CharacterDerived.damage_reduction_percent`，命中后按 `(damage-armour)*60ms` 缩短 `MagicShield`/`ElementalBarrier` 剩余时长；`MapInfoEntry` 新增 `fire_wall_limit/fire_wall_count` 解析。**SDL3 客户端** `cast_slot`/`cast_bar_slot` 按 C# `GameScene.UseSpell` 发送 `Location = 锁定目标格 或 鼠标所在格`、`Direction = 目标方向/鼠标方向`（修复地面技能固定发 (0,0) 落到地图左上角） |
| 33 | 天霜冰环(50)/流星打击(52)：按 C# `HumanObject.Blizzard`/`MeteorStrike` 与 `Map.cs:1696-1812`——伤害 `GetDamage(MC)`、施法置 `ActiveBlizzard=true`、+500ms 后落点 5×5 逐格生成 `SpellObject`（`StartTime=now+800`、`ExpireTime=now+3000`、`TickSpeed=440`、`CastLocation=落点`，同格同类去重，仅首格 `Show=true` 广播 `S.ObjectSpell`）；`SpellObject.ProcessSpell` 仅在施法者 `ActiveBlizzard=true` 时结算伤害；天霜冰环对未死亡目标 1/8 概率附 SLOW 毒（`Duration=5+Random.Next(Freezing)`、`TickSpeed=2000`）；受击、传送换图、法术对象到期均清除 `ActiveBlizzard`（`HumanObject.cs:7303/7393/7106`、`SpellObject.cs:72-75`） |
| 34 | 魔力强化(51)/冰刺术(53)：**魔力强化**按 C# `HumanObject.MagicBooster`（`HumanObject.cs:4396-4401`）与 `CompleteMagic`（`HumanObject.cs:6282-6294`）——+500ms 加 60 秒可见 Buff `MagicBooster`（`MinMC/MaxMC += 6 + 6*Level`、`ManaPenaltyPercent = 6 + Level`，`ResetDuration` 只刷新时长）；补齐 `Stat.ManaPenaltyPercent(127)` / `Stat.TeleportManaPenaltyPercent(128)` 的 Buff 派生统计映射。**冰刺术**按 `HumanObject.IceThrust`（`HumanObject.cs:4382-4394`）与 `Map.CompleteMagic`（`Map.cs:1561-1636`）——基础 `GetAttackPower(MinMC,MaxMC)` 有 `1+Luck`% 概率翻倍后 `GetDamage`，+1500ms 在正前 3×3 区域结算（前两排近伤害、第三排 `(int)(damage*0.6)` 远伤害）；命中且等级满足时按 `Random.Next(玩家100/怪物20) <= Level` 附 SLOW（玩家 4、怪物 `5+Random.Next(5)`）、按 `Random.Next(玩家100/怪物40) <= Level` 附 FROZEN（玩家 2、怪物 `5+Random.Next(Freezing)`），`TickSpeed=1000`、`OperateTime=0`；至少命中一个目标才训练熟练度 |
| 35 | 瞬息移动(37)：按 C# `HumanObject.cs:3587-3590,6150-6163` 与 `PlayerObject.MagicTeleport`——+200ms 后在 `BindMap` 绑定坐标周围 `Width/(Level+1)`、`Height/(Level+1)` 范围随机 200 次寻可走落点；换图延后到世界 tick 结束后执行（`PendingTeleport` 队列 + `world::process_pending_teleports`），避免在活动地图 tick 中途切换 `world/current_map/grid`；成功后加 30 秒 `TemporalFlux`（`TeleportManaPenaltyPercent=30`）并 `LevelMagic`；`MapInfoEntry.no_teleport` 解析 `NOTELEPORT`，当前地图禁止传送时回本地化提示且不选点/不换图/不加 Buff |
| 36 | 寒冰掌(41)：按 C# `HumanObject.cs:3553-3554` 复用 `Fireball(target, magic)`（目标合法且 `CanFly` 才排入，延时 `MaxDistance*50+500ms`，伤害 `GetAttackPower(MinMC,MaxMC)` + `GetDamage`）；结算 `HumanObject.cs:6016-6050`——`Attacked(MAC) > 0` 后才按等级/技能等级概率施加 SLOW/FROZEN（与冰刺术共用 `apply_frost_control`：玩家 1/100、怪物 1/20 与 1/40，玩家 4/2 回合、怪物 `5+Next(5)`/`5+Next(Freezing)`，`TickSpeed=1000`、`OperateTime=0`），随后训练；未造成伤害不加控制也不训练 |
| 37 | 风暴逃脱(55)：按 C# `HumanObject.cs:3632-3638` 与 `Map.cs:1365-1407`——+500ms 以施法位置为中心 5×5 全额伤害（仅 `Spell == ThunderStorm` 时对非不死系 `/10`；命中任意可攻击目标即训练），同时 +750ms 排入逃脱动作；`HumanObject.cs:6134-6146` 校验当前地图 `NoTeleport`、目标点 `ValidPoint`、`Random.Next(4) < Level+1`，成功后复用延后换图队列换点、广播 `SpellEffect.StormEscape`、加 30 秒 `TemporalFlux`（传送蓝耗 +30%）并 `LevelMagic`；失败只提示或直接返回，不换点不加 Buff |
| 38 | **客户端未消费消息全部补齐 + 法师圣言术/吸血术**：客户端消费审计中剩余 6 个 `ServerMessage`——`S.LevelChanged`（更新等级/经验/上限、`Magic2/1200` 升级光效、LevelUp 音效与聊天提示）、`S.ObjectLeveled`（其他对象 `Magic2/1180`）、`S.GainedGold`（累加金币+音效+提示）、`S.MagicLeveled`（技能等级/熟练度）、`S.MagicDelay` 与本地 `CastTime + Delay` 冷却拦截（提示剩余秒数，1 秒节流）、`S.RemoveMagic`（按 `PlaceId` 删除并清理冷却）；`ServerMessage` 123 个变体已全部有客户端处理（移除兜底 `_` 分支）。服务端补齐法师 **圣言术(44)**（`HumanObject.TurnUndead`/`CompleteMagic`：限不死系怪物、宠物主人染棕判定、`Random.Next(2)+Level-1 > target.Level` 与 `Random.Next(100) < (Lv+1<<3)+dif` 两级概率、+500ms 击杀并掉落/给经验/`LevelMagic`）与 **吸血术(45)**（`Vampirism`/`CompleteMagic`：+500ms 单体 MAC 伤害，命中按 `value*(Level+1)*0.25` 累加 `VampAmount`、首次累加 `VampTime=now+1000`，`HumanObject.Process` 每 500ms 最多 10 点转为生命回复，接入 `process_heal_regen`） |
| 39 | **法师抗拒火环/诱惑之光/分身术**：按 C# `HumanObject.Repulsion`/`ElectricShock`/`Mirroring` 与 `Map.CompleteMagic` 补齐法师最后三个未对齐技能——**抗拒火环(32)** 与道士能量抗拒(72)共用 `Repulsion`（3×3 内等级低于施法者的可攻击目标，`Random.Next(20) < 6 + Level*3 + 施法者等级 - 目标等级` 判定，沿施法者指向目标方向推动 `1 + max(0, Level-1) + Random.Next(2)` 格，被推玩家检测安全区并回绑复活点后按 `GetDamage(0)` 结算无防御攻击；怪物按 `Info.CanPush` 拦截，至少推动一个目标才 `LevelMagic`）；**诱惑之光(33)** +500ms 结算 `ElectricShock`（门槛 `Random.Next(4 - Level) == 0`（失败时 50% 仍训练）→ 自宠物/50% 麻痹 `ShockTime = now + (Level*5+10)*1000` → `Level + 2` 与 `Info.CanTame` 门槛 → `MaxBossTames` Boss 上限 → `Random.Next(Level+20+Level*5) > 目标等级+10` → `MaxPets` 宠物上限 `Level + 2` → `Random.Next(rate) == 0` 驯服；成功后旧主人宠物血量降为 10%，野生怪解除刷怪点归属并扣减存活名额，转为施法者宠物 `MaxPetLevel = 1 + Level*2` 并广播血量）——`MonsterInfo` 新增数据库 `可推动/可驯服/是Boss` 三列；**分身术(48)** 已有存活分身时 +500ms 让其 `Die()`（不训练、不生成），否则 `LevelMagic` 后按真实怪物表 `分身` 创建 0 级宠物并 +500ms 生成在朝向前一格（不可走时落回施法者位置），`NoPets` 地图只提示「无法在此地图召唤宠物。」 |
| 40 | **战士(1-17)/刺客(91-107)/弓手(121-141)技能全量对齐 + 武器技能接入普攻**：`attempt_cast` 新增约 30 个显式分支——战士（护体神盾/狂暴/怒火/金刚不坏/困魔咒/狮吼功/逐日剑法/野蛮冲撞/狂风斩）、刺客（急速/轻身/天霜剑/移形换位/月光/暗影/陷阱/施毒剑/新月斩/血凤击/猫舌/瞬步）、弓手（直刺/双重/吸血/施毒/致残/喷火/爆炸陷阱/延时爆炸/集中/元素箭/元素屏障/束缚箭/召唤/石陷阱/万兽朝宗/后撤），延时结算统一在 `complete_warrior_magic`；`process_spell_objects` 补齐 `Trap` 存在判定与 `ExplosiveTrap` 触发爆炸；`spell_toggle` 处理 `C.SpellToggle(69)`（刺杀/半月/弧月/双刀/双龙斩/烈火/反击/战斗模式）。**普攻接入** `world::player_attack`：按 C# `HumanObject.Attack` 解析 `Attack.spell`（开关/蓝量/攻杀自动开启/隐身月光·暗影加成），并结算 `FatalSword/MPEater/Hemorrhage` 被动与 `Slaying/DoubleSlash/Thrusting/HalfMoon/CrossHalfMoon/TwinDrakeBlade/FlamingSword` 修正及剑术范围清扫；`derived_stats` 补 `RefreshSkills`（剑术/攻杀/精神力战法 命中与攻击加成）；新增 11 个服务端协议（`S.SpellToggle` 138、冲刺/后撤/瞬步 150-153/209-212、`S.RemoveDelayedExplosion` 218、`S.SetBindingShot` 222）；SDL3 客户端追踪 `SpellToggle` 并在攻击时按原版优先级填入 `Attack.Spell`；同日续作补齐剩余 5 项——`FastMove(54)` 显式空处理（`cast=false`）、`BattleCry(153)` 5×5 战吼（按技能等级阈值 90/70/50/30 掷 100，`MonsterInfo.CoolEye/反隐==100` 免疫，命中锁定目标并清零 `OperateTime`）、`Portal(152)` 双门配对（`duration=30+Level*30`、`passthrough=Level*2-1`，踩门传送并扣减次数，到期联动销毁配对门）、`Focus(121)` 远程命中翻倍概率与 `Meditation(126)` 命中收集元素（含 `Concentration` 加成、首用元素惰性建表修复）；`CounterAttack` 被击反击接入近战/法术/怪物普攻受击（`GetAttackPower` 暴击翻倍、`GetDamage`、反向 1 格 `Next(10)<=Level+6`、`AttackTime` 后 AC 伤害并 `LevelMagic`）；远程普攻补 `CanFly` 目标校验与未命中 `DamageIndicator{Miss}`；续二把远程普攻改为 C# 延时弹道两段式——`GetRangeAttackPower`/`ApplyArcherState`/命中率掷骰（Focus ×2）后，命中排 `distance*50+550ms` 的 `DelayedType.Damage`（`ACAgility` + damageWeapon=true，由 `CompleteAttack` 结算：`FatalSword` 转 Agility、命中训练剑术并扣武器持久），未命中排 `DelayedType.DamageIndicator` 延时 Miss 飘字；续三把近战普攻也改为同一两段式——`player_attack` 命中即排 +300ms 的 `WeaponDamage`（近战/远程共用 `CompleteAttack` 结算：扣血/护甲/暴击、死亡掉落经验、训练剑术、扣武器持久、收集元素球与 PvP 反击），被动与剑术范围清扫保持即时生效；续四实现挖矿（Mining）分支——`spell=None` 打矿墙走 C# `Mining:` 标签（鹤嘴锄 `CanMine`、`MINE`/`MINEZONE` 矿区、`StonesLeft` 递减与 `SpotRegenRate` 再生、`HitRate+准确*10` 碎屑 Rubble 判定、`DelayedType.Mine` +400ms 广播 `S.MapEffect(141){Mine=12}`、矿石 slot 段产出入包、`DamageItem(5+rand(15))` 扣武器持久）；续五补齐 `MineRatePercent`（C# `Stat=103`）挖矿产出加成——`Items."属性_挖矿速度%"` 列入 `ItemInfo`、Buff `stats[103]` 与装备聚合进 `CharacterDerived.mine_rate_percent`，挖矿产出掷骰改为 `DropRate + Stats[Stat.MineRatePercent]` 真实值；续六补齐 `BattleCry` 怪物目标锁定——`Monster.forced_target_session`（C# `MonsterObject.Target`），战吼命中写入施法者会话，AI 按 `Process:1325-1326` 校验（换图/`IsAttackTarget` 失效/超 `DataRange(16)` 清除，否则无视视野持续追击）；续七补齐 `Mines.ini` 自定义矿区配置读取（`Settings.LoadMines` 对齐：节 `Mine{i}` 以 `SpotRegenRate!=255` 为判据、产出段 `D{j}-MinSlot!=255` 终止、缺键回退 C# 构造默认，文件缺失回退两套默认矿区）；续七接入 `Mines.ini` 自定义矿区读取（`Settings.LoadMines` 对齐），续八补齐弓手召唤兽 `AliveTime` 到期/主人超 15 格自毁与同名 `Recall`（`PetRecall(target)` 传送目标位置）；续九补齐客户端武器技能开关 UI（`GameScene.UseMagic` 对齐：被动剑术点击无动作、切换型本地翻转+提示+1s 节流发 `C.SpellToggle`、激活型 MP 检查+500ms 节流，技能栏开关角标）；续十补齐掉落归属/组队经验/掉落过期（`ItemObject.Owner` 60 秒归属拾取校验含同组豁免、`ReduceExp` 等级差衰减与 `partyExpRate{1.0..2.2}` 按 `DataRange(16)` 内等级比例分摊、地面掉落 30 分钟/死亡掉落 120 分钟超时删除）；续十一补齐药品/卷轴按 `ItemType` Shape 分发；续十二补齐技能修炼倍率 `SkillGainMultiplier(107)`（基础 1、佩戴 `特殊_技能` 物品置 3、行会 `BuffType.Skill` Buff 累加，`LevelMagic` 满级 255×倍率 unchecked 回绕）与行会战 war 判定（`C.GuildWarReturn(86)`/`S.GuildRequestWar(175)` 会长扣 3000 金币宣战 180 分钟、GM `@STARTWAR`、PK 结算对在战/FIGHT 地图击杀豁免并提示「你受法律保护。」、world tick 到期结算广播）（普通药入 `PotHealthAmount` 缓冲由 `ProcessRegen` 平滑消耗、太阳水立即恢复、混合 Buff/经验卷/掉落卷 Buff、随机逃生/回城/随机传送卷经 `PendingTeleport` 传送、修理油/战神油 `S.ItemRepaired`、复活卷原地复活、彩票金币奖励）；续十三补齐 PK 收尾——宠物打玩家 AI（`pet_player_target`：主人链 + 主人 AMode + 安全区，宠物击杀不走 PK 结算）、行会敌对（ENEMY_GUILD）接入行会战判定、祝福油 `TryLuckWeapon`（诅咒/幸运/无效果三选一、+7/-10 上限、失败不消耗、成功发 `S.RefreshItem`）、PK 击杀 1/4 概率武器诅咒与装备 `AddedStats` 全键聚合（`UserItemView.added_stats` 按 C# version>84 序列化，持久化第 10 列向后兼容） |

详细设计见 [DOC/ARCHITECTURE.md](DOC/ARCHITECTURE.md)、[DOC/PROTOCOL.md](DOC/PROTOCOL.md)、[DOC/GAMEPLAY.md](DOC/GAMEPLAY.md)；对照原版 C# 服务端/客户端的已完成与未完成矩阵见 [DOC/PARITY_AUDIT.md](DOC/PARITY_AUDIT.md)。
本轮 NPC/商店与登录选角工作交接见 [DOC/HANDOFF_NPC.md](DOC/HANDOFF_NPC.md)。

## 操作说明

- 移动：鼠标左键按住行走、鼠标右键按住奔跑（人物朝光标方向 8 方向移动；界面点击不会触发移动）
- 普通攻击：空格；点击怪物锁定目标后连续攻击（远距自动寻路靠近，目标死亡/离开范围自动解除），服务端 540ms 攻击冷却
- 交互：点击 NPC 对话，点击地面物品/金币拾取
- 面板快捷键：`B` 背包、`C` 人物、`N` 技能页、`F12`/`O` 设置、`R` 技能栏、`H` 帮助、`F` 好友、`P` 组队、`L` 婚姻、`G` 行会、`T` 师徒、`V` 大地图、`M` 邮件（原版大地图为 `B`，本客户端 `B` 已用于背包）；`Esc` 逐层关闭最上层窗口
- 攻击/宠物模式：`Ctrl + H` 按 和平→队伍→公会→敌对公会→红名/棕名→攻击所有 循环切换（300ms 节流），`Ctrl + A` 按 攻击并移动→不攻击→不移动→不攻击也不移动→集中主人目标 循环切换（500ms 节流），原版默认键位，回包提示写入聊天栏
- 死亡/复活：死亡后播放 Die→Dead 动画，动画结束弹出「你已经死亡，是否要在城镇复活？」确认框（Yes 发出回城复活，红名进 PK 监狱）；道士复生术就绪时弹出「你想要复活吗？」确认框（Yes 原地半血复活）；死亡期间无法移动、攻击或施法
- 聊天命令：`@createguild` 申请创建行会；`@allowtrade` 切换是否允许他人向自己发起交易；小地图底栏邮件/大地图按钮与主菜单也可打开邮件/大地图/帮助/社交面板
- 交易：与目标玩家相邻 1 格且互相面对，点击聊天控制条的交易按钮发起；对方在确认框同意后弹出双方交易窗口：左键选中背包物品再点自己交易栏格子放入（右键背包物品也可直接放入首个空格），右键交易栏物品取回，点击金币标签输入要放入的金币数；点确认按钮锁定（再点解锁），双方锁定后自动校验并交换物品与金币；关闭按钮或 `Esc` 取消并归还物品金币（背包满时邮件退回）；对方断线、离开范围或不再面对时自动取消
- 大地图：左键在当前地图自动寻路（A*，逐格走并在地图显示路径点）；右键坐标传送需佩戴传送戒指（服务端校验可走格与 1 秒冷却），任意手动移动会中断自动寻路
- 背包：`B` 键开关；背包内可使用、装备、丢弃；装备栏可卸下
- PK（服务端已按 C# 对齐，客户端已接入模式切换与死亡/复活交互）：默认和平模式不可攻击其他玩家；`C.ChangeAMode` 六模式（Peace/Group/Guild/EnemyGuild/RedBrown/All），客户端 `Ctrl + H` 按原版顺序循环切换（300ms 节流）、`Ctrl + A` 循环宠物模式（Both/MoveOnly/AttackOnly/None/FocusMasterTarget，500ms 节流），服务端 `S.ChangeAMode`/`S.ChangePMode` 回包写原版模式提示；安全区与 `NOFIGHT` 地图禁止战斗；击杀玩家 +100 PK 点（每 12 秒衰减 1 点），PK≥200 为红名并会被守卫攻击；死亡后按普通或红名规则掉落，回城复活发 `C.TownRevive`，红名会被送往 `[PKTown]` 地图 3 的 `(848,677)`。客户端收到 `S.Death` 后播放 Die→Dead 动画，动画结束弹出原版「你已经死亡，是否要在城镇复活？」确认框（Yes 发 `C.TownRevive`），死亡期间禁止移动/攻击/施法；`S.Revived`/`S.ObjectRevived` 恢复站立或播放 Revive 动作与 `Magic2/1220` 复活光效/音效；道士复生术到达时弹出「你想要复活吗？」确认框（Yes 发 `C.AcceptReincarnation`，`S.CancelReincarnation` 关闭）；`S.ColourChanged`/`S.ObjectColourChanged` 更新名字颜色，`S.ObjectHidden` 按原版 0.5 不透明度绘制隐身对象，服务端视野同步时补发 `S.ObjectColourChanged` 保证红名玩家进入视野即正确着色
- 技能：数字键 `1`–`8` 施放；技能栏 `F1`–`F8`（第二栏默认 `Ctrl+F1`–`F8`，可在设置中切换为按住 `~` + `F1`–`F8`）
- 系统设置：主界面设置按钮或 `F12` / `O`（技能模式、技能栏/特效/掉落名/角色名/HP 文本开关、音量条、窗口缩放）
- 配置文件：启动读取当前工作目录的 `Mir2Config.ini`（与 C# `Client/Settings.cs` 同名同键）；`[Graphics] DoorAnimation`（默认 `False` 不播开门动画）、`[Sound] Volume/Music`、`[Game] SkillMode/SkillBar/Effect/DropView/NameView/HPMPView/TransparentChat/NewMove/UIScalePercent`、`[Filter] Filter*Chat` 生效；`[Game] AccountID/Password` 非空且在原版长度规则内时，握手成功后自动登录；`[Network] UseConfig=True` 时命令行未显式给的 `--host/--port` 取 `IPAddress/Port`（命令行优先）。切换窗口缩放立即保存，退出时保存可写项；注释、未知键与账号密码/Network 只读项原样保留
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

- 客户端配置：`Mir2Config.ini`（当前工作目录；与 C# `Client/Settings.cs` 同名同键，发布脚本从原版客户端目录复制模板）。见「操作说明 → 配置文件」；`AccountID/Password` 与 `[Network]` 只读不写回，注释/未知键/BOM/CRLF 原样保留

## 已知边界

- 登录、选人界面、游戏内地图、NPC、怪物、尸体、地面物品/金币以及玩家自己与其他玩家的纸娃娃均使用原版 `.Lib` 帧与动画；音效已按原版 `SoundList.lst` + `.wav` 接入（脚步/挥砍/受击/拾取/死亡/施法及服务端 `PlaySound`）；施法动作与施法瞬间特效已按 C# `PlayerObject` 施法分支接入 `Magic`/`Magic2`/`Magic3`（含地图格特效、延迟与方向偏移），但施法后的常驻状态光效（魔法盾、元素屏障、护盾等重复播放特效）与投掷物飞行轨迹尚未接入；骑乘/垂钓/弓箭专属动作段尚未接入，刺客/弓手专属图库稀疏缺号时回退到普通 `CArmour`。
- 技能脚本按 Spell 值分类的纵切实现；召唤兽无独立技能。
- 装备专属效果依赖名称关键词与属性列，未覆盖完整 Crystal 装备特效表。
- NPC 基础对话、商品购买/数量框、出售、普通/特殊修理、买回、输入页（`NPCRequestInput`/`NPCConfirmInput`）、`[MONSTER/NPC/ITEM]` 富链接悬浮提示与 `@STORAGE` 仓库已按原版接通；尚未支持 `#INSERT/#INCLUDE`、Lua、任务系统、限购补货、合成/精炼/觉醒/寄售/任务等特殊页和全部脚本变量/复杂指令。
- 刷怪点按 C# `MapRespawn` 全量生成并逐点计时补刷；`ROUTE[...]` 巡逻路线行走（含路线点停留延时、8 方向逐格靠近）、`TICKS(n)` 全局波次补刷（`Envir/SpawnTick.txt` 玩家数倍率）与 `SAVETIME` 跨重启进度（`Configs/RespawnSaves.txt`）均已接入；进图/换图/移动按 `Globals.DataRange`（±16 格）增量同步怪物/NPC/掉落/其他玩家并移除视野外对象；怪物稀有度（`Configs/MonsterRarity.ini`）与 `SpawnMultiplier` 已生效。非实体事件包（移动/受击等）仍广播给同图全部玩家，客户端忽略未知 object_id；当前 MapInfo 数据未配置 `TICKS`/`SAVETIME` 刷怪点（功能由测试覆盖）。
- 多地图通过「活动世界切换」保存状态，单线程事件下可用，不是按地图并行锁的架构。
- 玩家交易已覆盖面对面 1 格发起、10 格交易栏、金币、锁定交换、取消/断线与背包满邮件退回；`C.ChangeTrade` 仅由 `@allowtrade` 聊天命令驱动，尚未提供图形开关；交易栏内左键点选换位、同模板未满堆叠合并已在客户端接入（`C.MoveItem`/`C.MergeItem`），并镜像 `S.MoveItem`/`S.MergeItem` 回包。
- 背包与交易栏格子操作按 C# `PlayerObject` 实现（定长 86 格、交换、合并、拆分、整理、全量刷新、丢弃）；穿戴/卸下已按 C# 对齐 `EquipItem`/`RemoveItem`、`S.RefreshItem`、腕力/负重、鉴定、装备绑定、诅咒与神水解锁及 `BindMode` 保护；客户端以点选格子实现移动/合并/拆分/整理/丢弃并消费 `MoveItem/MergeItem/SplitItem/SplitItem1/InventoryRefresh/UseItem` 回包，真·拖拽悬停图标、`HeroInventory`/`Fishing`/`Refine` 网格与 `EquipSlotItem` 未实现。玩家存档向后兼容旧紧凑背包格式。
- 学习技能与物品使用前置校验在服务端按 C# 对齐（`IsHeroBook` 前置拦截、`CanUseItem` 性别/职业/需要条件与真实中文文案、技能书不查重并回 `S.UseItem`、`GIVESKILL`/`REMOVESKILL`/`CHANGECLASS`、`MagicClassRules` 与 `S.RemoveMagic`）；其他物品使用（药品/卷轴等）仍为旧纵切实现，未统一 `S.UseItem` 回包与 `CanUseItem` 全量校验；GM `@DELSKILL` 与英雄系统未实现。
- 攻击模式、PK 与死亡复活在服务端按 C# 对齐（六分支目标判定、玩家近战伤害、PK 点/棕黄红名/12 秒衰减、安全区与 `NOFIGHT`、`DeathDrop`/`RedDeathDrop`、`TownRevive` 与红名监狱及 `DontDeathdrop`/`BreakOnDeath`/`WeddingRing` 保护）；客户端已接入 `Ctrl + H` 攻击模式、`Ctrl + A` 宠物模式循环切换与提示、死亡 DiedTip 城镇复活确认、复生术接受/取消确认、名字颜色与隐身半透明渲染（帮助页同步列出快捷键）；行会敌对/宠物模式 AI 与武器诅咒/祝福油数值机制已按 C# 对齐（续十三）；租赁/封印保护与组队拾取分配仍未实现。
- 客户端设置：`Mir2Config.ini` 已按 C# `Client/Settings.cs` 读写本客户端已实现的键（开门动画、音量、游戏开关、聊天过滤、窗口缩放、账号自动填充/自动登录、`[Network] UseConfig`）；`KeyboardLayoutDialog`、GraphicsDialog 完整分页（全屏/ScaleMode/文字后端/后处理）、辅助设置（自动吃药/拾取/回收）与 `AssistWinForm` 对应项未实现，配置文件里这些键保持原样不读写。
