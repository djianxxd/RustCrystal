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

当前结果（2027-01-01）：`cargo test --workspace -- --test-threads=1` 共 373 项测试全部通过（client 102、common 55、server 148、tools 14、microgateway 30、guiedit 24；服务端二进制仍有一个既有 `Session.ip` 未使用警告）。Windows 下运行客户端测试需让 `SDL3.dll` 可被找到（`PATH` 加入 `client/native`）。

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
- 协议新增 `C.RequestGameData(157)` / `S.GameData(269)`（阶段 35 迁移至 `291`）：客户端进图/换图时带地图文件名请求；服务端按 kind 0=怪物 / 1=物品 / 2=刷怪点分批下发（每批 ≤128 条，单帧 <60KB），怪物/物品定义全量、刷怪点只发当前地图的 RESPAWN（避免一次发 6000+ 点）。对应原版逐条 `NewMonsterInfo`/`NewItemInfo` 的纵切合并版本。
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
- 未覆盖：其他物品使用（药品/卷轴/食物/坐骑饲料等）仍为旧纵切实现（`DeleteItem` 而非 `S.UseItem`、未走 `CanUseItem` 全量校验、卷轴 `Shape` 效果未实现）；GM `@DELSKILL` 等聊天命令与英雄系统（`HEROGIVESKILL`/英雄学习/英雄技能栏）未实现；`CharacterStats` 仍是 Rust 扩展包（ID 124 与 C# `ObjectEffect` 冲突，属既存约定，未在本阶段调整；阶段 35 已迁移至 287 让出 124）。

## 释放技能：施法校验、延时结算、技能升级与逐技能对齐（阶段 33）
- 背景：按 `DOC/AI_STRICT_DEV_PROMPT.md` 的 P0 第 4 项推进服务端（客户端不做，仅协议编译适配）。此前技能释放集中在 `items.rs` 的纵切 `cast_magic`（按 `MagicEffect` 类别近似：立即结算、自造聊天提示、冷却/动作锁定/延时动作/魔法躲避/MAC/暴击/升级阈值全缺）。本次以 C# `Crystal` 服务端为唯一真值源：`MirConnection.Magic`（`MirConnection.cs:2140`）、`HumanObject.BeginMagic`/`Magic`/`CanCast`/`MagicCost`（`HumanObject.cs:152,3458,3468,3488`）、`MagicInfo.GetDamage/GetPower/MPower/DefPower/GetDelay`（`MagicInfo.cs:180-221`）、`MapObject.CanFly/FindObject/IsAttackTarget/GetAttackPower/GetDefencePower/GetArmour`（`MapObject.cs:243,263,331,395,440,476`）、`MonsterObject.Attacked`（`MonsterObject.cs:2700`）、`HumanObject.Attacked`（`HumanObject.cs:7224`）、`CompleteMagic`（`HumanObject.cs:5995`）、`LevelMagic`（`HumanObject.cs:7035`）、`HealAmount` 延时治疗（`HumanObject.cs:625`）。
- 协议（`common/src/protocol.rs`）：补齐/修正施法相关包字段（`C.Magic(58)` 含 `object_id/spell/direction/target_id/x/y/spell_target_lock`，`C.MagicKey(57)`，`S.Magic(120){spell,target_id,x,y,cast,level,secondary_target_ids}`，`S.ObjectMagic(123){object_id,x,y,direction,spell,target_id,target_x,target_y,cast,level,self_broadcast,secondary_target_ids}`，`S.MagicDelay(121){object_id,spell,delay}`，`S.MagicLeveled(119){object_id,spell,level,experience}`，`S.UserLocation(23)`、`S.DeleteItem`、`S.HealthChanged`、`S.DamageIndicator(75)`、`S.ObjectStruck`、`S.ObjectHealth(139)`）。删除此前误加的 `S.ObjectProjectile(125)`：C# 中 125 是 `GainGold`（与既有常量冲突），且该包字段与 C# `ObjectProjectile`（`MirProjectile` 专用）不符，待投射物阶段按 C# 真实定义补回（阶段 35 已按 C# 真实定义补回 `ObjectProjectile(125)`，Rust 扩展 `GainGold` 迁移至 288）。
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


## 释放技能续作：群攻/直线/群疗延时结算（阶段 34）
- 背景：`DOC/UNFINISHED.md` P0 第 4 项续作，把 7 个范围/直线/群疗技能从 `legacy_effect` 立即结算近似替换为 C# `Map.CompleteMagic` 延时结算，仍以 `F:/code/Mir2/Crystal` 服务端为唯一真值源（客户端不做，`common` 无协议改动）。
- 真值源：`HumanObject.cs:3613-3679`（Magic 分支；`spellTargetLock` 取目标当前位置 `3644/3663`；FlameField `SpellTime+2500` 返回后置），`HumanObject.cs:4192-4212`（HellFire：+500ms、4 步、3 级 ±1 方向两条线），`4231-4237`（FireBang）、`4298-4304`（Lightning）、`4353-4359`（ThunderStorm）、`4615-4621`（MassHealing）；`Map.cs:860-862`（`DelayedType.Magic → CompleteMagic`）、`920-2422`（`CompleteMagic` 结束 `if (train) player.LevelMagic(magic)` 2419-2420）：HellFire `937-980`、FireBang/IceStorm `1013-1058`、Lightning `1251-1282`、MassHealing `1317-1363`、ThunderStorm/FlameField `1365-1407`；`Cell.Valid = Attribute == Walk`（`Map.cs:2602`）与 `ValidPoint`（`Map.cs:698`）；真实 `GameData.db` 的 `Magics` 表参数（HellFire 10/3 威力 `round(14/4*(L+1))+6`、FireBang 14/4 `round(8/4*(L+1))+8`、Lightning 38/7 `round(12/4*(L+1))+12`、ThunderStorm 29/9 `round((10..30)/4*(L+1))+(10..30)`、IceStorm 33/3 `round(12/4*(L+1))+14`、FlameField 45/8 `round(100/4*(L+1))+25`、MassHealing 28/3 `round(10/4*(L+1))+4`，倍率均 1.0，射程 0/9/0/0/9/0/9）。
- 状态（`server/src/state.rs`）：`PendingMagicKind` 新增 `HellFireStep{location_x,location_y,dir,remaining,damage}`、`AreaDamage{x,y,radius,damage,thunder_storm}`、`LineDamage{x,y,dir,steps,damage}`、`AreaHeal{x,y,amount}`；`PendingMagic` 新增 `map: String`（C# 延时动作挂在施法时的 `CurrentMap.ActionList`，`process_world_tick` 改按 `pending.map == current_map` 过滤，`apply_magic_damage_player` 同图校验改用 `pending.map`）。仍为运行时状态，存档格式未变。
- 服务端逻辑（`server/src/magic.rs`）：
  - 施法分支：HellFire(35) 取 MC 攻击力算一次威力后入 1 条线（3 级追加 `(Direction+1)%8`、`(Direction-1+8)%8` 共 3 条，延迟 500ms）；FireBang(38)/IceStorm(46) 以 `spellTargetLock ? 目标当前位置 : 请求坐标` 为中心入 `AreaDamage{radius:1}`；Lightning(40) 从自身位置沿请求方向入 `LineDamage{steps:6}`；ThunderStorm(42)/FlameField(49) 以自身位置入 `AreaDamage{radius:2}`（`thunder_storm` 仅 42 为 true）；MassHealing(75) 取 SC 攻击力并按 `spellTargetLock` 取点入 `AreaHeal`；均延迟 500ms，`S.Magic`/`S.ObjectMagic` 字段与阶段 33 一致。
  - 延时结算：新增 `cell_valid`（对应 `ValidPoint`/`cell.Valid`）与 `cell_targets`（同格怪物+玩家按 `ObjectID` 升序确定性排序，近似 C# `cell.Objects` 链表）；`HellFireStep` 每步 `PointMove(1)`、`remaining -= 1`，落点非法直接终止不重排，合法且 `remaining>0` 时在 `now+100` 重排下一步，再对本格可攻击目标 `Attacked(value, MAC)`；`AreaDamage` 逐格跳过非法格，FireBang/IceStorm 对 3×3 内可攻击目标全额伤害且仅 `Attacked>0` 训练，ThunderStorm/FlameField 对 5×5 内目标，ThunderStorm 非不死系伤害 `/10`（整型截断）且命中任意可攻击目标即训练，FlameField 全额；`LineDamage` 沿方向逐格前进 6 步（不检查可走性，非法格跳过但继续前进），每格只对第一个可攻击目标结算后 `break`；`AreaHeal` 对 3×3 友方未满血目标 `HealAmount = min(ushort.MaxValue, HealAmount + value)` 且命中即训练。`train` 后统一 `grant_level`（`S.MagicDelay`/`S.MagicLeveled` 规则沿用阶段 33）。
  - 未对齐技能仍走 `legacy_effect`（火墙 39/魔法盾 43/圣言术 44/诱惑/隐身/召唤/传送/其它 Buff 与 `HealingCircle(86)` 的地面持续法术等），已在 `DOC/UNFINISHED.md` 逐条报备。
- 测试：`magic.rs` 新增 7 项单测（真实 `GameData.db` 7 技能字段与 `GetPower/GetDamage`、ThunderStorm 随机威力范围；HellFire 3 级 3 条线/4 步 500→800ms 逐格命中与待结算步数；HellFire 每步训练 `MagicLeveled` 与撞墙终止；FireBang/IceStorm 3×3 命中/墙格跳过/多目标只训练一次/目标锁定与空目标回退/冰咆哮同分支；Lightning 6 格只打每格第一个可攻击目标、跳过宝宝与墙格、第 7 格不中；ThunderStorm 5×5 不死全额/非不死 `/10`/墙格与范围外跳过，FlameField 全额与 `SpellTime+2500`；MassHealing 3×3 友方未满血 HealAmount 累加与回血、范围外/满血/墙格跳过、目标锁定与空目标回退）。`net.rs` 新增真实 `GameData.db` + 双 TCP 端到端 `aoe_magic_flow_end_to_end`（FireBang 命中相邻两怪并核对飘字/`ObjectStruck`/`ObjectHealth`/一次 `MagicLeveled`；ThunderStorm 不死与非不死伤害比 1/10；Lightning 直线两怪同额命中；MassHealing 自身与同格队友 `S.HealthChanged` 回血且 `HealAmount` 结算清零）。`cargo build --workspace` 通过，`cargo test --workspace` 185 项全过（client 70 / common 40 / server 69 / tools 6）。
- 未覆盖/风险：① 仍走 `legacy_effect` 的技能：火墙(39，需 `SpellObject` 地面持续法术)、魔法盾(43)、圣言术(44)、诱惑/隐身/群隐/灵魂火符之外的护身符类及其它 Buff/Debuff/传送/召唤/范围技能；② 群攻/群疗对友方怪物/宠物/英雄目标未覆盖（Rust 无对应实体），目前只覆盖玩家；③ `OperateTime = 0`（群疗/受击打断动作）无对应字段；④ AoE 结算顺序按 `ObjectID` 升序确定性排序，C# 为 `cell.Objects` 链表顺序；⑤ `SpellObject`/`Missile` 与 `S.ObjectEffect` 缺失同阶段 33。



## 持续法术与 Buff 基础设施（阶段 35）
- 背景：阶段 33/34 的未覆盖项集中在 C# 原版协议包缺失与公共基础设施——完整 `BuffType`/`Buff`/`RefreshBuffs`、`SpellObject` 地面持续法术、`ObjectEffect`/`ObjectProjectile`/`ObjectSpell` 等原版包、群攻群疗对宠物目标、`OperateTime` 与 AoE 进入序；同时发现 Rust 既有扩展包号与 C# 原版包号冲突（`CHARACTER_STATS(124)` 撞 `ObjectEffect`、`GAIN_GOLD(125)` 撞 `ObjectProjectile`、`OBJECT_GOLD(126)` 撞 `RangeAttack`、`STATUS_EFFECT(127)` 撞 `Pushed`、`EQUIPPED_ITEM(199)` 撞 `EquipSlotItem`、`GAME_DATA(269)` 撞 `SetTimer`）。本次以 `F:/code/Mir2/Crystal` 服务端为唯一真值源补齐基础设施，仅做服务端与协议层（客户端只做最小编译/解码适配）。
- 真值源：`Shared/Data/ClientData.cs:575-633`（`ClientBuff.Load/Save`）、`Server/MirDatabase/BuffInfo.cs:19-84,256-273`（59 项 `BuffInfo` 硬编码表、`BuffType`/`BuffStackType`/`BuffProperty`、`ToClientBuff`）、`Server/MirDatabase/Buff.cs`、`Server/MirObjects/MapObject.cs:589-715`（`AddBuff`/`RemoveBuff` 叠层与 `PauseInSafeZone`）、`Server/MirObjects/HumanObject.cs:366-500,2366-2395,7591-7608`（`ProcessBuffs`/`RefreshBuffs`/`AddBuff`）、`Server/MirObjects/SpellObject.cs:9-560`（`Process`/`ProcessSpell`/`GetInfo`）、`Server/Map.cs:1180-1215,1520-1550`（火墙/毒云生成参数）、`Server/Envir.cs:2338,2484`（`OperateTime` 判定与清零）、`Shared/Enums.cs:1296-1333`（`SpellEffect`）、`Shared/ServerPackets.cs`（`ObjectEffect`/`ObjectProjectile`/`ObjectSpell`/`AddBuff`/`RemoveBuff`/`PauseBuff`/`SetConcentration`/`SetElemental`）。
- 协议（`common/src/protocol.rs`）：
  - 包号迁移与冲突修正：删除 Rust 扩展 `STATUS_EFFECT(127)`；`CHARACTER_STATS` 124→287、`GAIN_GOLD` 125→288、`OBJECT_GOLD` 126→289、`EQUIPPED_ITEM` 199→290、`GAME_DATA` 269→291（均 ≥ 287 空闲段）；新增 C# 原版 `OBJECT_EFFECT(124)`、`OBJECT_PROJECTILE(125)`、`ADD_BUFF(144)`、`REMOVE_BUFF(145)`、`PAUSE_BUFF(146)`、`OBJECT_SPELL(149)`、`SET_CONCENTRATION(216)`、`SET_ELEMENTAL(217)`。
  - 字节布局逐字段对齐 C#：`ObjectEffect{ObjectID, Effect(SpellEffect u8), EffectType, DelayTime, Time}`、`ObjectProjectile{Spell, Source, Destination}`、`ObjectSpell{ObjectID, Location(X,Y), Spell, Direction, Param}`、`SetConcentration{ObjectID, Enabled, Interrupted}`、`SetElemental{ObjectID, Enabled, Casted, Value, ElementType, ExpLast}`、`RemoveBuff{Type, ObjectID}`、`PauseBuff{Type, ObjectID, Paused}`；`AddBuff` 负载为 `ClientBuffView`：`Type u8, Visible bool, ObjectID u32, ExpireTime i64, Infinite bool, Paused bool, Stats(count i32 + (Stat u8, value i32)*，按 Stat 升序、value==0 不写), Values(count i32 + i32*)`。
  - 测试：`buff_and_effect_packets_match_csharp_byte_layout` 逐字节校验 `AddBuff` 与各包 body 并校验 Rust 扩展包号均 ≥ 287；`special_effect_packets_roundtrip` 改用 `ObjectEffect`。
- 数据（`common/src/data.rs`）：新增 `buff_type`（全部 `BuffType` 常量）、`buff_stack`（`RESET_DURATION`/`STACK_DURATION`/`STACK_STAT`/`STACK_STAT_AND_DURATION`/`RESET_STAT`/`RESET_STAT_AND_DURATION`/`INFINITE`）、`buff_property`（`Visible`/`PauseInSafeZone` 等）、`stat`（`MinAC..MPPerSecond`、`ExpRatePercent`/`DamageReductionPercent`/`EnergyShieldPercent` 等键）以及 `BuffInfo{buff_type, stack_type, properties, icon, visible}` + `BUFF_INFOS` 59 项（顺序与 C# `BuffInfo.Load()` 一致，`GameMaster.Visible = Settings.GameMasterEffect` 默认 false，`Server/Settings.cs:303`）、`buff_info(u8)`。测试 `buff_info_table_matches_csharp_buff_load` 校验表项顺序与属性。
- 状态与存档（`server/src/state.rs`）：`CharacterBuff` 重写为完整 `Buff`（`buff_type/object_id/expire_time_ms/infinite/paused/caster_name/caster_object_id/stats/values/flag_for_removal/last_time_ms/next_time_ms`，`client_view(visible)` 生成 `ClientBuffView`）；新增 `SpellObject`（`object_id/map/x/y/spell/direction/param/caster_*/value/tick_speed_ms/bonus_dmg/tick_time_ms/start_time_ms/expire_time_ms/show/decoration`，对应 C# `SpellObject` 字段）；`Character` 增加 `operate_time_ms`/`enter_seq`，`Monster` 增加 `operate_time_ms`/`enter_seq`/`heal_amount`/`heal_time_ms`；`RuntimeState` 增加 `spell_objects: Vec<SpellObject>`、`next_spell_object_id`（初值 `0x4000_0000`）、`next_enter_seq`/`alloc_enter_seq()`。存档格式未变（均为运行时字段）。
- 服务端逻辑（`server/src/magic.rs`，`world.rs` 接入 tick）：
  - Buff 系统：`apply_buff_to_character` 按 `BuffStackType` 叠层/合并（重置/叠加持续时间/属性合并、`PauseInSafeZone && InSafeZone → Paused`），`add_buff_player` 给本人下发 `S.AddBuff`、`Info.Visible` 时广播，并对 `MagicShield`/`ElementalBarrier` 广播 `S.ObjectEffect{MagicShieldUp/ElementalBarrierUp}`，`remove_buff_player` 标记移除，`process_buffs` 复刻 `HumanObject.ProcessBuffs`（每 1000ms 扣剩余时间、安全区切换发 `S.PauseBuff`、到期/标记移除发 `S.RemoveBuff` 并按类型广播 `MagicShieldDown`/`ElementalBarrierDown` 或给本人发 `S.SetConcentration{Enabled:false}`）；`derived_stats` 的 `RefreshBuffs` 等价逻辑遍历未暂停 Buff 将 `stat::*` 键累加到角色属性（含百分比键），`world::tick` 不再按 `Instant` 截断旧 Buff。
  - `SpellObject` 框架：`spawn_spell_object` 生成对象并广播 `S.ObjectSpell`（`tick_time`/`start_time` 默认 0，下一 tick 立即首次结算），`process_spell_objects` 复刻 `SpellObject.Process`（到期或火墙/传送门/爆炸陷阱/转生/治愈圈且施法者离线时移除；火墙施法者不在同图移除；`now >= tick_time` 时推进 `tick_time += tick_speed` 并对当前格目标执行 `spell_object_process`），当前已实现火墙分支（仅玩家/怪物且未死亡且 `IsAttackTarget` → `Attacked(Caster, Value, MAC, false)`），其余 `Spell` 分支待阶段 37/38 按 C# `ProcessSpell` 接入。
  - `ObjectEffect`：暴击（玩家/怪物伤害路径 `roll_critical` 命中时广播 `S.ObjectEffect{Effect=Critical}`）、治疗（群疗/吸血飘字 `S.ObjectEffect{Effect=Healing}`）；`legacy_effect` 的 `Buff` 分支改为走真实 `add_buff_player`（按旧技能映射到 `MagicShield/MagicBooster/SwiftFeet/Fury`，30 秒、带 AC/MC/攻速/DC 属性），`Debuff` 分支删除 `S.StatusEffect` 改广播带 `buffs` 字节的 `S.ObjectMonster` 同步中毒图标。
  - 群攻/群疗与宠物：`AreaHeal` 对范围内未满血宠物怪物累加 `Monster::heal_amount`，`process_heal_regen` 每 600ms 同时结算玩家与宠物（宠物 `ObjectHealth` 广播百分比血条并同步 `S.ObjectHealth`）；`cell_targets` 的排序改为按 `enter_seq`（未分配排最后）再按 `object_id` 兜底，近似 C# `Cell.Objects` 追加序（`Map.cs:2625`），新刷怪/进图玩家分配 `enter_seq`。
  - `OperateTime`：新增字段与 `reset_operate_time` 辅助（`target.OperateTime = 0` 表示立刻可行动），为后续 `MapObject.Process` 时间片与打断动作（群疗/受击）保留语义；当前世界 tick 仍逐对象处理。
- 客户端（`client/src/main.rs`、`ui.rs`，最小编译/解码适配）：`GameState.buffs` 改为 `Vec<(u8, String, Instant)>`；处理 `S.AddBuff`（仅本人、按 `expire_time`/`infinite` 折算持续）、`S.RemoveBuff`（本人或怪物）、`S.ObjectEffect`（治疗/魔法盾/元素护盾/暴击 → 飘字或提示）、`S.PauseBuff`/`S.ObjectProjectile`/`S.ObjectSpell`/`S.SetConcentration`/`S.SetElemental`（暂忽略）；新增 `buff_name(u8)`；旧 `S.StatusEffect` 分支删除。
- 测试：`common` 新增 2 项（`buff_and_effect_packets_match_csharp_byte_layout`、`buff_info_table_matches_csharp_buff_load`）；`magic.rs` 新增 5 项单测（`buff_stacking_expiry_packets_and_safe_zone_pause` 覆盖叠层/到期/可见广播/暂停发包；`spell_object_firewall_ticks_damages_and_expires` 覆盖火墙逐跳伤害/耗时/到期；`magic_critical_broadcasts_object_effect`；`aoe_order_follows_enter_sequence_and_mass_healing_includes_pets` 覆盖 `enter_seq` 序与宠物群疗；`operate_time_reset_helper_matches_csharp_semantics`）；`net.rs` 的 `special_effects_flow` 末尾追加魔法盾 Buff 端到端（真实施法 43 → 本人 `S.AddBuff` 带 AC+4 与 30000ms、广播 `S.ObjectEffect{MagicShieldUp}` → 推进 31 秒 → 本人 `S.RemoveBuff` 并广播 `S.ObjectEffect{MagicShieldDown}`，角色不残留 Buff）。`cargo build --workspace` 通过，`cargo test --workspace` 192 项全过（client 70 / common 42 / server 74 / tools 6）。
- 未覆盖/风险：① 技能施放尚未接入 `spawn_spell_object`（火墙/毒云/火雨等仍走 `legacy_effect`，仅框架与火墙 tick 可用）；`S.ObjectProjectile` 仅有协议/客户端解码，投射物发射逻辑待阶段 36；② `SpellObject.ProcessSpell` 仅火墙分支，其余技能（毒云/爆裂陷阱/治愈圈/传送门等）待阶段 37/38；③ Buff 仅由旧 `Buff` 类技能映射接入少量 `BuffType`，其余 Buff/Debuff 技能逐条替换；`BuffType` 对麻痹/冰冻等施法状态未接入 `CanCast`；④ 宠物仅覆盖召唤类怪物与治疗，其余 AI/属性未对齐；⑤ `OperateTime` 仅字段与清零辅助，世界 tick 尚未按时间片跳过；⑥ `SetElemental` 仅协议与数据，元素属性系统未接入。

## 道士技能、中毒/复生与召唤宠物（阶段 36）
- 背景：阶段 35 遗留的 `legacy_effect` 纵切技能、缺失的中毒状态与复生/隐身/召唤链路，本次按 C# 原版把 21 个道士技能全部替换为真实实现，并补齐对应协议、状态与 `SpellObject` 分支；仍以 `F:/code/Mir2/Crystal` 服务端为唯一真值源（客户端仅做最小编译/解码适配）。
- 真值源：`Server/MirObjects/HumanObject.cs`（`BeginMagic` 3458/3488、`CompleteMagic` 5995 起、`ProcessBuffs` 401-500、`GetAmulet` 6960、`GetPoison` 6990、`LevelMagic` 7035、`ApplyPoison` 7512-7605、`ProcessPoison`、复生状态 277-289、`Reincarnation` 4731-4786 等）、`Server/MirObjects/MapObject.cs`（`Hidden` 80-95、`ApplyPoison` 180、`IsAttackTarget` 440、`Push`/`Pushed`）、`Server/MirObjects/SpellObject.cs`（`Process` 60-121、`ProcessSpell` 123-500）、`Server/MirObjects/MonsterObject.cs`（`ProcessPoison`、`Attacked` 2700 起）、`Server/Map.cs`（`CompleteMagic` 道士分支、`ProcessPoisons`、`ProcessSpellObjects`）、`Shared/ServerPackets.cs` 与真实 `Envir/GameData.db`（`Magics`/`Monsters`/`Items` 表）。
- 协议（`common/src/protocol.rs`）：新增 C# 原版 `S.Poisoned(96){poison:u16}`、`S.ObjectPoisoned(97){object_id:u32,poison:u16}`、`C.AcceptReincarnation(108)`、`C.CancelReincarnation(109)`、`S.ObjectHidden(147){object_id:u32,hidden:bool}`、`S.CancelReincarnation(207)`、`S.RequestReincarnation(208)`；`S.ObjectHidden` 按 C# 单字节 bool 编码。测试 `poison_state_packets_match_csharp_layout` 校验 96/97 包号与逐字节布局，`reincarnation_and_hidden_packets_match_csharp_layout` 校验 108/109/147/207/208 包号与空负载/单字节布局。
- 数据与状态（`common/src/data.rs`、`server/src/state.rs`）：
  - `common::data::poison_type` 位掩码常量：None 0、Green 1、Red 2、Slow 4、Frozen 8、Stun 16、Paralysis 32、DelayedExplosion 64、Bleeding 128、LRParalysis 256、Blindness 512、Dazed 1024；`BuffInfo`/`stat` 沿用阶段 35 完整表（本阶段用到 `MAX_AC`/`MAX_MAC`/`MIN_DC`/`MAX_DC`/`MAX_MC`/`MAX_SC`、`MAX_DC_RATE_PERCENT`/`MAX_MC_RATE_PERCENT`/`MAX_SC_RATE_PERCENT`、`ATTACK_SPEED_RATE_PERCENT`、`ENERGY_SHIELD_PERCENT`/`ENERGY_SHIELD_HP_GAIN`）。
  - `Character` 新增 `poisons: Vec<Poison>`、`current_poison: u16`、`hidden`、`rev_time_ms`、`reincarnation_host`/`reincarnation_ready`/`active_reincarnation`/`reincarnation_target`/`reincarnation_expire_time_ms`；`Monster` 新增 `poisons`、`shock_time_ms`、`hallucination_time_ms`、`hidden`、`monster_buffs: Vec<MonsterBuff>`、`base_move_speed_ms`/`base_attack_speed_ms`；`RuntimeState` 新增 `spell_objects: Vec<SpellObject>`、`next_spell_object_id = 0x4000_0000`、确定性 xorshift64 `rand()`/`next_int()`（测试可用固定种子复现）与 `PendingMagicKind` 全部道士分支（Poisoning/SummonPet/RecallPet/Hiding/MassHiding/ShieldBuff/Purification/Revelation/PoisonCloud/TrapHexagon/ReincarnationComplete/Hallucination/Curse/PetEnhancer/Plague/HealingCircle）。均为运行时状态，存档格式未变。
- 服务端逻辑（`server/src/magic.rs`、`server/src/pk.rs`，`net.rs`/`world.rs` 接入）：
  - 中毒系统：`apply_poison_player`/`apply_poison_monster` 对齐 C# `ApplyPoison` 同类型毒覆盖/刷新与攻击者染棕规则；`player_armour_rate`（每层 RED `-0.10`）、`player_damage_rate`（每层 STUN `+0.20`）、`monster_armour_rate`（每层 RED `-0.5`）、`monster_damage_rate`（每层 STUN `+0.5`）；`process_poisons` 每跳（`tick_time + tick_speed`）对玩家累加 GREEN/BLEEDING 伤害、到期当跳不再计伤并下发 `S.Poisoned`（本人）/`S.ObjectPoisoned`（同图广播）、`S.HealthChanged`/`S.DamageIndicator` 与 10 秒 `last_hitter`；对怪物 SLOW 每跳 `move_speed_ms`/`attack_speed_ms +100`（上限 3500），到期先恢复基础速度再跳过当跳伤害；`player_blocked_move`（FROZEN/PARALYSIS/LR_PARALYSIS）、`player_blocked_cast`（FROZEN/PARALYSIS/STUN/DAZED）、`monster_incapacitated`（上述状态或 `shock_time_ms`/`hallucination_time_ms` 未到期）接入移动/施法/怪物 AI 校验。
  - 道具读取：`find_amulet`/`find_poison`/`consume_item` 对齐 `GetAmulet`/`GetPoison`/`ConsumeItem`，遍历 14 个装备槽（按槽位顺序取第一份匹配 `shape` 的毒药/护身符/复活符），扣减后下发 `S.DeleteItem` 并在数量归零时清空槽位。
  - 21 个道士技能从 `legacy_effect` 替换（`cast_taoist_spell`/`complete_taoist_magic`）：EnergyRepulsor(72) 逐格推动了目标并按 `Pushed` 规则停墙；Poisoning(63) 校验攻击目标、扣 1 份绿/红毒，绿毒伤害 `value/15+level+1+next_int(pa)`、红毒 `value=0`，持续 `value*2+(level+1)*7`、`tick_speed=2000`；SummonSkeleton(65)/SummonShinsu(78)/SummonHolyDeva(80) 按真实 `Monsters` 表生成、`max_pet_level`/等级属性/速度公式、护身符消耗 1/5/2、同名宠物与上限 2 只、`NoPets` 地图提示与 `RecallPet` 重定位；Hiding(67)/MassHiding(68)/SoulShield(69)/BlessedArmour(71) 真实 `Hiding`/`SoulShield`/`BlessedArmour` Buff 与 3×3/7×7 友方范围；Purification(74) 清 Debuff 与全部中毒（失败概率 `next_int(4) > level`）；Revelation(70) 设置 `rev_time_ms`；EnergyShield(84) 按幸运/等级概率与 `100/chance`（银行家舍入）写入 `ENERGY_SHIELD_PERCENT/HP_GAIN`，受击时 `apply_energy_shield_heal`；UltimateEnhancer(77) 扣 1 护身符并按目标职业写 `MAX_DC`/`MAX_MC`/`MAX_SC`（怪物按 `MAX_DC`）；PetEnhancer(85) 给友方怪物加 DC/AC；Curse(81) 概率判定、7×7 命中几率、SLOW 毒与 `Curse` Debuff（DC/MC/SC 与攻速百分比）；Plague(82) 概率毒类型（SLOW/FROZEN/绿/红/NONE）、对玩家先扣 MP 再 `max_sc*2` 伤害；PoisonCloud(83) 5 护身符 + 5 绿毒生成 3×3 `PoisonCloud` 地面法术；TrapHexagon(73) 只扫两行确认怪物后生成 8 个陷阱 `SpellObject` 并设置 `shock_time_ms`；Reincarnation(79) 完整施法时序（`cast_time=|(level+1)*1000-9000|`、Ready 窗口 5 秒、`RequestReincarnation`/`CancelReincarnation`、`AcceptReincarnation` 半血原地复活并广播 `ObjectRevived`、`process_reincarnation_timeouts` 清理与“复活失败”提示）；Hallucination(76) 7 格内概率命中后写入 `hallucination_time_ms`（10–29 秒）并扣 1 护身符；HealingCircle(86) 3×3 `HealingCircle` 地面法术（`expire=10_000+5_000*level`、`tick=400`），友方未满血 `heal_amount=25` + 治疗飘字，敌对伤害并附 SLOW 毒。
  - `SpellObject.ProcessSpell`：在火墙之外新增 POISON_CLOUD（每 1000ms 对可攻击目标伤害后附加 GREEN 毒 `value=(min_sc+max_sc)/2+bonus`、`duration=12`）、HEALING_CIRCLE、TRAP_HEXAGON 与 REINCARNATION 的生成/到期/中断移除分支；`process_spell_objects` 处理 `Reincarnation` 就绪与施法者离线/取消移除，并广播 `S.ObjectSpell`/`S.ObjectRemove`。
  - `attempt_cast` 修正：`snap.direction` 同步本次 `req.direction % 8`，保证召唤宠物的朝向格/自身朝向与 C# `BeginMagic` 先写 `Direction` 一致（由召唤宠物测试暴露）。
- 测试：`magic.rs` 新增 12 项单测（`poisoning_consumes_green_and_red_poisons_and_applies_poison`、`poison_processor_ticks_rates_slow_and_broadcasts_state`、`summon_pets_use_real_monster_table_consume_amulets_and_enforce_caps`、`hiding_mass_hiding_and_shield_buffs`、`purification_revelation_and_energy_shield`、`enhancers_ultimate_and_pet_enhancer`、`poison_cloud_spawns_3x3_objects_and_applies_green_poison`、`healing_circle_heals_allies_damages_enemies_and_regens_over_time`、`trap_hexagon_scans_two_rows_and_spawns_eight_objects`、`curse_applies_slow_poison_and_stat_debuff_when_roll_passes`、`plague_poisons_monsters_and_drains_player_mp`、`reincarnation_timeline_accept_cancel_and_timeout`），覆盖中毒速率/到期广播、召唤属性/扣符/上限、隐身与护盾、净化/启示/能量盾、强化、毒云/治愈圈/陷阱/诅咒/瘟疫/复生全时间线；`common` 新增 1 项协议布局测试。`cargo build --workspace` 通过，`cargo test --workspace -- --test-threads=1` 全绿（client 83 / common 50 / server 105 / tools 13 / microgateway 29，合计 280 项；其中 server 含并行合入的仓储/商品改动测试）。
- 未覆盖/风险：① 其他职业技能（战士剑术、法师火墙(39)/魔法盾(43)/圣言术(44)/诱惑/瞬移等、刺客/弓手技能）仍走 `legacy_effect`；② 玩家 SLOW 毒的 `GetDelayTime` 移动/攻击间隔翻倍未接入，`war`（行会战）判定恒 false 保持既有纵切；③ `SpellObject.ProcessSpell` 未覆盖爆裂陷阱/传送门/火雨等其余分支，`ObjectProjectile` 仍未发射；④ 召唤宠物仅对齐召唤/属性/重定位与基础治疗，复杂怪物 AI 与 200+ 特殊怪未覆盖；⑤ 客户端只把新增包纳入解码/忽略分支，未实现中毒/隐身/复生/地面法术的 UI 与特效表现；⑥ 中毒致死/掉落归因与组队分配细节仍按既有单机施法者归因近似。

## SDL3 客户端 P0 断点与 Mir2Config（2026-12-27）
- PK/宠物模式：`S.ChangeAMode`/`S.ChangePMode` 回包更新 `GameState.a_mode/p_mode` 并写入原版中文提示；`on_key` 按原版 `KeyBindSettings` 默认键位加 `Ctrl+H`（Peace→Group→Guild→EnemyGuild→RedBrown→All，300ms 节流、Shift 必须抬起）与 `Ctrl+A`（Both→MoveOnly→AttackOnly→None→FocusMasterTarget，500ms 节流、Alt 必须抬起），帮助页同步列出。
- 死亡/复活/复生：`S.Death` 设 `dead/dead_at`、播 Die→Dead（`player_anim_state` 支持 Die/Revive 播完再落 Dead/Standing），死亡期间拦截移动/自动寻路/攻击/施法/Space；Die 4×100ms 播完后由 `tick_animation_at` 弹原版 DiedTip「你已经死亡，是否要在城镇复活？」（`ConfirmAction::TownRevive`，Yes 发 `C.TownRevive`）；`S.Revived` 清死亡、回 Standing、挂 `Magic2/1220` 20 帧×2000ms 光效并播 20791 音效；`S.ObjectRevived` 让其他玩家/怪物原地复活并播 `ACT_REVIVE` + 光效；`S.ObjectDied` 对自己的回送忽略、对怪物保持尸体逻辑、对其他玩家改为保留并 `dead=true`；`S.RequestReincarnation` 在死亡且动画播完后弹「你想要复活吗？」（Yes 发 `C.AcceptReincarnation`），`S.CancelReincarnation` 关闭该确认框。
- 名字颜色/隐身：`S.ColourChanged`/`S.ObjectColourChanged` 存 ARGB，`WorldMarker` 名字绘制优先 `argb_colour`；`S.ObjectHidden` 设 hidden，`draw_entity_frame` 经 `gfx.image_with_alpha/reset_image_alpha` 以 128 透明度绘制实体本体（名字标签保持不透明，同 C# `MapObject.CreateLabel`）。服务端 `enter_game` 补发自身 `S.ColourChanged`，`sync_player_visibility`/`sync_map_player_visibility`/`sync_mover_visibility` 在 `ObjectPlayer` 后补发 `S.ObjectColourChanged`（精简版实体包不带 NameColour）。
- `client/src/config.rs`：按 C# `Client/Settings.cs` 读写 `Mir2Config.ini`（当前工作目录）。读取：`[Graphics] DoorAnimation`（默认 False，登录成功直接进选人，同 `LoginScene.cs:398`）、`[Network] UseConfig`+`IPAddress/Port`（`UseConfig=True` 时覆盖命令行未显式给出的 `--host/--port`）、`[Sound] Volume/Music`（>100→100、<=0→0）、`[Game] AccountID/Password`（预填，非空且通过原版长度校验时握手后自动登录，同 `LoginDialog.Show`）、`SkillMode/SkillBar/Effect/DropView/NameView/HPMPView/TransparentChat/NewMove/UIScalePercent`、`[Filter] Filter*Chat` 8 项；布尔严格按 C# `bool.TryParse`（只认 True/False）。保存：只写上述可变项，复用磁盘内容保留注释/未知键/分节顺序/BOM/CRLF，`AccountID/Password` 与 `[Network]` 只读不写回；退出（`CMain.Save` → `Settings.Save`，同 `CMain.cs:2120`）与切换窗口缩放（`MainDialogs.ApplyWindowScale`，同 `MainDialogs.cs:2883`）时落盘。
- 测试：client 新增 5 项 `config::tests::*`、3 项 `tests::client_config_applies_mir2config_and_auto_logins_when_credentials_present`/`login_success_skips_door_animation_when_disabled`/`save_client_config_round_trips_managed_settings_only`，并更新选角测试显式打开 `door_animation`；server 新增 `world::tests::visibility_sync_supplies_name_colour_for_other_players`、client 5 项 PK/死亡/复生/颜色/动画测试（见 `.workbuddy/memory/2026-12-27.md`）；修复 `pk_mode_death_revive_end_to_end` 的逻辑时钟为 0、怪物误杀、ACAgility 闪避未重试、乙未复活、乙清空装备后 DC=0 等偶发/必挂问题。全量 `cargo test --workspace -- --test-threads=1` 357 项通过（client 100、common 55、server 134、tools 14、microgateway 30、guiedit 24）。
- 发布：`scripts/build-dist.ps1` 从 `-CrystalRoot` 复制 `Mir2Config.ini` 模板到 `dist/client`；release 重建后更新 `dist/client/rustcrystal-client.exe`、`dist/server/rustcrystal-server.exe` 与 `dist/client/Mir2Config.ini`。
- 未覆盖/风险：原版登录器（`NMain`/`LauncherUi`）的账号保存/自动启动与 `KeyboardLayoutDialog`/`GraphicsDialog` 全量分页设置未移植；配置文件里的未接入键保持原样；精简版 `ObjectPlayerPacket` 仍无 `dead/hidden/name_colour`，玩家离开视野再进入时死亡状态不随包恢复；DiedTip 与复生确认共用同一模态框。

## 法师火墙/魔法盾与客户端施法落点（2026-12-27）
- `common/src/data.rs`：`MapInfoEntry` 新增 `FIREWALLLIMIT` 与 `FIREWALLCOUNT(n)` 解析（C# `MapInfoText.cs:380,417`）。
- `server/src/state.rs`：`Character.fire_wall_cast_seq`（C# `_fireWallCastSeq`）、`SpellObject.cast_instance_id`（C# `CastInstanceId`）；`CharacterDerived.damage_reduction_percent` 在 `derived_stats` 中累加 Buff 的 `Stat.DamageReductionPercent(124)`。
- `server/src/magic.rs`：
  - 火墙(39) 施法分支（`attempt_cast`）：先 `fire_wall_limit_abort`（`HumanObject.cs:4200-4259`：同图自己的活动火墙批次数，空集按 1 计，`>= FireWallCount` 时回收 `CastInstanceId` 最小的一批；无批可回收提示“无法回收现有火墙，请稍候。”并中止），通过后 `cast_damage_mc` 计算伤害、批次号 +1、压入 `PendingMagicKind::FireWall { x, y, damage, cast_id }`（+500ms）；`complete_wizard_magic` 按 `Map.cs:1167-1245` 在落点及上/右/下/左生成 5 格 `SpellObject`（`TickSpeed=2000`、`ExpireTime=now+(10+value/2)*1000`、同格已有火墙跳过、`LevelMagic` 在 `ValidPoint` 之前无条件执行）。
  - 魔法盾(43) 施法分支：`magic_power_with(info, level, GetAttackPower(MinMC, MaxMC)+15)` 作秒数、+500ms 入队 `PendingMagicKind::MagicShield { value }`；完成时已有 `MagicShield` Buff 直接返回（不训练/不重加），否则 `add_buff_player(... MAGIC_SHIELD, value*1000, [(DAMAGE_REDUCTION_PERCENT, (level+2)*10)])` 并 `LevelMagic`（`HumanObject.cs:3640,6252`）。
  - `decay_shield_on_hit`：玩家实际受击后对 `MagicShield`/`ElementalBarrier` 按 `剩余时长 - (damage-armour)*60ms` 重新 `AddBuff`（`HumanObject.cs:7257-7266,7449-7453`）；接入 `apply_magic_damage_player`、`world::player_attack`（玩家近战）与怪物普攻路径（`pk::player_melee_damage`、`world.rs` 怪物 AI 攻击）。
  - `apply_magic_damage_player`、`pk::player_melee_damage`、怪物普攻统一在护甲比较之前套用 `DamageReductionPercent`（`damage -= damage * dr / 100`，整数截断，同 C#）。
- `client/src/main.rs` / `ui.rs`：`magic_cast_target()` 按 C# `GameScene.UseSpell` 计算 `Location = 锁定目标当前格 或 鼠标所在格`（`screen_to_cell_pos`）、`Direction = 目标方向 或 鼠标方向`；`cast_slot`/`cast_bar_slot` 改发该 `x,y,direction`，修复火墙/爆裂火焰/冰咆哮等地面技能之前固定发送 `(0,0)` 落到地图左上角的问题。
- 测试：`magic_tests.rs` 新增 `firewall_cast_spawns_cross_cells_expires_and_skips_existing`、`firewall_limit_recycles_oldest_cast_and_aborts_when_nothing_to_replace`、`magic_shield_buff_reduces_damage_decays_on_hit_and_blocks_recast`；`net_tests.rs::special_effects_flow` 的魔法盾断言按 C# 真值更新（1 级 MC=0 → `GetPower(15)=8` 秒、`DamageReductionPercent=30`，到期时间随 AddBuff 值推进）；client 新增 `magic_cast_packet_uses_mouse_cell_and_locked_target_like_crystal`。全量 `cargo test --workspace -- --test-threads=1` **361** 项通过（client 101、common 55、server 137、tools 14、microgateway 30、guiedit 24）。
- 未覆盖/风险：元素屏障(131)/圣言术(44)/诱惑/瞬移/战士刺杀类及刺客/弓手技能仍走 `legacy_effect`；`ObjectProjectile` 未发射；`MagicShield` 重新 `AddBuff` 沿用 Rust `apply_buff_to_character` 的既有叠层路径；施法落点按 C# 不裁剪到技能射程内，鼠标超出 `Info.Range` 时服务端按原版逻辑静默拒绝。

## 天霜冰环(50)/流星打击(52) 与 ActiveBlizzard（2026-12-27）
- `server/src/state.rs`：`Character.active_blizzard`（C# `HumanObject.ActiveBlizzard`）；`PendingMagicKind::{Blizzard, MeteorStrike} { x, y, damage }`。8 个 `Character { ... }` 字面量补 `active_blizzard: false`。
- `server/src/magic.rs`：
  - `attempt_cast`：`spell::BLIZZARD | spell::METEOR_STRIKE` → `cast_damage_mc` + 落点 `locked_location`、施法者 `active_blizzard = true`、+500ms 入队。
  - `complete_wizard_magic`：按 `Map.cs:1696-1812` 以落点 5×5 逐格生成 SpellObject（`TickSpeed=440`、`ExpireTime=now+3000`、`CastLocation=落点`、`StartTime=now+800`、同格同类去重、首格 `show=true` 其余 `false`）；`grant_level_for_pending` 无条件训练。
  - `spawn_spell_object`：`BLIZZARD|METEOR_STRIKE` 的 `S.ObjectSpell` 坐标取 `CastLocation`，且仅 `show==true` 时广播（对应 `SpellObject.GetInfo` 的 `if (!Show) return null`）；PoisonCloud/HealingCircle 维持既有全量广播。
  - `spell_object_process`：两技能仅在施法者 `active_blizzard` 为真时结算；`BLIZZARD` 目标未死亡且 `next_int(8)==0` 时按其 `Freezing` 附 SLOW 毒（`Duration=5+Random.Next(Freezing)`、`TickSpeed=2000`、`value=0`）；`METEOR_STRIKE` 只造成伤害。
  - `process_spell_objects` 到期分支：两技能对象到期时把施法者 `active_blizzard` 置回 false（`SpellObject.cs:72-75`）；受击清 `active_blizzard` 接入 `apply_magic_damage_player`、`world::player_attack` 玩家近战与怪物普攻扣血路径；`net::teleport_player` 写入新地图处同步清除（`HumanObject.cs:7106`）。
- `server/src/net_tests.rs`：`npc_checkquest_uses_real_script_and_gm_setquest` 的 `@SETQUEST` 断言加异步轮询（Chat 命令由会话线程处理，原测试发送后立刻读状态存在偶发竞态）。
- 测试：`magic_tests.rs` 新增 `blizzard_and_meteor_strike_spawn_5x5_and_require_active_blizzard`（25 格、StartTime/ExpireTime/TickSpeed、单一 ObjectSpell、StartTime 前不结算、`active_blizzard=false` 不结算、到期移除并复位 ActiveBlizzard、流星打击 5×5 时序）。全量结果见 README 状态行。

## 魔力强化(51)/冰刺术(53) 与蓝耗惩罚属性（2026-12-27）
- `common/src/data.rs`：`stat` 新增 `MANA_PENALTY_PERCENT(127)`、`TELEPORT_MANA_PENALTY_PERCENT(128)`（C# `Shared/Data/Stat.cs:151-152`）。
- `server/src/state.rs`：`PendingMagicKind::{MagicBooster { bonus }, IceThrust { x, y, direction, near, far }}`；`derived_stats` 的 Buff 循环把这两个 stat 累加到 `CharacterDerived.mana_penalty_percent` / `teleport_mana_penalty_percent`（此前字段存在但从未从 Buff 赋值）。
- `server/src/magic.rs`：
  - `attempt_cast`：`MAGIC_BOOSTER(51)` → `bonus = 6 + Level*6`，+500ms 入队；`ICE_THRUST(53)` → 基础 `GetAttackPower(MinMC,MaxMC)`，`Random.Next(100) < 1+Luck` 时翻倍，再 `magic_damage`，+1500ms 入队（远排 `(int)(damage*0.6)`）。
  - `complete_wizard_magic`：
    - `MagicBooster`：`LevelMagic`（无条件）并加 60 秒 Buff；stats `MinMC/MaxMC = bonus`、`ManaPenaltyPercent = 6+Level`；`MagicBooster` 的 BuffInfo 为 `ResetDuration + Visible`，重施只刷新时长、不替换首次 stats（与 C# `MapObject.AddBuff` 一致）。
    - `IceThrust`：按 `Map.cs:1561-1636` 从 `location`（施法前一格）取 `PreviousDir/Dir/NextDir` 三列，每列沿 Dir 推 3 格；第 1/2 排近伤害、第 3 排远伤害；命中且 `Level + (玩家2/怪物10) >= target.Level` 时按 `Random.Next(玩家100/怪物20) <= Level` 附 SLOW、按 `Random.Next(玩家100/怪物40) <= Level` 附 FROZEN（玩家 4/2，怪物 `5+Random.Next(5)` / `5+Random.Next(Freezing)`，`TickSpeed=1000`），并 `reset_operate_time`；至少命中一个目标才 `LevelMagic`。
- `server/src/magic_tests.rs`：新增 `magic_booster_adds_visible_mc_buff_and_mana_penalty_and_resets_duration`（+500ms、S.AddBuff 本人与广播、60 秒、Min/MaxMC +18、8% 蓝耗对火球生效、3 级重施仅刷新时长保留原 stats）；`ice_thrust_hits_front_3x3_near_far_and_applies_slow_or_frozen`（3×3 形状、近/远伤害、范围外不命中、多次施放最终出现 SLOW 与 FROZEN）。全量 `cargo test --workspace -- --test-threads=1` 364 项通过（client 101、common 55、server 140、tools 14、microgateway 30、guiedit 24）。
- 未覆盖/风险：其余 `TeleportManaPenaltyPercent` 生产者（如 `Blink`/`StormEscape` 的 TemporalFlux 路径）尚未统一接入；冰刺术玩家目标只验证毒状态，未单独测试玩家眩晕后操作锁；`MagicBooster` 重施按原版 `ResetDuration` 保留首次属性（不是 Bug）。

## 瞬息移动(37) 与延后换图队列（2026-12-27）
- `common/src/data.rs`：`MapInfoEntry.no_teleport` 解析 `NOTELEPORT`（C# `MapInfoText.cs:390`）；真实 MapInfo 解析测试断言 `0137 竞技之地` 带该标记。
- `server/src/state.rs`：`PendingMagicKind::Teleport`；`PendingTeleport` 结构（会话/账号/角色/对象/技能/目标地图/坐标）与 `RuntimeState.pending_teleports`。
- `server/src/magic.rs`：
  - `attempt_cast`：`TELEPORT(37)` +200ms 入队（C# `HumanObject.cs:3587-3590`）。
  - `complete_wizard_magic`：当前地图 `NoTeleport` → `S.Chat` 本地化 `YouCannotTeleportOnMap` 后 return；否则按 `BindMap` 的 `Width/(Level+1)`、`Height/(Level+1)` 在绑定坐标周围随机 200 次，首个可走格写入 `pending_teleports`；不立即切图/加 Buff/训练。
- `server/src/world.rs`：`tick()` 在所有活动地图 `tick_active` 完成后调用 `process_pending_teleports`；对每项调用既有 `net::teleport_player` 完成 `MapChanged`、新图视野同步与 `ActiveBlizzard` 清理，成功后 `add_buff_player(TemporalFlux, 30s, TeleportManaPenaltyPercent=30)` 并 `grant_level`（C# `HumanObject.cs:6160-6161`）。
- `server/src/magic_tests.rs`：新增 `teleport_uses_bind_map_queues_map_switch_adds_temporal_flux_and_respects_no_teleport`（+200ms、队列延迟、绑定范围与可走落点、成功换图/30 秒 Buff/派生蓝耗、`NOTELEPORT` 提示且不移动不加 Buff）。全量 `cargo test --workspace -- --test-threads=1` 365 项通过（client 101、common 55、server 141、tools 14、microgateway 30、guiedit 24）。
- 未覆盖/风险：`Blink(151)`/`StormEscape(55)` 未接入同一队列；`Teleport` 的 `NoTeleport` 判定使用施法地图 `pending.map`（若 200ms 内被其他效果换图，C# 使用 `CurrentMap`，存在极窄边界差异）；`teleport_player` 的 `RequiredGroup` 等地图准入规则仍未实现。

## 寒冰掌(41) 与共享冰冻控制（2026-12-27）
- `server/src/magic.rs`：
  - `spell::FROST_CRUNCH=41`；`DamageKind::FrostCrunch`；`attempt_cast` 把 `FrostCrunch` 与 `Fireball/GreatFireBall` 同组（C# `HumanObject.cs:3553-3554`），`build_single_damage` 中同样执行 `CanFly`、`MaxDistance*50+500ms` 延迟与 MC 伤害，非法目标仍把 `targetID` 置 0。
  - `PendingMagicKind::SingleDamage` 结算：`applied > 0` 且 `pending.spell == FROST_CRUNCH` 时调用 `apply_frost_control`，随后 `LevelMagic`（C# `HumanObject.cs:6022-6048` 先判定毒再训练）；未造成伤害时不加控制也不训练。
  - 新增 `apply_frost_control` 抽出冰刺术/寒冰掌共用的命中后控制：等级门槛 `Level + (玩家2/怪物10) >= target.Level`；SLOW 概率 `Random.Next(玩家100/怪物20) <= magic.Level`（玩家 4 回合、怪物 `5+Next(5)`），FROZEN 概率 `Random.Next(玩家100/怪物40) <= magic.Level`（玩家 2 回合、怪物 `5+Next(Freezing)`），`TickSpeed=1000`、`OperateTime=0`；冰刺术原有重复逻辑改为复用该函数。
- `server/src/magic_tests.rs`：新增 `frost_crunch_uses_fireball_delay_and_applies_slow_or_frozen_only_on_damage`（火球飞行延迟 700ms、单体伤害、高 MAC 未破防不附毒、多次施放最终出现 SLOW/FROZEN）。全量 `cargo test --workspace -- --test-threads=1` 366 项通过（client 101、common 55、server 142、tools 14、microgateway 30、guiedit 24）。
- 未覆盖/风险：寒冰掌对玩家目标的控制只复用同一 helper，测试仍以怪物目标为主；`apply_frost_control` 的毒抗/替换逻辑沿用既有 `apply_poison_*`，未单独逐字段验证。

## 风暴逃脱(55)（2026-12-27）
- `server/src/magic.rs`：`spell::STORM_ESCAPE=55`、`PendingMagicKind::StormEscape { x, y }`；`attempt_cast` 把 StormEscape 与 ThunderStorm/FlameField 同组：+500ms `AreaDamage`（中心施法位置、radius=2、`thunder_storm=false` 全额伤害），另 +750ms `StormEscape{x: req.x, y: req.y}`。
- `AreaDamage` 训练条件按 C# `Map.cs:1365-1407` 修正为 `ThunderStorm/FlameField/StormEscape` 命中任意可攻击目标即 `train=true`（FireBang/IceStorm 仍仅 `Attacked>0` 才训练）；`StormEscape` 伤害不 `/10`，但命中目标训练一次，+750ms 传送成功后再训练一次。
- `complete_wizard_magic::StormEscape`：当前地图 `NoTeleport` → 本地化提示并 return；`!cell_valid(x,y)` 或 `Random.Next(4) >= Level+1` → 静默返回；通过后写入 `pending_teleports`，保持与 Teleport 相同的“世界 tick 结束后换图”队列语义。
- `server/src/world.rs`：`process_pending_teleports` 在 `spell == STORM_ESCAPE` 时，换图成功后先广播 `ServerMessage::ObjectEffect { ObjectID, Effect = SpellEffect::StormEscape(23) }`，再加 `TemporalFlux`（30 秒、`TeleportManaPenaltyPercent=30`）并 `grant_level`（C# `HumanObject.cs:6142-6145`）。
- `server/src/magic_tests.rs`：新增 `storm_escape_deals_full_5x5_then_escapes_with_effect_and_temporal_flux`（+500/+750 两个动作、全额/非 /10、目标训练、延迟换点、3 级必过概率、`ObjectEffect(23)`、30 秒 Buff/派生蓝耗、`NoTeleport` 提示且不移动不加 Buff）。全量 `cargo test --workspace -- --test-threads=1` 367 项通过（client 101、common 55、server 143、tools 14、microgateway 30、guiedit 24）。
- 未覆盖/风险：`Blink(151)` 仍未接入同一队列；`StormEscape` 失败随机分支未用固定 RNG 断言；`NoTeleport` 判定与 Teleport 一样使用 `pending.map`（200ms/750ms 内被其他效果换图的极窄差异）。

## 客户端未消费消息补齐与法师圣言术(44)/吸血术(45)（2027-01-01）
- `client/src/main.rs`/`ui.rs`：补齐审计中最后 6 个未消费的 `ServerMessage`，并删除匹配兜底 `_` 分支（全部 123 个变体现在必须显式处理）：
  - `S.LevelChanged`：写入 `level`/`exp`/`max_experience`，播放 `Magic2/1200`（20 帧 2000ms）升级光效与 `SoundList.LevelUp(10156)`，聊天栏输出 LevelUp 类型提示。
  - `S.ObjectLeveled`：仅对其他对象（其他玩家/怪物）播放 `Magic2/1180`（16 帧 2500ms）与升级音效；自己由 `LevelChanged` 处理。
  - `S.GainedGold`：0 忽略，否则累加金币、播放 Gold 音效并输出提示。
  - `S.MagicLeveled`：更新对应技能 `level`/`experience`。
  - `S.MagicDelay`：记录各技能冷却时长；`cast_slot`/`cast_bar_slot` 按 C# `GameScene.UseMagic`/`UseSpell` 的 `CastTime + Delay` 做本地冷却拦截并提示「您在 N 秒内无法施放 X。」（1 秒节流），`S.Magic{Cast=true}`/`S.MagicCast` 记录 `CastTime`。
  - `S.RemoveMagic`：按 `PlaceId` 下标删除技能并清理本地冷却记录；越界忽略。
  - `GameState` 新增 `max_experience`（`ui.rs` 经验条兜底）以及 `magic_delay_ms`/`magic_cast_at`。
  - 测试：`client_consumes_level_gold_magic_and_remove_messages`（客户端 101→102）。
- `server/src/state.rs`：`Character` 新增 `vamp_amount`/`vamp_time_ms`（C# `MapObject.VampAmount` / `HumanObject.VampTime`）；`PendingMagicKind::TurnUndead { target }`。
- `server/src/magic.rs`：
  - 圣言术(44)：`attempt_cast` 仅接受存活、不死系、`is_attack_target` 的怪物；宠物主人按 `PKPoints < 200 && now >= BrownTime` 给施法者染棕 1 分钟；`next_int(2) + Level - 1 <= target.Level` 失败返回；`dif = Level - target.Level + 15`，`next_int(100) < (magic.Level + 1 << 3) + dif` 才排入 +500ms `TurnUndead`。`complete_wizard_magic` 校验同图/存活/可攻击后移除怪物、广播 `ObjectDied`/`ObjectRemove`，普通怪 `roll_drops` 并 `grant_exp` 给施法者经验（宠物无掉落/经验），最后 `grant_level`（C# `HumanObject.cs:4267-4292,6265-6276`）。
  - 吸血术(45)：`attempt_cast` 走 `DamageKind::Vampirism` 的 +500ms 单体 MAC 伤害（不检查 `CanFly`，非法目标不清 `targetID`）；`SingleDamage` 命中值 >0 时 `apply_vampirism`：首次累加把 `VampTime = now + 1000`，`VampAmount += (value * (Level+1) * 0.25F) as u16`，随后 `grant_level`（C# `HumanObject.cs:4183-4191,6056-6067`）。
  - `process_heal_regen` 按 C# `HumanObject.Process` 接入 `VampTime`/`VampDelay=500ms`：每次结算最多 10 点转为生命回复（其余保持），随 `HealthChanged` 下发。
  - 测试：`turn_undead_checks_undead_probability_then_kills_undead_monster_with_exp`、`vampirism_pools_heal_from_mac_damage_and_drains_over_time`（server 143→145）。
- 验证：`cargo check -p rustcrystal-client --tests` 无警告通过；`cargo test --workspace -- --test-threads=1` 全绿 **370** 项（client 102、common 55、server 145、tools 14、microgateway 30、guiedit 24）。
- 边界：圣言术未对玩家目标/英雄做特殊处理（原版也没有玩家目标分支）；宠物被圣言术击杀时未走主人宠物列表对话/经验（宠物本身无经验掉落），仅移除并广播；`AtWar` 行会战未建模按 false 处理。吸血术未覆盖弓箭手吸血箭（`VampireShot`，尚未实现）；`VampAmount` 未入存档（运行时字段，与原版一致）。

## 法师抗拒火环(32)/诱惑之光(33)/分身术(48)（2027-01-01）
- `common/src/data.rs`：`MonsterInfo` 新增 `can_push` / `can_tame` / `is_boss`，从 `Monsters` 表 `可推动` / `可驯服` / `是Boss` 三列读取（`db_bool_or` 兼容 0/1 与 true/false，列缺失时按 C# 默认 `CanPush=true, CanTame=true, IsBoss=false` 回退）；`server/src/rarity.rs` 测试字面量同步补齐。
- `server/src/magic.rs`：
  - 抗拒火环(32)：`spell::REPULSION=32` 与道士能量抗拒(72)共用 C# `HumanObject.Repulsion`（`HumanObject.cs:4041-4099`）的即时结算分支（3×3 扫描、等级低于施法者才生效、`next_int(20)` 概率、`1 + max(0, Level-1) + next_int(2)` 距离、被推玩家安全区回绑 + `GetDamage(0)` 无防御攻击、至少推动一个目标才训练）；`push_target` 的怪物分支新增 C# `MonsterObject.Pushed`（`MonsterObject.cs:1036-1038`）的 `if (!Info.CanPush) return 0;` 拦截。
  - 诱惑之光(33)：`spell::ELECTRIC_SHOCK=33`；`attempt_cast` 仅在目标是怪物时排入 +500ms `PendingMagicKind::ElectricShock { target }`（C# `target as MonsterObject` 为空时不排）；`complete_wizard_magic` 先校验同图存活与 `is_attack_target`，再由 `complete_electric_shock` 逐条对齐 `HumanObject.ElectricShock`（`HumanObject.cs:4060-4154`）：`NoPets` 提示「无法在此地图召唤宠物。」→ `next_int(4 - Level) == 0` 门槛（失败时 `next_int(2) == 0` 仍训练）→ 通过即训练 → 自己宠物或 `next_int(2) > 0` 只设 `ShockTime = now + (Level*5+10)*1000` → `target.Level <= 施法者等级 + 2` 且 `Info.CanTame` → `IsBoss` 时受 `Settings.MaxBossTames(1)` 限制 → `next_int(施法者等级 + 20 + Level*5) > target.Level + 10`（失败分支仍按原顺序消耗 `next_int(5)`）→ 宠物数上限 `Level + (Globals.MaxPets(5) - 3)` → `rate = max(2, max_hp/100)（大于 2 再 ×2）` 后 `next_int(rate) == 0` 才成功；成功时旧主人宠物 `hp = max(1, max_hp/10)`，野生怪 `spawn_slot` 解除并扣减刷怪点 `alive`，目标转为 `is_pet/owner_session`、`pet_level=0`、`max_pet_level=1+Level*2`，清 `shock/operate` 并广播 `ObjectHealth`。
  - 分身术(48)：`spell::MIRRORING=48`；`attempt_cast` 按 `HumanObject.Mirroring`（`HumanObject.cs:4322-4355`）与 `Map.CompleteMagic` Mirroring（`Map.cs:1675-1687`）：`NoPets` 只提示（C# `cast` 仍为 true）→ 自己名下已有存活 `分身` 宠物则 +500ms `MirroringKill { pet_id }`（移除并广播 `ObjectDied`/`ObjectRemove`，不训练）→ 否则 `grant_level` 后按真实怪物表 `分身`（怪物 13）`build_pet(level=0)` 建 0 级分身，+500ms `MirroringSpawn { pet, front_x, front_y }` 生成在朝向前一格，格不可走时落回施法者当前坐标，满血并广播 `ObjectMonster`。
- `server/src/state.rs`：`PendingMagicKind` 新增 `ElectricShock { target }` / `MirroringKill { pet_id }` / `MirroringSpawn { pet, front_x, front_y }`。
- `server/src/magic_tests.rs`：新增 `repulsion_pushes_lower_level_monster_and_skips_equal_level_targets`、`electric_shock_tames_monster_and_gates_on_level_and_can_tame`、`mirroring_spawns_clone_kills_existing_and_respects_no_pets`（server 145→148）。
- 验证：`cargo test --workspace -- --test-threads=1` 全绿 **373** 项（client 102、common 55、server 148、tools 14、microgateway 30、guiedit 24）。
- 边界：`RageTime`（诱惑之光失败分支的狂暴）与 `TameTime`（非持久化宠物一小时后消失）未建模——Rust 怪物 AI 无跨 tick 目标/狂暴状态、宠物无过期计时；`S.ObjectName`（宠物名带主人后缀）协议未实现，驯服后仅广播血量；`Mirroring` 生成的分身 `wake_at = Instant::now()+1000ms`（原版为施法时 `ActionTime = now+1000`，相差约 500ms）；未做 `刺客分身` 与英雄分身。

## 战士/刺客/弓手技能对齐与武器技能普攻接入（2027-01-01）

- 范围：把 `server/src/magic.rs` 中战士(1-17)、刺客(91-107)、弓手(121-141) 全部技能从 `legacy_effect` 通用回退替换为按 C# 真值源（`HumanObject.Magic`、`HumanObject.CompleteMagic`、`Map.CompleteMagic`、`SpellObject`）逐条对齐的显式分支。
- `server/src/magic.rs`：
  - 施法分支（`attempt_cast`，约 30 个新分支）：护体神盾(12)/狂暴(13)（即时 Buff + `OperateTime=0`）；怒火(16)/金刚不坏(17)（`WarriorBuff` 延时）；困魔咒(7)（`Entrapment` 仅怪物目标）；狮吼功(9)（`LionRoar`）；逐日剑法(15)（`SlashingBurst` + 2 格瞬移）；野蛮冲撞(5)（`ShoulderDash` 逐格冲刺、`UserDash/ObjectDash`、失败提示）；狂风斩(11)（同步 3 列×3 行 `DefenceKind::Mac`）；刺客 急速(93)/轻身(95)（`Haste`）；天霜剑(96)（`HeavenlySword` 3 格 MAC）；迅捷(102)/月光(100)/暗影(103)（Buff + 分身生成/击杀）；陷阱(98)；施毒剑(99)（`GetPoison(1)` 5 格扇形绿毒 + `ConsumeItem`）；新月斩(105)；血凤击(104)；猫舌(107)；瞬步(94)（`FlashDash` + 眩晕）；弓手 直刺(122)/双重(123)/吸血(133)/施毒(135)/致残(136)（`ArrowShot` 距离衰减 + `ApplyArcherState`）；喷火(138)；爆炸陷阱(124)；延时爆炸(125)；集中(129)；元素箭(128)；元素屏障(131)；束缚箭(140)；召唤 吸血蜘蛛(132)/蟾蜍(134)/蛇图腾(137) 与石陷阱(130)；万兽朝宗(139)；后撤(127)（`BackStep`）。
  - `complete_warrior_magic`：18 个新 `PendingMagicKind` 变体（`WarriorBuff/Haste/Entrapment/LionRoar/SlashingBurst/HeavenlySword/MoonMist/Trap/CatTongue/CrescentSlash/ArrowShot/ElementalShot/DelayedExplosion/ElementalBarrier/BindingShot/OneWithNature/ArcherSummon/ExplosiveTrap`）的延时结算；`process_spell_objects` 补 `Trap` 存在判定与 `ExplosiveTrap` 触发爆炸（`DetonatedTrap` 语义）；新增 `WeaponFinalHit` 二段伤害（DoubleSlash/TwinDrakeBlade +400ms，`TwinDrakeBlade` 命中后麻痹终判）。
  - 武器技能与被动：新增 `resolve_weapon_attack`（`Attack.spell` 的开关/蓝量/攻杀自动开启/隐身月光·暗影加成）、`apply_weapon_attack_passives`（不死系圣属性、`FatalSword`/`MPEater`/`Hemorrhage`、技能 `GetDamage`）、`confirm_weapon_hit`（命中特效与 `Fencing/SpiritSword` 训练）、`weapon_attack_sweep`（Thrusting/HalfMoon/CrossHalfMoon 范围清扫）、`spell_toggle`（`C.SpellToggle`）。
- `server/src/world.rs`：`player_attack` 接收真实 `spell` 参数并接入上述 `HumanObject.Attack` 解析与被动/技能修正，广播 `ObjectAttack` 使用实际 `spell/level`，前方格无目标时走剑术范围清扫。
- `server/src/state.rs`：`PlayerSkillState` 新增武器技能标记/元素球/战斗模式字段；`PendingMagicKind` 新增 19 个变体；`derived_stats` 补 `RefreshSkills`（剑术命中 +3/级、攻杀命中 +级与 MaxDC `{5,6,7,8}`、精神力战法命中 `{0,3,5,8}`）。
- `common/src/protocol.rs`：新增 `C.SpellToggle(69)` 与 11 个服务端包（`S.SpellToggle` 138、`UserDash/ObjectDash/UserDashFail/ObjectDashFail` 150-153、`UserBackStep/ObjectBackStep/UserDashAttack/ObjectDashAttack` 209-212、`RemoveDelayedExplosion` 218、`SetBindingShot` 222）编解码与往返测试。
- `client/src/main.rs`：消费 `S.SpellToggle` 维护 `weapon_spells`，`take_attack_spell` 按原版优先级填 `C.Attack.Spell` 并清除一次性标记。
- 测试：`common` 新增 `weapon_skill_packets_roundtrip`；`server` 新增 `weapon_attack_resolution_matches_csharp_switch`、`weapon_attack_passives_apply_fatal_sword_and_hemorrhage`、`weapon_attack_sweeps_hit_expected_tiles`。验证：`cargo test --workspace -- --test-threads=1` 全绿 **377** 项（client 102、common 56、server 151、tools 14、microgateway 30、guiedit 24）；`cargo check --workspace --tests` 仅剩既有 `Session.ip` 未读警告。
- 边界：普攻本体仍是旧纵切伤害公式（未改 C# 300ms `DelayedType.Damage` 与 `CompleteAttack` 两段式）；`CounterAttack` 被击反击、弓手箭矢 Buff 接入远程普攻、召唤兽 `AliveTime`/同名 `Recall`、客户端武器技能开关 UI 未实现；`FastMove(54)/Focus(121)/Meditation(126)/Portal(152)/BattleCry(153)` 仍走 `legacy_effect` 或未处理。

## 剩余 5 项技能与反被击（2027-01-01 续）

- `server/src/magic.rs`：
  - `spell::FAST_MOVE`：按 C# `HumanObject.Magic` 无分支的 `default: cast = false` 显式空处理（不再落入 `legacy_effect`）。
  - `spell::BATTLE_CRY`：`PendingMagicKind::LionRoar { x, y, battle_cry }` 扩参；`complete_warrior_magic` 实现 C# `Map.cs:2313-2352`——单次 `Next(100)` 对照技能等级阈值（0:90/1:70/2:50/3:30），`MonsterInfo.CoolEye == 100` 免疫，命中怪物 `reset_operate_time` 并 `grant_level`。
  - `spell::PORTAL`：`attempt_cast` 校验 `ValidPoint`、同施法者传送门 `< 2`、`CanFly` 后 +500ms 生成 `PendingMagicKind::Portal`；`complete_warrior_magic` 生成 `SpellObject{Spell=Portal, Value=Level*2-1, TickSpeed=2000, ExpireTime=now+(30+Level*30)s}`；`spell_object_process` 新增 `Spell.Portal` 分支（玩家+施法者/同队、配对同施法者另一座门、`PointMove(门, 玩家朝向, 1)` 合法则排 `PendingTeleport`、`Value -= 1`、`<1` 到期）；`process_spell_objects` 在 Portal 到期时联动作废旧配对（C# `SpellObject.Despawn:599-609`），并以传送门快照解决 `mem::take` 后无法互查的问题。
  - `CounterAttack` 被击反击：新增 `counter_attack_cast`（C# `HumanObject.cs:5266-5291`）——`CounterAttack` 开启且在有效期内、`GetAttackPower`（`Next(0,100) <= Accuracy` 翻倍）、`GetDamage`、倒转朝向、`InRange(1)` 与 `Next(10) <= Level+6` 判定、广播 `ObjectMagic(Spell=CounterAttack, SelfBroadcast)`、按 `AttackTime` 排 `PendingMagicKind::CounterAttack`（AC 伤害，`hit_target` 结算）、`LevelMagic` 并清除标记。
  - `Focus(121)` / `Meditation(126)`：新增 `range_focus_roll`（`Next(5) <= Level` → `LevelMagic`，本击命中率 ×2 并广播 `Spell=Focus`）、`ranged_target_reachable`（`MentalState != 1` 时要求 `CanFly`）、`gather_element`（命中后按 `Next(10) >= 8 - 冥想等级 - 集中加持 + 1` 调 `obtain_element(false)` 并 `LevelMagic(Meditation)`）；`obtain_element` 修正为 `player_skills.entry(..).or_default()`，首次收集会创建技能状态（原先 `get_mut` 为 None 导致丢失）。
- `server/src/world.rs`：
  - `player_range_attack`：接入 `range_focus_roll`、`apply_archer_state`（战斗模式伤害系数与 `LevelMagic(MentalState)`）、`CanFly` 目标校验、`chanceToHit = (100 - (100/9)*distance) * (focus?2:1)` 命中掷骰（未命中只广播 `DamageIndicator{kind:1}` 与提示），`ObjectRangeAttack` 携带 `spell=Focus`。
  - 近战命中（怪物/玩家）与玩家受击（怪物 AI）处调用 `gather_element` / `counter_attack_cast`。
- `server/src/magic.rs` 伤害结算：`apply_magic_damage_monster_with` 与 `apply_magic_damage_player_with` 命中后调用 `gather_element`（C# `HumanObject.Attacked` / `MonsterObject.Attacked`），玩家受击且未死亡时尝试 `counter_attack_cast`。
- `common/src/data.rs`：`MonsterInfo` 新增 `cool_eye: u8` 并读取 `Monsters."反隐"` 列（C# `GameDataSqliteStore` 的 `MonsterCoolEye = "反隐"`）。
- 测试：`magic_tests.rs` 新增 5 项（`battle_cry_uses_level_threshold_and_skips_cool_eye_monsters`、`portal_creates_spell_objects_and_pairs_teleport`、`counter_attack_strikes_back_when_player_is_hit`、`focus_and_meditation_roll_from_real_skills`、`fast_move_is_a_no_op_cast`）。验证：`cargo test --workspace -- --test-threads=1` 全绿 **382** 项（client 102、common 56、guiedit 24、microgateway 30、server 156、tools 14）；`cargo check --workspace --tests` 无新增警告（仅既有 `Session.ip` 未读）。
- 边界：`BattleCry` 的 `target.Target = player` 未建模；`player_range_attack` 仍为旧纵切伤害公式（未改 300ms 延时弹道）；召唤兽 `AliveTime`/同名 `Recall` 未落地；弓手箭矢 Buff（`VampireShot`/`PoisonShot`/`CrippleShot`）未接入远程普攻；客户端无武器技能开关 UI。

## 远程普攻延时弹道与箭矢 Buff 核对（2027-01-01 续二）

- `server/src/state.rs`：`PendingMagicKind` 新增 `RangedDamage { target, x, y, damage }`（C# `RangeAttack:2880-2882` 的 `DelayedType.Damage`，`DefenceType.ACAgility` + damageWeapon=true）与 `RangedMiss { target, x, y }`（`DelayedType.DamageIndicator` → `CompleteDamageIndicator:6915-6922`）。
- `server/src/world.rs` `player_range_attack` 重写为 C# 延时弹道两段式：
  - 伤害改用 `magic::range_attack_power`（即 C# `GetRangeAttackPower`：`min -= floor(min/9*(9-distance))` 后 `GetAttackPower` 幸运掷骰）→ `apply_archer_state`（战斗模式伤害系数，内部 `LevelMagic(MentalState)`）；
  - 命中率掷骰不变（`(100 - (100/9)*distance) * (focus?2:1)`，Focus 由 `range_focus_roll` 判定）；
  - 命中排 `due_ms = time + distance*50 + 550` 的 `RangedDamage`，未命中排同延时的 `RangedMiss`；不再即时扣血/掉落/给经验，死亡掉落与经验改由延时结算的 `apply_magic_damage_monster_with` 完成；
  - 武器持久从"每次攻击立即扣"改为 `CompleteAttack` 命中（dealt > 0）后按 `damage_weapon` 1/7 概率扣（对齐 C# `damageWeapon=true`）。
- `server/src/magic.rs`：
  - `range_attack_power` 改为 `pub(crate)` 供 world 复用；
  - `complete_warrior_magic` 新增 `RangedDamage` 分支（`CompleteAttack` 对齐：目标有效校验、`FatalSword` 激活时 `DefenceKind::Agility` 否则 `AcAgility`、`confirm_weapon_hit` 处理 FatalSword 特效/清标记与 `Fencing/SpiritSword` 训练、命中后扣武器持久）与 `RangedMiss` 分支（目标有效才广播 `DamageIndicator{0, kind:1}`）。
- 箭矢 Buff 链路核对：阶段 40 已实现的 `VampireShot(133)`/`PoisonShot(135)`（命中后 `Next(20)>=8` 即 40% 上 `VampireShot/PoisonShot` Buff，时长 `5+5*Level` 秒）、`CrippleShot(136)`（3×3 消耗 Buff：吸血 Buff 追加 MAC 伤害 + `VampAmount` 回复、绿毒 Buff 对 3×3 施加 `Duration=(value*2)+(Level+1)*7` 绿毒）、`OneWithNature(139)`（5×5 消耗 Buff 后 1 秒过期）均与 C# `HumanObject.CompleteMagic:6605-6712` / `Map.cs:2162-2240` 一致，无代码改动；C# 远程普攻本体不消费箭矢 Buff（仅上述技能消费），故 `player_range_attack` 无需接入。
- 测试：`magic_tests.rs` 新增 3 项——`ranged_attack_queues_two_stage_delayed_damage`（真实弓装备，排 `distance*50+550` 延时、命中前无 `ObjectStruck`）、`ranged_delayed_damage_resolves_with_ac_agility`（pump 后扣血 + `ObjectStruck`/`DamageIndicator`）、`ranged_miss_resolves_as_delayed_indicator`（Miss 飘字且不扣血）。验证：`cargo test --workspace -- --test-threads=1` 全绿 **385** 项（client 102、common 56、guiedit 24、microgateway 30、server 159、tools 14）。
- 边界：近战普攻本体仍为旧纵切伤害公式（未改 300ms `DelayedType.Damage` 两段式）；延时分辨率受世界 tick 250ms 粒度限制；`RangedDamage` 的 `damageWeapon` 扣持久沿用 `damage_weapon` 的 1/7 随机（与近战共用）。

## 近战普攻两段式延时结算（2027-01-01 续三）

- `server/src/state.rs`：`PendingMagicKind::RangedDamage` 更名为 `WeaponDamage`（近战 `Attack:3246-3253` +300ms 与远程 `RangeAttack` +`distance*50+550ms` 共用；注释同步）。
- `server/src/world.rs` `player_attack` 重写为两段式：
  - **攻击时即时生效**（与 C# 一致）：武器技能解析 `resolve_weapon_attack`（开关/蓝量/攻杀自动开启/隐身月光·暗影加成）、`ObjectAttack` 广播、冷却、被动 `apply_weapon_attack_passives`（不死系圣属性、`FatalSword` 掷骰与 `GetDamage`、`MPEater` 累计/触发吸蓝、`Hemorrhage` 累计/触发流血毒）、DoubleSlash/TwinDrakeBlade 的 +400ms `WeaponFinalHit` 二段排队；
  - **延时结算**：命中目标（怪物或玩家）即排 `due_ms = time + 300` 的 `WeaponDamage`（新辅助 `queue_weapon_damage`），不再即时扣血/广播 `ObjectStruck`/`DamageIndicator`/`ObjectHealth`、不再即时处理死亡掉落/经验/吸血/PK；
  - 删除旧纵切伤害公式（`+2+level*2+rand(0,3)`、防御直接相减、暴击倍率）——伤害数值 = 被动修正后的 `weapon_hit.power`，护甲/闪避/暴击/毒速率全部由延时结算的 `apply_magic_damage_*_with`（即 C# `Attacked`）处理；
  - PvP 分支删除 `pk::player_melee_damage` 即时命中路径（该函数一并删除），闪避/护甲/PK 染名/死亡掉落/受击缩短护盾/`CounterAttack` 全部由延时 `apply_magic_damage_player_with` 完成；
  - 剑术范围清扫（Thrusting/HalfMoon/CrossHalfMoon 无正面目标）按 C# `Attack:3256-3341` 保持即时结算；
  - 攻击函数尾部的立即扣武器持久调用移除（改由 `WeaponDamage` 结算命中后扣）。
- `server/src/magic.rs`：`WeaponDamage` 分支（原 `RangedDamage`）新增装备吸血（`hp_steal`，Rust 扩展）——按实际结算伤害比例回复并发 `HealthChanged`；`pk.rs` 删除仅剩单一调用者的 `player_melee_damage`。
- 测试：`magic_tests.rs` 新增 `melee_attack_queues_delayed_two_stage_damage`（`player_attack` 后 `pending_magic` 恰 1 条 `due_ms = time+300`、结算前不扣血且无 `ObjectStruck`、pump 后扣血并广播 `ObjectStruck`/`DamageIndicator`）。验证：`cargo test --workspace -- --test-threads=1` 全绿 **386** 项（client 102、common 56、guiedit 24、microgateway 30、server 160、tools 14）。
- `net_tests.rs` `login_select_enter_game_flow`：攻击断言前推进两个世界 tick（延时结算需要）；选怪/落点避开安全区与守卫——两段式结算走 `IsAttackTarget`（`monster_is_attack_target` 的安全区互不可攻规则），这是相对旧即时路径的**行为修正**（旧路径绕过了安全区判定）；测试选到安全区内的怪会静默不结算，属正确行为。
- 行为影响：近战/远程普攻伤害现在尊重 `IsAttackTarget`（安全区、怪物出生保护等在结算时判定），与 C# `CompleteAttack` 一致；伤害数值从旧纵切公式改为"攻击力掷骰 + 被动修正"后由 `Attacked` 结算护甲/闪避/暴击，同级怪的实结伤害与原版更接近。
- 边界：延时分辨率受世界 tick 250ms 粒度限制；`Attack` 的挖矿（Mining）分支仍未实现；装备吸血现为近战/远程命中结算通用（原先仅近战）。

## 挖矿（Mining）分支两段式实现（2027-01-01 续四）

- `common/src/data.rs`：
  - `ItemInfo` 新增 `can_mine: bool`（数据库 `Items."可挖矿"` 列，C# `ItemInfo.CanMine`；鹤嘴锄 836/837 为真）；
  - `MapInfoEntry` 新增 `mine_index: u8`（`MINE(矿区编号)`）与 `mine_zones: Vec<MineZone>`（`MINEZONE(X,Y,范围,编号)`，`parse_map_info` 解析）；`MineZone` 按半开区间 `X-Size <= x < X+Size` 覆盖/清空（编号 0 = 清除，C# `Map.CreateMine:656-688`）；
  - 新增 `MineSet`/`MineDrop`（C# `Server/MirDatabase/MineInfo.cs`）与 `default_mine_sets()`（C# `Settings.LoadMines` 无 Mines.ini 时的两套默认：黑铁矿区 slot 上限 120、宝石矿区 100；中文数据集矿石名"金矿/银矿/铜矿/黑铁矿石/铂金矿/红宝石矿/软玉矿石/紫水晶矿石"对应 C# 英文源名，结算时经 `item_by_name` 解析）。
- `common/src/protocol.rs`：新增 `S.MapEffect`（包号 141，C# `ServerPacketIds.MapEffect`）——`X/Y(i32) + SpellEffect(u8) + Value(u8)`，含编解码。
- `server/src/state.rs`：`PendingMagicKind::Mine { x, y }`（碎屑位置）；`RuntimeState` 新增 `mine_sets`（构造时 `default_mine_sets()`）与 `mine_spots: HashMap<(地图,x,y), MineSpot>`（惰性创建）。
- `server/src/magic.rs`：`spell::RUBBLE = 201`；新增 `spawn_rubble`（脚下找 Rubble 刷新 5 分钟过期，无则 `spawn_spell_object` 生成）；`complete_warrior_magic` 新增 `Mine` 分支（C# `CompleteMine:6819-6826`：广播 `MapEffect{Mine=12, 碎屑位置, 玩家当前方向}`、碎屑 `direction<6` 时 +1 并广播 `ObjectSpell`）。
- `server/src/world.rs`：`player_attack` 在"怪物/玩家均无目标"后新增挖矿分支——`spell == 0` 且目标格 `!is_walkable`（矿墙，对应 C# `!ValidPoint` + `Spell.None` → `Mined=true; goto Mining;`）→ `mining_attempt`：
  - 前置：武器装备且 `can_mine`、`current_dura > 0`（C# `Attack:3347-3353`）；
  - `mine_set_at`：`MineIndex` 全图 + `MINEZONE` 半开区间覆盖（C# `Map.CreateMine`）；
  - `StonesLeft > 0`：递减 1；`Next(100) < HitRate + 武器准确*10` 时——`spawn_rubble`（即时）+ 排 `due = time+400` 的 `Mine`（动画延时两段式）；`Next(100) < DropRate + MineRatePercent(装备+Buff 聚合,续五)` 时 `items::mine_payout` 即时入包；`items::damage_mining_weapon`（`5+rand(15)` 扣武器持久，归零发 `CharacterStats`）；
  - `StonesLeft == 0`：`Next(time) > LastRegenTick` 时再生（`+SpotRegenRate*60*1000`，`stones = rand(MaxStones)`）。
- `server/src/items.rs`：`mine_payout`（C# `GetMinePayout:958-994`：背包满 return、`slot = rand(TotalSlots)`、slot 段匹配 → `make_item` + 矿石持久 `(min+rand(range))*1000` + `Next(100) <= BonusChance` 追加 `rand(MaxBonusDura)*1000` → `bag_add_item` + `NewItemInfo`/`GainedItem`）；`damage_mining_weapon`（`DamageItem` 对齐）。
- 测试：`magic_tests.rs` 新增 4 项——`mining_requires_pickaxe_and_mine_zone`（无锄/非矿区均静默）、`mining_attack_queues_delayed_mine_effect`（排队 `+400ms`、`StonesLeft` 递减、持久扣减、pump 后 `MapEffect{effect:12,value:朝向}` + Rubble 方向 +1 + `ObjectSpell{spell:201}`）、`mining_payout_grants_ore_with_dura`（金矿 827 入包、持久 3000..16000）、`mining_exhausted_spot_regens_stones`（耗尽再生）。验证：`cargo test --workspace -- --test-threads=1` 全绿 **390** 项（client 102、common 56、guiedit 24、microgateway 30、server 164、tools 14）。（续五新增 `mining_payout_applies_mine_rate_percent_bonus` 后为 **391** 项，server 165。）
- 边界：SDL3 客户端已接 `S.MapEffect(141)` 的挖矿动画（`SpellEffect.Mine=12` 时在碎屑位置显示短暂"碎石"飘字近似原版粒子效果）。（`MineRatePercent` 已于续五建模、`Mines.ini` 已于续七读取，见下节。）

### 阶段 40 续五：`MineRatePercent`（挖矿产出加成属性）建模

C# 真值源：`Stat.MineRatePercent = 103`（`Shared/Data/Stat.cs:138`）；来源为装备物品列（SQLite `StatMineRatePercent`，中文列 `Items."属性_挖矿速度%"`）与行会 Buff 等 `Stats` 聚合进 `HumanObject.Stats`；消费点 `HumanObject.Attack:3398`——`Next(100) < (Mine.Mine.DropRate + Stats[Stat.MineRatePercent])` 决定是否产出矿石。

- `common/src/data.rs`：
  - `stat` 模块新增 `MINE_RATE_PERCENT: u8 = 103`；
  - `ItemInfo` 新增 `mine_rate_percent: i32`（`Items."属性_挖矿速度%"`，SELECT 尾部追加第 75 列，不影响既有索引）；真实数据集仅两把鹤嘴锄（836/837）可挖矿，该列全为 0。
- `server/src/state.rs`：
  - `CharacterDerived` 新增 `mine_rate_percent: i32`；`derived_stats` 装备循环累加 `info.mine_rate_percent`，Buff `stats` 聚合分支接入 `stat::MINE_RATE_PERCENT`（与 C# `RefreshStats` 装备 + `RefreshBuffs` 顺序一致）。
- `server/src/world.rs`：`mining_attempt` 产出掷骰改为 `guard.derived_stats(...).mine_rate_percent` 真实值，替换原硬编码 0。
- 测试：`magic_tests.rs` 新增 `mining_payout_applies_mine_rate_percent_bonus`——矿区 `drop_rate=50` + 携带 `stats[(103,50)]` 的 Buff 断言聚合值 50 且产出必中（50+50=100，无 Buff 时为概率段）。
- 验证：`cargo test --workspace -- --test-threads=1` 全绿 **391** 项（client 102、common 56、guiedit 24、microgateway 30、server 165、tools 14）。

### 阶段 40 续六：`BattleCry` 怪物目标锁定（`MonsterObject.Target`）

C# 真值源：`Map.cs:2348` 战吼命中怪物时 `target.Target = player; target.OperateTime = 0;`；目标生命周期由 `MonsterObject.Process:1325-1326` 管理——`Target.CurrentMap != CurrentMap || !Target.IsAttackTarget(this) || !Functions.InRange(CurrentLocation, Target.CurrentLocation, Globals.DataRange)` 时清除，否则 `ProcessSearch` 大概率保持、`ProcessRoam:1954` 有目标不巡逻、`ProcessTarget` 持续追击。

- `server/src/state.rs`：`Monster` 新增 `forced_target_session: Option<u64>`（C# `MonsterObject.Target`，仅建模玩家目标；6 处构造点同步）。
- `server/src/magic.rs`：`LionRoar { battle_cry: true }` 分支命中怪物时写入 `m.forced_target_session = Some(施法者会话)`（保留既有 `reset_operate_time`）。
- `server/src/world.rs`：`process_monster_batch` 目标选择前置锁定校验——不在同图玩家列表（换图/下线）、隐身、安全区、守卫不可攻击平民或超出 `DATA_RANGE(16)` 时清除并回退最近玩家选择；有效则无视怪物 `view` 直接锁定（C# 校验用 `DataRange` 而非 `ViewRange`，战吼可把视野外的怪拉过来）。简化：C# `ProcessSearch` 的 `Next(3)==0` 换目标随机未建模，锁定期间保持不变（`FindTarget` 本身也偏向最近玩家，差异极小）。
- 测试：`magic_tests.rs` 新增 `battle_cry_locks_monster_target_until_out_of_data_range`——战吼后 `forced_target_session == 施法者会话`；施法者走出视野(8)但留在 16 内时怪物仍追击一步（向西 6）；怪物移到 28 格外后下一 tick 锁定清除。
- 验证：`cargo test --workspace -- --test-threads=1` 全绿 **392** 项（client 102、common 56、guiedit 24、microgateway 30、server 166、tools 14）。

### 阶段 40 续七：`Mines.ini` 自定义矿区配置读取

C# 真值源：`Settings.LoadMines`（`Server/Settings.cs:1927-1967`）——文件不存在时加入 `MineSet(1)`/`MineSet(2)` 两套默认并落盘；存在时按节 `Mine{i}` 读取，以 `SpotRegenRate != 255` 为节存在判据（`InIReader.ReadByte` 缺键返回 255），产出段以 `D{j}-MinSlot != 255` 为判据；键缺失回退 `MineSet` 构造默认（SpotRegenRate=5/MaxStones=80/HitRate=25/DropRate=10/TotalSlots=100）。

- `common/src/data.rs`：新增 `load_mine_sets(root)` 读取 `Configs/Mines.ini`（复用 `IniConfig`）；`MineSet.total_slots` 由 `u8` 读取后升为 `u32` 存储；真实配置 `Mine0=BichonMines`（TotalSlots=120，金矿/银矿/铜矿/黑铁矿石）与 `Mine1=MineralMines` 均可解析。
- `server/src/state.rs`：`RuntimeState` 构造由 `default_mine_sets()` 改为 `load_mine_sets(root)`。
- 测试：`common` 新增 `load_mine_sets_reads_mines_ini`（自定义值/产出段 255 终止/缺键回退默认）与 `load_mine_sets_falls_back_to_defaults_when_missing`；`server` 新增 `runtime_loads_mines_ini_config`（真实 `Configs/Mines.ini` 经 `test_guard` 加载断言）。
- 验证：`cargo test --workspace -- --test-threads=1` 全绿 **395** 项（client 102、common 58、guiedit 24、microgateway 30、server 167、tools 14）。

### 阶段 40 续八：弓手召唤兽 `AliveTime` 与同名 `Recall` 语义

C# 真值源：`HumanObject.cs:6770-6774` 施法时 `AliveTime = Envir.Time + (Level*1500+15000)`（Vampire）`/+ (Level*2000+25000)`（Toad）`/+ (Level*1500+20000)`（Snake）；`VampireSpider/SpittingToad/CharmedSnake.Process` 自毁判定——主人不在同图 15 格内（`FindObject(Master.ObjectID,15)==null`）或 `Envir.Time > AliveTime` → `Die()`；`StoneTrap.Process:107-119` 用 `DieTime`（同图/超时/超 15 格任一即 `Die()`）；同名在场 `HumanObject.cs:6744-6746` → `DelayedType.Recall +500`（`PetRecall(target)` 直接 `Teleport(Master.CurrentMap, target.CurrentLocation)`）并 `monster.Target = target`。

- `server/src/state.rs`：`Monster` 新增 `alive_until_ms: u64`（`0` = 无限期）；`RecallPet` 延时动作新增 `to: Option<(i32,i32)>`（`Some` 走弓手同名 `PetRecall(target)` 传送，`None` 走基类 `PetRecall()` 主人背后）。
- `server/src/magic.rs`：`ArcherSummon` 结算把 `alive_until_ms`（石陷阱复用为 `DieTime` = `stonetrap_until_ms`）落到新宠物；同名分支改为结算时查场上真实宠物 id 并排队 `RecallPet{to: 目标位置}`（修复原先用 pending 克隆 `object_id: 0` 的笔误）；新召唤宠物对玩家目标写 `forced_target_session`（C# `monster.Target = target`）。
- `server/src/world.rs`：召唤兽 AI 循环前置自毁判定——主人不在同图/距离超 15（切比雪夫）/超时 → `remove_monster` + 广播 `ObjectDied`/`ObjectRemove`；**顺手修复**：宠物段产生的广播原先只在怪物分片循环内 flush，图上无怪时滞留丢发，现在分片循环后兜底 flush。
- 测试：`magic_tests.rs` 新增 `archer_summon_alive_time_recall_and_out_of_range_self_destruct`——召唤吸血蜘蛛断言 `alive_until_ms = Level*1500+15000`；超时 world tick 自毁并广播；同名在场施法结算为 `RecallPet{to: (25,20)}` 且传送到位；主人移出 15 格自毁。
- 验证：`cargo test --workspace -- --test-threads=1` 全绿 **396** 项（client 102、common 58、guiedit 24、microgateway 30、server 168、tools 14）。

### 阶段 40 续九：客户端武器技能开关 UI

C# 真值源：`GameScene.UseMagic`（`Client/MirScenes/GameScene.cs:1640-1743`）——技能施放入口按 `Spell` 分派：纯被动剑术（Fencing/Slaying/SpiritSword/FatalSword/MPEater/Hemorrhage/Focus/Meditation）`return` 无动作；切换型（Thrusting/HalfMoon/CrossHalfMoon/DoubleSlash）本地翻转 `actor.Thrusting` 等 bool、`ChatDialog.ReceiveChat(ChatType.Hint)` 提示、`ToggleTime + 1000` 节流后发 `C.SpellToggle{Spell, CanUse}`；激活型（TwinDrakeBlade/FlamingSword/CounterAttack/MentalState）`Level*LevelCost + BaseCost` MP 检查（不足 `OutputMessage(LowMana)`）、`ToggleTime + 500` 节流后发 `CanUse=true`。

- `client/src/main.rs`：
  - 顶部新增 `mod spell`（客户端侧技能 ID 常量，与 `server/src/magic.rs` 的 `spell` 模块一致）；`GameState` 新增 `toggle_states: HashSet<u8>`（切换型服务端不回发 `S.SpellToggle`，客户端自行维护，同 C# 本地 bool）；`App` 新增 `next_spell_toggle_at` 节流。
  - `cast_slot`（数字键 1-8）与 `ui.rs::cast_bar_slot`（F1-F8 快捷栏）统一走新方法 `weapon_spell_cast(magic) -> bool`：被动无动作 / 切换型 `toggle_weapon_spell`（本地翻转 + 提示 + 发 `state: 1/0`）/ 激活型 `activate_weapon_spell`（MP 检查 + 发 `state: 1`，服务端扣 MP 并下发 `S.SpellToggle`/`ObjectMagic`）。
- `client/src/ui.rs`：技能栏 slot 对切换型开启画绿色描边角标、激活型生效中（`weapon_spells`）画金色描边角标。
- 测试：`client` 新增 `spell_toggle_ui_matches_crystal_use_magic`——被动无包、切换开→关（含 1s 节流忽略）、MP 不足提示不发包、MP 足够激活、`S.SpellToggle` 回包进入 `weapon_spells`。
- 验证：`cargo test --workspace -- --test-threads=1` 全绿 **397** 项（client 103、common 58、guiedit 24、microgateway 30、server 168、tools 14）。

### 阶段 40 续十：掉落归属、组队经验分配与掉落物超时清理

C# 真值源：`MonsterObject.Drop/DropItem/DropGold`（`MonsterObject.cs:1094-1287`）——掉落物 `ItemObject.Owner = EXPOwner`、`OwnerTime = Envir.Time + Settings.Minute`（60 秒）；`PlayerObject.PickUp:8331` 归属校验 `Owner != null && Owner != this && !IsGroupMember(Owner)` 时提示 `CannotPickupNotOwner`；`PlayerObject.GainExp(uint, MapObject):860-904`——`ReduceExp`（等级超出怪物 10 级以上每级扣 `max(amount/15,1)`，最低 1）后组队按 `partyExpRate{1.0,1.3,...,2.2}` 取 `DataRange(16)` 内同图存活成员，按 `exp * rate * memberLevel / sumLevel` 分摊；`ItemObject.Process:135-141`——`ExpireTime` 到期删除（`ItemTimeOut=30` 分钟、死亡掉落 `PlayerDiedItemTimeOut=120` 分钟）、`Owner` 过期自动清除。

- `server/src/state.rs`：`GroundItem` 新增 `owner_session`/`owner_until_ms`/`expire_time_ms`；`Monster` 新增 `exp_owner_session`（C# `EXPOwner`，每次受击更新）；常量 `ITEM_TIME_OUT_MS`/`PLAYER_DIED_ITEM_TIME_OUT_MS`/`DROP_OWNER_MS`。
- `server/src/items.rs`：`roll_drops` 增 `owner_session` 参数（金币/物品掉落带 60 秒归属）；`damage_monster` 每次命中写 `exp_owner_session`、死亡返回归属；新增 `grant_monster_exp`（`ReduceExp` + 组队分摊，成员经验经 `grant_exp` 逐人入账并路由会话）；`pick_up` 归属校验（归属期内非本人且非同组 → Chat 提示、物品留在地上）；玩家丢弃 30 分钟过期。
- `server/src/pk.rs`：死亡掉落 120 分钟过期（`drop_character_item`，全部调用点均为死亡掉落）；`same_group` 改 `pub(crate)` 供拾取校验复用。
- `server/src/magic.rs`：`apply_magic_damage_monster_with` 命中写归属、死亡掉落带归属并经 `grant_monster_exp` 入账；毒跳死亡段与圣言术击杀段同步接入。
- `server/src/world.rs`：世界 tick 清扫过期地面掉落物并广播 `ObjectRemove`。
- 测试：`drop_ownership_blocks_non_owner_pickup`（路人拦截+提示、同组豁免、过期可拾）、`monster_exp_reduces_by_level_gap_and_shares_with_party`（ReduceExp 670 + 组队 1.3 倍按 45/55 与 10/55 分摊 712/158、远距成员不分摊）、`ground_item_expires_and_is_removed_by_world_tick`；既有圣言术测试因怪物等级参与 TurnUndead 概率与 ReduceExp 调整种子与等级。
- 验证：`cargo test --workspace -- --test-threads=1` 全绿 **400** 项（client 103、common 58、guiedit 24、microgateway 30、server 171、tools 14）。

### 阶段 40 续十一：药品/卷轴按 `ItemType` Shape 分发（`S.UseItem` + `CanUseItem`）

C# 真值源：`PlayerObject.UseItem`（`PlayerObject.cs:6589-7213`）——失败路径统一 `Enqueue(p); return;`（不消耗），成功路径落到底部统一扣 1 件 + `p.Success = true`；`HumanObject.ProcessRegen:601-625` 药效缓冲每 `PotDelay(200ms)` 按 `5 + Level/10` 平滑转入 healthRegen/manaRegen。

- `server/src/state.rs`：`Session` 新增 `pot_health_amount`/`pot_mana_amount`/`pot_time_ms`（C# 瞬态药效缓冲，不入库）；`CharacterDerived` 新增 `exp_rate_percent`/`item_drop_rate_percent`（Buff 聚合键接入，C# `Stat.ExpRatePercent/ItemDropRatePercent`）。
- `server/src/items.rs` `use_item` 重写按 `ItemType` 分发（Potion=13 / Scroll=17 / Book=20 早前已接）：
  - Potion Shape 0：普通药入缓冲（不立即回血）；Shape 1：太阳水立即恢复 + `HealthChanged`；Shape 2：神秘水（保持）；Shape 3：混合 Buff 药（IMPACT/MAGIC/TAOIST/STORM/HEALTH_AID/MANA_AID/DEFENCE/MAGIC_DEFENCE/BAG_WEIGHT 九组，按模板 Stats、时长 `Durability` 分钟——Rust 未建模物品附加属性取模板）；Shape 4/5：经验卷/掉落卷 Buff（`ExpRatePercent`/`ItemDropRatePercent = Luck`）。
  - Scroll Shape 0（DE 地牢逃脱卷）：绑定点 ±100 随机、20 次尝试（C# `TeleportEscape:5230-5243` 本分叉实际取绑定点）；Shape 1（回城卷）：绑定点直达；Shape 2（随机传送卷）：全图随机可走格（`MapObject.TeleportRandom` 取 `WalkableCells`）；三者经 `PendingTeleport`（`spell=0` 无 StormEscape 特效）下一 tick 结算，找不到落点不消耗。
  - Scroll Shape 4/5（修理油/战神油）：武器持久修复（部分修理 `MaxDura -= Min(5000, gap)/30`）+ `S.ItemRepaired`；持久已满不消耗。Shape 6（复活卷轴）：禁复活地图提示、死亡时原地满血满蓝复活 + `S.Revived`/`ObjectRevived` 广播。Shape 12（彩票）：`Next(Effect*k)==1` 六级概率发金币。
  - 其余 Shape（祝福油 3 需物品附加属性、信用/喊话/行会/英雄卷依赖对应系统、default 走 UseItem 脚本段）回「暂不可使用」失败包。
- `server/src/magic.rs`：`process_heal_regen` 接入药效缓冲消耗；**修正既有偏差**——heal 分支 `regen =` 覆盖改为 `regen +=` 累加（C# `healthRegen += ...` 多来源累加），并补 `HealthChanged` 的 MP 同步。
- 测试：`use_item_potion_shape0_pools_into_regen_buffer`（不立即回血、入缓冲、ProcessRegen 平滑消耗 7 点）、`use_item_scroll_teleports_queue_pending_teleport`（回城卷到绑定点、随机传送卷落点可走）、`use_item_repair_oil_partial_repair_and_full_oil`（9834/7000 修复、战神油满修、满持久不消耗）、`use_item_resurrection_scroll_revives_in_place`。
- 验证：`cargo test --workspace -- --test-threads=1` 全绿 **404** 项（client 103、common 58、guiedit 24、microgateway 30、server 175、tools 14）。

### 阶段 40 续十二：SkillGainMultiplier、行会战 war 判定与英雄技能键

C# 真值源：`HumanObject.LevelMagic:7000-7018`（师徒加成 → 满级 exp=255 → `exp *= (byte)Math.Min(255, SkillGainMultiplier)`）、`HumanObject.cs:1856/2012`（基础 1、佩戴 `SpecialItemMode.Skill` 物品置 3）、`GuildObject.cs:709-1054`（`GoToWar`/`IsAtWar`/`IsEnemy`/`GuildAtWar`）、`PlayerObject.cs:667/11689`（Die PK 结算战争豁免、宣战流程）、`PlayerObject.cs:4135`（GM `@STARTWAR`）、`NPCScript.cs:1479`（NPC RequestWar 链接）、`MirConnection.cs:2116`（`C.MagicKey`）。

- `common/src/data.rs`：新增 `special_item_mode` 位标志模块（`Enums.cs:1057` `SpecialItemMode` 12 位，与 `GameData.db` `特殊_*` 列一一对应）；`ItemInfo.special_item_mode: i16`（SELECT 追加 12 列，列序 = `GameDataSqliteStore.cs:149-160`）；`MapInfoEntry.fight`（`FIGHT` 标记，C# `MapInfo.Fight` 战争区）。
- `server/src/state.rs`：`CharacterDerived.skill_gain_multiplier`（基础 1；装备循环中命中 `特殊_技能` 位直接置 3；Buff 聚合分支接入 `stat::SKILL_GAIN_MULTIPLIER(107)`，供行会 `BuffType.Skill` Buff 叠加）；`RuntimeState.guild_wars: Vec<GuildWarState>` + `guild_at_war/go_to_war/expire_guild_wars`（C# `Envir.GuildsAtWar`），常量 `GUILD_WAR_TIME_MS=180min`、`GUILD_WAR_COST=3000`。
- `server/src/magic.rs` `level_magic_msgs`：接入倍率——`exp` 先按满级置 255、再 `(exp as u8).wrapping_mul(min(255, multiplier))`（C# unchecked byte 回绕）；师徒分支注明原版恒假（`Info.IsMentor` 的人只加 `BuffType.Mentor`，而分支要求 `HasBuff(BuffType.Mentee)`，dead code），保持一致不实现。
- `server/src/social.rs`：行会战入口——`guild_war_return`（C# `PlayerObject.GuildWarReturn:11689`：仅会长、目标存在/非本会/未在战、金库 ≥3000 扣款登记、行会频道广播「已发起战争」）与 GM 聊天命令 `@STARTWAR <行会名>`（不扣款）；`process_guild_wars` 由 world tick 周期调用，到期清战争并广播「与 {0} 的战争已结束」；文案取 `Localization/Chinese.json`（`GuildNotFound/CannotWarOwnGuild/AlreadyAtWarWithGuild/GuildBankFundsInsufficient/YouStartedWarWith/HasStartedWar/WarEndedWithGuild`）。
- `server/src/pk.rs` `handle_player_death`：战争豁免——击杀者与死者行会在战中、或死者所在地图 `FIGHT`，击杀者收到「你受法律保护。」且不加 PK 点（C# `Die:667`）。
- 协议：`C.GuildWarReturn(86)`（客户端发送）+ `S.GuildRequestWar(175)`（服务端弹输入框）；客户端 `InputAction::GuildWar` 输入框回车发 `GuildWarReturn`（C# `GameScene.GuildRequestWar:7086`）。NPC 脚本 RequestWar 链接原版 Envir 脚本未使用，暂不接入。
- 英雄技能键（`Key>16`）：`set_magic_key` 已按 C# 处理（英雄未实现时忽略 `Key>16`/`OldKey>16`），本轮确认对齐并记录。
- 测试：`skill_gain_multiplier_scales_magic_experience_like_csharp`（Buff+2 → ×3、佩戴特殊_技能物品 → ×5、满级 255×5 回绕 251 升级余 51）、`guild_war_and_fight_map_kills_are_law_protected`（普通击杀 +100、行会战/FIGHT 击杀 0 点 + 受法律保护）、`guild_war_return_deducts_gold_and_expires`（扣款 3000、重复宣战拒绝、到期清理、可再战）。
- 验证：`cargo test --workspace -- --test-threads=1` 全绿 **407** 项（client 103、common 58、guiedit 24、microgateway 30、server 178、tools 14）。

### 阶段 40 续十三：PK 收尾——行会敌对/宠物模式 AI 与祝福油诅咒/幸运机制

C# 真值源：`PlayerObject.IsAttackTarget(MonsterObject):5297-5330`（宠物打玩家：主人链 `LastHitter` + 主人 `AMode` + 安全区）、`PlayerObject.Die:679-686`（PK 击杀 1/4 概率武器诅咒）、`HumanObject.TryLuckWeapon:993-1050`（祝福油：无武器/`Luck>=7`/`Bind.DontUpgrade` 失败不消耗；`Luck > -10 && Next(20)==0` 诅咒、`Luck<=0 || Next(10*GetTotal(Luck))==0` 幸运，成功发 `S.RefreshItem`）、`UserItem.AddedStats`（version>84：`i32 count` + `u8 key, i32 value`，`Stat.Luck=15`）。

- `common/src/protocol.rs`：`UserItemView` 新增 `added_stats: Vec<(u8, i32)>` 与 `luck()`（key 15）；`encode_csharp_user_item`/`decode_csharp_user_item` 按 C# `AddedStats` 序列化对齐（替换原固定 `i32 0`）。
- `server/src/state.rs`：`CharacterItem.added_stats` + `added_stat()/add_stat()`（持久化第 10 列 `key_value,...`，旧档向后兼容）；`CharacterDerived` 装备聚合补 `luck += item.added_stat(stat::LUCK)`（对应 C# `GetTotal(Luck)` 装备键）。
- `server/src/world.rs`：新增 `pet_player_target`——主人链（宠物锁定 / victim 被 master 打过 / master 被 victim 打过）+ 主人 `AMode`（Group 不打同组、Guild 恒可打、EnemyGuild/Peace 不打、RedBrown 只打红棕名）+ 双方安全区与隐身过滤；宠物攻击玩家走 `ObjectAttack/ObjectStruck/DamageIndicator/Struck`，清空 `last_hitter`（C# 宠物攻击不设棕名/PK 链），死亡 `handle_player_death` 不走玩家 PK 结算；无怪物目标时距离 >1 追击一格。
- `server/src/pk.rs` `handle_player_death`：PK 击杀 +100 后按 C# `Next(4)==0` 掷武器诅咒——`equipment[0]` 存在、`added_stat(LUCK) > -10` 时 `add_stat(LUCK, -1)` 并广播 `S.RefreshItem` 与 `WeaponHasBeenCursed` 提示。
- `server/src/items.rs`：Scroll `shape 3`（祝福油）按 `TryLuckWeapon` 全量对齐——无武器/`luck>=7`/`DONT_UPGRADE` 静默失败不消耗油；否则诅咒（1/20，限 `luck > -10`）、幸运（`luck<=0` 或 `rand()%10*max(1,luck)==0`，限 `luck<10`）、无效果三选一；成功改 `AddedStats[LUCK]` 并发 `RefreshItem`（C# `S.RefreshItem` 对应 `UserItem` 全量刷新）。
- `server/src/pk.rs` `is_attack_target/is_friendly_target` ENEMY_GUILD 分支接入行会战判定（`guild_at_war`，无行会一方视为友方，对应 C# `IsEnemy(null)=false`）。
- 测试：`pet_attacks_players_per_master_link_and_attack_mode`（无主人链不打、主人被打后按 ALL 模式攻击且不写 PK 链）、`enemy_guild_mode_targets_only_warring_guilds`（ENEMY_GUILD 只打在战行会）、`pk_kill_can_curse_weapon_luck`（60 次循环重置受害者，诅咒区间 [-10,7] 且发 RefreshItem）、`use_item_benediction_oil_try_luck_weapon`（无武器/+7 上限不消耗；300 次循环 luck ∈ [-10,7] 且变化时 RefreshItem/油被消耗）。
- 验证：`cargo test --workspace -- --test-threads=1` 全绿 **411** 项（client 103、common 58、guiedit 24、microgateway 30、server 182、tools 14）。
