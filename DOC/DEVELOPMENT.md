# 开发说明

## 环境

- Rust 稳定版，edition 2021。
- 依赖见各 crate 的 `Cargo.toml`：`rusqlite`（bundled）、`eframe`/`egui` 0.31.1。
- 中文字体依赖系统 `msyh.ttc`（由 `common/src/ui.rs` 加载）。

## 构建与验证

```bash
cargo build --workspace
cargo test  --workspace -- --nocapture
```

当前结果：`cargo build --workspace` 无警告通过；`cargo test --workspace` 共 16 项测试全部通过。

## 开发路线（已完成）

1. 服务端窗口加载数据 + 客户端登录进游戏
2. 怪物 / NPC 与战斗链路
3. 技能、装备与物品掉落
4. 技能 / 装备 / 掉落的专属效果
5. NPC 脚本引擎与多地图切换

每阶段都遵循“协议 → 数据 → 服务端 → 客户端 → 测试”的纵切顺序，并通过真实 TCP 端到端测试验证。

## 关键实现注意点

- **SQLite TEXT 数字列**：`GameData.db` 的 Items「分类」「品级」列是 TEXT 存数字，`db_i64` 必须增加字符串 parse 分支，否则读到 0。
- **地图版本**：`.map` 文件存在 v0/v1/v6/v7 多种布局，解析时按版本分支处理格子 flag。
- **Windows nonblocking**：`TcpListener::try_clone()` 不继承 nonblocking，监听线程内需再次 `set_nonblocking(true)`，否则 `stop()` 的 `join()` 会卡住。
- **Rust 借用冲突**：涉及 `guard.accounts` 与 `guard.world` 的逻辑统一采用“先计算快照、后写入”的模式，必要时提前 clone。
- **端到端测试收包**：进图会收到大量世界包，新增包类型的接收循环必须容忍所有可能穿插的包（`NewItemInfo`、`GainedItem`、`NewMagic`、`EquipResult`、`ObjectItem`、`MagicCast`、`ObjectMagic`、`GainExperience`、`CharacterStats` 等），并把循环上限设得足够大。

## 当前边界与后续方向

- 客户端对象用色块绘制，未接入原版美术/动画/音效。
- 召唤兽是简化 Monster 对象，无独立技能；装备特效靠名称关键词与属性列。
- NPC 脚本仅覆盖常见对话/条件/动作子集，未支持 `#INSERT/#INCLUDE`、Lua、任务系统、脚本变量与复杂商店规则。
- 多地图用活动世界切换实现，单线程事件下可保持状态；若要并发需要按地图拆分锁。
- 账号库为演示用文本文件，未做安全加固与分布式存储。

## Git 与远程

- 远程仓库名：`gitea149`
- 远程地址：`ssh://git@192.168.100.149:222/djian22/RustMir2.git`
- 首次推送：`git push -u gitea149 master`
