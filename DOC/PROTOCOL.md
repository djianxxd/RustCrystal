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
| 57 | `MagicKey` | 技能快捷栏绑定（spell / key / old_key；`key>16` 或 `old_key>16` 视为英雄技能键忽略） |
| 58 | `Magic` | 释放技能（object_id / spell / direction / target_id / x / y / spell_target_lock） |
| 108 / 109 | `AcceptReincarnation` / `CancelReincarnation` | 复生：接受原地复活 / 取消复生（均无负载） |
| 30 / 31 | `DepositTradeItem` / `RetrieveTradeItem` | 交易：把背包 `from` 槽物品放入交易栏 `to` 格 / 把交易栏 `from` 格取回背包（`to` 为目标插入位置） |
| 46 | `ChangeTrade` | 设置是否允许他人向自己发起交易（`allow`） |
| 96 / 97 / 98 / 99 / 100 | `TradeRequest` / `TradeReply` / `TradeGold` / `TradeConfirm` / `TradeCancel` | 发起交易 / 回复邀请（`accept`）/ 放入金币（`amount`）/ 锁定或解锁（`locked`）/ 取消交易 |

## 服务端 → 客户端包（节选）

| ID | 包 | 说明 |
| --- | --- | --- |
| — | `MapInformation` | 地图信息（文件、标题、亮度等） |
| 98 | `MapChanged` | Rust 扩展：地图信息 + 坐标/朝向，换图时下发 |
| — | `UserInformation` / `UserLocation` | 角色属性与位置 |
| 32 / 66 / 79 | `NewItemInfo` / `GainedItem` / `DeleteItem` | 物品定义、获得、删除 |
| 52 | `UseItem` | 物品使用结果（UniqueID + Success + Grid；成功时客户端自行把该格数量 -1 或清空，服务端不另发 `DeleteItem`） |
| 24 | `ObjectPlayer` | 玩家对象（含外观字段：性别/发型/武器/武器发光/衣服/翅膀及 C# 完整字段布局） |
| 38 / 40 / 148 | `EquipItem` / `RemoveItem` / `RefreshItem` | 穿戴/卸下结果（Grid + UniqueID + To + Success）与单个物品实例刷新（鉴定/绑定/诅咒） |
| 56 | `PlayerUpdate` | Rust 扩展：玩家外观变化（object_id、武器/武器发光/衣服/翅膀） |
| 290 | `EquippedItem` | Rust 扩展：进图/切换时同步装备槽完整物品视图（含 shape/effect） |
| 64 | `ObjectItem` | 地面掉落物 |
| 71 / 92 | `ObjectMonster` / `ObjectNpc` | 怪物 / NPC 对象 |
| 72 / 73 / 74 / 75 | `ObjectAttack` / `Struck` / `ObjectStruck` / `DamageIndicator` | 攻击与受击表现 |
| 77 / 80 / 81 / 85 | `HealthChanged` / `Death` / `ObjectDied` / `GainExperience` | 血量、死亡、经验 |
| 93 | `NPCResponse` | Rust 扩展为 `lines: Vec<String>`，承载脚本文本与按钮 |
| 117 / 118 | `NewMagic` / `RemoveMagic` | 学会技能（完整 `ClientMagic`）/ 按技能栏下标移除技能（PlaceId，改职业与 `REMOVESKILL` 清理时补发） |
| 119 / 120 / 121 | `MagicLeveled` / `Magic` / `MagicDelay` | 技能升级（object_id/spell/level/experience）/ 本人施法结果（spell/target_id/x/y/cast/level/secondary_target_ids）/ 升级后施法延迟减免通知（object_id/spell/delay） |
| 122 / 123 | `MagicCast` / `ObjectMagic` | 技能释放特效（`ObjectMagic` 广播给同图 DataRange 内其他玩家：object_id/x/y/direction/spell/target_id/target_x/target_y/cast/level/self_broadcast/secondary_target_ids） |
| 96 / 97 | `Poisoned` / `ObjectPoisoned` | 中毒状态：本人剩余中毒位掩码（`poison: u16`）/ 同图广播对象中毒（`object_id: u32, poison: u16`） |
| 124 | `ObjectEffect` | C# 原版：效果编号 + 特效类型/延迟/时间（`object_id`、`effect`、`effect_type`、`delay_time`、`time`） |
| 125 | `ObjectProjectile` | C# 原版：投射物发射（`spell`、`source`、`destination`） |
| 144 / 145 / 146 | `AddBuff` / `RemoveBuff` / `PauseBuff` | C# 原版：增益添加（`ClientBuffView`）/ 移除（`type`+`object_id`）/ 暂停（`type`+`object_id`+`paused`） |
| 149 | `ObjectSpell` | C# 原版：地面法术对象（`object_id`、`x`、`y`、`spell`、`direction`、`param`） |
| 147 | `ObjectHidden` | C# 原版：对象隐身状态变更（`object_id: u32`、`hidden: bool` 单字节） |
| 207 / 208 | `CancelReincarnation` / `RequestReincarnation` | C# 原版：复生法术取消/中断（无负载）/ 通知目标可接受复生（无负载） |
| 216 / 217 | `SetConcentration` / `SetElemental` | C# 原版：专注（`object_id`+`enabled`+`interrupted`）/ 元素属性（`object_id`+`enabled`+`casted`+`value`+`element_type`+`exp_last`） |
| 287 / 288 / 289 | `CharacterStats` / `GainGold` / `ObjectGold` | Rust 扩展（阶段 35 迁移）：装备汇总属性、幸运、暴击、吸血、金币 / 金币变动 / 地面金币堆 |
| 139 / 143 | `ObjectHealth` / `ObjectRangeAttack` | 怪物血量百分比 / 远程攻击动画 |
| 50 / 51 | `DepositTradeItem` / `RetrieveTradeItem` | 交易物品放入/取回结果（`from`、`to`、`success`） |
| 68 | `LoseGold` | 交易放入金币后从玩家身上扣除（`gold`） |
| 192 / 193 / 194 / 195 / 196 / 197 | `TradeRequest` / `TradeAccept` / `TradeGold` / `TradeItem` / `TradeConfirm` / `TradeCancel` | 交易邀请（邀请者名）/ 开始交易（对方名）/ 对方金币累计 / 对方交易栏 10 格视图 / 交易成功并关闭 / 取消（`unlock=true` 仅解锁，`false` 关闭并归还物品金币） |
| 268 | `PlaySound` | C# 原版：服务端触发音效（`sound: i32`，NPC 脚本 `PLAYSOUND`） |
| 157 / 291 | `RequestGameData` / `GameData` | Rust 扩展（阶段 35 迁移 `GameData` 至 291）：客户端请求服务端下发它从 GameData.db 读取的怪物/物品定义与指定地图刷怪点；`GameData` 按 `kind`（0 怪物 / 1 物品 / 2 刷怪点）分批下发，客户端合并进本地表 |

> 标注为 Rust 扩展的包字段顺序与 C# 原版不完全一致，仅在本项目的服务端/客户端之间使用。阶段 35 起 Rust 扩展与 C# 原版包号去重：删除旧扩展 `StatusEffect(127)`，`CharacterStats`/`GainGold`/`ObjectGold`/`EquippedItem`/`GameData` 从 124/125/126/199/269 迁移至 287–291（C# `ServerPacketIds` 最大 286）；C# 原版 124(`ObjectEffect`)、125(`ObjectProjectile`)、127(`Pushed`)、144–146(`AddBuff`/`RemoveBuff`/`PauseBuff`)、149(`ObjectSpell`)、216/217(`SetConcentration`/`SetElemental`) 不再被占用。

### Buff 负载 `ClientBuffView`（`S.AddBuff`）

逐字节对齐 `Shared/Data/ClientData.cs:575-633`：`Type u8`、`Visible bool`、`ObjectID u32`、`ExpireTime i64`、`Infinite bool`、`Paused bool`、`Stats`（`count i32` + 逐项 `Stat u8, value i32`，按 `Stat` 升序、`value==0` 不写）、`Values`（`count i32` + 逐项 `i32`）。

## `NpcResponse` 按钮约定

NPC 脚本文本中的 `<文字/@KEY>` 由客户端解析为按钮，点击后发送 `CallNpc { key: "@KEY" }`。`@exit` 用于关闭对话窗口；`[TRADE]` 商店生成 `@buy:N` 购买按钮。

## 测试覆盖

`server_packets_roundtrip`、`client_packets_roundtrip`、`combat_packets_roundtrip`、`item_and_magic_packets_roundtrip`、`use_item_and_remove_magic_packets_match_csharp_layout`、`trade_packets_roundtrip`、`special_effect_packets_roundtrip`、`buff_and_effect_packets_match_csharp_byte_layout`、`map_changed_roundtrip`、`play_sound_packet_roundtrip`、`game_data_packets_roundtrip`、`poison_state_packets_match_csharp_layout`、`reincarnation_and_hidden_packets_match_csharp_layout` 等测试通过 encode → decode 回环验证字段顺序与边界值（`buff_and_effect_packets_match_csharp_byte_layout` 另逐字节校验 `AddBuff`/`RemoveBuff`/`PauseBuff`/`ObjectProjectile`/`ObjectSpell`/`SetConcentration`/`SetElemental` 布局与扩展包号 ≥ 287；`poison_state_packets_match_csharp_layout` 逐字节校验 `S.Poisoned`/`S.ObjectPoisoned`；`reincarnation_and_hidden_packets_match_csharp_layout` 校验 108/109/147/207/208 的包号与空负载/单字节布局）。服务端 `request_game_data_sends_database_monsters_items_and_map_spawns` 用真实 GameData.db 验证下发数量与刷怪点归属，`trade_flow_end_to_end` 用两个真实 TCP 连接验证交易全链路（邀请/接受/放入取出/金币/双锁交换/取消归还/灭对拒绝/`@allowtrade`/背包满邮件退回），`cast_magic_flow_end_to_end` 用两个真实 TCP 连接验证施法全链路（火球术 `S.Magic`/`S.UserLocation`/`S.HealthChanged`/他人 `S.ObjectMagic`、延时 `DamageIndicator`/`ObjectStruck`、未学习技能回 `S.UserLocation`、`LevelMagic` 的 `S.MagicDelay`+`S.MagicLeveled`、灵魂火符 `S.DeleteItem` 扣装备栏护身符与无符 `cast=false`），`aoe_magic_flow_end_to_end` 验证群攻/直线/群疗（FireBang 命中相邻两怪并核对飘字/`ObjectStruck`/`ObjectHealth`/`MagicLeveled`、ThunderStorm 不死/非不死伤害 1/10、Lightning 直线两怪、MassHealing 自身与同格队友 `S.HealthChanged` 回血）。`special_effects_flow` 追加魔法盾 Buff 端到端（`S.AddBuff` + `ObjectEffect{MagicShieldUp}` → 到期 `S.RemoveBuff` + `ObjectEffect{MagicShieldDown}`）；客户端 `client_loads_server_game_data_into_local_tables` 验证批次合并与刷新语义。
