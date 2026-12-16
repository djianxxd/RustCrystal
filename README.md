# RustCrystal

用 Rust 重写经典《传奇 2》C# 服务端（Crystal）与客户端的纵切实现。项目从原始数据文件读取配置与游戏数据，复刻登录选人、地图、战斗、技能、装备、掉落、NPC 脚本与地图切换等核心链路。服务端保留 egui 管理窗口；客户端已改为 SDL3，登录/选人界面、游戏内地图、NPC、怪物、尸体、地面物品与玩家纸娃娃均直接读取 C# 原版 `.Lib` 图库与动画帧。

> 当前状态：可运行纵切版本。`cargo build --workspace` 无警告通过，`cargo test --workspace` 共 78 项测试全部通过（client 51、common 21、server 6）。

## 目录结构

```
rustcrystal/
├── Cargo.toml            # workspace 定义（common / server / client）
├── common/               # 共享库：协议、数据加载、Lib 图库、怪物枚举、NPC 脚本
│   └── src/{lib,data,library,monster,protocol,scripts,ui}.rs
├── server/               # 服务端：egui 管理窗口 + TCP 服务 + 世界逻辑
│   └── src/{main,state,net,world,items,npc,social,mapinfo}.rs
├── client/               # SDL3 客户端：登录/选人/游戏画面 + 原版资源纹理
│   ├── src/{main,ui,gfx}.rs
│   └── native/           # Windows MSVC 链接用 SDL3.lib 与运行用 SDL3.dll
├── scripts/              # 发布脚本
│   └── build-dist.ps1    # 构建 release 并组装 dist/client 与 dist/server
├── dist/                 # 分离后的发布目录（由脚本生成）
│   ├── client/           # exe + SDL3.dll + Data/Fonts/Map/Sound
│   └── server/           # exe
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
cargo test  --workspace -- --nocapture
```

### 生成分离的发布目录

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-dist.ps1
```

脚本会构建 release 版本，并把客户端与服务端分别放到 `dist/client` 与 `dist/server`。客户端目录包含 `rustcrystal-client.exe`、`SDL3.dll`，以及从 C# 原版复制的 `Data/ChrSel.Lib`、`Data/Title.Lib`、`Data/Prguse*.Lib`、界面图库（`Items.Lib`、`StateItem.Lib`、`MagIcon.Lib`、`MagIcon2.Lib`、`MMap.Lib`、`UI_32bit.Lib`，优先取自完整的 `Build/ClientData/Data`）、`Data/Map/WemadeMir2` 地图图块库（`Tiles`、`Smtiles`、`Objects*`，优先取自完整的 `Build/ClientData/Data/Map/WemadeMir2`）、实体图库（`DNItems.Lib`、`Dragon.Lib` 与 `Monster/`、`NPC/`、`Flag/`、`Gate/`、`Siege/`、`Pet/`）、玩家纸娃娃图库（`CArmour/`、`CHair/`、`CWeapon/`、`CWeaponEffect/`、`CHumEffect/` 为必需，`AArmour/`、`ARArmour/`、`AHair/`、`ARHair/`、`AWeapon/`、`ARWeapon/` 按目录可用则复制）、`Map/*.map`、`Sound/*` 和 `Fonts/simhei.ttf`；服务端目录包含 `rustcrystal-server.exe`、`data/accounts.txt`，以及从原版服务端复制的 `Configs/`、`Envir/GameData.db`、`Envir/MapInfo.txt`、`Envir/NPCs/*.txt` 和客户端已有的 `.map`，可直接独立加载 NPC 脚本。若原版服务端目录不在默认位置，可用 `-ServerRoot` 指定。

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
服务端默认允许进游戏且不校验客户端版本；首次登录会自动建号（演示用途），账号保存在 `data/accounts.txt`。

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

详细设计见 [DOC/ARCHITECTURE.md](DOC/ARCHITECTURE.md)、[DOC/PROTOCOL.md](DOC/PROTOCOL.md)、[DOC/GAMEPLAY.md](DOC/GAMEPLAY.md)。

## 操作说明

- 移动：鼠标左键按住行走、鼠标右键按住奔跑（人物朝光标方向 8 方向移动；界面点击不会触发移动）
- 普通攻击：空格；点击怪物锁定目标后连续攻击（远距自动寻路靠近，目标死亡/离开范围自动解除），服务端 540ms 攻击冷却
- 交互：点击 NPC 对话，点击地面物品/金币拾取
- 面板快捷键：`B` 背包、`C` 人物、`N` 技能页、`F12`/`O` 设置、`R` 技能栏、`H` 帮助、`F` 好友、`P` 组队、`L` 婚姻、`G` 行会、`T` 师徒、`V` 大地图、`M` 邮件（原版大地图为 `B`，本客户端 `B` 已用于背包）；`Esc` 逐层关闭最上层窗口
- 聊天命令：`@createguild` 申请创建行会；小地图底栏邮件/大地图按钮与主菜单也可打开邮件/大地图/帮助/社交面板
- 大地图：左键在当前地图自动寻路（A*，逐格走并在地图显示路径点）；右键坐标传送需佩戴传送戒指（服务端校验可走格与 1 秒冷却），任意手动移动会中断自动寻路
- 背包：`B` 键开关；背包内可使用、装备、丢弃；装备栏可卸下
- 技能：数字键 `1`–`8` 施放；技能栏 `F1`–`F8`（第二栏默认 `Ctrl+F1`–`F8`，可在设置中切换为按住 `~` + `F1`–`F8`）
- 系统设置：主界面设置按钮或 `F12` / `O`（技能模式、技能栏/特效/掉落名/角色名/HP 文本开关、音量条、窗口缩放）
- 主菜单：主界面菜单按钮（退出游戏 / 登出）
- NPC 对话：点击 `<文字/@KEY>` 按钮跳转脚本页，`@exit` 关闭

## 数据来源

- `Configs/Setup.ini`：监听地址、端口等配置
- `Envir/GameData.db`：物品、怪物、技能、NPC 表（只读）。服务端读取后经 `C.RequestGameData` / `S.GameData` 批量下发给客户端，客户端加载为本地怪物/物品数据表；`Envir/MapInfo.txt` 的 `RESPAWN(...)` 刷怪点按当前地图一并下发。客户端内按 `D` 打开「服务端下发数据」窗口可浏览怪物/物品/刷怪点三张表，物品提示显示服务端下发的真实攻防属性，怪物名字旁显示下发等级，小地图与大地图用橙点标出当前地图刷怪点
- `Envir/MapInfo.txt`：地图索引与 `RESPAWN(...)` 刷怪点
- `Envir/Drops/<怪物名>.txt`：怪物掉落概率表
- `Envir/NPCs/**/*.txt`：NPC 脚本文档
- `Maps/*.map`：地图格子数据，支持 v0/v1/v6/v7
- 客户端资源：`Data/ChrSel.Lib`、`Data/Title.Lib`、`Data/Prguse*.Lib`、界面图库 `Data/Items.Lib`、`Data/StateItem.Lib`、`Data/MagIcon.Lib`、`Data/MagIcon2.Lib`、`Data/MMap.Lib`、`Data/UI_32bit.Lib`、`Data/Monster/*.Lib`、`Data/NPC/*.Lib`、`Data/DNItems.Lib`（以及 `Flag/Gate/Siege/Pet/Dragon.Lib`）、纸娃娃图库 `Data/CArmour/`、`Data/CHair/`、`Data/CWeapon/`、`Data/CWeaponEffect/`、`Data/CHumEffect/`（以及 `AArmour/ARArmour/AHair/ARHair/AWeapon/ARWeapon`）、`Data/Map/WemadeMir2/`、`Sound/`、`Fonts/simhei.ttf`，全部取自 C# 客户端数据目录（`Build/ClientData`）并复制到 `dist/client`

## 已知边界

- 登录、选人界面、游戏内地图、NPC、怪物、尸体、地面物品/金币以及玩家自己与其他玩家的纸娃娃均使用原版 `.Lib` 帧与动画；音效已按原版 `SoundList.lst` + `.wav` 接入（脚步/挥砍/受击/拾取/死亡及服务端 `PlaySound`），骑乘/垂钓/弓箭专属动作段尚未接入，刺客/弓手专属图库稀疏缺号时回退到普通 `CArmour`。
- 技能脚本按 Spell 值分类的纵切实现；召唤兽无独立技能。
- 装备专属效果依赖名称关键词与属性列，未覆盖完整 Crystal 装备特效表。
- NPC 脚本未支持 `#INSERT/#INCLUDE`、Lua、任务系统、脚本变量与复杂商店规则。
- 多地图通过「活动世界切换」保存状态，单线程事件下可用，不是按地图并行锁的架构。
