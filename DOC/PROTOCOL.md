# 协议说明

RustCrystal 沿用 Crystal 的二进制包格式，并在必要处补充 Rust 扩展包。所有定义集中在 `common/src/protocol.rs`。

## 帧格式

```
[u16 length][i16 packet id][body ...]
```

- `length` = `2 (id) + body.len()`。
- 字符串：UTF-8，`.NET BinaryWriter` 风格长度前缀（7-bit encoded length）。
- 数值为小端序。`PacketWriter` / `PacketReader` 提供 `u8/u16/u32/u64/i8/i16/i32/i64/f32/string` 等读写。

## 客户端 → 服务端包（节选）

| ID | 包 | 说明 |
| --- | --- | --- |
| — | `ClientVersion` | 握手/版本校验（演示中服务端不校验） |
| — | `Login` | 账号密码登录，首次登录自动建号 |
| — | `NewCharacter` | 建角色 |
| — | `StartGame` | 选人后进入游戏 |
| — | `Walk` / `Run` | 移动 |
| 18 / 19 | `EquipItem` / `RemoveItem` | 穿戴 / 卸下装备 |
| 22 / 23 | `UseItem` / `DropItem` | 使用消耗品 / 丢弃 |
| 35 | `PickUp` | Rust 扩展为带 `object_id`，拾取地面物或金币 |
| 47 | `Attack` | 普通攻击（方向 + 法术位） |
| 50 | `CallNpc` | 触发 NPC 脚本页，`key` 为 `@KEY` |
| 58 | `Magic` | 释放技能（spell / direction / target_id） |

## 服务端 → 客户端包（节选）

| ID | 包 | 说明 |
| --- | --- | --- |
| — | `MapInformation` | 地图信息（文件、标题、亮度等） |
| 98 | `MapChanged` | Rust 扩展：地图信息 + 坐标/朝向，换图时下发 |
| — | `UserInformation` / `UserLocation` | 角色属性与位置 |
| 32 / 66 / 79 | `NewItemInfo` / `GainedItem` / `DeleteItem` | 物品定义、获得、删除 |
| 24 | `ObjectPlayer` | 玩家对象（含外观字段：性别/发型/武器/武器发光/衣服/翅膀及 C# 完整字段布局） |
| 38 | `EquipResult` | 装备结果 |
| 56 | `PlayerUpdate` | Rust 扩展：玩家外观变化（object_id、武器/武器发光/衣服/翅膀） |
| 199 | `EquippedItem` | Rust 扩展：进图/切换时同步装备槽完整物品视图（含 shape/effect） |
| 64 | `ObjectItem` | 地面掉落物 |
| 71 / 92 | `ObjectMonster` / `ObjectNpc` | 怪物 / NPC 对象 |
| 72 / 73 / 74 / 75 | `ObjectAttack` / `Struck` / `ObjectStruck` / `DamageIndicator` | 攻击与受击表现 |
| 77 / 80 / 81 / 85 | `HealthChanged` / `Death` / `ObjectDied` / `GainExperience` | 血量、死亡、经验 |
| 93 | `NPCResponse` | Rust 扩展为 `lines: Vec<String>`，承载脚本文本与按钮 |
| 117 | `NewMagic` | 学会技能 |
| 122 / 123 | `MagicCast` / `ObjectMagic` | 技能释放特效 |
| 124 | `CharacterStats` | Rust 扩展：装备汇总属性、幸运、暴击、吸血、金币 |
| 125 / 126 | `GainGold` / `ObjectGold` | Rust 扩展：金币变动与地面金币堆 |
| 127 | `StatusEffect` | Rust 扩展：Buff / Debuff 图标与持续时间 |
| 139 / 143 | `ObjectHealth` / `ObjectRangeAttack` | 怪物血量百分比 / 远程攻击动画 |
| 268 | `PlaySound` | C# 原版：服务端触发音效（`sound: i32`，NPC 脚本 `PLAYSOUND`） |
| 157 / 269 | `RequestGameData` / `GameData` | Rust 扩展：客户端请求服务端下发它从 GameData.db 读取的怪物/物品定义与指定地图刷怪点；`GameData` 按 `kind`（0 怪物 / 1 物品 / 2 刷怪点）分批下发，客户端合并进本地表 |

> 标注为 Rust 扩展的包字段顺序与 C# 原版不完全一致，仅在本项目的服务端/客户端之间使用。

## `NpcResponse` 按钮约定

NPC 脚本文本中的 `<文字/@KEY>` 由客户端解析为按钮，点击后发送 `CallNpc { key: "@KEY" }`。`@exit` 用于关闭对话窗口；`[TRADE]` 商店生成 `@buy:N` 购买按钮。

## 测试覆盖

`server_packets_roundtrip`、`client_packets_roundtrip`、`combat_packets_roundtrip`、`item_and_magic_packets_roundtrip`、`special_effect_packets_roundtrip`、`map_changed_roundtrip`、`play_sound_packet_roundtrip`、`game_data_packets_roundtrip` 等测试通过 encode → decode 回环验证字段顺序与边界值。服务端 `request_game_data_sends_database_monsters_items_and_map_spawns` 用真实 GameData.db 验证下发数量与刷怪点归属，客户端 `client_loads_server_game_data_into_local_tables` 验证批次合并与刷新语义。
