# 未完成功能清单（对照 C# Crystal）

对照对象：`F:/code/Mir2/Crystal`（`Server/MirObjects/PlayerObject.cs`、`HumanObject.cs`、`NPC/*.cs`、`Shared/Enums.cs`、`Shared/*Packets.cs`、`Client/MirScenes/GameScene.cs`、`Client/MirScenes/Dialogs/*.cs`、`Client/MirControls/*.cs`）。

状态列：`[x]` 已完成；`[ ]` 未完成；`[~]` 已有纵切/可运行但有缺口（最新服务端推进至阶段 35）。

## P0 本轮优先（人物装备 / 打怪 / 学习技能 / 释放技能 / NPC 对话 / 商品买卖）

### 1. 人物装备
- [x] 装备槽位按 `ItemInfo.kind` 决定（不再依赖中文名称匹配）：武器 0、衣服 1、头盔 2、火把 3、项链 4、手镯 5/6、戒指 7/8、护身符 9、腰带 10、靴子 11、宝石 12、坐骑 13。
- [x] 手镯/戒指支持左右两个槽位（`EquipItem` 可放进 5/6、7/8，客户端优先空格）。
- [x] 装备穿戴条件校验：职业、性别、等级、需要的防御/魔防/攻击/魔法/道术及上限（已有），补负重/腕力校验与提示。
- [~] 纸娃娃外观/属性仅统计持久 > 0 的装备（已有）；装备持久耗尽提示与属性变化已接入 `DuraChanged`。
- [x] 装备持久消耗：近战/远程攻击消耗武器持久、受击消耗防具持久；归零发送 `DuraChanged` 并刷新属性。
- [x] 装备修理：NPC `@Repair` / `@SRepair`（普通修理/特殊修理，特殊修理上限回落 1/30）。
- [~] 背包与交易栏格子操作（服务端已按 C# 严格实现 `MoveItem`/`MergeItem`/`SplitItem`/`SortInventory`/`RefreshInventory`→`InventoryRefresh`，背包改为定长 86 格并保留空格槽位）；穿戴/卸下已按 C# 对齐 `C.EquipItem(18)`/`C.RemoveItem(19)`、`S.EquipItem(38)`/`S.RemoveItem(40)`/`S.RefreshItem(148)`、`CanEquipItem` 腕力/负重、鉴定、装备绑定、诅咒装备与神水解锁、`BindMode` 死亡/出售/交易/丢弃保护；客户端拖拽交互、`Storage`/`HeroInventory`/`Fishing`/`Refine` 网格与 `EquipSlotItem` 未接入。
- [ ] 时装/翅膀独立槽、英雄装备与英雄背包。

### 2. 打怪
- [x] 击杀经验升级：`LevelChanged`（等级/当前经验/升级所需经验）、`ObjectLeveled`、升级时回满 HP/MP 并刷新属性、聊天提示。
- [x] 击杀经验改为按级扣除的 `Experience`（与 C# 一致），升级循环支持一次获得多级。
- [x] 普攻带武器技能（`Attack.spell`）：刺杀/半月/烈火等剑气技能的伤害倍率与范围由技能等级决定。
- [x] 攻击/受击消耗装备持久，归零后武器不再提供属性并广播 `DuraChanged`。
- [~] 攻击模式与 PK：服务端已对齐 `ChangeAMode`/`ChangePMode`（六分支 `IsAttackTarget`）、玩家间 `ACAgility` 命中/防御/暴击伤害、+100 PK 点、棕名/黄名/红名颜色与 12 秒衰减、`Setup.ini [PKTown]` 红名监狱、守卫攻击红名与安全区免伤；客户端模式切换 UI、行会敌对战、武器诅咒/祝福油数值机制与宠物模式 AI 未接入。
- [ ] 怪物特殊 AI：`Server/MirObjects/Monsters/*.cs` 中 200+ 特殊怪（BOSS 阶段、召唤、远程、毒素、麻痹、冰冻、反伤、爆炸、分裂、遁地等），目前只实现通用近战/远程与中毒。
- [~] 死亡/复活流程：服务端已对齐 `S.Death`/`S.ObjectDied`、`DeathDrop`（装备 1/30、背包堆叠 `RandomomRange(10,8)`、单件 1/10）与 `RedDeathDrop`（PK>200 背包全掉）、`C.TownRevive`→`S.MapChanged`/`S.Revived`/`S.ObjectRevived`（红名进 PK 监狱）及 `DontDeathdrop`/`BreakOnDeath`/`WeddingRing` 保护；客户端死亡界面/原地复活选项、租赁/封印保护未实现。
- [ ] 掉落归属、组队分配、金币/经验组队加成，掉落物超时清理。
- [ ] 宠物/英雄战斗 AI、`ObjectHarvest` 采集。

### 3. 学习技能
- [x] NPC 脚本 `GIVESKILL <技能名> <等级>`：已按 C# `NPCSegment.cs:3977` 对齐——已学会直接跳过（不升级、不下包）、新技能 `Level=min(3,等级)`/`Key=0`、少于 3 段忽略；支持中文技能名与英文枚举名（自动去掉空格/忽略大小写）。
- [x] 技能书（`ItemType.Book = 20`）双击使用：已按 C# `PlayerObject.cs:6589` 对齐——英雄专用书（`Bind.HeroOnly`）先于 `CanUseItem` 拦截并只提示不消耗；`CanUseItem` 依次校验性别/职业/`RequiredType+RequiredAmount` 并从真实 `Localization/Chinese.json` 取提示；成功加入技能表（C# 不查重）、下发 `S.NewMagic` 并消耗 1 本；成功/失败均回 `S.UseItem{Success, Grid=Inventory}`。
- [~] 技能遗忘/重置、转职规则与英雄技能书：服务端已对齐 `S.RemoveMagic(118)`、`REMOVESKILL`/`CHANGECLASS`（`NPCSegment.cs:3926,3994`）、`MagicClassRules.CanUse`（按 `Envir.GetBook` 技能书「需要职业」位掩码，缺书时按 `SpellClasses` 枚举映射，从后往前删并补发 `RemoveMagic`）与 `IsHeroBook` 识别；GM `@DELSKILL` 等聊天命令与英雄系统（`HEROGIVESKILL`/英雄学习）未实现。
- [x] 技能书/物品使用的职业与条件前置校验（已核对 C# 真值源：`Need1..3`/`Level1..3` 是技能升级经验而非学习门槛，见 `MagicInfo.cs:17`、`FakePlayerSpells.cs:52`；学习门槛由 `HumanObject.CanUseItem` 按需要职业/需要条件类型+数值拦截，提示文案取 `Localization/Chinese.json`）。
- [~] 其他物品使用（药品/卷轴/神水等）：药品仍为旧纵切（`DeleteItem` + 自造提示，未统一走 `S.UseItem` 回包与 `CanUseItem` 全量校验，卷轴各 `Shape` 效果未实现）；仅技能书与神秘水已按 C# 对齐提示文案。

### 4. 释放技能
- [x] 施法基本校验：已按 C# `MirConnection.Magic`/`HumanObject.Magic`/`CanCast`/`MagicCost` 对齐——死亡丢弃、`ActionTime`/`SpellTime` 锁定进入重试队列（世界 tick 解锁后重放）、未学会/技能数据缺失回 `S.UserLocation`、射程校验（`X/Y!=0 && Range!=0 && !InRange` 静默返回）、`AttackTime/SpellTime/ActionTime` 写入、冷却 `CastTime + (DelayBase - Level*DelayReduction)`、MP 消耗 `BaseCost + LevelCost*Level` 叠加 `TeleportManaPenaltyPercent`/`ManaPenaltyPercent` 及 `Plague=MaxSC+MinSC`；回包 `S.Magic` + 同图 DataRange 他人 `S.ObjectMagic` + `S.UserLocation` + `S.HealthChanged`。
- [x] 技能熟练度：命中/治疗成功后按 `LevelMagic`（`HumanObject.cs:7035`）掷 `Random.Next(3)+1`，`Level < Level1/2/3` 直接返回不发包，达到 `Need1/Need2/Need3` 升级（最高 3 级），升级时先发 `S.MagicDelay` 再发 `S.MagicLeveled`，3 级不再涨经验。
- [x] 战士剑术通过 `Attack.spell` 在普攻中释放（见「打怪」）。
- [~] 治疗/群疗/增益/减益/传送/召唤/单体与范围伤害：FireBall(31)/GreatFireBall(34)/ThunderBolt(36)/FlameDisruptor(47)/Healing(61)/SoulFireBall(64) 已逐条对齐（真实 `MagicInfo` 威力/倍率/银行家舍入、`CanFly`、`Undead` ±1.5、`GetAmulet` 读装备栏 14 槽并扣符 `S.DeleteItem`、`Healing` 延时累加 `HealAmount` 后按 `5+Level/10+HealAmount/10` 回血、延时单体 `MAC` 魔法躲避/防御/暴击与死亡掉落）；阶段 34 续作补齐 HellFire(35)/FireBang(38)/Lightning(40)/ThunderStorm(42)/IceStorm(46)/FlameField(49)/MassHealing(75)（`Map.CompleteMagic` 延时 500ms：HellFire 4 步 +100ms/3 级三线/`ValidPoint` 停；FireBang/IceStorm 3×3 可走格；Lightning 6 格每格首个可攻击目标；ThunderStorm 5×5 非不死 `/10`、FlameField 全额；MassHealing 3×3 友方未满血累加 `HealAmount`；`spellTargetLock` 取目标当前位置）；阶段 35 补齐 Buff 基础设施（完整 `BuffType`/`BuffInfo`/叠层/每 1000ms 计时/安全区暂停/`S.AddBuff`/`S.RemoveBuff`/`S.PauseBuff`/`S.ObjectEffect`）与 `SpellObject` 框架、群攻群疗宠物目标；`legacy_effect` 中魔法盾(43)等 Buff 类技能已改走真实 `S.AddBuff`，并广播 `MagicShieldUp/Down`；火墙(39)/圣言术(44)/其它增益减益/传送/召唤/`HealingCircle(86)` 等仍走 `legacy_effect` 纵切近似，地面法术尚未在施法分支调用 `spawn_spell_object`，待逐技能替换。
- [~] 施法表现与音效：客户端按 `S.Magic{Cast:true}`/`S.ObjectMagic` 播放原版施法动作/特效/音效；服务端已广播 `S.ObjectMagic`（含 `Cast`/`Level`/`TargetID`/`SecondaryTargetIDs`），阶段 35 已补 `S.ObjectEffect{Critical}`（暴击）与 `S.ObjectEffect{Healing}`（群疗/吸血治疗飘字）；其余特效编号与音效表仍待逐技能接入。
- [~] 持续光效（魔法盾/元素护盾/能量盾等 `SpellObject` 循环特效）、飞行投射物、地面持续法术（火墙/毒云/火雨等）：阶段 35 已补齐 C# 原版 `S.ObjectEffect(124)`/`S.ObjectProjectile(125)`/`S.ObjectSpell(149)` 协议与 `SpellObject` 框架（生成广播、逐跳结算、到期/施法者离线移除、火墙 tick 伤害），Rust 扩展金币/属性包已迁移到 287–291 释放 124–127；但技能施放尚未调用 `spawn_spell_object`、`ObjectProjectile` 尚未发射、`ProcessSpell` 仅火墙分支，待阶段 36–38 接入。
- [~] 完整 Buff 类型：阶段 35 已实现 C# 完整 `BuffType` 枚举、59 项 `BuffInfo` 静态表、`CharacterBuff` 完整字段、`BuffStackType` 叠层、`ProcessBuffs` 1000ms 计时与到期广播、`PauseInSafeZone` 安全区暂停（`S.PauseBuff`）、`RefreshBuffs` 属性叠加（`derived_stats` 遍历未暂停 Buff）；剩余是各技能逐条接入真实 BuffType（当前仅 `legacy_effect` 的 Buff 类技能映射到 `MagicShield`/`MagicBooster`/`SwiftFeet`/`Fury`）、麻痹/冰冻等状态接入施法校验与客户端图标/持续时间完整同步；`Teleport/Blink/StormEscape` 仅有蓝耗惩罚，传送落点未对齐。
- [~] 目标锁定与预判、施法打断/冰冻麻痹无法施法、技能冷却 UI：`MagicKey` 快捷键绑定与 `FireBang/IceStorm/MassHealing` 的 `spell_target_lock` 取目标当前位置/空目标回退请求坐标已对齐；阶段 35 已给角色/怪物加 `OperateTime` 字段与 `reset_operate_time`（`target.OperateTime = 0`）辅助，但世界 tick 仍逐对象处理、尚未按时间片跳过；麻痹/冰冻/眩晕无法施法状态未建模，`SkillGainMultiplier`（师徒/组队技能经验加成）恒 1，英雄技能键（`Key>16`/`OldKey>16`）仅忽略。
- [ ] 逐技能对齐 C# `PlayerObject.CheckMagic`/`BeginMagic`/`SpellObject` 剩余技能：具体伤害公式、范围形状、效果帧与音效表。

### 5. NPC 对话框
- [x] 服务端脚本引擎扩展：`CHECKGENDER`、`CHECKCLASS` 支持英文/中文职业名、`CHECKITEM`/`CHECKEQUIP` 按真实背包数量、`GIVESKILL`、`[Types]` 商品类型限制；保留 `LEVEL/CHECKGOLD/CHECKPKPOINT/RANDOM/CHECKMAP/HASBAGSPACE`、`GIVEITEM/TAKEITEM/GIVEGOLD/TAKEGOLD/GIVEEXP/GIVEHP/GIVEMP/PLAYSOUND/LOCALMESSAGE/MOVE/GOTO`。
- [x] 原版 `NPCDialog` 外观：`Prguse/384`（≤8 行）/`Prguse/385`（可滚动）、逐行 8 行分页、行距 18、关闭按钮 `Prguse2 360/361/362`、上/下翻页按钮 `Prguse2 197/198/199` 与 `207/208/209`、滚动条 `205/206`、鼠标滚轮/滚轮翻页。
- [x] 文本格式：`<文字/@KEY>` 内联可点击文字、`{文字/颜色}` 着色、`<<文字/@KEY>>` 大按钮（`Title 841/842/843` 纵向列表）、`<$USERNAME>` 服务端替换。
- [x] 点击 5 秒防连点（C# `GameScene.NPCTime`）、`@exit` 关闭并清理 NPC 状态。
- [ ] `(文字/动作)` 链接、`[MONSTER:idx]`/`[NPC:idx]`/`[ITEM:idx]` 富链接与悬浮提示框、`NPCRequestInput` 输入框（`NPCConfirmInput`）。
- [ ] 更多脚本指令：`CHECKQUEST`/`SET` 变量、`CHECKMON`/`CHECKHUM`、`GIVEBUFF`、`CHANGELEVEL`、`CHANGEHAIR`、`CLEARPETS`/`GIVEPET` 等（真实脚本中使用较多，见 `Envir/NPCs` 统计）。
- [ ] 任务、行会攻城、仓库、合成、精炼、觉醒、寄售、宠物、坐骑、英雄、钓鱼、排行榜、转盘等特殊页动作（`@STORAGE`/`@CRAFT`/`@REFINE`/`@MARKET` 等目前无对应面板）。

### 6. 商品显示与购买
- [x] 协议：`C.BuyItem(51)` / `C.SellItem(52)` / `C.RepairItem(54)` / `C.SRepairItem(56)`；`S.NPCGoods(102)` / `S.NPCSell(103)` / `S.NPCRepair(104)` / `S.NPCSRepair(105)` / `S.SellItem(111)` / `S.RepairItem(113)` / `S.ItemRepaired(114)`。
- [x] 服务端：`[Trade]` 商品列表带唯一编号/数量/价格与 `Rate`；`@BUY`/`@BUYSELL`/`@BUYNEW`/`@BUYSELLNEW` 下发 `NPCGoods`，`@SELL` 下发 `NPCSell`，`@REPAIR`/`@SREPAIR` 下发 `NPCRepair`/`NPCSRepair`；校验 NPC 页面、距离 `DataRange`、金币、背包格与负重；扣除金币发 `LoseGold`，给予物品发 `GainedItem`；堆叠商品支持购买数量。
- [x] 出售：`SellItem` 校验 NPC 页面/距离/`[Types]` 限制/绑定，按 `Price/2` 加成金币（`GainGold`），部分数量从堆叠扣除，返回 `SellItem{success}`。
- [x] 修理：普通修理按 `RepairPrice * Rate` 扣金币并把持久补满且上限下降 1/30，特殊修理费用 ×3；回 `ItemRepaired`。
- [x] 客户端原版 `NPCGoodsDialog`：`Prguse/1000` 位于 `(0,224)`，8 行商品（`MirGoodsCell` 布局：图标 40×32、名称、数量、价格、页码滚动条 219/49..282、关闭 `Prguse2 360`、购买按钮 `Title 312/313/314` 位于 `(77,304)`），单击选中、双击/购买按钮购买，堆叠数量弹输入框。
- [x] 客户端 `NPCDropDialog`：`Prguse/392` 位于 `(264,224)`，用于出售（`PanelType.Sell`）、普通修理（`Repair`）、特殊修理（`SpecialRepair`），从背包点选物品后确认，显示名称与费用。
- [ ] 商品附加属性隐藏（`HideAddedStats`）、买回（`BuyItemBack`/`@BuyBack`）、珍珠/金币双货币商店（`NPCPearlGoods`）、合成/精炼/觉醒面板、商店限购/补货（`NPCScript.UsedGoods`、`Settings.GoodsOn`）。

## P1 其余未完成（服务端 / 客户端）

### 角色与成长
- [ ] 属性点/等级属性上限完整复刻（C# `BaseStats`、`RefreshStats`、`RefreshLevelStats` 的全部字段与百分比规则）。
- [ ] 转生（Reincarnation）、二级密码/安全锁、防沉迷、疲劳值。
- [ ] 角色改名、删除确认密码、重新分配属性点。

### 物品与装备系统
- [~] 物品移动/合并/拆分、背包整理/排序/刷新、穿戴/卸下与绑定保护（服务端已完成，见上 P0 第 1 项；客户端协议已定义但未接入界面，英雄/仓库/鱼竿/精炼网格未实现）。
- [ ] 仓库（`UserStorage`/`UnlockStorage`/`SetStoragePassword` 等）与随身仓库。
- [ ] 装备强化/升级/合成/精炼/觉醒/降级/重置、鉴定、封印、租赁（`ItemRent*`）。
- [ ] 回收背包（自动回收 `RecycleSlot`/`AutoSell`）与任务背包。
- [~] 绑定/诅咒/灵魂绑定（服务端已按 C# 对齐穿戴/卸下/死亡掉落/出售/交易/丢弃保护与神水解锁；祝福油/诅咒数值机制、租赁与限时装备未实现）、邮寄附件、物品过期。

### 世界与战斗
- [ ] 地图事件（门/机关 `Opendoor`、地震、天气、昼夜 `TimeOfDay`）、地图安全区/禁止复活/禁止瞬移等属性完全生效。
- [ ]  monsters 全 AI：`Monsters/*.cs` 200+ 类的特殊技能：召唤、瞬移、隐身、反隐、盾、狂暴、分裂、死亡爆炸、毒雾、蛛网、陷阱、攻城怪物、攻城守卫/城墙/城门。
- [ ] 怪物掉落表完整解析（`Envir/Drops` 已读取但部分字段如 `Quest`、`Group`、`Random`、`Bind` 未实现）与掉落归属。
- [ ] 组队/行会/师徒/婚姻的完整战斗加成、经验分配、拾取分配。
- [ ] 攻城（Conquest）完整系统：城墙/守卫/城池归属/税收/攻城时间。
- [ ] 怪物围栏/刷怪点 `TICKS`/`SAVETIME` 边界与 `RespawnSaves` 过期清理已有基础，`RespawnTick` 细节待对照。

### 社交与系统
- [ ] 行会完整功能：行会仓库、行会 BUFF、行会战、联盟、领地、行会等级经验。
- [ ] 邮件附件收取/发送附件/邮件锁定/过期与寄售市场（`ConsignItem`/`Market*`）。
- [ ] 好友、黑名单、师徒、婚姻已有基础交互，缺离线消息/亲密度/排行榜等。
- [ ] 排行榜、公告、在线奖励、签到、充值/商城（`Gameshop*`）、举报/客服（`ReportIssue`）。
- [ ] 任务系统（`QuestDialogs`/`QuestInfo`/`AcceptQuest`/`FinishQuest`/`ShareQuest`）。
- [ ] 英雄系统（`Hero*`）、宠物系统（`IntelligentCreature*`）、坐骑、钓鱼、宝石镶嵌、装备展示、变身。
- [ ] 客户端设置：按键设置（`KeyboardLayoutDialog`）、画面/音量/技能栏已有基础，缺完整分页设置与保存。
- [ ] 客户端 UI：窗口拖动、面板置顶层序完整对齐 C# `Sort=true`、自动寻路复杂地形、小地图标识完整、`NoticeDialog`/`CompassDialog`/`TimerDialog`/`RollDialog`/`SocketDialog`。

## 说明

- 本轮已推进至阶段 35：服务端依次完成 P0 第 1 项（背包/交易栏格子操作、穿戴/卸下与绑定保护）、第 2 项（攻击模式/PK/死亡复活）、第 3 项（学习技能：技能书/物品使用前置校验、`GIVESKILL`/`REMOVESKILL`/`CHANGECLASS`、`S.RemoveMagic`、职业与技能书规则）与第 4 项（释放技能：施法校验/延时结算/升级，FireBall/GreatFireBall/ThunderBolt/FlameDisruptor/Healing/SoulFireBall 与 HellFire/FireBang/Lightning/ThunderStorm/IceStorm/FlameField/MassHealing 共 13 个技能逐条对齐；阶段 35 补齐 Buff 系统、`SpellObject` 框架、`ObjectEffect`/`ObjectProjectile`/`ObjectSpell` 等原版包、群攻群疗宠物目标、`OperateTime` 字段与 AoE 进入序），其余条目留待后续按上述顺序补齐。
- 详细实现与测试说明见 `DOC/DEVELOPMENT.md` 阶段 29–35 与 `DOC/PROTOCOL.md`。
