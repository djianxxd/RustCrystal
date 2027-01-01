# 未完成功能清单（对照 C# Crystal）

对照对象：`F:/code/Mir2/Crystal`（`Server/MirObjects/PlayerObject.cs`、`HumanObject.cs`、`NPC/*.cs`、`Shared/Enums.cs`、`Shared/*Packets.cs`、`Client/MirScenes/GameScene.cs`、`Client/MirScenes/Dialogs/*.cs`、`Client/MirControls/*.cs`）。

状态列：`[x]` 已完成；`[ ]` 未完成；`[~]` 已有纵切/可运行但有缺口（本文件保留阶段 36 的纵向清单，P0 NPC/商店项已按 2026-12-26 的 NPC 重做结果更新）。

> 注意：本文件是增量工作清单，部分阶段 35 条目已被后续代码推进超越（例如 21 个道士技能已全部替换、真实中毒/复生/隐身/召唤与 `SpellObject` 分支、Buff 接入、客户端/协议加固，以及本轮登录选角与 NPC 对话/商店重做）。当前完整审计以 [PARITY_AUDIT.md](PARITY_AUDIT.md) 为准；本轮交接见 [HANDOFF_NPC.md](HANDOFF_NPC.md)。

## P0 本轮优先（人物装备 / 打怪 / 学习技能 / 释放技能 / NPC 对话 / 商品买卖）

### 1. 人物装备
- [x] 装备槽位按 `ItemInfo.kind` 决定（不再依赖中文名称匹配）：武器 0、衣服 1、头盔 2、火把 3、项链 4、手镯 5/6、戒指 7/8、护身符 9、腰带 10、靴子 11、宝石 12、坐骑 13。
- [x] 手镯/戒指支持左右两个槽位（`EquipItem` 可放进 5/6、7/8，客户端优先空格）。
- [x] 装备穿戴条件校验：职业、性别、等级、需要的防御/魔防/攻击/魔法/道术及上限（已有），补负重/腕力校验与提示。
- [~] 纸娃娃外观/属性仅统计持久 > 0 的装备（已有）；装备持久耗尽提示与属性变化已接入 `DuraChanged`。
- [x] 装备持久消耗：近战/远程攻击消耗武器持久、受击消耗防具持久；归零发送 `DuraChanged` 并刷新属性。
- [x] 装备修理：NPC `@Repair` / `@SRepair`（普通修理按损耗使上限下降 1/30 并补满；特殊修理费用 ×3、不掉上限；按原版 `RepairPrice()` 计价）。
- [~] 背包与交易栏格子操作（服务端已按 C# 严格实现 `MoveItem`/`MergeItem`/`SplitItem`/`SortInventory`/`RefreshInventory`→`InventoryRefresh`，背包改为定长 86 格并保留空格槽位；客户端 86 槽空槽占位，点选移动/合并（同模板未满堆叠）、Shift+左键数量框拆分、整理按钮、选中物品点地图丢弃、交易栏内换位/合并均已接入并消费 `MoveItem`/`MergeItem`/`SplitItem`/`SplitItem1`/`InventoryRefresh`/`UseItem` 回包）；穿戴/卸下已按 C# 对齐 `C.EquipItem(18)`/`C.RemoveItem(19)`、`S.EquipItem(38)`/`S.RemoveItem(40)`/`S.RefreshItem(148)`、`CanEquipItem` 腕力/负重、鉴定、装备绑定、诅咒装备与神水解锁、`BindMode` 死亡/出售/交易/丢弃保护；客户端仍缺真·拖拽悬停图标、`MagicKey` 快捷键绑定、装备栏护符合并 UI；`@STORAGE` 80 格账号仓储面板已接入，`HeroInventory`/`Fishing`/`Refine` 网格与 `EquipSlotItem` 未接入。
- [ ] 时装/翅膀独立槽、英雄装备与英雄背包。

### 2. 打怪
- [x] 击杀经验升级：`LevelChanged`（等级/当前经验/升级所需经验）、`ObjectLeveled`、升级时回满 HP/MP 并刷新属性、聊天提示。
- [x] 击杀经验改为按级扣除的 `Experience`（与 C# 一致），升级循环支持一次获得多级。
- [x] 普攻带武器技能（`Attack.spell`）：刺杀/半月/烈火等剑气技能的伤害倍率与范围由技能等级决定。
- [x] 攻击/受击消耗装备持久，归零后武器不再提供属性并广播 `DuraChanged`。
- [~] 攻击模式与 PK：服务端已对齐 `ChangeAMode`/`ChangePMode`（六分支 `IsAttackTarget`）、玩家间 `ACAgility` 命中/防御/暴击伤害、+100 PK 点、棕名/黄名/红名颜色与 12 秒衰减、`Setup.ini [PKTown]` 红名监狱、守卫攻击红名与安全区免伤；客户端已接入 `Ctrl + H` 攻击模式循环（Peace→Group→Guild→EnemyGuild→RedBrown→All，300ms 节流）、`Ctrl + A` 宠物模式循环（Both→MoveOnly→AttackOnly→None→FocusMasterTarget，500ms 节流）、`S.ChangeAMode`/`S.ChangePMode` 原版提示文案；行会敌对/宠物模式 AI 与武器诅咒/祝福油数值机制已按 C# 对齐（2027-01-02 续十三：`pet_player_target` 主人链/主人 AMode/安全区判定与宠物击杀不走 PK 结算、祝福油 TryLuckWeapon 诅咒/幸运/无效果三选一与 PK 击杀 1/4 概率武器诅咒、装备 `AddedStats` 全键聚合进派生属性）。
- [ ] 怪物特殊 AI：`Server/MirObjects/Monsters/*.cs` 中 200+ 特殊怪（BOSS 阶段、召唤、远程、毒素、麻痹、冰冻、反伤、爆炸、分裂、遁地等），目前只实现通用近战/远程与中毒。
- [~] 死亡/复活流程：服务端已对齐 `S.Death`/`S.ObjectDied`、`DeathDrop`（装备 1/30、背包堆叠 `RandomomRange(10,8)`、单件 1/10）与 `RedDeathDrop`（PK>200 背包全掉）、`C.TownRevive`→`S.MapChanged`/`S.Revived`/`S.ObjectRevived`（红名进 PK 监狱）及 `DontDeathdrop`/`BreakOnDeath`/`WeddingRing` 保护；客户端已接入 `S.Death` 后 Die→Dead 死亡动画、动画结束弹原版 DiedTip 城镇复活确认框（Yes 发 `C.TownRevive`）、死亡期间禁止移动/攻击/施法、`S.Revived` 复活特效与 `S.ObjectRevived` 复活动作（其他玩家死亡后保留尸体对象待原地复活）、复生术 `S.RequestReincarnation` 确认框（Yes 发 `C.AcceptReincarnation`）与 `S.CancelReincarnation` 关闭、`S.ColourChanged`/`S.ObjectColourChanged` 名字颜色、`S.ObjectHidden` 半透明隐身；服务端进游戏补发自己的 `ColourChanged`，视野同步补发其他玩家的 `ObjectColourChanged`；租赁/封印保护与死亡后原地复活药水等交互未实现。
- [~] 掉落归属、组队分配、经验组队加成与掉落物超时清理已于 2027-01-01 续十落地（`GroundItem.owner_session` 60 秒归属拾取校验含同组豁免、`ReduceExp` 等级差衰减 + `partyExpRate` 按 `DataRange(16)` 内等级比例分摊、地面掉落 30 分钟/死亡掉落 120 分钟超时删除）；金币组队加成（C# 无此机制，金币默认不掉落直接入击杀者包的 `DropGold=false` 路径）未接入。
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
- [x] 战士剑术通过 `Attack.spell` 在普攻中释放（2027-01-01 已接入 `HumanObject.Attack` 的开关/蓝量/攻杀自动开启/被动与剑术范围清扫；客户端按 `SpellToggle` 填入 `Attack.Spell`，但尚无武器技能开关 UI）。
- [~] 治疗/群疗/增益/减益/传送/召唤/单体与范围伤害：FireBall(31)/GreatFireBall(34)/ThunderBolt(36)/FlameDisruptor(47)/Healing(61)/SoulFireBall(64) 已逐条对齐（真实 `MagicInfo` 威力/倍率/银行家舍入、`CanFly`、`Undead` ±1.5、`GetAmulet` 读装备栏 14 槽并扣符 `S.DeleteItem`、`Healing` 延时累加 `HealAmount` 后按 `5+Level/10+HealAmount/10` 回血、延时单体 `MAC` 魔法躲避/防御/暴击与死亡掉落）；阶段 34 续作补齐 HellFire(35)/FireBang(38)/Lightning(40)/ThunderStorm(42)/IceStorm(46)/FlameField(49)/MassHealing(75)（`Map.CompleteMagic` 延时 500ms：HellFire 4 步 +100ms/3 级三线/`ValidPoint` 停；FireBang/IceStorm 3×3 可走格；Lightning 6 格每格首个可攻击目标；ThunderStorm 5×5 非不死 `/10`、FlameField 全额；MassHealing 3×3 友方未满血累加 `HealAmount`；`spellTargetLock` 取目标当前位置）；阶段 35 补齐 Buff 基础设施（完整 `BuffType`/`BuffInfo`/叠层/每 1000ms 计时/安全区暂停/`S.AddBuff`/`S.RemoveBuff`/`S.PauseBuff`/`S.ObjectEffect`）与 `SpellObject` 框架、群攻群疗宠物目标；阶段 36 把剩余 21 个道士技能全部从 `legacy_effect` 替换为真实实现（EnergyRepulsor(72)、Poisoning(63)、SummonSkeleton(65)/SummonShinsu(78)/SummonHolyDeva(80) 真实怪物表召唤与扣符/上限/重定位、Hiding(67)/MassHiding(68)/SoulShield(69)/BlessedArmour(71)、Purification(74)、Revelation(70)、PoisonCloud(83)、TrapHexagon(73)、Reincarnation(79) 全时间线、Hallucination(76)、EnergyShield(84)、UltimateEnhancer(77)、Plague(82)、Curse(81)、PetEnhancer(85)、HealingCircle(86)），并补真实 `PoisonList`/`MonsterBuff`/`GetAmulet`/`GetPoison`/`ConsumeItem`、`S.Poisoned(96)`/`S.ObjectPoisoned(97)`/`S.ObjectHidden(147)`/复生包(108/109/207/208) 与 PoisonCloud/HealingCircle/TrapHexagon/Reincarnation 的 `SpellObject` 分支；2026-12-27 又补齐火墙(39)、寒冰掌(41)、魔法盾(43)、魔力强化(51)、冰刺术(53)、天霜冰环(50)、流星打击(52)、风暴逃脱(55) 与瞬息移动(37)（含 `FIREWALLLIMIT/FIREWALLCOUNT` 火墙批次数上限、`DamageReductionPercent` 减伤与受击缩短护盾时长、`ManaPenaltyPercent`/`TeleportManaPenaltyPercent` 蓝耗惩罚、`ActiveBlizzard` 5×5 地面法术与受击/换图/到期清除、寒冰掌火球延迟与命中后 SLOW/FROZEN、冰刺术正前 3×3 近/远伤害与 SLOW/FROZEN、风暴逃脱 5×5 全额伤害与 +750ms 概率换点及特效、`NOTELEPORT` 地图限制、绑定地图随机落点与延后换图队列、客户端施法落点取鼠标格/目标格）；2027-01-01 补齐圣言术(44)（限不死系怪物、两级随机、+500ms 击杀掉落/经验/`LevelMagic`、宠物主人染棕）与吸血术(45)（+500ms 单体 MAC 伤害，`VampAmount` 累加与每 500ms 最多 10 点延时回血），同日续作补齐法师抗拒火环(32)（与 EnergyRepulsor(72) 共用 `Repulsion`，怪物按 `MonsterInfo.CanPush` 拦截）、诱惑之光(33)（+500ms `ElectricShock`：`Random.Next(4-Level)` 门槛、麻痹 `ShockTime`、`Level+2`/`CanTame`/`MaxBossTames`、`Random.Next(Level+20+Level*5)` 二次概率、宠物上限 `Level+2`、`Random.Next(rate)` 驯服并转为主人宠物，`MonsterInfo` 新增 `可推动/可驯服/是Boss` 列）与分身术(48)（已有存活分身 +500ms 解散，否则 `LevelMagic` 后按真实怪物表 `分身` 生成 0 级宠物并 +500ms 落在朝向前一格，不可走回退施法者脚下，`NoPets` 地图提示）；2027-01-01 把战士(1-17)/刺客(91-107)/弓手(121-141)全部技能从 `legacy_effect` 替换为显式分支（`attempt_cast` 约 30 个新分支 + `complete_warrior_magic` 延时结算：护体神盾/狂暴/怒火/金刚不坏/困魔咒/狮吼功/逐日剑法/野蛮冲撞/狂风斩、急速/轻身/天霜剑/移形换位/月光/暗影/陷阱/施毒剑/新月斩/血凤击/猫舌/瞬步、直刺/双重/吸血/施毒/致残/喷火/爆炸陷阱/延时爆炸/集中/元素箭/元素屏障/束缚箭/召唤兽/石陷阱/万兽朝宗/后撤；`process_spell_objects` 补 `Trap` 存在判定与 `ExplosiveTrap` 触发爆炸；`spell_toggle` 处理 `C.SpellToggle(69)`；普攻 `player_attack` 接入 `Attack.spell` 解析、`FatalSword/MPEater/Hemorrhage` 被动与`Slaying/DoubleSlash/Thrusting/HalfMoon/CrossHalfMoon/TwinDrakeBlade/FlamingSword` 修正及剑术范围清扫；`derived_stats` 补 `RefreshSkills`；新增 11 个服务端协议与 `C.SpellToggle`，SDL3 客户端追踪 `SpellToggle` 填入 `Attack.Spell`）。2027-01-01 续作补齐剩余 5 项：`FastMove(54)` 按 C# `default: cast=false` 显式空处理、`Focus(121)` 接入远程普攻（命中率翻倍/`Spell=Focus`/`LevelMagic`）、`Meditation(126)` 命中后 `GatherElement` 收集元素球（`obtain_element` 首调创建 `player_skills` 条目）、`Portal(152)` 双传送门 `SpellObject`（`TickSpeed=2000`、`Value` 次数递减、Despawn 联动清除配对门）、`BattleCry(153)` 5×5 阈值判定（`MonsterInfo.CoolEye` 取数据库反隐列，`==100` 免疫）；新增 `counter_attack_cast` 并在怪物/玩家命中玩家时触发战士 `CounterAttack` 被击反击（延时到 `AttackTime` 结算 AC 伤害）；`MonsterInfo` 新增 `cool_eye` 字段。剩余缺口：客户端武器技能开关 UI 已于 2027-01-01 续九接入（被动无动作/切换型/激活型 + 技能栏角标）；`AliveTime`/同名 `Recall`（续八）、`BattleCry` 目标锁定（续六）均已落地。2027-01-01 续二：远程普攻改为 C# 延时弹道两段式（`GetRangeAttackPower` → `ApplyArcherState` → 命中率掷骰，命中排 `distance*50+550ms` 的 `DelayedType.Damage`（`ACAgility` + damageWeapon=true，由 `CompleteAttack` 结算：`FatalSword` 转 Agility、命中训练剑术并扣武器持久），未命中排 `DelayedType.DamageIndicator` 延时 Miss 飘字）；弓手箭矢 Buff 链路核对与 C# 一致（`VampireShot`/`PoisonShot` 命中 40% 上 Buff、`CrippleShot` 3×3 消耗 Buff 追加吸血/绿毒、`OneWithNature` 消耗 Buff 施加吸血/绿毒后 1 秒过期）。2027-01-01 续三：近战普攻也改为同一两段式——`player_attack` 命中即排 +300ms 的 `WeaponDamage`（原 `RangedDamage` 更名，近战/远程共用 `CompleteAttack` 结算：扣血/护甲/暴击、死亡掉落经验、`Fencing/SpiritSword` 训练、武器持久、`GatherElement`、PvP 的 PK 结算/受击缩短护盾/反击），被动（不死系圣属性/`FatalSword`/`MPEater`/`Hemorrhage` 中毒/隐身加成/技能 `GetDamage`）仍在攻击时即时生效，剑术范围清扫（Thrusting/HalfMoon/CrossHalfMoon）按 C# 保持即时结算；删除旧纵切伤害公式与 `pk::player_melee_damage` 即时命中分支。2027-01-01 续四：挖矿（Mining）分支按 C# `Attack:3344-3420` 实现——`spell=None` 打矿墙走挖矿（鹤嘴锄 `CanMine`/`Items."可挖矿"` 列 + 持久 > 0 + `MapInfo` 的 `MINE(n)`/`MINEZONE(X,Y,范围,编号)` 矿区判定），矿点 `StonesLeft` 递减、`HitRate+武器准确*10` 碎屑判定（脚下 Rubble(201) 法术对象 5 分钟，`DelayedType.Mine` +400ms 广播 `S.MapEffect(141){Mine=12}` 且碎屑方向 +1 广播 `ObjectSpell`）、`DropRate` 产出矿石（slot 段命中、持久 `(min+rand(range))*1000`、`BonusChance` 追加）入包、`DamageItem(5+rand(15))` 扣武器持久；矿点耗尽按 `SpotRegenRate` 分钟再生随机 `MaxStones` 次（C# `MineSet` 两套默认配置内建）。剩余缺口更新：`MineRatePercent` 挖矿产出加成与客户端挖矿动画（`MapEffect`）已于 2027-01-01 续五接入（装备 `属性_挖矿速度%` + Buff `stats[103]` 聚合）；弓手召唤兽 `AliveTime`/同名 `Recall` 仍未建模；`BattleCry` 怪物目标锁定已于 2027-01-01 续六接入（`Monster.forced_target_session`，按 `MonsterObject.Process:1325-1326` 校验清除）。
- [~] 施法表现与音效：客户端按 `S.Magic{Cast:true}`/`S.ObjectMagic` 播放原版施法动作/特效/音效，并已按 C# `GameScene.UseSpell` 发送 `Location`（锁定目标格或鼠标所在格）与 `Direction`（目标/鼠标方向），地面技能落点不再固定 (0,0)；服务端已广播 `S.ObjectMagic`（含 `Cast`/`Level`/`TargetID`/`SecondaryTargetIDs`），阶段 35 已补 `S.ObjectEffect{Critical}`（暴击）与 `S.ObjectEffect{Healing}`（群疗/吸血治疗飘字）；2027-01-01 客户端消费全部剩余 `ServerMessage`（`LevelChanged`/`ObjectLeveled`/`GainedGold`/`MagicLeveled`/`MagicDelay`/`RemoveMagic`），按 `CastTime + Delay` 做本地施法冷却提示；其余特效编号与音效表仍待逐技能接入。
- [~] 持续光效（魔法盾/元素护盾/能量盾等 `SpellObject` 循环特效）、飞行投射物、地面持续法术（火墙/毒云/火雨等）：阶段 35 已补齐 C# 原版 `S.ObjectEffect(124)`/`S.ObjectProjectile(125)`/`S.ObjectSpell(149)` 协议与 `SpellObject` 框架（生成广播、逐跳结算、到期/施法者离线移除、火墙 tick 伤害），Rust 扩展金币/属性包已迁移到 287–291 释放 124–127；阶段 36 已让道士 PoisonCloud(83)/HealingCircle(86)/TrapHexagon(73)/Reincarnation(79) 在施法分支调用 `spawn_spell_object` 并实现对应 `ProcessSpell`/到期分支；但 `ObjectProjectile` 仍未发射，爆裂陷阱/传送门/火雨等其余 `SpellObject` 分支、客户端特效表现尚未接入。
- [~] 完整 Buff 类型：阶段 35 已实现 C# 完整 `BuffType` 枚举、59 项 `BuffInfo` 静态表、`CharacterBuff` 完整字段、`BuffStackType` 叠层、`ProcessBuffs` 1000ms 计时与到期广播、`PauseInSafeZone` 安全区暂停（`S.PauseBuff`）、`RefreshBuffs` 属性叠加（`derived_stats` 遍历未暂停 Buff）；阶段 36 已接入真实 `Hiding`/`SoulShield`/`BlessedArmour`/`UltimateEnhancer`/`Curse`/`EnergyShield`/`PetEnhancer` 等 Buff 与 `MonsterBuff`、中毒速率（红毒降甲/晕毒增伤按层数）与 `player_blocked_move`/`player_blocked_cast`/`monster_incapacitated`；剩余是法师/战士等其它技能逐条替换、麻痹/冰冻/眩晕对怪物 AI 行动与客户端 Buff 图标/持续时间完整同步，`Teleport/Blink/StormEscape` 传送落点未对齐，玩家 SLOW 毒 `GetDelayTime` 翻倍未接入。
- [~] 目标锁定与预判、施法打断/冰冻麻痹无法施法、技能冷却 UI：`MagicKey` 快捷键绑定与 `FireBang/IceStorm/MassHealing` 的 `spell_target_lock` 取目标当前位置/空目标回退请求坐标已对齐；阶段 35 已给角色/怪物加 `OperateTime` 字段与 `reset_operate_time`（`target.OperateTime = 0`）辅助，但世界 tick 仍逐对象处理、尚未按时间片跳过；阶段 36 已建模玩家 `player_blocked_move`/`player_blocked_cast` 与怪物 `monster_incapacitated`（麻痹/冰冻/眩晕/幻觉）；`SkillGainMultiplier`（2027-01-02 续十二已接入：基础 1、佩戴 `特殊_技能` 物品置 3、`BuffType.Skill` Buff 累加，`LevelMagic` 满级 255×倍率 unchecked 回绕；师徒分支为 C# 原版恒假 dead code 保持一致）与行会战 `war` 判定（2027-01-02 续十二已接入：`C.GuildWarReturn(86)`/`S.GuildRequestWar(175)` 会长扣 3000 金币宣战 180 分钟、GM `@STARTWAR`、PK 结算对在战/FIGHT 地图击杀豁免并提示「你受法律保护。」、world tick 到期结算广播；NPC RequestWar 链接原版脚本未使用暂未接入）。
- [ ] 逐技能对齐 C# `PlayerObject.CheckMagic`/`BeginMagic`/`SpellObject` 剩余技能：具体伤害公式、范围形状、效果帧与音效表。

### 5. NPC 对话框
- [x] 服务端脚本引擎扩展：`CHECKGENDER`、`CHECKCLASS` 支持英文/中文职业名、`CHECKITEM`/`CHECKEQUIP` 按真实背包数量、`GIVESKILL`、`[Types]` 商品类型限制；保留 `LEVEL/CHECKGOLD/CHECKPKPOINT/RANDOM/CHECKMAP/HASBAGSPACE`、`GIVEITEM/TAKEITEM/GIVEGOLD/TAKEGOLD/GIVEEXP/GIVEHP/GIVEMP/PLAYSOUND/LOCALMESSAGE/MOVE/GOTO`。
- [x] 原版 `NPCDialog` 外观：`Prguse/384`（≤8 行）/`Prguse/385`（可滚动）、逐行 8 行分页、行距 18、关闭按钮 `Prguse2 360/361/362`、上/下翻页按钮 `Prguse2 197/198/199` 与 `207/208/209`、滚动条 `205/206`、鼠标滚轮/滚轮翻页。
- [x] 文本格式：`<文字/@KEY>` 内联可点击文字（悬停红/普通黄）、`{文字/颜色}` 着色（原版 NPC 常用命名颜色）、`<<文字/@KEY/Color>>` 大按钮（`Title 841/842/843` 纵向列表、`Title 836-840` 背景与 footer）、`<$USERNAME>/<$LEVEL>/<$NPCNAME>` 服务端替换。
- [x] 点击 5 秒防连点（C# `GameScene.NPCTime`）、`@exit` 关闭并清理 NPC 状态。
- [~] `[MONSTER:idx]`/`[NPC:idx]`/`[ITEM:idx]` 富链接与悬浮提示、`NPCRequestInput` 输入框（`NPCConfirmInput`）已接入（2026-12-27）；`(文字/动作)` 链接未接入。
- [~] NPC 脚本高频指令：`SET`/`CHECK`、`CHECKQUEST`、`MONGEN`/`PARAM1-3`/`CHECKMON`/`MONCLEAR`、`ISADMIN`、`GIVEPET`/`CLEARPETS`/`REMOVEPET`/`PETCOUNT`/`PETLEVEL`/`CHECKPET`、`CONQUESTGUARD`/`GATE`/`WALL`/`CONQUESTOWNER`/`AFFORD*`/`CONQUESTREPAIR` 已接入；`CHECKHUM`、`GIVEBUFF`、`CHANGELEVEL`、`CHANGEHAIR`、`#INSERT/#INCLUDE`、Lua 等未接入。
- [~] 特殊页：`@STORAGE`（80 格账号仓储面板）、`@BuyBack`、`@PEARLBUY` 珍珠商店、`@BUYUSED` 二手列表已接入；任务、合成 `@CRAFT`、精炼 `@REFINE`、觉醒、寄售 `@MARKET`、宠物、坐骑、英雄、钓鱼、排行榜、转盘等特殊页仍无对应面板。

### 6. 商品显示与购买
- [x] 协议：`C.BuyItem(51)` / `C.SellItem(52)` / `C.RepairItem(54)` / `C.SRepairItem(56)`；`S.NPCGoods(102)` / `S.NPCSell(103)` / `S.NPCRepair(104)` / `S.NPCSRepair(105)` / `S.SellItem(111)` / `S.RepairItem(113)` / `S.ItemRepaired(114)`。
- [x] 服务端：`[Trade]` 商品列表带唯一编号/数量/价格与 `Rate`；`@BUY`/`@BUYSELL`/`@BUYNEW`/`@BUYSELLNEW` 下发 `NPCGoods`，`@SELL` 下发 `NPCSell`，`@REPAIR`/`@SREPAIR` 下发 `NPCRepair`/`NPCSRepair`；校验 NPC 页面、当前地图与 `DataRange(16)` 距离、金币、背包格与负重；扣除金币发 `LoseGold`，给予物品发 `GainedItem`；堆叠商品支持购买数量；价格改用原版 `Price()/RepairPrice()` 公式并按 Rate 截断。
- [x] 出售：`SellItem` 校验 NPC 页面/距离/`[Types]` 限制/绑定，按 `Price/2` 加成金币（`GainGold`），部分数量从堆叠扣除，返回 `SellItem{success}`。
- [x] 修理：普通修理按 `RepairPrice * Rate` 扣金币并把持久补满且上限下降 1/30，特殊修理费用 ×3；回 `ItemRepaired`。
- [x] 客户端原版 `NPCGoodsDialog`：`Prguse/1000` 位于 `(0, NPC 对话框高度)`，8 行商品（`MirGoodsCell` 布局：图标 40×32、名称、数量、价格、新物品角标、页码滚动条 219/49..282、关闭 `Prguse2 360`、购买按钮 `Title 312/313/314` 位于 `(77,304)`），单击选中、双击/购买按钮购买，同模板多包装进入子列表，滚动条/滚轮翻页。
- [x] 客户端 `NPCDropDialog`：`Prguse2/351` 位于 `(264, NPC 对话框高度)`，用于出售（`PanelType.Sell`）、普通修理（`Repair`）、特殊修理（`SpecialRepair`），从背包或腰带点选物品后确认（Hold 自动确认），显示名称与费用。
- [x] 客户端 `MirAmountBox`：堆叠商品购买数量框（`Prguse/238`、输入框、OK/Cancel/关闭、回车/Esc、最大值钳制与颜色校验），购买背包随 NPC 对话框贴右显示。
- [x] 买回：`@BuyBack` 下发会话级买回列表，`BuyItem` 按原 UniqueID、原耐久买回并从列表移除；出售时最多保留 20 条。
- [ ] 商品附加属性隐藏（`HideAddedStats` 字段已下发但提示尚未隐藏）、珍珠/金币双货币商店（`NPCPearlGoods`）、二手商品（`@BUYUSED`/`UsedGoods`）、合成/精炼/觉醒/仓库/寄售/任务等特殊页、商店限购/补货、NPC 输入框与富链接悬浮提示。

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
- [~] 绑定/诅咒/灵魂绑定（服务端已按 C# 对齐穿戴/卸下/死亡掉落/出售/交易/丢弃保护与神水解锁；祝福油/诅咒数值机制已于续十三对齐，租赁与限时装备未实现）、邮寄附件、物品过期。

### 世界与战斗
- [ ] 地图事件（门/机关 `Opendoor`、地震、天气、昼夜 `TimeOfDay`）、地图安全区/禁止复活/禁止瞬移等属性完全生效。
- [ ]  monsters 全 AI：`Monsters/*.cs` 200+ 类的特殊技能：召唤、瞬移、隐身、反隐、盾、狂暴、分裂、死亡爆炸、毒雾、蛛网、陷阱、攻城怪物、攻城守卫/城墙/城门。
- [ ] 怪物掉落表完整解析（`Envir/Drops` 已读取但部分字段如 `Quest`、`Group`、`Random`、`Bind` 未实现）与掉落归属。
- [ ] 组队/行会/师徒/婚姻的完整战斗加成、经验分配、拾取分配。
- [ ] 攻城（Conquest）完整系统：城墙/守卫/城池归属/税收/攻城时间。
- [ ] 怪物围栏/刷怪点 `TICKS`/`SAVETIME` 边界与 `RespawnSaves` 过期清理已有基础，`RespawnTick` 细节待对照。

### 社交与系统
- [~] 行会完整功能：行会战已接入（2027-01-02 续十二：宣战/到期/战争豁免）；行会仓库、行会 BUFF、联盟、领地、行会等级经验未实现。
- [ ] 邮件附件收取/发送附件/邮件锁定/过期与寄售市场（`ConsignItem`/`Market*`）。
- [ ] 好友、黑名单、师徒、婚姻已有基础交互，缺离线消息/亲密度/排行榜等。
- [ ] 排行榜、公告、在线奖励、签到、充值/商城（`Gameshop*`）、举报/客服（`ReportIssue`）。
- [ ] 任务系统（`QuestDialogs`/`QuestInfo`/`AcceptQuest`/`FinishQuest`/`ShareQuest`）。
- [ ] 英雄系统（`Hero*`）、宠物系统（`IntelligentCreature*`）、坐骑、钓鱼、宝石镶嵌、装备展示、变身。
- [~] 客户端设置：`Mir2Config.ini` 已按 C# `Client/Settings.cs` 读写本客户端已接入的子集（`DoorAnimation`、`Volume/Music`、`SkillMode/SkillBar/Effect/DropView/NameView/HPMPView/TransparentChat/NewMove/UIScalePercent`、8 项聊天过滤、`AccountID/Password` 预填与自动登录、`[Network] UseConfig`），退出与切换窗口缩放时保存；保留注释/未知键/只读项。仍缺 `KeyboardLayoutDialog`、`GraphicsDialog` 完整分页（全屏/ScaleMode/文字后端/后处理）与自动吃药/自动拾取/自动回收/辅助设置。
- [ ] 客户端 UI：窗口拖动、面板置顶层序完整对齐 C# `Sort=true`、自动寻路复杂地形、小地图标识完整、`NoticeDialog`/`CompassDialog`/`TimerDialog`/`RollDialog`/`SocketDialog`。

## 说明

- 阶段 35 已完成 P0 第 1–4 项（背包装备/绑定、PK/死亡复活、学习技能、释放技能与 Buff/SpellObject 基础）；2026-12-26 的后续工作完成了登录/选人/建角/开门动画对齐，以及 P0 第 5–6 项 NPC 对话/商品/购买/数量框/出售/普通修理/特殊修理/买回整条链路；阶段 36 已把 21 个道士技能全部从 `legacy_effect` 替换为真实实现，并补齐中毒/隐身/护盾/能量盾/诅咒/瘟疫/陷阱/毒云/治愈圈/召唤宠物/复生全流程及 96/97/108/109/147/207/208 协议。
- NPC 本轮改动摘要、关键函数、测试命令与后续优先级见 [HANDOFF_NPC.md](HANDOFF_NPC.md)；完整完成度矩阵见 [PARITY_AUDIT.md](PARITY_AUDIT.md)。其余条目按 `PARITY_AUDIT.md` 的 P0/P1/P2 顺序继续。
