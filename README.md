# RustCrystal

用 Rust 重写经典《传奇 2》C# 服务端（Crystal）与客户端的纵切实现。项目从原始数据 file 读取配置与游戏数据，复刻登录选人、地图、战斗、技能、装备、掉落、NPC 脚本与地图切换等核心链路，UI 使用 `eframe/egui`。

> 当前状态：可运行纵切版本。`cargo build --workspace` 无警告通过，`cargo test --workspace` 共 16 项测试全部通过。

## 目录结构

```
rustcrystal/
├── Cargo.toml            # workspace 定义（common / server / client）
├── common/               # 共享库：协议、数据加载、NPC 脚本、字体工具
│   └── src/{lib,data,protocol,scripts,ui}.rs
├── server/               # 服务端：egui 管理窗口 + TCP 服务 + 世界逻辑
│   └── src/{main,state,net,world,items,npc}.rs
├── client/               # 客户端：egui 登录/选人/游戏画面
│   └── src/main.rs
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

```bash
cargo run -p rustcrystal-client -- \
  --host 127.0.0.1 \
  --port 7000 \
  --maps F:/code/Mir2/Crystal/Build/Server/Release/Maps
```

客户端依次进入连接/握手、登录、选人、游戏画面。地图格子的绘制依赖 `--maps` 指向的 `.map` 文件。

## 已实现功能

| 阶段 | 内容 |
| --- | --- |
| 1 | 服务端窗口加载真实数据、协议帧格式、登录/建号/选人/进游戏、地图绘制与移动聊天 |
| 2 | 怪物/NPC 刷新、怪物 AI、攻击/受击/伤害/死亡/经验 |
| 3 | 背包、装备、技能、掉落、拾取、用药、技能释放 |
| 4 | 技能专属效果（治疗/群疗/增益/减益/传送/召唤/范围）、装备专属属性、金币掉落、幸运加成 |
| 5 | NPC 脚本引擎（对话/条件/动作/商店）、多地图世界与传送换图 |

详细设计见 [DOC/ARCHITECTURE.md](DOC/ARCHITECTURE.md)、[DOC/PROTOCOL.md](DOC/PROTOCOL.md)、[DOC/GAMEPLAY.md](DOC/GAMEPLAY.md)。

## 操作说明

- 移动：方向键 / WASD
- 普通攻击：空格，或点击怪物
- 交互：点击 NPC 对话，点击地面物品/金币拾取
- 背包：`B` 键开关；背包内可使用、装备、丢弃；装备栏可卸下
- 技能：数字键 `1`–`8` 或点击技能按钮施放
- NPC 对话：点击 `<文字/@KEY>` 按钮跳转脚本页，`@exit` 关闭

## 数据来源

- `Configs/Setup.ini`：监听地址、端口等配置
- `Envir/GameData.db`：物品、怪物、技能、NPC 表（只读）
- `Envir/MapInfo.txt`：地图索引与 `RESPAWN(...)` 刷怪点
- `Envir/Drops/<怪物名>.txt`：怪物掉落概率表
- `Envir/NPCs/**/*.txt`：NPC 脚本文档
- `Maps/*.map`：地图格子数据，支持 v0/v1/v6/v7

## 已知边界

- 客户端用色块绘制对象，未接入原版美术资源与动画。
- 技能脚本按 Spell 值分类的纵切实现；召唤兽无独立技能。
- 装备专属效果依赖名称关键词与属性列，未覆盖完整 Crystal 装备特效表。
- NPC 脚本未支持 `#INSERT/#INCLUDE`、Lua、任务系统、脚本变量与复杂商店规则。
- 多地图通过「活动世界切换」保存状态，单线程事件下可用，不是按地图并行锁的架构。

## 远程仓库

```bash
git remote add gitea149 ssh://git@192.168.100.149:222/djian22/RustMir2.git
git push -u gitea149 master
```
