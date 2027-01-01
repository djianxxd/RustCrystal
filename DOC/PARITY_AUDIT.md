# 原版 C# 服务端/客户端对照完成度审计

> 审计日期：2026-12-26  
> Rust 对照工作区：`F:/code/Mir2/rustcrystal`（审计时 `master` 已提交到 `9707ae9`，并含当前工作区改动）  
> 原版对照仓库：`F:/code/Mir2/Crystal`  
> 范围：只对照游戏服务端与游戏客户端；`Tools/`、`microgateway/`、原版 `LibraryEditor` / `LibraryViewer` / `Patcher` / `MicroGateway` 不在本表范围内。

## 0. 状态定义

| 标记 | 含义 |
|---|---|
| ✅ | 核心链路已实现，当前代码有明确协议/逻辑，并有测试或真实数据验证 |
| ◐ | 可运行纵切或仅覆盖常用子集；与 C# 原版相比仍有字段、分支、界面或系统缺口 |
| ⬜ | 尚未实现；或仅有协议占位/空处理/界面提示“暂未开放” |

本文件是**基于当前 Rust 源码的静态审计结果**，不是把 `DOC/UNFINISHED.md` 原样复制。`UNFINISHED.md` 是阶段 35 时的增量记录，部分条目已经被后续实现超越；两者冲突时以本文件和当前代码为准。

## 1. 结论摘要

- RustCrystal 已经是一个可运行的“原版数据 + 原版协议”纵切实现：登录选人、地图渲染、移动视野、刷怪、基础战斗、背包装备、交易、NPC 脚本、邮件、基础社交和一部分技能都能走通。
- 服务端明显领先于客户端：大量服务端包/逻辑已经存在，但 Rust 客户端没有对应界面、请求或响应处理。
- 与完整 Crystal 相比仍有数量级差距，最大的空白是：
  1. 200+ 怪物特殊 AI 基本未移植；
  2. 110 个可玩法术全部有显式逐技能分支或显式空处理（2027-01-01 补齐战士 1-17 / 刺客 91-107 / 弓手 121-141，并补齐 `FastMove(54)` 显式 `cast=false`、`Focus(121)`/`Meditation(126)` 远程/命中挂钩、`Portal(152)` 双传送门与 `BattleCry(153)` 阈值判定），`legacy_effect` 仅作未知技能号兜底；
  3. 客户端已接通 NPC 商店/出售/普通与特殊修理/买回、背包格操作（移动/合并/拆分/整理/丢弃与交易栏换位，2026-12-27 日志）、PK/宠物模式切换与死亡/复活/复生确认（2026-12-27），但仍缺任务/英雄/宠物/坐骑/钓鱼/行会战等大量界面；本表部分统计行为 2026-12-26 审计快照，最新进度见 `.workbuddy/memory/2026-12-27.md`；
  4. 仓库、精炼、合成/觉醒、租赁、寄售市场、商城、排行榜、攻城等完整系统未实现；
  5. 行会仅内存简化版，账号仍是演示级文本存储。

### 1.1 规模对照（审计时统计）

| 指标 | 原版 C# | 当前 Rust | 说明 |
|---|---:|---:|---|
| 服务端对象源码 | `Server/MirObjects` 238 文件 / 60,618 行 | `server/src` 约 1.9 万行生产代码（测试另拆到 `*_tests.rs`） | Rust 文件行数含注释，仅用于量级对照 |
| 怪物类文件 | `Server/MirObjects/Monsters` 212 文件 / 20,829 行 | 无逐类 AI 移植；仅通用怪物逻辑 | 外观枚举映射不算 AI |
| 客户端场景源码 | `Client/MirScenes` 46 文件 / 42,367 行 | `client/src/main.rs` + `ui.rs` + `gfx.rs` + `audio.rs` | C# `GameScene.cs` 单文件 13,509 行 |
| 客户端对话框 | `Client/MirScenes/Dialogs` 39 文件 / 25,445 行 | 约 18 个区域有对应绘制函数 | 很多是简化面板 |
| 协议消息类型 | `ClientPacketIds` 165 / `ServerPacketIds` 287 | `ClientMessage` 77 / `ServerMessage` 122 | Rust 含扩展包，不是 1:1 同名映射 |
| 可玩法术 | `Spell` 枚举 `<200` 共 110 项（含 5 个 custom） | 全部原版可玩法术均有显式对齐分支或显式空处理（2027-01-01）；`legacy_effect` 仅作未知技能兜底 | 无已知技能落入 `legacy_effect`；普攻已按 C# 改为两段式延时结算（近战 +300ms、远程 +`distance*50+550ms` 的 `DelayedType.Damage`，2027-01-01 续二/三） |
| 自动化测试 | 原版独立测试项目 | workspace 404 项串行通过（client 103、common 58、guiedit 24、microgateway 30、server 175、tools 14） | 本轮只审计服务端/客户端；测试数包含非审计范围 crate |

协议数量只能说明“消息覆盖面”，不能等同于功能完成度。例如 Rust 实现了 78 种入站消息，但其中 `BuyItemBack` 是空处理；反之一个复杂系统也可能只复用少数消息。

## 2. 服务端完成度矩阵

| 子系统 | 状态 | 已完成/已对齐 | 未完成/主要缺口 |
|---|---|---|---|
| 账号、登录、选角、会话 | ◐ | 原版注册/修改密码协议、登录、创建/删除角色（上限 4）、选角进游戏、角色名/账号/密码校验、角色最后登录时间；单账号单会话；阶段闸门；账号文本存档；自动建号改为显式演示开关（默认关闭） | 二级密码/安全锁、防沉迷、GM/账号管理；口令散列与明文 TCP 仍是演示级 |
| 静态数据加载 | ◐ | `Setup.ini`、`Mines.ini`（矿区产出配置，2027-01-01 续七）、`GameData.db`（物品/怪物/技能等）、`MapInfo.txt`、`.map`、`.Lib`、NPC 脚本、Drops、Routes、SpawnTick、MonsterRarity、ExpList、Localization | 原版完整配置面（任务、商城、租赁、行会战、自动回收等配置）未加载 |
| 地图、移动、传送、视野 | ◐ | 走路/跑步、格子可达性、换图、NPC 传送、大地图搜索/坐标传送、`DataRange=16`、视野增量同步、空间桶 tick 同步 | 地图门/机关 `Opendoor`、地震/天气/昼夜、地图事件脚本、全部 `MapInfo` 属性尚未生效 |
| 刷怪、巡逻、波次、稀有度 | ✅ | `RESPAWN`、路线巡逻、`ROUTE`、`TICKS`、`SAVETIME` 跨重启、`RespawnSaves`、玩家数波次倍率、`SpawnMultiplier`、稀有度缩放 | 特殊怪物自身 AI 不在此项；部分高级刷怪限制未覆盖 |
| 怪物 AI、宠物 AI | ◐ | 通用近战/远程、守卫、出生保护、移动/攻击冷却、巡逻、基础召唤兽随主人/攻击、部分 Buff/中毒 | 原版 212 个怪物类文件的特殊阶段、召唤、反伤、分裂、麻痹、冰冻、遁地、陷阱、攻城怪等绝大多数未移植；智能宠物系统未实现 |
| 普攻、远程、升级、耐久 | ◐ | 近战/弓手远程普攻均已按 C# 改为两段式延时结算（近战 `Attack:3246-3253` +300ms、远程 `RangeAttack` +`distance*50+550ms` 的 `DelayedType.Damage`（`ACAgility`、damageWeapon=true），由 `CompleteAttack` 结算：扣血/护甲/暴击、死亡掉落经验、`FatalSword` 转 Agility、命中训练剑术并扣武器持久、`GatherElement`、PvP 的 PK 结算/受击缩短护盾/`CounterAttack`，并按 `IsAttackTarget` 判定安全区；未命中远程排延时 Miss 飘字；武器技能被动（不死系圣属性/`FatalSword`/`MPEater`/`Hemorrhage`/隐身加成/技能 `GetDamage`）攻击时即时生效，剑术范围清扫即时结算）、挖矿分支（`Attack:3344-3420`：`spell=None` 打矿墙走 `Mining:` 标签——鹤嘴锄 `CanMine` + 持久 > 0 + `MineIndex`/`MINEZONE` 矿区判定，`StonesLeft` 递减、`HitRate+准确*10` 碎屑判定（Rubble 法术对象 5 分钟、`DelayedType.Mine` +400ms 广播 `S.MapEffect{Mine=12}` 且碎屑方向 +1）、`DropRate` 产出矿石（slot 段 + 持久 `(min+rand)*1000` + `BonusChance`）入包、`DamageItem(5+rand(15))` 扣武器持久；矿点耗尽按 `SpotRegenRate` 分钟再生，2027-01-01 续四；`DropRate + Stats[Stat.MineRatePercent]` 产出加成已聚合装备 `属性_挖矿速度%` 与 Buff `stats[103]`（2027-01-01 续五））；`BattleCry` 目标锁定（`Monster.forced_target_session`，2027-01-01 续六）、武器技能（刺杀/半月/十字半月/攻杀/双刀/双龙斩/烈火通过 `Attack.spell` 解析与 `C.SpellToggle` 开关，2027-01-01）、近战被动与剑术范围清扫、`RefreshSkills` 属性加成、装备耐久、经验与多级升级、背包/装备属性汇总 | 完整属性表与全部装备专属效果未对齐（`MineRatePercent` 挖矿产出加成已建模） |
| 施法系统 | ◐ | 死亡/时间锁/重试队列、冷却、MP 消耗、射程、熟练度升级、`S.Magic`/`ObjectMagic`；13 个基础/群攻技能 + 火墙(39)/寒冰掌(41)/魔法盾(43)/魔力强化(51)/冰刺术(53)/天霜冰环(50)/流星打击(52)/风暴逃脱(55)/瞬息移动(37)/圣言术(44)/吸血术(45)/抗拒火环(32)/诱惑之光(33)/分身术(48)（2027-01-01）+ 约 21 个道士分支显式实现；`Teleport` 支持 `NOTELEPORT`、绑定地图随机落点与延后换图队列；寒冰掌与冰刺术共用命中后 SLOW/FROZEN；StormEscape 复用延后换图并广播 `SpellEffect(23)`；吸血术 `VampAmount` 每 500ms 最多 10 点转入生命回复；抗拒火环复用 `Repulsion` 并读取 `MonsterInfo.CanPush`；诱惑之光按 `CanTame`/`IsBoss` 驯服为宠物；分身术按 `CloneName` 生成/解散宠物分身；2027-01-01 补齐战士(1-17)/刺客(91-107)/弓手(121-141)全部施法分支与 `complete_warrior_magic` 延时结算（野蛮冲撞/移形换位/后撤/逐日剑法/陷阱/爆炸陷阱/束缚箭/召唤/元素球/战斗模式），新增 11 个服务端包（`S.SpellToggle` 及冲刺/后撤/瞬步/`RemoveDelayedExplosion`/`SetBindingShot`）与 `C.SpellToggle` 开关 | 2027-01-01 续作补齐剩余 5 项：`FastMove(54)` 按 C# `default: cast=false` 显式空处理、`Focus(121)` 接入远程普攻（触发时命中率翻倍/广播 `Spell=Focus`/`LevelMagic`）、`Meditation(126)` 命中后 `GatherElement` 收集元素球、`Portal(152)` 双传送门 `SpellObject` 配对传送（`TickSpeed=2000`、`Value` 次数递减、Despawn 联动）、`BattleCry(153)` 5×5 阈值判定（`MonsterInfo.CoolEye` 取数据库反隐列，`==100` 免疫）；战士 `CounterAttack` 被击反击（`counter_attack_cast`，怪物/玩家命中触发、延时到 `AttackTime` 结算 AC 伤害）已接入；剩余缺口：麻痹/冰冻/眩晕禁止施法未完整建模；诱惑之光 `RageTime`/`TameTime` 与宠物名 `S.ObjectName` 广播未建模；弓手召唤兽存活时限（`AliveTime`）与同名 `Recall` 已于 2027-01-01 续八落地（`Monster.alive_until_ms` + 主人 15 格校验自毁、`RecallPet.to` 传送目标位置）；技能音效/特效表未全接（武器技能开关 UI 已于 2027-01-01 续九接入：被动无动作/切换型本地翻转+提示/激活型 MP 检查，技能栏角标） |
| Buff/中毒/SpellObject | ◐ | 59 项 `BuffInfo`、叠层/时长/安全区暂停、属性合并、`AddBuff/RemoveBuff/PauseBuff`；毒/绿毒/麻痹等基础；火墙/毒云/治疗圈等地面法术对象和 tick 框架 | 多数 Buff 仍只在少数技能中接入；常驻循环特效、完整投射物轨迹、全部状态图标/持续时间与客户端同步不足 |
| 背包、装备、物品格操作 | ◐ | 86 格定长背包、交换/合并/拆分/整理/刷新、穿戴/卸下、条件/腕力/负重、鉴定、绑定、诅咒、婚戒、持久、修理、拾取/丢弃、交易栏格操作 | 仓库/随身仓库未实现；英雄背包、鱼竿、精炼、镶嵌、装备强化/觉醒/降级/重置/合成、租赁、限时/过期、自动回收、任务背包未实现；客户端拖拽未接入 |
| 使用消耗品、技能书 | ◐ | 技能书前置校验/学习/回包；药水基础回复；神秘水解锁诅咒；部分卷轴基础 | 药品仍主要为旧纵切回包路径；卷轴各 Shape、随机传送/回城/祝福油等完整效果未对齐；`CanUseItem` 全量校验未覆盖所有物品类型 |
| 掉落、PK、死亡复活 | ◐ | 普攻/技能掉落、稀有度掉落加成；攻击模式六分支；PK 点与棕/黄/红名；安全区/NOFIGHT；死亡掉落；`TownRevive`；红名监狱；部分死亡保护 | 掉落归属/组队分配/金币经验组队加成/超时清理；行会敌对、宠物攻击模式、武器诅咒与祝福油数值、租赁/封印保护；原版完整掉落表字段（Quest/Group/Random/Bind 等） |
| 玩家交易 | ✅ | 面对面 1 格发起、10 格交易栏、金币、锁定/取消/断线归还、背包满邮件退回、交易栏格子操作、并发状态修复 | 仅客户端未接入格内移动/合并和图形化 `ChangeTrade` 开关；核心服务端闭环已可用 |
| NPC 脚本/对话 | ◐ | `SAY/ACT/ELSESAY/ELSEACT`、`IF`、`GOTO/CALL/GROUPGOTO`、`CHECK*`；当前约 10 类条件和 15 类动作；脚本热加载/递归扫描；服务端替换 `<$USERNAME>/<$LEVEL>/<$NPCNAME>`；客户端按原版 `NPCDialog` 解析 `<文字/@KEY>`、`{文字/Color}`、`<<大按钮/@KEY/Color>>` | 原版大量脚本命令（任务/变量/`CHECKQUEST`/`GIVEBUFF`/`CHANGELEVEL`/宠物/仓库/合成/精炼/商城等）未支持；NPC 输入、富链接 `[MONSTER/NPC/ITEM]` 悬浮提示、特殊页面未实现 |
| 商店、出售、修理 | ◐ | `NPCGoods/NPCSell/NPCRepair/NPCSRepair`；购买、买回（`@BuyBack` 列表 + `BuyItem`，保留耐久）、出售、普通/特殊修理；按原版 `Price()/RepairPrice()` 与 Rate 计价；类型限制、金币/背包/负重校验 | `BuyItemBack` 包仍空处理（原版客户端买回用 `BuyItem`）；二手/珍珠商店、限购/补货、合成/精炼/觉醒页、商品隐藏属性未实现 |
| 邮件 | ◐ | 发送/读取/领取/删除/锁定/费用；金币和物品附件；账号级收件箱持久化；背包满邮件退回 | 邮件过期/退信、全部锁定语义、邮件附件边界与客户端细节未完整对齐 |
| 好友、黑名单、备注、组队 | ◐ | 好友添加/删除/备注/拉黑、刷新；组队邀请/加入/移除/离队；基础面板协议 | 离线社交、亲密度、组队经验/金币/掉落分配、完整组队 UI 未实现；组队仅在线会话内存 |
| 婚姻、师徒 | ◐ | 请求/应答/离婚/允许/取消、角色 `lover_index`/`mentor_index` 等持久化字段、基础客户端面板 | 原版亲密度、师徒等级/技能/奖励、离线消息和完整关系界面未实现 |
| 行会 | ◐ | 创建、公告、成员、基础职位显示、行会聊天相关字段、`GuildStatus/GuildNoticeChange/GuildMemberChange` | 仅内存结构；行会等级/经验/仓库/Buff/战盟/领地/宣战/成员权限/离线保存缺失 |
| 任务、英雄、智能宠物 | ⬜ | 无对应完整服务端系统 | `Quest*`、`Hero*`、`IntelligentCreature*` 均未实现（技能树里的召唤兽不等于智能宠物系统） |
| 仓库、精炼、合成、觉醒、镶嵌、租赁、时装/翅膀/变身 | ⬜ | 无对应消息/系统 | `Storage*`、`Refine*`、`CombineItem`、`Awakening*`、`Socket*`、`ItemRental*`、`EquipSlotItem`、时装/翅膀独立槽等 |
| 行会战、攻城、领地、城门/城墙/机关 | ⬜ | 无完整系统 | `ConquestObject`、`GuildTerritoryPage`、城门/城墙、攻城时间/税收/领地归属等 |
| 寄售市场、商城、排行榜、举报、在线奖励、自动回收 | ⬜ | 无完整系统 | `ConsignItem`/`Market*`、`Gameshop*`、`GetRanking`、`ReportIssue`、自动回收/自动出售/自动拾取等 |
| 持久化、并发、运维 | ◐ | 后台单写线程 + 原子替换账号/刷怪存档；有界会话队列；视野事件和空间桶；egui 管理窗口/日志/数据预览 | 账号仍是文本格式；全局 `RuntimeState` 单锁；没有 SQLite 事务/服务器集群/完整 GM 工具；账号密码散列非生产级 |

## 3. 客户端完成度矩阵

| 子系统 | 状态 | 已完成/已对齐 | 未完成/主要缺口 |
|---|---|---|---|
| SDL3 窗口、输入、渲染、音效 | ✅ | 1024×768 画面、键鼠/文本输入、`.Lib` 纹理、瓦片地图、纸娃娃/怪物/NPC/尸体/地面物/金币、伤害飘字、基础施法特效与音效 | 常驻循环特效、投射物飞行、骑乘/垂钓/弓手专属动作完整表、部分刺客/弓手图库缺失回退 |
| 登录、注册、选角 | ✅ | 版本握手后才显示登录框；登录 OK/Account/Pass/ViewKey/Close 五个按钮真实可用（注册 8 字段、修改密码 4 字段、软键盘）；19 帧×100ms 开门动画（`[Graphics] DoorAnimation=False` 时直接进选人，同 C# `LoginScene`）；选角排序/最后在线时间/FadeIn/16 帧×250ms 动画；新建 5 职业×2 性别与完整说明；删除二次确认并输入角色名；开始游戏转圈与失败恢复；读取 `Mir2Config.ini` 的 `AccountID/Password` 预填并在非空且合法时握手后自动登录 | 登录器（NMain/LauncherUi，游戏客户端之外）的账号列表/自动启动；部分错误提示仍用简版消息框/状态字段 |
| 地图、大图、小地图、寻路 | ◐ | 地面/中景/前景/大物体动画、小地图面板、大地图搜索/点选、A* 点击寻路、坐标传送请求、刷怪点/地图标记 | 复杂地形全量对齐、全部地图图标、门/机关交互、地图事件显示 |
| HUD、聊天、属性、装备、背包、技能、Buff、帮助 | ◐ | 主菜单、聊天/过滤/滚动、快捷栏、小地图/耐久、属性面板、装备槽、背包分页、技能页、Buff 面板、帮助、数据预览 | 大量原版二级界面/交互未接；面板拖动和窗口置顶排序；部分按钮只提示“暂未开放” |
| 背包/装备交互 | ◐ | 点击使用/穿戴/卸下；药品/装备基础显示；86 槽定长背包点选移动/合并（同模板未满堆叠）、Shift+左键数量框拆分、整理按钮、选中物品点地图丢弃；消费 `MoveItem/MergeItem/SplitItem/SplitItem1/InventoryRefresh/DropItem/UseItem` 回包 | 真·拖拽悬停图标、`MagicKey` 快捷技能绑定 UI、装备栏护符合并 UI；`Storage` 仓储、`HeroInventory`/`Fishing`/`Refine` 网格与 `EquipSlotItem`（服务端对应系统未实现） |
| 交易界面 | ◐ | 邀请/接受、放入/取回、金币、锁定/确认/取消、交易栏与对方栏显示；交易栏内左键选中换位、同模板未满堆叠合并（`C.MoveItem`/`C.MergeItem`）并消费回包 | 不发 `ChangeTrade`（仅 `@allowtrade`）；部分服务端回包/状态细节 |
| NPC 对话、商店、修理 | ✅ | 原版 `Prguse/384/385` 对话框、8 行正文/换行/滚动/悬停按钮/命名颜色/大按钮；行内 `<@KEY>` 与 5 秒防连点；`NPCRequestInput`/`NPCConfirmInput` 输入页与 `MirInputBox`；`[MONSTER/NPC/ITEM]` 富链接悬浮提示；`Prguse/1000` 8 行商品面板、去重/包装子列表；`@PEARLBUY` 珍珠商店（`S.NpcPearlGoods`）与 `@BUYUSED` 二手列表；`Prguse2/351` 出售/普通修理/特殊修理面板、背包点选与 Hold、费用预览；`MirAmountBox` 堆叠商品数量框；`@STORAGE` 80 格账号仓储面板；买回走 `@BuyBack` + `BuyItem` | 商店限购/补货 `Settings.GoodsOn`、合成/精炼/觉醒/任务等特殊页与任务对话未实现 |
| 社交界面（好友/组队/婚姻/师徒/行会/邮件） | ◐ | 好友/备注/组队/关系/行会/邮件写信/读信/领取等面板和部分交互 | 行会/关系/邮件高级功能、完整权限、行会战/领地、部分回包未消费 |
| PK 模式、死亡/复活、转生交互 | ◐ | 服务端已有模式、死亡、回城复活、转生协议逻辑；客户端 `Ctrl + H` 循环 `ChangeAMode`（300ms 节流）、`Ctrl + A` 循环 `ChangePMode`（500ms 节流）并显示原版模式提示；`S.Death` 播放 Die→Dead、动画播完弹 DiedTip（Yes 发 `TownRevive`）、死亡期间禁止移动/攻击/施法；`S.Revived`/`S.ObjectRevived` 复活动作与 `Magic2/1220` 光效；`S.RequestReincarnation` 确认框（Yes 发 `AcceptReincarnation`）与 `S.CancelReincarnation` 关闭；`ColourChanged`/`ObjectColourChanged` 名字颜色、`ObjectHidden` 半透明隐身；服务端视野同步补发其他玩家颜色 | 原版独立双弹窗（DiedTip 与复生确认同时存在）简化为单模态确认框；无图形模式按钮（沿用原版快捷键）；行会战名字颜色、死亡掉落展示、原地复活药水交互未实现 |
| 任务、英雄、智能宠物、坐骑、钓鱼、攻城/领地、寄售、商城、排行榜、举报、精炼、觉醒、合成、租赁 | ⬜ | 无对应界面/面板 | 原版 `QuestDialog`、`HeroDialogs`、`IntelligentCreatureDialogs`、`MountDialog`、`FishingDialog`、`GuildTerritoryDialog`、`TrustMerchantDialog`、`GameshopDialog`、`RankingDialog`、`ReportDialog`、`SocketDialog`、`ItemRental*` 等未实现 |
| 设置、按键、辅助 | ◐ | `Mir2Config.ini` 子集读写（`client/src/config.rs`）：`DoorAnimation`、音量、`SkillMode/SkillBar/Effect/DropView/NameView/HPMPView/TransparentChat/NewMove/UIScalePercent`、8 项聊天过滤、`AccountID/Password` 自动填充与自动登录、`[Network] UseConfig`；保留注释/未知键/BOM/CRLF，缩放切换即时保存、退出保存；游戏内选项面板（技能模式/技能栏/特效/掉落名/角色名/HP 文本/音量条/窗口缩放） | `KeyboardLayoutDialog`、GraphicsDialog 完整分页（全屏/ScaleMode/文字后端/后处理）、自动吃药/自动拾取/自动回收/辅助设置未实现 |
| 协议响应完整性 | ✅ | 全部 `ServerMessage` 变体在客户端有匹配分支（2027-01-01 补齐 `LevelChanged`/`ObjectLeveled`/`GainedGold`/`MagicLeveled`/`MagicDelay`/`RemoveMagic` 以及 `SpellToggle`/冲刺/后撤/瞬步/`RemoveDelayedExplosion`/`SetBindingShot`，移除兜底 `_` 分支），并实现技能冷却提示与 `SpellToggle` 武器技能状态跟踪 | 部分回包仅做最小状态更新（如 `RefreshItem`/`PauseBuff` 无界面表现）；`RemoveDelayedExplosion`/`SetBindingShot` 仅有空占位；客户端发送侧仍有 `MagicKey`/`ChangeTrade`/`BuyItemBack` 三个变体未发，且无武器技能开关（半数以上需要 `C.SpellToggle` 主动开启）的交互 |

## 4. 原版客户端 Dialog 对照

### 4.1 有对应 Rust 绘制函数的面板

| 原版 C# Dialog/场景 | Rust 对应 | 状态 | 说明 |
|---|---|---|---|
| `LoginScene` / `SelectScene` / `NewCharacterDialog` | `draw_login` / `draw_select` / 选角内创建面板 | ✅ | 登录（含 ChangePasswordDialog、InputKeyDialog、NewAccountDialog 全字段）、选角、创建/删除/开始游戏主链路 |
| `MainDialogs` / `MenuDialog` | `draw_main_dialog` / `draw_menu_dialog` | ◐ | 主菜单/菜单弹窗存在，部分入口提示暂未开放 |
| `CharacterDialog` | `draw_character_dialog` + 页签 | ✅ | 角色、状态、属性、技能页基础显示 |
| `InventoryDialog` | `draw_inventory_dialog` | ◐ | 展示/点击使用，缺拖拽/丢弃/整理 |
| `BuffDialog` | `draw_buffs_dialog` | ✅ | Buff 列表/剩余时间基础显示 |
| `BigMapDialog` | `draw_big_map_dialog` | ✅ | 搜索、点选寻路、传送、玩家/NPC 标记 |
| `HelpDialog` | `draw_help_dialog` | ✅ | 帮助分页/关闭 |
| `FriendDialog` / Memo | `draw_friend_dialog` / `draw_memo_dialog` | ◐ | 好友与备注基础操作 |
| `GroupDialog` | `draw_group_dialog` | ◐ | 组队基础面板 |
| `MentorDialog` / `RelationshipDialog` | `draw_mentor_dialog` / `draw_relationship_dialog` | ◐ | 师徒/关系基础面板 |
| `GuildDialog` | `draw_guild_dialog` | ◐ | 行会公告/成员基础 |
| `MailDialogs` | `draw_mail_dialog` / `draw_mail_letter` | ◐ | 写信/读信/领取基础 |
| `TradeDialogs` | `draw_trade_dialogs` | ◐ | 面对交易界面，缺格内移动/合并和图形化开关 |
| `ChatOptionDialog` | `draw_chat_options` | ✅ | 聊天过滤/透明度等基础选项 |
| `NPCDialogs` | `draw_npc_dialog` + `draw_npc_goods_dialog` + `draw_npc_drop_dialog` | ✅ | NPC 文本/颜色/大按钮/翻页 + 商品购买/数量框 + 出售/普通修理/特殊修理已对齐原版 |
| `GraphicsDialog` / Options | `draw_option_dialog` | ◐ | 基础选项，缺完整分页/按键设置 |

### 4.2 原版存在但 Rust 客户端没有对应面板的文件

以下按原版 `Client/MirScenes/Dialogs` 文件名列出，均为未实现或没有独立面板：

- `AutoSellDialog`
- `ChatNoticeDialog`
- `CompassDialog`
- `FishingDialog`
- `GameshopDialog`
- `GuildTerritoryDialog`
- `HeroDialogs`
- `IntelligentCreatureDialogs`
- `ItemRentalDialog` / `ItemRentDialog` / `ItemRentingDialog`
- `KeyboardLayoutDialog`
- `MountDialog`
- `NoticeDialog`
- `QuestDialogs`
- `RankingDialog`
- `ReportDialog`
- `RollDialog`
- `SocketDialog`
- `TimerDialog`
- `TrustMerchantDialog`

> 说明：`draw_gamedata_dialog` 是 Rust 自定义调试/数据预览面板，不对应原版游戏内 Dialog。

## 5. 协议覆盖与客户端断点

### 5.1 数量

- 原版 `ClientPacketIds` 165 项，Rust `ClientMessage` 77 项；原版 `ServerPacketIds` 287 项，Rust `ServerMessage` 122 项（2026-12-26 审计数量，协议枚举此后有扩展）。
- Rust 的每个 `ClientMessage` 都有某个服务端匹配分支，但“有分支”不等于功能完成：例如 `BuyItemBack { .. } => {}` 仍为空处理。

### 5.2 Rust 客户端定义但当前未发送的 `ClientMessage`（2026-12-27 复核）

```text
MagicKey, ChangeTrade, BuyItemBack
```

`DropItem/MoveItem/MergeItem/SplitItem/SortInventory/RefreshInventory/ChangeAMode/ChangePMode/TownRevive/AcceptReincarnation/CancelReincarnation` 已由客户端发送。剩余三项：`MagicKey`（快捷技能绑定 UI）、`ChangeTrade`（图形化允许交易开关，仍由 `@allowtrade` 驱动）、`BuyItemBack`（原版买回走 `@BuyBack` + `BuyItem`，该包保持空处理）。

### 5.3 服务端已定义但 Rust 客户端源码未引用的 `ServerMessage`（2027-01-01 复核）

```text
无
```

高影响断点状态：

1. NPC `BuyItemBack` 包仍为空处理；原版客户端买回实际使用 `@BuyBack` 页面的 `NpcGoods` + `BuyItem(Type=Buy)`，这条路径与购买/出售/修理面板现已可用。
2. `S.LevelChanged`/`S.ObjectLeveled`/`S.GainedGold`/`S.MagicDelay`/`S.MagicLeveled`/`S.RemoveMagic` 已由客户端消费（`client/src/main.rs`）：升级更新等级/经验/上限并播放 `Magic2/1200` 光效与 LevelUp 音效；其他对象升级播放 `Magic2/1180`；`GainedGold` 累加金币并提示；`MagicLeveled` 更新技能等级/熟练度；`MagicDelay` 写入冷却时长，客户端按 `CastTime + Delay` 阻止重复施法并提示剩余秒数；`RemoveMagic` 按 `PlaceId` 删除技能并清理冷却。
3. `InventoryRefresh`/`UseItem`/`MoveItem`/`MergeItem`/`SplitItem`/`SplitItem1`、攻击/宠物模式、死亡/复活/复生、名字颜色与隐身包已在 2026-12-27 接入客户端（对应测试见 `.workbuddy/memory/2026-12-27.md`）。

### 5.4 原版有但 Rust 协议枚举尚未覆盖的主要客户端包组

以下不是完整缺包清单，只列原版 `ClientPacketIds` 中成系统的空档：

```text
StoreItem / TakeBackItem / UnlockStorage / SetStoragePassword / RemoveStoragePassword
DepositRefineItem / RetrieveRefineItem / RefineCancel / RefineItem / CheckRefine
TakeBackHeroItem / TransferHeroItem / NewHero / SetHeroBehaviour / ChangeHero
SetAutoPotValue / SetAutoPotItem / SpellToggle
ConsignItem / MarketSearch / MarketRefresh / MarketPage / MarketBuy / MarketGetBack / MarketSellNow
AcceptQuest / FinishQuest / AbandonQuest / ShareQuest
CombineItem / AwakeningNeedMaterials / AwakeningLockedItem / Awakening / DisassembleItem / DowngradeAwakening / ResetAddedItem
UpdateIntelligentCreature / IntelligentCreaturePickup / RequestIntelligentCreatureUpdates
GuildBuffUpdate / GuildInvite / EditGuildMember / GuildStorage* / GuildWarReturn / GuildTerritoryPage / PurchaseGuildTerritory
GameshopBuy / ReportIssue / GetRanking / Opendoor
ItemRental* / PurchaseGuildTerritory
FishingCast / FishingChangeAutocast
SetAutoLoot / UpdateAssistSettings / AutoSellItem / TakeBackRecycleItem / MoveRecycleItem / CancelAutoSell
RequestHeroSkills / UpdateHeroSkills
```

## 6. 已完成项速查

- [x] 登录/注册/修改密码/软键盘/选角/建角/删角/进游戏，单账号单会话和阶段校验；原版登录选角按钮、动画与表单校验已对齐。
- [x] NPC 对话框（原版 384/385 框、行内按钮/颜色/大按钮/滚页）、商品面板、数量框、出售/修理面板、买回、购买/修理/出售完整协议链路。
- [x] 原版数据库/地图/NPC 脚本/图库/音效资源加载与 SDL3 渲染。
- [x] 移动、传送、视野裁剪、增量可见性同步、空间桶 tick 同步。
- [x] RESPAWN/ROUTE/TICKS/SAVETIME/稀有度/SpawnMultiplier。
- [x] 通用怪物战斗、弓手远程、武器技能、经验升级、装备耐久。
- [x] 战士/法师/道士/刺客/弓手原版可玩法术均已有显式对齐分支（2027-01-01 补齐战士 1-17 / 刺客 91-107 / 弓手 121-141 与武器技能普攻接入）+ 通用纵切回退框架。
- [x] Buff/中毒/SpellObject/效果包基础框架。
- [x] 86 格背包操作、装备穿戴/卸下/鉴定/绑定/诅咒/婚戒/耐久/修理。
- [x] 面对面交易核心闭环、邮件与附件、基础好友/组队/婚姻/师徒/行会。
- [x] PK 模式服务端判定、死亡掉落、回城复活、红名监狱。
- [x] 服务端后台原子持久化、有界会话出站队列、原子版本化补丁工具链（Tools 范围）。
- [x] 客户端登录/选角/地图/纸娃娃/基础 HUD/背包/角色页/聊天/大地图/邮件/基础社交面板。

## 7. 未完成项速查（按优先级）

### P0：客户端断点（服务端已有但客户端未接通）

- [ ] NPC 高级页面：`NPCRequestInput/NPCConfirmInput`、`[MONSTER/NPC/ITEM]` 富链接悬浮提示、二手商品/珍珠商店/限购补货、合成/精炼/觉醒/仓库/寄售/任务页（基础对话、商品购买、数量框、出售、普通/特殊修理、买回已接通）。
- [ ] 背包移动/合并/拆分/整理/丢弃与交易栏格操作 UI；消费 `InventoryRefresh`/`UseItem` 等回包。
- [ ] 攻击模式切换 UI、死亡界面、TownRevive、转生确认 UI。
- [ ] 客户端 PK 名字颜色/复活/隐藏/状态变化等回包消费。

### P1：服务端功能缺口

- [x] 剩余 `FastMove(54)`、`Focus(121)`、`Meditation(126)`、`Portal(152)`、`BattleCry(153)` 的逐技能对齐（2027-01-01：原版可玩法术已无技能落入 `legacy_effect`）。
- [x] 普攻两段式延时结算：近战 `Attack:3246-3253` +300ms 与远程 `RangeAttack` +`distance*50+550ms` 的 `DelayedType.Damage`（`ACAgility`、damageWeapon=true）由 `CompleteAttack` 结算（`FatalSword` 转 Agility、命中训练剑术并扣武器持久，续二/三）；远程普攻弹道（`GetRangeAttackPower` + `ApplyArcherState` + 命中率掷骰（Focus ×2）+ 延时 Miss 飘字）；弓手箭矢 Buff 链路已核对与 C# 一致（`VampireShot`/`PoisonShot` 命中 40% 上 Buff、`CrippleShot` 3×3 消耗 Buff 追加吸血/绿毒、`OneWithNature` 消耗 Buff 施加吸血/绿毒后 1 秒过期）。
- [x] 挖矿（Mining）分支：`Attack:3344-3420` 对齐——`spell=None` 打矿墙走挖矿（鹤嘴锄 `CanMine` + 持久 > 0 + 矿区判定 `MineIndex`/`MINEZONE`），碎屑 Rubble 法术对象与 `DelayedType.Mine` +400ms `S.MapEffect{Mine=12}` 动画、矿石产出入包、`DamageItem` 扣武器持久、矿点 `StonesLeft` 递减与 `SpotRegenRate` 再生（2027-01-01 续四）。
- [ ] 200+ 怪物类特殊 AI（阶段、召唤、反伤、分裂、麻痹、冰冻、陷阱、攻城怪等）。
- [ ] 仓库、精炼、合成、觉醒、分解、镶嵌、租赁、时装/翅膀/变身。
- [ ] NPC 脚本完整命令/条件/变量/任务接口/输入框。
- [ ] 组队经验/金币/掉落分配与离线业务；完整行会持久化/战盟/领地/行会战。
- [ ] 掉落归属、组队分配、物品过期/租赁/封印、武器诅咒/祝福油完整机制。

### P2：大型系统整体缺失

- [ ] 任务系统、英雄系统、智能宠物系统、坐骑、钓鱼、攻城/行会战/城门/地图事件。
- [ ] 寄售市场、商城、排行榜、举报、在线奖励、自动回收/自动出售/自动拾取、辅助设置。
- [ ] 完整客户端窗口管理/拖动/置顶排序/按键设置/全部原版 Dialog。
- [ ] 生产级账号/安全/数据库/管理后台。

## 8. 审计方法与可复核点

1. 原版统计来自 `F:/code/Mir2/Crystal/Server/MirObjects`、`Server/MirObjects/Monsters`、`Client/MirScenes`、`Client/MirScenes/Dialogs`、`Shared/Enums.cs`、`Shared/ClientPackets.cs`、`Shared/ServerPackets.cs`。
2. Rust 统计来自 `common/src/protocol.rs`、`server/src/*.rs`、`client/src/*.rs` 和本仓库测试。
3. 技能显式分支来自 `server/src/magic.rs` 的 `attempt_cast` 顶层分支及 `cast_taoist_spell`；其余落入 `legacy_effect`。
4. 客户端缺少的面板与请求来自 `client/src/main.rs` / `ui.rs` 中 `ClientMessage::...` 发送点和 `ServerMessage::...` 匹配点。
5. 对话/脚本动作数量来自 `common/src/scripts.rs` 的 `ScriptCheck`（10 项）与 `ScriptAction`（15 项）。
6. 本审计以当前工作区为准；如果后续继续实现，请同步更新本文件和 `DOC/UNFINISHED.md` 的阶段说明。

## 9. 交接

- 2026-12-26 已完成登录选角/开门动画对齐与 NPC 对话/商店重做（对话样式、行内按钮/颜色/大按钮、商品面板/包装子列表、数量框、出售/普通修理/特殊修理、买回、真实数据库与存储槽位测试）。
- 交接上下文、下一步优先级、验证命令和可直接复制的交接 Agent 提示词见 [HANDOFF_NPC.md](HANDOFF_NPC.md)。
