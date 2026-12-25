# 开发说明

## 环境

- Rust 稳定版，edition 2021。
- 依赖见各 crate 的 `Cargo.toml`：`rusqlite`（bundled）、`eframe`/`egui` 0.31.1（服务端管理窗口与 common UI）、`sdl3` 0.23.0（`unsafe_textures`）、`ab_glyph`、`flate2`。
- 服务端中文字体依赖系统 `msyh.ttc`（`common/src/ui.rs`）；SDL3 客户端使用发布目录的 `Fonts/simhei.ttf`，缺失时回退到 `C:/Windows/Fonts/simhei.ttf`。
- Windows MSVC 下客户端链接 `client/native/SDL3.lib`，运行时需要 `SDL3.dll`。

## 构建与验证

```bash
cargo build --workspace
cargo test  --workspace -- --nocapture
```

当前结果：`cargo build --workspace` 无警告通过；`cargo test --workspace` 共 105 项测试全部通过（client 66、common 28、server 11）。Windows 下运行客户端测试需让 `SDL3.dll` 可被找到（`PATH` 加入 `client/native`）。

生成分离发布目录：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-dist.ps1
```

产物为 `dist/client`（exe、SDL3.dll、原版 Data/Fonts/Map/Sound，其中 `Data/Map/WemadeMir2` 图块库取自完整数据目录）与 `dist/server`（exe）。

## 开发路线（已完成）

1. 服务端窗口加载数据 + 客户端登录进游戏
2. 怪物 / NPC 与战斗链路
3. 技能、装备与物品掉落
4. 技能 / 装备 / 掉落的专属效果
5. NPC 脚本引擎与多地图切换
6. SDL3 客户端与原版资源：登录/注册/选人动画、客户端/服务端发布目录分离
7. 登录/选人/创建人物动画与按钮：登录背景/开门动画、选人原版背景与职业性别动画、创建人物对话框与按钮原版帧
8. 游戏内地图接入原版图块渲染：`MapCell` 解析、WemadeMir2 地图图库按槽位加载、48×32 地面/中层/前景/动画层绘制与坐标反算
9. 游戏内实体接入原版帧动画：`.Lib` v3 内嵌帧表解析、怪物「外观」枚举名还原数值、NPC/怪物/尸体/地面物品与金币用原版图库绘制（动作/方向/行走插值/死亡动画），以及怪物攻击/受击/行走状态同步
10. 玩家纸娃娃：自己与其他玩家按职业/性别/发型/装备叠画原版分层与 `FrameSet.Player` 动作动画；服务端在 `ObjectPlayer` 下发真实外观，穿脱装备/拾取时广播 `PlayerUpdate`，进图同步完整装备槽物品视图

每阶段都遵循“协议 → 数据 → 服务端 → 客户端 → 测试”的纵切顺序，并通过真实 TCP 端到端测试验证。

## 关键实现注意点

- **SQLite TEXT 数字列**：`GameData.db` 的 Items「分类」「品级」列是 TEXT 存数字，`db_i64` 必须增加字符串 parse 分支，否则读到 0。
- **地图版本**：`.map` 文件存在 v0/v1/v6/v7 多种布局，解析时按版本分支处理格子 flag。
- **Windows nonblocking**：`TcpListener::try_clone()` 不继承 nonblocking，监听线程内需再次 `set_nonblocking(true)`，否则 `stop()` 的 `join()` 会卡住。
- **Rust 借用冲突**：涉及 `guard.accounts` 与 `guard.world` 的逻辑统一采用“先计算快照、后写入”的模式，必要时提前 clone。
- **端到端测试收包**：进图会收到大量世界包，新增包类型的接收循环必须容忍所有可能穿插的包（`NewItemInfo`、`GainedItem`、`NewMagic`、`EquipResult`、`ObjectItem`、`MagicCast`、`ObjectMagic`、`GainExperience`、`CharacterStats` 等），并把循环上限设得足够大。
- **SDL3 纹理缓存**：启用 `unsafe_textures` 后 `Texture` 无生命周期；`gfx.rs` 用 `Rc<Texture>` 共享缓存纹理，且 `Resources` 字段顺序保证纹理先于 `TextureCreator` 释放。
- **SDL3 API 差异**：`Keycode`/`MouseButton` 从各自模块导入；数字键是 `_1`~`_8`；矩形点命中用 `contains_point`；文本输入开关是 `video.text_input().start/stop(canvas.window())`。
- **Lib 图库**：`.Lib` 帧是 GZip 压缩的 BGRA（A8R8G8B8），需转 RGBA；`frame_offset()` 会移动文件游标，因此必须取得 `&mut MLibrary`。帧数上限为 50 万（`Tiles.Lib` 有 155305 帧）。
- **地图图库数据源**：`Crystal/Build/Client/Release/Data/Map/WemadeMir2` 下的 `Objects*.Lib.partial` / `Tiles.Lib.partial` 是微端渐进下载留下的**稀疏文件**（大量帧仍是空洞，读出来是 0 宽高）；渲染完整地图要用 `Crystal/Build/ClientData/Data/Map/WemadeMir2` 或 `Crystal/Build/Client/Debug/Data/Map/WemadeMir2`（完整 1.1G）。`build-dist.ps1` 会自动优先选完整目录。`MLibrary::open_path()` 会回退打开 `.partial` 后缀。
- **地图渲染与 C# 对齐**：格子按 `x` 外层、`y` 内层顺序读取并按 `y * width + x` 存储；`Back` 只在偶数 `(x, y)` 格画 96×64 地面图；对象层前景图按 `drawY_obj - h` 底部对齐，`blend`（`anim & 0x80`）与 `fileIndex` 14/27/100..198 的 `y - 3*32` 规则同 C#；`MapLibs` 槽位 3..28 对应 `Objects2..Objects27`，超出映射（如 251）忽略；帧索引越界或空帧由 `map_image()` 返回 `None` 跳过。
- **离屏截图**：`canvas.present()` 之后 backbuffer 内容会失效，测试里要先调用不提交的 `draw_game_frame()` 再用 `canvas.read_pixels(None)` 读像素。
- **怪物「外观」是枚举名**：`GameData.db` 的 `Monsters."外观"` 列是 TEXT（如 `"Guard"`、`"Oma"`），不是数字；`data.rs::db_monster_image()` 通过 `common/src/monster.rs`（从 `Shared/Enums.cs` 的 `Monster` 枚举生成的 505 项名字→数值表）还原成 C# `(ushort)BaseImage`，否则全部怪物都会变成 `image=0`。
- **实体图库命名**：`Monster/{image:03}.Lib`（0..509）、`NPC/{image:02}.Lib`（<1000）与 `Flag/{image-1000:02}.Lib`（1000..1100）、`DNItems.Lib`（地面物品与金币）；特殊怪物走 `Dragon`（900 EvilMir / 902 DragonStatue）、`Monster/247`（903..905 HellBomb）、`Siege/{image-940:02}`（940..944）、`Gate/{image-950:02}`（950..964）、`Pet/{image-10000:02}`（10000..10014），901 EvilMirBody 不画本体。
- **`.Lib` v3 内嵌帧表**：`frameSeek` 处为 `i32 frameCount` + 每项 `u8 action` + `Frame`（8 个 `i32` + `reverse` + `blend`），对应 C# `Frame`；`DrawFrame = start + (count + skip) * dir + frameIndex`。有自带帧表的库动作缺失时只能退回该库的 `Standing`，不要混用 `DefaultMonster` 帧号（会越界/错帧）；无帧表的库才用 `DefaultNPC` / `DefaultMonster` 兜底。`DragonStatue/CaveStatue/HellBomb` 使用 C# 写死的 `FrameSet`（见 `special_monster_frame()`）。
- **实体坐标**：实体 `DrawLocation`（`world_to_object_screen`）比地面层坐标多一个 `offX`，帧再叠加库内锚点 `(X, Y)`；地面物品用 `true_size()`（非透明包围盒，对应 C# `MImage.GetTrueSize`）在 48×32 格内居中，金币帧按金额分档 112..116（`gold_item_frame()`）。
- **死亡动画**：服务端 `ObjectDied` 后紧跟 `ObjectRemove`，客户端在 `ObjectDied` 时把怪物移入 `GameState.corpses` 播放 `Die`→`Dead` 帧，`tick_animation_at()` 超时清理；否则死亡动画一帧都看不到。
- **借用冲突**：SDL3 绘制方法持 `&mut self`，遍历 `self.game` 集合时要先 clone 快照再绘制；实体动画计算若需读图库帧表，用自由函数显式接收 `&mut Resources`，与 `self.game` 的不可变借用分属不同字段。
- **玩家纸娃娃分层**：`FrameSet.Player` 帧表硬编码在客户端（`PLAYER_FRAMES`），帧号 = `start + (count + skip) * dir + frameIndex`；图库命名与 C# `PlayerObject.SetLibraries` 对齐——衣服 `CArmour/{armour:02}`（刺客/弓手 `altAnim` 时 `AArmour`/`ARArmour`）、头发 `CHair/AHair/ARHair/{hair:02}`（<9，>8 不画）、武器 `CWeapon/{weapon:02}`（<79）、刺客职业武器 `AWeapon/{i:02} R` + `AWeapon/{i:02} L`（Index = Weapon-100）、弓手职业武器 `ARWeapon/{i:02}`（Index = Weapon-200，`altAnim` 时 `ARWeapon/{i:02} S`）、武器发光 `CWeaponEffect/{effect:02}`（1..66，Add 混合 0.4）、翅膀 `CHumEffect/{wing-1:02}`（WingEffect 1..99，自己不带翅膀）。绘制顺序同 C# `PlayerObject.Draw`：朝左/上类方向先画武器1再画身体，朝右/下类方向先画身体头/翼、最后画武器；女性身体/头发/武器/翅膀帧偏移分别为 808/416/840，刺客 `altAnim` 512/512/544，弓手 `altAnim` 352/352/352。
- **外观数据链路**：`GameData.db` 的 Items `"外观"`/`"效果"` 列分别进入 `ItemInfo::shape/effect` 与 `UserItemView`；服务端 `character_looks()` 从装备槽（0 武器、1 衣服）计算 `(weapon, weapon_effect, armour, wing_effect)`，持久归零且模板持久 >0 的损坏装备不参与外观，空手 `weapon=-1`；进图 `ObjectPlayer` 与 `EquippedItem` 携带该外观，穿脱装备变更时向同图其他玩家广播 `PlayerUpdate`。
- **客户端动画同步**：`ObjectAttack`/`ObjectStruck`/`ObjectDied` 同时驱动其他玩家与自己的 `AnimState`（攻击/受击等一次性动作播完回 Standing，死亡停留 Dead），`ObjectWalk`/`ObjectRun` 按原版 6 帧 × 100ms 逐帧推进：每 100ms 切一帧并跳步 1/6 格（整数截断 + `x % 2 + x` 偶像素对齐，对应 C# `OffSetMove`），同一帧内不再做线性平滑插值；`UserLocation` 移动 1 格/2 格分别播 Walking/Running，传送/复活直接复位。自己行走/奔跑期间镜头按同一逐帧偏移反向平移地面/物件/实体（对应 C# `User.OffSetMove`），使人物在屏幕上保持固定焦点、地图按原版节拍滚动。
- **鼠标移动**：不使用键盘方向键/WASD；按住左键发送 `Walk`、按住右键发送 `Run`，由 `mouse_move_direction()` 按 C# `GameScene.MouseDirection` 计算 8 方向（光标在 2 格内按所在格方向，更远按相对人物屏幕中心方位角 45° 分扇区）。单步间隔 600ms（与 6 帧 × 100ms 行走/奔跑动画一致），攻击/受击等一次性动作期间锁定移动；光标在打开的界面控件上时不移动。按下若命中界面或拾取/NPC/攻击等世界交互实体，则本次按住不触发移动（`update_mouse_movement()` + `game_click_btn()` 返回值）。
- **系统设置与主菜单**：`OptionDialog`（`Title/411` 260×356 居中，`(W-260)/2,(H-356)/2`）的开关按钮按原版 `OptionPanel_BeforeDraw` 切帧（`option_row_frames`：技能模式 450/452..455、技能栏/特效/掉落/名字 456/458/459/461、HP 文本 462..467、新移动 `Title/848/850-853`）；音量条 `Prguse2/468` 裁剪宽 `(76-2)*pct/100`，滑块 `Prguse/20` 在 `159+宽` 处，`volume_drag` 模拟原版 `ActiveControl` 拖动；缩放档位为 100/125/150/200%（x=140 起每 30px）。`MenuDialog`（`Title/567` 36×282，`(W-36, MAIN_Y-282+15)`）按钮 32×18、x=3、y 依次 12/31/50/69/88/126/145/164/183/202/221/240/259（107 处的 Crafting 原版隐藏）；退出直接结束进程，登出发 `ClientMessage::Logout` 并由服务端 `Disconnect` 回到登录界面。设置开关作用点：`skill_bar` 控制技能栏绘制/点击/界面判定，`name_view` 控制 NPC/怪物/其他玩家名字与血条，`drop_view` 控制地面物品/金币名字，`effect` 控制飘字特效，`hp_view` 切换主界面 HP/MP 文本与经典分栏（`TopLabel` 两行 + `BottomLabel`）。技能模式 `skill_mode` 对应原版 `Settings.SkillMode`：false 为 Ctrl 模式（F=栏 1、Ctrl+F=栏 2），true 为 ~ 模式（F=栏 1、按住 `~`+F=栏 2、Ctrl+F 不触发）。

- **大地图 / 帮助 / 社交面板**：`BigMapDialog`（`Title/820` 760×500 居中）用 `MMap/{big_map}` 帧等比缩放到 568×380 视口，按地图宽高换算坐标与彩点；NPC 名按 `_` 分段格式化，列表每页 18 行并可滚动，另有世界地图、我的位置、搜索框、传送到 NPC 按钮。`HelpDialog`（`Prguse/920` 536×509）共 45 页：前 3 页快捷键表格、后 42 页 `Help.Lib` 帧 0..41。好友/组队/师徒/婚姻/行会面板与 `MirInputBox`/`MirMessageBox` 均按 C# 坐标与帧号绘制；`panel_click()` 按绘制逆序（最上层优先）判定，只有落在面板矩形内才处理，`escape_pressed()` 统一逐层关闭。服务端 `social.rs` 实现好友持久化（账号文件第 4 列）、在线队伍、行会内存表；`mapinfo.rs` 由 `MapInfo.txt` + 地图网格 + NPC 表生成 `S.NewMapInfo`、`S.WorldMapSetupInfo` 与 `S.SearchMapResult`。注意 `MapInfo.txt` 中 `[0 比奇省]` 的 `INDEX(1)` 与文件名字面上的 `0` 不同，客户端缓存 key 用 `MapInfoPacket.map_index`。`scripts/build-dist.ps1` 已加入 `Help.Lib`（脚本需 UTF-8 BOM 才能被 Windows 脚本宿主正确解析中文注释）。
- **装备/怪物/砍怪完善**：`starter_loadout(class_id, gender)` 按性别给新角色发布衣（男 317 / 女 318）并直接穿在 `equipment[1]`，纸娃娃进图即有衣服；`ObjectMonsterPacket` 尾部追加 `hp/max_hp`（协议两端同步），进图即满血、受击后由 `S.ObjectHealth{object_id,percent,expire}`（C# 包号 139）按百分比刷新客户端血条；近战伤害飘字此前变量名 `attack` 误导（实际值已是 damage），统一改名 `damage`，并给 `server/world.rs::player_attack` 加 `Session.next_attack_at` 冷却（对应 C# `GameScene.AttackTime`）；客户端 `App.attack_target` 近身锁定即砍、远距用 A* 寻路靠近，`update_auto_attack` 按攻击节拍连续发 `Attack`，目标死亡/超出射程/手动移动即解除锁定。
- **怪物外观/动作对齐原版**：`client/src/main.rs` 的 `special_monster_frame` 按 C# `Frames.cs` 补齐 GreatFoxSpirit（Stage 0..4，站立/攻击起点每级 +60）、DragonStatue（按方向 300/301/302/320/321/322，远程攻击 120ms）、CaveStatue（两组 0/18 起）、HellBomb（52/70/88 起、Blend）的固定帧表；`MonsterView.stage` 取自 `ObjectMonster.extra_byte`，`stand_phase_ms` 用对象号与纳秒哈希生成 0..1600ms 相位，绘制站立帧时叠加，等价于 C# `MonsterObject.Load` 的随机 `FrameIndex`。`ObjectRangeAttack` 改用 `ACT_ATTACK_RANGE1(14)`，玩家帧表补 `FrameSet.Player` 的 AttackRange1（96 起 8 帧、特效同段）。
- **独立发布目录带 NPC 脚本**：`scripts/build-dist.ps1` 新增可选 `-ServerRoot`（默认由 `-CrystalRoot` 推导 `Build/Server/Release`），把 `Configs/`、`Envir/GameData.db`、`Envir/MapInfo.txt`、`Envir/NPCs` 全部脚本及客户端已有 `.map` 复制到 `dist/server`；`server/src/main.rs::parse_args` 在 exe 同目录存在 `Envir/GameData.db` 时默认以该目录为根，因此 `dist/server` 可独立加载脚本。脚本构建期间临时把 PowerShell `$ErrorActionPreference` 降为 `Continue`，避免 5.1 把 cargo 的 stderr 进度误判为终止错误。
- **服务端数据菜单**：`server/src/main.rs` 用 `egui::menu::bar` 移植 C# `Server.MirForms/SMain` 的菜单层级：文件（加载数据/退出）、控制（启动/停止/重启/清日志）、账号（账号角色列表/自动建号开关）、数据库。`DATA_TABLES` 限制只读表名为 Items/Monsters/Magics/NPCs/Quests，`common/data.rs::query_game_data_table` 通过 `PRAGMA table_info` 取真实列名、对所有列做 `LIKE` 模糊搜索、只读打开 `GameData.db` 并返回 `DataTableView{columns,rows,total}`，避免 SQL 注入与写入；菜单标题分别为物品数据/怪物数据/技能数据/NPC数据/任务数据。数据窗口按 `preferred_columns` 每表挑 9~14 个原版编辑器常用列展示，避免 119 列同时建控件；账号窗口直接读 `RuntimeState.accounts` 快照。
- **怪物/NPC 加载修复**：`ensure_world` 原先按 MapInfo 顺序刷怪，180 只上限被地图前段远点耗尽，出生点（比奇 288,616）附近 RESPAWN 根本没轮到，进图看不到怪；现按出生点距离优先、每点保底 1 只（`monster_cap / 刷怪点数`，最多 6）再按原顺序补满，`find_spawn_cell` 用新建世界的占格集合（复活时取快照）防叠格。NPC 不再用 `find_spawn_cell(..., spread=8)` 随机偏移，改为直接落在 `NPCs.X/Y`（不可走格按 C# `ValidPoint` 跳过）；`map_info_message` 大地图点位始终用数据库原始坐标而非世界实际位置。`world.rs` 新增回归测试：出生点 60 格内有怪、怪物不叠格、NPC/大地图坐标等于数据库坐标。
- **战斗手感**：服务端 `CharacterDerived.attack_speed_ms` 严格按 C# `1400 - (Stats[AttackSpeed]*60 + min(370, Level*14))`、下限 550ms 计算；客户端 `S.CharacterStats` 到包后按同一公式更新 `GameState.attack_speed_ms`，`App.attack_cooldown()` 与服务端共用节拍（远程动作额外 200ms）。弓手远程用 `C.RangeAttack(48)` 携带自身格与目标 id/格，`S.ObjectRangeAttack(143)` 广播动画；服务端校验职业 4、武器槽 `equipment[0]` 的 `Shape/100 == 2` 与 9 格射程，伤害按 `GetRangeAttackPower` 随距离衰减，并按怪物真实坐标结算（忽略客户端目标坐标防伪造）。`MonsterInfo` 新增数据库 `攻击速度`/`移动速度` 两列，`Monster` 用 `attack_speed_ms`/`move_speed_ms`/`last_move` 按各自速度节流 AI，缺省回退 C# 的 2500/1800ms。测试覆盖协议 roundtrip、弓手射程与节拍、端到端远程命中。
- **大地图寻路与坐标传送**：左键寻路是纯客户端行为（C# `PathFinder.FindPath` A* + `MapControl.AutoPath`），Rust 在 `client/src/main.rs` 用 8 方向 A*（对角步 14/正交步 10，斜穿墙角需两正交格可走），结果存入 `App.auto_path`，`update_mouse_movement` 按 600ms 节拍逐格发 `Walk`，收到 `S.UserLocation` 更新坐标后出队，手动按住鼠标或换图清空；路径点在大地图彩点与主地图预览中绘制。右键坐标传送是独立协议 `C.TeleportTo{ x, y }`（包号 156），服务端 `mapinfo::teleport_to` 校验传送戒指（装备名含“传送/瞬间移动”）、当前地图范围内可走格与 1 秒冷却（`Session.next_teleport_at`），成功后 `teleport_player` 同图换坐标；持锁回包须用 `send_now(&mut guard,...)` 避免死锁。
- **剩余协议与邮件**：`C.TeleportToNPC(40)` 由 `mapinfo::teleport_to_npc` 校验 NPC 可传送标记与金币，扣费后传送到 NPC 朝向前方；注意该函数持有 `state` 锁时只能用 `send_now(&mut guard, ...)` 回包，调用 `send(state, ...)` 会二次加锁死锁。邮件链路为 `C.SendMail/ReadMail/CollectParcel/DeleteMail/LockMail/MailCost` 与 `S.ReceiveMail/MailSent/MailCost/ParcelCollected`，账号文件第 5 列持久化邮件（基础64 编码物品），邮费按是否挂号与附件数量计算，不能给自己发信；婚姻/师徒由 `social.rs` 用会话 `marriage_invite/divorce_invite/mentor_invite` 记录待回复请求，双方在线时推送 `S.MarriageRequest/DivorceRequest/MentorRequest`，回复后更新 `Character.lover_index/mentor_index`。

- **中立守卫**：`common/data.rs` 提供 `is_guard_ai`（6/57/58/113）与 `is_invulnerable_guard_ai`。服务端 `spawn_from` 从 `GameData.db` 原样读取 AI/图像/血量与 DC，守卫 `move_speed_ms=0` 固定站位；`tick_active` 用 `monster_can_target_player` 按 `Character.pk_points >= 200` 过滤目标，`monster_attack_range` 与 `monster_attack_damage` 分别还原视程/10 格弓箭与数据库 999 DC，`ObjectMonster.name_colour` 用 `0x87CEEB`（C# SkyBlue）。`player_attack`、`player_range_attack`、`items::damage_monster/resolve_target` 与中毒结算均跳过守卫，避免击杀/经验/掉落；客户端 `MonsterView.ai` 与 `WorldMarker.neutral` 控制蓝色名字、隐藏血条/血量并禁止点击锁定。`Character.pk_points` 新增到账号库第 23 字段，同时用作 NPC 脚本 `CHECK PKPOINT` 的真实值。新增 common/server 回归测试覆盖数据库字段、守卫不可攻击、红名可选中与原版名字颜色。

## 当前边界与后续方向

- 登录、选人与游戏内地图（地面/中层/前景图块）、NPC、怪物、尸体、地面物品/金币以及玩家自己与其他玩家的原版纸娃娃均已使用 `.Lib` 帧与动画；骑乘/垂钓/弓箭专属动作段（`FrameSet.Player` 其余条目）尚未接入；刺客/弓手专属图库稀疏缺号时回退到普通 `CArmour`。
- **音效系统**：`client/src/audio.rs` 移植 C# `MirSounds/SoundManager` + `SoundList`：`SoundList.lst` 解析编号→文件名（缺号按 `>20000 → M{g}-{n}`、否则 `{i/10:000}-{i%10}` 回退），SDL3 `AudioSpecWAV` 解码立体声取平均/采样率线性重采样到 44.1kHz 单声道 f32 并缓存（5 分钟 TTL、30 秒回收），一条回调式 `open_playback_stream` 常驻由音频线程混音（等价 C# 每帧 `Update()` 补料，一次性音效上限 64、循环音同编号单实例、延迟队列、`StopSound`）。本地触发：走/跑脚步（10001..10004 左右脚交替）、近战挥砍（按武器 `Shape/100` 选 10050..10056）、远程起手、受击 Flinch（10138/10139）、拾取金币/物品（10106/10118）、死亡（10144/10145）；服务端 `S.PlaySound`（包号 268）由 NPC 脚本 `PLAYSOUND/PLAYMUSIC <编号>` 触发，客户端 `handle_event` 播放。音量拖动条同步到引擎增益；无音频设备时保持静音不影响主流程。`dist/client/Sound` 从 `ClientData/Sound` 同步完整 1608 个 wav + 索引表。
- 召唤兽是简化 Monster 对象，无独立技能；装备特效靠名称关键词与属性列。
- NPC 脚本仅覆盖常见对话/条件/动作子集，未支持 `#INSERT/#INCLUDE`、Lua、任务系统、脚本变量与复杂商店规则。
- 多地图用活动世界切换实现，单线程事件下可保持状态；若要并发需要按地图拆分锁。
- 账号库为演示用文本文件，未做安全加固与分布式存储。
- 战斗：弓箭命中为即时结算，未做飞行道具与 50ms/格 延迟；怪物 AI 按数据库速度节流但未区分近战/远程怪物技能；攻速未覆盖武器攻速动画帧加速。

## Git 与远程

- 远程仓库名：`gitea149`
- 远程地址：`ssh://git@192.168.100.149:222/djian22/RustMir2.git`
- 首次推送：`git push -u gitea149 master`

## 独立发布无怪修复（阶段 21）
- 症状：用户运行 `dist/server` 进图后一只怪都看不到，怀疑刷怪点/重生点问题。服务端逻辑（RESPAWN 解析、按出生点距离优先刷怪、进图下发全部怪物包）本身正确，源码目录测试也能刷出怪。
- 根因：`dist/server` 缺少 `Maps/*.map` —— 服务端 `maps_dir = <数据根>/Maps`，双击 exe 时数据根就是 `dist/server`。`load_map_grid("0")` 失败后旧代码退化成 1×1 全可走假格子，所有刷怪点坐标越界，只有第一只怪落在 (0,0)，玩家出生在 (288,616) 完全看不到。
- 双重修复：① 把客户端已有的 7 张 `.map`（含与服务端完全一致的 `0.map`）复制到 `dist/server/Maps`，与构建脚本既有逻辑对齐；② `net.rs` 地图加载失败时改用 `MapGrid::spawn_fallback(start, spawns)` 按出生点+刷怪点范围造全可走网格并打警告日志，绝不再用 1×1 假格子掩盖问题。
- 新增回归测试 `dist_server_has_maps_and_spawns_monsters`（校验 dist 地图齐全且真实 0.map 能刷出怪）与 `spawn_fallback_covers_spawn_points_and_start`；全量 93 项通过（client 56 / common 27 / server 10），release 打包并更新 dist exe。
- 排查要点：若独立发布仍无怪，先看服务端日志 `[进游戏] ... 怪物 N / NPC M` 与 `[地图] ... 加载失败` 两行即可定位是刷怪还是地图文件问题。

## 服务端数据下发与客户端加载（阶段 22）
- 诉求：服务端读取的怪物/物品数据、刷怪点要让客户端也加载，避免客户端自带数据库或只靠进图实体包。
- 协议新增 `C.RequestGameData(157)` / `S.GameData(269)`：客户端进图/换图时带地图文件名请求；服务端按 kind 0=怪物 / 1=物品 / 2=刷怪点分批下发（每批 ≤128 条，单帧 <60KB），怪物/物品定义全量、刷怪点只发当前地图的 RESPAWN（避免一次发 6000+ 点）。对应原版逐条 `NewMonsterInfo`/`NewItemInfo` 的纵切合并版本。
- 服务端新模块 `server/src/gamedata.rs`：持锁快照 `GameEntities` 后分批发送，记录 `[数据库] #session 下发… 怪物/物品/刷怪点` 日志；`net.rs` 分发请求。
- 客户端 `GameState` 新增 `monster_data` / `item_data` / `spawn_points` 三张本地表，`handle_event` 按批次合并（刷怪点首批次清空旧点以适配换图）；大地图 `draw_big_map_dots` 用橙色点标出当前地图刷怪点。
- 测试：`game_data_packets_roundtrip`（编解码）、`request_game_data_sends_database_monsters_items_and_map_spawns`（真实 GameData.db 数量/名字/归属）、`client_loads_server_game_data_into_local_tables`（批次累加与刷新语义）。全量 96 项通过（client 57 / common 28 / server 11），release 更新 dist。

## 下发数据可见化（阶段 23）
- 背景：阶段 22 建好了下发管道，但 `monster_data`/`item_data` 存进客户端后没有被任何 UI 读取，用户运行后「看不到任何变化」。本阶段把三张本地表真正接到界面，四项全部可见：
- ① 物品提示：`item_tooltip_text` 按 `item_index` 查 `item_data`，tooltip 显示真实攻击/防御/魔防/魔法/道术范围、需求等级与职业（支持多行绘制）；定义未到时回退实体包名字。
- ② 刷怪点：小地图（`draw_minimap_panel`）与大地图（`draw_big_map_dots`）都用醒目的橙黄点标出服务端下发的当前地图 RESPAWN 坐标。
- ③ 数据窗口：按 `D` 打开纵切扩展「服务端下发数据」窗口，三个页签（怪物定义/物品定义/刷怪点）列出名称、等级、血量、攻防、坐标等，支持翻页，Escape 逐层关闭，帮助页补充快捷键说明。
- ④ 怪物名/外观：`ObjectMonster` 实体包到达时按名字查 `monster_data`，用下发定义覆盖 image 并记录 level，名字旁显示 `LvN`（守卫保持天蓝色纯名字）；定义晚到时 `GameData` 分支按名字回填已缓存怪物，保证第一波也自愈。
- 测试：`monster_entity_picks_up_server_definition_image_and_level`（定义先到/后到两条路径）、`item_tooltip_shows_server_definition_stats`、`gamedata_window_tabs_and_paging_use_downloaded_tables`。全量 99 项通过（client 60 / common 28 / server 11），release 更新 dist。

## 技能施法表现与魔法特效（阶段 24）
- 背景：客户端此前把 `S.MagicCast` / `S.ObjectMagic` 直接忽略，释放技能时既没有施法动作也没有任何魔法光效；C# 客户端在 `PlayerObject` 的 `MirAction.Spell` 分支按技能注册 `Magic`/`Magic2`/`Magic3` 图库的 `Effect`。
- 客户端 `client/src/main.rs`：
  - `spell_cast_effects(spell, direction)` 逐条移植 C# `PlayerObject.cs` 施法分支：`SpellCastFx { lib, base, count, duration_ms, delay_ms, anchor }`；`anchor` 区分跟随施法者的 `Effect(..., owner)` 与固定在地图格的 `Effect(..., CurrentLocation)`；方向相关技能按 `direction` 偏移起始帧（`Haste/BladeAvalanche/SlashingBurst/CounterAttack/CrescentSlash/HeavenlySword/PoisonSword`）；`Frame.Count * FrameInterval` 统一取玩家施法帧 6×100ms=600ms，原文写死的时长（300/500/800/1000/1100/1200/1500/1600/1800/2000/2400ms）按原值；`SlashingBurst` 带 300ms 延迟，`CounterAttack`/`Fury`/`ImmortalSkin` 为两条特效。
  - `spell_cast_sounds(spell, gender)` 还原 `20000 + Spell*10` 音效编号，含性别偏移（`LionRoar/BattleCry/CrescentSlash/FlashDash` +0/+1）、`CounterAttack` +5、`FireBounce/MeteorShower` 借用 `GreatFireBall`（20340），以及原版无声效的 `ThunderBolt/FlameDisruptor/PoisonShot/Reincarnation`；音效编号经 `audio.rs` 既有 `>20000 → M{group}-{n}` 回退解析到 `Sound/M31-0.wav` 等文件。
  - `GameState.spell_effects: Vec<SpellFx>` + `pending_cast_dedupe`：`MagicCast`（自己）与 `ObjectMagic`（所有人，含自己）都会触发施法；`MagicCast` 先记下 `(object_id, spell)` 待配对标记，紧随其后的同一次 `ObjectMagic` 消耗该标记并跳过（只跳过一包，不设时间窗，连续施法不受影响），避免双份特效/音效。施法同时把目标切成 `ACT_SPELL`（自己写 `self_anim`、他人/怪物写 `action/action_at`）并更新朝向与坐标。
  - `SpellFx::current_frame` 按 C# `Effect` 的 `Duration / Count` 切帧，延迟期间返回 `None`；`tick_animation_at` 清理到期特效；`snapshot_world_entities` 把生效特效按施法者当前格（跟随）或生成时地图格输出为 `WorldMarker::SpellEffect`，`draw_world_entity` 用 Add 混合绘制（C# `Effect.Blend` 默认 true）。
- 发布：`scripts/build-dist.ps1` 的 UI 图库列表加入 `Magic.Lib`、`Magic2.Lib`、`Magic3.Lib`，`dist/client/Data` 已同步这三份图库。
- 测试：`spell_cast_effect_table_follows_crystal_player_object`（方向偏移/地图格/延迟/双特效/未知技能）、`spell_cast_sound_table_follows_crystal`（性别偏移、+5、借用、无声技能）、`spell_fx_frame_timing_and_expiry`、`self_magic_cast_plays_spell_action_and_dedupes_object_magic`、`other_player_object_magic_plays_cast_action_and_follows_caster`、`magic_libraries_cover_spell_cast_frames`（用真实 `Magic/Magic2/Magic3.Lib` 校验所有关键起始帧+帧数落在范围内且非空帧）。全量 105 项通过（client 66 / common 28 / server 11），release 更新 dist。
- 未覆盖：施法后的常驻状态光效（MagicShield 3890、ElementalBarrier 1890、EnergyShield 等重复播放特效）、投掷物 `Missile` 飞行轨迹与 `S.ObjectSpell` 地面持续法术（火墙/毒云/陷阱）尚未接入。


## 怪物刷怪与补刷重写（阶段 25）
- 背景：旧实现按单只怪物「死亡后 `respawn_at` 秒级计时 + 复用同一 object_id」复活，且受 180 只/图上限与近点重分配限制，`RESPAWN` 的随机间隔/ROUTE/TICKS 未解析，跨图 AI 会把别图同坐标玩家当目标。
- 数据解析（`common/src/data.rs`）：`SpawnInfo` 补 `random_delay`（第 7 字段）、`route`（`ROUTE[...]`）、`respawn_ticks`（`TICKS(n)`）、`save_respawn_time`（`SAVETIME`）；`count` 钳制由 1..80 改为 0..1000（Count=0 保留为不刷），`spread` 上限由 200 放宽到 1000。顺带修复 `parse_map_info` 把所有含 `]` 的普通行当非地图头 `continue` 吞掉的 bug——带 `ROUTE[...]` 的 24 个刷怪点（守卫/巡逻怪）此前整行丢失。协议 `SpawnPointView` 增加 `random_delay`，客户端数据窗口间隔按「分」显示（含 `lo-hi` 波动）。
- 服务端刷怪（`server/src/world.rs` + `state.rs`）：
  - `GameWorld` 新增 `built` 与 `respawns: Vec<RespawnPoint>`（`spawn/alive/next_at/error_count`，对应 C# `MapRespawn`）；`Monster` 用 `spawn_slot: Option<usize>` 取代 `respawn_at`，新增 `wake_at`（出生 2 秒行动保护，C# `MonsterObject.Spawned` 的 `ActionTime = now + 2000`）。
  - `ensure_world`：怪物定义缺失的 RESPAWN 点跳过（同 C# `Map.Load`）；其余点按 `Count` 首次全量生成（去掉 `monster_cap=180` 与近点优先重分配），只统计有效点；落点在 `[x±spread]×[y±spread]` 内用随机采样+蓄水池抽样均匀选可走格并优先避让已占格（占满时退回任意可走格，同 C# 不查占格），朝向随机 0..7（C# `MonsterObject` 构造），首轮后按 `Delay ± RandomDelay` 分钟排下一轮。
  - `process_respawns`：每点到点只补足 `Count - alive`；补刷新怪用新 `object_id`、满血、带 `ObjectMonster` 广播，然后按 `roll_respawn_delay`（`max(1, Delay-RandomDelay+rand(0..2*RandomDelay))` 分钟）排下一轮；补不出怪则 1 分钟后重试并累计 `error_count`，连续 6 次写 `[刷怪]` 警告日志。
  - 死亡路径统一走 `remove_monster`（移出 `world.monsters` + 归还 `alive` 名额）：近战/远程/中毒/召唤兽击杀/技能 `damage_monster` 全部改为立即下榜再广播 `ObjectDied`/`ObjectRemove`/掉落，修复经验为 0 的怪杀不死 bug；技能 `damage_monster` 非致死不再返回经验。
  - AI 修复与性能：`active_maps()` 只返回有在线玩家的地图（C# 无玩家地图短路），buff 到期在 `tick()` 全局做一次；`tick_active` 的玩家列表按当前活动地图过滤（修跨图同坐标误索敌）；距离最近玩家超过 `max(view,16)+4` 的怪物不做空闲巡逻；新刷怪 2 秒内不移动不攻击。
- 客户端（`client/src/main.rs`、`ui.rs`）：`snapshot_world_entities` 对镜头 ±24 格外的怪物跳过动作/图库取帧（全图 1900+ 怪时避免每帧全量解帧）；刷怪点数据窗口间隔文案改为分钟。
- 测试：新增 `full_respawn_spawns_exact_counts_within_spread_without_stacking`（0 图全量 1922 只、逐只校验归属点 spread/可走格/不叠格/出生保护/补刷时间在分钟量级）、`respawn_wave_refills_dead_monsters_with_new_object_id`（0110 图：死亡即移除归还名额、未到点不刷、到点新 id 补满并广播）、`respawn_delay_is_minutes_with_random_jitter`、`active_maps_only_contains_maps_with_players`、`parse_spawn_reads_random_delay_and_optional_suffix` 及数据解析断言；`net.rs` 三个端到端测试加入 `Peer::discard_world_monsters()` 过滤整图 1900+ 怪物包。全量 110 项通过（client 66 / common 29 / server 15），release 重建 server/client 并更新 `dist`。
- 未覆盖：`ROUTE[...]` 巡逻路线行走、`TICKS(n)` 全局波次与 `SAVETIME` 跨重启保存（当前数据未使用）、进图按 `Globals.DataRange` 视野裁剪/移除对象（仍整图下发）、刷怪点 `MonsterRarity` 稀有度与 `SpawnMultiplier` 配置。


## 巡逻路线行走与 TICKS 波次（阶段 26）
- 背景：阶段 25 已把 `ROUTE[...]`、`TICKS(n)` 解析进 `SpawnInfo` 并完成全量刷怪/逐点计时补刷，但路线行走与全局波次尚未接入（`ROUTE` 怪按普通怪随机闲逛、`TICKS` 点仍按分钟间隔）。
- 路线数据（`common/src/data.rs`）：新增 `RoutePoint { x, y, delay_ms }`、`parse_route_line`（`x,y[,停留毫秒]`，按 C# `RouteInfo.FromText` 容错）与 `load_route(routes_dir, route)`（读 `<root>/Envir/Routes/<路线>.txt`，缺失/读失败返回空列表，不影响地图与其它刷怪点）。
- 路线行走（`server/src/world.rs`、`state.rs`）：
  - `RespawnPoint.route` 在 `ensure_world` 时加载；`Monster` 新增 `route / route_point / route_waiting / roam_at`（对应 C# `Route / RoutePoint / Waiting / RoamTime`），`build_monster` 复制路线并把 `route_point/route_waiting/roam_at` 复位。
  - 带路线守卫/弓箭护卫按 C# `CanMove = Route.Count > 0 && ...` 放行：`move_speed_ms` 仅在 `is_guard_ai && route.is_empty()` 时为 0，否则取数据库速度；无路线守卫仍固定不动。带路线怪不再走随机闲逛。
  - `process_route` 对应 C# `ProcessRoute + MoveTo`：无目标时每 500ms 尝试一次（受数据库移动速度节流）；到达当前路线点且 `delay_ms > 0` 时等待 `1000ms + delay_ms`（`RoamDelay + Delay`）再推进，否则推进到下一点（末尾回绕 0）；朝目标点按 8 方向走一格（新增 `dir8_from_point` 对应 C# `DirectionFromPoint`），正向不可走/被占时按随机奇偶交替顺/逆时针尝试相邻方向；移动广播 `ObjectWalk` 并更新 `last_move`。`tick_active` 快照增 `has_route / roam_at`，无目标分支优先走路线。
- 波次刷怪（`server/src/state.rs`、`world.rs`）：
  - 新增 `RespawnTimer` / `RespawnTickOption`（对应 C# `RespawnTimer`）：默认 `base_spawn_rate = 20` 分钟、`OPTION 0 1.0`；`load(root)` 读 `Envir/SpawnTick.txt`（`BASERATE=n`，0 按 1；`OPTION 玩家数 倍率`；坏行跳过；只有 BASERATE 保留默认选项；缺失静默用默认值）。`process(now, player_count)` 按在线 Game 阶段玩家数取满足条件的最小倍率算间隔，到点 `current_tick_counter += 1`。
  - `RespawnPoint` 增 `next_tick`（C# `NextSpawnTick`）。`process_respawns` 判定：`respawn_ticks != 0` 用 `current_tick_counter >= next_tick`，否则仍用 `next_at`；成功时 TICKS 点推进 `next_tick = current + n`（`advance_tick` 做 >long.MaxValue 折返），普通点照旧分钟计时；失败 1 分钟后重试，ErrorCount 按 C# 规则到 6 时写一次日志（TICKS 点失败不推进 next_tick，下次立即重试）。
  - `ensure_world` 首轮补满后为 TICKS 点排 `next_tick = current + n`；`tick()` 在检查活动地图前先推进全局 `RespawnTimer`（无玩家时也走时钟，与 C# Envir 主循环一致）。`main.rs` 加载数据时重读 `SpawnTick.txt` 与 `routes_dir`。
- 协议与客户端：`SpawnPointView` 增加 `respawn_ticks: u16` 与 `route: String`（服务端 `gamedata.rs` 透传）；客户端刷怪点数据窗口显示「波次N」与「路线<名称>」。
- 发布脚本：`scripts/build-dist.ps1` 复制 `Envir/Routes` 与 `Envir/SpawnTick.txt` 到 `dist/server/Envir`；本地 `dist/server/Envir/Routes` 已同步。
- 测试：common 新增 `loads_patrol_routes_from_crystal_routes_directory`；server 新增 `patrol_routes_are_loaded_onto_spawned_monsters`、`route_walker_moves_between_points_and_honors_point_delay`（停留 1000+3000ms、前进/折返、move_ready 节流）、`dir8_from_point_matches_csharp_direction_from_point`、`world_tick_moves_patrol_route_monsters`、`respawn_timer_parses_spawn_tick_config_and_ticks_by_player_count`、`ticks_spawn_points_refill_on_global_wave_counter`、`world_tick_advances_respawn_timer_without_active_maps`；`dist_server_has_maps_and_spawns_monsters` 追加校验 dist 自带 Routes 并加载全部 12 个 ROUTE 点；`town_guards_use_database_ai_and_are_neutral` 改为无路线守卫固定/带路线守卫可动；client 新增 `gamedata_spawn_rows_show_wave_ticks_and_patrol_route`。全量 119 项通过（client 67 / common 30 / server 22），release 重建并更新 `dist`。
- 未覆盖：`SAVETIME` 跨重启保存刷怪进度、进图按 `Globals.DataRange` 视野裁剪/移除对象（仍整图下发）、刷怪点 `MonsterRarity` 稀有度与 `SpawnMultiplier` 配置。


## SAVETIME、视野裁剪、怪物稀有度与 SpawnMultiplier（阶段 27）
- 背景：阶段 26 结束后仍有四项与 C# 的差距：`SAVETIME` 刷怪进度未跨重启保存；进图/换图整图下发 1900+ 怪物包未按 `DataRange` 裁剪；怪物稀有度（`MonsterRarity.ini`）与 `SpawnMultiplier` 未生效。
- SAVETIME（`server/src/state.rs`、`world.rs`）：
  - 新增 `RespawnSaveEntry { next_tick, spawned }`、`load_respawn_saves` / `save_respawn_saves`，存档为 `Configs/RespawnSaves.txt`（`地图文件<TAB>刷怪编号<TAB>next_tick<TAB>spawned`，只收 `SAVETIME && TICKS != 0` 的点）。保存时与旧文件合并（保留未访问地图条目），无变化不重写，避免读写放大与测试污染。
  - `ensure_world` 对带存档的点恢复 `next_tick`：`spawned=true`（存档时满员）立即按目标数补满，`false` 不刷、等波次计数器达到 `next_tick` 由 `process_respawns` 补满；无存档点行为不变。`RuntimeState::save()` 与 `Runtime::stop()`（清空 `worlds` 前）落盘；`main.rs` 重载数据时刷新 `respawn_saves_path` / `respawn_saves`。
- 怪物稀有度与倍率（`server/src/rarity.rs` + `state/world/items`）：
  - `MonsterRarity::load(root)` 读 `Configs/MonsterRarity.ini`（`[General] Enabled` 与三项概率，`[Uncommon]/[Rare]/[Elite]` 的 HP/Defense/Damage/Exp/Gold 倍率与 ItemDrop/GoldDrop 百分比；缺失/非法值回退 C# 默认 3% / 0.75% / 0.1%）。`roll_with` 按万分比阈值先判精英再稀有再罕见；`scaled_monster` 按 `ApplyMonsterTypeBonuses` 缩放 HP/防御/攻击/经验；`name_colour` 对应 LightGreen/DeepSkyBlue/Gold。
  - 刷怪时逐只掷稀有度（C# `MapRespawn.Spawn`），`Monster` 新增 `rarity: u8`，`monster_packet` 写入协议已有 `rarity` 字段与稀有名字颜色（守卫保持 SkyBlue）。掉落 `roll_drops` 增加 `rarity` 参数：命中率按 `(100+bonus)%` 放大（金币用 GoldDrop、物品用 ItemDrop），金币数量再乘 GoldMultiplier；近战/远程/中毒/召唤兽/技能击杀路径都传怪物 rarity。
  - `load_spawn_multiplier(root)` 读 `Setup.ini [Game] SpawnMultiplier`（四舍五入取偶、至少 1），`RuntimeState.spawn_multiplier` 作用于 `ensure_world`、`process_respawns` 的目标数量与 SAVETIME 的满员判定。
  - 客户端 `MonsterView` / `WorldMarker::Monster` 保存 `rarity`，名字颜色按稀有度绘制（浅绿/深天蓝/金色），`MonsterView` 仅在实体包与定义包中取 `m.rarity`。
- 视野裁剪（`server/src/world.rs`、`net.rs`、`items.rs`、`state.rs`）：
  - `DATA_RANGE = 16`（C# `Globals.DataRange`，方形判定）与 `Session.visible: HashSet<u32>`。新增 `broadcast_events`（`broadcast_locked` / `broadcast_game` / 物品与技能广播统一投递）：`ObjectMonster`/`ObjectNpc`/`ObjectItem`/`ObjectGold`/`ObjectPlayer` 只发给事件坐标 ±16 格内同图玩家并登记可见；`ObjectRemove` 发给可见集合包含该 id 的玩家（以及同图玩家）并清理可见；其它事件包沿用同图广播。
  - `sync_player_visibility` 按玩家当前坐标对比 `visible`：新进入范围的怪物/NPC/掉落/其他玩家下发实体包，离开范围的下发 `ObjectRemove`（进图/换图/玩家移动/`tick_active` 末尾每 250ms 调用）；`sync_mover_visibility` 在玩家移动后增量给同图其他玩家下发/移除该玩家的 `ObjectPlayer`。`enter_game`/`teleport_player` 不再整图下发，改调 `sync_player_visibility`（传送先清空 `visible`）；`move_player` 先回 `UserLocation` 再同步，避免大量实体包排在地图移动回包前；`items.rs` 三处手写同图广播循环改用 `broadcast_locked`。`Session.world_ready` 在进图/换图握手与首次视野同步入队前为 `false`，此期间 `tick_active` 的玩家/视野同步与 `broadcast_events`/`sync_mover_visibility` 均跳过该会话，消除世界 tick 并发抢先下发实体包导致握手包乱序（`StartGame`→`MapInformation`→`UserInformation`→`UserLocation` 顺序稳定）。
- 测试：server 新增 `spawn_multiplier_scales_respawn_counts`、`save_time_restores_respawn_progress_across_restarts`、`non_savetime_spawn_points_ignore_saved_progress`、rarity 模块 3 项（ini 解析默认值、万分比阈值、属性缩放与名字颜色）、net 新增 `data_range_visibility_sync_on_enter_and_move`（进图仅收到 ±16 格怪物/NPC、移远后旧实体 `ObjectRemove` + 新位置实体补发、集合一致）；`full_respawn_spawns_exact_counts_within_spread_without_stacking` 追加逐只稀有度属性/协议校验；`town_guards_use_database_ai_and_are_neutral` 血量断言改按稀有度倍率；`login_select_enter_game_flow` / `special_effects_flow` 的进图期望改为 ±16 格内数量并允许视野同步噪声包；client 在怪物定义测试中断言 `rarity` 保存。全量 126 项通过（client 67 / common 30 / server 29），release 重建并更新 `dist`。
- 未覆盖：非实体事件包仍同图广播（未按可见集合裁剪）；`SAVETIME` 当前仅文本存档（未做启动时清理过期条目）；`TICKS`/`SAVETIME` 在当前数据中无配置点。


## 玩家交易（阶段 28）
- 背景：C# `PlayerObject` 交易逻辑（`#region Trading`）与客户端 `TradeDialog`/`GuestTradeDialog` 在本项目中完全缺失，聊天栏交易按钮仍是「暂未开放」占位。
- 协议（`common/src/protocol.rs`）：新增 `C.DepositTradeItem(30)` / `C.RetrieveTradeItem(31)` / `C.ChangeTrade(46)` / `C.TradeRequest(96)` / `C.TradeReply(97)` / `C.TradeGold(98)` / `C.TradeConfirm(99)` / `C.TradeCancel(100)`，以及 `S.DepositTradeItem(50)` / `S.RetrieveTradeItem(51)` / `S.LoseGold(68)` / `S.TradeRequest(192)` / `S.TradeAccept(193)` / `S.TradeGold(194)` / `S.TradeItem(195)` / `S.TradeConfirm(196)` / `S.TradeCancel(197)`；`TradeItem` 为 `count` + 每项 `bool exists` + `UserItemView`；新增 `trade_packets_roundtrip` 覆盖包号顺序与字段回环。
- 服务端（新建 `server/src/trade.rs`，`state.rs` 加 `TRADE_SLOTS=10` 与 `Session` 交易字段，`net.rs` 分发 8 个客户端包并在断开时 `trade::on_disconnect`）：`request` 校验 2 秒冷却、面向 1 格与互相面对、对方无待处理邀请/允许交易/未在交易中；`reply` 拒绝通知邀请者、接受后互设伙伴并互发 `TradeAccept`；`deposit`/`retrieve` 移动背包与交易栏物品、解锁双方、回结果包并同步对方 `TradeItem`、刷新 `CharacterStats` 并落盘；`gold` 校验余额后扣金币、`LoseGold` 给自己、`TradeGold` 累计给对方；`confirm` 在双方锁定后校验同图/DataRange/面对、背包空位与金币溢出，成功交换物品金币并发送 `GainedItem`/`GainGold`/「交易成功」/`TradeConfirm`；`cancel` 归还物品与金币（背包满走系统邮件 `MailRecord` 并回 `RetrieveTradeItem{success:false}`），结算前用 `unlock=true` 仅解锁；`@allowtrade` 聊天命令接入 `social::chat_command` 切换 `allow_trade`。
- 客户端（`client/src/main.rs`、`client/src/ui.rs`）：`GameState` 新增交易字段与 `begin_trade/end_trade/trade_item/guest_item/first_free_trade_slot`；`handle_event` 处理全部 9 个服务端交易包；`ConfirmAction::TradeInvite` 接 Yes/No、`InputAction::TradeGold` 解析数量；聊天栏交易按钮发 `C.TradeRequest`；绘制 `Prguse/389` 与 `Prguse/390`（204×152，5×2 列优先格 `trade_cell_pos`），确认按钮切换锁定、关闭按钮与 `Esc` 取消、金币标签输入金额；左键选中背包物品点交易格放入或右键背包物品直接放入首个空格，右键交易格取回。
- 测试：common `trade_packets_roundtrip`；client `trade_packets_drive_dialog_state`、`trade_gold_input_and_escape_cancel`、`trade_dialogs_layout_and_click_interactions`；server 端到端 `trade_flow_end_to_end`（双 TCP 客户端：邀请/接受、放入与取回、金币、双锁交换校验金币物品、取消归还、未面对拒绝、`@allowtrade` 与拒绝邀请提示、背包满取消走邮件、断线/取消状态清理）。`login_select_enter_game_flow` 聊天等待上限由 40 放宽到 300 包以消除并行测试负载下的偶发超时。全量 131 项通过（client 70 / common 31 / server 30），release 重建并更新 `dist`。
- 未覆盖：交易栏内格子移动/合并（`MoveItem`/`MergeItem` 协议不在本次纵切内）；`ChangeTrade` 无图形开关（仅 `@allowtrade`）；交易窗口不可拖动（原版可拖动）。


## 服务端背包与交易栏格子操作（阶段 29）
- 背景：按 `DOC/AI_STRICT_DEV_PROMPT.md` 的 P0 第 1 项启动服务端实现；此前 Rust 背包是紧凑 `Vec<CharacterItem>`，无法表达 C# 的定长槽位交换、空格与快捷栏位置，且 `MoveItem`/`MergeItem`/`SplitItem`/`SortInventory` 等协议全缺。本次仅做服务端（含 `common` 协议层），**客户端不做**。
- 协议（`common/src/protocol.rs`）：新增 `C.MoveItem(14)`、`C.MergeItem(17)`、`C.SplitItem(21)`、`C.SortInventory(155)`、`C.RefreshInventory(158)`，以及 `S.MoveItem(37)`、`S.MergeItem(39)`、`S.SplitItem(44)`、`S.SplitItem1(45)`、`S.InventoryRefresh(282)`；`UserItemView::encode_full` 对齐 C# `UserItem.Save`（`Shared/Data/ItemData.cs`）字段 `UniqueID/ItemIndex/Count/CurrentDura/MaxDura/SetSlotSize/Awake/Stats` 顺序与 `Stats.Save`。新增 `inventory_grid_packets_match_csharp_layout` 逐字节校验 C# 包布局与回环解码。
- 状态重构（`server/src/state.rs`）：`Character.inventory` 从紧凑 `Vec<CharacterItem>` 改为定长 86 格 `Vec<Option<CharacterItem>>`（`BAG_SLOTS=86`，前 6 格快捷栏、后 80 格背包）；存档格式保持向后兼容（旧紧凑列表按槽位顺序读入，新存档用 `-` 表示空格）。新增 `bag_free_slots`、`bag_position_by_uid`、`bag_first_free`、`bag_push`、`bag_take`、`bag_consume_one` 等槽位辅助函数，并同步改造 `items.rs`、`npc.rs`、`social.rs`、`trade.rs`、`net.rs` 中所有背包读写；`HumanObject.FindSlot` 的找格顺序（可堆叠先合并、优先快捷栏/背包空格）对齐到拾取、购买、邮寄附件、交易领取等路径。
- 服务端逻辑（新建 `server/src/inventory.rs`，`main.rs` 注册模块，`net.rs` 分发 5 个客户端包）：
  - `move_item` 对照 `PlayerObject.cs:5932`（含 `CanPutInBeltSlot` `PlayerObject.cs:5909`）：支持 `INVENTORY`/`TRADE` 网格内两格交换，快捷栏 0..4 仅药品/卷轴/瞬移卷轴、4..6 仅护身符，非法放置回系统提示与 `success:false`；交易栏变更后同步对方 `TradeItem`，成功后落盘。
  - `merge_item` 对照 `PlayerObject.cs:7297`：按 `unique_id` 在 `INVENTORY`/`EQUIPMENT`/`TRADE` 网格定位源与目标，校验 `StackSize>1`、同 `ItemIndex`、目标未满，按剩余容量部分或全部转移，成功后发 `S.MergeItem`（含双方剩余数量）并落盘/同步交易伙伴。
  - `split_item` 对照 `PlayerObject.cs:7169`：校验数量 `1 <= count < item.count` 且背包有空格，由 `make_item` 生成新 `unique_id` 的堆叠，按 C# `SplitItem` 找格顺序（药品/卷轴/瞬移卷轴进 0..4、护身符进 4..6、否则背包 6..86、再退回 0..6）落位，依次发 `S.SplitItem1{success:true}`、`S.SplitItem`、`CharacterStats`。
  - `sort_inventory` 对照 `PlayerObject.cs:8402` / `CompareBagItems:8445`：仅整理背包区 6..86，按 `Type → Index → Name(Ordinal)` 选择排序，每次交换发一个 `S.MoveItem` 供客户端按序镜像，最后发 `S.InventoryRefresh`。
  - `send_inventory_refresh` 对照 `PlayerObject.cs:9126`：由 `C.RefreshInventory(158)` 触发，下发定长 86 项 `S.InventoryRefresh`（空格为 `exists=false`）。
- 测试：`common` 协议布局回环测试；`inventory.rs` 单元测试 `sort_comparison_follows_csharp_type_index_name_and_empty_last`（空格排末尾、Type→Index→Name 排序、相同物品判等）；`net.rs` 真实 `GameData.db` + 双 TCP 端到端 `inventory_grid_operations_end_to_end`（交换、快捷栏非法放置拒绝、合并部分/全部、拆分生成新唯一 ID 与正确落位、整理交换包序列与 `S.InventoryRefresh` 全量槽位核对、跨会话持久化）。全量 142 项通过（client 70 / common 33 / server 33 / tools 6），`cargo build --workspace` 通过。
- 未覆盖：客户端拖拽交互（本次按任务要求不做）、装备格 `Equipment` 的 `MoveItem` 与英雄/仓库/鱼竿/精炼网格（C# `PlayerObject.cs` 支持而本服务端尚无对应系统）、物品绑定/锁定、装备与交易栏之间的 `MergeItem` 完整边界用例。


## 攻击模式、PK 与死亡复活（阶段 30）
- 背景：按 `DOC/AI_STRICT_DEV_PROMPT.md` 的 P0 第 2 项推进服务端；此前 `Character.pk_points` 虽存在但从未变动，玩家死亡靠「瞬间满血传回出生点」纵切近似，六分支 `IsAttackTarget`、安全区、死亡掉落与 `TownRevive` 全缺。本次仅做服务端（含 `common` 协议层），**客户端不做**。
- 协议（`common/src/protocol.rs`）：新增 `C.ChangeAMode(44)` / `C.ChangePMode(45)` / `C.TownRevive(68)`，新增 `S.ChangeAMode(62)` / `S.ChangePMode(63)` / `S.ColourChanged(82)` / `S.ObjectColourChanged(83)` / `S.Revived(136)` / `S.ObjectRevived(137)`，并修正原有 `S.Death(80)` 补齐 C# 的 `Location(X,Y)` + `Direction` 字段；新增 `pk_and_revive_packets_match_csharp_layout` 逐字节与回环校验。
- 数据解析（`common/src/data.rs`）：`MapInfoEntry.safe_zones` 由 `(x,y)` 改为 `(size,x,y)` 解析 `SAFEZONE(范围,X,Y)`，新增 `no_fight` / `no_drop_player` 标志解析（真实 `MapInfo.txt` 中 `NOFIGHT` / `NODROPPLAYER` 地图）。
- 状态与存档（`server/src/state.rs`）：`Character` 增加 `a_mode`/`p_mode`/`dead`/`brown_until_ms`/`pk_point_at_ms`/`last_hitter`/`last_hit_at_ms`/`bind_map`/`bind_x`/`bind_y`，账号存档末尾追加 6 个字段并保持旧档向后兼容；`RuntimeState` 增加 `maps`、`time_ms`（C# `Envir.Time`，每 250ms 主循环步进）、`pk_config`。
- 服务端逻辑（新建 `server/src/pk.rs`，`main.rs` 注册，`net.rs` 分发 3 个包）：
  - `is_attack_target` 对照 `PlayerObject.cs:5261`：Dead/同图/安全区/`NoFight` 前置拦截，`All`/`Group`/`Guild`/`EnemyGuild`/`Peace`/`RedBrown` 六分支；玩家间近战伤害对照 `HumanObject.Attack:2935` + `Attacked:7224` + `MapObject.GetArmour:476`（`ACAgility` 命中判定、`GetAttackPower`/`GetDefencePower`、暴击、`armour >= damage` 判 Miss）。
  - `on_player_hit` / `handle_player_death` 对照 `HumanObject.cs:7331` 与 `PlayerObject.cs:642`：`LastHitter` 10 秒、攻击者棕名 60 秒、击杀玩家 +100 PK 点并发 `S.ColourChanged`/`S.ObjectColourChanged`；`name_colour` 按 C# `GetNameColour` 顺序（红 200 → 棕名 → 黄 100 → 白）。
  - `process_pk_timers` 对照 `MapObject.cs:212`：`Setup.ini [Game] PKDelay=12` 秒衰减 1 点，`LastHitter` 到期清理。
  - `death_drop` 对照 `HumanObject.cs:1427` / `PlayerObject.cs:732`：`DeathDrop`（装备堆叠 `RandomomRange(10,8)`、单件 1/30；背包堆叠 `RandomomRange(10,8)`、单件 1/10）与 `RedDeathDrop`（PK>200 装备 `RandomomRange(10,4)`/单件 1/10、背包全掉），按 `Settings.DropRange=4` 生成地面物品并给死者发 `S.DeleteItem`；`NODROPPLAYER` 地图与死亡状态不触发掉落。
  - `town_revive` 对照 `PlayerObject.cs:1523`：PK>=200 送 `Setup.ini [PKTown]`（地图 `3` 盟重省 `(848,677)`），否则回绑定点；满血满蓝、发 `S.MapChanged`/`S.Revived`/`S.ObjectRevived{effect:true}`/`S.HealthChanged`；死亡状态下禁止移动/攻击/传送，怪物 AI 不再选中死亡或安全区玩家。
- 测试：`common` 协议包布局回环；`pk.rs` 单元测试（`PkConfig` 读取真实 Setup.ini、`RandomomRange` 二项分布、`GetNameColour` 阈值、真实 MapInfo 安全区与 NOFIGHT、PK 衰减与 LastHitter 过期、六分支 `IsAttackTarget`）；`net.rs` 真实 `GameData.db` + 双 TCP 端到端 `pk_mode_death_revive_end_to_end`（模式切换、和平与全体模式、两次击杀 +100 PK 与棕/红名、`S.Death`、乙回城复活、乙反杀红名甲触发 `RedDeathDrop` 背包全掉、甲红名复活进地图 3 `(848,677)`）。全量 150 项通过（client 70 / common 34 / server 40 / tools 6），`cargo build --workspace` 通过。
- 未覆盖：客户端攻击模式切换 UI 与死亡界面/原地复活选项、行会敌对战与 `WarZone`、宠物模式 AI、武器诅咒/祝福油/绑定/不掉落/租赁/婚礼戒指/封印保护、掉落归属与组队分配、非实体事件包按视野裁剪。


## 装备穿戴/卸下、鉴定与绑定保护（阶段 31）
- 背景：按 `DOC/AI_STRICT_DEV_PROMPT.md` 的 P0 第 1 项剩余推进服务端；此前 `C.EquipItem`/`C.RemoveItem` 是纵切自定义包（仅 `unique_id+slot`），缺少 C# 的 `Grid`/`To` 字段、对应服务端回包、`S.RefreshItem`、`UserItem` 的鉴定/灵魂绑定/诅咒/婚戒状态，以及 `BindMode` 对死亡掉落/出售/交易/丢弃的保护。本次仅做服务端（含 `common` 协议与数据层），**客户端不做**（仅协议字段编译适配）。
- 协议（`common/src/protocol.rs`）：修正 `C.EquipItem(18)` / `C.RemoveItem(19)` 为 `Grid(u8)+UniqueID(u64)+To(i32)`；修正 `S.EquipItem(38)` 为 `Grid+UniqueID+To+Success` 并新增 `S.RemoveItem(40)` / `S.RefreshItem(148)`；`UserItemView` 增加 `soul_bound_id`/`identified`/`cursed`/`wedding_ring`，`Default` 为 `-1/false/false/-1`，`encode_csharp_user_item` 与 `decode_csharp_user_item` 按 C# `UserItem.Save/Load` 读写 `SoulBoundId(i32)`、`Bools(u8: 0x01 Identified | 0x02 Cursed)` 与 `WeddingRing(i32)`；`S.RefreshItem` 按 `ItemInfo.Slots` 填写 `Slots.Length`。新增 `equip_remove_refresh_packets_match_csharp_layout` 逐字节校验。
- 数据（`common/src/data.rs`）：新增 `bind_mode` 位标志（对齐 C# `Shared/Enums.cs:1030`），从真实 `GameData.db` 的 `Items` 表读取 `镶嵌孔数`、`需要鉴定` 与全部 18 个 `绑定_*` 列合成 `ItemInfo.bind`；新增真实数据测试 `item_bind_flags_and_need_identify_load_from_real_gamedb`（神秘头盔 120 需鉴定、赤血魔剑 1256 装备绑定+死亡不掉落、部分物品 `Slots>0`）。
- 状态与存档（`server/src/state.rs`）：`CharacterItem` 增加 4 个绑定/鉴定字段，`encode_item`/`decode_item` 末尾追加 4 列并兼容旧 5 列档；修复背包存档空格压缩问题，`encode_bag` 用 `-` 占位保持定长 86 格槽位，`decode_bag` 同时兼容旧紧凑档；`Session.unlock_curse` 对应 C# `PlayerObject.UnlockCurse`；`equip_block_reason` 按 C# `HumanObject.CanEquipItem:7947` 补齐逐槽类型（右手镯槽允许护身符）、性别/职业/RequiredType 与腕力/穿戴负重校验（扣除原装备重量）。
- 服务端逻辑（`server/src/inventory.rs` 新增 `equip_item`/`remove_item`，替换 `items.rs` 旧纵切实现；`net.rs` 分发）：
  - `EquipItem` 对照 `PlayerObject.cs:6175`：按 `unique_id` 定位背包格，依次校验目标装备格诅咒/`UnlockCurse`、婚戒、`DontStore`，源物品他人灵魂绑定、`CanEquipItem`；成功时 `NeedIdentify && !Identified` 与 `BindOnEquip && SoulBoundId == -1` 分别置位并先发 `S.RefreshItem`，旧装备回到原背包格（不压缩），回 `S.EquipItem{success:true}`、`CharacterStats` 并广播 `PlayerUpdate`；失败仅回 `S.EquipItem{success:false}`。
  - `RemoveItem` 对照 `PlayerObject.cs:5632` / `CanRemoveItem:8711`：按 `unique_id` 定位装备格，校验诅咒、`WeddingRing`、目标背包格必须为空，成功后清 `UnlockCurse`、回 `S.RemoveItem`、`CharacterStats` 与外观广播。
  - 神秘水（`PlayerObject.cs:6645`）：`use_item` 对 `Potion.Shape==2`（真实物品 123「神水」）设置 `UnlockCurse` 并消耗 1 个；重复使用时按 C# 拒绝并提示。
  - `BindMode` 保护：`DontDeathdrop`/`BreakOnDeath`/`WeddingRing`（`PlayerObject.cs:743,753,821`）、`DontSell`（`9404`）、`DontTrade`（`11959`）、`DontDrop`/`DestroyOnDrop`（`8240,8254`）分别接入 `pk.rs`、`npc.rs`、`trade.rs`、`items.rs`。
- 测试：`common` 协议布局与真实绑定列、`state.rs` 存档兼容与定长槽位、`inventory.rs` 槽位/性别/腕力单测；`net.rs` 真实 `GameData.db` + 真实 TCP 端到端 `equip_identify_bind_and_curse_flow`（槽位不匹配拒绝、神秘头盔鉴定 `S.RefreshItem`、诅咒装备阻止替换/卸下、神水解锁后卸下、赤血魔剑装备绑定 `S.RefreshItem`、他人灵魂绑定拒绝、卸下目标格非空拒绝、跨重启存档校验）。`cargo build --workspace` 通过，`cargo test --workspace` 155 项全过（client 70 / common 36 / server 43 / tools 6）。
- 未覆盖：`Storage`/`HeroInventory`/`Fishing`/`Refine` 网格与 `EquipSlotItem(101)`（坐骑/鱼竿/宝石镶嵌，P1）、`Cursed` 数值来源（祝福油/武器诅咒）、`SealedInfo`/租赁/限时装备、婚礼戒指生成与配对、神水本地化提示文案（当前为中文近似提示）、`S.DropItem` 失败回包（Rust 无该包）、`S.RefreshItem` 的附加属性/宝石/觉醒条目。


## 学习技能：技能书使用、物品使用前置校验与职业技能规则（阶段 32）
- 背景：按 `DOC/AI_STRICT_DEV_PROMPT.md` 的 P0 第 3 项推进服务端（客户端不做，仅协议编译适配）。核对 C# 真值源发现台账原「技能书职业/等级前置校验（数据库字段 Need1..3）」有误：`MagicInfo.Need1..3`/`Level1..3` 是技能升级经验（`Server/MirDatabase/MagicInfo.cs:17`、`FakePlayerSpells.cs:52`），不是学习门槛；学习门槛由 `HumanObject.CanUseItem`（`Server/MirObjects/HumanObject.cs:1051`）按 `RequiredGender/RequiredClass/RequiredType+RequiredAmount` 拦截，且 C# 技能书使用不查重（`PlayerObject.cs:6903` `Info.Magics.Add(magic)` 无条件追加）。
- 协议（`common/src/protocol.rs`）：新增 `S.UseItem(52)`（`UniqueID(u64)+Success(bool)+Grid(u8)`，对齐 `Shared/ServerPackets.cs:1662`）与 `S.RemoveMagic(118)`（`PlaceId(i32)`，`ServerPackets.cs:3391`）的编解码与 `use_item_and_remove_magic_packets_match_csharp_layout` 逐字节测试。
- 本地化（`common/src/data.rs`、`server/src/state.rs`）：新增 `load_localization` / `parse_text_map`，按 `Setup.ini [General] Language`（缺省 `Chinese`）读取真实 `Localization/<Language>.json` 的 `Text` 映射（支持 `\uXXXX` 与代理对转义）；`RuntimeState.localization` 在启动时加载，`RuntimeState::text(key)` 取文案（缺键回退键名）。真实数据测试 `server_localization_loads_real_chinese_text_map` 校验 772 条中以 `LowLevel`/`WarriorsCannotUseItem` 等为代表的准确中文文案。
- 数据（`common/src/data.rs`）：`ItemInfo::is_hero_book()` 对齐 `ItemInfo.IsHeroBook`（`Shared/Data/ItemData.cs:49`：`Type==Book && Bind.HasFlag(HeroOnly)`）；`spell_class()` 复刻 `Shared/SpellClasses.cs` 五职业映射（战士 1-17、法师 31-55、道士 61-65/67-86、刺客 91-107、弓手 121-141）；`class_can_use_spell()` 复刻 `MagicClassRules.CanUse`（`Server/MirDatabase/MagicClassRules.cs:22`：有书以书「需要职业」位掩码为准、掩码为 0 视为不可信保留，无书按 `SpellClasses`，都没有则保留）；`GameEntities.book_by_spell` 在加载 Items 行时记录每个 `Shape` 的第一本书（等价 `Envir.GetBook`：`Envir.cs:7018`，普通书 973 先于英雄书 1641）。测试 `spell_classes_and_magic_class_rules_match_csharp` 用真实 `GameData.db` 验证。
- 物品使用（`server/src/items.rs` `use_item` 重写为 C# `PlayerObject.UseItem:6589` 流程）：
  - 物品不存在/模板缺失 → `S.UseItem{Success=false, Grid=Inventory(1)}`；
  - 英雄专用技能书先于 `CanUseItem` 拦截：`ChatType.Hint(3)`「这是英雄技能书，只能由英雄学习。」+ `S.UseItem{false}`，不消耗；
  - `can_use_item_block` 对齐 `HumanObject.CanUseItem:1051`：性别（男→`NotFemale`、女→`NotMale`）→ 职业（`Warriors/Wizards/Taoists/Assassins/ArchersCannotUseItem`）→ `RequiredType` 0 等级/1 最大防御/2 最大魔防/3 最大攻击/4 最大魔法/5 最大道术/6 最大等级/7-11 各项基础值（`LowLevel`/`YouNotEnough*`/`LowDC`/`LowMC`/`LowSC`/`YouExceededMaxLevel`/`YouNoBase*`），提示走 `ChatType.System(2)` 并回 `S.UseItem{false}`；
  - 死亡且非复活卷轴（Scroll.Shape=6）禁止使用；
  - 技能书：技能表无定义回失败不消耗；否则无条件加入技能表（不查重，与 C# 一致）、下发 `S.NewMagic`（0 级、`Key=0`、`Need1..3` 取技能表真实值）、同步属性（Rust 扩展 `CharacterStats`）、消耗 1 本后回 `S.UseItem{true}`（不再另发 `DeleteItem` 与自造聊天）；
  - 神秘水沿用既有结构，提示改为 `Localization` 的 `CanNowUnequipCursedItem`/`CanAlreadyUnequipCursedItem`（`ChatType.Hint`）并补失败回包。
- NPC 脚本（`common/src/scripts.rs`、`server/src/npc.rs`）：
  - `GIVESKILL` 对齐 `NPCSegment.cs:815,3977`：`parts[1]` 技能名、`parts[2]` 等级（解析失败按 0、上限 3），少于 3 段忽略；已学会直接跳过（不再升级/发 `MagicLeveled`），新技能 `Key=0`；不再往对话框追加自造文本；
  - 新增 `REMOVESKILL <技能名>`（`NPCSegment.cs:3994`）：从后往前删掉所有匹配技能并按原下标逐个下发 `S.RemoveMagic`；
  - 新增 `CHANGECLASS <职业>`（`NPCSegment.cs:3926`）：接受 Warrior/Wizard/Taoist/Assassin/Archer（忽略大小写与数字 0..4），改 `class_id` 后按 `MagicClassRules` 删除新职业用不了的技能并逐个补发 `S.RemoveMagic`，重算属性、把超限 HP/MP 压回上限并发 `S.HealthChanged`，最后同步 `CharacterStats`。
- 测试：`common` 新增协议布局、职业技能规则/真实技能书顺序、真实中文文案解析 3 项；`server` 新增 `npc.rs` 3 项单测（GIVESKILL 不重复学习/Key=0、REMOVESKILL 倒序 PlaceId、CHANGECLASS 删技能+压血+非法职业无副作用）、`items.rs` `can_use_item_block` 真实物品单测（973/990/51/245：性别/职业/等级/MaxDC 与校验顺序）、`net.rs` 真实 `GameData.db` + 真实 TCP 端到端 `skill_book_learning_matches_csharp_flow`（1 级战士学书报「你的等级不足。」、英雄书前置提示且不消耗、战士用火球术书报职业错、30 级学会基本剑术 `NewMagic(spell=1,level=0,key=0)` 并消耗一本、C# 不查重再学一次仍成功、跨重启持久化）。`cargo build --workspace` 通过，`cargo test --workspace` 164 项全过（client 70 / common 40 / server 48 / tools 6）。
- 未覆盖：其他物品使用（药品/卷轴/食物/坐骑饲料等）仍为旧纵切实现（`DeleteItem` 而非 `S.UseItem`、未走 `CanUseItem` 全量校验、卷轴 `Shape` 效果未实现）；GM `@DELSKILL` 等聊天命令与英雄系统（`HEROGIVESKILL`/英雄学习/英雄技能栏）未实现；`CharacterStats` 仍是 Rust 扩展包（ID 124 与 C# `ObjectEffect` 冲突，属既存约定，未在本阶段调整）。

## 释放技能：施法校验、延时结算、技能升级与逐技能对齐（阶段 33）
- 背景：按 `DOC/AI_STRICT_DEV_PROMPT.md` 的 P0 第 4 项推进服务端（客户端不做，仅协议编译适配）。此前技能释放集中在 `items.rs` 的纵切 `cast_magic`（按 `MagicEffect` 类别近似：立即结算、自造聊天提示、冷却/动作锁定/延时动作/魔法躲避/MAC/暴击/升级阈值全缺）。本次以 C# `Crystal` 服务端为唯一真值源：`MirConnection.Magic`（`MirConnection.cs:2140`）、`HumanObject.BeginMagic`/`Magic`/`CanCast`/`MagicCost`（`HumanObject.cs:152,3458,3468,3488`）、`MagicInfo.GetDamage/GetPower/MPower/DefPower/GetDelay`（`MagicInfo.cs:180-221`）、`MapObject.CanFly/FindObject/IsAttackTarget/GetAttackPower/GetDefencePower/GetArmour`（`MapObject.cs:243,263,331,395,440,476`）、`MonsterObject.Attacked`（`MonsterObject.cs:2700`）、`HumanObject.Attacked`（`HumanObject.cs:7224`）、`CompleteMagic`（`HumanObject.cs:5995`）、`LevelMagic`（`HumanObject.cs:7035`）、`HealAmount` 延时治疗（`HumanObject.cs:625`）。
- 协议（`common/src/protocol.rs`）：补齐/修正施法相关包字段（`C.Magic(58)` 含 `object_id/spell/direction/target_id/x/y/spell_target_lock`，`C.MagicKey(57)`，`S.Magic(120){spell,target_id,x,y,cast,level,secondary_target_ids}`，`S.ObjectMagic(123){object_id,x,y,direction,spell,target_id,target_x,target_y,cast,level,self_broadcast,secondary_target_ids}`，`S.MagicDelay(121){object_id,spell,delay}`，`S.MagicLeveled(119){object_id,spell,level,experience}`，`S.UserLocation(23)`、`S.DeleteItem`、`S.HealthChanged`、`S.DamageIndicator(75)`、`S.ObjectStruck`、`S.ObjectHealth(139)`）。删除此前误加的 `S.ObjectProjectile(125)`：C# 中 125 是 `GainGold`（与既有常量冲突），且该包字段与 C# `ObjectProjectile`（`MirProjectile` 专用）不符，待投射物阶段按 C# 真实定义补回。
- 状态与存档（`server/src/state.rs`）：`CharacterMagic` 增加 `cast_time_ms: i64`（C# `UserMagic.CastTime`，0 表示从未施放以兼容旧档）；`Character` 增加 `heal_amount: u16`/`heal_time_ms: u64`（C# `HealAmount/HealTime`）、`action_time_ms`/`spell_time_ms`/`attack_time_ms`（C# `ActionTime/SpellTime/AttackTime`）；新增 `MagicTargetRef{Monster(u32),Player(u64)}`、`PendingMagic`、`PendingMagicKind{SingleDamage,Heal}`（C# `ActionList` 的 `DelayedType.Magic`）、`RetryCast` 与 `RuntimeState.{pending_magic,retry_casts}`（C# `MirConnection._retryList`）；`CharacterDerived` 增加 `teleport_mana_penalty_percent`/`mana_penalty_percent`（C# `Stat.TeleportManaPenaltyPercent`/`ManaPenaltyPercent`，当前无来源装备/ Buff 恒 0）。新增字段均为运行时状态，账号存档格式未变。
- 服务端逻辑（新建 `server/src/magic.rs`，`main.rs` 注册，`net.rs` 分发 `C.Magic`/`C.MagicKey`，`world.rs` 的 `tick_active` 调用 `magic::process_world_tick`）：
  - 入口与锁定：`cast_magic` 对照 `MirConnection.Magic` —— 死亡丢弃不排队；`now < ActionTime || now < SpellTime` 进入 `retry_casts`（世界 tick 解锁后按原参数重试）；`attempt_cast` 先查是否学会与技能数据（否则回 `S.UserLocation`），再做射程校验（`X/Y != 0 && Range != 0 && !InRange` 静默 return），然后写入 `AttackTime = now+600`、`SpellTime = now+1800`（`FlameField` 改 2500）、`ActionTime = now+600`（非 `ShoulderDash`），再判冷却 `now < CastTime + (DelayBase - Level*DelayReduction)`（不满足回 `S.UserLocation`）。
  - 蓝耗与回包：`magic_cost` 对照 `HumanObject.MagicCost`（`BaseCost + LevelCost*Level`，`Teleport(37)/Blink(151)/StormEscape(55)` 叠 `TeleportManaPenaltyPercent`，再叠 `ManaPenaltyPercent`，`Plague(82)` 覆盖为 `MaxSC+MinSC`）；扣蓝后 `cost != 0` 发 `HealthChanged`；非 `ShoulderDash/BackStep/FlashDash` 回 `UserLocation{Direction=请求方向}`；本人 `S.Magic{Spell,TargetID,Location,Cast,Level}`，同图 DataRange(±16) 内其他玩家 `S.ObjectMagic{...SelfBroadcast:false}`（`MapObject.Broadcast` 排除自己）。
  - 目标解析：`resolve_target_id` 对照 `FindObject(targetID, 10)` —— `targetID == ObjectID` 取自己，否则当前图 10 格（切比雪夫）内找怪物或同图玩家；`CanFly` 逐格 `DirectionFromPoint`/`PointMove` 检查 `MapGrid::is_walkable`。
  - 逐技能对齐：FireBall(31)/GreatFireBall(34)（目标非法或 `!CanFly` → `targetID=0` 但 `cast` 仍为 true；伤害 `GetDamage(GetAttackPower(MinMC,MaxMC))`，延迟 `MaxDistance*50+500`）；ThunderBolt(36)（`!IsAttackTarget` 无动作；`Undead` ×1.5；延迟 500）；FlameDisruptor(47)（同雷但 `!Undead` ×1.5；延迟 500）；SoulFireBall(64)（`GetAmulet(1)` 读装备栏 14 槽找 `Type==Amulet(8) && Shape==0` —— 修正前误扫背包腰带格 4..6；无符 `cast=false,targetID=0`；有符但目标非法 `cast=true,targetID=0` 不扣符；成功 `ConsumeItem(item,1)` 数量-1/归零清格并下发 `S.DeleteItem`，延迟 `MaxDistance*50+500`）；Healing(61)（目标为空取自己且 `targetID=ObjectID`；`!IsFriendlyTarget` return；治疗量 `GetDamage(GetAttackPower(MinSC,MaxSC)*2) + Level`，延迟 500）。`GetPower = Math.Round(MPower/4*(Level+1)+DefPower)` 使用 .NET 银行家舍入，`MPower/DefPower` 的 `Bonus>0` 取 `[Base, Base+Bonus)`。
  - 延时结算（`process_world_tick`）：①重试队列；②到期 `PendingMagic` 按 `due_ms` 排序结算 `complete_magic` —— 单体伤害要求目标同图、`InRange(targetLocation, 2)`、`IsAttackTarget`：怪物走 `mac_armour`（`Random.Next(MagicResistWeight) < MagicResist` 判 Miss → `DamageIndicator kind=1`，否则 `GetDefencePower(MinMAC,MaxMAC)`；`armour >= damage` 判 Miss）→ `roll_critical`（`Random.Next(100) < CriticalRate*CriticalRateWeight` 时 `damage += floor(damage * ((CriticalDamage/CriticalDamageWeight)*10))`）→ 扣血并广播 `ObjectStruck`/`DamageIndicator{dealt,0}`/`ObjectHealth`，死亡走 `remove_monster` + `ObjectDied` + `ObjectRemove` + `roll_drops` + `grant_exp`；玩家目标走 `pk::is_attack_target`、`pk::on_player_hit`、`damage_armour`、`pk::handle_player_death`；命中（`attacked > 0`）或治疗成功才 `grant_level`；③`process_heal_regen` 对照 `HealAmount` 区块：`now > HealTime` 时 `HealTime = now+600`，`inc = Level/10 + HealAmount/10`，余量 `> 5+inc` 则本次 `5+inc` 并扣减余量，否则全部结算；`ChangeHP` 发 `HealthChanged`；HP 满清空 `HealAmount`。
  - `LevelMagic`（`level_magic_msgs`）：`exp = Random.Next(3)+1`（角色满级 `u16::MAX` 时 255），`Level < Level1/2/3` 直接 return 不发包；0→1 扣 `Need1`、1→2 扣 `Need2`、2→3 归零；升级时才先发 `S.MagicDelay{ObjectID,Spell,Delay=GetDelay()}` 再发 `S.MagicLeveled`；3 级不再获得经验；经验按 C# unchecked `ushort` 回绕。
  - `C.MagicKey(57)`（`set_magic_key`）：`Key>16 || OldKey>16` 视为英雄快捷键忽略；否则该技能设 `Key`，其他占用 `Key` 的技能清 0 并落盘。
  - `pk.rs` 新增 `is_friendly_target` 对照 `IsFriendlyTarget`（同会话、`GROUP` 同组、`RED_BROWN` 非红名非棕名、`GUILD` 同行会、`ENEMY_GUILD`/`ALL` 否、`PEACE` 是）。
  - 未对齐技能仍走 `legacy_effect`（旧纵切近似：群疗/增益/减益/传送/召唤/单体与范围伤害），已在 `DOC/UNFINISHED.md` 报备，后续逐技能替换。
- 测试：`magic.rs` 新增 12 项单测（真实 `GameData.db` 校验火球/雷电/治愈 `MagicInfo` 与 `GetPower/GetDamage` 银行家舍入、`MagicCost` 传送与全技能惩罚及 `Plague` 覆盖、`GetAttackPower/GetDefencePower` 幸运与边界、`GetArmour` 魔法躲避与 `MAC`、暴击权重公式、`LevelMagic` 门槛/升级包顺序/3 级封顶/`ushort` 回绕、`MagicKey` 占位清理与英雄键忽略、灵魂火符装备栏扣符与无符/非法目标、`Healing` 累加 `HealAmount` 与延时回血、`SpellTime` 锁定入重试队列并在解锁 tick 重试、火球命中/Miss/`MagicLeveled`、玩家目标 `MAC`/飘字/扣血）；`net.rs` 新增真实 `GameData.db` + 双 TCP 端到端 `cast_magic_flow_end_to_end`（火球术 `S.Magic{cast:true,target,level}`+`UserLocation`+`HealthChanged`+他人 `ObjectMagic`、延时 `DamageIndicator`/`ObjectStruck` 与怪物扣血、未学习技能只回 `UserLocation`、`LevelMagic` 升级 `MagicDelay{delay:1800}`+`MagicLeveled{level:1}`、灵魂火符 `S.DeleteItem` 扣装备栏护身符与无符 `cast:false,targetID:0`）。顺带修复两处既有测试的随机性缺陷（不改断言）：`pk_mode_death_revive_end_to_end` 掉落模板改为固定无绑定保护武器（原先取 `items` 哈希表首个键会随机命中 `DontDeathdrop`/`BreakOnDeath` 物品）、`login_select_enter_game_flow` 战斗循环放行合法的怪物重刷 `ObjectMonster` 包并放宽 `recv_where` 包上限以容纳怪物游走 `ObjectWalk` 突发。`cargo build --workspace` 无警告，`cargo test --workspace` 177 项全过（client 70 / common 40 / server 61 / tools 6）。
- 未覆盖：除已对齐 6 个技能外其余技能仍为 `legacy_effect` 近似（`MagicObject`/`SpellObject` 持续光效、地面法术、投射物、完整 `BuffType`、召唤/瞬移逐技能公式）；`S.ObjectEffect{Effect=Critical}` 未广播；治疗飘字（`DamageIndicator` 治疗）未广播以免与客户端扣血飘字冲突；麻痹/冰冻/眩晕无法施法未建模（`CanCast` 状态位）；`SkillGainMultiplier`（师徒/组队技能经验加成）恒 1；英雄技能键（`Key>16`）仅忽略；`Teleport/Blink/StormEscape` 只有蓝耗惩罚，传送落点逻辑未对齐；`Plague` 等 Debuff 仍走纵切。
