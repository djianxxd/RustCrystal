# NPC 对话/商店与登录选角交接（2026-12-26）

本文件给下一位接手的 Agent：先读 [PARITY_AUDIT.md](PARITY_AUDIT.md) 和 [UNFINISHED.md](UNFINISHED.md)，再按本文的现状和约束继续。

## 1. 交接结论

- 已按原版 C# Crystal 客户端/服务端完成：
  - 登录、注册、修改密码、软键盘、选角、创建人物、开始游戏、开门动画/人物动画；
  - NPC 原版对话框、文本标记、大按钮、商品面板、堆叠购买数量框、出售/普通修理/特殊修理面板、买回；
  - 服务端对应协议、真实 `GameData.db` 商品/物品数据、原版 `Price()/RepairPrice()` 计价与 `DataRange` 校验。
- 当前工作树有大量未提交改动，且混有外部并行改动（`microgateway/`、`Tools/`、`Cargo.toml/lock`、`scripts/build-dist.ps1`、`DOC/ARCHITECTURE.md`、`README.md` 等）。**不要回滚或覆盖不是本轮产生的文件。**
- 本轮没有 commit/push。是否提交由用户决定。
- 最近一次已知提交基线是 `9707ae9`；接手时用 `git status` 确认，不要假设 HEAD 未变化。

Git 在该工作区可能需要目录所有权例外：

```powershell
git -c safe.directory=F:/code/Mir2/rustcrystal status --short
```

## 2. 已完成内容

### 2.1 登录/选角/创建人物（上一轮）

- 登录：连接/版本握手门控、Account/Pass/ViewKey/Close/OK 五按钮、8 字段注册、`ChangePassword` 协议与服务端改密、原版随机软键盘、校验边框、提示框、登录成功 19 帧×100ms 开门动画、登录/选角音乐。
- 选角：`LastAccess` 倒序、角色实例 `last_access` 持久化、FadeIn、16 帧×250ms、最后在线显示、开始游戏载入转圈、删除二次确认并输入角色名、Credits 原版空处理。
- 创建人物：5 职业×2 性别、原版描述、名称/账号/密码校验、OK 启用条件、角色数量上限改为服务端 4。
- 本轮只在交接文档记录，不要求重做。

### 2.2 NPC 对话

- 客户端 `NpcDialog` 改为原版样式：`Prguse/384`（≤8 行）或 `385`（可滚动），位置 `(0,0)`，显示 NPC 名（取 `_` 前段）。
- 行内解析：
  - `<文字/@KEY>`：黄色可点击，悬停红，点击发送 `CallNpc`，5 秒防连点，`@exit` 关闭。
  - `{文字/Color}`：原版常用命名颜色（RED/GOLD/CORAL/CRIMSON/KHAKI/LIGHTSTEELBLUE/LIGHTGREEN/LIGHTBLUE/LIMEGREEN 等）。
  - `<<文字/@KEY[/Color]>>`：大按钮，`Title/841/842/843`，背景 `836-840` + footer `837`。
- 8 行分页、420px 自动换行、行距 18；上下按钮、滚动条、滚轮；关闭/帮助按钮。
- `NPCDialog.Hide` 语义：关闭时同时清掉商品、子商品、出售/修理面板和数量框；换图也关闭。
- 服务端 NPC 文本变量补齐 `<$USERNAME>/<$LEVEL>/<$NPCNAME>`。

### 2.3 商品、购买、出售、修理、买回

- 商品面板 `Prguse/1000` 位于 `(0, NPC 总高度)`；8 行 `MirGoodsCell`：图标 40×32、名称、数量、价格、选中绿色边框、新物品角标、关闭、购买按钮 `Title/312-314`、滚动条/滚轮。
- 普通购买按 `item_index` 去重；同模板多包装商品点击购买/双击时进入子列表（按 `Price()` 排序）；子列表购买走 `BuyItem(Type=Buy)`。
- `MirAmountBox` 堆叠购买数量框：`Prguse/238`、物品图、数字输入、OK/Cancel/关闭、回车/Esc、超过最大值钳制、最大值受金币和 `stack_size` 约束。
- 出售/修理面板 `NPCDialog` 下的 `Prguse2/351` 位于 `(264, NPC 总高度)`：出售/普通修理/特殊修理；从背包或腰带点选物品；Hold 开关决定是否自动确认；显示名称和费用。
- 买回：`@BuyBack` 下发会话级列表，`BuyItem` 按原 `UniqueID` 和原耐久买回并从列表移除；每个 NPC+session 最多 20 条。
- 服务端计价改为原版公式：
  - `UserItem.Price()`：`server/src/npc.rs::original_item_price`
  - `UserItem.RepairPrice()`：`original_repair_price`
  - Rate 乘法使用 `as` 截断（原版 `(uint)`），普通修理上限下降损耗的 `1/30`，特殊修理 ×3 且不掉上限。
- 服务端购买/出售/修理都校验当前地图与 `DataRange(16)` 距离（`npc_in_range`）。

### 2.4 客户端背包（商店相关）

- `GameState.inventory` 改为按服务端 86 槽下标工作，空槽是 `UserItemView::default()`，判断空槽用 `unique_id == 0`。
- `GainedItem` 按原版 `AddItem`：先叠堆，再按消耗品/护身符/普通物品的槽位范围放置；修复了购买堆叠物品只 `max` 不累加的问题。
- 出售成功扣减槽位数量/清空槽位；修理更新背包或装备的 `max_dura/current_dura`；`LoseGold` 仅在 `trade_active` 时计入 `trade_gold`。
- NPC 打开时 `inventory_origin()` 为 `(445,0)`；否则 `(0,0)`。
- 新增 `App::inventory_item / inventory_take_by_uid / place_inventory_slot / add_inventory_item`，后续新增背包逻辑必须尊重空槽占位。

## 3. 关键代码位置

| 位置 | 内容 |
|---|---|
| `client/src/main.rs` | `NpcDialog`/`AmountBoxState`、`draw_npc_dialog`、`draw_npc_goods_dialog`、`draw_npc_drop_dialog`、`draw_amount_box`、`npc_layout_tokens`、`parse_npc_tokens`、`extract_npc_big_buttons`、`npc_named_color`、`user_item_price`、`user_item_repair_price`、`npc_call/npc_click/npc_buy_selected/npc_drop_pick/npc_confirm_drop/scroll_npc`、`handle_event` NPC/商品/修理分支 |
| `client/src/ui.rs` | `inventory_origin`、背包绘制/点击/提示、NPC 商品 hover 提示、`panel_click` 的 `amount_box` 模态处理、NPC 点击转交 `npc_click` |
| `server/src/npc.rs` | `call`、`goods_views`、`buy`（含买回）、`sell`、`repair`、`original_item_price`、`original_repair_price`、`npc_in_range`、`npc_buyback` 操作 |
| `server/src/state.rs` | `Character.last_access`、`RuntimeState.npc_buyback` |
| `server/src/net_tests.rs` | 真实数据库 NPC 商店集成测试 `npc_merchant_dialogue_buy_repair_sell_flow_uses_real_database` |
| `DOC/PARITY_AUDIT.md` | 全量完成度矩阵（本轮已更新 NPC 行、协议未引用统计与交接链接） |
| `DOC/UNFINISHED.md` | P0/P1/P2 增量清单（本轮已更新 NPC/商店/背包状态） |

## 4. 验证

```powershell
cargo test -p rustcrystal-client -- --test-threads=1
cargo test -p rustcrystal-server npc_merchant_dialogue_buy_repair_sell_flow_uses_real_database -- --test-threads=1
cargo test --workspace -- --test-threads=1
cargo build -p rustcrystal-client -p rustcrystal-server
```

本交接时全量测试结果（若接手后改动代码，请重新跑）：

- workspace 合计 **253** 项通过：client 79、common 43、server 89、Tools 13、microgateway 29（24+5）。
- 新增客户端测试覆盖：NPC 颜色/行内按钮/大按钮、NpcResponse 重置、商品去重/包装子列表、数量框、出售/普通修理/特殊修理价格与背包槽位、5 秒防连点与关闭清理。
- 真实数据库集成测试使用 `Crystal/Build/Server/Release/Envir/GameData.db` 的 NPC `商人_史密斯`（info_id=5）和脚本 `比奇省/边界村/商人_史密斯.txt`：对话→商店→购买木剑（50 金币）→改半持久→普通修理（7 金币、上限 3934）→出售→`@BuyBack` 买回并保留 3934 耐久。
- 测试数据文件位于 `target/rustcrystal-test-shop-accounts.txt` 等，运行后自动清理。

## 5. 未完成与建议优先级

### P0（下一步优先）

1. **NPC 输入框**：`S.NPCRequestInput` / `C.NPCConfirmInput`（协议尚未加入 Rust 枚举；脚本 `Input` 类动作也未实现）。需要对照原版 `GameScene.NPCRequestInput`、`NPCScript` 输入页和 `NPCConfirmInput` 流程。
2. **富链接与悬浮提示**：`[MONSTER:idx|name]`、`[NPC:idx|name]`、`[ITEM:idx|name]`、`<$MONSTER:idx>`/`<$NPC:idx>`/`<$ITEM:idx>` 解析；客户端 `NPCDialog` 的 `MonsterLink/NPCLink/ItemLink` tooltip 原版行为（怪物图、属性/说明）。
3. **商店高级功能**：`HideAddedStats`（当前字段已透传但 tooltip 没隐藏附加属性）、`@BUYUSED`/`UsedGoods` 二手商品、`NPCPearlGoods` 珍珠商店、`Settings.GoodsOn` 限购/补货。
4. **NPC 特殊页**：`@CRAFT`、`@REFINE`、`@CHECKREFINE`、`@COLLECTREFINE`、`@STORAGE`、`@CONSIGN`、`@MARKET`、任务页、觉醒/降级/重置/结婚戒替换；现有通用对话会显示页文本，但没有对应 UI/协议动作。
5. **脚本指令扩展**：`CHECKQUEST`、`SET`、`CHECKMON`、`CHECKHUM`、`GIVEBUFF`、`CHANGELEVEL`、`CHANGEHAIR`、`CLEARPETS`、`GIVEPET`、`#INSERT`、`#INCLUDE`、Lua 等；先统计 `Envir/NPCs` 真实使用频率再排。

### P1（客户端/服务端断点）

- 客户端仍缺 `MoveItem/MergeItem/SplitItem/SortInventory/RefreshInventory/DropItem/MagicKey/ChangeTrade` 等发送与拖拽 UI；`InventoryRefresh/UseItem/RemoveMagic/MagicDelay` 等回包仍未消费（协议存在，服务端已有部分实现）。
- `C.BuyItemBack` 包在服务端仍空处理；注意原版客户端买回走 `@BuyBack` + `C.BuyItem(Type=Buy)`，不要误把 `BuyItemBack` 当成已接通的买回路径。
- 攻击模式/PK 模式切换 UI、死亡界面、`TownRevive`、转生确认 UI；客户端名字颜色/复活/隐藏等回包消费。
- 设置持久化：`Mir2Config.ini` 的 `AccountID/Password` 自动填充/自动登录、`DoorAnimation` 开关（当前开门动画固定开启）。

### P2（大型系统）

- 仓库、精炼/合成/觉醒/分解/镶嵌/租赁/时装；商城/寄售/排行榜/举报/在线奖励/自动回收；任务、英雄、智能宠物、坐骑、钓鱼、攻城/行会战、地图事件。
- 完整生产级账号/安全/数据库/管理后台。

## 6. 继续工作约束

- 用中文回复；不要主动 commit/push，除非用户明确要求。
- 不要回滚或覆盖工作树中外部并行改动；修改前先 `read` 相关文件，修改后跑对应测试。
- 协议改动优先保持 C# 线格式兼容；新增包号必须核对 `Crystal/Shared/Enums.cs`、`ClientPackets.cs`、`ServerPackets.cs` 和 `common/src/protocol.rs`。
- 价格/修理/商店规则以原版 `Crystal/Client/Localization/Chinese.json`、`Server/MirObjects/NPC/NPCScript.cs`、`PlayerObject.cs`、`Shared/Data/ItemData.cs`、`Client/MirScenes/Dialogs/NPCDialogs.cs` 为准。
- 背包空槽约定：`unique_id == 0`；不要用 `inventory.retain(count>0)` 或直接压缩下标，除非同时迁移所有客户端消费者和交易测试。
- `LoseGold` 同时用于交易与商店；交易自己金币逻辑依赖 `trade_active`，不要恢复成无条件累加 `trade_gold`。
- NPC 点击防连点计时 `npc_click_at` 在 `NpcResponse` 重置；`npc_click` 需要同时分派正文按钮、大按钮、商品/子商品、出售/修理面板。
- 测试需要真实原版数据的路径：`F:/code/Mir2/Crystal/Build/Server/Release/Envir/GameData.db`、`Envir/NPCs`；客户端资源路径 `Crystal/Build/ClientData/Data`。

## 7. 交接 Agent 提示词（复制即用）

```text
你接手 RustCrystal（仓库 F:\code\Mir2\rustcrystal）的后续开发。原版对照源码在 F:\code\Mir2\Crystal。

先阅读：
1) DOC/UNFINISHED.md
2) DOC/PARITY_AUDIT.md
3) DOC/HANDOFF_NPC.md（本次交接的完整现状、关键函数、测试与约束）

已经完成、不要重做：
- 登录/注册/修改密码/软键盘/选角/创建人物/开始游戏/开门动画；
- NPC 原版 384/385 对话框（行内按钮、命名颜色、大按钮、翻页/滚轮）；
- 商品面板（去重、包装子列表、8 行商品、价格、滚动）、堆叠购买数量框、出售/普通修理/特殊修理、买回；
- 服务端真实 GameData.db 商品/物品数据、Price()/RepairPrice() 原版计价、DataRange 校验、86 槽背包入包/堆叠合并；
- 本轮全量测试 253 项通过（client 79、common 43、server 89、Tools 13、microgateway 29）。

工作树有大量未提交改动，并混有外部并行改动（microgateway、Tools、Cargo.toml/lock、scripts/build-dist.ps1、README 等）。不要回滚或覆盖它们；不要主动 commit/push，除非我明确要求。Git 可用：
git -c safe.directory=F:/code/Mir2/rustcrystal status --short

本轮请按以下优先级继续（先做 1，再做 2，随后评估 3-5）：
1. 实现 NPCRequestInput/NPCConfirmInput：对照原版 GameScene.NPCRequestInput、NPCScript 输入页和 NPCConfirmInput 流程，补协议枚举/编解码、服务端输入状态与脚本处理、客户端 MirInputBox 与 NPC 对话联动，并加服务端真实脚本/客户端状态测试。
2. 实现 NPC 富链接与悬浮提示：解析 [MONSTER:idx|name]、[NPC:idx|name]、[ITEM:idx|name]、<$MONSTER:idx>/<$NPC:idx>/<$ITEM:idx>，参照原版 NPCDialog.MonsterLink/NPCLink/ItemLink 和 ShowTooltip 绘制怪物/物品/ NPC 提示，保持现有行内按钮/颜色/大按钮行为不回归。
3. 评估并实现商品高级功能：HideAddedStats 提示隐藏、@BUYUSED/UsedGoods 二手商品、NPCPearlGoods 珍珠/金币双货币、Settings.GoodsOn 限购/补货；先确认协议原版字段再动手。
4. 补 NPC 特殊页（@CRAFT/@REFINE/@STORAGE/@CONSIGN/@MARKET/任务等）或脚本指令（先统计 Envir/NPCs 实际使用频率，优先能端到端跑通、可测试的项目）。
5. 若用户指定优先其他断点，再转向：客户端背包拖拽/移动/合并/拆分/整理与 InventoryRefresh/UseItem 回包、攻击模式/死亡复活 UI、客户设置持久化。

硬约束：
- 用中文回复；小步实现；每个阶段先 read 文件再 edit；完成后运行相关测试和 cargo test --workspace -- --test-threads=1。
- 协议改动必须保持 C# 线格式；新增/调整包号先对照 Crystal/Shared/Enums.cs、ClientPackets.cs、ServerPackets.cs、common/src/protocol.rs。
- 客户端背包空槽是 UserItemView::default() 且 unique_id == 0；不要直接 retain/压缩下标。
- NPC 价格/修理规则以原版 NPCScript.cs、PlayerObject.cs、ItemData.cs、NPCDialogs.cs 和 Chinese.json 为准；LoseGold 只能在 trade_active 时累加 trade_gold。
- 不要生成无关大重构；不要回滚外部并行改动；最终报告修改文件、测试结果、尚未完成的边界。
```
