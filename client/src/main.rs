//! RustCrystal SDL3 客户端。
//!
//! 登录/选人界面读取原版 Crystal 的 `.Lib` 图库（ChrSel / Title / Prguse），
//! 按 C# LoginScene / SelectScene 的索引绘制动画与按钮；进入游戏后保留
//! 地图、战斗、背包、技能、NPC 对话等纵切玩法。

mod audio;
mod gfx;
mod ui;

use audio::SoundEngine;
use gfx::{Resources, FLOOR_ITEMS_LIB};
use rustcrystal_common::data::{is_guard_ai, MapGrid};
use rustcrystal_common::library::LibFrame;
use rustcrystal_common::protocol::{
    self, CharacterStatsView, ClientMagicView, ClientMessage, FriendView, GuildRankView,
    game_data_kind, GuildStatusView, ItemDataView, MailView, MapInfoPacket,
    MapRecordView, MonsterDataView, ObjectItemPacket, SelectInfo, SpawnPointView,
    ServerMessage, UserItemView, WorldMapIconView,
};
use sdl3::event::Event;
use sdl3::keyboard::{Keycode, Mod};
use sdl3::mouse::MouseButton;
use sdl3::pixels::Color;
use sdl3::rect::Rect;
use sdl3::render::Canvas;
use sdl3::video::Window;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const SCREEN_W: u32 = 1024;
const SCREEN_H: u32 = 768;

// 原版地图格子尺寸（C# GameScene.CellWidth / CellHeight）。
const CELL_W: i32 = 48;
const CELL_H: i32 = 32;

/// 行走/奔跑单步动画时长（C# `FrameSet.Player` 行走/奔跑均为 6 帧 × 100ms）。
const MOVE_STEP_MS: u64 = 600;

// C# `MirAction` 枚举数值（怪物/NPC `.Lib` 内嵌帧表按此索引动作）。
const ACT_STANDING: u8 = 0;
const ACT_WALKING: u8 = 1;
const ACT_RUNNING: u8 = 2;
const ACT_STANCE: u8 = 7;
const ACT_ATTACK1: u8 = 9;
const ACT_ATTACK2: u8 = 10;
const ACT_ATTACK3: u8 = 11;
const ACT_ATTACK4: u8 = 12;
const ACT_ATTACK_RANGE1: u8 = 14;
const ACT_STRUCK: u8 = 18;
const ACT_HARVEST: u8 = 19;
const ACT_SPELL: u8 = 20;
const ACT_DIE: u8 = 21;
const ACT_DEAD: u8 = 22;
const ACT_REVIVE: u8 = 28;
const ACT_MINE: u8 = 30;
const ACT_SNEAK: u8 = 31;
const ACT_DASH_ATTACK: u8 = 32;
const ACT_LUNGE: u8 = 33;

/// C# `FrameSet.DefaultNPC`：没有内嵌帧表的 NPC 库按站立 4 帧 / 450ms 播放。
const DEFAULT_NPC_FRAMES: &[(u8, LibFrame)] = &[
    (ACT_STANDING, LibFrame::simple(0, 4, 0, 450)),
];

/// C# `FrameSet.DefaultMonster`：没有内嵌帧表的怪物库按此帧表播放。
const DEFAULT_MONSTER_FRAMES: &[(u8, LibFrame)] = &[
    (ACT_STANDING, LibFrame::simple(0, 4, 0, 500)),
    (ACT_WALKING, LibFrame::simple(32, 6, 0, 100)),
    (ACT_ATTACK1, LibFrame::simple(80, 6, 0, 100)),
    (ACT_STRUCK, LibFrame::simple(128, 2, 0, 200)),
    (ACT_DIE, LibFrame::simple(144, 10, 0, 100)),
    (ACT_DEAD, LibFrame::simple(153, 1, 9, 1000)),
];

/// C# `FrameSet.Player`（`Client/MirObjects/Frames.cs`，不含骑乘/垂钓/弓箭专属段）：
/// 帧号 = `start + (count + skip) * dir + frame_index`，女性/职业专属动画再叠图层偏移。
const PLAYER_FRAMES: &[(u8, LibFrame)] = &[
    (ACT_STANDING, LibFrame::simple(0, 4, 0, 500)),
    (ACT_WALKING, LibFrame::simple(32, 6, 0, 100)),
    (ACT_RUNNING, LibFrame::simple(80, 6, 0, 100)),
    (ACT_STANCE, LibFrame::simple(128, 1, 0, 1000)),
    (ACT_ATTACK1, LibFrame::simple(136, 6, 0, 100)),
    (ACT_ATTACK2, LibFrame::simple(184, 6, 0, 100)),
    (ACT_ATTACK3, LibFrame::simple(232, 8, 0, 100)),
    (ACT_ATTACK4, LibFrame::simple(416, 6, 0, 100)),
    // C# Player.Add(AttackRange1)：弓手射击用 96 起 8 帧，特效层同段。
    (ACT_ATTACK_RANGE1, LibFrame {
        effect_start: 96, effect_count: 8, effect_interval: 100,
        ..LibFrame::simple(96, 8, 0, 100)
    }),
    (ACT_SPELL, LibFrame::simple(296, 6, 0, 100)),
    (ACT_HARVEST, LibFrame::simple(344, 2, 0, 300)),
    (ACT_STRUCK, LibFrame::simple(360, 3, 0, 100)),
    (ACT_DIE, LibFrame::simple(384, 4, 0, 100)),
    (ACT_DEAD, LibFrame::simple(387, 1, 3, 1000)),
    (ACT_REVIVE, LibFrame::simple(384, 4, 0, 100)),
    (ACT_MINE, LibFrame::simple(184, 6, 0, 100)),
    (ACT_LUNGE, LibFrame::simple(139, 1, 5, 1000)),
    (ACT_SNEAK, LibFrame::simple(464, 6, 0, 100)),
    (ACT_DASH_ATTACK, LibFrame::simple(80, 3, 3, 100)),
];

/// 死亡动画播完后尸体继续停留的时长（毫秒）。
const CORPSE_EXTRA_MS: u64 = 1500;

/// 交易栏格子数（C# `TradeDialog.Grid` / `User.Trade` 均为 10 格）。
const TRADE_SLOTS: usize = 10;

// C# `PlayerObject` 的 `MirAction.Spell` 帧表（`FrameSet.Player` 296 起 6 帧 × 100ms），
// 施法特效时长 `Frame.Count * FrameInterval` 即 600ms。
const PLAYER_SPELL_MS: u64 = 600;

/// 施法特效锚点（C# `Effect` 构造的重载）：
/// - `Caster`：`new Effect(lib, base, count, duration, owner)`，跟随施法者实体（`this`）；
/// - `Cell`：`new Effect(lib, base, count, duration, CurrentLocation)`，固定在地图格。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FxAnchor { Caster, Cell }

/// 一条施法特效定义，对应 C# `PlayerObject` 施法分支里的 `new Effect(...)`。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SpellCastFx {
    lib: &'static str,
    base: usize,
    count: usize,
    duration_ms: u64,
    delay_ms: u64,
    anchor: FxAnchor,
}

const fn cast_fx(lib: &'static str, base: usize, count: usize, duration_ms: u64) -> SpellCastFx {
    SpellCastFx { lib, base, count, duration_ms, delay_ms: 0, anchor: FxAnchor::Caster }
}

const fn cell_fx(lib: &'static str, base: usize, count: usize, duration_ms: u64,
                 delay_ms: u64) -> SpellCastFx {
    SpellCastFx { lib, base, count, duration_ms, delay_ms, anchor: FxAnchor::Cell }
}

/// 技能施法特效表，逐条移植 C# `Client/MirObjects/PlayerObject.cs` 的
/// `case MirAction.Spell:` 分支（`Libraries.Magic` → `Magic`、`Magic2` → `Magic2`、
/// `Magic3` → `Magic3`）。`duration_ms` 为原式的 `Frame.Count * FrameInterval`（600ms）
/// 或原文写死的时长；方向相关的起始帧按 `direction` 偏移。
fn spell_cast_effects(spell: u8, direction: u8) -> Vec<SpellCastFx> {
    let dir = direction.min(7) as usize;
    match spell {
        // Wizard
        31 => vec![cast_fx("Magic", 0, 10, PLAYER_SPELL_MS)], // FireBall
        32 => vec![cast_fx("Magic", 900, 6, PLAYER_SPELL_MS)], // Repulsion
        33 => vec![cast_fx("Magic", 1560, 10, PLAYER_SPELL_MS)], // ElectricShock
        34 => vec![cast_fx("Magic", 400, 10, PLAYER_SPELL_MS)], // GreatFireBall
        35 => vec![cast_fx("Magic", 920, 10, PLAYER_SPELL_MS)], // HellFire
        36 => vec![cast_fx("Magic2", 20, 3, 300)], // ThunderBolt
        37 | 151 => vec![cast_fx("Magic", 1590, 10, PLAYER_SPELL_MS)], // Teleport / Blink
        38 => vec![cast_fx("Magic", 1650, 10, PLAYER_SPELL_MS)], // FireBang
        39 => vec![cast_fx("Magic", 1620, 10, PLAYER_SPELL_MS)], // FireWall
        41 => vec![cast_fx("Magic2", 400, 10, PLAYER_SPELL_MS)], // FrostCrunch
        42 => vec![cell_fx("Magic", 1680, 10, PLAYER_SPELL_MS, 0)], // ThunderStorm
        43 => vec![cast_fx("Magic", 3880, 10, PLAYER_SPELL_MS)], // MagicShield
        44 => vec![cast_fx("Magic", 3920, 10, PLAYER_SPELL_MS)], // TurnUndead
        45 => vec![cast_fx("Magic2", 1040, 7, PLAYER_SPELL_MS)], // Vampirism
        46 => vec![cast_fx("Magic", 3840, 10, PLAYER_SPELL_MS)], // IceStorm
        47 => vec![cast_fx("Magic2", 130, 6, PLAYER_SPELL_MS)], // FlameDisruptor
        48 => vec![cast_fx("Magic2", 650, 10, PLAYER_SPELL_MS)], // Mirroring
        49 => vec![cell_fx("Magic2", 910, 23, 1800, 0)], // FlameField
        50 => vec![cast_fx("Magic2", 1540, 8, PLAYER_SPELL_MS)], // Blizzard
        51 => vec![cast_fx("Magic3", 80, 9, 900)], // MagicBooster
        52 => vec![cast_fx("Magic2", 1590, 10, PLAYER_SPELL_MS)], // MeteorStrike
        55 => vec![cast_fx("Magic3", 590, 10, PLAYER_SPELL_MS)], // StormEscape
        // Taoist
        61 => vec![cast_fx("Magic", 200, 10, PLAYER_SPELL_MS)], // Healing
        63 => vec![cast_fx("Magic", 600, 10, PLAYER_SPELL_MS)], // Poisoning
        65 => vec![cast_fx("Magic", 1500, 10, PLAYER_SPELL_MS)], // SummonSkeleton
        67 => vec![cast_fx("Magic", 1520, 10, PLAYER_SPELL_MS)], // Hiding
        70 => vec![cast_fx("Magic", 3960, 20, 1200)], // Revelation
        72 => vec![cast_fx("Magic2", 190, 6, PLAYER_SPELL_MS)], // EnergyRepulsor
        73 => vec![cast_fx("Magic", 1380, 10, PLAYER_SPELL_MS)], // TrapHexagon
        74 => vec![cast_fx("Magic2", 600, 10, PLAYER_SPELL_MS)], // Purification
        75 => vec![cast_fx("Magic", 1790, 10, PLAYER_SPELL_MS)], // MassHealing
        77 => vec![cast_fx("Magic2", 160, 15, 1000)], // UltimateEnhancer
        78 => vec![cast_fx("Magic2", 0, 10, PLAYER_SPELL_MS)], // SummonShinsu
        85 => vec![cast_fx("Magic3", 200, 8, 800)], // PetEnhancer
        86 => vec![cast_fx("Magic3", 620, 10, PLAYER_SPELL_MS)], // HealingCircle
        // Warrior
        6 => vec![cast_fx("Magic2", 210, 6, 500)], // TwinDrakeBlade
        7 => vec![cast_fx("Magic2", 990, 10, PLAYER_SPELL_MS)], // Entrapment
        9 | 153 => vec![cast_fx("Magic2", 710, 20, 1200)], // LionRoar / BattleCry
        11 => vec![cast_fx("Magic2", 740 + dir * 20, 15, 1500)], // BladeAvalanche
        12 => vec![cast_fx("Magic2", 1520, 10, PLAYER_SPELL_MS)], // ProtectionField
        13 => vec![cast_fx("Magic2", 1510, 10, PLAYER_SPELL_MS)], // Rage
        14 => vec![ // CounterAttack
            cast_fx("Magic", 3480 + dir * 10, 10, 1000),
            cast_fx("Magic3", 140, 2, 200),
        ],
        15 => vec![cell_fx("Magic2", 1700 + dir * 10, 9, 900, 300)], // SlashingBurst（延迟 300ms）
        16 => vec![ // Fury
            cast_fx("Magic3", 200, 8, 800),
            cast_fx("Magic3", 187, 10, 1000),
        ],
        17 => vec![ // ImmortalSkin
            cast_fx("Magic3", 550, 17, PLAYER_SPELL_MS * 4),
            cast_fx("Magic3", 570, 5, PLAYER_SPELL_MS),
        ],
        // Assassin / Archer
        93 => vec![cast_fx("Magic2", 2140 + dir * 10, 6, PLAYER_SPELL_MS)], // Haste
        95 => vec![cast_fx("Magic2", 2470, 10, PLAYER_SPELL_MS)], // LightBody
        96 => vec![cast_fx("Magic2", 2230 + dir * 10, 8, 800)], // HeavenlySword
        97 => vec![cast_fx("Magic2", 2320, 10, PLAYER_SPELL_MS)], // FireBurst
        98 => vec![cast_fx("Magic2", 2340, 11, 1100)], // Trap
        99 => vec![cast_fx("Magic2", 2490 + dir * 10, 10, PLAYER_SPELL_MS + 500)], // PoisonSword
        100 => vec![cast_fx("Magic2", 2380, 10, PLAYER_SPELL_MS)], // MoonLight
        102 => vec![cast_fx("Magic2", 2440, 16, 1600)], // SwiftFeet
        103 => vec![cast_fx("Magic2", 2580, 10, 1000)], // DarkBody
        105 => vec![cast_fx("Magic2", 2620 + dir * 20, 20, 2000)], // CrescentSlash
        106 => vec![cell_fx("Magic3", 680, 25, 1800, 0)], // MoonMist
        131 => vec![cast_fx("Magic3", 1880, 8, PLAYER_SPELL_MS)], // ElementalBarrier
        133 => vec![cast_fx("Magic3", 2300, 8, 1000)], // PoisonShot
        139 => vec![cell_fx("Magic3", 2710, 8, 1200, 0)], // OneWithNature
        154 | 155 => vec![cast_fx("Magic", 400, 10, PLAYER_SPELL_MS)], // FireBounce / MeteorShower
        _ => Vec::new(),
    }
}

/// 技能施法音效编号（C# `SoundManager.PlaySound(20000 + (ushort)Spell * 10 ...)`）：
/// 部分技能带性别偏移（+0 男 / +1 女）、`CounterAttack` 用 +5，
/// `FireBounce`/`MeteorShower` 借用 `GreatFireBall` 的音效；`ThunderBolt`、
/// `FlameDisruptor`、`PoisonShot`、`Reincarnation` 在原版里不播音效。
fn spell_cast_sounds(spell: u8, gender: u8) -> Vec<i32> {
    let base = 20000 + spell as i32 * 10;
    let g = if gender == 1 { 1 } else { 0 };
    match spell {
        // 带性别偏移的施法吼声（男 +0 / 女 +1）
        9 | 94 | 105 | 153 => vec![base + g],
        14 => vec![base + 5], // CounterAttack
        154 | 155 => vec![20000 + 34 * 10], // FireBounce / MeteorShower 用 GreatFireBall
        // 原版施法分支不播音效的技能
        36 | 47 | 79 | 133 => Vec::new(),
        // 其余在 C# 施法分支显式播放 20000 + Spell*10 的技能（含仅音效的 SoulFireBall）
        6 | 7 | 11 | 12 | 13 | 15 | 16 | 17
        | 31 | 32 | 33 | 34 | 35 | 37 | 38 | 39 | 41 | 42 | 43 | 44 | 45 | 46 | 48 | 49 | 50 | 51 | 52 | 55
        | 61 | 63 | 64 | 65 | 67 | 70 | 72 | 73 | 74 | 75 | 77 | 78 | 85 | 86
        | 93 | 95 | 96 | 97 | 98 | 99 | 100 | 102 | 103 | 106 | 131 | 139 | 151 => vec![base],
        _ => Vec::new(),
    }
}

/// 运行中的施法特效实例（C# `Effect`）：按 `duration / count` 切帧，超时移除。
#[derive(Clone, Debug)]
struct SpellFx {
    lib: &'static str,
    base: usize,
    count: usize,
    duration_ms: u64,
    delay_ms: u64,
    /// 锚定的实体 object_id（0 表示固定在地图格 `(x, y)` 上）。
    anchor_id: u32,
    x: i32,
    y: i32,
    at: Instant,
}

impl SpellFx {
    /// 当前帧号（0..count-1）；延迟未到或已结束返回 `None`。
    /// 对应 C# `Effect.NextFrame = Start + (Duration / Count) * (CurrentFrame + 1)`。
    fn current_frame(&self, now: Instant) -> Option<usize> {
        let elapsed = now.saturating_duration_since(self.at).as_millis() as u64;
        if elapsed < self.delay_ms {
            return None;
        }
        let t = elapsed - self.delay_ms;
        if t >= self.duration_ms {
            return None;
        }
        let count = self.count.max(1);
        let step = (self.duration_ms / count as u64).max(1);
        Some(((t / step) as usize).min(count - 1))
    }

    fn expired(&self, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(self.at).as_millis() as u64;
        elapsed >= self.delay_ms + self.duration_ms
    }
}

// C# LoginScene / SelectScene / NewCharacterDialog 使用 1024x768 下的固定坐标。
const LOGIN_PANEL: (i32, i32) = (348, 274);   // Prguse 1084，328x220
const REGISTER_DIALOG: (i32, i32) = (218, 154); // Prguse 63，588x460
const CREATE_DIALOG: (i32, i32) = (218, 154);   // Prguse 73，588x460

/// SDL3 的 Rect 只有 contains_point；这里补一个与旧代码兼容的点命中方法。
trait RectContains {
    fn contains(&self, point: (i32, i32)) -> bool;
}

impl RectContains for Rect {
    fn contains(&self, point: (i32, i32)) -> bool {
        self.contains_point(point)
    }
}

// ---------------------------------------------------------------------------
// 网络
// ---------------------------------------------------------------------------

struct NetClient {
    outbound: Sender<Vec<u8>>,
    inbound: Receiver<Result<ServerMessage, String>>,
}

impl NetClient {
    fn connect(host: &str, port: u16) -> Result<Self, String> {
        let mut stream = TcpStream::connect((host, port))
            .map_err(|e| format!("连接 {host}:{port} 失败：{e}"))?;
        stream.set_nodelay(true).ok();
        let mut reader = stream.try_clone().map_err(|e| e.to_string())?;
        let (outbound, outgoing_rx) = mpsc::channel::<Vec<u8>>();
        let (inbound_tx, inbound) = mpsc::channel::<Result<ServerMessage, String>>();

        thread::spawn(move || {
            for bytes in outgoing_rx {
                if stream.write_all(&bytes).is_err() { break; }
            }
        });
        thread::spawn(move || {
            let mut buffer = Vec::new();
            let mut chunk = [0u8; 8192];
            loop {
                match reader.read(&mut chunk) {
                    Ok(0) => { let _ = inbound_tx.send(Err("服务器已关闭连接".into())); break; }
                    Ok(n) => {
                        buffer.extend_from_slice(&chunk[..n]);
                        let frames = match protocol::take_frames(&mut buffer) {
                            Ok(frames) => frames,
                            Err(e) => { let _ = inbound_tx.send(Err(e)); break; }
                        };
                        for (id, body) in frames {
                            match protocol::decode_server(id, &body) {
                                Ok(Some(message)) => {
                                    if inbound_tx.send(Ok(message)).is_err() { return; }
                                }
                                Ok(None) => {}
                                Err(e) => { let _ = inbound_tx.send(Err(format!("解析包 {id} 失败：{e}"))); }
                            }
                        }
                    }
                    Err(e) => { let _ = inbound_tx.send(Err(format!("读包失败：{e}"))); break; }
                }
            }
        });
        Ok(Self { outbound, inbound })
    }

    fn send(&self, message: ClientMessage) {
        let _ = self.outbound.send(message.encode());
    }
}

// ---------------------------------------------------------------------------
// 状态
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Screen { Login, Select, Game }

#[derive(Default)]
struct GameState {
    map_title: String,
    map_file: String,
    /// 当前地图索引（`MapInfoPacket.map_index`），用于向服务端请求大地图记录。
    map_index: i32,
    map_width: i32,
    map_height: i32,
    /// 当前地图在小地图库 `MMap.Lib` 里使用的帧号（`MapInfoPacket.mini_map`）。
    mini_map: u16,
    big_map: u16,
    map_light: u8,
    grid: Option<Arc<MapGrid>>,
    x: i32,
    y: i32,
    direction: u8,
    /// 自己角色的职业/性别/发型（C# `MirClass` / `MirGender` / `Hair`，来自 `UserInformation`）。
    class_id: u8,
    gender: u8,
    hair: u8,
    /// 自己当前动作（走/跑/攻击/受击）；`None` 视为站立。
    self_anim: Option<AnimState>,
    object_id: u32,
    name: String,
    level: u16,
    hp: i32,
    mp: i32,
    max_hp: i32,
    max_mp: i32,
    others: HashMap<u32, OtherPlayer>,
    monsters: HashMap<u32, MonsterView>,
    npcs: HashMap<u32, NpcView>,
    /// 正在播放 / 已播完死亡动画的尸体（服务端 `ObjectDied` 后紧跟着 `ObjectRemove`）。
    corpses: Vec<CorpseView>,
    effects: Vec<DamageEffect>,
    /// 技能施法特效（Magic / Magic2 / Magic3 图库帧），按 `SpellFx::current_frame` 推进。
    spell_effects: Vec<SpellFx>,
    /// 待消耗的一次施法去重标记：`MagicCast` 触发施法后记下 `(object_id, spell)`，
    /// 紧随其后的同一次 `ObjectMagic`（广播包含自己）命中后跳过，避免特效/音效双份。
    pending_cast_dedupe: Option<(u32, u8)>,
    exp: i64,
    gold: u32,
    /// 当前攻击间隔（毫秒，来自角色属性面板公式 1400 - 攻速*60 - min(370, 等级*14)）。
    attack_speed_ms: u32,
    target: Option<u32>,
    chat: Vec<String>,
    /// 与 `chat` 等长的消息类型（C# `ChatType`，0 普通 / 1 喊话 / 2 系统 / 3 提示）。
    chat_types: Vec<u8>,
    inventory: Vec<UserItemView>,
    equipment: Vec<Option<(u8, UserItemView)>>,
    magics: Vec<ClientMagicView>,
    ground_items: HashMap<u32, ObjectItemPacket>,
    ground_gold: HashMap<u32, (u32, i32, i32)>,
    stats: Option<CharacterStatsView>,
    buffs: Vec<(u8, String, Instant)>,
    selected_item: Option<u64>,
    npc_dialog: Option<NpcDialog>,
    last_npc_object_id: Option<u32>,
    /// 服务端下发的怪物定义（服务端从 GameData.db 读取，客户端本地缓存）。
    monster_data: HashMap<i32, MonsterDataView>,
    /// 服务端下发的物品完整定义（客户端物品提示/穿戴需求展示用）。
    item_data: HashMap<i32, ItemDataView>,
    /// 当前地图的 RESPAWN 刷怪点（服务端下发，供大地图标记怪物分布）。
    spawn_points: Vec<SpawnPointView>,
    /// 交易状态（C# `TradeDialog` / `GuestTradeDialog` / `S.Trade*`）。
    trade_active: bool,
    /// 交易对方名字（`S.TradeAccept.Name`，显示在 GuestTradeDialog 标题栏）。
    trade_partner: String,
    /// 自己交易栏 10 格（`User.Trade`，8 方向布局中 slot = 2*x + y）。
    trade_items: Vec<Option<UserItemView>>,
    /// 自己已放入交易栏的金币（`User.TradeGoldAmount`）。
    trade_gold: u32,
    /// 自己是否已锁定交易（`User.TradeLocked`）。
    trade_locked: bool,
    /// 对方交易栏 10 格（`GuestTradeDialog.GuestItems`）。
    guest_items: Vec<Option<UserItemView>>,
    /// 对方已放入的金币（`GuestTradeDialog.GuestGold`）。
    guest_gold: u32,
}

impl GameState {
    /// 追加一条聊天并把历史限制在 100 条（与 `chat` 同步裁剪）。
    pub(crate) fn push_chat(&mut self, text: String, kind: u8) {
        self.chat.push(text);
        self.chat_types.push(kind);
        while self.chat.len() > 100 {
            self.chat.remove(0);
            if !self.chat_types.is_empty() { self.chat_types.remove(0); }
        }
    }

    /// 开始交易（C# `TradeDialog.TradeAccept`）：重置双方交易栏/金币/锁定状态。
    pub(crate) fn begin_trade(&mut self, partner: String) {
        self.trade_active = true;
        self.trade_partner = partner;
        self.trade_items = vec![None; TRADE_SLOTS];
        self.trade_gold = 0;
        self.trade_locked = false;
        self.guest_items = vec![None; TRADE_SLOTS];
        self.guest_gold = 0;
        self.selected_item = None;
    }

    /// 结束交易（C# `TradeDialog.TradeReset`）：清空双方交易栏/金币/锁定并关闭窗口。
    pub(crate) fn end_trade(&mut self) {
        self.trade_active = false;
        self.trade_partner.clear();
        self.trade_items.clear();
        self.trade_gold = 0;
        self.trade_locked = false;
        self.guest_items.clear();
        self.guest_gold = 0;
    }

    /// 自己交易栏第 `slot` 格物品（越界/未开始交易返回 `None`）。
    pub(crate) fn trade_item(&self, slot: usize) -> Option<UserItemView> {
        self.trade_items.get(slot).cloned().flatten()
    }

    /// 对方交易栏第 `slot` 格物品（越界/未开始交易返回 `None`）。
    pub(crate) fn guest_item(&self, slot: usize) -> Option<UserItemView> {
        self.guest_items.get(slot).cloned().flatten()
    }

    /// 自己交易栏第一个空格下标（满了返回 `None`）。
    pub(crate) fn first_free_trade_slot(&self) -> Option<usize> {
        (0..TRADE_SLOTS).find(|&i| self.trade_item(i).is_none())
    }
}

#[derive(Clone, Debug)]
struct NpcDialog { object_id: u32, lines: Vec<String> }

#[derive(Clone, Debug)]
struct DialogPart { text: String, key: Option<String> }

#[derive(Clone)]
struct MonsterView {
    name: String, x: i32, y: i32, hp: i32, max_hp: i32, buffs: Vec<u8>,
    /// 服务端下发的怪物定义里的等级（用于名字旁的 Lv 标记）；0 表示定义尚未到达。
    level: u16,
    /// C# `BaseImage`：怪物外观号（决定 `Data/Monster/*.Lib` 或 Gate/Siege/Pet/Dragon 图库）。
    image: u16,
    /// 原版数据库 AI：6/57/58/113 为中立城镇守卫（不可攻击、无血条、天蓝色名字）。
    ai: u8,
    /// 怪物稀有度（0 普通 / 1 罕见 / 2 稀有 / 3 精英；对应 C# `MonsterType`）。
    rarity: u8,
    direction: u8,
    /// C# `S.ObjectMonster.ExtraByte`：GrandFoxSpirit/HellLord 等特殊怪物的阶段。
    stage: u8,
    dead: bool,
    /// 当前动作（C# `MirAction`）与开始时间：攻击/受击/行走播完自动回到 Standing。
    action: u8,
    action_at: Instant,
    /// 站立动画的随机相位（C# `MonsterObject.Load` 中 `FrameIndex = Random.Next(Frame.Count)`）。
    stand_phase_ms: u64,
    /// 行走/奔跑插值的起点格（收到 `ObjectWalk`/`ObjectRun` 前的位置）。
    move_from: (i32, i32),
}

#[derive(Clone)]
struct NpcView { name: String, x: i32, y: i32, image: u16, direction: u8 }

/// 怪物死亡后的尸体：播完 Die 帧后停在最后一帧 / Dead 帧，超时移除。
#[derive(Clone)]
struct CorpseView { image: u16, x: i32, y: i32, direction: u8, stage: u8, died_at: Instant }

struct DamageEffect { x: i32, y: i32, text: String, at: Instant }

/// 玩家的一次性动作状态：动作类型、开始时间、动作起始格（行走/奔跑从该格滑到当前格）。
#[derive(Clone, Copy, Debug)]
struct AnimState { action: u8, at: Instant, from: (i32, i32) }

/// 玩家纸娃娃外观：职业/性别/发型 + 衣服/武器 Shape 与特效（C# `PlayerObject` 的
/// `Class/Gender/Hair/Armour/Weapon/WeaponEffect/WingEffect`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PlayerLooks {
    class_id: u8,
    gender: u8,
    hair: u8,
    weapon: i16,
    weapon_effect: i16,
    armour: i16,
    wing_effect: u8,
}

impl Default for PlayerLooks {
    fn default() -> Self {
        Self {
            class_id: 0, gender: 0, hair: 0,
            weapon: -1, weapon_effect: 0, armour: 0, wing_effect: 0,
        }
    }
}

#[derive(Clone)]
struct OtherPlayer {
    name: String, x: i32, y: i32, direction: u8,
    looks: PlayerLooks,
    action: u8, action_at: Instant, move_from: (i32, i32), dead: bool,
}

impl Default for OtherPlayer {
    fn default() -> Self {
        Self {
            name: String::new(), x: 0, y: 0, direction: 0, looks: PlayerLooks::default(),
            action: ACT_STANDING, action_at: Instant::now(), move_from: (0, 0), dead: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InputFocus {
    LoginAccount, LoginPassword, RegAccount, RegPassword, RegConfirm, NewName, Chat, InputBox, None,
}

/// 通用输入框（原版 `MirInputBox`）的用途，决定回车后发送哪个协议包。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum InputAction {
    AddFriend,
    BlockFriend,
    AddMemo(i32),
    AddMember,
    DelMember,
    AddMentor,
    GuildName,
    EditNotice,
    BigMapSearch,
    /// 纵切扩展的求婚输入（原 C# 由当前选中目标决定，弹输入框更易用）。
    MarriageRequest,
    /// 邮件：先输入收件人，再输入正文（正文动作携带收件人）。
    MailRecipient,
    MailBody(String),
    /// 交易：点击自己交易窗口的金币标签后输入要放入的金币数（`C.TradeGold`）。
    TradeGold,
}

#[derive(Clone, Debug)]
struct InputBoxState {
    title: String,
    value: String,
    action: InputAction,
}

/// 通用确认框（原版 `MirMessageBox`）用途。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ConfirmAction {
    RemoveFriend(i32),
    CancelMentor,
    Divorce,
    GroupInvite(bool),
    /// 大地图传送到 NPC（携带 NPC 的 object_id）。
    TeleportToNpc(u32),
    /// 大地图右键坐标传送确认（对应 C# `C.TeleportTo`）。
    TeleportToCoord(i32, i32),
    MarriageInvite,
    DivorceInvite,
    MentorInvite,
    DeleteMail(u64),
    CollectParcel(u64),
    /// 收到交易邀请（`S.TradeRequest`）：Yes 回 `C.TradeReply{AcceptInvite=true}`。
    TradeInvite,
}

#[derive(Clone, Debug)]
struct ConfirmState {
    text: String,
    action: ConfirmAction,
}

struct Button {
    x: i32, y: i32, w: i32, h: i32, label: String,
}

impl Button {
    fn new(x: i32, y: i32, w: i32, h: i32, label: &str) -> Self {
        Self { x, y, w, h, label: label.to_string() }
    }
    fn hit(&self, px: f32, py: f32) -> bool {
        px >= self.x as f32 && px <= (self.x + self.w) as f32
            && py >= self.y as f32 && py <= (self.y + self.h) as f32
    }
}

struct App {
    host: String,
    port: u16,
    /// 客户端资源根目录（`dist/client`），音效从 `<root>/Sound` 读取。
    resource_root: PathBuf,
    maps_dir: PathBuf,
    account: String,
    password: String,
    nonce: String,
    reg_account: String,
    reg_password: String,
    reg_confirm: String,
    status: String,
    screen: Screen,
    characters: Vec<SelectInfo>,
    selected: Option<i32>,
    new_name: String,
    gender: u8,
    class_id: u8,
    chat_input: String,
    show_bag: bool,
    /// 背包当前页（0 第一页 6..45，1 第二页 46..85）。
    game_inventory_page: usize,
    /// 人物面板（原版 `CharacterDialog`）：关闭/打开 + 当前页（0 人物/1 属性/2 状态/3 技能）。
    show_character: bool,
    char_page: u8,
    char_start: usize,
    /// 聊天框档位（原版 `ChatDialog.WindowSize` 0/1/2）与当前顶部行号。
    chat_size: usize,
    chat_start: usize,
    chat_filter: usize,
    /// 原版腰带栏（默认显示）及翻转状态。
    show_belt: bool,
    belt_flipped: bool,
    show_buffs_expanded: bool,
    /// 小地图折叠态（原版 MiniMapDialog `_bigMode=false`，帧 2091）。
    minimap_small: bool,
    /// 装备持久面板（原版 CharacterDuraPanel）显示状态。
    show_dura: bool,
    /// 聊天设置对话框（原版 ChatOptionDialog）及其页签/过滤开关/透明模式。
    show_chat_options: bool,
    chat_options_tab: u8,
    /// 过滤开关（true = 隐藏该频道），顺序 Normal/Whisper/Shout/System/Lover/Mentor/Group/Guild。
    chat_filters: [bool; 8],
    transparent_chat: bool,
    /// 原版 OptionDialog（系统设置）与 MenuDialog（主菜单）显示状态。
    show_option: bool,
    show_menu: bool,
    /// 原版 `Settings` 开关：技能模式（true = ~ + F1~F8 触发第二栏，false = Ctrl + F1~F8）、
    /// 技能栏/特效/掉落名字/角色名字/血球文本显示、新移动方式、观察模式。
    skill_mode: bool,
    skill_bar: bool,
    effect: bool,
    drop_view: bool,
    name_view: bool,
    hp_view: bool,
    new_move: bool,
    observe: bool,
    volume: u8,
    music_volume: u8,
    /// 原版 SoundManager 的等效实现（无音频设备时为 None，游戏静音继续）。
    sound: Option<SoundEngine>,
    ui_scale: u16,
    /// `~` 键按住状态（原版 `CMain.Tilde`，仅 tilde 技能模式下生效）。
    tilde_down: bool,
    /// 正在拖动的音量条（0 音效 / 1 音乐）。
    volume_drag: Option<u8>,
    last_click: Option<(Instant, i32, i32)>,
    game: GameState,
    net: Option<NetClient>,
    gfx: Resources,
    focus: InputFocus,
    mouse: (f32, f32),
    mouse_down: bool,
    /// 鼠标左/右键按住状态（左=走，右=跑，8 方向）。
    mouse_left: bool,
    mouse_right: bool,
    /// 按下时命中的是界面/交互实体，松开前不触发按住移动。
    left_ui_block: bool,
    right_ui_block: bool,
    /// 下一次可发送 Walk/Run 的最早时间（按 600ms 单步节奏节流）。
    next_move_at: Instant,
    /// 下一次可发送 Attack 的最早时间（原版 `GameScene.AttackTime` / `AttackSpeed`）。
    next_attack_at: Instant,
    /// 脚步左右脚交替（原版 WalkGroundL/R、RunGroundL/R 交替）。
    footstep_left: bool,
    /// 自动寻路队列（原版 `MapControl.CurrentPath`）：逐格发 Walk/Run，同时用于大地图路径预览。
    auto_path: Vec<(i32, i32)>,
    quit_requested: bool,
    login_frame: usize,
    login_frame_at: Instant,
    /// 登录成功后播放 ChrSel 0~18 的 19 帧开门动画，播完再切入选人界面。
    door_opening: bool,
    select_frame: usize,
    select_frame_at: Instant,
    /// 地图动画帧计数（每 100ms +1，对应 C# `MapControl.AnimationCount`）。
    map_anim: u32,
    map_anim_at: Instant,
    register_open: bool,
    create_open: bool,
    registering: bool,
    // ---- 大地图 / 帮助 / 社交面板（原版 BigMapDialog / HelpDialog / *Dialog）----
    /// 大地图面板及地图记录缓存（key = `MapInfo.MapIndex`）。
    show_big_map: bool,
    big_map_records: HashMap<i32, MapRecordView>,
    big_map_scroll: usize,
    /// 选中的 NPC（记录 `npcs` 下标）。
    big_map_selected: Option<usize>,
    big_map_world: bool,
    big_map_search: String,
    /// 世界地图图标（来自 `S.WorldMapSetupInfo`）与当前查看的目标地图索引。
    world_map_icons: Vec<WorldMapIconView>,
    big_map_target: i32,
    /// 搜索结果先于地图记录到达时暂存待选中的 NPC。
    big_map_pending_npc: Option<u32>,
    /// 鼠标悬停在地图视口上时换算出的地图坐标。
    big_map_hover: Option<(i32, i32)>,
    big_map_teleport_cost: i32,
    show_help: bool,
    help_page: usize,
    show_friend: bool,
    friend_blacklist: bool,
    friend_page: usize,
    friend_selected: Option<i32>,
    friends: Vec<FriendView>,
    show_memo: bool,
    show_group: bool,
    group_members: Vec<String>,
    group_allow: bool,
    show_mentor: bool,
    mentor_name: String,
    mentor_level: u16,
    mentor_online: bool,
    mentee_exp: i64,
    show_relationship: bool,
    lover_name: String,
    lover_date: i64,
    lover_map: String,
    married_days: i16,
    show_guild: bool,
    /// 0 公告 / 1 成员 / 2 状态（原版左页签公告、成员与右页签状态）。
    guild_tab: u8,
    guild_status: GuildStatusView,
    guild_notice: Vec<String>,
    guild_ranks: Vec<GuildRankView>,
    input_box: Option<InputBoxState>,
    confirm_box: Option<ConfirmState>,
    /// 邮件系统（原版 `MailListDialog` / `MailComposeLetterDialog` / `MailRead*Dialog`）。
    show_mail: bool,
    /// 收件箱、选中邮件、当前页（每页 10 封）与邮费。
    mails: Vec<MailView>,
    mail_selected: Option<u64>,
    mail_page: usize,
    mail_cost: u32,
    /// 撰写窗口（收件人已确定时显示）与正在阅读的邮件 id。
    mail_compose_to: String,
    mail_compose_text: String,
    show_mail_compose: bool,
    mail_read: Option<u64>,
    /// 服务端下发数据查看窗口（怪物/物品/刷怪点）：纵切扩展，对应原版数据库浏览体验。
    show_game_data: bool,
    /// 0 怪物 / 1 物品 / 2 刷怪点。
    game_data_tab: u8,
    game_data_page: usize,
}

impl App {
    fn new(host: String, port: u16, resource_dir: PathBuf, maps_dir: PathBuf) -> Self {
        let resource_root = resource_dir.clone();
        let mut gfx = Resources::new(resource_dir);
        let status = match gfx.load_font() {
            Ok(()) => format!("RustCrystal SDL3 客户端 · 服务端 {host}:{port}"),
            Err(e) => format!("字体加载失败：{e}"),
        };
        Self {
            host, port, resource_root, maps_dir,
            account: String::new(), password: String::new(), nonce: String::new(),
            reg_account: String::new(), reg_password: String::new(), reg_confirm: String::new(),
            status, screen: Screen::Login, characters: Vec::new(), selected: None,
            new_name: String::new(), gender: 0, class_id: 0, chat_input: String::new(),
            show_bag: false,
            game_inventory_page: 0,
            show_character: false, char_page: 0, char_start: 0,
            chat_size: 0, chat_start: 0, chat_filter: 0,
            show_belt: true, belt_flipped: false, show_buffs_expanded: false,
            minimap_small: false, show_dura: false,
            show_chat_options: false, chat_options_tab: 0, chat_filters: [false; 8],
            transparent_chat: false,
            show_option: false, show_menu: false,
            skill_mode: false, skill_bar: true, effect: true, drop_view: true,
            name_view: true, hp_view: true, new_move: false, observe: false,
            volume: 100, music_volume: 100, sound: None, ui_scale: 100,
            tilde_down: false, volume_drag: None,
            last_click: None,
            game: GameState::default(), net: None, gfx,
            focus: InputFocus::LoginAccount, mouse: (0.0, 0.0), mouse_down: false,
            mouse_left: false, mouse_right: false,
            left_ui_block: false, right_ui_block: false,
            next_move_at: Instant::now(),
            next_attack_at: Instant::now(),
            footstep_left: false,
            auto_path: Vec::new(),
            quit_requested: false,
            login_frame: 0, login_frame_at: Instant::now(), door_opening: false,
            select_frame: 0, select_frame_at: Instant::now(),
            map_anim: 0, map_anim_at: Instant::now(),
            register_open: false, create_open: false, registering: false,
            show_big_map: false, big_map_records: HashMap::new(), big_map_scroll: 0,
            big_map_selected: None, big_map_world: false, big_map_search: String::new(),
            big_map_hover: None, big_map_teleport_cost: 0,
            world_map_icons: Vec::new(), big_map_target: 0, big_map_pending_npc: None,
            show_help: false, help_page: 0,
            show_friend: false, friend_blacklist: false, friend_page: 0,
            friend_selected: None, friends: Vec::new(), show_memo: false,
            show_group: false, group_members: Vec::new(), group_allow: true,
            show_mentor: false, mentor_name: String::new(), mentor_level: 0,
            mentor_online: false, mentee_exp: 0,
            show_relationship: false, lover_name: String::new(), lover_date: 0,
            lover_map: String::new(), married_days: 0,
            show_guild: false, guild_tab: 0, guild_status: GuildStatusView::default(),
            guild_notice: Vec::new(), guild_ranks: Vec::new(),
            input_box: None, confirm_box: None,
            show_mail: false, mails: Vec::new(), mail_selected: None, mail_page: 0,
            mail_cost: 0, mail_compose_to: String::new(),
            mail_compose_text: String::new(), show_mail_compose: false, mail_read: None,
            show_game_data: false, game_data_tab: 0, game_data_page: 0,
        }
    }

    fn send(&self, message: ClientMessage) {
        if let Some(net) = &self.net { net.send(message); }
    }

    /// 播放一次音效（无音频设备时静默，对应 C# `SoundManager.PlaySound`）。
    fn play_sound(&self, index: i32) {
        if let Some(engine) = &self.sound { engine.play(index); }
    }

    fn apply_map_info(&mut self, info: &MapInfoPacket, x: i32, y: i32, direction: u8) {
        self.auto_path.clear();
        self.game.monsters.clear();
        self.game.npcs.clear();
        self.game.corpses.clear();
        self.game.ground_items.clear();
        self.game.ground_gold.clear();
        self.game.effects.clear();
        self.game.others.clear();
        self.game.target = None;
        self.game.npc_dialog = None;
        self.game.map_title = info.title.clone();
        self.game.map_file = info.file_name.clone();
        self.game.map_index = info.map_index;
        self.game.mini_map = info.mini_map;
        self.game.big_map = info.big_map;
        self.game.map_light = info.light;
        self.game.x = x;
        self.game.y = y;
        self.game.direction = direction;
        let grid = rustcrystal_common::data::load_map_grid(&self.maps_dir, &info.file_name).ok();
        self.game.map_width = grid.as_ref().map(|g| g.width as i32).unwrap_or(0);
        self.game.map_height = grid.as_ref().map(|g| g.height as i32).unwrap_or(0);
        self.game.grid = grid.map(Arc::new);
        self.status = format!("已进入地图「{}」", self.game.map_title);
    }

    fn login(&mut self) {
        if self.door_opening { return; }
        if self.account.trim().is_empty() || self.password.is_empty() {
            self.status = "请输入账号和密码".into();
            return;
        }
        self.registering = false;
        match NetClient::connect(&self.host, self.port) {
            Ok(net) => {
                self.net = Some(net);
                self.status = format!("正在连接 {}:{}…", self.host, self.port);
            }
            Err(e) => self.status = e,
        }
    }

    fn register(&mut self) {
        if self.door_opening { return; }
        if self.reg_account.trim().is_empty() || self.reg_password.is_empty() {
            self.status = "请填写账号和密码".into();
            return;
        }
        if self.reg_password != self.reg_confirm {
            self.status = "两次输入的密码不一致".into();
            return;
        }
        if self.net.is_none() {
            match NetClient::connect(&self.host, self.port) {
                Ok(net) => self.net = Some(net),
                Err(e) => { self.status = e; return; }
            }
        }
        self.registering = true;
        self.send(ClientMessage::NewAccount {
            account: self.reg_account.clone(),
            password: self.reg_password.clone(),
            user_name: String::new(),
        });
        self.status = "正在注册…".into();
    }

    fn handle_event(&mut self, event: Result<ServerMessage, String>) {
        let message = match event {
            Ok(message) => message,
            Err(e) => { self.status = e; self.net = None; return; }
        };
        match message {
            ServerMessage::Connected { nonce } => {
                self.nonce = nonce;
                self.send(ClientMessage::ClientVersion { hash: vec![0x52; 16] });
                self.status = "已连接，正在握手".into();
            }
            ServerMessage::ClientVersion { result } => {
                if result == 1 {
                    let (account, password) = if self.registering {
                        (self.reg_account.clone(), self.reg_password.clone())
                    } else {
                        (self.account.clone(), self.password.clone())
                    };
                    self.send(ClientMessage::Login { account, password, nonce: self.nonce.clone() });
                } else {
                    self.status = "客户端版本不被接受".into();
                }
            }
            ServerMessage::Login { result } => {
                self.status = match result {
                    0 => "登录已被服务端禁用".into(),
                    1 => "账号格式不合法".into(),
                    2 => "密码格式不合法".into(),
                    4 => "账号或密码错误".into(),
                    5 => "需要先修改密码".into(),
                    other => format!("登录失败（结果码 {other}）"),
                };
            }
            ServerMessage::NewAccount { result } => {
                if result == 8 || result == 1 {
                    self.status = "注册成功，正在登录".into();
                    self.account = self.reg_account.clone();
                    self.password = self.reg_password.clone();
                    self.register_open = false;
                    self.send(ClientMessage::ClientVersion { hash: vec![0x52; 16] });
                } else {
                    self.status = format!("注册失败（结果码 {result}）");
                }
            }
            ServerMessage::LoginSuccess { characters } => {
                // 原版登录成功先销毁登录框，再播放 19 帧开门动画，播完才进选人界面。
                self.characters = characters;
                self.selected = self.characters.first().map(|c| c.index);
                self.register_open = false;
                self.focus = InputFocus::None;
                self.login_frame = 0;
                self.login_frame_at = Instant::now();
                self.door_opening = true;
                self.status = format!("登录成功，共 {} 个角色，正在进入…", self.characters.len());
            }
            ServerMessage::NewCharacterSuccess { info } => {
                self.characters.push(info.clone());
                self.selected = Some(info.index);
                self.new_name.clear();
                self.create_open = false;
                self.focus = InputFocus::None;
                self.reset_select_anim();
                self.status = format!("角色 {} 创建成功", info.name);
            }
            ServerMessage::NewCharacter { result } => {
                self.status = format!("创建角色失败（结果码 {result}）");
            }
            ServerMessage::DeleteCharacterSuccess { index } => {
                self.characters.retain(|c| c.index != index);
                self.selected = self.characters.first().map(|c| c.index);
                self.reset_select_anim();
                self.status = "角色已删除".into();
            }
            ServerMessage::StartGame { result, .. } => {
                if result == 4 {
                    self.screen = Screen::Game;
                    self.status = "正在进入地图…".into();
                } else {
                    self.status = format!("进入游戏失败（结果码 {result}）");
                }
            }
            ServerMessage::MapInformation(info) => {
                let (x, y, direction) = (self.game.x, self.game.y, self.game.direction);
                self.apply_map_info(&info, x, y, direction);
                // 进图后请求服务端下发它读取的怪物/物品定义与本图刷怪点。
                self.send(ClientMessage::RequestGameData { map_file: info.file_name.clone() });
            }
            ServerMessage::MapChanged { info, x, y, direction } => {
                self.apply_map_info(&info, x, y, direction);
                self.game.push_chat(format!("传送到地图「{}」", info.title), 3);
                // 换图后刷新本图刷怪点（定义已缓存，仍全量下发便于重载后自愈）。
                self.send(ClientMessage::RequestGameData { map_file: info.file_name.clone() });
            }
            ServerMessage::UserInformation(info) => {
                self.game.object_id = info.object_id;
                self.game.name = info.name;
                self.game.level = info.level;
                self.game.class_id = info.class_id;
                self.game.gender = info.gender;
                self.game.hair = info.hair;
                self.game.hp = info.hp;
                self.game.mp = info.mp;
                self.game.exp = info.experience;
                self.game.x = info.x;
                self.game.y = info.y;
                self.game.direction = info.direction;
                self.game.gold = info.gold;
                self.game.self_anim = None;
            }
            ServerMessage::UserLocation { x, y, direction } => {
                let (ox, oy) = (self.game.x, self.game.y);
                if (ox, oy) != (x, y) {
                    let dist = (x - ox).abs().max((y - oy).abs());
                    // 单步=行走、两格=奔跑（服务端 Run 一次走两格）；更远视为传送/复活归位不播走路。
                    self.game.self_anim = match dist {
                        1 => Some(AnimState { action: ACT_WALKING, at: Instant::now(), from: (ox, oy) }),
                        2 => Some(AnimState { action: ACT_RUNNING, at: Instant::now(), from: (ox, oy) }),
                        _ => None,
                    };
                }
                self.game.x = x; self.game.y = y; self.game.direction = direction;
            }
            ServerMessage::ObjectPlayer(p) => {
                self.game.others.insert(p.object_id, OtherPlayer {
                    name: p.name, x: p.x, y: p.y, direction: p.direction,
                    looks: PlayerLooks {
                        class_id: p.class_id, gender: p.gender, hair: p.hair,
                        weapon: p.weapon, weapon_effect: p.weapon_effect,
                        armour: p.armour, wing_effect: p.wing_effect,
                    },
                    action: ACT_STANDING, action_at: Instant::now(),
                    move_from: (p.x, p.y), dead: false,
                });
            }
            ServerMessage::PlayerUpdate { object_id, weapon, weapon_effect, armour, wing_effect } => {
                if let Some(p) = self.game.others.get_mut(&object_id) {
                    p.looks.weapon = weapon;
                    p.looks.weapon_effect = weapon_effect;
                    p.looks.armour = armour;
                    p.looks.wing_effect = wing_effect;
                }
            }
            ServerMessage::ObjectWalk { object_id, x, y, direction } => {
                if let Some(p) = self.game.others.get_mut(&object_id) {
                    if (p.x, p.y) != (x, y) {
                        p.move_from = (p.x, p.y);
                        p.action = ACT_WALKING;
                        p.action_at = Instant::now();
                    }
                    p.x = x; p.y = y; p.direction = direction;
                }
                if let Some(m) = self.game.monsters.get_mut(&object_id) {
                    // 位置真的变了才播行走动画：从旧格线性滑到新格（C# 步行 OffSetMove 的插值）。
                    if (m.x, m.y) != (x, y) {
                        m.move_from = (m.x, m.y);
                        m.action = ACT_WALKING;
                        m.action_at = Instant::now();
                    }
                    m.x = x; m.y = y; m.direction = direction;
                }
            }
            ServerMessage::ObjectRun { object_id, x, y, direction } => {
                if let Some(p) = self.game.others.get_mut(&object_id) {
                    if (p.x, p.y) != (x, y) {
                        p.move_from = (p.x, p.y);
                        p.action = ACT_RUNNING;
                        p.action_at = Instant::now();
                    }
                    p.x = x; p.y = y; p.direction = direction;
                }
                if let Some(m) = self.game.monsters.get_mut(&object_id) {
                    if (m.x, m.y) != (x, y) {
                        m.move_from = (m.x, m.y);
                        m.action = ACT_RUNNING;
                        m.action_at = Instant::now();
                    }
                    m.x = x; m.y = y; m.direction = direction;
                }
            }
            ServerMessage::ObjectTurn { object_id, direction } => {
                if let Some(p) = self.game.others.get_mut(&object_id) { p.direction = direction; }
                if let Some(m) = self.game.monsters.get_mut(&object_id) { m.direction = direction; }
            }
            ServerMessage::ObjectRemove { object_id } => {
                self.game.others.remove(&object_id);
                self.game.monsters.remove(&object_id);
                self.game.npcs.remove(&object_id);
                self.game.ground_items.remove(&object_id);
                self.game.ground_gold.remove(&object_id);
                if self.game.target == Some(object_id) { self.game.target = None; }
            }
            ServerMessage::Chat { message, chat_type } => {
                // 服务端目前用 0 普通 / 1 系统提示（对应原版 ChatType 0 / 2）。
                let kind = match chat_type { 0 => 0, 1 => 2, other => other };
                self.game.push_chat(message, kind);
                self.on_chat_message();
            }
            ServerMessage::ObjectMonster(m) => {
                let now = Instant::now();
                // 优先用服务端下发并缓存的怪物定义覆盖名字/外观/等级（对应原版 MonsterInfoList 查表）。
                // 实体包里的 name/image 本就来自同一份数据库，这里显式接上本地表，便于重载后自愈。
                let db = self.game.monster_data.values()
                    .find(|d| d.name == m.name)
                    .map(|d| (d.name.clone(), d.image, d.level));
                let (db_name, db_image, db_level) = db.unwrap_or_else(|| (m.name.clone(), m.image, 0));
                let entry = self.game.monsters.entry(m.object_id).or_insert_with(|| MonsterView {
                    name: db_name.clone(), x: m.x, y: m.y,
                    hp: m.hp.max(0), max_hp: m.max_hp.max(1), buffs: Vec::new(),
                    image: db_image, level: db_level, ai: m.ai, rarity: m.rarity,
                    direction: m.direction, stage: m.extra_byte, dead: m.dead,
                    action: if m.dead { ACT_DEAD } else { ACT_STANDING },
                    action_at: now, stand_phase_ms: stand_phase(m.object_id),
                    move_from: (m.x, m.y),
                });
                // 同一 object_id 从死亡状态重生：恢复站立动作，清掉旧的动作计时与满血。
                if entry.dead && !m.dead {
                    entry.action = ACT_STANDING;
                    entry.action_at = now;
                    entry.hp = m.hp.max(0);
                }
                entry.name = db_name; entry.x = m.x; entry.y = m.y;
                entry.image = db_image;
                entry.level = db_level;
                entry.ai = m.ai;
                entry.rarity = m.rarity;
                entry.direction = m.direction;
                entry.dead = m.dead;
                if entry.stage != m.extra_byte {
                    // 阶段变化会切换固定帧表（GreatFoxSpirit/HellLord），从新阶段首帧重播。
                    entry.stage = m.extra_byte;
                    entry.action_at = now;
                }
                entry.buffs = m.buffs;
                // 实体包每次都带真实血量（进图满血、复活满血），以此为准刷新血条。
                if m.max_hp > 0 {
                    entry.max_hp = m.max_hp;
                    entry.hp = m.hp.max(0).min(m.max_hp);
                }
            }
            ServerMessage::ObjectNpc(n) => {
                self.game.npcs.insert(n.object_id, NpcView {
                    name: n.name, x: n.x, y: n.y, image: n.image, direction: n.direction,
                });
            }
            ServerMessage::ObjectRangeAttack { object_id, direction, .. } => {
                // 远程攻击动画：弓手举弓朝向目标，伤害/血条由 ObjectStruck 与 ObjectHealth 同步。
                if let Some(m) = self.game.monsters.get_mut(&object_id) {
                    m.direction = direction;
                    if !m.dead { m.action = ACT_ATTACK_RANGE1; m.action_at = Instant::now(); }
                } else if let Some(p) = self.game.others.get_mut(&object_id) {
                    p.direction = direction;
                    if !p.dead { p.action = ACT_ATTACK_RANGE1; p.action_at = Instant::now(); }
                }
                if object_id == self.game.object_id {
                    self.game.direction = direction;
                    self.game.self_anim = Some(AnimState {
                        action: ACT_ATTACK_RANGE1, at: Instant::now(), from: (self.game.x, self.game.y),
                    });
                }
            }
            ServerMessage::ObjectAttack { object_id, x, y, direction, .. } => {
                if let Some(m) = self.game.monsters.get_mut(&object_id) {
                    m.x = x; m.y = y; m.direction = direction;
                    m.move_from = (x, y);
                    if !m.dead {
                        m.action = ACT_ATTACK1;
                        m.action_at = Instant::now();
                    }
                } else if let Some(p) = self.game.others.get_mut(&object_id) {
                    p.x = x; p.y = y; p.direction = direction;
                    p.move_from = (x, y);
                    if !p.dead {
                        p.action = ACT_ATTACK1;
                        p.action_at = Instant::now();
                    }
                }
                if object_id == self.game.object_id {
                    self.game.direction = direction;
                    self.game.self_anim = Some(AnimState {
                        action: ACT_ATTACK1, at: Instant::now(), from: (self.game.x, self.game.y),
                    });
                }
            }
            ServerMessage::ObjectStruck { object_id, x, y, direction, .. } => {
                if let Some(m) = self.game.monsters.get_mut(&object_id) {
                    m.x = x; m.y = y; m.direction = direction;
                    m.move_from = (x, y);
                    if !m.dead {
                        m.action = ACT_STRUCK;
                        m.action_at = Instant::now();
                    }
                } else if let Some(p) = self.game.others.get_mut(&object_id) {
                    p.x = x; p.y = y; p.direction = direction;
                    p.move_from = (x, y);
                    if !p.dead {
                        p.action = ACT_STRUCK;
                        p.action_at = Instant::now();
                    }
                }
                if object_id == self.game.object_id {
                    self.game.self_anim = Some(AnimState {
                        action: ACT_STRUCK, at: Instant::now(), from: (self.game.x, self.game.y),
                    });
                }
            }
            ServerMessage::Struck { .. } => {
                // 原版玩家受击：男/女角色的 Flinch（10138 / 10139）。
                let flinch = if self.game.gender == 1 { 10139 } else { 10138 };
                self.play_sound(flinch);
            }
            ServerMessage::DamageIndicator { damage, kind, object_id } => {
                let label = if kind == 1 { "MISS".to_string() } else { format!("-{damage}") };
                if let Some(monster) = self.game.monsters.get_mut(&object_id) {
                    monster.hp -= damage;
                    self.game.effects.push(DamageEffect {
                        x: monster.x, y: monster.y, text: label, at: Instant::now(),
                    });
                } else if object_id == self.game.object_id {
                    self.game.hp -= damage;
                    self.game.effects.push(DamageEffect {
                        x: self.game.x, y: self.game.y, text: label, at: Instant::now(),
                    });
                }
                if self.game.effects.len() > 40 { self.game.effects.remove(0); }
            }
            ServerMessage::HealthChanged { hp, mp } => { self.game.hp = hp; self.game.mp = mp; }
            ServerMessage::ObjectHealth { object_id, percent, .. } => {
                // 原版 `S.ObjectHealth`：按百分比刷新怪物血条（服务端攻击命中的存活怪）。
                if let Some(monster) = self.game.monsters.get_mut(&object_id) {
                    monster.hp = (monster.max_hp * percent as i32 / 100).max(0);
                }
            }
            ServerMessage::PlaySound { sound } => {
                // 服务端触发音效（NPC 脚本 / 等级提升等，对应 C# `S.PlaySound`）。
                if let Some(engine) = &self.sound { engine.play(sound); }
            }
            ServerMessage::Death { .. } => {
                self.game.push_chat("你阵亡了，已在出生点复活".into(), 2);
                let die = if self.game.gender == 1 { 10145 } else { 10144 };
                if let Some(engine) = &self.sound { engine.play(die); }
            }
            ServerMessage::ObjectDied { object_id, x, y, direction, .. } => {
                // 服务端紧接着会发 ObjectRemove；这里先把怪物转成播放死亡动画的尸体。
                if let Some(m) = self.game.monsters.remove(&object_id) {
                    self.game.corpses.push(CorpseView {
                        image: m.image, x, y, direction, stage: m.stage, died_at: Instant::now(),
                    });
                }
                self.game.npcs.remove(&object_id);
                self.game.others.remove(&object_id);
                if self.game.target == Some(object_id) { self.game.target = None; }
            }
            ServerMessage::GainExperience { amount } => {
                self.game.exp += amount as i64;
                self.game.push_chat(format!("获得 {amount} 点经验"), 3);
            }
            ServerMessage::NpcResponse { lines } => {
                if lines.is_empty() {
                    self.game.npc_dialog = None;
                } else {
                    let object_id = self.game.last_npc_object_id.unwrap_or(0);
                    self.game.npc_dialog = Some(NpcDialog { object_id, lines: lines.clone() });
                    for line in lines { self.game.push_chat(line, 0); }
                }
            }
            ServerMessage::NewItemInfo(_) => {}
            ServerMessage::EquippedItem { slot, item } => {
                while self.game.equipment.len() <= slot as usize { self.game.equipment.push(None); }
                self.game.equipment[slot as usize] = Some((slot, item));
            }
            ServerMessage::GainedItem(item) => {
                if let Some(slot) = self.game.inventory.iter_mut()
                    .find(|v| v.item_index == item.item_index && item.count > 1)
                {
                    slot.count = slot.count.max(item.count);
                } else {
                    self.game.inventory.push(item.clone());
                }
                self.play_sound(10118); // ClickItem
            }
            ServerMessage::DeleteItem { unique_id, count } => {
                if let Some(slot) = self.game.inventory.iter_mut().find(|v| v.unique_id == unique_id) {
                    slot.count = slot.count.saturating_sub(count);
                }
                self.game.inventory.retain(|v| v.count > 0);
                if self.game.selected_item == Some(unique_id) { self.game.selected_item = None; }
            }
            ServerMessage::EquipItem { unique_id, to, success, .. } => {
                if success {
                    if let Some(pos) = self.game.inventory.iter().position(|v| v.unique_id == unique_id) {
                        let item = self.game.inventory.remove(pos);
                        while self.game.equipment.len() <= to as usize { self.game.equipment.push(None); }
                        self.game.equipment[to as usize] = Some((to as u8, item));
                        self.game.selected_item = None;
                    }
                } else if let Some(slot_entry) = self.game.equipment.get_mut(to as usize) {
                    if let Some((_, item)) = slot_entry.take() { self.game.inventory.push(item); }
                }
            }
            ServerMessage::RemoveItem { unique_id, to, success, .. } => {
                if success {
                    if let Some(slot_entry) = self.game.equipment.get_mut(to as usize) {
                        if let Some((_, item)) = slot_entry.take() {
                            if item.unique_id == unique_id { self.game.inventory.push(item); }
                        }
                    }
                }
            }
            ServerMessage::RefreshItem { .. } => {}
            ServerMessage::NewMagic(magic) => {
                if !self.game.magics.iter().any(|m| m.spell == magic.spell) {
                    self.game.magics.push(magic);
                }
            }
            ServerMessage::ObjectItem(item) => { self.game.ground_items.insert(item.object_id, item); }
            ServerMessage::ObjectGold { object_id, amount, x, y } => {
                self.game.ground_gold.insert(object_id, (amount, x, y));
            }
            ServerMessage::GainGold { amount, total } => {
                self.game.gold = total;
                self.game.push_chat(format!("拾取金币 {amount}，当前金币 {total}"), 3);
                self.play_sound(10106); // Gold
            }
            ServerMessage::CharacterStats(stats) => {
                self.game.gold = stats.gold;
                self.game.max_hp = stats.max_hp;
                self.game.max_mp = stats.max_mp;
                // C# `UserObject.RefreshStats`：AttackSpeed = 1400 - (攻速*60 + min(370, 等级*14))，下限 550。
                let level_bonus = (self.game.level as i32 * 14).min(370);
                self.game.attack_speed_ms = (1400 - (stats.attack_speed * 60 + level_bonus))
                    .max(550) as u32;
                self.game.stats = Some(stats);
            }
            ServerMessage::AddBuff(buff) => {
                // C# `S.AddBuff`：`ClientBuff` 带 Buff 类型、剩余毫秒与属性表，只展示在本人面板。
                if buff.object_id == self.game.object_id {
                    let until = if buff.infinite {
                        Instant::now() + Duration::from_secs(3600)
                    } else {
                        Instant::now() + Duration::from_millis(buff.expire_time.max(0) as u64)
                    };
                    self.game.buffs.retain(|(t, _, _)| *t != buff.buff_type);
                    self.game.buffs.push((buff.buff_type, buff_name(buff.buff_type), until));
                }
            }
            ServerMessage::RemoveBuff { buff_type, object_id } => {
                if object_id == self.game.object_id {
                    self.game.buffs.retain(|(t, _, _)| *t != buff_type);
                } else if let Some(monster) = self.game.monsters.get_mut(&object_id) {
                    monster.buffs.retain(|b| *b != buff_type);
                }
            }
            ServerMessage::PauseBuff { .. } => {}
            ServerMessage::ObjectEffect { object_id, effect, .. } => {
                // C# `S.ObjectEffect`：暴击/治疗/魔法盾升降等对象特效（`SpellEffect` 枚举）。
                let text = match effect {
                    3 => "治疗",
                    6 => "魔法盾",
                    7 => "魔法盾消失",
                    11 => "暴击",
                    13 => "元素护盾",
                    14 => "元素护盾消失",
                    _ => "",
                };
                if !text.is_empty() {
                    let (x, y) = if object_id == self.game.object_id {
                        (self.game.x, self.game.y)
                    } else {
                        self.game.monsters.get(&object_id).map(|m| (m.x, m.y))
                            .unwrap_or((self.game.x, self.game.y))
                    };
                    self.game.effects.push(DamageEffect {
                        x, y, text: text.to_string(), at: Instant::now(),
                    });
                }
            }
            ServerMessage::ObjectProjectile { .. } | ServerMessage::ObjectSpell { .. }
            | ServerMessage::SetConcentration { .. } | ServerMessage::SetElemental { .. } => {}
            ServerMessage::Magic { spell, cast, .. } => {
                // C# `S.Magic`：施法者本人的施法结果（方向取本地当前朝向）。
                if cast {
                    let object_id = self.game.object_id;
                    let (x, y, direction) = (self.game.x, self.game.y, self.game.direction);
                    self.game.pending_cast_dedupe = Some((object_id, spell));
                    self.apply_spell_cast(object_id, x, y, direction, spell);
                }
            }
            ServerMessage::MagicCast { spell } => {
                // C# `S.MagicCast` 仅带 Spell；按本人对象播放施法动作。
                let object_id = self.game.object_id;
                let (x, y, direction) = (self.game.x, self.game.y, self.game.direction);
                self.game.pending_cast_dedupe = Some((object_id, spell));
                self.apply_spell_cast(object_id, x, y, direction, spell);
            }
            ServerMessage::ObjectMagic { object_id, x, y, direction, spell, .. } => {
                // C# `GameScene.ObjectMagic`：给对象排队 MirAction.Spell 动作（含自己）。
                if self.game.pending_cast_dedupe.take() != Some((object_id, spell)) {
                    self.apply_spell_cast(object_id, x, y, direction, spell);
                }
            }
            ServerMessage::KeepAlive { time } => { self.send(ClientMessage::KeepAlive { time }); }
            ServerMessage::Disconnect { reason } => {
                self.status = format!("服务端断开连接（原因码 {reason}）");
                self.net = None;
                self.game.end_trade();
                self.screen = Screen::Login;
            }
            // ---- 大地图 ----
            ServerMessage::NewMapInfo { map_index, info } => {
                let pending = self.big_map_pending_npc.take();
                if map_index == self.big_map_target {
                    self.big_map_selected = None;
                    self.big_map_scroll = 0;
                }
                self.big_map_records.insert(map_index, info.clone());
                if let Some(npc_index) = pending {
                    if let Some(idx) = info.npcs.iter().position(|n| n.object_id == npc_index) {
                        self.big_map_selected = Some(idx);
                        self.big_map_scroll = (idx / 18) * 18;
                        self.game.push_chat(format!("找到 NPC：{}", info.npcs[idx].name), 3);
                    }
                }
            }
            ServerMessage::WorldMapSetupInfo { setup, teleport_to_npc_cost } => {
                self.big_map_teleport_cost = teleport_to_npc_cost;
                self.world_map_icons = setup.icons;
                if self.big_map_target <= 0 { self.big_map_target = self.game.map_index; }
            }
            ServerMessage::SearchMapResult { map_index, npc_index } => {
                if map_index < 0 {
                    self.game.push_chat("未找到匹配的地图或 NPC".into(), 3);
                } else {
                    self.big_map_target = map_index;
                    self.big_map_world = false;
                    let cached = self.big_map_records.get(&map_index).cloned();
                    self.request_map_record(map_index);
                    if let Some(info) = cached {
                        if let Some(idx) = info.npcs.iter().position(|n| n.object_id == npc_index) {
                            self.big_map_selected = Some(idx);
                            self.big_map_scroll = (idx / 18) * 18;
                            self.game.push_chat(format!("找到 NPC：{}", info.npcs[idx].name), 3);
                        }
                    } else if npc_index > 0 {
                        self.big_map_pending_npc = Some(npc_index);
                    }
                }
                self.on_chat_message();
            }
            // ---- 好友 / 组队 ----
            ServerMessage::FriendUpdate { friends } => {
                self.friends = friends;
                let max_page = self.friend_max_page();
                if self.friend_page > max_page { self.friend_page = max_page; }
            }
            ServerMessage::SwitchGroup { allow } => {
                self.group_allow = allow;
                if !allow { self.group_members.clear(); }
            }
            ServerMessage::DeleteGroup => self.group_members.clear(),
            ServerMessage::DeleteMember { name } => self.group_members.retain(|n| n != &name),
            ServerMessage::AddMember { name } => {
                if !self.group_members.contains(&name) { self.group_members.push(name); }
            }
            ServerMessage::GroupInvite { name } => {
                self.confirm_box = Some(ConfirmState {
                    text: format!("是否要与「{name}」组队？"),
                    action: ConfirmAction::GroupInvite(true),
                });
            }
            // ---- 婚姻 / 师徒 ----
            ServerMessage::LoverUpdate { name, date, map_name, married_days } => {
                self.lover_name = name;
                self.lover_date = date;
                self.lover_map = map_name;
                self.married_days = married_days;
            }
            ServerMessage::MentorUpdate { name, level, online, mentee_exp } => {
                self.mentor_name = name;
                self.mentor_level = level;
                self.mentor_online = online;
                self.mentee_exp = mentee_exp;
            }
            // ---- 行会 ----
            ServerMessage::GuildStatus(status) => self.guild_status = status,
            ServerMessage::GuildNoticeChange { notice } => self.guild_notice = notice,
            ServerMessage::GuildMemberChange { ranks, .. } => self.guild_ranks = ranks,
            ServerMessage::GuildNameRequest => {
                self.open_input_box("请输入行会名称", "", InputAction::GuildName);
            }
            // ---- 婚姻 / 师徒邀请（原版 GameScene 的 YesNo 确认框）----
            ServerMessage::MarriageRequest { name } => {
                self.confirm_box = Some(ConfirmState {
                    text: format!("「{name}」向你求婚，是否同意？"),
                    action: ConfirmAction::MarriageInvite,
                });
            }
            ServerMessage::DivorceRequest { name } => {
                self.confirm_box = Some(ConfirmState {
                    text: format!("「{name}」申请离婚，是否同意？"),
                    action: ConfirmAction::DivorceInvite,
                });
            }
            ServerMessage::MentorRequest { name, level } => {
                self.confirm_box = Some(ConfirmState {
                    text: format!("{level} 级的「{name}」想拜你为师，是否同意？"),
                    action: ConfirmAction::MentorInvite,
                });
            }
            // ---- 邮件 ----
            ServerMessage::ReceiveMail { mails } => {
                self.mails = mails;
                let max_page = self.mails.len().saturating_sub(1) / 10;
                if self.mail_page > max_page { self.mail_page = max_page; }
                if self.mail_selected.map(|id| !self.mails.iter().any(|m| m.mail_id == id)).unwrap_or(false) {
                    self.mail_selected = None;
                }
            }
            ServerMessage::MailSendRequest => {
                self.show_mail = true;
                self.open_input_box("请输入收件人名称", "", InputAction::MailRecipient);
            }
            ServerMessage::MailSent { result } => {
                if result == 0 {
                    self.show_mail_compose = false;
                    self.mail_compose_text.clear();
                    self.game.push_chat("邮件发送成功".into(), 3);
                } else {
                    self.game.push_chat("邮件发送失败，请检查收件人、金币与附件".into(), 3);
                }
            }
            ServerMessage::ParcelCollected { result } => {
                if result == 0 {
                    self.mail_read = None;
                    self.game.push_chat("附件领取成功".into(), 3);
                } else {
                    self.game.push_chat("附件领取失败或已领取".into(), 3);
                }
            }
            ServerMessage::MailCost { cost } => self.mail_cost = cost,
            // ---- 交易（原版 GameScene.TradeRequest/TradeAccept/TradeGold/TradeItem/...）----
            ServerMessage::TradeRequest { name } => {
                self.confirm_box = Some(ConfirmState {
                    text: format!("「{name}」请求与你交易，是否同意？"),
                    action: ConfirmAction::TradeInvite,
                });
            }
            ServerMessage::TradeAccept { name } => {
                self.game.begin_trade(name);
                self.push_hint("交易开始：先点选背包物品再点交易格放入，右键交易格取回");
            }
            ServerMessage::TradeGold { amount } => {
                self.game.guest_gold = amount;
                self.game.trade_locked = false;
            }
            ServerMessage::TradeItem { trade_items } => {
                let mut slots = trade_items;
                slots.resize(TRADE_SLOTS, None);
                self.game.guest_items = slots;
                self.game.trade_locked = false;
            }
            ServerMessage::TradeConfirm => {
                self.game.end_trade();
            }
            ServerMessage::TradeCancel { unlock } => {
                if unlock {
                    self.game.trade_locked = false;
                } else {
                    let was_active = self.game.trade_active;
                    self.game.end_trade();
                    if was_active { self.push_hint("交易已取消"); }
                }
            }
            ServerMessage::DepositTradeItem { from, to, success } => {
                if success && from >= 0 && (from as usize) < self.game.inventory.len() {
                    let item = self.game.inventory.remove(from as usize);
                    if self.game.trade_items.len() < TRADE_SLOTS {
                        self.game.trade_items.resize(TRADE_SLOTS, None);
                    }
                    if to >= 0 && (to as usize) < TRADE_SLOTS {
                        self.game.trade_items[to as usize] = Some(item);
                    }
                    self.game.selected_item = None;
                }
            }
            ServerMessage::RetrieveTradeItem { from, to, success } => {
                if success {
                    if self.game.trade_items.len() < TRADE_SLOTS {
                        self.game.trade_items.resize(TRADE_SLOTS, None);
                    }
                    let item = if from >= 0 && (from as usize) < self.game.trade_items.len() {
                        self.game.trade_items[from as usize].take()
                    } else {
                        None
                    };
                    if let Some(item) = item {
                        let pos = if to < 0 { 0 } else { (to as usize).min(self.game.inventory.len()) };
                        self.game.inventory.insert(pos, item);
                    }
                }
            }
            ServerMessage::LoseGold { gold } => {
                self.game.gold = self.game.gold.saturating_sub(gold);
                self.game.trade_gold = self.game.trade_gold.saturating_add(gold);
                self.game.trade_locked = false;
            }
            ServerMessage::GameData(data) => {
                // 服务端下发它读取的怪物/物品定义与当前地图刷怪点；按批次合并进本地表。
                match data.kind {
                    game_data_kind::MONSTERS => {
                        for m in data.monsters {
                            self.game.monster_data.insert(m.id, m);
                        }
                        // 定义可能晚于实体包到达：按名字回填已缓存怪物的外观与等级，
                        // 保证第一波怪物也能立刻用上服务端下发数据。
                        for mv in self.game.monsters.values_mut() {
                            if let Some(d) = self.game.monster_data.values()
                                .find(|d| d.name == mv.name)
                            {
                                mv.image = d.image;
                                mv.level = d.level;
                            }
                        }
                    }
                    game_data_kind::ITEMS => {
                        for i in data.items {
                            self.game.item_data.insert(i.id, i);
                        }
                    }
                    game_data_kind::SPAWNS => {
                        // 首个批次清空旧地图的点，后续批次追加。
                        if data.chunk == 0 { self.game.spawn_points.clear(); }
                        self.game.spawn_points.extend(data.spawns);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// 打开通用输入框并接管文本输入（原版 `MirInputBox`）。
    pub(crate) fn open_input_box(&mut self, title: &str, value: &str, action: InputAction) {
        self.input_box = Some(InputBoxState {
            title: title.to_string(), value: value.to_string(), action,
        });
        self.focus = InputFocus::InputBox;
    }

    /// 打开通用确认框（原版 `MirMessageBox`）。
    pub(crate) fn open_confirm(&mut self, text: &str, action: ConfirmAction) {
        self.confirm_box = Some(ConfirmState { text: text.to_string(), action });
    }

    /// 大地图左键：本地 A* 寻路（原版 `MapControl.CurrentPath`/`AutoPath`）。
    /// 返回是否成功找到路径；目标是当前地图的可走格时才启动。
    pub(crate) fn start_auto_path(&mut self, x: i32, y: i32) -> bool {
        if self.big_map_target > 0 && self.big_map_target != self.game.map_index {
            self.game.push_chat("只能在当前地图自动寻路".into(), 3);
            return false;
        }
        let Some(grid) = self.game.grid.clone() else {
            self.game.push_chat("当前地图没有寻路数据".into(), 3);
            return false;
        };
        match find_path(&grid, (self.game.x, self.game.y), (x, y)) {
            Some(path) => {
                self.auto_path = path;
                self.next_move_at = Instant::now();
                if self.auto_path.is_empty() {
                    self.game.push_chat("已经在这里了".into(), 3);
                } else {
                    self.game.push_chat(format!("寻路到 [{x}, {y}]（{} 步）", self.auto_path.len()), 3);
                }
                !self.auto_path.is_empty()
            }
            None => {
                self.auto_path.clear();
                self.game.push_chat("找不到可通行的路径".into(), 3);
                false
            }
        }
    }

    /// 好友面板按当前页签过滤后的条目数（对应 C# `FriendDialog.MaxPage`）。
    pub(crate) fn friend_list(&self) -> Vec<FriendView> {
        self.friends.iter().filter(|f| f.blocked == self.friend_blacklist).cloned().collect()
    }

    pub(crate) fn friend_max_page(&self) -> usize {
        self.friend_list().len().saturating_sub(1) / 12
    }

    /// 输入框回车：按用途发送对应协议包（同 C# `MirInputBox.OKButton_Click`）。
    pub(crate) fn confirm_input_box(&mut self) {
        let Some(box_state) = self.input_box.clone() else { return };
        let value = box_state.value.trim().to_string();
        self.input_box = None;
        self.focus = InputFocus::None;
        if value.is_empty() { return; }
        match box_state.action {
            InputAction::AddFriend => self.send(ClientMessage::AddFriend { name: value, blocked: false }),
            InputAction::BlockFriend => self.send(ClientMessage::AddFriend { name: value, blocked: true }),
            InputAction::AddMemo(index) => self.send(ClientMessage::AddMemo { index, memo: value }),
            InputAction::AddMember => self.send(ClientMessage::AddMember { name: value }),
            InputAction::DelMember => self.send(ClientMessage::DelMember { name: value }),
            InputAction::AddMentor => self.send(ClientMessage::AddMentor { name: value }),
            InputAction::GuildName => self.send(ClientMessage::GuildNameReturn { name: value }),
            InputAction::EditNotice => {
                let mut notice = self.guild_notice.clone();
                notice.push(value);
                if notice.len() > 40 { notice.remove(0); }
                self.send(ClientMessage::EditGuildNotice { notice });
            }
            InputAction::BigMapSearch => {
                self.big_map_search = value.clone();
                self.send(ClientMessage::SearchMap { text: value });
            }
            InputAction::MarriageRequest => {
                self.send(ClientMessage::MarriageRequest { name: value });
            }
            InputAction::MailRecipient => {
                self.mail_compose_to = value;
                self.mail_compose_text.clear();
                self.show_mail_compose = true;
            }
            InputAction::MailBody(to) => {
                self.mail_compose_to = to;
                self.mail_compose_text = value;
                self.show_mail = true;
                self.show_mail_compose = true;
            }
            InputAction::TradeGold => {
                match value.parse::<u32>() {
                    Ok(amount) if amount > 0 => self.send(ClientMessage::TradeGold { amount }),
                    _ => self.push_hint("请输入有效的金币数量"),
                }
            }
        }
    }

    /// 确认框 Yes：按用途发送对应协议包。
    pub(crate) fn confirm_message_box(&mut self, yes: bool) {
        let Some(state) = self.confirm_box.clone() else { return };
        self.confirm_box = None;
        match state.action {
            ConfirmAction::RemoveFriend(index) => {
                if yes { self.send(ClientMessage::RemoveFriend { index }); }
            }
            ConfirmAction::CancelMentor => {
                if yes { self.send(ClientMessage::CancelMentor); }
            }
            ConfirmAction::Divorce => {
                if yes { self.send(ClientMessage::DivorceRequest); }
            }
            ConfirmAction::GroupInvite(accept) => {
                self.send(ClientMessage::GroupInvite { accept: accept && yes });
            }
            ConfirmAction::TeleportToNpc(object_id) => {
                if yes { self.send(ClientMessage::TeleportToNpc { object_id }); }
            }
            ConfirmAction::TeleportToCoord(x, y) => {
                if yes { self.send(ClientMessage::TeleportTo { x, y }); }
            }
            ConfirmAction::MarriageInvite => {
                self.send(ClientMessage::MarriageReply { accept: yes });
            }
            ConfirmAction::DivorceInvite => {
                self.send(ClientMessage::DivorceReply { accept: yes });
            }
            ConfirmAction::MentorInvite => {
                self.send(ClientMessage::MentorReply { accept: yes });
            }
            ConfirmAction::DeleteMail(mail_id) => {
                if yes { self.send(ClientMessage::DeleteMail { mail_id }); }
            }
            ConfirmAction::CollectParcel(mail_id) => {
                if yes { self.send(ClientMessage::CollectParcel { mail_id }); }
            }
            ConfirmAction::TradeInvite => {
                self.send(ClientMessage::TradeReply { accept: yes });
            }
        }
    }

    /// 打开面板时按原版行为请求服务器数据。
    pub(crate) fn toggle_panel(&mut self, panel: &str) {
        if panel == "bigmap" && !self.show_big_map && self.game.big_map <= 0 {
            self.game.push_chat("当前地图没有大地图".into(), 3);
            return;
        }
        let map_index = self.game.map_index;
        let message = match panel {
            "bigmap" => None, // 由 request_map_record 按需请求（同原版 SetTargetMap）
            "friend" => Some(ClientMessage::RefreshFriends),
            "guild" => Some(ClientMessage::RequestGuildInfo { kind: 0 }),
            "mail" => Some(ClientMessage::MailCost { gold: 0, items_idx: Vec::new(), stamped: true }),
            _ => None,
        };
        let open = match panel {
            "bigmap" => { self.show_big_map = !self.show_big_map; self.show_big_map }
            "help" => { self.show_help = !self.show_help; self.show_help }
            "friend" => { self.show_friend = !self.show_friend; self.show_friend }
            "group" => { self.show_group = !self.show_group; self.show_group }
            "mentor" => { self.show_mentor = !self.show_mentor; self.show_mentor }
            "relationship" => { self.show_relationship = !self.show_relationship; self.show_relationship }
            "guild" => { self.show_guild = !self.show_guild; self.show_guild }
            "mail" => { self.show_mail = !self.show_mail; self.show_mail }
            "gamedata" => { self.show_game_data = !self.show_game_data; self.show_game_data }
            _ => false,
        };
        if open {
            if panel == "bigmap" { self.request_map_record(map_index); }
            if let Some(message) = message { self.send(message); }
        } else if panel == "bigmap" {
            self.input_box = None;
            self.focus = InputFocus::None;
            self.big_map_hover = None;
        }
    }

    /// 请求指定地图的大地图记录（原版 `BigMapDialog.SetTargetMap`）。
    pub(crate) fn request_map_record(&mut self, map_index: i32) {
        if !self.big_map_records.contains_key(&map_index) {
            self.send(ClientMessage::RequestMapInfo { map_index });
        }
    }

    fn pump_network(&mut self) {
        let mut events = Vec::new();
        if let Some(net) = &self.net {
            for _ in 0..128 {
                match net.inbound.try_recv() {
                    Ok(event) => events.push(event),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        events.push(Err("连接线程已退出".into()));
                        break;
                    }
                }
            }
        }
        for event in events { self.handle_event(event); }
    }

    /// 处理一次施法：切换施法动作（C# `MirAction.Spell`）、挂上 Magic 图库特效并播放施法音效。
    fn apply_spell_cast(&mut self, object_id: u32, x: i32, y: i32, direction: u8, spell: u8) {
        let now = Instant::now();
        let direction = direction & 7;
        let mut gender = 0u8;
        if object_id == self.game.object_id {
            self.game.direction = direction;
            self.game.self_anim = Some(AnimState {
                action: ACT_SPELL, at: now, from: (self.game.x, self.game.y),
            });
            gender = self.game.gender;
        } else if let Some(p) = self.game.others.get_mut(&object_id) {
            p.x = x; p.y = y; p.direction = direction; p.move_from = (x, y);
            if !p.dead { p.action = ACT_SPELL; p.action_at = now; }
            gender = p.looks.gender;
        } else if let Some(m) = self.game.monsters.get_mut(&object_id) {
            m.x = x; m.y = y; m.direction = direction; m.move_from = (x, y);
            if !m.dead { m.action = ACT_SPELL; m.action_at = now; }
        }
        for fx in spell_cast_effects(spell, direction) {
            let anchor_id = if fx.anchor == FxAnchor::Caster { object_id } else { 0 };
            self.game.spell_effects.push(SpellFx {
                lib: fx.lib, base: fx.base, count: fx.count,
                duration_ms: fx.duration_ms, delay_ms: fx.delay_ms,
                anchor_id, x, y, at: now,
            });
        }
        if self.game.spell_effects.len() > 64 {
            let drop = self.game.spell_effects.len() - 64;
            self.game.spell_effects.drain(0..drop);
        }
        for sound in spell_cast_sounds(spell, gender) {
            if let Some(engine) = &self.sound { engine.play(sound); }
        }
    }

    fn reset_select_anim(&mut self) {
        self.select_frame = 0;
        self.select_frame_at = Instant::now();
    }

    fn tick_animation(&mut self) {
        self.tick_animation_at(Instant::now());
    }

    fn tick_animation_at(&mut self, now: Instant) {
        // 登录界面平时停在 ChrSel 第 0 帧；只有登录成功后才按 100ms/帧播放开门动画。
        if self.door_opening && now.duration_since(self.login_frame_at) >= Duration::from_millis(100) {
            self.login_frame_at = now;
            if self.login_frame + 1 >= 19 {
                self.login_frame = 18;
                self.door_opening = false;
                self.screen = Screen::Select;
                self.select_frame = 0;
                self.select_frame_at = now;
                self.status = "请选择角色".into();
            } else {
                self.login_frame += 1;
            }
        }
        if self.screen == Screen::Select
            && now.duration_since(self.select_frame_at) >= Duration::from_millis(250)
        {
            self.select_frame = (self.select_frame + 1) % 16;
            self.select_frame_at = now;
        }
        if self.screen == Screen::Game && now.duration_since(self.map_anim_at) >= Duration::from_millis(100) {
            self.map_anim = self.map_anim.wrapping_add(1);
            self.map_anim_at = now;
        }
        self.game.effects.retain(|e| e.at.elapsed() < Duration::from_millis(900));
        self.game.spell_effects.retain(|fx| !fx.expired(now));
        self.game.buffs.retain(|(_, _, until)| *until > now);
        // 尸体：Die 动画 + 停留时间结束后清理（`tick_animation_at` 的 `now` 可注入，便于测试）。
        self.game.corpses.retain(|c| {
            now.saturating_duration_since(c.died_at) < Duration::from_millis(CORPSE_EXTRA_MS + 1200)
        });
    }

    fn focused_text(&mut self) -> Option<&mut String> {
        match self.focus {
            InputFocus::LoginAccount => Some(&mut self.account),
            InputFocus::LoginPassword => Some(&mut self.password),
            InputFocus::RegAccount => Some(&mut self.reg_account),
            InputFocus::RegPassword => Some(&mut self.reg_password),
            InputFocus::RegConfirm => Some(&mut self.reg_confirm),
            InputFocus::NewName => Some(&mut self.new_name),
            InputFocus::Chat => Some(&mut self.chat_input),
            InputFocus::InputBox => self.input_box.as_mut().map(|b| &mut b.value),
            InputFocus::None => None,
        }
    }

    fn on_text(&mut self, text: &str) {
        if let Some(field) = self.focused_text() { field.push_str(text); }
    }

    fn on_key(&mut self, code: Keycode, mods: Mod) {
        if self.door_opening { return; }
        if self.screen == Screen::Game {
            // 原版 `CMain.KeyDown`：~ 键按住标记，用于 tilde 技能模式下触发第二栏。
            if code == Keycode::Grave {
                self.tilde_down = true;
                return;
            }
            // F1..F8 施放技能栏（原版 KeyBindSettings 的 Bar1/Bar2 绑定）：
            // Ctrl 模式（默认）：F1..F8 = 栏 1，Ctrl+F1..F8 = 栏 2；
            // ~ 模式：F1..F8 = 栏 1，~+F1..F8 = 栏 2（Ctrl 不再触发）。
            let f_slot = match code {
                Keycode::F1 => Some(0usize), Keycode::F2 => Some(1), Keycode::F3 => Some(2),
                Keycode::F4 => Some(3), Keycode::F5 => Some(4), Keycode::F6 => Some(5),
                Keycode::F7 => Some(6), Keycode::F8 => Some(7), _ => None,
            };
            if let Some(slot) = f_slot {
                let ctrl = mods.contains(Mod::LCTRLMOD) || mods.contains(Mod::RCTRLMOD);
                if let Some(bar) = self.skill_bar_for_fkey(ctrl) {
                    self.cast_bar_slot(bar, slot);
                }
                return;
            }
            if self.focus == InputFocus::InputBox {
                match code {
                    Keycode::Backspace => { if let Some(b) = &mut self.input_box { b.value.pop(); } }
                    Keycode::Return => self.confirm_input_box(),
                    _ => {}
                }
                return;
            }
            if self.focus == InputFocus::Chat {
                match code {
                    Keycode::Backspace => { self.chat_input.pop(); }
                    Keycode::Return => {
                        if !self.chat_input.is_empty() {
                            let message = std::mem::take(&mut self.chat_input);
                            self.send(ClientMessage::Chat { message });
                        }
                    }
                    _ => {}
                }
                return;
            }
            match code {
                Keycode::B => { self.show_bag = !self.show_bag; return; }
                Keycode::C => { self.toggle_character_page(0); return; }
                Keycode::N => { self.toggle_character_page(3); return; }
                // 原版 Options 默认 F12 / O；R 开关技能栏（GameScene_KeyDown Skillbar）。
                Keycode::F12 | Keycode::O => { self.show_option = !self.show_option; return; }
                Keycode::R => { self.skill_bar = !self.skill_bar; return; }
                // 原版快捷键：H 帮助 / F 好友 / P 组队 / L 婚姻 / G 行会；
                // B 已用于背包（原版为大地图），故大地图用 V，师徒用 T。
                Keycode::H => { self.toggle_panel("help"); return; }
                Keycode::F => { self.toggle_panel("friend"); return; }
                Keycode::P => { self.toggle_panel("group"); return; }
                Keycode::L => { self.toggle_panel("relationship"); return; }
                Keycode::G => { self.toggle_panel("guild"); return; }
                Keycode::T => { self.toggle_panel("mentor"); return; }
                Keycode::V => { self.toggle_panel("bigmap"); return; }
                Keycode::M => { self.toggle_panel("mail"); return; }
                // 纵切扩展：D 打开服务端下发数据查看窗口（怪物/物品/刷怪点）。
                Keycode::D => { self.toggle_panel("gamedata"); return; }
                _ => {}
            }
        }
        match code {
            Keycode::Backspace => { if let Some(field) = self.focused_text() { field.pop(); } }
            Keycode::Return => {
                match self.screen {
                    Screen::Login if self.door_opening => {}
                    Screen::Login if self.register_open => self.register(),
                    Screen::Login => self.login(),
                    Screen::Select if self.create_open && !self.new_name.is_empty() => self.create_character(),
                    Screen::Select if self.create_open => self.focus = InputFocus::NewName,
                    Screen::Select => self.start_game(),
                    Screen::Game if !self.chat_input.is_empty() => {
                        let message = std::mem::take(&mut self.chat_input);
                        self.send(ClientMessage::Chat { message });
                    }
                    _ => {}
                }
            }
            // 空格只在游戏画面生效，避免在输入框里打空格触发攻击。
            Keycode::Space if self.screen == Screen::Game => {
                self.send(ClientMessage::Attack { direction: self.game.direction, spell: 0 });
            }
            Keycode::B if self.screen == Screen::Game => { self.show_bag = !self.show_bag; }
            Keycode::C if self.screen == Screen::Game => { self.toggle_character_page(0); }
            Keycode::N if self.screen == Screen::Game => { self.toggle_character_page(3); }
            Keycode::_1 => self.cast_slot(0),
            Keycode::_2 => self.cast_slot(1),
            Keycode::_3 => self.cast_slot(2),
            Keycode::_4 => self.cast_slot(3),
            Keycode::_5 => self.cast_slot(4),
            Keycode::_6 => self.cast_slot(5),
            Keycode::_7 => self.cast_slot(6),
            Keycode::_8 => self.cast_slot(7),
            _ => {}
        }
    }

    /// 当前攻击射程：弓手装备弓（Shape / ClassWeaponCount == 2）为原版 `Globals.MaxAttackRange`。
    fn attack_range(&self) -> i32 {
        let bow = self.game.class_id == 4
            && self.game.equipment.first().and_then(|slot| slot.as_ref())
                .map(|(_, item)| item.shape / 100 == 2)
                .unwrap_or(false);
        if bow { 9 } else { 1 }
    }

    /// 脚步声（原版按地面材质分 10001..10032，这里以 Ground 组近似），左右脚交替。
    fn play_footstep(&mut self, run: bool) {
        self.footstep_left = !self.footstep_left;
        let base = if run { 10003 } else { 10001 }; // RunGroundL/R / WalkGroundL/R
        self.play_sound(base + if self.footstep_left { 0 } else { 1 });
    }

    /// 近战挥砍音效（C# `MapObject.Attack` 按武器 `Shape / 100` 选 Swing 10050..10056）。
    fn weapon_swing_sound(&self) -> i32 {
        let shape = self.game.equipment.first().and_then(|slot| slot.as_ref())
            .map(|(_, item)| item.shape / 100).unwrap_or(0);
        match shape {
            1 => 10051, // 木剑
            2 => 10052, // 剑
            3 => 10053, // 高级剑
            4 => 10054, // 斧
            5 => 10055, // 锤/棍
            _ => 10050, // 短兵器/空手
        }
    }

    /// 点击怪物：在射程内锁定并立即攻击，超出射程则沿 A* 寻路靠近（原版点怪追击）。
    pub(crate) fn attack_target(&mut self, object_id: u32, mx: i32, my: i32) {
        let (px, py) = (self.game.x, self.game.y);
        let direction = direction_from_cell_delta(mx - px, my - py).unwrap_or(self.game.direction);
        self.game.direction = direction;
        self.game.target = Some(object_id);
        let range = self.attack_range();
        let distance = (mx - px).abs().max((my - py).abs());
        if distance > range {
            if let Some(grid) = self.game.grid.clone() {
                if let Some(mut path) = find_path(&grid, (px, py), (mx, my)) {
                    // 走到射程边缘即可，不要站在怪物格上。
                    for _ in 0..range { path.pop(); }
                    self.auto_path = path;
                }
            }
            return;
        }
        let cooldown = self.attack_cooldown();
        self.next_attack_at = Instant::now() + cooldown;
        if range > 1 {
            self.send(ClientMessage::RangeAttack {
                direction, x: px, y: py, target_id: object_id, target_x: mx, target_y: my,
            });
            self.play_sound(10052); // 弓弦/远程攻击起手
        } else {
            self.send(ClientMessage::Attack { direction, spell: 0 });
            let swing = self.weapon_swing_sound();
            self.play_sound(swing);
        }
    }

    /// 攻击节拍：原版 `AttackTime = CMain.Time + User.AttackSpeed`，远程动作额外 200ms。
    fn attack_cooldown(&self) -> Duration {
        let extra = if self.attack_range() > 1 { 200 } else { 0 };
        let ms = (self.game.attack_speed_ms.max(550) + extra).max(MOVE_STEP_MS as u32);
        Duration::from_millis(ms as u64)
    }

    /// 锁定目标后的连续近战攻击（原版 `GameScene.CheckInput` 中对 `TargetObject` 的持续攻击）：
    /// 目标存活且在 1 格范围内、攻击动作播完、节拍到点时朝目标发 `Attack`。
    /// 玩家开始移动、目标死亡/离开范围时解除锁定。
    fn update_auto_attack(&mut self, now: Instant) {
        if self.screen != Screen::Game { return; }
        if self.focus == InputFocus::Chat || self.game.npc_dialog.is_some() { return; }
        if self.input_box.is_some() || self.confirm_box.is_some() { return; }
        // 手动按住移动或自动寻路会中断锁定攻击（原版鼠标动作停止自动攻击）。
        if !self.auto_path.is_empty()
            || (self.mouse_left && !self.left_ui_block)
            || (self.mouse_right && !self.right_ui_block)
        {
            self.game.target = None;
            return;
        }
        let Some(target_id) = self.game.target else { return };
        let Some(monster) = self.game.monsters.get(&target_id) else {
            self.game.target = None;
            return;
        };
        if monster.dead {
            self.game.target = None;
            return;
        }
        let (mx, my) = (monster.x, monster.y);
        let (px, py) = (self.game.x, self.game.y);
        let range = self.attack_range();
        // 近战 1 格 / 弓手 9 格（切比雪夫距离），超出则放弃目标。
        if (mx - px).abs().max((my - py).abs()) > range {
            self.game.target = None;
            return;
        }
        let Some(direction) = direction_from_cell_delta(mx - px, my - py) else {
            self.game.target = None;
            return;
        };
        if self.self_action_busy(now) || now < self.next_attack_at { return; }
        let cooldown = self.attack_cooldown();
        self.game.direction = direction;
        self.next_attack_at = now + cooldown;
        if range > 1 {
            self.send(ClientMessage::RangeAttack {
                direction, x: px, y: py, target_id, target_x: mx, target_y: my,
            });
            self.play_sound(10052);
        } else {
            self.send(ClientMessage::Attack { direction, spell: 0 });
            let swing = self.weapon_swing_sound();
            self.play_sound(swing);
        }
    }

    /// 鼠标按住移动（原版 `GameScene.CheckInput`）：左键按住走 1 格、右键按住跑 2 格，
    /// 光标相对人物的 8 方向决定朝向；单步间隔 600ms 与行走/奔跑动画对齐。
    /// 自动寻路（原版 `MapControl.AutoPath`）优先：逐格发 Walk，收到 UserLocation 后推进路径。
    fn update_mouse_movement(&mut self, now: Instant) {
        if self.screen != Screen::Game { return; }
        if !self.auto_path.is_empty() {
            // 服务端确认的位置已走到队首则出队；手动按住鼠标会中断寻路。
            let reached = self.auto_path.first()
                .map(|&(x, y)| (self.game.x, self.game.y) == (x, y))
                .unwrap_or(true);
            if reached { self.auto_path.remove(0); }
            if self.mouse_left && !self.left_ui_block || self.mouse_right && !self.right_ui_block {
                self.auto_path.clear();
            } else if !self.self_action_busy(now) && now >= self.next_move_at {
                if let Some(&(tx, ty)) = self.auto_path.first() {
                    if let Some(direction) = direction_from_cell_delta(tx - self.game.x, ty - self.game.y) {
                        self.game.direction = direction;
                        self.next_move_at = now + Duration::from_millis(MOVE_STEP_MS);
                        self.send(ClientMessage::Walk { direction });
                        self.play_footstep(false);
                    } else {
                        self.auto_path.clear();
                    }
                }
            }
            return;
        }
        if self.focus == InputFocus::Chat || self.game.npc_dialog.is_some() { return; }
        if self.mouse_over_ui(self.mouse.0 as i32, self.mouse.1 as i32) { return; }
        let run = if self.mouse_right && !self.right_ui_block {
            true
        } else if self.mouse_left && !self.left_ui_block {
            false
        } else {
            return;
        };
        let Some(direction) = mouse_move_direction(self.mouse) else { return; };
        // 攻击/施法/受击等一次性动作播完前不能移动；行走/奔跑不锁步，
        // 由 next_move_at 的 600ms 节拍在上一段动画末尾发送下一步以保持连续。
        if self.self_action_busy(now) { return; }
        if now >= self.next_move_at {
            self.game.direction = direction;
            self.next_move_at = now + Duration::from_millis(MOVE_STEP_MS);
            self.send(if run {
                ClientMessage::Run { direction }
            } else {
                ClientMessage::Walk { direction }
            });
            self.play_footstep(run);
        } else if !self.self_move_anim_playing(now) && direction != self.game.direction {
            // 静止/被墙挡住时允许原地转向；移动动画期间保持当前朝向，避免滑步时朝向错乱。
            self.game.direction = direction;
            self.send(ClientMessage::Turn { direction });
        }
    }

    /// 自己是否正在播放会锁定移动的一次性动作（攻击、施法、受击等；行走/奔跑不算）。
    fn self_action_busy(&self, now: Instant) -> bool {
        let Some(anim) = self.game.self_anim else { return false; };
        if matches!(anim.action, ACT_WALKING | ACT_RUNNING) { return false; }
        let duration = player_frame_def(anim.action)
            .map(|d| d.count.max(1) as u64 * d.interval.max(1) as u64)
            .unwrap_or(MOVE_STEP_MS);
        now.saturating_duration_since(anim.at).as_millis() < duration as u128
    }

    /// 自己的行走/奔跑动画是否仍在播放中（600ms：6 帧 × 100ms）。
    fn self_move_anim_playing(&self, now: Instant) -> bool {
        let Some(anim) = self.game.self_anim else { return false; };
        matches!(anim.action, ACT_WALKING | ACT_RUNNING)
            && now.saturating_duration_since(anim.at).as_millis() < MOVE_STEP_MS as u128
    }

    /// F1..F8 在当前技能模式与修饰键下对应的技能栏（原版 KeyBindSettings 的
    /// RequireCtrl / RequireTilde 匹配规则）；没有匹配的绑定返回 `None`。
    pub(crate) fn skill_bar_for_fkey(&self, ctrl: bool) -> Option<usize> {
        if self.skill_mode {
            if self.tilde_down {
                Some(1)
            } else if ctrl {
                None
            } else {
                Some(0)
            }
        } else if ctrl {
            Some(1)
        } else {
            Some(0)
        }
    }

    fn cast_slot(&mut self, slot: usize) {
        if self.screen != Screen::Game { return; }
        if let Some(magic) = self.game.magics.get(slot).cloned() {
            self.send(ClientMessage::Magic {
                object_id: self.game.object_id,
                spell: magic.spell, direction: self.game.direction,
                target_id: self.game.target.unwrap_or(0),
                x: 0, y: 0, spell_target_lock: false,
            });
        }
    }

    fn create_character(&mut self) {
        if self.new_name.trim().is_empty() {
            self.status = "请输入角色名".into();
            return;
        }
        self.send(ClientMessage::NewCharacter {
            name: self.new_name.trim().to_string(), gender: self.gender, class_id: self.class_id,
        });
    }

    fn start_game(&mut self) {
        if let Some(index) = self.selected {
            self.send(ClientMessage::StartGame { index });
        } else {
            self.status = "请先选择或创建角色".into();
        }
    }

    /// ESC：按原版顺序逐层关闭最上层窗口；返回 true 表示应当退出游戏。
    pub(crate) fn escape_pressed(&mut self) -> bool {
        if self.door_opening {
            false
        } else if self.screen == Screen::Game {
            if self.input_box.is_some() {
                self.input_box = None;
                self.focus = InputFocus::None;
            } else if self.confirm_box.is_some() {
                self.confirm_box = None;
            } else if self.game.trade_active {
                self.send(ClientMessage::TradeCancel);
                self.game.end_trade();
                self.push_hint("已取消交易");
            } else if self.show_mail_compose {
                self.show_mail_compose = false;
            } else if self.mail_read.is_some() {
                self.mail_read = None;
            } else if self.show_mail {
                self.show_mail = false;
            } else if self.show_big_map {
                self.show_big_map = false;
                self.big_map_hover = None;
            } else if self.show_help {
                self.show_help = false;
            } else if self.show_memo {
                self.show_memo = false;
            } else if self.show_friend {
                self.show_friend = false;
            } else if self.show_group {
                self.show_group = false;
            } else if self.show_mentor {
                self.show_mentor = false;
            } else if self.show_relationship {
                self.show_relationship = false;
            } else if self.show_guild {
                self.show_guild = false;
            } else if self.show_game_data {
                self.show_game_data = false;
            } else if self.game.npc_dialog.is_some() {
                self.game.npc_dialog = None;
            } else if self.show_option {
                self.show_option = false;
                self.volume_drag = None;
            } else if self.show_menu {
                self.show_menu = false;
            } else if self.show_chat_options {
                self.show_chat_options = false;
            } else if self.show_character {
                self.show_character = false;
            } else if self.show_bag {
                self.show_bag = false;
            } else if self.focus == InputFocus::Chat {
                self.focus = InputFocus::None;
            }
            false
        } else if self.register_open {
            self.register_open = false;
            false
        } else if self.create_open {
            self.create_open = false;
            false
        } else {
            true
        }
    }

    fn on_click(&mut self, x: f32, y: f32) {
        match self.screen {
            Screen::Login => self.login_click(x, y),
            Screen::Select => self.select_click(x, y),
            Screen::Game => { self.game_click_btn(x, y, 0, false); }
        }
    }
}

// ---------------------------------------------------------------------------
// 绘制辅助
// ---------------------------------------------------------------------------

impl App {
    fn draw_image(&mut self, canvas: &mut Canvas<Window>, lib: &str, index: usize, x: i32, y: i32, offset: bool) {
        if let Some(texture) = self.gfx.image(lib, index) {
            let (ox, oy) = if offset { self.gfx.image_offset(lib, index) } else { (0, 0) };
            let query = texture.query();
            let _ = canvas.copy(texture.as_ref(), None, Rect::new(
                x + ox as i32, y + oy as i32, query.width, query.height,
            ));
        }
    }

    /// 以 Add 混合叠加（对应 C# 的 DrawBlend），用于法师光效等发光图层。
    fn draw_image_add(&mut self, canvas: &mut Canvas<Window>, lib: &str, index: usize,
                      x: i32, y: i32, offset: bool) {
        if let Some(texture) = self.gfx.image_add(lib, index) {
            let (ox, oy) = if offset { self.gfx.image_offset(lib, index) } else { (0, 0) };
            let query = texture.query();
            let _ = canvas.copy(texture.as_ref(), None, Rect::new(
                x + ox as i32, y + oy as i32, query.width, query.height,
            ));
        }
    }

    fn draw_text(&mut self, canvas: &mut Canvas<Window>, text: &str, x: i32, y: i32, size: u16, color: Color) {
        if let Some((texture, w, h)) = self.gfx.text(text, size, color) {
            let _ = canvas.copy(texture.as_ref(), None, Rect::new(x, y, w, h));
        }
    }

    fn draw_button(&mut self, canvas: &mut Canvas<Window>, b: &Button, enabled: bool) {
        let hover = b.hit(self.mouse.0, self.mouse.1);
        let (fill, border) = if !enabled {
            (Color::RGB(48, 48, 48), Color::RGB(80, 80, 80))
        } else if hover {
            (Color::RGB(84, 62, 30), Color::RGB(214, 172, 92))
        } else {
            (Color::RGB(48, 40, 28), Color::RGB(150, 118, 64))
        };
        canvas.set_draw_color(fill);
        let _ = canvas.fill_rect(Rect::new(b.x, b.y, b.w as u32, b.h as u32));
        canvas.set_draw_color(border);
        let _ = canvas.draw_rect(Rect::new(b.x, b.y, b.w as u32, b.h as u32));
        let tw = b.label.chars().count() as i32 * 11;
        self.draw_text(canvas, &b.label, b.x + (b.w - tw).max(4) / 2, b.y + 5, 16, Color::RGB(240, 224, 184));
    }

    fn draw_input(&mut self, canvas: &mut Canvas<Window>, x: i32, y: i32, w: i32, h: i32,
                  text: &str, password: bool, focused: bool) {
        canvas.set_draw_color(if focused { Color::RGB(220, 190, 110) } else { Color::RGB(96, 90, 76) });
        let _ = canvas.draw_rect(Rect::new(x, y, w as u32, h as u32));
        canvas.set_draw_color(Color::RGB(24, 22, 20));
        let _ = canvas.fill_rect(Rect::new(x + 1, y + 1, (w - 2) as u32, (h - 2) as u32));
        let shown = if password { "*".repeat(text.chars().count()) } else { text.to_string() };
        self.draw_text(canvas, &shown, x + 4, y + 3, 16, Color::RGB(226, 222, 204));
    }

    /// 用原版图库帧绘制按钮，帧号顺序为 normal / hover / pressed。
    fn draw_lib_button(&mut self, canvas: &mut Canvas<Window>, lib: &str,
                       normal: usize, hover: usize, pressed: usize,
                       x: i32, y: i32, w: i32, h: i32, enabled: bool) {
        let hit = Rect::new(x, y, w as u32, h as u32)
            .contains((self.mouse.0 as i32, self.mouse.1 as i32));
        let index = if !enabled { normal }
            else if self.mouse_down && hit { pressed }
            else if hit { hover }
            else { normal };
        self.draw_image(canvas, lib, index, x, y, false);
    }

    /// 可选中按钮（职业/性别）：选中态使用与悬停相同的原版高亮帧，而不是叠加半透明色块。
    fn draw_lib_toggle(&mut self, canvas: &mut Canvas<Window>, lib: &str,
                       normal: usize, hover: usize, pressed: usize,
                       x: i32, y: i32, w: i32, h: i32, enabled: bool, selected: bool) {
        let hit = Rect::new(x, y, w as u32, h as u32)
            .contains((self.mouse.0 as i32, self.mouse.1 as i32));
        let index = if !enabled { normal }
            else if self.mouse_down && hit { pressed }
            else if hit || selected { hover }
            else { normal };
        self.draw_image(canvas, lib, index, x, y, false);
    }

    fn draw_panel(canvas: &mut Canvas<Window>, x: i32, y: i32, w: i32, h: i32) {
        canvas.set_draw_color(Color::RGBA(24, 22, 20, 236));
        let _ = canvas.fill_rect(Rect::new(x, y, w as u32, h as u32));
        canvas.set_draw_color(Color::RGB(172, 138, 78));
        let _ = canvas.draw_rect(Rect::new(x, y, w as u32, h as u32));
    }

    fn draw_login(&mut self, canvas: &mut Canvas<Window>) {
        // 登录界面静止在 ChrSel 第 0 帧背景；登录成功后单独播放 0~18 帧开门动画。
        let frame = if self.door_opening { self.login_frame } else { 0 };
        self.draw_image(canvas, "ChrSel", frame, 0, 0, false);
        if self.door_opening {
            canvas.present();
            return;
        }

        if !self.register_open {
            let (px, py) = LOGIN_PANEL;
            self.draw_image(canvas, "Prguse", 1084, px, py, false);
            self.draw_image(canvas, "Title", 30, px + 98, py + 12, false);
            self.draw_image(canvas, "Title", 31, px + 52, py + 83, false);
            self.draw_image(canvas, "Title", 32, px + 43, py + 105, false);

            self.draw_input(canvas, px + 85, py + 85, 136, 18, &self.account.clone(), false,
                self.focus == InputFocus::LoginAccount);
            self.draw_input(canvas, px + 85, py + 108, 136, 18, &self.password.clone(), true,
                self.focus == InputFocus::LoginPassword);

            let ready = !self.account.trim().is_empty() && !self.password.is_empty();
            self.draw_lib_button(canvas, "Title", 320, 321, 322,
                px + 227, py + 81, 48, 45, ready);
            self.draw_lib_button(canvas, "Title", 323, 324, 325,
                px + 60, py + 163, 100, 25, true);
            self.draw_lib_button(canvas, "Title", 326, 327, 328,
                px + 166, py + 163, 100, 25, true);
            self.draw_lib_button(canvas, "Title", 332, 333, 334,
                px + 60, py + 189, 100, 25, true);
            self.draw_lib_button(canvas, "Title", 329, 330, 331,
                px + 166, py + 189, 100, 25, true);
        } else {
            let (dx, dy) = REGISTER_DIALOG;
            self.draw_image(canvas, "Prguse", 63, dx, dy, false);
            // 面板自带 ACCOUNT (ID) / PASSWORD / CONFIRM 标签，这里不再叠画中文标签以免压字。
            self.draw_input(canvas, dx + 226, dy + 103, 136, 18, &self.reg_account.clone(), false,
                self.focus == InputFocus::RegAccount);
            self.draw_input(canvas, dx + 226, dy + 129, 136, 18, &self.reg_password.clone(), true,
                self.focus == InputFocus::RegPassword);
            self.draw_input(canvas, dx + 226, dy + 155, 136, 18, &self.reg_confirm.clone(), true,
                self.focus == InputFocus::RegConfirm);
            self.draw_lib_button(canvas, "Title", 200, 201, 202,
                dx + 135, dy + 425, 76, 25, true);
            self.draw_lib_button(canvas, "Title", 203, 204, 205,
                dx + 409, dy + 425, 76, 25, true);
        }

        let bar_y = SCREEN_H as i32 - 28;
        Self::draw_panel(canvas, 0, bar_y, SCREEN_W as i32, 28);
        self.draw_text(canvas, &self.status.clone(), 12, bar_y + 6, 15, Color::RGB(240, 206, 128));
        self.draw_text(canvas, "RustCrystal SDL3 · 1.0", SCREEN_W as i32 - 190, bar_y + 6, 13,
            Color::RGB(150, 142, 122));
        canvas.present();
    }

    fn draw_select(&mut self, canvas: &mut Canvas<Window>) {
        self.draw_image(canvas, "Prguse", 65, 0, 0, false);
        self.draw_image(canvas, "Title", 40, 468, 20, false);
        // 服务器名标签（原版 ServerLabel，水平居中于 155x17 区域）。
        self.draw_text(canvas, "热血传奇", 485, 62, 17, Color::RGB(232, 210, 160));
        // 状态提示框放在顶部“热血传奇”名称下方居中（原版选人界面底部无状态条，底部留给 5 个按钮）。
        let (sx, sy, sw, sh) = (412, 90, 200, 24);
        Self::draw_panel(canvas, sx, sy, sw, sh);
        let status: String = {
            let mut s: String = self.status.chars().take(13).collect();
            if self.status.chars().count() > 13 { s.push('…'); }
            s
        };
        let tw = status.chars().count() as i32 * 14;
        self.draw_text(canvas, &status, sx + (sw - tw).max(4) / 2, sy + 5, 14,
            Color::RGB(240, 206, 128));

        let entries: Vec<_> = self.characters.iter().take(4).cloned().collect();
        for (i, info) in entries.iter().enumerate() {
            let y = 194 + i as i32 * 104;
            let selected = self.selected == Some(info.index);
            let frame = 660 + info.class_id as usize + if selected { 5 } else { 0 };
            self.draw_image(canvas, "Title", frame, 637, y, false);
            self.draw_text(canvas, &info.name, 744, y + 9, 14, Color::RGB(244, 230, 200));
            self.draw_text(canvas, &info.level.to_string(), 744, y + 28, 13,
                Color::RGB(214, 200, 168));
            self.draw_text(canvas, class_name(info.class_id), 815, y + 28, 13,
                Color::RGB(214, 200, 168));
        }

        // 空角色槽位显示 Prguse 44 占位底板（与原版 CharacterButton.Update(null) 一致）。
        for i in entries.len()..4 {
            self.draw_image(canvas, "Prguse", 44, 637, 194 + i as i32 * 104, false);
        }

        if let Some(info) = entries.iter().find(|c| Some(c.index) == self.selected) {
            let base = select_anim_index(info.class_id, info.gender);
            let frame = base + self.select_frame;
            self.draw_image(canvas, "ChrSel", frame, 260, 420, true);
            self.draw_image_add(canvas, "ChrSel", frame + 560, 260, 420, true);
            let last = if info.last_access > 0 { "已记录" } else { "从未登录" };
            self.draw_text(canvas, "上次登录", 200, 609, 14, Color::RGB(204, 190, 160));
            self.draw_text(canvas, last, 265, 609, 14, Color::RGB(232, 216, 184));
        }

        let xpoints = (SCREEN_W as i32 - 200) / 5;
        let bx = |p: i32| 100 + xpoints * p - xpoints / 2 - 50;
        let by = SCREEN_H as i32 - 32;
        let has_char = self.selected.is_some();
        self.draw_lib_button(canvas, "Title", 340, 341, 342, bx(1), by, 100, 25, has_char);
        self.draw_lib_button(canvas, "Title", 343, 344, 345, bx(2), by, 100, 25,
            self.characters.len() < 4);
        self.draw_lib_button(canvas, "Title", 346, 347, 348, bx(3), by, 100, 25, has_char);
        self.draw_lib_button(canvas, "Title", 349, 350, 351, bx(4), by, 100, 25, true);
        self.draw_lib_button(canvas, "Title", 352, 353, 354, bx(5), by, 100, 25, true);

        if self.create_open {
            let (dx, dy) = CREATE_DIALOG;
            self.draw_image(canvas, "Prguse", 73, dx, dy, false);
            self.draw_image(canvas, "Title", 20, dx + 206, dy + 11, false);
            let base = select_anim_index(self.class_id, self.gender);
            let frame = base + self.select_frame;
            self.draw_image(canvas, "ChrSel", frame, dx + 120, dy + 250, true);
            if self.class_id == 1 {
                // 法师双手带黄色光效，原版在创建对话里只给法师叠 DrawBlend(Index+560)。
                self.draw_image_add(canvas, "ChrSel", frame + 560, dx + 120, dy + 250, true);
            }

            self.draw_input(canvas, dx + 325, dy + 268, 240, 20, &self.new_name.clone(), false,
                self.focus == InputFocus::NewName);

            let class_normals = [2426usize, 2429, 2432, 2435, 2438];
            for (i, normal) in class_normals.iter().enumerate() {
                let active = self.class_id as usize == i;
                let x = dx + 323 + i as i32 * 50;
                self.draw_lib_toggle(canvas, "Prguse", *normal, normal + 1, normal + 2,
                    x, dy + 296, 44, 42, true, active);
            }
            let gender_normals = [2420usize, 2423];
            for (i, normal) in gender_normals.iter().enumerate() {
                let active = self.gender as usize == i;
                let x = dx + 323 + i as i32 * 50;
                self.draw_lib_toggle(canvas, "Prguse", *normal, normal + 1, normal + 2,
                    x, dy + 343, 44, 42, true, active);
            }
            // 职业说明位于右上说明框内（原版 MirLabel 位置 279,70，尺寸 278x170）。
            self.draw_text(canvas, class_description(self.class_id), dx + 280, dy + 76, 14,
                Color::RGB(206, 194, 166));

            self.draw_lib_button(canvas, "Title", 360, 361, 362,
                dx + 160, dy + 425, 60, 25, !self.new_name.trim().is_empty());
            self.draw_lib_button(canvas, "Title", 280, 281, 282,
                dx + 425, dy + 425, 60, 25, true);
        }

        canvas.present();
    }

    /// 世界格 → 屏幕上该格地面层左上角（与 C# `MapControl` 的 DrawFloor/DrawObjects 坐标一致）。
    fn world_to_screen(&self, x: i32, y: i32) -> (i32, i32) {
        cell_floor_pos(self.game.x, self.game.y, x, y)
    }

    /// 世界格 → 实体锚点（C# `MapObject.DrawLocation`）：比地面层坐标少 `- offX`，因为实体帧自带锚点偏移。
    fn world_to_object_screen(&self, x: i32, y: i32) -> (i32, i32) {
        let (fx, fy) = self.world_to_screen(x, y);
        (fx + cell_view_offset().0, fy)
    }

    /// 自己的纸娃娃外观：职业/性别/发型 + 装备栏武器/衣服的 Shape/Effect
    /// （C# `UserObject.RefreshEquipmentStats`；持久归零的装备不参与外观）。
    fn self_looks(&self) -> PlayerLooks {
        let equipped = |slot: usize| -> Option<&UserItemView> {
            self.game.equipment.get(slot).and_then(|e| e.as_ref()).map(|(_, item)| item)
                .filter(|item| item.current_dura > 0 || item.max_dura == 0)
        };
        let weapon = equipped(0);
        let armour = equipped(1);
        PlayerLooks {
            class_id: self.game.class_id,
            gender: self.game.gender,
            hair: self.game.hair,
            weapon: weapon.map(|i| i.shape as i16).unwrap_or(-1),
            weapon_effect: weapon.map(|i| i.effect as i16).unwrap_or(0),
            armour: armour.map(|i| i.shape as i16).unwrap_or(0),
            wing_effect: armour.map(|i| i.effect.min(255) as u8).unwrap_or(0),
        }
    }

    /// 自己行走/奔跑时的镜头平移（像素）：世界（地面/物件/实体）整体反向平移，
    /// 使人物在移动期间始终固定在屏幕焦点（对应 C# 用 `User.OffSetMove` 平移地面与对象）。
    fn camera_pan(&self, now: Instant) -> (i32, i32) {
        let Some(anim) = self.game.self_anim else { return (0, 0); };
        if !matches!(anim.action, ACT_WALKING | ACT_RUNNING) {
            return (0, 0);
        }
        let (count, interval) = player_frame_def(anim.action)
            .map(|d| (d.count.max(1), d.interval.max(1) as u64))
            .unwrap_or((6, 100));
        let duration = count as u64 * interval;
        let elapsed = now.saturating_duration_since(anim.at).as_millis() as u64;
        if elapsed >= duration {
            return (0, 0);
        }
        let (ox, oy) = move_offset_px(anim.from, (self.game.x, self.game.y), elapsed, count, interval);
        (-ox, -oy)
    }

    /// 取当前视野内所有需要绘制的实体快照，按行（y）排序，供对象层逐行穿插绘制。
    fn snapshot_world_entities(&mut self, now: Instant) -> Vec<WorldEntity> {
        let mut ents = Vec::new();
        for (_, g) in self.game.ground_gold.iter() {
            ents.push(WorldEntity { x: g.1, y: g.2, order: 0,
                marker: WorldMarker::GroundGold { amount: g.0, frame: gfx::gold_item_frame(g.0) } });
        }
        for (_, item) in self.game.ground_items.iter() {
            ents.push(WorldEntity { x: item.x, y: item.y, order: 1,
                marker: WorldMarker::GroundItem { name: item.name.clone(), image: item.image } });
        }
        for (_, npc) in self.game.npcs.iter() {
            ents.push(WorldEntity { x: npc.x, y: npc.y, order: 2,
                marker: WorldMarker::Npc { name: npc.name.clone(), image: npc.image, dir: npc.direction } });
        }
        let target = self.game.target;
        // 完整 RESPAWN 可让单图怪物达到上千只：只对镜头附近 ±24 格做动作状态与图库取帧，
        // 视野外的怪直接跳过，避免每帧为全图怪物解帧拖慢渲染。
        let (cam_x, cam_y) = (self.game.x, self.game.y);
        const VIEW_CULL: i32 = 24;
        for (&id, m) in self.game.monsters.iter() {
            if (m.x - cam_x).abs() > VIEW_CULL || (m.y - cam_y).abs() > VIEW_CULL {
                continue;
            }
            let (action, elapsed_ms, offset) = monster_anim_state(&mut self.gfx, m, now);
            ents.push(WorldEntity { x: m.x, y: m.y, order: 3,
                marker: WorldMarker::Monster {
                    name: m.name.clone(), level: m.level, hp: m.hp, max_hp: m.max_hp,
                    buffs: m.buffs.clone(), targeted: target == Some(id),
                    neutral: is_guard_ai(m.ai), rarity: m.rarity,
                    image: m.image, dir: m.direction, stage: m.stage,
                    phase_ms: m.stand_phase_ms, action, elapsed_ms, offset,
                } });
        }
        for c in self.game.corpses.iter() {
            ents.push(WorldEntity { x: c.x, y: c.y, order: 3,
                marker:             WorldMarker::Corpse {
                    image: c.image, dir: c.direction, stage: c.stage,
                    elapsed_ms: now.saturating_duration_since(c.died_at).as_millis() as u64,
                } });
        }
        for p in self.game.others.values() {
            let (action, elapsed_ms, offset) =
                player_anim_state(p.action, p.action_at, p.move_from, (p.x, p.y), p.dead, now);
            ents.push(WorldEntity { x: p.x, y: p.y, order: 4,
                marker: WorldMarker::Player {
                    name: Some(p.name.clone()), looks: p.looks, dir: p.direction,
                    action, elapsed_ms, offset,
                } });
        }
        let self_anim = self.game.self_anim.unwrap_or(AnimState {
            action: ACT_STANDING, at: now, from: (self.game.x, self.game.y),
        });
        let (action, elapsed_ms, offset) = player_anim_state(self_anim.action, self_anim.at,
            self_anim.from, (self.game.x, self.game.y), false, now);
        ents.push(WorldEntity { x: self.game.x, y: self.game.y, order: 5,
            marker: WorldMarker::Player {
                name: None, looks: self.self_looks(), dir: self.game.direction,
                action, elapsed_ms, offset,
            } });
        for e in self.game.effects.iter() {
            ents.push(WorldEntity { x: e.x, y: e.y, order: 6,
                marker: WorldMarker::Effect { text: e.text.clone() } });
        }
        // 施法特效（Magic / Magic2 / Magic3）：跟随施法者或固定在地图格，Add 混合绘制。
        for fx in self.game.spell_effects.iter() {
            let Some(frame) = fx.current_frame(now) else { continue };
            let (x, y) = if fx.anchor_id == 0 {
                (fx.x, fx.y)
            } else if fx.anchor_id == self.game.object_id {
                (self.game.x, self.game.y)
            } else if let Some(m) = self.game.monsters.get(&fx.anchor_id) {
                (m.x, m.y)
            } else if let Some(p) = self.game.others.get(&fx.anchor_id) {
                (p.x, p.y)
            } else {
                (fx.x, fx.y)
            };
            ents.push(WorldEntity { x, y, order: 6,
                marker: WorldMarker::SpellEffect {
                    lib: fx.lib, index: fx.base + frame, additive: true,
                } });
        }
        ents.sort_by_key(|e| (e.y, e.x, e.order));
        ents
    }

    fn draw_world(&mut self, canvas: &mut Canvas<Window>) {
        let Some(grid) = self.game.grid.clone() else { return };
        let now = Instant::now();
        let pan = self.camera_pan(now);
        let ents = self.snapshot_world_entities(now);
        self.draw_map_floor(canvas, &grid, pan);
        self.draw_map_objects(canvas, &grid, &ents, pan);
    }

    /// 地面层（对应 C# `GameScene.DrawFloor`）：偶数格 Back 图、整格大小的 Middle/Front 图。
    fn draw_map_floor(&mut self, canvas: &mut Canvas<Window>, grid: &MapGrid, pan: (i32, i32)) {
        let (ref_x, ref_y) = (self.game.x, self.game.y);
        let (off_x, off_y) = cell_view_offset();
        let view_x = off_x + 6;
        let view_y = off_y + 6;
        let end_y = ref_y + view_y;
        let last_y = end_y + 5;
        let start_x = ref_x - view_x;
        let end_x = ref_x + view_x;
        for y in (ref_y - view_y)..=last_y {
            if y <= 0 { continue; }
            if y >= grid.height as i32 { break; }
            let draw_y = (y - ref_y + off_y) * CELL_H + pan.1;
            for x in start_x..=end_x {
                if x < 0 { continue; }
                if x >= grid.width as i32 { break; }
                let Some(cell) = grid.cell(x, y) else { continue };
                let cell = *cell;
                let draw_x = (x - ref_x + off_x) * CELL_W - off_x + pan.0;

                // Back：每 2x2 格一张 96x64 地面块，只画在偶数格上。
                if y % 2 == 0 && x % 2 == 0 && y <= end_y && cell.back_image != 0 && cell.back_index >= 0 {
                    let index = (cell.back_image & 0x1FFF_FFFF) - 1;
                    if index >= 0 {
                        self.draw_map_tile(canvas, cell.back_index, index as usize, draw_x, draw_y, false);
                    }
                }
                // Middle：只有 48x32 / 96x64 的整格图块铺在地面层，其余归对象层。
                let mid = cell.middle_image as i32 - 1;
                if mid >= 0 && cell.middle_index >= 0 {
                    let (w, h) = self.gfx.map_size(cell.middle_index, mid as usize);
                    if (w == CELL_W && h == CELL_H) || (w == CELL_W * 2 && h == CELL_H * 2) {
                        self.draw_map_tile(canvas, cell.middle_index, mid as usize, draw_x, draw_y, false);
                    }
                }
                // Front：整格大小的前景（墙沿、地面装饰）随地面层铺。
                let front = (cell.front_image as u16 & 0x7FFF) as i32 - 1;
                if front >= 0 {
                    let fi = cell.front_index;
                    if fi >= 0 && fi != 200 {
                        let (w, h) = self.gfx.map_size(fi, front as usize);
                        if (w == CELL_W && h == CELL_H) || (w == CELL_W * 2 && h == CELL_H * 2) {
                            self.draw_map_tile(canvas, fi, front as usize, draw_x, draw_y, false);
                        }
                    }
                }
            }
        }
    }

    /// 对象层（对应 C# `GameScene.DrawObjects`）：动画地表、大号 Middle 图、前景物件，以及本行实体。
    fn draw_map_objects(&mut self, canvas: &mut Canvas<Window>, grid: &MapGrid,
                        ents: &[WorldEntity], pan: (i32, i32)) {
        let (ref_x, ref_y) = (self.game.x, self.game.y);
        let (off_x, off_y) = cell_view_offset();
        let view_x = off_x + 6;
        let view_y = off_y + 6;
        let anim_count = self.map_anim as i32;
        let start_x = ref_x - view_x;
        let end_x = ref_x + view_x;
        let mut ent_idx = 0usize;
        for y in (ref_y - view_y)..=(ref_y + view_y + 25) {
            let draw_y_obj = (y - ref_y + off_y + 1) * CELL_H + pan.1;
            for x in start_x..=end_x {
                let Some(cell) = grid.cell(x, y) else { continue };
                let cell = *cell;
                let draw_x = (x - ref_x + off_x) * CELL_W - off_x + pan.0;

                // 动画地表层（Shanda/Mir3 的 TileAnimation，槽位 190）。
                let tai = cell.tile_anim_image as i32;
                let taf = cell.tile_anim_frames as i32;
                if tai > 0 && taf > 0 {
                    let anim_offset = (cell.tile_anim_offset as i32) ^ 0x2000;
                    let index = tai - 1 + anim_offset * (anim_count % taf);
                    if index >= 0 {
                        let (_, h) = self.gfx.map_size(190, index as usize);
                        if h > 0 {
                            self.draw_map_tile(canvas, 190, index as usize, draw_x, draw_y_obj - h, false);
                        }
                    }
                }

                // 中层大物件与动画层（C# DrawObjects 的 Mir3 middle layer 段）。
                let mi = cell.middle_index;
                let mut mid_index = cell.middle_image as i32 - 1;
                if mi >= 0 && mid_index > 0 {
                    let maf = cell.middle_anim_frame as i32;
                    let mut blend = false;
                    let mut anim = maf;
                    if maf > 0 && maf < 255 {
                        if maf & 0x0F > 0 {
                            blend = true;
                            anim = maf & 0x0F;
                        }
                        if anim > 0 {
                            let tick = cell.middle_anim_tick as i32;
                            mid_index += (anim_count % (anim + anim * tick)) / (1 + tick);
                            let (_, h) = self.gfx.map_size(mi, mid_index as usize);
                            if h > 0 {
                                let add = blend && (anim == 10 || anim == 8);
                                self.draw_map_tile(canvas, mi, mid_index as usize, draw_x, draw_y_obj - h, add);
                            }
                        }
                    }
                    let (w, h) = self.gfx.map_size(mi, mid_index as usize);
                    let cell_sized = (w == CELL_W && h == CELL_H)
                        || (w == CELL_W * 2 && h == CELL_H * 2);
                    if !cell_sized && !blend && h > 0 {
                        self.draw_map_tile(canvas, mi, mid_index as usize, draw_x, draw_y_obj - h, false);
                    }
                }

                // 前景大物件（树、墙、屋顶等）：底部对齐当前格下沿。
                let front = (cell.front_image as u16 & 0x7FFF) as i32 - 1;
                if front >= 0 {
                    let fi = cell.front_index;
                    if fi >= 0 && fi != 200 {
                        let raw_anim = cell.front_anim_frame;
                        let blend = raw_anim & 0x80 != 0;
                        let anim = raw_anim & 0x7F;
                        let mut index = front;
                        if anim > 0 {
                            let tick = cell.front_anim_tick as i32;
                            let anim = anim as i32;
                            index += (anim_count % (anim + anim * tick)) / (1 + tick);
                        }
                        let (w, h) = self.gfx.map_size(fi, index as usize);
                        if w > 0 && h > 0 {
                            let cell_sized = (w == CELL_W && h == CELL_H)
                                || (w == CELL_W * 2 && h == CELL_H * 2);
                            if !(cell_sized && anim == 0) {
                                if blend {
                                    if fi == 14 || fi == 27 || (fi > 99 && fi < 199) {
                                        self.draw_map_tile(canvas, fi, index as usize,
                                            draw_x, draw_y_obj - 3 * CELL_H, true);
                                    } else {
                                        self.draw_map_tile(canvas, fi, index as usize,
                                            draw_x, draw_y_obj - h, true);
                                    }
                                } else if fi == 28 {
                                    let (ox, oy) = self.gfx.map_offset(fi, index as usize);
                                    if ox != 0 || oy != 0 {
                                        self.draw_map_tile(canvas, fi, index as usize,
                                            draw_x + ox, draw_y_obj - CELL_H + oy, false);
                                    } else {
                                        self.draw_map_tile(canvas, fi, index as usize,
                                            draw_x, draw_y_obj - h, false);
                                    }
                                } else {
                                    self.draw_map_tile(canvas, fi, index as usize,
                                        draw_x, draw_y_obj - h, false);
                                }
                            }
                        }
                    }
                }
            }
            // 本行实体（C# 在每行 M2CellInfo.DrawObjects 里按格内顺序绘制）。
            while ent_idx < ents.len() && ents[ent_idx].y < y {
                ent_idx += 1;
            }
            let mut k = ent_idx;
            while k < ents.len() && ents[k].y == y {
                self.draw_world_entity(canvas, &ents[k], pan);
                k += 1;
            }
            ent_idx = k;
        }
    }

    fn draw_map_tile(&mut self, canvas: &mut Canvas<Window>, slot: i16, index: usize,
                     x: i32, y: i32, blend: bool) {
        let texture = if blend {
            self.gfx.map_image_add(slot, index)
        } else {
            self.gfx.map_image(slot, index)
        };
        let Some(texture) = texture else { return };
        let q = texture.query();
        let (tw, th) = (q.width as i32, q.height as i32);
        if x >= SCREEN_W as i32 || y >= SCREEN_H as i32 || x + tw <= 0 || y + th <= 0 {
            return;
        }
        let _ = canvas.copy(texture.as_ref(), None, Rect::new(x, y, q.width, q.height));
    }

    /// 按实体库帧表画一帧：`cell` 为格子左上角屏幕坐标（C# `DrawLocation`），帧自身锚点
    /// 偏移 `(X, Y)` 由库给出；返回实际绘制矩形左上角（无图/完全在屏外返回 `None`）。
    fn draw_entity_frame(&mut self, canvas: &mut Canvas<Window>, lib: &str, index: i32,
                         cell: (i32, i32), additive: bool) -> Option<(i32, i32)> {
        if index < 0 {
            return None;
        }
        let texture = if additive {
            self.gfx.image_add(lib, index as usize)
        } else {
            self.gfx.image(lib, index as usize)
        }?;
        let (ox, oy) = self.gfx.image_offset(lib, index as usize);
        let (x, y) = (cell.0 + ox as i32, cell.1 + oy as i32);
        let q = texture.query();
        let (w, h) = (q.width as i32, q.height as i32);
        if x >= SCREEN_W as i32 || y >= SCREEN_H as i32 || x + w <= 0 || y + h <= 0 {
            return None;
        }
        let _ = canvas.copy(texture.as_ref(), None, Rect::new(x, y, q.width, q.height));
        Some((x, y))
    }

    /// 地面物品：`DNItems` 帧按非透明包围盒在 48x32 格内居中（C# `ItemObject.Process`）。
    fn draw_ground_item(&mut self, canvas: &mut Canvas<Window>, frame: i32,
                        cell: (i32, i32)) -> Option<(i32, i32)> {
        if frame < 0 {
            return None;
        }
        let (w, h) = self.gfx.true_size(FLOOR_ITEMS_LIB, frame as usize);
        if w <= 0 || h <= 0 {
            return None;
        }
        let px = cell.0 + (CELL_W - w) / 2;
        let py = cell.1 + (CELL_H - h) / 2;
        let texture = self.gfx.image(FLOOR_ITEMS_LIB, frame as usize)?;
        let q = texture.query();
        if px >= SCREEN_W as i32 || py >= SCREEN_H as i32
            || px + q.width as i32 <= 0 || py + q.height as i32 <= 0
        {
            return None;
        }
        let _ = canvas.copy(texture.as_ref(), None, Rect::new(px, py, q.width, q.height));
        Some((px, py))
    }

    /// 按怪物外观号画当前动作帧（含特殊怪物固定帧表）；画不出返回 `None`。
    fn draw_monster_sprite(&mut self, canvas: &mut Canvas<Window>, image: u16, dir: u8,
                           stage: u8, phase_ms: u64, action: u8, elapsed_ms: u64,
                           cell: (i32, i32)) -> Option<(i32, i32)> {
        let lib = gfx::monster_lib_name(image)?;
        let dir = (dir as i32).clamp(0, 7);
        // C# 在 MonsterObject.Load/SetAction 里随机化站立帧，避免同屏怪物整齐划一。
        let tick = if action == ACT_STANDING { elapsed_ms + phase_ms } else { elapsed_ms };
        let def = resolve_frame_def(&mut self.gfx, &lib, image, false, dir as u8, stage, action)?;
        let index = def.start + def.offset() * dir + frame_index(&def, action, tick);
        if let Some(pos) = self.draw_entity_frame(canvas, &lib, index, cell, def.blend) {
            return Some(pos);
        }
        // 帧号越界/缺帧时退回站立帧，避免整只怪物消失。
        let stand = resolve_frame_def(&mut self.gfx, &lib, image, false, dir as u8, stage, ACT_STANDING)?;
        let s_index = stand.start + stand.offset() * dir
            + frame_index(&stand, ACT_STANDING, elapsed_ms + phase_ms);
        self.draw_entity_frame(canvas, &lib, s_index, cell, stand.blend)
    }

    /// NPC 站立循环动画（相位取全局地图动画时钟，100ms 粒度）。
    fn draw_npc_sprite(&mut self, canvas: &mut Canvas<Window>, image: u16, dir: u8,
                       anim_ms: u64, cell: (i32, i32)) -> Option<(i32, i32)> {
        let lib = gfx::npc_lib_name(image)?;
        let dir = (dir as i32).clamp(0, 7);
        let def = resolve_frame_def(&mut self.gfx, &lib, image, true, dir as u8, 0, ACT_STANDING)?;
        let index = def.start + def.offset() * dir
            + frame_index(&def, ACT_STANDING, anim_ms);
        self.draw_entity_frame(canvas, &lib, index, cell, def.blend)
    }

    /// 尸体：先播 Die 帧，播完后停在 Dead 帧（库没有 Dead 帧时停 Die 最后一帧）。
    fn draw_corpse_sprite(&mut self, canvas: &mut Canvas<Window>, image: u16, dir: u8,
                          stage: u8, elapsed_ms: u64, cell: (i32, i32)) -> Option<(i32, i32)> {
        let lib = gfx::monster_lib_name(image)?;
        let dir = (dir as i32).clamp(0, 7);
        let die = exact_frame_def(&mut self.gfx, &lib, image, false, dir as u8, stage, ACT_DIE)?;
        let die_ms = die.count.max(1) as u64 * die.interval.max(1) as u64;
        let (def, idx) = if elapsed_ms < die_ms {
            (die, frame_index(&die, ACT_DIE, elapsed_ms))
        } else {
            match exact_frame_def(&mut self.gfx, &lib, image, false, dir as u8, stage, ACT_DEAD) {
                Some(dead) => (dead, 0),
                None => (die, die.count.max(1) - 1),
            }
        };
        let index = def.start + def.offset() * dir + idx;
        self.draw_entity_frame(canvas, &lib, index, cell, def.blend)
    }

    /// 玩家纸娃娃（C# `PlayerObject.Draw`）：按朝向决定武器在身后/身前与头/翼先后，
    /// 依次叠画 `CArmour`（衣服）、`CHair`（头发）、`CWeapon`（武器 + 发光特效）与 `CHumEffect`（翅膀）；
    /// 刺客/弓手 `altAnim` 时改用 `AArmour/ARArmour`、`AWeapon/ARWeapon` 等专属图库。
    /// 返回身体帧左上角（用于名字标签定位）；身体层缺图时返回 `None`。
    fn draw_player_sprite(&mut self, canvas: &mut Canvas<Window>, looks: &PlayerLooks, dir: u8,
                          action: u8, elapsed_ms: u64, cell: (i32, i32), is_self: bool)
                          -> Option<(i32, i32)> {
        let dir = dir.min(7);
        let def = player_frame_def(action).or_else(|| player_frame_def(ACT_STANDING))?;
        let frame = def.start + def.offset() * dir as i32 + frame_index(&def, action, elapsed_ms);
        let alt = player_alt_anim(looks.class_id, looks.weapon, action);
        let (body_off, weapon_off, wing_off) =
            gfx::player_layer_offsets(looks.class_id, looks.gender, alt);
        let (weapon1, weapon2) =
            gfx::player_weapon_libs(looks.class_id, looks.weapon, alt);
        // C#：朝上/左上/左下/左 时武器在身后先画（WeaponLibrary1），其余朝右/下后画（WeaponLibrary2）。
        let left_facing = matches!(dir, 0 | 5 | 6 | 7);

        if left_facing {
            self.draw_player_weapon(canvas, weapon1.as_deref(), looks.weapon_effect,
                frame + weapon_off, cell);
        } else if let Some(lib) = weapon2.as_deref() {
            self.draw_entity_frame(canvas, lib, frame + weapon_off, cell, false);
        }

        // 身体：职业专属图库目录可能缺文件，失败时退回 CArmour 与普通偏移。
        let mut body = gfx::player_body_lib(looks.class_id, looks.armour, alt)
            .and_then(|lib| self.draw_entity_frame(canvas, &lib, frame + body_off, cell, false));
        if body.is_none() && alt {
            let (fallback_off, _, _) = gfx::player_layer_offsets(looks.class_id, looks.gender, false);
            body = gfx::player_body_lib(looks.class_id, looks.armour, false)
                .and_then(|lib| self.draw_entity_frame(canvas, &lib, frame + fallback_off, cell, false));
        }

        // 头发与翅膀顺序（C# Draw）：朝上/左上/右上/右/左时先头后翼，其余先翼后头；自己不带翅膀。
        let hair_lib = gfx::player_hair_lib(looks.class_id, looks.hair, alt);
        let wing_lib = if is_self { None } else { gfx::player_wing_lib(looks.wing_effect) };
        let head_first = matches!(dir, 0 | 1 | 2 | 6 | 7);
        if head_first {
            if let Some(lib) = hair_lib.as_deref() {
                self.draw_entity_frame(canvas, lib, frame + body_off, cell, false);
            }
            if let Some(lib) = wing_lib.as_deref() {
                self.draw_entity_frame(canvas, lib, frame + wing_off, cell, true);
            }
        } else {
            if let Some(lib) = wing_lib.as_deref() {
                self.draw_entity_frame(canvas, lib, frame + wing_off, cell, true);
            }
            if let Some(lib) = hair_lib.as_deref() {
                self.draw_entity_frame(canvas, lib, frame + body_off, cell, false);
            }
        }

        if !left_facing {
            self.draw_player_weapon(canvas, weapon1.as_deref(), looks.weapon_effect,
                frame + weapon_off, cell);
        } else if let Some(lib) = weapon2.as_deref() {
            self.draw_entity_frame(canvas, lib, frame + weapon_off, cell, false);
        }
        // 弓手职业武器无论朝向都要额外画一次 WeaponLibrary2（C# `Class == Archer && HasClassWeapon`）。
        if looks.class_id == gfx::CLASS_ARCHER
            && gfx::has_class_weapon(looks.class_id, looks.weapon)
        {
            if let Some(lib) = weapon2.as_deref() {
                self.draw_entity_frame(canvas, lib, frame + weapon_off, cell, false);
            }
        }
        body
    }

    /// 画主武器层（`WeaponLibrary1`）及其发光层（`WeaponEffectLibrary1`，Add 混合）。
    fn draw_player_weapon(&mut self, canvas: &mut Canvas<Window>, lib1: Option<&str>,
                          weapon_effect: i16, index: i32, cell: (i32, i32)) {
        let Some(lib) = lib1 else { return };
        self.draw_entity_frame(canvas, lib, index, cell, false);
        if let Some(effect_lib) = gfx::player_weapon_effect_lib(weapon_effect) {
            self.draw_entity_frame(canvas, &effect_lib, index, cell, true);
        }
    }

    /// 实体绘制：NPC / 怪物 / 尸体 / 地面物品与金币走原版图库帧；
    /// 其他玩家与自己是原版纸娃娃（CArmour/CHair/CWeapon 等分层）。
    fn draw_world_entity(&mut self, canvas: &mut Canvas<Window>, ent: &WorldEntity, pan: (i32, i32)) {
        let cell = self.world_to_object_screen(ent.x, ent.y);
        let offset = match &ent.marker {
            WorldMarker::Monster { offset, .. } | WorldMarker::Player { offset, .. } => *offset,
            _ => (0, 0),
        };
        // 实体锚点同样叠加镜头平移：自己身上的 `offset` 与 `pan` 正好抵消，保持屏幕焦点不动。
        let (sx, sy) = (cell.0 + offset.0 + pan.0, cell.1 + offset.1 + pan.1);
        let cx = sx + CELL_W / 2;
        let feet = sy + CELL_H;
        let centered = |text: &str, size: u16| -> i32 {
            cx - (text.chars().count() as i32 * size as i32) / 2
        };
        match &ent.marker {
            WorldMarker::GroundGold { amount, frame } => {
                let label = format!("金币×{amount}");
                let sprite = self.draw_ground_item(canvas, *frame as i32, (sx, sy));
                if sprite.is_none() {
                    canvas.set_draw_color(Color::RGB(255, 208, 64));
                    let _ = canvas.fill_rect(Rect::new(cx - 6, feet - 16, 12, 12));
                }
                if self.drop_view {
                    let top = sprite.map(|(_, y)| y).unwrap_or(feet - 16);
                    self.draw_text(canvas, &label, centered(&label, 11), top - 16, 11,
                        Color::RGB(255, 226, 110));
                }
            }
            WorldMarker::GroundItem { name, image } => {
                let sprite = self.draw_ground_item(canvas, *image as i32, (sx, sy));
                if sprite.is_none() {
                    canvas.set_draw_color(Color::RGB(224, 196, 88));
                    let _ = canvas.fill_rect(Rect::new(cx - 6, feet - 15, 12, 12));
                }
                // 原版 `Settings.DropView` 控制地面掉落物名字。
                if self.drop_view {
                    let top = sprite.map(|(_, y)| y).unwrap_or(feet - 15);
                    self.draw_text(canvas, name, centered(name, 11), top - 16, 11,
                        Color::RGB(232, 210, 152));
                }
            }
            WorldMarker::Npc { name, image, dir } => {
                let anim_ms = self.map_anim as u64 * 100;
                let sprite = self.draw_npc_sprite(canvas, *image, *dir, anim_ms, (sx, sy));
                if self.name_view {
                    let label_y = match sprite {
                        Some((_, top)) => (top - 16).min(sy - 4),
                        None => {
                            canvas.set_draw_color(Color::RGB(60, 190, 180));
                            let _ = canvas.fill_rect(Rect::new(cx - 10, feet - 28, 21, 27));
                            feet - 46
                        }
                    };
                    self.draw_text(canvas, name, centered(name, 12), label_y, 12,
                        Color::RGB(180, 240, 230));
                } else if sprite.is_none() {
                    canvas.set_draw_color(Color::RGB(60, 190, 180));
                    let _ = canvas.fill_rect(Rect::new(cx - 10, feet - 28, 21, 27));
                }
            }
            WorldMarker::Monster { name, level, hp, max_hp, buffs, targeted, neutral,
                                   rarity, image, dir, stage, phase_ms, action, elapsed_ms, .. } => {
                let sprite = self.draw_monster_sprite(
                    canvas, *image, *dir, *stage, *phase_ms, *action, *elapsed_ms, (sx, sy));
                let label_y = match sprite {
                    Some((_, top)) => top - 16,
                    None => {
                        canvas.set_draw_color(if *targeted {
                            Color::RGB(255, 130, 90)
                        } else {
                            Color::RGB(200, 100, 60)
                        });
                        let _ = canvas.fill_rect(Rect::new(cx - 10, feet - 27, 21, 25));
                        feet - 42
                    }
                };
                if self.name_view {
                    // 中立守卫不可被玩家伤害：与 C# Guard 一样显示天蓝色名字，不显示血条与血量。
                    if !*neutral && *max_hp > 0 {
                        canvas.set_draw_color(Color::RGB(110, 230, 100));
                        let ratio = ((*hp).max(0) as f32 / (*max_hp).max(1) as f32).clamp(0.0, 1.0);
                        let _ = canvas.fill_rect(Rect::new(cx - 12, label_y + 12, (24.0 * ratio) as u32, 3));
                    }
                    if !buffs.is_empty() {
                        let icons: String = buffs.iter()
                            .map(|b| match b { 1 => "毒", 2 => "麻", 3 => "冰", _ => "?" })
                            .collect();
                        self.draw_text(canvas, &icons, centered(&icons, 11), label_y - 16, 11,
                            Color::RGB(180, 240, 180));
                    }
                    let label = if *neutral {
                        name.clone()
                    } else if *level > 0 {
                        // 服务端下发定义带等级时一并显示（对应原版怪物名旁的 Lv 信息）。
                        format!("{} Lv{} {}", name, level, hp)
                    } else {
                        format!("{} {}", name, hp)
                    };
                    let color = if *neutral {
                        Color::RGB(135, 206, 235) // C# Color.SkyBlue
                    } else if *targeted {
                        Color::RGB(255, 150, 120)
                    } else {
                        // 稀有度名字颜色对应 C# `MonsterRarityData`：浅绿 / 深天蓝 / 金色。
                        match *rarity {
                            1 => Color::RGB(144, 238, 144),
                            2 => Color::RGB(0, 191, 255),
                            3 => Color::RGB(255, 215, 0),
                            _ => Color::RGB(255, 210, 170),
                        }
                    };
                    self.draw_text(canvas, &label, centered(&label, 11), label_y, 11, color);
                }
            }
            WorldMarker::Corpse { image, dir, stage, elapsed_ms } => {
                let _ = self.draw_corpse_sprite(canvas, *image, *dir, *stage, *elapsed_ms, (sx, sy));
            }
            WorldMarker::Player { name, looks, dir, action, elapsed_ms, .. } => {
                let sprite = self.draw_player_sprite(
                    canvas, looks, *dir, *action, *elapsed_ms, (sx, sy), name.is_none());
                let label_y = match sprite {
                    Some((_, top)) => top - 16,
                    None => {
                        // 图库缺失时回退色块占位（自己红、他人蓝）。
                        canvas.set_draw_color(if name.is_none() {
                            Color::RGB(240, 80, 70)
                        } else {
                            Color::RGB(90, 150, 230)
                        });
                        let _ = canvas.fill_rect(Rect::new(cx - 10, feet - 28, 21, 26));
                        feet - 45
                    }
                };
                if let Some(name) = name {
                    if self.name_view {
                        self.draw_text(canvas, name, centered(name, 11), label_y, 11,
                            Color::RGB(180, 210, 255));
                    }
                }
            }
            WorldMarker::Effect { text } => {
                if self.effect {
                    self.draw_text(canvas, text, centered(text, 16), sy - 8, 16,
                        Color::RGB(255, 200, 90));
                }
            }
            WorldMarker::SpellEffect { lib, index, additive } => {
                let _ = self.draw_entity_frame(canvas, lib, *index as i32, (sx, sy), *additive);
            }
        }
    }

    fn draw_game(&mut self, canvas: &mut Canvas<Window>) {
        self.draw_game_frame(canvas);
        canvas.present();
    }

    fn draw_npc_dialog(&mut self, canvas: &mut Canvas<Window>, dialog: &NpcDialog) {
        let (x, y) = (260, 110);
        canvas.set_draw_color(Color::RGBA(26, 24, 22, 242));
        let _ = canvas.fill_rect(Rect::new(x, y, 500, 320));
        canvas.set_draw_color(Color::RGB(180, 148, 88));
        let _ = canvas.draw_rect(Rect::new(x, y, 500, 320));
        let mut iy = y + 12;
        for line in &dialog.lines {
            for part in parse_dialog_parts(line) {
                let color = if part.key.is_some() { Color::RGB(255, 224, 128) } else { Color::RGB(228, 216, 188) };
                self.draw_text(canvas, &part.text, x + 12, iy, 15, color);
                iy += 22;
            }
        }
        let close = Button::new(x + 200, y + 282, 100, 28, "关闭");
        self.draw_button(canvas, &close, true);
    }
}

// ---------------------------------------------------------------------------
// 点击分发
// ---------------------------------------------------------------------------

impl App {
    fn login_click(&mut self, x: f32, y: f32) {
        if self.door_opening { return; }
        let (ix, iy) = (x as i32, y as i32);
        if !self.register_open {
            let (px, py) = LOGIN_PANEL;
            if Rect::new(px + 227, py + 81, 48, 45).contains((ix, iy)) {
                self.login();
            } else if Rect::new(px + 60, py + 163, 100, 25).contains((ix, iy)) {
                self.register_open = true;
                self.focus = InputFocus::RegAccount;
                self.status = "请填写注册信息".into();
            } else if Rect::new(px + 166, py + 163, 100, 25).contains((ix, iy)) {
                self.status = "修改密码功能暂未开放".into();
            } else if Rect::new(px + 60, py + 189, 100, 25).contains((ix, iy)) {
                self.status = "按键设置暂未开放，使用 WASD / 方向键移动".into();
            } else if Rect::new(px + 166, py + 189, 100, 25).contains((ix, iy)) {
                self.quit_requested = true;
            } else if Rect::new(px + 85, py + 85, 136, 18).contains((ix, iy)) {
                self.focus = InputFocus::LoginAccount;
            } else if Rect::new(px + 85, py + 108, 136, 18).contains((ix, iy)) {
                self.focus = InputFocus::LoginPassword;
            }
        } else {
            let (dx, dy) = REGISTER_DIALOG;
            if Rect::new(dx + 226, dy + 103, 136, 18).contains((ix, iy)) {
                self.focus = InputFocus::RegAccount;
            } else if Rect::new(dx + 226, dy + 129, 136, 18).contains((ix, iy)) {
                self.focus = InputFocus::RegPassword;
            } else if Rect::new(dx + 226, dy + 155, 136, 18).contains((ix, iy)) {
                self.focus = InputFocus::RegConfirm;
            } else if Rect::new(dx + 135, dy + 425, 76, 25).contains((ix, iy)) {
                self.register();
            } else if Rect::new(dx + 409, dy + 425, 76, 25).contains((ix, iy)) {
                self.register_open = false;
                self.focus = InputFocus::LoginAccount;
                self.status = "已返回登录".into();
            }
        }
    }

    fn select_click(&mut self, x: f32, y: f32) {
        let (ix, iy) = (x as i32, y as i32);
        if self.create_open {
            let (dx, dy) = CREATE_DIALOG;
            for i in 0..5 {
                if Rect::new(dx + 323 + i as i32 * 50, dy + 296, 44, 42).contains((ix, iy)) {
                    if self.class_id != i as u8 {
                        self.class_id = i as u8;
                        self.reset_select_anim();
                    }
                    self.status = format!("已选择职业：{}", class_name(self.class_id));
                }
            }
            for i in 0..2 {
                if Rect::new(dx + 323 + i as i32 * 50, dy + 343, 44, 42).contains((ix, iy)) {
                    if self.gender != i as u8 {
                        self.gender = i as u8;
                        self.reset_select_anim();
                    }
                }
            }
            if Rect::new(dx + 325, dy + 268, 240, 20).contains((ix, iy)) {
                self.focus = InputFocus::NewName;
            } else if Rect::new(dx + 160, dy + 425, 60, 25).contains((ix, iy)) {
                if !self.new_name.trim().is_empty() {
                    self.create_character();
                } else {
                    self.focus = InputFocus::NewName;
                    self.status = "请输入角色名".into();
                }
            } else if Rect::new(dx + 425, dy + 425, 60, 25).contains((ix, iy)) {
                self.create_open = false;
                self.focus = InputFocus::None;
            }
            return;
        }

        for i in 0..4.min(self.characters.len()) {
            let top = 194 + i as i32 * 104;
            if Rect::new(637, top, 288, 56).contains((ix, iy)) {
                let info = self.characters.get(i).cloned();
                if let Some(info) = info {
                    if self.selected != Some(info.index) {
                        self.selected = Some(info.index);
                        self.reset_select_anim();
                    }
                    self.status = format!("已选择角色：{}", info.name);
                }
            }
        }

        let xpoints = (SCREEN_W as i32 - 200) / 5;
        let bx = |p: i32| 100 + xpoints * p - xpoints / 2 - 50;
        let by = SCREEN_H as i32 - 32;
        if Rect::new(bx(1), by, 100, 25).contains((ix, iy)) {
            if self.selected.is_some() { self.start_game(); }
        } else if Rect::new(bx(2), by, 100, 25).contains((ix, iy)) {
            if self.characters.len() < 4 {
                // 打开创建人物对话框时重置为默认的战士/男（原版 NewCharacterDialog.Show）。
                self.create_open = true;
                self.class_id = 0;
                self.gender = 0;
                self.new_name.clear();
                self.focus = InputFocus::NewName;
                self.reset_select_anim();
                self.status = "请输入角色名并选择职业".into();
            }
        } else if Rect::new(bx(3), by, 100, 25).contains((ix, iy)) {
            if let Some(index) = self.selected {
                self.send(ClientMessage::DeleteCharacter { index });
            }
        } else if Rect::new(bx(4), by, 100, 25).contains((ix, iy)) {
            self.status = "制作群信息暂未开放".into();
        } else if Rect::new(bx(5), by, 100, 25).contains((ix, iy)) {
            self.quit_requested = true;
        }
    }

}

// ---------------------------------------------------------------------------
// 原版地图坐标换算（48x32 格）
// ---------------------------------------------------------------------------

/// 视野偏移：C# 的 `OffSetX = width / 2 / CellWidth`、`OffSetY = height / 2 / CellHeight - 1`。
fn cell_view_offset() -> (i32, i32) {
    (SCREEN_W as i32 / 2 / CELL_W, SCREEN_H as i32 / 2 / CELL_H - 1)
}

/// 世界格 → 该格地面层左上角屏幕坐标（C# `DrawFloor`：`(x - refX + offX) * 48 - offX`）。
fn cell_floor_pos(ref_x: i32, ref_y: i32, x: i32, y: i32) -> (i32, i32) {
    let (off_x, off_y) = cell_view_offset();
    ((x - ref_x + off_x) * CELL_W - off_x, (y - ref_y + off_y) * CELL_H)
}

/// 屏幕坐标 → 世界格（`cell_floor_pos` 的逆运算，供鼠标点选地图对象使用）。
fn screen_to_cell_pos(ref_x: i32, ref_y: i32, px: i32, py: i32) -> (i32, i32) {
    let (off_x, off_y) = cell_view_offset();
    ((px + off_x).div_euclid(CELL_W) - off_x + ref_x, py.div_euclid(CELL_H) - off_y + ref_y)
}

/// 格子行列差 → MirDirection（0 上 / 1 右上 / 2 右 / 3 右下 / 4 下 / 5 左下 / 6 左 / 7 左上）。
fn direction_from_cell_delta(dx: i32, dy: i32) -> Option<u8> {
    if dx == 0 && dy == 0 { return None; }
    Some(if dx > 0 {
        if dy > 0 { 3 } else if dy < 0 { 1 } else { 2 }
    } else if dx < 0 {
        if dy > 0 { 5 } else if dy < 0 { 7 } else { 6 }
    } else if dy > 0 {
        4
    } else {
        0
    })
}

/// 8 方向 A* 寻路（对应 C# `PathFinder.FindPath`）：返回从起点下一步到终点的格子序列，
/// 不含起点；对角线移动要求两个正交格都可走，避免斜穿墙角。不可达返回 `None`。
pub(crate) fn find_path(grid: &MapGrid, start: (i32, i32), goal: (i32, i32)) -> Option<Vec<(i32, i32)>> {
    use std::cmp::Ordering;
    use std::collections::BinaryHeap;
    if !grid.in_bounds(goal.0, goal.1) || !grid.is_walkable(goal.0, goal.1) { return None; }
    if start == goal { return Some(Vec::new()); }
    #[derive(Clone, Copy, PartialEq, Eq)]
    struct Node { x: i32, y: i32, f: i32 }
    impl Ord for Node {
        fn cmp(&self, other: &Self) -> Ordering { other.f.cmp(&self.f) }
    }
    impl PartialOrd for Node {
        fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) }
    }
    const DIRS: [(i32, i32); 8] = [
        (0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1),
    ];
    let heuristic = |x: i32, y: i32| -> i32 {
        let dx = (x - goal.0).abs();
        let dy = (y - goal.1).abs();
        10 * dx.max(dy) + 4 * dx.min(dy)
    };
    let mut open = BinaryHeap::new();
    let mut came_from: HashMap<(i32, i32), (i32, i32)> = HashMap::new();
    let mut g_score: HashMap<(i32, i32), i32> = HashMap::new();
    g_score.insert(start, 0);
    open.push(Node { x: start.0, y: start.1, f: heuristic(start.0, start.1) });
    while let Some(current) = open.pop() {
        let cur = (current.x, current.y);
        if cur == goal {
            let mut path = Vec::new();
            let mut node = goal;
            while node != start {
                path.push(node);
                node = *came_from.get(&node)?;
            }
            path.reverse();
            return Some(path);
        }
        let cur_g = *g_score.get(&cur).unwrap_or(&i32::MAX);
        for &(dx, dy) in &DIRS {
            let (nx, ny) = (cur.0 + dx, cur.1 + dy);
            if !grid.is_walkable(nx, ny) { continue; }
            if dx != 0 && dy != 0
                && (!grid.is_walkable(cur.0 + dx, cur.1) || !grid.is_walkable(cur.0, cur.1 + dy))
            {
                continue;
            }
            let tentative = cur_g + if dx != 0 && dy != 0 { 14 } else { 10 };
            if tentative >= g_score.get(&(nx, ny)).copied().unwrap_or(i32::MAX) { continue; }
            came_from.insert((nx, ny), cur);
            g_score.insert((nx, ny), tentative);
            open.push(Node { x: nx, y: ny, f: tentative + heuristic(nx, ny) });
        }
    }
    None
}

/// 光标相对人物的 8 方向（对应 C# `GameScene.MouseDirection`）：
/// 光标在人物 2 格范围内按所在格方向判定；更远则按相对人物屏幕中心的方位角 45° 分扇区。
fn mouse_move_direction(mouse: (f32, f32)) -> Option<u8> {
    let (off_x, off_y) = cell_view_offset();
    let cell_x = (mouse.0.max(0.0) as i32).div_euclid(CELL_W);
    let cell_y = (mouse.1.max(0.0) as i32).div_euclid(CELL_H);
    let dx = cell_x - off_x;
    let dy = cell_y - off_y;
    if dx.abs().max(dy.abs()) <= 2 {
        return direction_from_cell_delta(dx, dy);
    }
    let cx = off_x as f32 * CELL_W as f32 + CELL_W as f32 / 2.0;
    let cy = off_y as f32 * CELL_H as f32 + CELL_H as f32 / 2.0;
    let vx = mouse.0 - cx;
    let vy = mouse.1 - cy;
    if vx == 0.0 && vy == 0.0 { return None; }
    // 以正上方为 0°、顺时针递增，再加半扇区做四舍五入。
    let mut angle = vx.atan2(-vy).to_degrees();
    if angle < 0.0 { angle += 360.0; }
    angle = (angle + 22.5) % 360.0;
    Some(((angle / 45.0).floor() as i32).clamp(0, 7) as u8)
}

// ---------------------------------------------------------------------------
// 实体帧动画（NPC / 怪物 / 尸体 / 地面物品）
// ---------------------------------------------------------------------------

/// 在帧表里按动作取定义。
fn frame_in_set(set: &[(u8, LibFrame)], action: u8) -> Option<LibFrame> {
    set.iter().find(|(a, _)| *a == action).map(|(_, f)| *f)
}

/// 特殊怪物的固定帧表（对应 C# `MonsterObject.GetMonsterFrameSet` / `FrameSet` 的硬编码段）。
/// `stage` 来自 `S.ObjectMonster.ExtraByte`，`dir` 对应 DragonStatue/CaveStatue 的方向帧组。
fn special_monster_frame(image: u16, dir: u8, stage: u8, action: u8) -> Option<LibFrame> {
    match image {
        // GreatFoxSpirit：FrameSet.GreatFoxSpirit[Stage]，每级站立/攻击起点相差 60 帧。
        134 => {
            let base = 60 * (stage as usize).min(4) as i32;
            match action {
                ACT_STANDING => Some(LibFrame::simple(base, 20, -20, 100)),
                ACT_ATTACK1 => Some(LibFrame::simple(base + 22, 8, -8, 120)),
                ACT_STRUCK => Some(LibFrame::simple(base + 20, 2, -2, 200)),
                ACT_DIE => Some(LibFrame::simple(300, 18, -18, 120)),
                ACT_DEAD => Some(LibFrame::simple(317, 1, -1, 1000)),
                _ => None,
            }
        }
        // DragonStatue：FrameSet.DragonStatue[Direction]，单帧；远程攻击 120ms 闪烁。
        902 => {
            const STARTS: [i32; 6] = [300, 301, 302, 320, 321, 322];
            let start = STARTS[(dir as usize).min(STARTS.len() - 1)];
            match action {
                ACT_STANDING | ACT_STRUCK => Some(LibFrame::simple(start, 1, -1, 1000)),
                ACT_ATTACK_RANGE1 => Some(LibFrame::simple(start, 1, -1, 120)),
                _ => None,
            }
        }
        // CaveStatue：FrameSet.CaveStatue[Direction]，原版两组分别以 0 / 18 帧起。
        321 => {
            let base = 18 * (dir as usize).min(1) as i32;
            match action {
                ACT_STANDING | ACT_STRUCK => Some(LibFrame::simple(base, 1, -1, 100)),
                ACT_DIE => Some(LibFrame::simple(base + 2, 8, -8, 100)),
                ACT_DEAD => Some(LibFrame::simple(base + 9, 1, -1, 100)),
                _ => None,
            }
        }
        // HellBomb1..3：FrameSet.HellBomb[image - 903]，Blend=true。
        903..=905 => {
            let start = 52 + 18 * (image as i32 - 903);
            let stand = LibFrame { blend: true, ..LibFrame::simple(start, 9, -9, 100) };
            match action {
                ACT_STANDING | ACT_STRUCK => Some(stand),
                ACT_ATTACK1 => Some(LibFrame { blend: true, ..LibFrame::simple(999, 1, -1, 120) }),
                _ => None,
            }
        }
        _ => None,
    }
}

/// 只按「特殊固定帧表 → 库内嵌帧表 → 默认帧表」取指定动作，缺失时不兜底别的动作。
fn exact_frame_def(gfx: &mut Resources, lib: &str, image: u16, npc: bool,
                   dir: u8, stage: u8, action: u8) -> Option<LibFrame> {
    if !npc {
        if let Some(def) = special_monster_frame(image, dir, stage, action) {
            return Some(def);
        }
    }
    if gfx.has_frame_table(lib) {
        return gfx.frame_def(lib, action);
    }
    let defaults = if npc { DEFAULT_NPC_FRAMES } else { DEFAULT_MONSTER_FRAMES };
    frame_in_set(defaults, action)
}

/// 选帧（C# `Frames.TryGetValue(CurrentAction, out Frame)` 语义）：动作缺失时退回 Standing。
fn resolve_frame_def(gfx: &mut Resources, lib: &str, image: u16, npc: bool,
                     dir: u8, stage: u8, action: u8) -> Option<LibFrame> {
    if let Some(def) = exact_frame_def(gfx, lib, image, npc, dir, stage, action) {
        return Some(def);
    }
    if let Some(def) = exact_frame_def(gfx, lib, image, npc, dir, stage, ACT_STANDING) {
        return Some(def);
    }
    // 库自带帧表却连 Standing 都没有（异常数据）：退回默认帧表。
    let defaults = if npc { DEFAULT_NPC_FRAMES } else { DEFAULT_MONSTER_FRAMES };
    frame_in_set(defaults, action).or_else(|| frame_in_set(defaults, ACT_STANDING))
}

/// 循环动作（站立/行走/奔跑/尸体）帧序号取模；一次性动作（攻击/受击/死亡）播完停在最后一帧。
fn is_looping_action(action: u8) -> bool {
    matches!(action, ACT_STANDING | ACT_WALKING | ACT_RUNNING | ACT_DEAD)
}

/// 当前动作已播放 `elapsed_ms` 时应显示的帧下标（0..count）。
fn frame_index(def: &LibFrame, action: u8, elapsed_ms: u64) -> i32 {
    let count = def.count.max(1);
    if count <= 1 {
        return 0;
    }
    let step = (elapsed_ms / def.interval.max(1) as u64) as i32;
    if is_looping_action(action) {
        step.rem_euclid(count)
    } else {
        step.clamp(0, count - 1)
    }
}

/// 原版行走/奔跑逐帧位移（C# `PlayerObject`/`MonsterObject` 的 `OffSetMove`）：
/// 动画每帧（默认 100ms）推进一次，每帧前进 `1/count` 格（整数截断），
/// 再按 C# `x % 2 + x` 对齐到偶数像素；返回相对目标格锚点的像素偏移。
/// 与逐帧线性插值不同，位置只在帧切换时跳变，保持原版“顿挫”的移动手感。
fn move_offset_px(from: (i32, i32), to: (i32, i32), elapsed_ms: u64,
                  count: i32, interval_ms: u64) -> (i32, i32) {
    if from == to {
        return (0, 0);
    }
    let count = count.max(1);
    let interval = interval_ms.max(1);
    let idx = (elapsed_ms / interval).min((count - 1) as u64) as i32;
    let total_x = (to.0 - from.0) * CELL_W;
    let total_y = (to.1 - from.1) * CELL_H;
    // C#：OffSetMove = (int)(-Cell * i / (float)count * (index + 1))，再 x % 2 + x。
    let step_x = (-(total_x as f32) * (idx + 1) as f32 / count as f32) as i32;
    let step_y = (-(total_y as f32) * (idx + 1) as f32 / count as f32) as i32;
    let snap_even = |v: i32| v % 2 + v;
    (
        -total_x - snap_even(step_x),
        -total_y - snap_even(step_y),
    )
}

/// 站立动画随机相位（C# `MonsterObject.Load` 的 `FrameIndex = Random.Next(Frame.Count)`）。
/// 用对象号与当前纳秒做哈希，范围 0..1600ms，绘制时对帧表取模，避免所有怪同帧站立。
fn stand_phase(object_id: u32) -> u64 {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u64).unwrap_or(0);
    let mixed = (object_id as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ nanos;
    mixed % 1600
}

/// 怪物当前应显示的动作、动作内已播放毫秒数与行走插值像素偏移。
/// 行走/奔跑播完回到 Standing；攻击/受击等一次性动作播完也回到 Standing（死亡则停在 Dead）。
fn monster_anim_state(gfx: &mut Resources, m: &MonsterView, now: Instant) -> (u8, u64, (i32, i32)) {
    let elapsed = now.saturating_duration_since(m.action_at).as_millis() as u64;
    let mut action = m.action;
    if m.dead && action == ACT_STANDING {
        action = ACT_DEAD;
    }
    let mut elapsed_ms = elapsed;
    let mut offset = (0, 0);
    match action {
        ACT_STANDING | ACT_DEAD => {}
        ACT_WALKING | ACT_RUNNING => {
            let (count, interval) = gfx::monster_lib_name(m.image)
                .and_then(|lib| resolve_frame_def(gfx, &lib, m.image, false, m.direction, m.stage, action))
                .map(|def| (def.count.max(1), def.interval.max(1) as u64))
                .unwrap_or((6, 100));
            let duration = count as u64 * interval;
            if elapsed >= duration {
                action = if m.dead { ACT_DEAD } else { ACT_STANDING };
                elapsed_ms = 0;
            } else {
                offset = move_offset_px(m.move_from, (m.x, m.y), elapsed, count, interval);
            }
        }
        _ => {
            let duration = gfx::monster_lib_name(m.image)
                .and_then(|lib| resolve_frame_def(gfx, &lib, m.image, false, m.direction, m.stage, action))
                .map(|def| def.count.max(1) as u64 * def.interval.max(1) as u64)
                .unwrap_or(0);
            if duration > 0 && elapsed >= duration {
                action = if m.dead { ACT_DEAD } else { ACT_STANDING };
                elapsed_ms = 0;
            }
        }
    }
    (action, elapsed_ms, offset)
}

// ---------------------------------------------------------------------------
// 玩家纸娃娃（C# `PlayerObject`：FrameSet.Player + CArmour/CHair/CWeapon 分层）
// ---------------------------------------------------------------------------

/// 玩家帧表按动作取定义（C# `FrameSet.Player`）。
fn player_frame_def(action: u8) -> Option<LibFrame> {
    frame_in_set(PLAYER_FRAMES, action)
}

/// 是否改用职业专属动画/图库（C# `SetLibraries` 的 `altAnim`）：
/// - 弓手：持职业武器（200..299）时行走/奔跑；
/// - 刺客：持职业武器（100..199）或空手时，站立/行走/奔跑/攻击/受击/死亡等动作用 `AArmour` 系列。
fn player_alt_anim(class_id: u8, weapon: i16, action: u8) -> bool {
    match class_id {
        gfx::CLASS_ARCHER => {
            gfx::has_class_weapon(class_id, weapon)
                && matches!(action, ACT_WALKING | ACT_RUNNING)
        }
        gfx::CLASS_ASSASSIN => {
            (gfx::has_class_weapon(class_id, weapon) || weapon < 0)
                && matches!(action,
                    ACT_STANDING | ACT_STANCE | ACT_WALKING | ACT_RUNNING | ACT_DIE
                    | ACT_STRUCK | ACT_ATTACK1 | ACT_ATTACK2 | ACT_ATTACK3 | ACT_ATTACK4
                    | ACT_SNEAK | ACT_SPELL | ACT_DASH_ATTACK)
        }
        _ => false,
    }
}

/// 玩家当前动作 → `(action, 动作内毫秒数, 行走/奔跑插值偏移)`：
/// 行走/奔跑 6 帧×100ms 播完回到 Standing；攻击/施法/受击等一次性动作播完也回到 Standing。
fn player_anim_state(action: u8, at: Instant, from: (i32, i32), to: (i32, i32),
                     dead: bool, now: Instant) -> (u8, u64, (i32, i32)) {
    let elapsed = now.saturating_duration_since(at).as_millis() as u64;
    let mut action = if dead { ACT_DEAD } else { action };
    let mut elapsed_ms = elapsed;
    let mut offset = (0, 0);
    match action {
        ACT_STANDING | ACT_DEAD => {}
        ACT_WALKING | ACT_RUNNING => {
            let (count, interval) = player_frame_def(action)
                .map(|d| (d.count.max(1), d.interval.max(1) as u64))
                .unwrap_or((6, 100));
            let duration = count as u64 * interval;
            if elapsed >= duration {
                action = if dead { ACT_DEAD } else { ACT_STANDING };
                elapsed_ms = 0;
            } else {
                offset = move_offset_px(from, to, elapsed, count, interval);
            }
        }
        _ => {
            let duration = player_frame_def(action)
                .map(|d| d.count.max(1) as u64 * d.interval.max(1) as u64)
                .unwrap_or(0);
            if duration > 0 && elapsed >= duration {
                action = if dead { ACT_DEAD } else { ACT_STANDING };
                elapsed_ms = 0;
            }
        }
    }
    (action, elapsed_ms, offset)
}

enum WorldMarker {
    GroundGold { amount: u32, frame: usize },
    GroundItem { name: String, image: u16 },
    Npc { name: String, image: u16, dir: u8 },
    Monster {
        name: String, level: u16, hp: i32, max_hp: i32, buffs: Vec<u8>, targeted: bool, neutral: bool,
        rarity: u8,
        image: u16, dir: u8, stage: u8, phase_ms: u64,
        action: u8, elapsed_ms: u64, offset: (i32, i32),
    },
    Corpse { image: u16, dir: u8, stage: u8, elapsed_ms: u64 },
    Player {
        name: Option<String>, looks: PlayerLooks, dir: u8, action: u8, elapsed_ms: u64,
        offset: (i32, i32),
    },
    Effect { text: String },
    /// 施法特效帧：`lib` 为 `Magic` / `Magic2` / `Magic3`，`index` 为当前帧号。
    SpellEffect { lib: &'static str, index: usize, additive: bool },
}

/// 对象层每一行要画的实体（地面物、NPC、怪物、其他玩家、自己、伤害数字）。
struct WorldEntity {
    x: i32,
    y: i32,
    order: u8,
    marker: WorldMarker,
}

/// 把 Crystal 的 `<显示文字/@KEY>` 拆成可点击按钮和普通文本。
fn parse_dialog_parts(line: &str) -> Vec<DialogPart> {
    let mut parts = Vec::new();
    let mut rest = line;
    while let Some(start) = rest.find('<') {
        let before = rest[..start].trim_end_matches('\\').trim();
        if !before.is_empty() { parts.push(DialogPart { text: before.to_string(), key: None }); }
        let after = &rest[start + 1..];
        let Some(end) = after.find('>') else { break };
        let inner = &after[..end];
        let (text, key) = if let Some(pos) = inner.find("/@") {
            let label = inner[..pos].trim().to_string();
            let key = inner[pos + 2..].trim().to_ascii_uppercase();
            (label, if key.is_empty() { None } else { Some(format!("@{key}")) })
        } else {
            (inner.trim().to_string(), None)
        };
        if !text.is_empty() { parts.push(DialogPart { text, key }); }
        rest = &after[end + 1..];
    }
    let tail = rest.trim_end_matches('\\').trim();
    if !tail.is_empty() { parts.push(DialogPart { text: tail.to_string(), key: None }); }
    parts
}

fn item_slot_hint(name: &str) -> u8 {
    if name.contains("盔甲") || name.contains("衣服") || name.contains("布衣") { 1 }
    else if name.contains("头盔") { 2 }
    else if name.contains("项链") { 4 }
    else if name.contains("手镯") { 5 }
    else if name.contains("戒指") { 7 }
    else if name.contains("腰带") { 10 }
    else if name.contains("鞋") { 11 }
    else if name.contains("宝石") { 12 }
    else { 0 }
}

fn class_name(class_id: u8) -> &'static str {
    match class_id {
        0 => "战士", 1 => "法师", 2 => "道士", 3 => "刺客", 4 => "弓手", _ => "未知",
    }
}

fn class_description(class_id: u8) -> &'static str {
    match class_id {
        0 => "战士：高生命与物理攻击，近身作战",
        1 => "法师：高魔法输出，群体伤害见长",
        2 => "道士：治疗与增益兼备，可召唤助手",
        3 => "刺客：身法灵活，暴击与爆发突出",
        4 => "弓手：远程物理输出，走位压制",
        _ => "请选择职业",
    }
}

/// 选人动画 ChrSel 帧索引，与原版 SelectScene.UpdateInterface 一致。
fn select_anim_index(class_id: u8, gender: u8) -> usize {
    match (class_id, gender) {
        (0, 0) => 20, (0, _) => 300,
        (1, 0) => 40, (1, _) => 320,
        (2, 0) => 60, (2, _) => 340,
        (3, 0) => 80, (3, _) => 360,
        (4, 0) => 100, (4, _) => 140,
        _ => 20,
    }
}

fn parse_args() -> (String, u16, PathBuf, PathBuf) {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let exe = std::env::current_exe().unwrap_or_default();
    let base = exe.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
    let mut host = "127.0.0.1".to_string();
    let mut port = 7000u16;
    let mut resources = base.clone();
    let mut maps = base.join("Map");
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--host" if i + 1 < args.len() => { host = args[i + 1].clone(); i += 2; }
            "--port" if i + 1 < args.len() => { port = args[i + 1].parse().unwrap_or(7000); i += 2; }
            "--resources" if i + 1 < args.len() => { resources = PathBuf::from(&args[i + 1]); i += 2; }
            "--maps" if i + 1 < args.len() => { maps = PathBuf::from(&args[i + 1]); i += 2; }
            _ => i += 1,
        }
    }
    (host, port, resources, maps)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (host, port, resources, maps) = parse_args();
    let sdl = sdl3::init()?;
    let video = sdl.video()?;
    let window = video
        .window("RustCrystal 客户端", SCREEN_W, SCREEN_H)
        .position_centered()
        .build()
        .map_err(|e| e.to_string())?;
    let mut canvas: Canvas<Window> = window.into_canvas();
    let creator = canvas.texture_creator();

    let mut app = App::new(host, port, resources, maps);
    app.gfx.set_creator(creator);
    // 音效设备初始化失败时保持静音，不影响游戏主流程（同 C# Sdl3Audio.Ready 判断）。
    if let Ok(audio) = sdl.audio() {
        let sound_dir = app.resource_root.join("Sound");
        if let Some(engine) = SoundEngine::new(sound_dir, &audio) {
            engine.set_volume(app.volume);
            app.sound = Some(engine);
        }
    }

    let mut event_pump = sdl.event_pump()?;
    let mut text_input_on = false;
    'running: loop {
        for event in event_pump.poll_iter() {
            match event {
                Event::Quit { .. } => break 'running,
                Event::KeyDown { keycode: Some(Keycode::Escape), .. } => {
                    if app.escape_pressed() { break 'running; }
                }
                Event::KeyDown { keycode: Some(code), repeat: false, keymod, .. } => app.on_key(code, keymod),
                Event::KeyUp { keycode: Some(Keycode::Grave), .. } => app.tilde_down = false,
                Event::TextInput { text, .. } => app.on_text(&text),
                Event::MouseButtonDown { mouse_btn: MouseButton::Left, x, y, .. } => {
                    app.mouse = (x, y);
                    app.mouse_down = true;
                    app.mouse_left = true;
                    if app.screen == Screen::Game {
                        let (ix, iy) = (x as i32, y as i32);
                        let now = Instant::now();
                        let double = app.last_click.map(|(t, lx, ly)| {
                            now.duration_since(t) <= Duration::from_millis(350)
                                && (lx - ix).abs() <= 4 && (ly - iy).abs() <= 4
                        }).unwrap_or(false);
                        app.last_click = if double { None } else { Some((now, ix, iy)) };
                        let consumed = app.game_click_btn(x, y, 0, double);
                        app.left_ui_block = consumed;
                        if !consumed {
                            app.focus = InputFocus::None;
                            app.next_move_at = now;
                        }
                    } else {
                        app.last_click = None;
                        app.left_ui_block = true;
                        app.on_click(x, y);
                    }
                }
                Event::MouseButtonDown { mouse_btn: MouseButton::Right, x, y, .. } => {
                    app.mouse = (x, y);
                    app.mouse_right = true;
                    if app.screen == Screen::Game {
                        let consumed = app.game_click_btn(x, y, 2, false);
                        app.right_ui_block = consumed;
                        if !consumed {
                            app.focus = InputFocus::None;
                            app.next_move_at = Instant::now();
                        }
                    } else {
                        app.right_ui_block = true;
                    }
                }
                Event::MouseButtonUp { mouse_btn: MouseButton::Left, .. } => {
                    app.mouse_down = false;
                    app.mouse_left = false;
                    app.left_ui_block = false;
                    app.volume_drag = None;
                }
                Event::MouseButtonUp { mouse_btn: MouseButton::Right, .. } => {
                    app.mouse_right = false;
                    app.right_ui_block = false;
                }
                Event::MouseWheel { y, .. } => {
                    if app.screen == Screen::Game {
                        let delta = if y > 0.0 { 1 } else if y < 0.0 { -1 } else { 0 };
                        if !app.scroll_big_map(delta) {
                            app.scroll_chat(delta);
                        }
                    }
                }
                Event::MouseMotion { x, y, .. } => {
                    app.mouse = (x, y);
                    // 原版 OptionDialog 音量条按下后拖动（ActiveControl 持续接收 MouseMove）。
                    if app.screen == Screen::Game && app.mouse_left {
                        app.option_volume_drag(x, y);
                    }
                }
                _ => {}
            }
        }
        if app.quit_requested { break 'running; }
        let want_input = app.focus != InputFocus::None && app.screen != Screen::Game
            || app.focus == InputFocus::Chat || app.focus == InputFocus::InputBox;
        if want_input != text_input_on {
            text_input_on = want_input;
            if want_input { video.text_input().start(canvas.window()); }
            else { video.text_input().stop(canvas.window()); }
        }

        app.pump_network();
        let now = Instant::now();
        if let Some(sound) = &app.sound { sound.update(); }
        app.update_mouse_movement(now);
        app.update_auto_attack(now);
        app.tick_animation();
        match app.screen {
            Screen::Login => app.draw_login(&mut canvas),
            Screen::Select => app.draw_select(&mut canvas),
            Screen::Game => app.draw_game(&mut canvas),
        }
        thread::sleep(Duration::from_millis(16));
    }
    Ok(())
}

/// C# `BuffType` 的显示名（Buff 面板/聊天提示用；未列出的类型显示编号）。
fn buff_name(buff_type: u8) -> String {
    let name = match buff_type {
        1 => "时空领域", 2 => "隐身", 3 => "加速", 4 => "疾风步", 5 => "狂暴",
        6 => "灵魂火符", 7 => "神圣战甲", 8 => "轻身", 9 => "终极强化", 10 => "保护领域",
        11 => "战意", 12 => "诅咒", 13 => "月华", 14 => "暗影", 15 => "专注",
        16 => "吸血箭", 17 => "毒箭", 18 => "反击", 19 => "精神集中", 20 => "能量护盾",
        21 => "魔力增幅", 22 => "宠物强化", 23 => "不灭之躯", 24 => "魔法盾", 25 => "元素护盾",
        200 => "冲击", 201 => "魔法", 202 => "道术", 203 => "风暴", 204 => "生命加成",
        205 => "魔法加成", 206 => "防御", 207 => "魔防", 208 => "神药", 209 => "背包",
        other => return format!("状态 {other}"),
    };
    name.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustcrystal_common::protocol::{
        game_data_kind, GameData, ItemDataView, MonsterDataView, ObjectMonsterPacket, SpawnPointView,
        UserItemView,
    };

    fn test_app() -> App {
        App::new("127.0.0.1".into(), 7000, PathBuf::from("."), PathBuf::from("."))
    }

    #[test]
    fn client_loads_server_game_data_into_local_tables() {
        let mut app = test_app();
        // 怪物定义批次
        app.handle_event(Ok(ServerMessage::GameData(GameData {
            kind: game_data_kind::MONSTERS, chunk: 0, chunks: 1,
            monsters: vec![MonsterDataView {
                id: 101, name: "稻草人".into(), image: 101, ai: 11, max_hp: 260,
                ..Default::default()
            }],
            ..Default::default()
        })));
        // 物品定义批次
        app.handle_event(Ok(ServerMessage::GameData(GameData {
            kind: game_data_kind::ITEMS, chunk: 0, chunks: 1,
            items: vec![ItemDataView {
                id: 1, name: "木剑".into(), kind: 1, max_dc: 5, ..Default::default()
            }],
            ..Default::default()
        })));
        // 刷怪点两批：第二批应追加而非覆盖。
        app.handle_event(Ok(ServerMessage::GameData(GameData {
            kind: game_data_kind::SPAWNS, chunk: 0, chunks: 2,
            spawns: vec![SpawnPointView { map_file: "0".into(), x: 10, y: 20, monster_id: 101, ..Default::default() }],
            ..Default::default()
        })));
        app.handle_event(Ok(ServerMessage::GameData(GameData {
            kind: game_data_kind::SPAWNS, chunk: 1, chunks: 2,
            spawns: vec![SpawnPointView { map_file: "0".into(), x: 30, y: 40, monster_id: 101, ..Default::default() }],
            ..Default::default()
        })));

        assert_eq!(app.game.monster_data.len(), 1);
        assert_eq!(app.game.monster_data.get(&101).unwrap().name, "稻草人");
        assert_eq!(app.game.item_data.get(&1).unwrap().max_dc, 5);
        assert_eq!(app.game.spawn_points.len(), 2, "两个批次应累加");
        // 重新同步第一批应清空旧点。
        app.handle_event(Ok(ServerMessage::GameData(GameData {
            kind: game_data_kind::SPAWNS, chunk: 0, chunks: 1,
            spawns: vec![SpawnPointView { map_file: "0".into(), x: 1, y: 1, monster_id: 101, ..Default::default() }],
            ..Default::default()
        })));
        assert_eq!(app.game.spawn_points.len(), 1, "新同步应从第一批清空旧地图刷怪点");
    }

    #[test]
    fn monster_entity_picks_up_server_definition_image_and_level() {
        let mut app = test_app();
        // 定义先到：稻草人外观 247、等级 7。
        app.handle_event(Ok(ServerMessage::GameData(GameData {
            kind: game_data_kind::MONSTERS, chunk: 0, chunks: 1,
            monsters: vec![MonsterDataView {
                id: 101, name: "稻草人".into(), image: 247, level: 7, max_hp: 260, ..Default::default()
            }],
            ..Default::default()
        })));
        // 随后实体包到达（外观字段故意给不同值，验证用下发定义覆盖）。
        let mut pkt = ObjectMonsterPacket::default();
        pkt.object_id = 9;
        pkt.name = "稻草人".into();
        pkt.image = 3;
        pkt.max_hp = 260;
        app.handle_event(Ok(ServerMessage::ObjectMonster(pkt)));
        let mv = app.game.monsters.get(&9).unwrap();
        assert_eq!(mv.image, 247, "外观应取服务端下发的怪物定义");
        assert_eq!(mv.level, 7, "等级应取服务端下发的怪物定义");

        // 反过来：实体包先到、定义后到，也要回填。
        let mut pkt2 = ObjectMonsterPacket::default();
        pkt2.object_id = 10;
        pkt2.name = "鹿".into();
        pkt2.image = 5;
        app.handle_event(Ok(ServerMessage::ObjectMonster(pkt2)));
        app.handle_event(Ok(ServerMessage::GameData(GameData {
            kind: game_data_kind::MONSTERS, chunk: 0, chunks: 1,
            monsters: vec![MonsterDataView {
                id: 102, name: "鹿".into(), image: 120, level: 3, ..Default::default()
            }],
            ..Default::default()
        })));
        let deer = app.game.monsters.get(&10).unwrap();
        assert_eq!(deer.image, 120, "定义晚到时也应回填外观");
        assert_eq!(deer.level, 3, "定义晚到时也应回填等级");

        // 稀有度随实体包保存（名字颜色按稀有度绘制）。
        let mut rare = ObjectMonsterPacket::default();
        rare.object_id = 11;
        rare.name = "鹿".into();
        rare.rarity = 2;
        app.handle_event(Ok(ServerMessage::ObjectMonster(rare)));
        assert_eq!(app.game.monsters.get(&11).unwrap().rarity, 2);
    }

    #[test]
    fn item_tooltip_shows_server_definition_stats() {
        let mut app = test_app();
        let mut item = UserItemView::default();
        item.unique_id = 1;
        item.item_index = 7;
        item.name = "裁决之杖".into();
        app.game.inventory.push(item);
        // 定义未到：只显示名字。
        assert_eq!(app.item_tooltip_text(&app.game.inventory[0]), "裁决之杖");
        // 定义到达后显示真实攻防与需求。
        app.game.item_data.insert(7, ItemDataView {
            id: 7, name: "裁决之杖".into(), min_dc: 10, max_dc: 30,
            min_ac: 0, max_ac: 0, required_level: 30, required_class: 1, ..Default::default()
        });
        let tip = app.item_tooltip_text(&app.game.inventory[0]);
        assert!(tip.starts_with("裁决之杖\n"), "首行应为名字：{tip}");
        assert!(tip.contains("攻击 10-30"), "应含服务端下发的攻击范围：{tip}");
        assert!(tip.contains("需要等级 30"), "应含穿戴需求：{tip}");
        assert!(tip.contains("需要职业 战士"), "应含职业需求：{tip}");
    }

    #[test]
    fn gamedata_window_tabs_and_paging_use_downloaded_tables() {
        let mut app = test_app();
        for id in 1..=40 {
            app.game.monster_data.insert(id, MonsterDataView {
                id, name: format!("怪{id}"), ..Default::default()
            });
        }
        app.game.spawn_points.push(SpawnPointView {
            map_file: "0".into(), x: 288, y: 616, monster_id: 101, ..Default::default()
        });
        // D 打开窗口，默认怪物页。
        app.toggle_panel("gamedata");
        assert!(app.show_game_data);
        let (dx, dy) = crate::ui::gamedata_origin();
        // 切到物品页。
        app.gamedata_click(dx + 116 + 2, dy + 30 + 2);
        assert_eq!(app.game_data_tab, 1);
        // 切到刷怪点页并确认列出刚收到的点。
        app.gamedata_click(dx + 224 + 2, dy + 30 + 2);
        assert_eq!(app.game_data_tab, 2);
        let rows = app.gamedata_rows();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].contains("288"), "刷怪点行应含坐标：{}", rows[0]);
        // 怪物页翻页（rows 为全量，绘制时按页切片）。
        app.game_data_tab = 0;
        let page0_first = app.gamedata_rows()[0].clone();
        app.gamedata_click(dx + 560 - 36 + 2, dy + 420 - 28 + 2);
        assert_eq!(app.game_data_page, 1);
        let rows = app.gamedata_rows();
        let page1_first = rows[app.game_data_page * 18].clone();
        assert_ne!(page1_first, page0_first, "翻页后当前页首行应变化");
        // 关闭。
        app.gamedata_click(dx + 560 - 26 + 2, dy + 4 + 2);
        assert!(!app.show_game_data);
    }

    #[test]
    fn gamedata_spawn_rows_show_wave_ticks_and_patrol_route() {
        let mut app = test_app();
        app.game.spawn_points.push(SpawnPointView {
            map_file: "0".into(), x: 353, y: 238, monster_id: 502, count: 1, interval: 7,
            respawn_ticks: 3, route: "BichonWall/Guard-NorthEast".into(),
            ..Default::default()
        });
        app.game.spawn_points.push(SpawnPointView {
            map_file: "0".into(), x: 10, y: 20, monster_id: 29, count: 5,
            interval: 5, random_delay: 2, ..Default::default()
        });
        app.game_data_tab = 2;
        let rows = app.gamedata_rows();
        let route_row = rows.iter().find(|r| r.contains(" 353,")).unwrap();
        assert!(route_row.contains("间隔波次3"), "TICKS 点应显示波次：{route_row}");
        assert!(route_row.contains("路线BichonWall/Guard-NorthEast"),
            "带 ROUTE 的点应显示路线名：{route_row}");
        let fixed_row = rows.iter().find(|r| r.contains("(  10,  20)")).unwrap();
        assert!(fixed_row.contains("3-7分"), "普通点仍显示分钟随机间隔：{fixed_row}");
        assert!(!fixed_row.contains("路线"), "无 ROUTE 的点不显示路线：{fixed_row}");
    }

    #[test]
    fn login_background_stays_static_until_door_animation() {
        let mut app = test_app();
        let t0 = Instant::now();
        app.screen = Screen::Login;
        app.login_frame = 0;
        app.login_frame_at = t0;
        app.tick_animation_at(t0 + Duration::from_secs(5));
        assert_eq!(app.screen, Screen::Login);
        assert_eq!(app.login_frame, 0, "未登录时登录背景应停在第 0 帧");
        assert!(!app.door_opening);
    }

    #[test]
    fn door_animation_plays_19_frames_then_enters_select() {
        let mut app = test_app();
        let t0 = Instant::now();
        app.screen = Screen::Login;
        app.login_frame = 0;
        app.login_frame_at = t0;
        app.door_opening = true;
        // 第 0 帧由 draw_login 立即绘出，随后每 100ms 前进一帧至第 18 帧。
        for i in 1..=18u64 {
            app.tick_animation_at(t0 + Duration::from_millis(100 * i));
            assert_eq!(app.screen, Screen::Login, "第 {i} 帧时仍在登录场景");
            assert_eq!(app.login_frame, i as usize);
            assert!(app.door_opening);
        }
        app.tick_animation_at(t0 + Duration::from_millis(1900));
        assert!(!app.door_opening, "19 帧播完后结束开门动画");
        assert_eq!(app.screen, Screen::Select);
        assert_eq!(app.select_frame, 0);
    }

    #[test]
    fn select_animation_frames_and_wizard_overlay_indices() {
        let mut app = test_app();
        let t0 = Instant::now();
        app.screen = Screen::Select;
        app.select_frame = 0;
        app.select_frame_at = t0;
        for i in 1..=16u64 {
            app.tick_animation_at(t0 + Duration::from_millis(250 * i));
            assert_eq!(app.select_frame, (i as usize) % 16);
        }
        assert_eq!(select_anim_index(0, 0), 20);
        assert_eq!(select_anim_index(0, 1), 300);
        assert_eq!(select_anim_index(1, 0), 40);
        assert_eq!(select_anim_index(1, 1), 320);
        assert_eq!(select_anim_index(2, 0), 60);
        assert_eq!(select_anim_index(3, 1), 360);
        assert_eq!(select_anim_index(4, 0), 100);
        assert_eq!(select_anim_index(4, 1), 140);
        // 法师光效叠加帧 = 动作帧 + 560（与 C# CharacterDisplay.Index + 560 一致）。
        assert_eq!(select_anim_index(1, 0) + 560, 600);
        assert_eq!(select_anim_index(1, 1) + 560, 880);
    }

    #[test]
    fn map_cell_coordinates_match_crystal_layout() {
        let app = test_app();
        let (off_x, off_y) = cell_view_offset();
        assert_eq!((off_x, off_y), (10, 11), "1024x768 下的视野偏移应与 C# 一致");
        // 参考格的地面左上角 = OffSetX * 48 - OffSetX, OffSetY * 32。
        assert_eq!(cell_floor_pos(100, 100, 100, 100), (off_x * CELL_W - off_x, off_y * CELL_H));
        assert_eq!(app.world_to_screen(10, 11), cell_floor_pos(0, 0, 10, 11));
        // 实体锚点（C# MapObject.DrawLocation）= 地面坐标 + offX。
        assert_eq!(app.world_to_object_screen(10, 11),
            ((10 + off_x) * CELL_W, (11 + off_y) * CELL_H));
        // 屏幕 → 世界格应为地面坐标的逆运算（含参考格左/上方区域）。
        for &(rx, ry) in &[(0, 0), (330, 270), (500, 400)] {
            for &(x, y) in &[(rx, ry), (rx - 16, ry - 17), (rx + 15, ry + 20), (rx + 3, ry - 4)] {
                let (sx, sy) = cell_floor_pos(rx, ry, x, y);
                assert_eq!(screen_to_cell_pos(rx, ry, sx + 1, sy + 1), (x, y),
                    "坐标往返失败 ref=({rx},{ry}) cell=({x},{y})");
            }
        }
    }

    #[test]
    fn map_animation_counter_ticks_every_100ms_in_game() {
        let mut app = test_app();
        let t0 = Instant::now();
        app.screen = Screen::Game;
        app.map_anim = 0;
        app.map_anim_at = t0;
        app.tick_animation_at(t0 + Duration::from_millis(100));
        assert_eq!(app.map_anim, 1);
        app.tick_animation_at(t0 + Duration::from_millis(199));
        assert_eq!(app.map_anim, 1, "不足 100ms 不应推进地图动画");
        app.tick_animation_at(t0 + Duration::from_millis(200));
        assert_eq!(app.map_anim, 2);
        // 离开游戏画面后地图动画不再推进。
        app.screen = Screen::Select;
        app.tick_animation_at(t0 + Duration::from_secs(5));
        assert_eq!(app.map_anim, 2);
    }

    #[test]
    fn entity_frame_selection_and_animation_helpers() {
        // 默认怪物帧表：攻击 6 帧 / 100ms，缺奔跑动作。
        assert_eq!(frame_in_set(DEFAULT_MONSTER_FRAMES, ACT_ATTACK1).map(|f| (f.start, f.count)), Some((80, 6)));
        assert!(frame_in_set(DEFAULT_MONSTER_FRAMES, ACT_RUNNING).is_none());
        assert_eq!(frame_in_set(DEFAULT_NPC_FRAMES, ACT_STANDING).map(|f| (f.count, f.interval)), Some((4, 450)));

        // 循环动作取模，一次性动作停在最后一帧。
        let stand = LibFrame::simple(0, 4, 0, 450);
        assert_eq!(frame_index(&stand, ACT_STANDING, 0), 0);
        assert_eq!(frame_index(&stand, ACT_STANDING, 449), 0);
        assert_eq!(frame_index(&stand, ACT_STANDING, 450), 1);
        assert_eq!(frame_index(&stand, ACT_STANDING, 4 * 450), 0, "站立循环播放");
        let die = LibFrame::simple(144, 10, 0, 100);
        assert_eq!(frame_index(&die, ACT_DIE, 0), 0);
        assert_eq!(frame_index(&die, ACT_DIE, 350), 3);
        assert_eq!(frame_index(&die, ACT_DIE, 10_000), 9, "死亡动画播完停在最后一帧");
        assert_eq!(frame_index(&LibFrame::simple(0, 1, -1, 100), ACT_STANDING, 5_000), 0);

        // 特殊怪物固定帧表（C# FrameSet.DragonStatue / CaveStatue / HellBomb）。
        assert_eq!(special_monster_frame(902, 0, 0, ACT_STANDING).map(|f| f.start), Some(300));
        assert_eq!(special_monster_frame(902, 3, 0, ACT_STANDING).map(|f| f.start), Some(320));
        assert_eq!(special_monster_frame(902, 0, 0, ACT_ATTACK_RANGE1).map(|f| f.interval), Some(120));
        assert_eq!(special_monster_frame(321, 0, 0, ACT_DIE).map(|f| (f.start, f.count, f.skip)), Some((2, 8, -8)));
        assert_eq!(special_monster_frame(321, 1, 0, ACT_DEAD).map(|f| f.start), Some(27));
        assert_eq!(special_monster_frame(134, 0, 3, ACT_ATTACK1).map(|f| f.start), Some(202), "GreatFoxSpirit Stage3");
        let bomb = special_monster_frame(905, 0, 0, ACT_STANDING).unwrap();
        assert_eq!((bomb.start, bomb.count, bomb.blend), (88, 9, true));
        assert_eq!(bomb.offset(), 0, "HellBomb 用 skip=-9：每方向只有 1 个帧位");
        assert!(special_monster_frame(9, 0, 0, ACT_STANDING).is_none());
        assert!(stand_phase(42) < 1600, "站立相位落在帧表可取的毫秒范围内");

        // 原版逐帧位移：6 帧 ×100ms，每帧走 1/6 格并偶像素对齐（C# OffSetMove）。
        // 向右走 1 格（48px）：逐帧相对目标格偏移 -40/-32/-24/-16/-8/0。
        assert_eq!(move_offset_px((10, 10), (11, 10), 0, 6, 100), (-40, 0));
        assert_eq!(move_offset_px((10, 10), (11, 10), 100, 6, 100), (-32, 0));
        assert_eq!(move_offset_px((10, 10), (11, 10), 300, 6, 100), (-16, 0));
        assert_eq!(move_offset_px((10, 10), (11, 10), 599, 6, 100), (0, 0));
        assert_eq!(move_offset_px((10, 10), (11, 10), 600, 6, 100), (0, 0));
        // 向下走 1 格（32px）：-32/6 截断为 -5，再对齐偶数成 -6，故首帧 -26、半程 -10。
        assert_eq!(move_offset_px((10, 10), (10, 11), 0, 6, 100), (0, -26));
        assert_eq!(move_offset_px((10, 10), (10, 11), 300, 6, 100), (0, -10));
        assert_eq!(move_offset_px((10, 10), (10, 10), 100, 6, 100), (0, 0));
    }

    #[test]
    fn entity_libraries_resolve_like_crystal() {
        let data_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../Crystal/Build/ClientData");
        if !data_dir.join("Data/NPC/00.Lib").exists() {
            return;
        }
        let mut gfx = Resources::new(data_dir);
        // NPC：站立 4 帧 / 450ms，每方向占 (count + skip) = 4 帧。
        let npc = resolve_frame_def(&mut gfx, "NPC/00", 0, true, 3, 0, ACT_STANDING).expect("NPC 站立帧");
        assert_eq!((npc.start, npc.count, npc.offset(), npc.interval), (0, 4, 4, 450));
        // 怪物：Monster/003 即母鸡（Hen = 3），Die 帧从 144 起 10 帧，每 100ms 一帧。
        let die = resolve_frame_def(&mut gfx, "Monster/003", 3, false, 2, 0, ACT_DIE).expect("Hen Die");
        assert_eq!((die.start, die.count, die.interval), (144, 10, 100));
        // 库自带帧表但缺动作（Monster/001 只有 Standing / Attack1）：退回该库的 Standing，不混用默认帧表。
        let fallback = resolve_frame_def(&mut gfx, "Monster/001", 1, false, 0, 0, ACT_WALKING).expect("fallback");
        assert_eq!((fallback.start, fallback.count), (0, 4));
        // 无帧表的库（DNItems）不算自带帧表，按 DefaultMonster 帧表兜底；不存在的库同样兜底。
        assert!(!gfx.has_frame_table("DNItems"));
        let msg_default = exact_frame_def(&mut gfx, "DNItems", 0, false, 0, 0, ACT_DIE).expect("默认帧表");
        assert_eq!((msg_default.start, msg_default.count), (144, 10));
        assert!(resolve_frame_def(&mut gfx, "Monster/999", 999, false, 0, 0, ACT_STANDING).is_some());
        // 特殊怪物走固定帧表，不读库内帧表。
        let stone = resolve_frame_def(&mut gfx, "Monster/321", 321, false, 1, 0, ACT_DIE).unwrap();
        assert_eq!((stone.start, stone.count, stone.skip), (20, 8, -8));
        // 地面物品库能取到金币帧尺寸（非透明包围盒 > 0）。
        let (w, h) = gfx.true_size(FLOOR_ITEMS_LIB, gfx::gold_item_frame(150));
        assert!(w > 0 && h > 0, "金币帧 {w}x{h}");
    }

    #[test]
    fn monster_actions_revert_and_walk_interpolates() {
        let mut gfx = Resources::new(PathBuf::from("."));
        let t0 = Instant::now();
        let mut m = MonsterView {
            name: "半兽人".into(), x: 11, y: 10, hp: 10, max_hp: 10, buffs: vec![], level: 0,
            image: 9, ai: 29, rarity: 0, direction: 2, stage: 0, dead: false,
            action: ACT_WALKING, action_at: t0, stand_phase_ms: 0, move_from: (10, 10),
        };
        // 默认行走帧表 6 帧 × 100ms = 600ms；300ms 为第 4 帧，向右 1 格偏移 -16。
        let (action, elapsed, offset) = monster_anim_state(&mut gfx, &m, t0 + Duration::from_millis(300));
        assert_eq!((action, elapsed), (ACT_WALKING, 300));
        assert_eq!(offset, (-16, 0));
        let (action, elapsed, offset) = monster_anim_state(&mut gfx, &m, t0 + Duration::from_millis(600));
        assert_eq!((action, elapsed, offset), (ACT_STANDING, 0, (0, 0)));

        // 受击 2 帧 × 200ms = 400ms，播完自动回 Standing。
        m.action = ACT_STRUCK;
        m.action_at = t0;
        let (action, elapsed, _) = monster_anim_state(&mut gfx, &m, t0 + Duration::from_millis(250));
        assert_eq!((action, elapsed), (ACT_STRUCK, 250));
        let (action, elapsed, _) = monster_anim_state(&mut gfx, &m, t0 + Duration::from_millis(450));
        assert_eq!((action, elapsed), (ACT_STANDING, 0));

        // 死亡状态直接显示 Dead 帧。
        m.dead = true;
        m.action = ACT_STANDING;
        let (action, _, _) = monster_anim_state(&mut gfx, &m, t0);
        assert_eq!(action, ACT_DEAD);
    }

    #[test]
    fn death_packet_spawns_corpse_and_corpse_expires() {
        let mut app = test_app();
        app.screen = Screen::Game;
        app.handle_event(Ok(ServerMessage::ObjectNpc(rustcrystal_common::protocol::ObjectNpcPacket {
            object_id: 8, name: "商人".into(), image: 5, x: 1, y: 2, direction: 4, ..Default::default()
        })));
        assert_eq!(app.game.npcs.get(&8).map(|n| (n.image, n.direction)), Some((5, 4)));

        app.handle_event(Ok(ServerMessage::ObjectMonster(rustcrystal_common::protocol::ObjectMonsterPacket {
            object_id: 7, name: "半兽人".into(), x: 5, y: 6, image: 9, direction: 4, ..Default::default()
        })));
        assert_eq!(app.game.monsters.get(&7).map(|m| (m.image, m.direction)), Some((9, 4)));
        app.handle_event(Ok(ServerMessage::ObjectWalk { object_id: 7, x: 6, y: 6, direction: 2 }));
        {
            let m = app.game.monsters.get(&7).unwrap();
            assert_eq!((m.x, m.y, m.direction, m.action, m.move_from), (6, 6, 2, ACT_WALKING, (5, 6)));
        }
        app.handle_event(Ok(ServerMessage::ObjectAttack {
            object_id: 7, x: 6, y: 6, direction: 2, spell: 0, level: 1, kind: 0,
        }));
        assert_eq!(app.game.monsters.get(&7).map(|m| m.action), Some(ACT_ATTACK1));
        app.handle_event(Ok(ServerMessage::ObjectStruck { object_id: 7, attacker_id: 1, x: 6, y: 6, direction: 2 }));
        assert_eq!(app.game.monsters.get(&7).map(|m| m.action), Some(ACT_STRUCK));
        app.handle_event(Ok(ServerMessage::ObjectRangeAttack {
            object_id: 7, x: 6, y: 6, direction: 4, target_id: 1,
            target_x: 6, target_y: 9, spell: 0,
        }));
        assert_eq!(app.game.monsters.get(&7).map(|m| m.action), Some(ACT_ATTACK_RANGE1));

        // 服务端同批发送 ObjectDied + ObjectRemove：怪物离场但留下播放死亡动画的尸体。
        app.handle_event(Ok(ServerMessage::ObjectDied { object_id: 7, x: 6, y: 6, direction: 2, kind: 0 }));
        app.handle_event(Ok(ServerMessage::ObjectRemove { object_id: 7 }));
        assert!(app.game.monsters.get(&7).is_none());
        assert_eq!(app.game.corpses.len(), 1);
        assert_eq!((app.game.corpses[0].image, app.game.corpses[0].x, app.game.corpses[0].y), (9, 6, 6));

        let died_at = app.game.corpses[0].died_at;
        app.tick_animation_at(died_at + Duration::from_millis(1000));
        assert_eq!(app.game.corpses.len(), 1, "死亡动画期间保留尸体");
        app.tick_animation_at(died_at + Duration::from_millis(CORPSE_EXTRA_MS + 1200));
        assert!(app.game.corpses.is_empty(), "超时后尸体清理");
    }

    #[test]
    fn player_frame_table_and_alt_anim_follow_player_object() {
        // FrameSet.Player 关键行：站立 4 帧/500ms、行走/奔跑 6 帧/100ms、攻击 6 帧、死亡 4 帧、尸体 1 帧（skip 3）。
        let f = |a| player_frame_def(a).map(|d| (d.start, d.count, d.skip, d.interval));
        assert_eq!(f(ACT_STANDING), Some((0, 4, 0, 500)));
        assert_eq!(f(ACT_WALKING), Some((32, 6, 0, 100)));
        assert_eq!(f(ACT_RUNNING), Some((80, 6, 0, 100)));
        assert_eq!(f(ACT_ATTACK1), Some((136, 6, 0, 100)));
        assert_eq!(f(ACT_ATTACK3), Some((232, 8, 0, 100)));
        assert_eq!(f(ACT_STRUCK), Some((360, 3, 0, 100)));
        assert_eq!(f(ACT_DIE), Some((384, 4, 0, 100)));
        assert_eq!(f(ACT_DEAD), Some((387, 1, 3, 1000)));
        assert_eq!(player_frame_def(ACT_DASH_ATTACK).map(|d| d.offset()), Some(6), "DashAttack 3+3");

        // altAnim：刺客持职业武器/空手时用 AArmour 系列；弓手仅在持职业武器走/跑时切换。
        assert!(player_alt_anim(gfx::CLASS_ASSASSIN, -1, ACT_STANDING));
        assert!(player_alt_anim(gfx::CLASS_ASSASSIN, 100, ACT_ATTACK1));
        assert!(!player_alt_anim(gfx::CLASS_ASSASSIN, 7, ACT_ATTACK1));
        assert!(!player_alt_anim(gfx::CLASS_ASSASSIN, -1, ACT_HARVEST), "采集不在 alt 动作列表");
        assert!(player_alt_anim(gfx::CLASS_ARCHER, 200, ACT_WALKING));
        assert!(!player_alt_anim(gfx::CLASS_ARCHER, 200, ACT_STANDING), "弓手站立不用 AR 图库");
        assert!(!player_alt_anim(gfx::CLASS_ARCHER, 7, ACT_WALKING));
        assert!(!player_alt_anim(gfx::CLASS_WARRIOR, 205, ACT_WALKING), "战士不存在 alt 图库");
    }

    #[test]
    fn player_anim_state_walks_interpolates_and_reverts() {
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        // 行走 6 帧 ×100ms = 600ms；从 (10,10) 走到 (11,10)：逐帧跳步（每帧 1/6 格），首帧已走 8px。
        let (action, elapsed, offset) = player_anim_state(ACT_WALKING, t0, (10, 10), (11, 10), false, at(0));
        assert_eq!((action, elapsed), (ACT_WALKING, 0));
        assert_eq!(offset, (-40, 0));
        let (action, elapsed, offset) = player_anim_state(ACT_WALKING, t0, (10, 10), (11, 10), false, at(300));
        assert_eq!((action, elapsed), (ACT_WALKING, 300));
        assert_eq!(offset, (-16, 0));
        // 同一帧内的亚帧时刻位置保持不变（每 100ms 才跳一帧，不做连续插值）。
        assert_eq!(player_anim_state(ACT_WALKING, t0, (10, 10), (11, 10), false, at(399)).2, (-16, 0));
        // 播完回到站立、偏移清零。
        assert_eq!(player_anim_state(ACT_WALKING, t0, (10, 10), (11, 10), false, at(600)),
            (ACT_STANDING, 0, (0, 0)));
        // 奔跑同样 6 帧 ×100ms，两格共 96px，每帧 16px。
        let (action, _, offset) = player_anim_state(ACT_RUNNING, t0, (10, 10), (12, 10), false, at(300));
        assert_eq!(action, ACT_RUNNING);
        assert_eq!(offset, (-32, 0));
        // 攻击 6 帧 ×100ms：播完回站立；受击 3 帧 ×100ms = 300ms。
        assert_eq!(player_anim_state(ACT_ATTACK1, t0, (0, 0), (0, 0), false, at(300)),
            (ACT_ATTACK1, 300, (0, 0)));
        assert_eq!(player_anim_state(ACT_ATTACK1, t0, (0, 0), (0, 0), false, at(600)),
            (ACT_STANDING, 0, (0, 0)));
        assert_eq!(player_anim_state(ACT_STRUCK, t0, (0, 0), (0, 0), false, at(300)),
            (ACT_STANDING, 0, (0, 0)));
        // 死亡状态固定显示 Dead。
        assert_eq!(player_anim_state(ACT_STANDING, t0, (0, 0), (0, 0), true, at(0)).0, ACT_DEAD);
    }

    #[test]
    fn camera_pan_keeps_self_fixed_at_screen_focus_while_walking() {
        let mut app = test_app();
        app.screen = Screen::Game;
        app.game.x = 101;
        app.game.y = 100;
        let t0 = Instant::now();
        app.game.self_anim = Some(AnimState { action: ACT_WALKING, at: t0, from: (100, 100) });
        let base = app.world_to_object_screen(101, 100);
        for (ms, expected_pan) in [(0u64, 40), (300, 16), (600, 0)] {
            let now = t0 + Duration::from_millis(ms);
            let pan = app.camera_pan(now);
            assert_eq!(pan, (expected_pan, 0));
            let (_, _, offset) =
                player_anim_state(ACT_WALKING, t0, (100, 100), (101, 100), false, now);
            assert_eq!((base.0 + offset.0 + pan.0, base.1 + offset.1 + pan.1), base,
                "人物在移动中应固定在屏幕焦点 ms={ms}");
        }
        // 奔跑两格：镜头按同样的逐帧节拍平移，人物锚点不变。
        app.game.x = 102;
        app.game.self_anim = Some(AnimState { action: ACT_RUNNING, at: t0, from: (100, 100) });
        assert_eq!(app.camera_pan(t0 + Duration::from_millis(300)), (32, 0));
        // 非移动动作与空闲时镜头不偏移。
        app.game.self_anim = Some(AnimState { action: ACT_ATTACK1, at: t0, from: (102, 100) });
        assert_eq!(app.camera_pan(t0 + Duration::from_millis(100)), (0, 0));
        app.game.self_anim = None;
        assert_eq!(app.camera_pan(t0), (0, 0));
    }

    #[test]
    fn player_packets_update_paperdoll_state() {
        let mut app = test_app();
        app.screen = Screen::Game;
        app.handle_event(Ok(ServerMessage::UserInformation(rustcrystal_common::protocol::UserInfoPacket {
            object_id: 1, real_id: 1, name: "自己".into(), class_id: gfx::CLASS_WARRIOR, gender: 1,
            level: 20, x: 100, y: 100, direction: 2, hair: 3, hp: 100, mp: 100,
            experience: 0, max_experience: 100, gold: 0, credit: 0,
        })));
        assert_eq!((app.game.class_id, app.game.gender, app.game.hair), (gfx::CLASS_WARRIOR, 1, 3));
        // 默认空手、布衣 0。
        assert_eq!(app.self_looks(), PlayerLooks {
            class_id: 0, gender: 1, hair: 3, weapon: -1, weapon_effect: 0, armour: 0, wing_effect: 0,
        });

        // 进图装备槽同步：武器槽 0（祈祷之刃 shape 13）+ 衣服槽 1（天龙不死圣铠 shape 10, effect 2）。
        let item = |unique_id, item_index, name: &str, image, current_dura, grade, shape, effect| {
            UserItemView {
                unique_id, item_index, name: name.into(), image, count: 1,
                current_dura, max_dura: 30, grade, shape, effect,
                ..Default::default()
            }
        };
        app.handle_event(Ok(ServerMessage::EquippedItem {
            slot: 0, item: item(1, 1, "祈祷之刃", 54, 20, 2, 13, 0),
        }));
        app.handle_event(Ok(ServerMessage::EquippedItem {
            slot: 1, item: item(2, 45, "天龙不死圣铠", 595, 30, 5, 10, 2),
        }));
        let looks = app.self_looks();
        assert_eq!((looks.weapon, looks.weapon_effect, looks.armour, looks.wing_effect), (13, 0, 10, 2));

        // 自己走一步：UserLocation 合成行走动画；两格合成奔跑；远距离传送不播走路。
        let before = Instant::now();
        app.handle_event(Ok(ServerMessage::UserLocation { x: 101, y: 100, direction: 2 }));
        let anim = app.game.self_anim.expect("行走应设置动作");
        assert_eq!((anim.action, anim.from), (ACT_WALKING, (100, 100)));
        assert!(anim.at >= before);
        app.handle_event(Ok(ServerMessage::UserLocation { x: 103, y: 100, direction: 2 }));
        assert_eq!(app.game.self_anim.map(|a| (a.action, a.from)), Some((ACT_RUNNING, (101, 100))));
        app.handle_event(Ok(ServerMessage::UserLocation { x: 288, y: 616, direction: 0 }));
        assert!(app.game.self_anim.is_none(), "传送/复活归位不播行走");
        assert_eq!((app.game.x, app.game.y), (288, 616));

        // 其他玩家登场带外观；PlayerUpdate 换装；走/跑/攻击/受击同步动作。
        app.handle_event(Ok(ServerMessage::ObjectPlayer(protocol::ObjectPlayerPacket {
            object_id: 9, name: "路人".into(), class_id: gfx::CLASS_ARCHER, gender: 0, level: 30,
            x: 110, y: 110, direction: 4, hair: 1, weapon: 203, weapon_effect: 4,
            armour: 5, wing_effect: 1,
        })));
        let p = app.game.others.get(&9).unwrap();
        assert_eq!((p.looks.class_id, p.looks.weapon, p.looks.armour, p.looks.wing_effect),
            (gfx::CLASS_ARCHER, 203, 5, 1));
        app.handle_event(Ok(ServerMessage::PlayerUpdate {
            object_id: 9, weapon: 7, weapon_effect: 0, armour: 3, wing_effect: 0,
        }));
        assert_eq!(app.game.others[&9].looks.weapon, 7);
        app.handle_event(Ok(ServerMessage::ObjectWalk { object_id: 9, x: 111, y: 110, direction: 2 }));
        {
            let p = &app.game.others[&9];
            assert_eq!((p.x, p.y, p.direction, p.action, p.move_from),
                (111, 110, 2, ACT_WALKING, (110, 110)));
        }
        app.handle_event(Ok(ServerMessage::ObjectRun { object_id: 9, x: 113, y: 110, direction: 2 }));
        assert_eq!((app.game.others[&9].action, app.game.others[&9].move_from),
            (ACT_RUNNING, (111, 110)));
        app.handle_event(Ok(ServerMessage::ObjectAttack {
            object_id: 9, x: 113, y: 110, direction: 2, spell: 0, level: 1, kind: 0,
        }));
        assert_eq!(app.game.others[&9].action, ACT_ATTACK1);
        app.handle_event(Ok(ServerMessage::ObjectStruck {
            object_id: 9, attacker_id: 1, x: 113, y: 110, direction: 2,
        }));
        assert_eq!(app.game.others[&9].action, ACT_STRUCK);

        // 自己也响应攻击/受击广播。
        app.handle_event(Ok(ServerMessage::ObjectAttack {
            object_id: 1, x: 288, y: 616, direction: 6, spell: 0, level: 1, kind: 0,
        }));
        assert_eq!(app.game.direction, 6);
        assert_eq!(app.game.self_anim.map(|a| a.action), Some(ACT_ATTACK1));
        app.handle_event(Ok(ServerMessage::ObjectStruck {
            object_id: 1, attacker_id: 7, x: 288, y: 616, direction: 2,
        }));
        assert_eq!(app.game.self_anim.map(|a| a.action), Some(ACT_STRUCK));
        // 其他玩家 ObjectDied 后离场。
        app.handle_event(Ok(ServerMessage::ObjectDied {
            object_id: 9, x: 113, y: 110, direction: 2, kind: 0,
        }));
        assert!(app.game.others.get(&9).is_none());
    }

    fn open_grid(width: usize, height: usize) -> MapGrid {
        MapGrid { width, height, walkable: vec![true; width * height], cells: Vec::new() }
    }

    #[test]
    fn astar_finds_eight_direction_path_and_respects_walls() {
        let grid = open_grid(10, 10);
        // 直线：正交步长为 10，5 步到 (5,0)
        let path = find_path(&grid, (0, 0), (5, 0)).unwrap();
        assert_eq!(path.len(), 5);
        assert_eq!(path.last(), Some(&(5, 0)));
        // 对角线：3 步到 (3,3)
        let path = find_path(&grid, (0, 0), (3, 3)).unwrap();
        assert_eq!(path.len(), 3);
        assert_eq!(path.last(), Some(&(3, 3)));
        // 起点即终点返回空路径
        assert_eq!(find_path(&grid, (2, 2), (2, 2)), Some(Vec::new()));
        // 越界/目标不可走返回 None
        assert_eq!(find_path(&grid, (0, 0), (10, 10)), None);
        // 竖墙隔开时不可达
        let mut walled = open_grid(10, 10);
        for y in 0..10 { walled.walkable[y * 10 + 5] = false; }
        assert_eq!(find_path(&walled, (0, 0), (9, 0)), None);
        // 斜穿墙角被禁止：(0,0)->(1,1) 需 (1,0) 与 (0,1) 均可走
        let mut corner = open_grid(3, 3);
        corner.walkable[1] = false; // (1,0) 不可走
        let path = find_path(&corner, (0, 0), (1, 1)).unwrap();
        assert!(path.len() > 1, "不允许从 (0,0) 斜穿到 (1,1)");
    }

    #[test]
    fn auto_path_consumes_waypoints_and_manual_input_clears_it() {
        let mut app = test_app();
        app.screen = Screen::Game;
        app.game.grid = Some(Arc::new(open_grid(20, 20)));
        app.game.x = 0; app.game.y = 0;
        app.start_auto_path(3, 0);
        assert_eq!(app.auto_path.len(), 3);
        // 收到位置回包推进：走到第 1 个点后出队
        app.handle_event(Ok(ServerMessage::UserLocation { x: 1, y: 0, direction: 2 }));
        app.update_mouse_movement(Instant::now() + Duration::from_millis(700));
        assert_eq!(app.auto_path.first(), Some(&(2, 0)));
        // 手动按住鼠标中断寻路
        app.mouse_left = true;
        app.update_mouse_movement(Instant::now() + Duration::from_millis(1400));
        assert!(app.auto_path.is_empty());
    }

    #[test]
    fn attack_target_locks_near_monster_and_chases_far_one() {
        let mut app = test_app();
        app.screen = Screen::Game;
        app.game.grid = Some(Arc::new(open_grid(20, 20)));
        app.game.x = 5; app.game.y = 5;
        // 近身：锁定并立即进入攻击冷却
        app.attack_target(1, 6, 5);
        assert_eq!(app.game.target, Some(1));
        assert_eq!(app.game.direction, 2);
        assert!(app.next_attack_at > Instant::now());
        assert!(app.auto_path.is_empty());
        // 远处：设置目标并寻路靠近，不立即进入攻击冷却
        app.game.target = None;
        app.next_attack_at = Instant::now();
        app.attack_target(2, 12, 5);
        assert_eq!(app.game.target, Some(2));
        assert!(!app.auto_path.is_empty(), "远处目标应触发寻路靠近");
    }

    #[test]
    fn auto_attack_respects_cooldown_and_releases_dead_or_distant_target() {
        let mut app = test_app();
        app.screen = Screen::Game;
        app.game.x = 5; app.game.y = 5;
        app.game.monsters.insert(10, MonsterView {
            name: "半兽人".into(), x: 6, y: 5, hp: 40, max_hp: 40, buffs: vec![], level: 0,
            image: 3, ai: 9, rarity: 0, direction: 6, stage: 0, dead: false, action: ACT_STANDING,
            action_at: Instant::now(), stand_phase_ms: 0, move_from: (6, 5),
        });
        app.game.target = Some(10);
        let t0 = Instant::now();
        app.next_attack_at = t0 + Duration::from_millis(600);
        // 冷却未到：节拍不变
        app.update_auto_attack(t0);
        assert_eq!(app.next_attack_at, t0 + Duration::from_millis(600));
        // 冷却到：推进节拍（朝目标方向）
        app.update_auto_attack(t0 + Duration::from_millis(700));
        assert_eq!(app.next_attack_at, t0 + Duration::from_millis(700) + Duration::from_millis(600));
        assert_eq!(app.game.direction, 2);
        assert_eq!(app.game.target, Some(10));
        // 目标死亡：解除锁定
        if let Some(m) = app.game.monsters.get_mut(&10) { m.dead = true; }
        app.update_auto_attack(t0 + Duration::from_millis(1400));
        assert_eq!(app.game.target, None);
    }

    #[test]
    fn archer_uses_max_attack_range_and_ranged_cooldown() {
        let mut app = test_app();
        app.screen = Screen::Game;
        app.game.grid = Some(Arc::new(open_grid(20, 20)));
        app.game.x = 5; app.game.y = 5;
        app.game.class_id = 4;
        app.game.equipment.push(Some((0, UserItemView {
            name: "木弓".into(), item_index: 298, shape: 200, ..Default::default()
        })));
        assert_eq!(app.attack_range(), 9, "弓手装备弓应使用原版最大射程");
        // 7 格远：直接远程攻击，不需要寻路靠近。
        app.attack_target(11, 12, 5);
        assert_eq!(app.game.target, Some(11));
        assert!(app.auto_path.is_empty(), "射程内目标不应触发寻路");
        assert!(app.next_attack_at > Instant::now());
        // 战士仍为近战 1 格，超距时寻路。
        app.game.class_id = 0;
        assert_eq!(app.attack_range(), 1);
        app.game.target = None;
        app.next_attack_at = Instant::now();
        app.attack_target(12, 12, 5);
        assert!(!app.auto_path.is_empty());
    }

    #[test]
    fn stats_packet_drives_attack_speed() {
        let mut app = test_app();
        app.game.level = 30;
        app.handle_event(Ok(ServerMessage::CharacterStats(CharacterStatsView {
            attack_speed: 5, ..Default::default()
        })));
        // 1400 - (5*60 + min(370, 30*14)) = 730ms
        assert_eq!(app.game.attack_speed_ms, 730);
        assert_eq!(app.attack_cooldown(), Duration::from_millis(730));
    }

    #[test]
    fn object_health_packet_refreshes_monster_hp_bar() {
        let mut app = test_app();
        app.handle_event(Ok(ServerMessage::ObjectMonster(ObjectMonsterPacket {
            object_id: 7, name: "沃玛战士".into(), image: 12, x: 3, y: 4,
            hp: 120, max_hp: 120, ..Default::default()
        })));
        assert_eq!(app.game.monsters.get(&7).map(|m| (m.hp, m.max_hp)), Some((120, 120)));
        // 服务端按百分比同步血量（半血 50%）
        app.handle_event(Ok(ServerMessage::ObjectHealth { object_id: 7, percent: 50, expire: 0 }));
        assert_eq!(app.game.monsters.get(&7).map(|m| m.hp), Some(60));
        // 受击飘字继续扣血
        app.handle_event(Ok(ServerMessage::DamageIndicator { damage: 10, kind: 0, object_id: 7 }));
        assert_eq!(app.game.monsters.get(&7).map(|m| m.hp), Some(50));
    }

    #[test]
    fn spell_cast_effect_table_follows_crystal_player_object() {
        // FireBall：Magic 0 起 10 帧、600ms，跟随施法者。
        assert_eq!(spell_cast_effects(31, 0), vec![
            cast_fx("Magic", 0, 10, 600),
        ]);
        // Healing：Magic 200。
        assert_eq!(spell_cast_effects(61, 0), vec![cast_fx("Magic", 200, 10, 600)]);
        // ThunderBolt：Magic2 20 起 3 帧、300ms。
        assert_eq!(spell_cast_effects(36, 0), vec![cast_fx("Magic2", 20, 3, 300)]);
        // Haste：跟随方向偏移 `2140 + dir * 10`，6 帧。
        assert_eq!(spell_cast_effects(93, 3), vec![cast_fx("Magic2", 2170, 6, 600)]);
        // MoonMist：固定在地图格（Magic3 680、25 帧、1800ms）。
        assert_eq!(spell_cast_effects(106, 2), vec![cell_fx("Magic3", 680, 25, 1800, 0)]);
        // SlashingBurst：地图格 + 方向偏移 + 延迟 300ms。
        assert_eq!(spell_cast_effects(15, 2), vec![cell_fx("Magic2", 1720, 9, 900, 300)]);
        // CounterAttack：两条特效（Magic 方向偏移 + Magic3 140）。
        assert_eq!(spell_cast_effects(14, 1), vec![
            cast_fx("Magic", 3490, 10, 1000),
            cast_fx("Magic3", 140, 2, 200),
        ]);
        // 原版无施法特效的技能与未知技能为空。
        assert!(spell_cast_effects(64, 0).is_empty(), "SoulFireBall 只有音效");
        assert!(spell_cast_effects(79, 0).is_empty(), "Reincarnation 无特效");
        assert!(spell_cast_effects(200, 0).is_empty());
    }

    #[test]
    fn spell_cast_sound_table_follows_crystal() {
        assert_eq!(spell_cast_sounds(31, 0), vec![20310], "FireBall");
        assert_eq!(spell_cast_sounds(9, 0), vec![20090], "LionRoar 男");
        assert_eq!(spell_cast_sounds(9, 1), vec![20091], "LionRoar 女");
        assert_eq!(spell_cast_sounds(14, 0), vec![20145], "CounterAttack +5");
        assert_eq!(spell_cast_sounds(154, 0), vec![20340], "FireBounce 借 GreatFireBall");
        assert_eq!(spell_cast_sounds(64, 0), vec![20640], "SoulFireBall 仅音效");
        assert!(spell_cast_sounds(36, 0).is_empty(), "ThunderBolt 无音效");
        assert!(spell_cast_sounds(47, 0).is_empty(), "FlameDisruptor 无音效");
        assert!(spell_cast_sounds(133, 0).is_empty(), "PoisonShot 无音效");
        assert!(spell_cast_sounds(0, 0).is_empty());
    }

    #[test]
    fn spell_fx_frame_timing_and_expiry() {
        let at = Instant::now();
        let fx = SpellFx {
            lib: "Magic", base: 0, count: 10, duration_ms: 600, delay_ms: 0,
            anchor_id: 0, x: 0, y: 0, at,
        };
        let at_ms = |ms| at + Duration::from_millis(ms);
        assert_eq!(fx.current_frame(at), Some(0));
        assert_eq!(fx.current_frame(at_ms(59)), Some(0));
        assert_eq!(fx.current_frame(at_ms(60)), Some(1), "每 60ms 切一帧");
        assert_eq!(fx.current_frame(at_ms(599)), Some(9));
        assert_eq!(fx.current_frame(at_ms(600)), None, "播完即结束");
        assert!(fx.expired(at_ms(600)));
        // 延迟特效：延迟期间不显示，延迟结束后从第 0 帧开始计时。
        let delayed = SpellFx { delay_ms: 300, ..fx.clone() };
        assert_eq!(delayed.current_frame(at_ms(299)), None);
        assert_eq!(delayed.current_frame(at_ms(300)), Some(0));
        assert_eq!(delayed.current_frame(at_ms(359)), Some(0));
        assert_eq!(delayed.current_frame(at_ms(360)), Some(1));
        assert!(!delayed.expired(at_ms(899)));
        assert!(delayed.expired(at_ms(900)), "延迟 300ms + 时长 600ms 共 900ms");
    }

    #[test]
    fn self_magic_cast_plays_spell_action_and_dedupes_object_magic() {
        let mut app = test_app();
        app.game.object_id = 5;
        app.game.x = 10; app.game.y = 10; app.game.direction = 2;
        app.handle_event(Ok(ServerMessage::Magic {
            spell: 31, target_id: 0, x: 0, y: 0, cast: true, level: 0,
            secondary_target_ids: Vec::new(),
        }));
        let anim = app.game.self_anim.expect("施法应设置施法动作");
        assert_eq!(anim.action, ACT_SPELL);
        assert_eq!(anim.from, (10, 10));
        assert_eq!(app.game.spell_effects.len(), 1);
        let fx = &app.game.spell_effects[0];
        assert_eq!((fx.lib, fx.base, fx.count, fx.anchor_id), ("Magic", 0, 10, 5));
        // 紧随其后的同一次施法 ObjectMagic 不应重复生成特效或重置动作。
        let before = app.game.spell_effects.len();
        app.handle_event(Ok(ServerMessage::ObjectMagic {
            object_id: 5, x: 10, y: 10, direction: 2, spell: 31, target_id: 0,
            target_x: 0, target_y: 0, cast: true, level: 0, self_broadcast: false,
            secondary_target_ids: Vec::new(),
        }));
        assert_eq!(app.game.spell_effects.len(), before, "MagicCast/ObjectMagic 同一次施法应去重");
        // 紧接着的第二次真实施法仍应触发（去重只消耗一次配对包）。
        app.handle_event(Ok(ServerMessage::Magic {
            spell: 31, target_id: 0, x: 0, y: 0, cast: true, level: 0,
            secondary_target_ids: Vec::new(),
        }));
        assert_eq!(app.game.spell_effects.len(), before + 1, "新的施法应再次生成特效");
        app.game.spell_effects.truncate(before);
        // 过期后 tick 清理。
        let past = Instant::now().checked_sub(Duration::from_millis(700)).unwrap();
        app.game.spell_effects[0].at = past;
        app.tick_animation_at(Instant::now());
        assert!(app.game.spell_effects.is_empty());
        // 地图格特效（MoonMist）：anchor_id 为 0，方向取 ObjectMagic。
        app.handle_event(Ok(ServerMessage::ObjectMagic {
            object_id: 5, x: 10, y: 10, direction: 4, spell: 106, target_id: 0,
            target_x: 0, target_y: 0, cast: true, level: 0, self_broadcast: false,
            secondary_target_ids: Vec::new(),
        }));
        assert_eq!(app.game.direction, 4);
        assert_eq!(app.game.spell_effects.len(), 1);
        let fx = &app.game.spell_effects[0];
        assert_eq!((fx.lib, fx.base, fx.count, fx.anchor_id), ("Magic3", 680, 25, 0));
        assert_eq!((fx.x, fx.y), (10, 10));
    }

    #[test]
    fn other_player_object_magic_plays_cast_action_and_follows_caster() {
        let mut app = test_app();
        app.game.object_id = 5;
        app.game.others.insert(9, OtherPlayer {
            name: "法师".into(), x: 3, y: 4, direction: 0,
            looks: PlayerLooks { gender: 1, ..Default::default() },
            ..Default::default()
        });
        app.handle_event(Ok(ServerMessage::ObjectMagic {
            object_id: 9, x: 7, y: 8, direction: 6, spell: 93, target_id: 0,
            target_x: 0, target_y: 0, cast: true, level: 0, self_broadcast: false,
            secondary_target_ids: Vec::new(),
        }));
        let p = app.game.others.get(&9).unwrap();
        assert_eq!((p.x, p.y, p.direction, p.action), (7, 8, 6, ACT_SPELL));
        assert_eq!(app.game.spell_effects.len(), 1);
        let fx = &app.game.spell_effects[0];
        assert_eq!((fx.lib, fx.base, fx.count, fx.anchor_id), ("Magic2", 2200, 6, 9));
        assert_eq!((fx.x, fx.y), (7, 8));
    }

    #[test]
    fn trade_packets_drive_dialog_state() {
        let mut app = test_app();
        app.screen = Screen::Game;
        app.game.name = "测试侠".into();
        app.game.gold = 5000;
        // 收到邀请 → 弹出 Yes/No 确认框；确认后本地尚未进入交易。
        app.handle_event(Ok(ServerMessage::TradeRequest { name: "对手".into() }));
        assert!(matches!(app.confirm_box.as_ref().map(|c| &c.action),
                         Some(ConfirmAction::TradeInvite)));
        app.confirm_message_box(true);
        assert!(app.confirm_box.is_none());
        assert!(!app.game.trade_active, "接受前尚未进入交易");
        // S.TradeAccept 打开交易窗口并初始化双方 10 格。
        app.handle_event(Ok(ServerMessage::TradeAccept { name: "对手".into() }));
        assert!(app.game.trade_active);
        assert_eq!(app.game.trade_partner, "对手");
        assert_eq!(app.game.trade_items.len(), TRADE_SLOTS);
        assert_eq!(app.game.guest_items.len(), TRADE_SLOTS);
        // 对方放入物品与金币并解除锁定。
        app.game.trade_locked = true;
        app.handle_event(Ok(ServerMessage::TradeItem {
            trade_items: vec![Some(UserItemView {
                unique_id: 9001, name: "木剑".into(), item_index: 221, count: 1, ..Default::default()
            })],
        }));
        assert_eq!(app.game.guest_items.len(), TRADE_SLOTS);
        assert_eq!(app.game.guest_item(0).map(|i| i.unique_id), Some(9001));
        assert!(!app.game.trade_locked);
        app.handle_event(Ok(ServerMessage::TradeGold { amount: 1234 }));
        assert_eq!(app.game.guest_gold, 1234);
        // 自己放入物品：背包 from=1 移到交易栏 to=3。
        app.game.inventory = vec![
            UserItemView { unique_id: 1, item_index: 658, count: 5, ..Default::default() },
            UserItemView { unique_id: 2, item_index: 221, count: 1, ..Default::default() },
        ];
        app.handle_event(Ok(ServerMessage::DepositTradeItem { from: 1, to: 3, success: true }));
        assert_eq!(app.game.inventory.len(), 1);
        assert_eq!(app.game.trade_item(3).map(|i| i.unique_id), Some(2));
        // 失败回包不移动物品。
        app.handle_event(Ok(ServerMessage::DepositTradeItem { from: 0, to: 4, success: false }));
        assert_eq!(app.game.inventory.len(), 1);
        assert!(app.game.trade_item(4).is_none());
        // 取回：交易栏 from=3 插回背包 to=1。
        app.handle_event(Ok(ServerMessage::RetrieveTradeItem { from: 3, to: 1, success: true }));
        assert!(app.game.trade_item(3).is_none());
        assert_eq!(app.game.inventory.len(), 2);
        assert_eq!(app.game.inventory[1].unique_id, 2);
        // 自己放金币：LoseGold 扣钱并记入交易栏金额。
        app.handle_event(Ok(ServerMessage::LoseGold { gold: 600 }));
        assert_eq!(app.game.gold, 4400);
        assert_eq!(app.game.trade_gold, 600);
        // S.TradeCancel{Unlock=true} 仅解锁；Unlock=false 关闭交易。
        app.game.trade_locked = true;
        app.handle_event(Ok(ServerMessage::TradeCancel { unlock: true }));
        assert!(app.game.trade_active);
        assert!(!app.game.trade_locked);
        app.handle_event(Ok(ServerMessage::TradeCancel { unlock: false }));
        assert!(!app.game.trade_active);
        assert!(app.game.trade_items.is_empty());
        // S.TradeConfirm 关闭交易界面。
        app.handle_event(Ok(ServerMessage::TradeAccept { name: "对手".into() }));
        app.handle_event(Ok(ServerMessage::TradeConfirm));
        assert!(!app.game.trade_active);
        assert!(app.game.trade_partner.is_empty());
    }

    #[test]
    fn trade_gold_input_and_escape_cancel() {
        let mut app = test_app();
        app.screen = Screen::Game;
        app.game.gold = 100;
        app.open_input_box("输入交易金币", "", InputAction::TradeGold);
        app.on_text("250");
        app.confirm_input_box();
        assert!(app.input_box.is_none());
        assert!(!app.game.chat.iter().any(|c| c.contains("有效的金币")));
        app.open_input_box("输入交易金币", "", InputAction::TradeGold);
        app.on_text("abc");
        app.confirm_input_box();
        assert!(app.game.chat.iter().any(|c| c.contains("有效的金币")));
        // ESC 关闭交易窗口并取消交易。
        app.game.begin_trade("对手".into());
        assert!(!app.escape_pressed());
        assert!(!app.game.trade_active);
        assert!(app.game.chat.iter().any(|c| c.contains("已取消交易")));
    }
}
