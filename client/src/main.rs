//! RustCrystal SDL3 客户端。
//!
//! 登录/选人界面读取原版 Crystal 的 `.Lib` 图库（ChrSel / Title / Prguse），
//! 按 C# LoginScene / SelectScene 的索引绘制动画与按钮；进入游戏后保留
//! 地图、战斗、背包、技能、NPC 对话等纵切玩法。

mod audio;
mod config;
mod gfx;
mod ui;

use audio::SoundEngine;
use gfx::{Resources, FLOOR_ITEMS_LIB};
use rustcrystal_common::data::{is_guard_ai, MapGrid};
use rustcrystal_common::library::LibFrame;
use rustcrystal_common::scripts;
use rustcrystal_common::protocol::{
    self, CharacterStatsView, ClientMagicView, ClientMessage, FriendView, GuildRankView,
    game_data_kind, ids::panel_type, GuildStatusView, ItemDataView, MailView, MapInfoPacket,
    MapRecordView, MonsterDataView, NpcDataView, ObjectItemPacket, SelectInfo, SpawnPointView,
    ServerMessage, UserItemView, WorldMapIconView,
};
use sdl3::event::Event;
use sdl3::keyboard::{Keycode, Mod};
use sdl3::mouse::MouseButton;
use sdl3::pixels::Color;
use sdl3::rect::Rect;
use sdl3::render::Canvas;
use sdl3::video::Window;
#[cfg(test)]
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const SCREEN_W: u32 = 1024;
const SCREEN_H: u32 = 768;

/// 技能 ID 常量（C# `Spell` 枚举，与 `server/src/magic.rs` 的 `spell` 模块一致）。
/// 仅列客户端 UI 需要区分的武器技能/被动剑术。
mod spell {
    pub const FENCING: u8 = 1;
    pub const SLAYING: u8 = 2;
    pub const THRUSTING: u8 = 3;
    pub const HALF_MOON: u8 = 4;
    pub const TWIN_DRAKE_BLADE: u8 = 6;
    pub const FLAMING_SWORD: u8 = 8;
    pub const CROSS_HALF_MOON: u8 = 10;
    pub const COUNTER_ATTACK: u8 = 14;
    pub const MENTAL_STATE: u8 = 19;
    pub const SPIRIT_SWORD: u8 = 62;
    pub const FATAL_SWORD: u8 = 91;
    pub const DOUBLE_SLASH: u8 = 92;
    pub const MP_EATER: u8 = 101;
    pub const HEMORRHAGE: u8 = 104;
    pub const FOCUS: u8 = 121;
    pub const MEDITATION: u8 = 126;
}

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
/// 背包定长槽位（快捷栏 0..6 + 背包 6..86，空格占位不压缩下标）。
const BAG_SLOTS: usize = 86;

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
const MIN_ACCOUNT_ID_LENGTH: usize = 3;
const MAX_ACCOUNT_ID_LENGTH: usize = 15;
const MIN_PASSWORD_LENGTH: usize = 5;
const MAX_PASSWORD_LENGTH: usize = 15;
const MAX_CHARACTER_NAME_LENGTH: usize = 15;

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

/// 入站队列上限：进图时上千个 ObjectMonster 包也在此预算内；写满后网络线程阻塞读 socket，
/// 形成对服务端的背压（服务端出站队列本身有界），不会无限占用客户端内存。
const NET_INBOUND_CAPACITY: usize = 4096;
/// 出站队列上限：UI 发送不阻塞；队列满/写线程退出时丢弃并记日志。
const NET_OUTBOUND_CAPACITY: usize = 256;
/// 每帧处理入站消息的时间预算与条数上限：初始化大包分摊到多帧，避免单帧卡顿。
const NETWORK_PUMP_BUDGET: Duration = Duration::from_millis(6);
const NETWORK_PUMP_MAX_EVENTS: usize = 256;

struct NetClient {
    outbound: SyncSender<Vec<u8>>,
    inbound: Receiver<Result<ServerMessage, String>>,
    /// 网络线程 → SDL 主循环的唤醒标记：置位时已向 SDL 事件队列推送 NetworkWake。
    wake_pending: Arc<AtomicBool>,
}

/// SDL 自定义事件：网络线程收到入站数据后用它唤醒处于阻塞等待的主循环。
struct NetworkWake;

impl NetClient {
    /// 测试用：无 SDL 唤醒事件源。
    #[cfg(test)]
    fn connect(host: &str, port: u16) -> Result<Self, String> {
        Self::connect_with_wake(host, port, None)
    }

    fn connect_with_wake(
        host: &str,
        port: u16,
        wake: Option<sdl3::event::EventSender>,
    ) -> Result<Self, String> {
        let mut stream = TcpStream::connect((host, port))
            .map_err(|e| format!("连接 {host}:{port} 失败：{e}"))?;
        stream.set_nodelay(true).ok();
        let mut reader = stream.try_clone().map_err(|e| e.to_string())?;
        let (outbound, outgoing_rx) = mpsc::sync_channel::<Vec<u8>>(NET_OUTBOUND_CAPACITY);
        let (inbound_tx, inbound) =
            mpsc::sync_channel::<Result<ServerMessage, String>>(NET_INBOUND_CAPACITY);
        let wake_pending = Arc::new(AtomicBool::new(false));

        thread::spawn(move || {
            for bytes in outgoing_rx {
                if stream.write_all(&bytes).is_err() { break; }
            }
        });
        let reader_wake = Arc::clone(&wake_pending);
        thread::spawn(move || {
            let mut buffer = Vec::new();
            let mut chunk = [0u8; 8192];
            let notify = |pending: &Arc<AtomicBool>| {
                if let Some(sender) = &wake {
                    // 合并唤醒：同一批尚未被 UI 消费的消息只推一个 SDL 事件。
                    if !pending.swap(true, Ordering::AcqRel) {
                        let _ = sender.push_custom_event(NetworkWake);
                    }
                }
            };
            loop {
                match reader.read(&mut chunk) {
                    Ok(0) => {
                        let _ = inbound_tx.send(Err("服务器已关闭连接".into()));
                        notify(&reader_wake);
                        break;
                    }
                    Ok(n) => {
                        buffer.extend_from_slice(&chunk[..n]);
                        let frames = match protocol::take_frames(&mut buffer) {
                            Ok(frames) => frames,
                            Err(e) => {
                                let _ = inbound_tx.send(Err(e));
                                notify(&reader_wake);
                                break;
                            }
                        };
                        for (id, body) in frames {
                            match protocol::decode_server(id, &body) {
                                Ok(Some(message)) => {
                                    // 队列满时阻塞等待 UI 消费：socket 不再读取，形成背压。
                                    if inbound_tx.send(Ok(message)).is_err() { return; }
                                    notify(&reader_wake);
                                }
                                Ok(None) => {}
                                Err(e) => {
                                    let _ = inbound_tx.send(Err(format!("解析包 {id} 失败：{e}")));
                                    notify(&reader_wake);
                                }
                            }
                        }
                    }
                    Err(e) => {
                        let _ = inbound_tx.send(Err(format!("读包失败：{e}")));
                        notify(&reader_wake);
                        break;
                    }
                }
            }
        });
        Ok(Self { outbound, inbound, wake_pending })
    }

    fn send(&self, message: ClientMessage) {
        match message.try_encode() {
            Ok(bytes) => {
                // UI 线程不能被网络写阻塞：队列满/写线程退出时丢弃并记录。
                if self.outbound.try_send(bytes).is_err() {
                    eprintln!("[网络] 发送队列已满或写线程已退出，消息被丢弃");
                }
            }
            Err(error) => eprintln!("[网络] 消息编码失败，未发送：{error}"),
        }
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
    /// 自己是否处于死亡状态（C# `User.Dead`）。死亡期间禁止移动、攻击和施法。
    dead: bool,
    /// 收到 `S.Death` 的时刻：死亡动画播完后弹原版 `DiedTip` 复活确认框。
    dead_at: Option<Instant>,
    /// 本次死亡是否已弹过 `DiedTip`（对应 C# `ShowReviveMessage`，复活后复位）。
    revive_prompted: bool,
    /// 攻击模式 / 宠物模式（C# `AttackMode` / `PetMode`，来自 `S.ChangeAMode` / `S.ChangePMode`）。
    a_mode: u8,
    p_mode: u8,
    /// 自己的名字颜色（C# `User.NameColour`，ARGB，来自 `S.ColourChanged`）。
    name_colour: Option<u32>,
    /// 自己是否隐身（C# `User.Hidden`，`S.ObjectHidden`）：实体绘制时半透明。
    hidden: bool,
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
    /// 当前等级升级所需经验（C# `User.MaxExperience`，`S.LevelChanged` 下发；无属性面板时作兜底）。
    max_experience: i64,
    gold: u32,
    /// 珍珠余额（C# `CharacterInfo.PearlCount`，`S.UpdateIntelligentCreatureList`）。
    pearl_count: i32,
    /// 当前攻击间隔（毫秒，来自角色属性面板公式 1400 - 攻速*60 - min(370, 等级*14)）。
    attack_speed_ms: u32,
    target: Option<u32>,
    chat: Vec<String>,
    /// 与 `chat` 等长的消息类型（C# `ChatType`，0 普通 / 1 喊话 / 2 系统 / 3 提示）。
    chat_types: Vec<u8>,
    inventory: Vec<UserItemView>,
    equipment: Vec<Option<(u8, UserItemView)>>,
    magics: Vec<ClientMagicView>,
    /// 各技能冷却时长（C# `ClientMagic.Delay`，`S.MagicDelay` 在技能升级后下发）。
    magic_delay_ms: HashMap<u8, i64>,
    /// 各技能最近一次成功施放时刻（C# `ClientMagic.CastTime`，来自 `S.Magic{Cast=true}` / `S.MagicCast`），
    /// 本地据此在 `CastTime + Delay` 内阻止重复施法并提示剩余秒数（C# `GameScene.UseMagic` / `UseSpell`）。
    magic_cast_at: HashMap<u8, Instant>,
    /// 服务端 `S.SpellToggle` 已激活的武器技能（C# `User.Slaying / TwinDrakeBlade / FlamingSword` 等），
    /// 下一次近战攻击按原版 `PlayerObject` 优先级写入 `C.Attack.Spell`。
    weapon_spells: HashSet<u8>,
    /// 武器技能开关本地状态（刺杀(3)/半月(4)/十字半月(10)/双刀(92)，C# `User.Thrusting`
    /// 等本地 bool）：切换型技能服务端不回发 `S.SpellToggle`，客户端自行翻转维护，
    /// 供技能栏角标与下次翻转使用。
    toggle_states: HashSet<u8>,
    ground_items: HashMap<u32, ObjectItemPacket>,
    ground_gold: HashMap<u32, (u32, i32, i32)>,
    stats: Option<CharacterStatsView>,
    buffs: Vec<(u8, String, Instant)>,
    selected_item: Option<u64>,
    npc_dialog: Option<NpcDialog>,
    last_npc_object_id: Option<u32>,
    /// 服务端下发的 NPC 定义表（对应原版 `GameScene.NPCInfoList`，用于 `[NPC:idx]` 富链接）。
    npc_info: HashMap<i32, NpcDataView>,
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
    /// 账号仓储面板（C# `StorageDialog` / `S.UserStorage`）：空格用 `UserItemView::default()` 占位，
    /// 保持与服务端一致的槽位下标，不压缩数组。
    storage_open: bool,
    storage: Vec<UserItemView>,
    /// 当前选中的仓储格下标（用于先选背包物品再点空格存入，或先选仓储物品再点背包空格取回）。
    storage_selected: Option<usize>,
}

impl GameState {
    /// 本次近战攻击使用的武器技能（C# `PlayerObject.cs:1372-1450`）：
    /// 依次按 Slaying → Thrusting → HalfMoon → CrossHalfMoon → DoubleSlash →
    /// TwinDrakeBlade → FlamingSword 覆盖，取优先级最高者；Slaying/TwinDrakeBlade/
    /// FlamingSword 是一次性标记，发出后立即清除（服务端 `Attack` 也会清除）。
    pub(crate) fn take_attack_spell(&mut self) -> u8 {
        const ORDER: [u8; 7] = [2, 3, 4, 10, 92, 6, 8];
        let mut chosen = 0u8;
        for sp in ORDER {
            if self.weapon_spells.contains(&sp) {
                chosen = sp;
            }
        }
        if matches!(chosen, 2 | 6 | 8) {
            self.weapon_spells.remove(&chosen);
        }
        chosen
    }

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
struct NpcDialog {
    object_id: u32,
    lines: Vec<String>,
    scroll: usize,
    big_scroll: usize,
    goods_open: bool,
    goods: Vec<UserItemView>,
    /// 商品表下标的显示顺序：普通购买按模板去重，买回/二手商店不去重。
    display_goods: Vec<usize>,
    panel_type: u8,
    rate: f32,
    hide_added_stats: bool,
    /// 珍珠商店（C# `NPCGoodsDialog.UsePearls`）：价格显示珍珠、购买按珍珠余额校验。
    use_pearls: bool,
    goods_start: usize,
    goods_selected: Option<usize>,
    /// 同一模板有多条商品记录（例如 1/5/10 个一组的药）时弹出的子列表。
    sub_open: bool,
    sub_goods: Vec<usize>,
    sub_start: usize,
    sub_selected: Option<usize>,
    /// 出售/修理面板（原版 NPCDropDialog）。
    drop_open: bool,
    drop_type: u8,
    drop_selected: Option<u64>,
    drop_hold: bool,
}

impl NpcDialog {
    fn new(object_id: u32, lines: Vec<String>) -> Self {
        Self {
            object_id, lines, scroll: 0, big_scroll: 0,
            goods_open: false, goods: Vec::new(), display_goods: Vec::new(),
            panel_type: 0, rate: 1.0, hide_added_stats: false, use_pearls: false,
            goods_start: 0, goods_selected: None,
            sub_open: false, sub_goods: Vec::new(), sub_start: 0, sub_selected: None,
            drop_open: false, drop_type: 0, drop_selected: None, drop_hold: false,
        }
    }
}

/// 原版 `MirAmountBox`：购买数量输入框。
#[derive(Clone, Debug)]
struct AmountBoxState {
    title: String,
    image: u16,
    value: String,
    min: u32,
    max: u32,
    action: AmountAction,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum AmountAction {
    BuyItem { item_index: u64, panel_type: u8 },
    /// Shift+左键拆分堆叠（`C.SplitItem`；原版 `MirItemCell` SplitAmount）。
    SplitItem { grid: u8, unique_id: u64, max: u32 },
    /// 选中堆叠物品后点击地图丢弃（`C.DropItem`；原版 `GameScene` DropAmount）。
    DropItem { unique_id: u64, max: u32 },
}

impl AmountBoxState {
    fn parsed_amount(&self) -> Option<u32> {
        let amount = self.value.parse::<u32>().ok()?;
        (amount >= self.min).then_some(amount.min(self.max))
    }
}

#[derive(Clone)]
struct MonsterView {
    name: String, x: i32, y: i32, hp: i32, max_hp: i32, buffs: Vec<u8>,
    /// 服务端下发的名字颜色（ARGB；-1 未下发视为 None）与隐身标记。
    name_colour: Option<u32>,
    hidden: bool,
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
struct NpcView {
    name: String, x: i32, y: i32, image: u16, direction: u8,
    name_colour: Option<u32>,
    hidden: bool,
}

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
    /// `S.ObjectColourChanged` 下发的名字颜色（ARGB）与 `S.ObjectHidden` 隐身标记。
    name_colour: Option<u32>,
    hidden: bool,
}

impl Default for OtherPlayer {
    fn default() -> Self {
        Self {
            name: String::new(), x: 0, y: 0, direction: 0, looks: PlayerLooks::default(),
            action: ACT_STANDING, action_at: Instant::now(), move_from: (0, 0), dead: false,
            name_colour: None, hidden: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InputFocus {
    LoginAccount, LoginPassword,
    RegAccount, RegPassword, RegConfirm, RegUserName, RegBirthDate, RegQuestion, RegAnswer, RegEmail,
    ChangeAccount, ChangeCurrent, ChangeNew1, ChangeNew2,
    NewName, Chat, InputBox, Amount, None,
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
    /// 宣战输入框（C# `S.GuildRequestWar` → `C.GuildWarReturn`）。
    GuildWar,
    EditNotice,
    BigMapSearch,
    /// 纵切扩展的求婚输入（原 C# 由当前选中目标决定，弹输入框更易用）。
    MarriageRequest,
    /// 邮件：先输入收件人，再输入正文（正文动作携带收件人）。
    MailRecipient,
    MailBody(String),
    /// 交易：点击自己交易窗口的金币标签后输入要放入的金币数（`C.TradeGold`）。
    TradeGold,
    /// 删除角色前输入角色名确认（原版 `SelectScene.DeleteCharacter`）。
    DeleteCharacterName { index: i32, name: String },
    /// NPC `[@@页面]` 输入（原版 `GameScene.NPCRequestInput` / `C.NPCConfirmInput`）。
    NpcInput { npc_id: u32, page_name: String },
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
    /// 选中单件物品后点击地图丢弃确认（`C.DropItem`；原版 `DropConfirmBox`）。
    DropSingle { unique_id: u64 },
    /// 删除角色第一步确认（携带角色索引和名字，Yes 后继续输入角色名）。
    DeleteCharacter { index: i32, name: String },
    /// 死亡提示「是否要在城镇复活？」（C# `DiedTip`）：Yes 发 `C.TownRevive`。
    TownRevive,
    /// 复生术确认「你想要复活吗？」（C# `RequestReincarnation`）：Yes 发 `C.AcceptReincarnation`。
    AcceptReincarnation,
    /// 单按钮 OK 的提示消息框（原版 MirMessageBox.Show，默认 MirMessageBoxButtons.OK）。
    Notice,
}

#[derive(Clone, Debug)]
struct ConfirmState {
    text: String,
    action: ConfirmAction,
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
    reg_user_name: String,
    reg_birth_date: String,
    reg_question: String,
    reg_answer: String,
    reg_email: String,
    change_open: bool,
    change_account: String,
    change_current: String,
    change_new1: String,
    change_new2: String,
    input_key_open: bool,
    input_key_letters: Vec<char>,
    input_key_numbers: Vec<char>,
    /// 服务端 ClientVersion 握手成功后显示账号登录框；之前显示连接信息框。
    login_ready: bool,
    next_connect_at: Instant,
    /// 点击开始游戏后禁用按钮并显示 Prguse/940 载入动画。
    entering_game: bool,
    entering_spinner_at: Instant,
    /// 选人界面人物展示的同原版 FadeIn（0..=10）。
    select_fade: u8,
    select_fade_at: Instant,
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
    /// 切换攻击/宠物模式的节流时间（原版 `GameScene.ChangeAModeTime` / `ChangePModeTime`）。
    next_attack_mode_at: Instant,
    next_pet_mode_at: Instant,
    /// 技能冷却提示的节流时间（原版 `GameScene.OutputDelay`：1 秒内不重复刷提示）。
    next_cast_hint_at: Instant,
    /// 武器技能开关节流（原版 `GameScene.ToggleTime`：切换型 1000ms、激活型 500ms）。
    next_spell_toggle_at: Instant,
    /// 实体绘制透明度（255 = 正常；隐身对象按原版 `DXManager.SetOpacity(0.5F)` 取 128）。
    draw_alpha: u8,
    /// 脚步左右脚交替（原版 WalkGroundL/R、RunGroundL/R 交替）。
    footstep_left: bool,
    /// 自动寻路队列（原版 `MapControl.CurrentPath`）：逐格发 Walk/Run，同时用于大地图路径预览。
    auto_path: Vec<(i32, i32)>,
    quit_requested: bool,
    login_frame: usize,
    login_frame_at: Instant,
    /// 登录成功后播放 ChrSel 0~18 的 19 帧开门动画，播完再切入选人界面。
    door_opening: bool,
    /// C# `Settings.DoorAnimation`：为 false（默认）时登录成功直接进选人界面，不播开门动画。
    door_animation: bool,
    /// `Mir2Config.ini` 路径（只由 `main()` 设置；测试构造的 App 不读写磁盘配置）。
    config_path: Option<PathBuf>,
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
    amount_box: Option<AmountBoxState>,
    /// 原版 `GameScene.NPCTime`：NPC 文本按钮的 5 秒防连点。
    npc_click_at: Instant,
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
    /// Shift 修饰键状态（原版 `CMain.Shift`：Shift+左键拆分堆叠）。
    shift_down: bool,
    /// SDL 事件子系统：每次建立连接时由它创建 EventSender 交给网络线程，
    /// 收到入站包后推 NetworkWake 自定义事件唤醒主循环。
    sdl_events: Option<sdl3::EventSubsystem>,
    /// 测试用出站包观测队列（生产构建不记录，避免额外拷贝）。
    #[cfg(test)]
    test_sent: RefCell<Vec<ClientMessage>>,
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
            reg_user_name: String::new(), reg_birth_date: String::new(),
            reg_question: String::new(), reg_answer: String::new(), reg_email: String::new(),
            change_open: false, change_account: String::new(), change_current: String::new(),
            change_new1: String::new(), change_new2: String::new(),
            input_key_open: false, input_key_letters: Vec::new(), input_key_numbers: Vec::new(),
            login_ready: false, next_connect_at: Instant::now(),
            entering_game: false, entering_spinner_at: Instant::now(),
            select_fade: 0, select_fade_at: Instant::now(),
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
            next_attack_mode_at: Instant::now(),
            next_pet_mode_at: Instant::now(),
            next_cast_hint_at: Instant::now(),
            next_spell_toggle_at: Instant::now(),
            draw_alpha: 255,
            footstep_left: false,
            auto_path: Vec::new(),
            quit_requested: false,
            login_frame: 0, login_frame_at: Instant::now(), door_opening: false,
            door_animation: false, config_path: None,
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
            amount_box: None, npc_click_at: Instant::now() - Duration::from_secs(5),
            show_mail: false, mails: Vec::new(), mail_selected: None, mail_page: 0,
            mail_cost: 0, mail_compose_to: String::new(),
            mail_compose_text: String::new(), show_mail_compose: false, mail_read: None,
            show_game_data: false, game_data_tab: 0, game_data_page: 0,
            shift_down: false,
            sdl_events: None,
            #[cfg(test)]
            test_sent: RefCell::new(Vec::new()),
        }
    }

    fn send(&self, message: ClientMessage) {
        #[cfg(test)]
        self.test_sent.borrow_mut().push(message.clone());
        if let Some(net) = &self.net { net.send(message); }
    }

    /// 播放一次音效（无音频设备时静默，对应 C# `SoundManager.PlaySound`）。
    fn play_sound(&self, index: i32) {
        if let Some(engine) = &self.sound { engine.play(index); }
    }

    /// 应用 `Mir2Config.ini` 读出的设置（对应 C# `Settings.Load()` 写入静态字段）。
    fn apply_client_config(&mut self, cfg: &config::ClientConfig) {
        self.account = cfg.account.clone();
        self.password = cfg.password.clone();
        self.door_animation = cfg.door_animation;
        self.skill_mode = cfg.skill_mode;
        self.skill_bar = cfg.skill_bar;
        self.effect = cfg.effect;
        self.drop_view = cfg.drop_view;
        self.name_view = cfg.name_view;
        self.hp_view = cfg.hp_view;
        self.transparent_chat = cfg.transparent_chat;
        self.new_move = cfg.new_move;
        self.ui_scale = cfg.ui_scale_percent;
        self.volume = cfg.volume;
        self.music_volume = cfg.music_volume;
        self.chat_filters = cfg.chat_filters;
    }

    /// 当前设置快照（写回 `Mir2Config.ini` 的可变项；账号、网络等只读项用默认值占位不写入）。
    fn client_config(&self) -> config::ClientConfig {
        config::ClientConfig {
            door_animation: self.door_animation,
            volume: self.volume,
            music_volume: self.music_volume,
            skill_mode: self.skill_mode,
            skill_bar: self.skill_bar,
            effect: self.effect,
            drop_view: self.drop_view,
            name_view: self.name_view,
            hp_view: self.hp_view,
            transparent_chat: self.transparent_chat,
            new_move: self.new_move,
            ui_scale_percent: self.ui_scale,
            chat_filters: self.chat_filters,
            ..config::ClientConfig::default()
        }
    }

    /// 把当前设置写回 `Mir2Config.ini`（对应 C# `CMain.Save` → `Settings.Save`）。
    /// 仅在 `main()` 设置过 `config_path` 的进程里落盘，测试构造的 App 是空操作。
    fn save_client_config(&self) {
        let Some(path) = &self.config_path else { return };
        if let Err(e) = self.client_config().save(path) {
            eprintln!("[配置] 保存 Mir2Config.ini 失败：{e}");
        }
    }

    /// 登录成功切入选人界面（C# `LoginScene.Login(S.LoginSuccess)` → `new SelectScene(characters)`）：
    /// 关闭登录框/开门动画、重置选角动画与淡入、切换登录/选角音乐。
    fn enter_select_scene(&mut self, now: Instant) {
        self.login_frame = 18;
        self.door_opening = false;
        self.screen = Screen::Select;
        self.select_frame = 0;
        self.select_frame_at = now;
        self.select_fade = 0;
        self.select_fade_at = now;
        self.entering_game = false;
        if !self.characters.iter().any(|c| Some(c.index) == self.selected) {
            self.selected = self.characters.first().map(|c| c.index);
        }
        if let Some(sound) = &self.sound {
            sound.stop(10146);
            sound.play_ex(10147, true, 0);
        }
        self.status = "请选择角色".into();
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

    fn ensure_login_connection(&mut self, now: Instant) {
        if self.screen != Screen::Login || self.door_opening || self.login_ready
            || self.net.is_some() || now < self.next_connect_at
        {
            return;
        }
        self.next_connect_at = now + Duration::from_secs(5);
        let wake = self.sdl_events.as_ref().map(|events| events.event_sender());
        match NetClient::connect_with_wake(&self.host, self.port, wake) {
            Ok(net) => {
                self.net = Some(net);
                self.status = format!("正在连接服务器 {}:{}…", self.host, self.port);
            }
            Err(e) => {
                self.status = format!("连接失败：{e}");
            }
        }
    }

    fn reset_to_login_screen(&mut self) {
        self.net = None;
        self.game.end_trade();
        self.screen = Screen::Login;
        self.login_ready = false;
        self.door_opening = false;
        self.register_open = false;
        self.change_open = false;
        self.input_key_open = false;
        self.create_open = false;
        self.entering_game = false;
        self.registering = false;
        self.login_frame = 0;
        self.login_frame_at = Instant::now();
        self.next_connect_at = Instant::now();
        self.focus = InputFocus::LoginAccount;
        self.input_box = None;
        self.confirm_box = None;
        if let Some(sound) = &self.sound {
            sound.stop(10147);
            sound.play_ex(10146, true, 0);
        }
    }

    /// 客户端背包沿用服务端 86 格下标：空槽用 `unique_id == 0` 的默认值占位。
    fn place_inventory_slot(&mut self, index: usize, item: &UserItemView) -> bool {
        if let Some(existing) = self.game.inventory.get(index) {
            if existing.unique_id != 0 {
                return false;
            }
        }
        if self.game.inventory.len() <= index {
            self.game.inventory.resize_with(index + 1, UserItemView::default);
        }
        self.game.inventory[index] = item.clone();
        true
    }

    /// 原版 `GameScene.AddItem` / 服务端 `bag_add_item` 的客户端等价实现。
    fn add_inventory_item(&mut self, mut item: UserItemView) {
        if item.unique_id == 0 { return; }
        if item.count == 0 { item.count = 1; }
        let info = self.game.item_data.get(&item.item_index).cloned();
        let stack_size = info.as_ref().map(|i| i.stack_size).unwrap_or(1).max(1);
        if stack_size > 1 {
            for slot in self.game.inventory.iter_mut() {
                if slot.unique_id == 0 || slot.item_index != item.item_index
                    || slot.count >= stack_size
                {
                    continue;
                }
                let room = stack_size - slot.count;
                if item.count <= room {
                    slot.count += item.count;
                    return;
                }
                slot.count = stack_size;
                item.count -= room;
            }
        }
        let kind = info.as_ref().map(|i| i.kind).unwrap_or(0);
        let effect = info.as_ref().map(|i| i.effect).unwrap_or(0);
        let is_potion = kind == 13 || kind == 17 || (kind == 21 && effect == 1)
            || (kind == 0 && (item.name.contains('药') || item.name.contains('卷')));
        let ranges: &[(usize, usize)] = if is_potion {
            &[(0, 4), (6, 86)]
        } else if kind == 8 || item.name.contains("护身符") {
            &[(4, 6), (6, 86)]
        } else {
            &[(6, 86), (0, 6)]
        };
        for &(start, end) in ranges {
            for i in start..end {
                if self.place_inventory_slot(i, &item) { return; }
            }
        }
        // 兜底：服务端通常已校验背包；这里仍把未知物品放进第一个空格。
        for i in 0..86 {
            if self.place_inventory_slot(i, &item) { return; }
        }
    }

    fn inventory_item(&self, index: usize) -> Option<&UserItemView> {
        self.game.inventory.get(index).filter(|it| it.unique_id != 0)
    }

    fn inventory_take_by_uid(&mut self, unique_id: u64) -> Option<UserItemView> {
        let pos = self.game.inventory.iter().position(|v| v.unique_id == unique_id)?;
        let item = std::mem::take(&mut self.game.inventory[pos]);
        Some(item)
    }

    /// 保持 86 槽定长数组：空格用 `UserItemView::default()` 占位（与服务端/C# 一致）。
    fn ensure_inventory_slots(&mut self) {
        self.game.inventory.resize_with(BAG_SLOTS, UserItemView::default);
        if self.game.inventory.len() > BAG_SLOTS {
            self.game.inventory.truncate(BAG_SLOTS);
        }
    }

    /// `S.SplitItem` 新堆叠落格顺序（C# `GameScene.SplitItem` / 服务端 `place_split_item`）。
    fn place_split_stack(&mut self, item: UserItemView) {
        if item.unique_id == 0 { return; }
        self.ensure_inventory_slots();
        let info = self.game.item_data.get(&item.item_index).cloned();
        let kind = info.as_ref().map(|i| i.kind).unwrap_or(0);
        let effect = info.as_ref().map(|i| i.effect).unwrap_or(0);
        let is_potion = kind == 13 || kind == 17 || (kind == 21 && effect == 1);
        let mut ranges: Vec<(usize, usize)> = Vec::new();
        if is_potion {
            ranges.push((0, 4));
        } else if kind == 8 {
            ranges.push((4, 6));
        }
        ranges.push((6, BAG_SLOTS));
        ranges.push((0, BAG_SLOTS));
        for (start, end) in ranges {
            for i in start..end {
                if self.game.inventory[i].unique_id == 0 {
                    self.game.inventory[i] = item.clone();
                    return;
                }
            }
        }
    }

    /// `S.MergeItem` 客户端镜像（C# `GameScene.MergeItem`）：按堆叠上限把源并入目标。
    fn apply_merge_item(&mut self, grid_from: u8, grid_to: u8, id_from: u64, id_to: u64) {
        let inv = protocol::ids::grid_type::INVENTORY;
        let trade = protocol::ids::grid_type::TRADE;
        if (grid_from != inv && grid_from != trade) || (grid_to != inv && grid_to != trade) {
            return;
        }
        self.ensure_inventory_slots();
        let from_pos = if grid_from == inv {
            self.game.inventory.iter().position(|v| v.unique_id == id_from)
        } else {
            self.game.trade_items.iter().position(|v| v.as_ref().map(|i| i.unique_id) == Some(id_from))
        };
        let to_pos = if grid_to == inv {
            self.game.inventory.iter().position(|v| v.unique_id == id_to)
        } else {
            self.game.trade_items.iter().position(|v| v.as_ref().map(|i| i.unique_id) == Some(id_to))
        };
        let (Some(from_pos), Some(to_pos)) = (from_pos, to_pos) else { return };
        if grid_from == grid_to && from_pos == to_pos { return; }
        let from_item = if grid_from == inv {
            self.game.inventory[from_pos].clone()
        } else {
            self.game.trade_items[from_pos].clone().unwrap_or_default()
        };
        let to_item = if grid_to == inv {
            self.game.inventory[to_pos].clone()
        } else {
            self.game.trade_items[to_pos].clone().unwrap_or_default()
        };
        let stack_size = self.game.item_data.get(&to_item.item_index)
            .map(|i| i.stack_size.max(1)).unwrap_or(1);
        if stack_size <= 1 || to_item.count >= stack_size || from_item.unique_id == 0 || to_item.unique_id == 0 {
            return;
        }
        let space = stack_size - to_item.count;
        let (remain_from, new_to) = if from_item.count <= space {
            (None, to_item.count + from_item.count)
        } else {
            (Some(from_item.count - space), stack_size)
        };
        let next_from = remain_from.map(|count| {
            let mut item = from_item.clone();
            item.count = count;
            item
        });
        if grid_from == inv {
            self.game.inventory[from_pos] = next_from.unwrap_or_default();
        } else {
            self.game.trade_items[from_pos] = next_from;
        }
        if grid_to == inv {
            self.game.inventory[to_pos].count = new_to;
        } else if let Some(slot) = self.game.trade_items[to_pos].as_mut() {
            slot.count = new_to;
        }
        self.game.selected_item = None;
    }

    fn npc_sub_goods_open(&self) -> bool {
        self.game.npc_dialog.as_ref().map(|d| d.sub_open).unwrap_or(false)
    }

    fn close_npc_dialog(&mut self) {
        self.game.npc_dialog = None;
        self.game.storage_open = false;
        self.game.storage_selected = None;
        self.amount_box = None;
        if self.focus == InputFocus::Amount {
            self.focus = InputFocus::None;
        }
    }

    fn open_amount_box(&mut self, title: &str, image: u16, max: u32, default_amount: u32,
                       action: AmountAction) {
        let max = max.max(1);
        let default_amount = if default_amount > 0 { default_amount.min(max) } else { max };
        self.amount_box = Some(AmountBoxState {
            title: title.to_string(), image, value: default_amount.to_string(),
            min: 0, max, action,
        });
        self.focus = InputFocus::Amount;
    }

    fn login(&mut self) {
        if self.door_opening { return; }
        if !valid_account_id_field(&self.account) {
            self.focus = InputFocus::LoginAccount;
            self.show_notice("账号 ID 不可用");
            self.play_sound(10104);
            return;
        }
        if !valid_password_field(&self.password) {
            self.focus = InputFocus::LoginPassword;
            self.show_notice("密码不可用");
            self.play_sound(10104);
            return;
        }
        if !self.login_ready || self.net.is_none() {
            self.show_notice("尚未连接服务器");
            self.next_connect_at = Instant::now();
            return;
        }
        self.registering = false;
        self.focus = InputFocus::None;
        self.play_sound(10104);
        self.send(ClientMessage::Login {
            account: self.account.clone(),
            password: self.password.clone(),
            nonce: self.nonce.clone(),
        });
        self.status = "正在登录…".into();
    }

    fn register_form_valid(&self) -> bool {
        valid_account_id_field(&self.reg_account)
            && valid_password_field(&self.reg_password)
            && self.reg_password == self.reg_confirm
            && valid_optional_user_name(&self.reg_user_name)
            && parse_birth_date(&self.reg_birth_date).is_some()
            && valid_optional_question(&self.reg_question)
            && valid_optional_question(&self.reg_answer)
            && valid_optional_email(&self.reg_email)
    }

    fn register(&mut self) {
        if self.door_opening { return; }
        if !self.register_form_valid() {
            self.focus = if !valid_account_id_field(&self.reg_account) {
                InputFocus::RegAccount
            } else if !valid_password_field(&self.reg_password) {
                InputFocus::RegPassword
            } else if self.reg_password != self.reg_confirm {
                InputFocus::RegConfirm
            } else if !valid_optional_user_name(&self.reg_user_name) {
                InputFocus::RegUserName
            } else if parse_birth_date(&self.reg_birth_date).is_none() {
                InputFocus::RegBirthDate
            } else if !valid_optional_question(&self.reg_question) {
                InputFocus::RegQuestion
            } else if !valid_optional_question(&self.reg_answer) {
                InputFocus::RegAnswer
            } else {
                InputFocus::RegEmail
            };
            self.show_notice("请检查注册信息");
            self.play_sound(10104);
            return;
        }
        if !self.login_ready || self.net.is_none() {
            self.show_notice("尚未连接服务器");
            return;
        }
        self.registering = true;
        self.play_sound(10104);
        let birth_date = parse_birth_date(&self.reg_birth_date).unwrap_or(0);
        self.send(ClientMessage::NewAccount {
            account: self.reg_account.clone(),
            password: self.reg_password.clone(),
            birth_date,
            user_name: self.reg_user_name.clone(),
            secret_question: self.reg_question.clone(),
            secret_answer: self.reg_answer.clone(),
            email: self.reg_email.clone(),
        });
        self.status = "正在注册…".into();
    }

    fn send_change_password(&mut self) {
        let valid = valid_account_id_field(&self.change_account)
            && valid_password_field(&self.change_current)
            && valid_password_field(&self.change_new1)
            && self.change_new1 == self.change_new2;
        if !valid {
            self.show_notice("请检查账号与密码输入");
            self.play_sound(10104);
            return;
        }
        if !self.login_ready || self.net.is_none() {
            self.show_notice("尚未连接服务器");
            return;
        }
        self.play_sound(10104);
        self.send(ClientMessage::ChangePassword {
            account: self.change_account.clone(),
            current_password: self.change_current.clone(),
            new_password: self.change_new1.clone(),
        });
        self.status = "正在修改密码…".into();
    }

    fn handle_event(&mut self, event: Result<ServerMessage, String>) {
        let message = match event {
            Ok(message) => message,
            Err(e) => {
                self.status = e;
                self.reset_to_login_screen();
                return;
            }
        };
        match message {
            ServerMessage::Connected { nonce } => {
                self.nonce = nonce;
                self.send(ClientMessage::ClientVersion { hash: vec![0x52; 16] });
                self.status = "已连接，正在握手".into();
            }
            ServerMessage::ClientVersion { result } => {
                if result == 1 {
                    self.login_ready = true;
                    self.register_open = false;
                    self.change_open = false;
                    self.input_key_open = false;
                    self.focus = InputFocus::LoginAccount;
                    self.status = "请输入账号和密码".into();
                    // C# `LoginDialog.Show`：Mir2Config.ini 的 AccountID/Password 均非空时自动登录。
                    // Rust 客户端先在本地按原版规则校验字段，非法值留在输入框里等玩家修改，
                    // 避免配置里一条旧记录在启动时弹错误框。
                    if valid_account_id_field(&self.account)
                        && valid_password_field(&self.password)
                    {
                        self.login();
                    }
                } else {
                    self.login_ready = false;
                    self.status = "客户端版本不被接受".into();
                    self.net = None;
                }
            }
            ServerMessage::Login { result } => {
                self.registering = false;
                let msg = match result {
                    0 => "登录已被服务端禁用".into(),
                    1 => "账号格式不合法".into(),
                    2 => "密码格式不合法".into(),
                    4 => "账号或密码错误".into(),
                    5 => "需要先修改密码".into(),
                    other => format!("登录失败（结果码 {other}）"),
                };
                if result == 4 {
                    self.password.clear();
                }
                if result == 5 {
                    self.status = msg;
                    self.change_open = true;
                    self.change_account = self.account.clone();
                    self.change_current = self.password.clone();
                    self.change_new1.clear();
                    self.change_new2.clear();
                    self.password.clear();
                    self.focus = InputFocus::ChangeAccount;
                } else {
                    self.show_notice(msg);
                    self.focus = InputFocus::LoginPassword;
                }
            }
            ServerMessage::NewAccount { result } => {
                if result == 8 {
                    self.status = "账号创建成功".into();
                    self.account = self.reg_account.clone();
                    self.password = self.reg_password.clone();
                    self.register_open = false;
                    self.registering = false;
                    self.focus = InputFocus::LoginPassword;
                } else {
                    self.registering = false;
                    let msg = match result {
                        0 => "账号注册已被禁用".into(),
                        1 => "账号 ID 不可用".into(),
                        2 => "密码不可用".into(),
                        3 => "邮箱地址不可用".into(),
                        4 => "用户名不可用".into(),
                        5 => "密保问题不可用".into(),
                        6 => "密保答案不可用".into(),
                        7 => "账号 ID 已存在".into(),
                        other => format!("注册失败（结果码 {other}）"),
                    };
                    self.show_notice(msg);
                    self.focus = match result {
                        2 => InputFocus::RegPassword,
                        3 => InputFocus::RegEmail,
                        4 => InputFocus::RegUserName,
                        5 => InputFocus::RegQuestion,
                        6 => InputFocus::RegAnswer,
                        7 => InputFocus::RegAccount,
                        _ => InputFocus::RegAccount,
                    };
                }
            }
            ServerMessage::ChangePassword { result } => {
                let msg = match result {
                    0 => "密码修改已被禁用".into(),
                    1 => "账号 ID 不可用".into(),
                    2 => "当前密码不可用".into(),
                    3 => "新密码不可用".into(),
                    4 => "账号不存在".into(),
                    5 => "当前密码错误".into(),
                    6 => "密码修改成功".into(),
                    other => format!("修改密码失败（结果码 {other}）"),
                };
                if result == 6 {
                    self.status = msg;
                } else {
                    self.show_notice(msg);
                }
                match result {
                    6 => {
                        self.change_open = false;
                        self.focus = InputFocus::LoginAccount;
                        self.password.clear();
                    }
                    5 => {
                        self.change_current.clear();
                        self.focus = InputFocus::ChangeCurrent;
                    }
                    4 => self.focus = InputFocus::ChangeAccount,
                    3 => self.focus = InputFocus::ChangeNew1,
                    0..=2 => self.focus = InputFocus::ChangeAccount,
                    _ => {}
                }
            }
            ServerMessage::LoginSuccess { characters } => {
                // 原版登录成功先销毁登录框，再播放 19 帧开门动画，播完才进选人界面。
                let mut characters = characters;
                characters.sort_by(|a, b| b.last_access.cmp(&a.last_access));
                self.characters = characters;
                self.selected = self.characters.first().map(|c| c.index);
                self.register_open = false;
                self.change_open = false;
                self.input_key_open = false;
                self.create_open = false;
                self.login_ready = false;
                self.focus = InputFocus::None;
                self.login_frame = 0;
                self.login_frame_at = Instant::now();
                // C# `LoginScene.Login(S.LoginSuccess)`：LoginEffect 固定播放；DoorAnimation 关闭时
                // 不播 19 帧开门动画，直接进入 SelectScene。
                self.play_sound(10100);
                if self.door_animation {
                    self.door_opening = true;
                    self.status = format!("登录成功，共 {} 个角色，正在进入…", self.characters.len());
                } else {
                    self.enter_select_scene(Instant::now());
                }
            }
            ServerMessage::NewCharacterSuccess { info } => {
                // 原版 SelectScene.NewCharacter：插到列表首位并选中第一个。
                self.characters.insert(0, info.clone());
                self.selected = Some(info.index);
                self.new_name.clear();
                self.create_open = false;
                self.focus = InputFocus::None;
                self.reset_select_anim();
                self.status = "角色创建成功".into();
            }
            ServerMessage::NewCharacter { result } => {
                let msg = match result {
                    0 => "创建新角色已被禁用".into(),
                    1 => "角色名不可用".into(),
                    2 => "性别不存在".into(),
                    3 => "职业不存在".into(),
                    4 => "角色数量已达上限".into(),
                    5 => "角色名已存在".into(),
                    other => format!("创建角色失败（结果码 {other}）"),
                };
                self.show_notice(msg);
                match result {
                    0 | 4 => {
                        self.create_open = false;
                        self.focus = InputFocus::None;
                    }
                    1 | 5 => self.focus = InputFocus::NewName,
                    _ => {}
                }
            }
            ServerMessage::DeleteCharacter { result } => {
                let msg = match result {
                    0 => "删除角色已被禁用".into(),
                    1 => "所选角色不存在".into(),
                    other => format!("删除角色失败（结果码 {other}）"),
                };
                self.show_notice(msg);
            }
            ServerMessage::DeleteCharacterSuccess { index } => {
                self.characters.retain(|c| c.index != index);
                self.selected = self.characters.first().map(|c| c.index);
                self.reset_select_anim();
                self.status = "角色删除成功".into();
            }
            ServerMessage::StartGame { result, .. } => {
                self.entering_game = false;
                if result == 4 {
                    self.screen = Screen::Game;
                    self.status = "正在进入地图…".into();
                } else {
                    let msg = match result {
                        0 => "开始游戏已被禁用".into(),
                        1 => "尚未登录".into(),
                        2 => "角色不存在".into(),
                        3 => "没有可用的起始地图或出生点".into(),
                        other => format!("进入游戏失败（结果码 {other}）"),
                    };
                    self.show_notice(msg);
                }
            }
            ServerMessage::MapInformation(info) => {
                let (x, y, direction) = (self.game.x, self.game.y, self.game.direction);
                self.apply_map_info(&info, x, y, direction);
                // 进图后请求服务端下发它读取的怪物/物品定义与本图刷怪点。
                self.send(ClientMessage::RequestGameData { map_file: info.file_name.clone() });
            }
            ServerMessage::MapChanged { info, x, y, direction } => {
                self.close_npc_dialog();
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
            ServerMessage::UserDash { x, y, direction }
            | ServerMessage::UserDashFail { x, y, direction }
            | ServerMessage::UserBackStep { x, y, direction } => {
                // 冲刺/后撤：服务端已定好落点，直接更新本人位置。
                self.game.x = x; self.game.y = y; self.game.direction = direction;
            }
            ServerMessage::UserDashAttack { x, y, direction } => {
                let (ox, oy) = (self.game.x, self.game.y);
                self.game.self_anim = Some(AnimState {
                    action: ACT_DASH_ATTACK, at: Instant::now(), from: (ox, oy),
                });
                self.game.x = x; self.game.y = y; self.game.direction = direction;
            }
            ServerMessage::ObjectDash { object_id, x, y, direction }
            | ServerMessage::ObjectDashFail { object_id, x, y, direction }
            | ServerMessage::ObjectBackStep { object_id, x, y, direction, .. } => {
                if let Some(p) = self.game.others.get_mut(&object_id) {
                    p.x = x; p.y = y; p.direction = direction;
                }
                if let Some(m) = self.game.monsters.get_mut(&object_id) {
                    m.x = x; m.y = y; m.direction = direction;
                }
            }
            ServerMessage::ObjectDashAttack { object_id, x, y, direction, .. } => {
                if let Some(p) = self.game.others.get_mut(&object_id) {
                    p.x = x; p.y = y; p.direction = direction;
                    p.action = ACT_DASH_ATTACK; p.action_at = Instant::now();
                }
                if let Some(m) = self.game.monsters.get_mut(&object_id) {
                    m.x = x; m.y = y; m.direction = direction;
                    m.action = ACT_DASH_ATTACK; m.action_at = Instant::now();
                }
            }
            ServerMessage::SpellToggle { object_id, spell, can_use } => {
                // 服务端武器技能开关（C# `S.SpellToggle`）：仅处理自己的 `ObjectID`。
                if object_id == self.game.object_id {
                    if can_use {
                        self.game.weapon_spells.insert(spell);
                    } else {
                        self.game.weapon_spells.remove(&spell);
                    }
                }
            }
            ServerMessage::RemoveDelayedExplosion { object_id } => { let _ = object_id; }
            ServerMessage::SetBindingShot { object_id, enabled, value } => {
                let _ = (object_id, enabled, value);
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
                    name_colour: None, hidden: false,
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
                    name_colour: (m.name_colour >= 0).then_some(m.name_colour as u32),
                    hidden: m.hidden,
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
                entry.name_colour = (m.name_colour >= 0).then_some(m.name_colour as u32);
                entry.hidden = m.hidden;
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
                    name_colour: (n.name_colour >= 0).then_some(n.name_colour as u32),
                    hidden: false,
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
            ServerMessage::Death { x, y, direction } => {
                // C# `GameScene.Death`：User.Dead = true、排队 Die 动作、ShowReviveMessage = true。
                // 死亡动画播完后由 `tick_animation_at` 弹出原版 `DiedTip` 确认框。
                let now = Instant::now();
                self.game.dead = true;
                self.game.dead_at = Some(now);
                self.game.revive_prompted = false;
                self.game.x = x; self.game.y = y; self.game.direction = direction;
                self.game.self_anim = Some(AnimState { action: ACT_DIE, at: now, from: (x, y) });
                self.game.target = None;
                self.auto_path.clear();
                let die = if self.game.gender == 1 { 10145 } else { 10144 };
                if let Some(engine) = &self.sound { engine.play(die); }
            }
            ServerMessage::Revived => {
                // C# `GameScene.Revived`：SetAction()、Dead = false、Magic2/1220 复活特效 + Revive 音效。
                let now = Instant::now();
                self.game.dead = false;
                self.game.dead_at = None;
                self.game.revive_prompted = false;
                self.game.self_anim = None;
                if matches!(self.confirm_box.as_ref().map(|c| &c.action),
                    Some(ConfirmAction::TownRevive | ConfirmAction::AcceptReincarnation))
                {
                    self.confirm_box = None;
                }
                self.spawn_revive_effect(self.game.object_id, self.game.x, self.game.y, now);
                self.play_sound(20791);
            }
            ServerMessage::ObjectRevived { object_id, effect } => {
                // C# `GameScene.ObjectRevived`：复活动作 +（effect 时）Magic2/1220 光效与音效。
                let now = Instant::now();
                let mut pos = None;
                if let Some(p) = self.game.others.get_mut(&object_id) {
                    p.dead = false;
                    p.action = ACT_REVIVE;
                    p.action_at = now;
                    p.move_from = (p.x, p.y);
                    pos = Some((p.x, p.y));
                } else if let Some(m) = self.game.monsters.get_mut(&object_id) {
                    m.dead = false;
                    m.action = ACT_REVIVE;
                    m.action_at = now;
                    m.move_from = (m.x, m.y);
                    pos = Some((m.x, m.y));
                }
                if effect {
                    let (px, py) = pos.unwrap_or((self.game.x, self.game.y));
                    self.spawn_revive_effect(object_id, px, py, now);
                    self.play_sound(20791);
                }
            }
            ServerMessage::ColourChanged { name_colour } => {
                self.game.name_colour = Some(name_colour);
            }
            ServerMessage::ObjectColourChanged { object_id, name_colour } => {
                // C# `GameScene.ObjectColourChanged`：写入对象 NameColour（找不到对象则忽略）。
                if object_id == self.game.object_id {
                    self.game.name_colour = Some(name_colour);
                }
                if let Some(p) = self.game.others.get_mut(&object_id) {
                    p.name_colour = Some(name_colour);
                }
                if let Some(m) = self.game.monsters.get_mut(&object_id) {
                    m.name_colour = Some(name_colour);
                }
                if let Some(n) = self.game.npcs.get_mut(&object_id) {
                    n.name_colour = Some(name_colour);
                }
            }
            ServerMessage::ObjectHidden { object_id, hidden } => {
                // C# `GameScene.ObjectHidden`：原版对象隐身时本体按 0.5 不透明度绘制。
                if object_id == self.game.object_id {
                    self.game.hidden = hidden;
                }
                if let Some(p) = self.game.others.get_mut(&object_id) {
                    p.hidden = hidden;
                }
                if let Some(m) = self.game.monsters.get_mut(&object_id) {
                    m.hidden = hidden;
                }
                if let Some(n) = self.game.npcs.get_mut(&object_id) {
                    n.hidden = hidden;
                }
            }
            ServerMessage::ChangeAMode { mode } => {
                self.game.a_mode = mode;
                self.game.push_chat(attack_mode_hint(mode).to_string(), 3);
            }
            ServerMessage::ChangePMode { mode } => {
                self.game.p_mode = mode;
                self.game.push_chat(pet_mode_hint(mode).to_string(), 3);
            }
            ServerMessage::RequestReincarnation => {
                // C# `GameScene.RequestReincarnation`：仅在自己已死亡且死亡动画播完后提示。
                if self.game.dead && self.self_die_anim_done_at(Instant::now()) {
                    self.open_confirm("你想要复活吗？", ConfirmAction::AcceptReincarnation);
                }
            }
            ServerMessage::CancelReincarnation => {
                if matches!(self.confirm_box.as_ref().map(|c| &c.action),
                    Some(ConfirmAction::AcceptReincarnation))
                {
                    self.confirm_box = None;
                }
            }
            ServerMessage::ObjectDied { object_id, x, y, direction, .. } => {
                // C# `GameScene.ObjectDied`：自己的 ObjectDied 忽略（单独由 Death 处理）；
                // 怪物转成播死亡动画的尸体（服务端紧接着发 ObjectRemove）；
                // 其他玩家留在场上标记 dead（C# 不移除，等 ObjectRevived 原地复活）。
                if object_id == self.game.object_id {
                    // 服务端同图广播会回送自己的 ObjectDied，这里按原版直接返回。
                } else if let Some(m) = self.game.monsters.remove(&object_id) {
                    self.game.corpses.push(CorpseView {
                        image: m.image, x, y, direction, stage: m.stage, died_at: Instant::now(),
                    });
                } else if let Some(p) = self.game.others.get_mut(&object_id) {
                    let now = Instant::now();
                    p.x = x; p.y = y; p.direction = direction;
                    p.move_from = (x, y);
                    p.dead = true;
                    p.action = ACT_DIE;
                    p.action_at = now;
                } else {
                    self.game.npcs.remove(&object_id);
                }
                if self.game.target == Some(object_id) { self.game.target = None; }
            }
            ServerMessage::GainExperience { amount } => {
                self.game.exp += amount as i64;
                self.game.push_chat(format!("获得 {amount} 点经验"), 3);
            }
            ServerMessage::LevelChanged { level, experience, max_experience } => {
                // C# `GameScene.LevelChanged`：写入 User.Level/Experience/MaxExperience，
                // 播放升级光效 Magic2/1200（20 帧 2000ms）与 LevelUp 音效，聊天栏输出 LevelUp 类型提示；
                // 属性刷新由服务端随后下发的 `S.CharacterStats` 完成。
                self.game.level = level;
                self.game.exp = experience;
                self.game.max_experience = max_experience;
                let (x, y, object_id) = (self.game.x, self.game.y, self.game.object_id);
                self.spawn_magic_effect(object_id, x, y, 1200, 20, 2000);
                self.play_sound(10156); // SoundList.LevelUp
                self.game.push_chat("恭喜！你升级了，生命值和魔法值已恢复。".into(), 10);
            }
            ServerMessage::ObjectLeveled { object_id } => {
                // C# `GameScene.ObjectLeveled`：仅对场景内其他对象播放升级光效
                // Magic2/1180（16 帧 2500ms）与音效；自己由 `LevelChanged` 处理。
                if object_id != self.game.object_id {
                    let pos = self.game.others.get(&object_id).map(|p| (p.x, p.y))
                        .or_else(|| self.game.monsters.get(&object_id).map(|m| (m.x, m.y)));
                    if let Some((x, y)) = pos {
                        self.spawn_magic_effect(object_id, x, y, 1180, 16, 2500);
                        self.play_sound(10156); // SoundList.LevelUp
                    }
                }
            }
            ServerMessage::GainedGold { gold } => {
                // C# `GameScene.GainedGold`：0 忽略；增加金币、Gold 音效并输出获得金币提示。
                if gold > 0 {
                    self.game.gold = self.game.gold.saturating_add(gold);
                    self.play_sound(10106); // SoundList.Gold
                    self.game.push_chat(format!("你获得了 {} 金币", gold), 3);
                }
            }
            ServerMessage::RemoveMagic { place_id } => {
                // C# `GameScene.RemoveMagic`：按技能栏下标从 User.Magics 移除（转职/遗忘技能）。
                if place_id >= 0 && (place_id as usize) < self.game.magics.len() {
                    let removed = self.game.magics.remove(place_id as usize);
                    self.game.magic_delay_ms.remove(&removed.spell);
                    self.game.magic_cast_at.remove(&removed.spell);
                }
            }
            ServerMessage::MagicLeveled { object_id, spell, level, experience } => {
                // C# `GameScene.MagicLeveled`：更新对应技能的等级与熟练度（无英雄时作用于本人）。
                if object_id == self.game.object_id || self.game.object_id == 0 {
                    if let Some(m) = self.game.magics.iter_mut().find(|m| m.spell == spell) {
                        m.level = level;
                        m.experience = experience;
                    }
                }
            }
            ServerMessage::MagicDelay { object_id, spell, delay } => {
                // C# `GameScene.MagicDelay`：写入 ClientMagic.Delay，供施法冷却判定使用。
                if object_id == self.game.object_id || self.game.object_id == 0 {
                    self.game.magic_delay_ms.insert(spell, delay);
                }
            }
            ServerMessage::NpcInfoList { npcs } => {
                for npc in npcs {
                    self.game.npc_info.insert(npc.id, npc);
                }
            }
            ServerMessage::NpcRequestInput { npc_id, page_name } => {
                // 原版 GameScene.NPCRequestInput：弹出 MirInputBox（Prguse/660），
                // OK 时以原 NPCID/PageName 回传 C.NPCConfirmInput。
                self.open_input_box("请输入所需信息。", "", InputAction::NpcInput { npc_id, page_name });
            }
            ServerMessage::NpcResponse { lines } => {
                // 原版 NPCResponse：重置防连点计时、重建文本，并先关闭旧商品/出售/修理面板。
                self.npc_click_at = Instant::now() - Duration::from_secs(5);
                self.amount_box = None;
                if self.focus == InputFocus::Amount {
                    self.focus = InputFocus::None;
                }
                if lines.is_empty() {
                    self.close_npc_dialog();
                } else {
                    let object_id = self.game.last_npc_object_id.unwrap_or(0);
                    self.game.npc_dialog = Some(NpcDialog::new(object_id, lines));
                }
            }
            ServerMessage::NpcGoods { items, rate, panel_type, hide_added_stats } => {
                self.apply_npc_goods(items, rate, panel_type, Some(hide_added_stats), false);
            }
            ServerMessage::NpcPearlGoods { items, rate, panel_type } => {
                // 原版 GameScene.NPCPearlGoods：珍珠面板不改 HideAddedStoreStats。
                self.apply_npc_goods(items, rate, panel_type, None, true);
            }
            ServerMessage::UpdateIntelligentCreatureList { pearl_count } => {
                self.game.pearl_count = pearl_count;
            }
            ServerMessage::UserStorage { items } => {
                // C# GameScene.UserStorage：保留服务端下发的 80 格长度，空格不压缩下标。
                self.game.storage = items.into_iter()
                    .map(|item| item.unwrap_or_default())
                    .collect();
                self.show_bag = true;
            }
            ServerMessage::NpcStorage => {
                // C# GameScene.NPCStorage：直接打开仓储面板。
                self.game.storage_open = true;
                self.game.storage_selected = None;
            }
            ServerMessage::StoreItem { from, to, success } => {
                if success {
                    let from = from as usize;
                    let to = to as usize;
                    if from < self.game.inventory.len() && to < self.game.storage.len() {
                        let item = std::mem::take(&mut self.game.inventory[from]);
                        self.game.storage[to] = item;
                        if self.game.selected_item.is_some() {
                            self.game.selected_item = None;
                        }
                    }
                }
                self.game.storage_selected = None;
            }
            ServerMessage::TakeBackItem { from, to, success } => {
                if success {
                    let from = from as usize;
                    let to = to as usize;
                    if from < self.game.storage.len() && to < self.game.inventory.len() {
                        let item = std::mem::take(&mut self.game.storage[from]);
                        self.game.inventory[to] = item;
                        self.game.selected_item = None;
                    }
                }
                self.game.storage_selected = None;
            }
            ServerMessage::NpcSell => {
                if let Some(dialog) = self.game.npc_dialog.as_mut() {
                    dialog.drop_open = true;
                    dialog.drop_type = panel_type::SELL;
                    dialog.drop_selected = None;
                    self.show_bag = true;
                }
            }
            ServerMessage::NpcRepair { rate } => {
                if let Some(dialog) = self.game.npc_dialog.as_mut() {
                    dialog.rate = rate;
                    dialog.drop_open = true;
                    dialog.drop_type = panel_type::REPAIR;
                    dialog.drop_selected = None;
                    self.show_bag = true;
                }
            }
            ServerMessage::NpcSRepair { rate } => {
                if let Some(dialog) = self.game.npc_dialog.as_mut() {
                    dialog.rate = rate;
                    dialog.drop_open = true;
                    dialog.drop_type = panel_type::SPECIAL_REPAIR;
                    dialog.drop_selected = None;
                    self.show_bag = true;
                }
            }
            ServerMessage::SellItem { unique_id, count, success } => {
                if success {
                    if let Some(pos) = self.game.inventory.iter().position(|v| v.unique_id == unique_id) {
                        let slot = &mut self.game.inventory[pos];
                        if count >= slot.count {
                            *slot = UserItemView::default();
                        } else {
                            slot.count -= count;
                        }
                    }
                }
                if let Some(dialog) = self.game.npc_dialog.as_mut() {
                    if dialog.drop_selected == Some(unique_id) { dialog.drop_selected = None; }
                }
                self.game.selected_item = None;
            }
            ServerMessage::RepairItem { .. } => {}
            ServerMessage::ItemRepaired { unique_id, max_dura, current_dura } => {
                if let Some(item) = self.game.inventory.iter_mut().find(|v| v.unique_id == unique_id) {
                    item.max_dura = max_dura;
                    item.current_dura = current_dura;
                }
                for slot in self.game.equipment.iter_mut().flatten() {
                    if slot.1.unique_id == unique_id {
                        slot.1.max_dura = max_dura;
                        slot.1.current_dura = current_dura;
                    }
                }
            }
            ServerMessage::DuraChanged { unique_id, current_dura } => {
                if let Some(item) = self.game.inventory.iter_mut().find(|v| v.unique_id == unique_id) {
                    item.current_dura = current_dura;
                }
                for slot in self.game.equipment.iter_mut().flatten() {
                    if slot.1.unique_id == unique_id {
                        slot.1.current_dura = current_dura;
                    }
                }
            }
            ServerMessage::NewItemInfo(_) => {}
            ServerMessage::EquippedItem { slot, item } => {
                while self.game.equipment.len() <= slot as usize { self.game.equipment.push(None); }
                self.game.equipment[slot as usize] = Some((slot, item));
            }
            ServerMessage::GainedItem(item) => {
                self.add_inventory_item(item);
                self.play_sound(10118); // ClickItem
            }
            ServerMessage::DeleteItem { unique_id, count } => {
                if let Some(pos) = self.game.inventory.iter().position(|v| v.unique_id == unique_id) {
                    if count >= self.game.inventory[pos].count {
                        self.game.inventory[pos] = UserItemView::default();
                    } else {
                        self.game.inventory[pos].count -= count;
                    }
                }
                if self.game.selected_item == Some(unique_id) { self.game.selected_item = None; }
            }
            ServerMessage::EquipItem { unique_id, to, success, .. } => {
                if success {
                    if let Some(item) = self.inventory_take_by_uid(unique_id) {
                        while self.game.equipment.len() <= to as usize { self.game.equipment.push(None); }
                        self.game.equipment[to as usize] = Some((to as u8, item));
                        self.game.selected_item = None;
                    }
                } else if let Some(slot_entry) = self.game.equipment.get_mut(to as usize) {
                    if let Some((_, item)) = slot_entry.take() { self.add_inventory_item(item); }
                }
            }
            ServerMessage::RemoveItem { unique_id, to, success, .. } => {
                if success {
                    if let Some(slot_entry) = self.game.equipment.get_mut(to as usize) {
                        if let Some((_, item)) = slot_entry.take() {
                            if item.unique_id == unique_id { self.add_inventory_item(item); }
                        }
                    }
                }
            }
            ServerMessage::MoveItem { grid, from, to, success } => {
                self.game.selected_item = None;
                if success {
                    let (from, to) = (from as usize, to as usize);
                    if grid == protocol::ids::grid_type::INVENTORY {
                        self.ensure_inventory_slots();
                        if from < BAG_SLOTS && to < BAG_SLOTS {
                            self.game.inventory.swap(from, to);
                        }
                    } else if grid == protocol::ids::grid_type::TRADE {
                        if self.game.trade_items.len() < TRADE_SLOTS {
                            self.game.trade_items.resize(TRADE_SLOTS, None);
                        }
                        if from < TRADE_SLOTS && to < TRADE_SLOTS {
                            self.game.trade_items.swap(from, to);
                        }
                    }
                }
            }
            ServerMessage::MergeItem { grid_from, grid_to, id_from, id_to, success } => {
                if success {
                    self.apply_merge_item(grid_from, grid_to, id_from, id_to);
                } else {
                    self.game.selected_item = None;
                }
            }
            ServerMessage::SplitItem1 { grid, unique_id, count, success } => {
                if success && grid == protocol::ids::grid_type::INVENTORY {
                    if let Some(slot) = self.game.inventory.iter_mut()
                        .find(|v| v.unique_id == unique_id)
                    {
                        if slot.count > count {
                            slot.count -= count;
                        } else {
                            *slot = UserItemView::default();
                        }
                    }
                }
                self.game.selected_item = None;
            }
            ServerMessage::SplitItem { item, grid } => {
                if grid == protocol::ids::grid_type::INVENTORY {
                    if let Some(item) = item {
                        self.place_split_stack(item);
                    }
                }
                self.game.selected_item = None;
            }
            ServerMessage::InventoryRefresh { items } => {
                self.game.inventory = items.into_iter()
                    .map(|v| v.unwrap_or_default())
                    .collect();
                self.ensure_inventory_slots();
                if let Some(uid) = self.game.selected_item {
                    if !self.game.inventory.iter().any(|v| v.unique_id == uid) {
                        self.game.selected_item = None;
                    }
                }
            }
            ServerMessage::UseItem { unique_id, success, .. } => {
                if success {
                    self.play_sound(10118); // ClickItem
                    if self.game.selected_item == Some(unique_id) {
                        self.game.selected_item = None;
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
                self.game.push_chat(format!("获得金币 {amount}，当前金币 {total}"), 3);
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
            | ServerMessage::SetConcentration { .. } | ServerMessage::SetElemental { .. }
            | ServerMessage::Poisoned { .. } | ServerMessage::ObjectPoisoned { .. } => {}
            ServerMessage::MapEffect { x, y, effect, .. } => {
                // C# `S.MapEffect`：挖矿碎屑动画（`SpellEffect.Mine = 12`）。
                // Rust 客户端以短暂"碎石"飘字近似原版碎屑粒子效果。
                if effect == 12 {
                    self.game.effects.push(DamageEffect {
                        x, y, text: "碎石".to_string(), at: Instant::now(),
                    });
                }
            }
            ServerMessage::Magic { spell, cast, .. } => {
                // C# `S.Magic`：施法者本人的施法结果（方向取本地当前朝向）。
                if cast {
                    self.game.magic_cast_at.insert(spell, Instant::now());
                    let object_id = self.game.object_id;
                    let (x, y, direction) = (self.game.x, self.game.y, self.game.direction);
                    self.game.pending_cast_dedupe = Some((object_id, spell));
                    self.apply_spell_cast(object_id, x, y, direction, spell);
                }
            }
            ServerMessage::MagicCast { spell } => {
                // C# `S.MagicCast` 仅带 Spell；按本人对象播放施法动作并记录 CastTime。
                self.game.magic_cast_at.insert(spell, Instant::now());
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
                self.reset_to_login_screen();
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
            ServerMessage::GuildRequestWar => {
                // C# `GameScene.GuildRequestWar`：提示输入要开战的行会名。
                self.open_input_box("请输入要开战的行会名称", "", InputAction::GuildWar);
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
                    let Some(uid) = self.inventory_item(from as usize).map(|i| i.unique_id) else {
                        return;
                    };
                    let Some(item) = self.inventory_take_by_uid(uid) else { return };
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
                        if to >= 0 && self.place_inventory_slot(to as usize, &item) {
                            // 原版按服务端目标槽放回；失败/越界时才走原版 AddItem 兜底。
                        } else {
                            self.add_inventory_item(item);
                        }
                    }
                }
            }
            ServerMessage::LoseGold { gold } => {
                self.game.gold = self.game.gold.saturating_sub(gold);
                // 交易与商店都发 LoseGold；只有交易窗口打开时才记入自己交易栏。
                if self.game.trade_active {
                    self.game.trade_gold = self.game.trade_gold.saturating_add(gold);
                    self.game.trade_locked = false;
                }
                self.play_sound(10106);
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

    fn show_notice(&mut self, text: impl Into<String>) {
        let text = text.into();
        self.status = text.clone();
        self.confirm_box = Some(ConfirmState { text, action: ConfirmAction::Notice });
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

    fn confirm_amount_box(&mut self) {
        let Some(box_state) = self.amount_box.clone() else { return };
        let Some(amount) = box_state.parsed_amount() else { return };
        self.amount_box = None;
        self.focus = InputFocus::None;
        if amount == 0 {
            return;
        }
        match box_state.action {
            AmountAction::BuyItem { item_index, panel_type } => {
                self.send(ClientMessage::BuyItem {
                    item_index,
                    count: amount.min(u16::MAX as u32) as u16,
                    panel_type,
                });
            }
            AmountAction::SplitItem { grid, unique_id, max } => {
                // 原版 MirAmountBox：拆分数量必须 >=1 且 < 原数量。
                if amount >= 1 && amount < max {
                    self.send(ClientMessage::SplitItem {
                        grid, unique_id, count: amount.min(u16::MAX as u32) as u16,
                    });
                }
            }
            AmountAction::DropItem { unique_id, max } => {
                if amount >= 1 {
                    self.send(ClientMessage::DropItem {
                        unique_id, count: amount.min(max).min(u16::MAX as u32) as u16,
                    });
                    self.game.selected_item = None;
                }
            }
        }
    }

    /// 输入框回车：按用途发送对应协议包（同 C# `MirInputBox.OKButton_Click`）。
    pub(crate) fn confirm_input_box(&mut self) {
        let Some(box_state) = self.input_box.clone() else { return };
        let value = box_state.value.trim().to_string();
        self.input_box = None;
        self.focus = InputFocus::None;
        let empty = value.is_empty();
        match box_state.action {
            // 原版 GameScene.NPCRequestInput：OK 时无条件回传输入框内容（含空串）。
            InputAction::NpcInput { npc_id, page_name } => {
                self.send(ClientMessage::NpcConfirmInput { npc_id, page_name, value });
            }
            _ if empty => (),
            InputAction::AddFriend => self.send(ClientMessage::AddFriend { name: value, blocked: false }),
            InputAction::BlockFriend => self.send(ClientMessage::AddFriend { name: value, blocked: true }),
            InputAction::AddMemo(index) => self.send(ClientMessage::AddMemo { index, memo: value }),
            InputAction::AddMember => self.send(ClientMessage::AddMember { name: value }),
            InputAction::DelMember => self.send(ClientMessage::DelMember { name: value }),
            InputAction::AddMentor => self.send(ClientMessage::AddMentor { name: value }),
            InputAction::GuildName => self.send(ClientMessage::GuildNameReturn { name: value }),
            InputAction::GuildWar => self.send(ClientMessage::GuildWarReturn { name: value }),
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
            InputAction::DeleteCharacterName { index, name } => {
                if value == name {
                    self.send(ClientMessage::DeleteCharacter { index });
                } else {
                    self.show_notice("输入不正确");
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
            ConfirmAction::DropSingle { unique_id } => {
                if yes {
                    self.send(ClientMessage::DropItem { unique_id, count: 1 });
                    self.game.selected_item = None;
                }
            }
            ConfirmAction::DeleteCharacter { index, name } => {
                if yes {
                    self.open_input_box("请输入角色名。", "", InputAction::DeleteCharacterName {
                        index, name,
                    });
                }
            }
            ConfirmAction::TownRevive => {
                if yes { self.send(ClientMessage::TownRevive); }
            }
            ConfirmAction::AcceptReincarnation => {
                if yes { self.send(ClientMessage::AcceptReincarnation); }
            }
            ConfirmAction::Notice => {}
        }
    }

    /// 自己死亡动画（`ACT_DIE` 4 帧 × 100ms）是否已播完（C# `CMain.Time > User.DeadTime`）。
    fn self_die_anim_done_at(&self, now: Instant) -> bool {
        let duration = player_frame_def(ACT_DIE)
            .map(|d| d.count.max(1) as u64 * d.interval.max(1) as u64)
            .unwrap_or(400);
        self.game.dead_at
            .map(|t| now.saturating_duration_since(t).as_millis() as u64 >= duration)
            .unwrap_or(false)
    }

    /// 在 `anchor_id` 处挂一个 `Magic2/<base>` 图库特效（C# `Effect(Libraries.Magic2, base, count, duration, anchor)`）。
    fn spawn_magic_effect(
        &mut self, anchor_id: u32, x: i32, y: i32,
        base: usize, count: usize, duration_ms: u64,
    ) {
        self.game.spell_effects.push(SpellFx {
            lib: "Magic2", base, count, duration_ms, delay_ms: 0,
            anchor_id, x, y, at: Instant::now(),
        });
        if self.game.spell_effects.len() > 64 {
            let drop = self.game.spell_effects.len() - 64;
            self.game.spell_effects.drain(0..drop);
        }
    }

    /// 在 `anchor_id` 处挂上复活特效（C# `new Effect(Libraries.Magic2, 1220, 20, 2000, owner)`）。
    fn spawn_revive_effect(&mut self, anchor_id: u32, x: i32, y: i32, _now: Instant) {
        self.spawn_magic_effect(anchor_id, x, y, 1220, 20, 2000);
    }

    /// C# `GameScene.ChangeAttackMode`：Peace→Group→Guild→EnemyGuild→RedBrown→All→Peace，
    /// 300ms 节流；新值以服务端 `S.ChangeAMode` 回包为准。
    fn change_attack_mode(&mut self) {
        let now = Instant::now();
        if now < self.next_attack_mode_at { return; }
        self.next_attack_mode_at = now + Duration::from_millis(300);
        let mode = match self.game.a_mode {
            0 => 1, 1 => 2, 2 => 3, 3 => 4, 4 => 5, _ => 0,
        };
        self.send(ClientMessage::ChangeAMode { mode });
    }

    /// C# `GameScene.ChangePetMode`：Both→MoveOnly→AttackOnly→None→FocusMasterTarget→Both，
    /// 500ms 节流。
    fn change_pet_mode(&mut self) {
        let now = Instant::now();
        if now < self.next_pet_mode_at { return; }
        self.next_pet_mode_at = now + Duration::from_millis(500);
        let mode = match self.game.p_mode {
            0 => 1, 1 => 2, 2 => 3, 3 => 4, _ => 0,
        };
        self.send(ClientMessage::ChangePMode { mode });
    }

    /// 打开面板时按原版行为请求服务器数据。
    pub(crate) fn toggle_panel(&mut self, panel: &str) {
        if panel == "bigmap" && !self.show_big_map && self.game.big_map == 0 {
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

    /// 泵出入站消息：每帧限制处理条数与时间预算，进图初始化的大量对象包会分摊到多帧；
    /// 返回本轮是否处理过网络事件（主循环据此决定是否需要重绘）。
    fn pump_network(&mut self) -> bool {
        let started = Instant::now();
        let mut events = Vec::new();
        if let Some(net) = &self.net {
            // 清空唤醒标记：之后若网络线程再入队新消息会重新推 SDL 事件。
            net.wake_pending.store(false, Ordering::Release);
            for _ in 0..NETWORK_PUMP_MAX_EVENTS {
                match net.inbound.try_recv() {
                    Ok(event) => events.push(event),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        events.push(Err("连接线程已退出".into()));
                        break;
                    }
                }
                if started.elapsed() >= NETWORK_PUMP_BUDGET {
                    break;
                }
            }
        }
        let handled = !events.is_empty();
        for event in events { self.handle_event(event); }
        handled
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
                self.enter_select_scene(now);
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
        if self.screen == Screen::Select && self.select_fade < 10
            && now.duration_since(self.select_fade_at) >= Duration::from_millis(75)
        {
            self.select_fade += 1;
            self.select_fade_at = now;
        }
        if self.screen == Screen::Game && now.duration_since(self.map_anim_at) >= Duration::from_millis(100) {
            self.map_anim = self.map_anim.wrapping_add(1);
            self.map_anim_at = now;
        }
        self.game.effects.retain(|e| e.at.elapsed() < Duration::from_millis(900));
        self.game.spell_effects.retain(|fx| !fx.expired(now));
        self.game.buffs.retain(|(_, _, until)| *until > now);
        // C# `GameScene.DialogProcess`：死亡动画播完后弹出 `DiedTip` 复活确认框；
        // `!User.Dead` 时复位，等价于原版 `ShowReviveMessage` 的消费语义。
        if self.screen == Screen::Game && self.game.dead && !self.game.revive_prompted
            && self.self_die_anim_done_at(now)
            && self.confirm_box.is_none() && self.input_box.is_none()
            && self.amount_box.is_none()
        {
            self.game.revive_prompted = true;
            self.open_confirm("你已经死亡，是否要在城镇复活？", ConfirmAction::TownRevive);
        }
        if !self.game.dead {
            self.game.revive_prompted = false;
        }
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
            InputFocus::RegUserName => Some(&mut self.reg_user_name),
            InputFocus::RegBirthDate => Some(&mut self.reg_birth_date),
            InputFocus::RegQuestion => Some(&mut self.reg_question),
            InputFocus::RegAnswer => Some(&mut self.reg_answer),
            InputFocus::RegEmail => Some(&mut self.reg_email),
            InputFocus::ChangeAccount => Some(&mut self.change_account),
            InputFocus::ChangeCurrent => Some(&mut self.change_current),
            InputFocus::ChangeNew1 => Some(&mut self.change_new1),
            InputFocus::ChangeNew2 => Some(&mut self.change_new2),
            InputFocus::NewName => Some(&mut self.new_name),
            InputFocus::Chat => Some(&mut self.chat_input),
            InputFocus::InputBox => self.input_box.as_mut().map(|b| &mut b.value),
            InputFocus::Amount => self.amount_box.as_mut().map(|b| &mut b.value),
            InputFocus::None => None,
        }
    }

    fn on_text(&mut self, text: &str) {
        if self.focus == InputFocus::Amount {
            if let Some(box_state) = self.amount_box.as_mut() {
                for c in text.chars().filter(|c| c.is_ascii_digit()) {
                    if box_state.value.len() >= 10 { break; }
                    box_state.value.push(c);
                }
                if let Ok(value) = box_state.value.parse::<u32>() {
                    if value > box_state.max {
                        box_state.value = box_state.max.to_string();
                    }
                }
            }
            return;
        }
        let limit = match self.focus {
            InputFocus::LoginAccount | InputFocus::RegAccount | InputFocus::ChangeAccount =>
                MAX_ACCOUNT_ID_LENGTH,
            InputFocus::LoginPassword | InputFocus::RegPassword | InputFocus::RegConfirm
            | InputFocus::ChangeCurrent | InputFocus::ChangeNew1 | InputFocus::ChangeNew2 =>
                MAX_PASSWORD_LENGTH,
            InputFocus::RegUserName => 20,
            InputFocus::RegBirthDate => 10,
            InputFocus::RegQuestion | InputFocus::RegAnswer => 30,
            InputFocus::RegEmail => 50,
            InputFocus::NewName => MAX_CHARACTER_NAME_LENGTH,
            _ => usize::MAX,
        };
        if let Some(field) = self.focused_text() {
            for c in text.chars() {
                if field.chars().count() >= limit { break; }
                if !c.is_control() { field.push(c); }
            }
        }
    }

    fn on_key(&mut self, code: Keycode, mods: Mod) {
        if self.door_opening { return; }
        if self.amount_box.is_some() {
            match code {
                Keycode::Backspace => {
                    if let Some(box_state) = self.amount_box.as_mut() { box_state.value.pop(); }
                }
                Keycode::Return => self.confirm_amount_box(),
                _ => {}
            }
            return;
        }
        if self.input_box.is_some() {
            match code {
                Keycode::Backspace => { if let Some(b) = &mut self.input_box { b.value.pop(); } }
                Keycode::Return => self.confirm_input_box(),
                _ => {}
            }
            return;
        }
        if self.confirm_box.is_some() {
            if matches!(code, Keycode::Return | Keycode::Space) {
                self.confirm_message_box(true);
            }
            return;
        }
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
                    Keycode::Return
                        if !self.chat_input.is_empty() => {
                            let message = std::mem::take(&mut self.chat_input);
                            self.send(ClientMessage::Chat { message });
                        }
                    _ => {}
                }
                return;
            }
            // 原版 `KeyBindSettings` 默认绑定（修饰键规则见 C# `CMain.KeyDown`）：
            // ChangeAttackmode = Ctrl+H（Alt 任意、Shift 必须抬起）；
            // ChangePetmode = Ctrl+A（Shift 任意、Alt 必须抬起）。
            let ctrl = mods.contains(Mod::LCTRLMOD) || mods.contains(Mod::RCTRLMOD);
            let shift = mods.contains(Mod::LSHIFTMOD) || mods.contains(Mod::RSHIFTMOD);
            let alt = mods.contains(Mod::LALTMOD) || mods.contains(Mod::RALTMOD);
            if ctrl && !shift && code == Keycode::H {
                self.change_attack_mode();
                return;
            }
            if ctrl && !alt && code == Keycode::A {
                self.change_pet_mode();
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
                    Screen::Login if self.change_open => self.send_change_password(),
                    Screen::Login => {
                        if !valid_account_id_field(&self.account) {
                            self.focus = InputFocus::LoginAccount;
                        } else if !valid_password_field(&self.password) {
                            self.focus = InputFocus::LoginPassword;
                        } else {
                            self.login();
                        }
                    }
                    Screen::Select if self.confirm_box.is_some() => {}
                    Screen::Select if self.create_open && valid_character_name_field(&self.new_name) => {
                        self.create_character();
                    }
                    Screen::Select if self.create_open => self.focus = InputFocus::NewName,
                    Screen::Select if self.selected.is_some() && !self.entering_game => self.start_game(),
                    Screen::Game if !self.chat_input.is_empty() => {
                        let message = std::mem::take(&mut self.chat_input);
                        self.send(ClientMessage::Chat { message });
                    }
                    _ => {}
                }
            }
            // 空格只在游戏画面生效，避免在输入框里打空格触发攻击。
            Keycode::Space if self.screen == Screen::Game && !self.game.dead => {
                let spell = self.game.take_attack_spell();
                self.send(ClientMessage::Attack { direction: self.game.direction, spell });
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
        if self.game.dead { return; }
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
            let spell = self.game.take_attack_spell();
            self.send(ClientMessage::Attack { direction, spell });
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
        if self.game.dead { return; }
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
            let spell = self.game.take_attack_spell();
            self.send(ClientMessage::Attack { direction, spell });
            let swing = self.weapon_swing_sound();
            self.play_sound(swing);
        }
    }

    /// 鼠标按住移动（原版 `GameScene.CheckInput`）：左键按住走 1 格、右键按住跑 2 格，
    /// 光标相对人物的 8 方向决定朝向；单步间隔 600ms 与行走/奔跑动画对齐。
    /// 自动寻路（原版 `MapControl.AutoPath`）优先：逐格发 Walk，收到 UserLocation 后推进路径。
    fn update_mouse_movement(&mut self, now: Instant) {
        if self.screen != Screen::Game { return; }
        // C# `GameScene.CheckInput`：`if (User.Dead) return;`，死亡期间不能走路/奔跑/自动寻路。
        if self.game.dead { return; }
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
        if self.game.dead { return; }
        if let Some(magic) = self.game.magics.get(slot).cloned() {
            if self.magic_cast_blocked(&magic) { return; }
            if self.weapon_spell_cast(&magic) { return; }
            let (x, y, direction) = self.magic_cast_target();
            self.send(ClientMessage::Magic {
                object_id: self.game.object_id,
                spell: magic.spell, direction,
                target_id: self.game.target.unwrap_or(0),
                x, y, spell_target_lock: false,
            });
        }
    }

    /// C# `GameScene.UseMagic` 的武器技能分支（GameScene.cs:1640-1743）。
    /// 返回 `true` 表示已处理（无需走正常施法）：
    /// - 纯被动剑术/弓手专注类（Fencing/Slaying/SpiritSword/FatalSword/MPEater/
    ///   Hemorrhage/Focus/Meditation）：点击无动作；
    /// - 切换型（刺杀/半月/十字半月/双刀）：本地翻转 + 提示 + 发 `C.SpellToggle{CanUse}`；
    /// - 激活型（双龙斩/烈火剑法/反击/心神合一）：MP 检查后发 `C.SpellToggle{true}`。
    fn weapon_spell_cast(&mut self, magic: &ClientMagicView) -> bool {
        // C# `GameScene.UseMagic:1644-1655`：纯被动技能点击无动作。
        if matches!(magic.spell, spell::FENCING | spell::SLAYING | spell::SPIRIT_SWORD
            | spell::FATAL_SWORD | spell::MP_EATER | spell::HEMORRHAGE
            | spell::FOCUS | spell::MEDITATION) {
            return true;
        }
        // C# `GameScene.UseMagic:1657-1743`：武器技能开关/激活走 `C.SpellToggle`。
        if matches!(magic.spell, spell::THRUSTING | spell::HALF_MOON
            | spell::CROSS_HALF_MOON | spell::DOUBLE_SLASH) {
            self.toggle_weapon_spell(magic);
            return true;
        }
        if matches!(magic.spell, spell::TWIN_DRAKE_BLADE | spell::FLAMING_SWORD
            | spell::COUNTER_ATTACK | spell::MENTAL_STATE) {
            self.activate_weapon_spell(magic);
            return true;
        }
        false
    }

    /// C# `GameScene.UseMagic` 切换分支（GameScene.cs:1657-1693）：本地翻转开关
    /// （`actor.Thrusting = !actor.Thrusting` 等本地 bool）、聊天提示
    /// （`ChatType.Hint`）、`ToggleTime + 1000` 节流，发送 `C.SpellToggle{CanUse}`。
    fn toggle_weapon_spell(&mut self, magic: &ClientMagicView) {
        let now = Instant::now();
        if now < self.next_spell_toggle_at { return; }
        self.next_spell_toggle_at = now + Duration::from_millis(1000);
        let on = !self.game.toggle_states.contains(&magic.spell);
        if on {
            self.game.toggle_states.insert(magic.spell);
        } else {
            self.game.toggle_states.remove(&magic.spell);
        }
        self.game.push_chat(
            if on { format!("使用{}。", magic.name) } else { format!("不使用{}。", magic.name) },
            3,
        );
        self.send(ClientMessage::SpellToggle {
            spell: magic.spell, state: if on { 1 } else { 0 },
        });
    }

    /// C# 激活分支（TwinDrakeBlade/FlamingSword/CounterAttack/MentalState，
    /// GameScene.cs:1694-1740）：`Level*LevelCost + BaseCost` MP 检查，不足
    /// `OutputMessage(LowMana)`；够则 `ToggleTime + 500` 节流并发 `CanUse=true`
    /// （服务端扣 MP 并广播 `S.SpellToggle` / `ObjectMagic`）。
    fn activate_weapon_spell(&mut self, magic: &ClientMagicView) {
        let now = Instant::now();
        if now < self.next_spell_toggle_at { return; }
        self.next_spell_toggle_at = now + Duration::from_millis(500);
        let cost = magic.base_cost as i64 + magic.level as i64 * magic.level_cost as i64;
        if cost > self.game.mp as i64 {
            self.game.push_chat("魔法力不足。".into(), 2);
            return;
        }
        self.send(ClientMessage::SpellToggle { spell: magic.spell, state: 1 });
    }

    /// C# `GameScene.UseMagic` / `UseSpell`：`CMain.Time <= magic.CastTime + magic.Delay`
    /// 时阻止本地施法并提示剩余秒数（同一秒内只提示一次）。
    fn magic_cast_blocked(&mut self, magic: &ClientMagicView) -> bool {
        let delay = self.game.magic_delay_ms.get(&magic.spell).copied().unwrap_or(0);
        if delay <= 0 {
            return false;
        }
        let Some(cast_at) = self.game.magic_cast_at.get(&magic.spell).copied() else {
            return false;
        };
        let ready = cast_at + Duration::from_millis(delay as u64);
        let now = Instant::now();
        if now >= ready {
            return false;
        }
        if now >= self.next_cast_hint_at {
            self.next_cast_hint_at = now + Duration::from_secs(1);
            let remain_ms = ready.saturating_duration_since(now).as_millis() as i64;
            let secs = ((remain_ms.max(1) - 1) / 1000) + 1;
            self.game.push_chat(format!("您在 {} 秒内无法施放 {}。", secs, magic.name), 2);
        }
        true
    }

    /// C# `GameScene.UseSpell`：`location = target != null ? target.CurrentLocation : actor.NextMagicLocation`，
    /// `dir = (target == null || target == User) ? actor.NextMagicDirection : DirectionFromPoint(actor, target)`。
    /// `NextMagicLocation` 是按键时鼠标所在的 `MapControl.MapLocation`，这里从当前鼠标位置按同一规则换算
    /// （地面技能如火墙/爆裂火焰/冰咆哮/流星打击依赖该落点；之前客户端固定发 (0,0) 会落到地图左上角）。
    fn magic_cast_target(&self) -> (i32, i32, u8) {
        let target_pos = self.game.target
            .and_then(|id| self.game.monsters.get(&id).map(|m| (m.x, m.y)));
        let (x, y) = match target_pos {
            Some(pos) => pos,
            None => screen_to_cell_pos(
                self.game.x, self.game.y, self.mouse.0 as i32, self.mouse.1 as i32,
            ),
        };
        let direction = target_pos
            .and_then(|(tx, ty)| direction_from_cell_delta(tx - self.game.x, ty - self.game.y))
            .or_else(|| direction_from_cell_delta(x - self.game.x, y - self.game.y))
            .unwrap_or(self.game.direction);
        (x, y, direction)
    }

    fn create_character(&mut self) {
        if !valid_character_name_field(&self.new_name) {
            self.focus = InputFocus::NewName;
            self.status = "角色名不可用".into();
            return;
        }
        self.play_sound(10104);
        self.send(ClientMessage::NewCharacter {
            name: self.new_name.clone(), gender: self.gender, class_id: self.class_id,
        });
    }

    fn start_game(&mut self) {
        if self.entering_game {
            return;
        }
        if let Some(index) = self.selected {
            self.entering_game = true;
            self.entering_spinner_at = Instant::now();
            self.play_sound(10104);
            self.send(ClientMessage::StartGame { index });
        } else {
            self.show_notice("请先选择或创建角色");
        }
    }

    /// ESC：按原版顺序逐层关闭最上层窗口；返回 true 表示应当退出游戏。
    pub(crate) fn escape_pressed(&mut self) -> bool {
        if self.door_opening {
            false
        } else if self.amount_box.is_some() {
            self.amount_box = None;
            self.focus = InputFocus::None;
            false
        } else if self.input_box.is_some() {
            self.input_box = None;
            self.focus = InputFocus::None;
            false
        } else if self.confirm_box.is_some() {
            self.confirm_box = None;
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
            } else if self.game.storage_open {
                self.game.storage_open = false;
                self.game.storage_selected = None;
            } else if self.game.npc_dialog.is_some() {
                if self.npc_sub_goods_open() {
                    if let Some(dialog) = self.game.npc_dialog.as_mut() {
                        dialog.sub_open = false;
                        dialog.sub_selected = None;
                    }
                } else {
                    self.close_npc_dialog();
                }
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
            self.focus = InputFocus::LoginAccount;
            false
        } else if self.change_open {
            self.change_open = false;
            self.focus = InputFocus::LoginAccount;
            false
        } else if self.input_key_open {
            self.input_key_open = false;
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

    fn draw_image_alpha(&mut self, canvas: &mut Canvas<Window>, lib: &str, index: usize,
                        x: i32, y: i32, offset: bool, alpha: u8, additive: bool) {
        if alpha == 255 {
            if additive { self.draw_image_add(canvas, lib, index, x, y, offset); }
            else { self.draw_image(canvas, lib, index, x, y, offset); }
            return;
        }
        let Some(texture) = self.gfx.image_with_alpha(lib, index, alpha, additive) else { return };
        let (ox, oy) = if offset { self.gfx.image_offset(lib, index) } else { (0, 0) };
        let query = texture.query();
        let _ = canvas.copy(texture.as_ref(), None, Rect::new(
            x + ox as i32, y + oy as i32, query.width, query.height,
        ));
        drop(texture);
        self.gfx.reset_image_alpha(lib, index, additive);
    }

    /// 原版 `GameScene.NPCGoods` / `NPCPearlGoods` 的共同商品面板装载逻辑。
    fn apply_npc_goods(&mut self, items: Vec<UserItemView>, rate: f32, panel_type: u8,
                       hide_added_stats: Option<bool>, use_pearls: bool) {
        let Some(dialog) = self.game.npc_dialog.as_mut() else { return };
        dialog.goods = items;
        dialog.rate = rate;
        dialog.panel_type = panel_type;
        if let Some(hide_added_stats) = hide_added_stats {
            dialog.hide_added_stats = hide_added_stats;
        }
        dialog.use_pearls = use_pearls;
        dialog.goods_start = 0;
        dialog.goods_selected = None;
        dialog.sub_open = false;
        dialog.sub_goods.clear();
        dialog.sub_start = 0;
        dialog.sub_selected = None;
        let goods = &dialog.goods;
        let item_data = &self.game.item_data;
        let mut display: Vec<usize> = Vec::new();
        // 原版 NPCGoodsDialog.AddGoods：仅金币普通商店按模板去重；珍珠/二手/买回保留全部条目。
        if panel_type == panel_type::BUY && !use_pearls {
            for (i, item) in goods.iter().enumerate() {
                if !display.iter().any(|&j| goods[j].item_index == item.item_index) {
                    display.push(i);
                }
            }
        } else {
            display.extend(0..goods.len());
            if panel_type == panel_type::BUY_SUB {
                display.sort_by_key(|&i| {
                    let item = &goods[i];
                    user_item_price(item, item_data.get(&item.item_index))
                });
            }
        }
        dialog.display_goods = display;
        dialog.goods_open = true;
        self.show_bag = true;
    }

    fn draw_text(&mut self, canvas: &mut Canvas<Window>, text: &str, x: i32, y: i32, size: u16, color: Color) {
        if let Some((texture, w, h)) = self.gfx.text(text, size, color) {
            let _ = canvas.copy(texture.as_ref(), None, Rect::new(x, y, w, h));
        }
    }

    /// 带原版输入校验边框色的输入框：空值灰色、非法红色、合法绿色（原版 MirTextBox.BorderColour）。
    fn draw_validated_input(&mut self, canvas: &mut Canvas<Window>, x: i32, y: i32, w: i32, h: i32,
                            text: &str, password: bool, empty: bool, valid: bool) {
        let border = if empty {
            Color::RGB(110, 110, 110)
        } else if valid {
            Color::RGB(40, 200, 40)
        } else {
            Color::RGB(220, 40, 40)
        };
        canvas.set_draw_color(border);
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

    fn draw_version_label(&mut self, canvas: &mut Canvas<Window>) {
        // 原版 LoginScene.Version：背景左下方小字，不带全宽状态条。
        let y = SCREEN_H as i32 - 20;
        self.draw_text(canvas, "版本：RustCrystal 正式 1.0", 5, y, 12, Color::RGB(225, 225, 225));
    }

    fn draw_login_box(&mut self, canvas: &mut Canvas<Window>, px: i32, py: i32) {
        self.draw_image(canvas, "Prguse", 1084, px, py, false);
        self.draw_image(canvas, "Title", 30, px + 98, py + 12, false);
        self.draw_image(canvas, "Title", 31, px + 52, py + 83, false);
        self.draw_image(canvas, "Title", 32, px + 43, py + 105, false);

        let account_ok = valid_account_id_field(&self.account);
        let password_ok = valid_password_field(&self.password);
        self.draw_validated_input(canvas, px + 85, py + 85, 136, 18, &self.account.clone(), false,
            self.account.is_empty(), account_ok);
        self.draw_validated_input(canvas, px + 85, py + 108, 136, 18, &self.password.clone(), true,
            self.password.is_empty(), password_ok);

        let ready = account_ok && password_ok && self.login_ready && !self.enter_blocked_by_dialog();
        // 原版 OKButton 显式 Size=42x42；图像帧本身为 48x45，命中区按 42x42。
        self.draw_lib_button(canvas, "Title", 320, 321, 322, px + 227, py + 81, 42, 42, ready);
        self.draw_lib_button(canvas, "Title", 323, 324, 325, px + 60, py + 163, 100, 25, true);
        self.draw_lib_button(canvas, "Title", 326, 327, 328, px + 166, py + 163, 100, 25, true);
        self.draw_lib_button(canvas, "Title", 332, 333, 334, px + 60, py + 189, 100, 25, true);
        self.draw_lib_button(canvas, "Title", 329, 330, 331, px + 166, py + 189, 100, 25, true);
    }

    fn enter_blocked_by_dialog(&self) -> bool {
        self.register_open || self.change_open || self.input_key_open
    }

    fn draw_register_box(&mut self, canvas: &mut Canvas<Window>, dx: i32, dy: i32) {
        self.draw_image(canvas, "Prguse", 63, dx, dy, false);
        let account_ok = valid_account_id_field(&self.reg_account);
        let pw1_ok = valid_password_field(&self.reg_password);
        let pw2_ok = valid_password_field(&self.reg_confirm) && self.reg_password == self.reg_confirm;
        self.draw_validated_input(canvas, dx + 226, dy + 103, 136, 18, &self.reg_account.clone(), false,
            self.reg_account.is_empty(), account_ok);
        self.draw_validated_input(canvas, dx + 226, dy + 129, 136, 18, &self.reg_password.clone(), true,
            self.reg_password.is_empty(), pw1_ok);
        self.draw_validated_input(canvas, dx + 226, dy + 155, 136, 18, &self.reg_confirm.clone(), true,
            self.reg_confirm.is_empty(), pw2_ok);
        self.draw_validated_input(canvas, dx + 226, dy + 189, 136, 18, &self.reg_user_name.clone(), false,
            self.reg_user_name.is_empty(), valid_optional_user_name(&self.reg_user_name));
        self.draw_validated_input(canvas, dx + 226, dy + 215, 136, 18, &self.reg_birth_date.clone(), false,
            self.reg_birth_date.is_empty(), parse_birth_date(&self.reg_birth_date).is_some());
        self.draw_validated_input(canvas, dx + 226, dy + 250, 190, 18, &self.reg_question.clone(), false,
            self.reg_question.is_empty(), valid_optional_question(&self.reg_question));
        self.draw_validated_input(canvas, dx + 226, dy + 276, 190, 18, &self.reg_answer.clone(), true,
            self.reg_answer.is_empty(), valid_optional_question(&self.reg_answer));
        self.draw_validated_input(canvas, dx + 226, dy + 311, 136, 18, &self.reg_email.clone(), false,
            self.reg_email.is_empty(), valid_optional_email(&self.reg_email));

        // 原版说明框：尺寸 300x70，位于 (15,340)，随当前焦点字段切换。
        let desc = match self.focus {
            InputFocus::RegPassword | InputFocus::RegConfirm =>
                "描述：密码。\n 可用字符：a-z A-Z 0-9。\n 长度：在 5 到 15 个字符之间。",
            InputFocus::RegUserName =>
                "描述：用户名。\n 可用字符：全部。\n 长度：在 0 到 20 个字符之间。\n 可选字段。",
            InputFocus::RegBirthDate =>
                "描述：出生日期。\n 格式：yyyy-MM-dd。\n 长度：10 个字符。\n 可选字段。",
            InputFocus::RegQuestion =>
                "描述：密保问题。\n 可用字符：全部。\n 长度：在 0 到 30 个字符之间。\n 可选字段。",
            InputFocus::RegAnswer =>
                "描述：密保答案。\n 可用字符：全部。\n 长度：在 0 到 30 个字符之间。\n 可选字段。",
            InputFocus::RegEmail =>
                "描述：电子邮件地址。\n 格式：Example@Example.Com。\n 最大长度：50 个字符。\n 可选字段。",
            _ => "描述：账号ID。\n 可用字符：a-z A-Z 0-9。\n 长度：在 3 到 15 个字符之间。",
        };
        canvas.set_draw_color(Color::RGB(110, 110, 110));
        let _ = canvas.draw_rect(Rect::new(dx + 15, dy + 340, 300, 70));
        for (i, line) in desc.lines().enumerate() {
            self.draw_text(canvas, line, dx + 20, dy + 345 + i as i32 * 15, 13, Color::RGB(225, 225, 225));
        }
        self.draw_lib_button(canvas, "Title", 200, 201, 202, dx + 135, dy + 425, 76, 25,
            self.register_form_valid() && self.login_ready);
        self.draw_lib_button(canvas, "Title", 203, 204, 205, dx + 409, dy + 425, 76, 25, true);
    }

    fn draw_change_password_box(&mut self, canvas: &mut Canvas<Window>, dx: i32, dy: i32) {
        self.draw_image(canvas, "Prguse", 50, dx, dy, false);
        let account_ok = valid_account_id_field(&self.change_account);
        let current_ok = valid_password_field(&self.change_current);
        let new1_ok = valid_password_field(&self.change_new1);
        let new2_ok = valid_password_field(&self.change_new2) && self.change_new1 == self.change_new2;
        self.draw_validated_input(canvas, dx + 178, dy + 75, 136, 18, &self.change_account.clone(), false,
            self.change_account.is_empty(), account_ok);
        self.draw_validated_input(canvas, dx + 178, dy + 113, 136, 18, &self.change_current.clone(), true,
            self.change_current.is_empty(), current_ok);
        self.draw_validated_input(canvas, dx + 178, dy + 151, 136, 18, &self.change_new1.clone(), true,
            self.change_new1.is_empty(), new1_ok);
        self.draw_validated_input(canvas, dx + 178, dy + 188, 136, 18, &self.change_new2.clone(), true,
            self.change_new2.is_empty(), new2_ok);
        let ready = account_ok && current_ok && new1_ok && new2_ok && self.login_ready;
        self.draw_lib_button(canvas, "Title", 107, 108, 109, dx + 80, dy + 236, 84, 25, ready);
        self.draw_lib_button(canvas, "Title", 110, 111, 112, dx + 222, dy + 236, 84, 25, true);
    }

    fn draw_input_key_panel(&mut self, canvas: &mut Canvas<Window>, dx: i32, dy: i32) {
        self.draw_image(canvas, "Prguse", 1080, dx, dy, false);
        // 原版 InputKeyDialog 坐标：Esc(12,12)，Del(140,76)，Rand(76,236)，Enter(140,236)。
        self.draw_lib_button(canvas, "Title", 300, 301, 302, dx + 12, dy + 12, 32, 32, true);
        self.draw_centered(canvas, "Esc", dx + 12, dy + 12, 32, 32, 12, Color::WHITE);
        self.draw_lib_button(canvas, "Title", 303, 304, 305, dx + 140, dy + 76, 64, 32, true);
        self.draw_centered(canvas, "删除", dx + 140, dy + 76, 64, 32, 12, Color::WHITE);
        self.draw_lib_button(canvas, "Title", 309, 310, 311, dx + 76, dy + 236, 64, 32, true);
        self.draw_centered(canvas, "随机", dx + 76, dy + 236, 64, 32, 12, Color::WHITE);
        self.draw_lib_button(canvas, "Title", 306, 307, 308, dx + 140, dy + 236, 64, 32, true);
        self.draw_centered(canvas, "回车", dx + 140, dy + 236, 64, 32, 12, Color::WHITE);

        for (i, key) in self.input_key_numbers.clone().iter().enumerate() {
            let (x, y) = (dx + 12 + (i % 6) as i32 * 32, dy + 44 + (i / 6) as i32 * 32);
            self.draw_lib_button(canvas, "Prguse", 1081, 1082, 1083, x, y, 32, 30, true);
            self.draw_centered(canvas, &key.to_string(), x, y, 32, 30, 13, Color::WHITE);
        }
        for (i, key) in self.input_key_letters.clone().iter().enumerate() {
            let (x, y) = (dx + 12 + (i % 6) as i32 * 32, dy + 108 + (i / 6) as i32 * 32);
            self.draw_lib_button(canvas, "Prguse", 1081, 1082, 1083, x, y, 32, 30, true);
            self.draw_centered(canvas, &key.to_string(), x, y, 32, 30, 13, Color::WHITE);
        }
    }

    fn draw_login(&mut self, canvas: &mut Canvas<Window>) {
        // 登录界面静止在 ChrSel 第 0 帧背景；登录成功后单独播放 0~18 帧开门动画。
        let frame = if self.door_opening { self.login_frame } else { 0 };
        self.draw_image(canvas, "ChrSel", frame, 0, 0, false);
        if self.door_opening {
            canvas.present();
            return;
        }

        if !self.login_ready {
            // 原版连接阶段：背景上显示“正在尝试连接服务器”消息框，登录框尚不可操作。
            let (mx, my) = ui::message_origin();
            self.draw_image(canvas, "Prguse", 360, mx, my, false);
            self.draw_centered(canvas, "正在尝试连接服务器。", mx + 30, my + 40, 390, 80, 14,
                Color::WHITE);
            self.draw_lib_button(canvas, "Title", 210, 211, 212, mx + 360, my + 157, 76, 25, true);
        } else if self.change_open {
            self.draw_change_password_box(canvas, (SCREEN_W as i32 - 348) / 2, (SCREEN_H as i32 - 268) / 2);
        } else if self.register_open {
            self.draw_register_box(canvas, REGISTER_DIALOG.0, REGISTER_DIALOG.1);
        } else {
            self.draw_login_box(canvas, LOGIN_PANEL.0, LOGIN_PANEL.1);
            if self.input_key_open {
                self.draw_input_key_panel(canvas, (SCREEN_W as i32 - 216) / 2 + 285,
                    (SCREEN_H as i32 - 278) / 2 + 150);
            }
        }
        self.draw_version_label(canvas);
        if let Some(state) = self.confirm_box.clone() {
            self.draw_message_box(canvas, &state);
        }
        canvas.present();
    }

    fn draw_select(&mut self, canvas: &mut Canvas<Window>) {
        self.draw_image(canvas, "Prguse", 65, 0, 0, false);
        self.draw_image(canvas, "Title", 40, 468, 20, false);
        // 服务器名标签（原版 ServerLabel，水平居中于 155x17 区域）。
        self.draw_centered(canvas, "热血传奇", 432, 60, 155, 17, 15, Color::RGB(232, 210, 160));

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
            // 原版 CharacterDisplay：16 帧 × 250ms，FadeInDelay=75ms、FadeInRate=0.1。
            let alpha = ((self.select_fade as u16 * 255 + 5) / 10).min(255) as u8;
            self.draw_image_alpha(canvas, "ChrSel", frame, 260, 420, true, alpha, false);
            self.draw_image_alpha(canvas, "ChrSel", frame + 560, 260, 420, true, alpha, true);
            let last = format_last_access(info.last_access);
            self.draw_text(canvas, "最后在线:", 200, 609, 14, Color::RGB(204, 190, 160));
            self.draw_text(canvas, &last, 265, 609, 14, Color::RGB(232, 216, 184));
        }

        let xpoints = (SCREEN_W as i32 - 200) / 5;
        let bx = |p: i32| 100 + xpoints * p - xpoints / 2 - 50;
        let by = SCREEN_H as i32 - 32;
        let has_char = self.selected.is_some();
        self.draw_lib_button(canvas, "Title", 340, 341, 342, bx(1), by, 100, 25,
            has_char && !self.entering_game);
        // 原版 NewCharacterButton / DeleteCharacterButton 始终保持 Enabled=true。
        self.draw_lib_button(canvas, "Title", 343, 344, 345, bx(2), by, 100, 25, true);
        self.draw_lib_button(canvas, "Title", 346, 347, 348, bx(3), by, 100, 25, true);
        self.draw_lib_button(canvas, "Title", 349, 350, 351, bx(4), by, 100, 25, true);
        self.draw_lib_button(canvas, "Title", 352, 353, 354, bx(5), by, 100, 25, true);

        if self.entering_game {
            let frame = 940 + ((self.entering_spinner_at.elapsed().as_millis() / 100) as usize % 9);
            self.draw_image(canvas, "Prguse", frame, 470, 680, false);
        }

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

            let name_valid = valid_character_name_field(&self.new_name);
            self.draw_validated_input(canvas, dx + 325, dy + 268, 240, 20, &self.new_name.clone(),
                false, self.new_name.is_empty(), name_valid);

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
            // 职业说明位于右上说明框内（原版 MirLabel 位置 279,70，尺寸 278x170，自动换行）。
            for (line_no, line) in wrap_cjk(class_description(self.class_id), 19).into_iter().enumerate() {
                if line_no >= 9 { break; }
                self.draw_text(canvas, &line, dx + 280, dy + 76 + line_no as i32 * 17, 14,
                    Color::RGB(206, 194, 166));
            }

            self.draw_lib_button(canvas, "Title", 360, 361, 362,
                dx + 160, dy + 425, 60, 25, name_valid);
            self.draw_lib_button(canvas, "Title", 280, 281, 282,
                dx + 425, dy + 425, 60, 25, true);
        }

        if let Some(state) = self.confirm_box.clone() {
            self.draw_message_box(canvas, &state);
        }
        if let Some(state) = self.input_box.clone() {
            self.draw_input_box(canvas, &state);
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
        for g in self.game.ground_gold.values() {
            ents.push(WorldEntity { x: g.1, y: g.2, order: 0,
                marker: WorldMarker::GroundGold { amount: g.0, frame: gfx::gold_item_frame(g.0) } });
        }
        for item in self.game.ground_items.values() {
            ents.push(WorldEntity { x: item.x, y: item.y, order: 1,
                marker: WorldMarker::GroundItem { name: item.name.clone(), image: item.image } });
        }
        for npc in self.game.npcs.values() {
            ents.push(WorldEntity { x: npc.x, y: npc.y, order: 2,
                marker: WorldMarker::Npc {
                    name: npc.name.clone(), image: npc.image, dir: npc.direction,
                    name_colour: npc.name_colour, hidden: npc.hidden,
                } });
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
                    name_colour: m.name_colour, hidden: m.hidden,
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
                    name_colour: p.name_colour, hidden: p.hidden,
                } });
        }
        let self_anim = self.game.self_anim.unwrap_or(AnimState {
            action: ACT_STANDING, at: now, from: (self.game.x, self.game.y),
        });
        let (action, elapsed_ms, offset) = player_anim_state(self_anim.action, self_anim.at,
            self_anim.from, (self.game.x, self.game.y), self.game.dead, now);
        ents.push(WorldEntity { x: self.game.x, y: self.game.y, order: 5,
            marker: WorldMarker::Player {
                name: None, looks: self.self_looks(), dir: self.game.direction,
                action, elapsed_ms, offset,
                name_colour: self.game.name_colour, hidden: self.game.hidden,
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
        // 隐身对象按原版 0.5 不透明度绘制：临时设置共享纹理 alpha，画完立即复位。
        let alpha = self.draw_alpha;
        let texture = if alpha < 255 {
            self.gfx.image_with_alpha(lib, index as usize, alpha, additive)
        } else if additive {
            self.gfx.image_add(lib, index as usize)
        } else {
            self.gfx.image(lib, index as usize)
        }?;
        let (ox, oy) = self.gfx.image_offset(lib, index as usize);
        let (x, y) = (cell.0 + ox as i32, cell.1 + oy as i32);
        let q = texture.query();
        let (w, h) = (q.width as i32, q.height as i32);
        if x >= SCREEN_W as i32 || y >= SCREEN_H as i32 || x + w <= 0 || y + h <= 0 {
            if alpha < 255 {
                self.gfx.reset_image_alpha(lib, index as usize, additive);
            }
            return None;
        }
        let _ = canvas.copy(texture.as_ref(), None, Rect::new(x, y, q.width, q.height));
        if alpha < 255 {
            self.gfx.reset_image_alpha(lib, index as usize, additive);
        }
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
        // C# `MonsterObject.Draw` / `PlayerObject.Draw`：`if (Hidden) DXManager.SetOpacity(0.5F)`。
        let hidden = match &ent.marker {
            WorldMarker::Npc { hidden, .. }
            | WorldMarker::Monster { hidden, .. }
            | WorldMarker::Player { hidden, .. } => *hidden,
            _ => false,
        };
        self.draw_alpha = if hidden { 128 } else { 255 };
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
            WorldMarker::Npc { name, image, dir, name_colour, .. } => {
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
                    let colour = name_colour.map(argb_colour)
                        .unwrap_or(Color::RGB(180, 240, 230));
                    self.draw_text(canvas, name, centered(name, 12), label_y, 12, colour);
                } else if sprite.is_none() {
                    canvas.set_draw_color(Color::RGB(60, 190, 180));
                    let _ = canvas.fill_rect(Rect::new(cx - 10, feet - 28, 21, 27));
                }
            }
            WorldMarker::Monster { name, level, hp, max_hp, buffs, targeted, neutral,
                                   rarity, name_colour, image, dir, stage, phase_ms, action,
                                   elapsed_ms, .. } => {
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
                    // 服务端 `ObjectMonster.name_colour`（守卫天蓝/稀有度色）与
                    // `S.ObjectColourChanged` 优先于客户端兜底配色。
                    let color = if let Some(c) = name_colour {
                        argb_colour(*c)
                    } else if *neutral {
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
            WorldMarker::Player { name, looks, dir, action, elapsed_ms, name_colour, .. } => {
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
                        let colour = name_colour.map(argb_colour)
                            .unwrap_or(Color::RGB(180, 210, 255));
                        self.draw_text(canvas, name, centered(name, 11), label_y, 11, colour);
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
        self.draw_alpha = 255;
    }

    fn draw_game(&mut self, canvas: &mut Canvas<Window>) {
        self.draw_game_frame(canvas);
        canvas.present();
    }

    fn text_width(&mut self, text: &str, size: u16) -> i32 {
        self.gfx.text(text, size, Color::WHITE).map(|(_, w, _)| w as i32).unwrap_or(0)
    }

    /// 原版 `NPCDialog.NewText`：8 行可视、420px 自动换行、`<文字/@KEY>` 行内黄色按钮。
    fn npc_layout_tokens(&mut self, lines: &[String], scroll: usize) -> Vec<NpcDrawToken> {
        let (text_lines, _) = extract_npc_big_buttons(lines);
        let mut out = Vec::new();
        let mut row = 0i32;
        for line in text_lines.iter().skip(scroll) {
            if row >= 8 { break; }
            let mut x = 8i32;
            for token in parse_npc_tokens(line) {
                match token {
                    NpcToken::Text { text, color } => {
                        for ch in text.chars() {
                            let piece = ch.to_string();
                            let w = self.text_width(&piece, 12);
                            if x + w > 428 && x > 8 {
                                row += 1;
                                x = 8;
                                if row >= 8 { break; }
                            }
                            let y = 34 + row * 18;
                            out.push(NpcDrawToken { text: piece, key: None, link: None, color, x, y, w });
                            x += w;
                        }
                    }
                    NpcToken::Link { link } => {
                        let display = self.npc_link_display(&link);
                        for ch in display.chars() {
                            let piece = ch.to_string();
                            let w = self.text_width(&piece, 12);
                            if x + w > 428 && x > 8 {
                                row += 1;
                                x = 8;
                                if row >= 8 { break; }
                            }
                            let y = 34 + row * 18;
                            out.push(NpcDrawToken {
                                text: piece, key: None, link: Some(link.clone()),
                                color: Color::RGB(0, 255, 255), x, y, w,
                            });
                            x += w;
                        }
                    }
                    NpcToken::Button { label, key } => {
                        let w = self.text_width(&label, 12);
                        if x + w > 428 && x > 8 {
                            row += 1;
                            x = 8;
                            if row >= 8 { break; }
                        }
                        let y = 34 + row * 18;
                        out.push(NpcDrawToken {
                            text: label, key: Some(key), link: None,
                            color: Color::RGB(255, 224, 64), x, y, w,
                        });
                        x += w;
                    }
                }
            }
            row += 1;
        }
        out
    }

    /// 原版 `NPCDialog.GetDisplayNameForLink`：优先脚本自带名称，否则查本地定义表。
    pub(crate) fn npc_link_display(&self, link: &NpcLink) -> String {
        if let Some(name) = &link.name {
            return name.clone();
        }
        match link.kind {
            npc_link_kind::MONSTER => self.game.monster_data.get(&link.idx)
                .map(|m| m.name.clone()).unwrap_or_else(|| format!("Monster {}", link.idx)),
            npc_link_kind::NPC => self.game.npc_info.get(&link.idx)
                .map(|n| n.name.clone()).unwrap_or_else(|| format!("NPC {}", link.idx)),
            npc_link_kind::ITEM => self.game.item_data.get(&link.idx)
                .map(|i| i.name.clone()).unwrap_or_else(|| format!("物品 {}", link.idx)),
            _ => link.idx.to_string(),
        }
    }

    /// 原版 `NPCDialog.ShowTooltip` 的内容与图标：
    /// 标题（黄）+ 多行属性（白）+ 物品/怪物/NPC 图标。
    pub(crate) fn npc_link_tooltip(&self, link: &NpcLink) -> (String, Vec<String>, Option<(String, u16)>) {
        let unknown = match link.kind {
            npc_link_kind::MONSTER => format!("怪物编号: {}", link.idx),
            npc_link_kind::NPC => format!("NPC编号: {}", link.idx),
            _ => format!("物品编号: {}", link.idx),
        };
        match link.kind {
            npc_link_kind::MONSTER => {
                let Some(m) = self.game.monster_data.get(&link.idx) else {
                    return (unknown, vec!["正在加载怪物信息...".into()], None);
                };
                let lines = vec![
                    format!("等级: {}", m.level),
                    format!("生命: {}", m.max_hp),
                    format!("经验: {}", m.exp),
                    format!("攻击: {}~{}", m.min_dc, m.max_dc),
                    "魔法: 0~0".to_string(),
                    format!("物防: {}~{}", m.min_ac, m.max_ac),
                    format!("魔防: {}~{}", m.min_mac, m.max_mac),
                ];
                let image = gfx::monster_lib_name(m.image).map(|lib| (lib, 20u16));
                (m.name.clone(), lines, image)
            }
            npc_link_kind::NPC => {
                let Some(n) = self.game.npc_info.get(&link.idx) else {
                    return (unknown, vec!["正在加载NPC信息...".into()], None);
                };
                let map = if n.map_file.is_empty() { "未知地图".to_string() } else { n.map_file.clone() };
                let lines = vec![
                    format!("名称: {}", n.name),
                    format!("位置: {map}"),
                    format!("坐标: ({}, {})", n.x, n.y),
                ];
                let image = gfx::npc_lib_name(n.image).map(|lib| (lib, 0u16));
                (n.name.clone(), lines, image)
            }
            npc_link_kind::ITEM => {
                let Some(item) = self.game.item_data.get(&link.idx) else {
                    return (unknown, vec!["正在加载物品信息...".into()], None);
                };
                let mut lines = Vec::new();
                let kind_name = match item.kind {
                    0 => "武器", 1 => "衣服", 2 => "头盔", 3 => "项链", 4 => "手镯",
                    5 => "戒指", 6 => "护身符", 7 => "腰带", 8 => "靴子", 9 => "宝石",
                    10 => "消耗品", 11 => "书籍", 12 => "任务物品", _ => "",
                };
                if !kind_name.is_empty() {
                    lines.push(format!("类型: {kind_name}"));
                }
                if item.required_level > 0 {
                    lines.push(format!("等级要求 : {}", item.required_level));
                }
                if item.required_class > 0 {
                    let cls = match item.required_class {
                        1 => "战士", 2 => "法师", 3 => "道士", 4 => "弓手", 5 => "刺客", _ => "",
                    };
                    if !cls.is_empty() { lines.push(format!("职业要求 : {cls}")); }
                }
                (item.name.clone(), lines, Some(("Items".into(), item.image)))
            }
            _ => (unknown, Vec::new(), None),
        }
    }

    fn draw_npc_goods_dialog(&mut self, canvas: &mut Canvas<Window>, dialog: &NpcDialog,
                              y: i32, sub: bool) {
        let indices = if sub { dialog.sub_goods.clone() } else { dialog.display_goods.clone() };
        let start = if sub { dialog.sub_start } else { dialog.goods_start };
        let selected = if sub { dialog.sub_selected } else { dialog.goods_selected };
        let (mx, my) = (0i32, y);
        self.draw_image(canvas, "Prguse", 1000, mx, my, false);
        let title_idx = if dialog.panel_type == panel_type::CRAFT { 12 } else { 27 };
        self.draw_image(canvas, "Title", title_idx, mx + 20, my + 9, false);
        self.draw_lib_button(canvas, "Prguse2", 360, 361, 362, mx + 217, my + 3, 24, 21, true);
        if dialog.panel_type != panel_type::CRAFT {
            self.draw_lib_button(canvas, "Title", 312, 313, 314, mx + 77, my + 304, 80, 25, true);
        }
        if indices.len() > 8 {
            self.draw_lib_button(canvas, "Prguse2", 197, 198, 199, mx + 219, my + 35, 16, 14, true);
            self.draw_lib_button(canvas, "Prguse2", 207, 208, 209, mx + 219, my + 284, 16, 14, true);
            let interval = 108 / (indices.len() as i32 - 8).max(1);
            let bar_y = (49 + start as i32 * interval).clamp(49, 233 - 18);
            self.draw_lib_button(canvas, "Prguse2", 205, 206, 206, mx + 219, my + bar_y, 12, 18, true);
        }
        for row in 0..8usize {
            let Some(&goods_index) = indices.get(start + row) else { break };
            let Some(item) = dialog.goods.get(goods_index) else { continue };
            let cx = mx + 10;
            let cy = my + 34 + row as i32 * 33;
            if selected == Some(goods_index) {
                canvas.set_draw_color(Color::RGB(0, 255, 0));
                let _ = canvas.draw_rect(Rect::new(cx, cy, 205, 32));
                let _ = canvas.draw_line((cx + 40, cy), (cx + 40, cy + 32));
            }
            let idx = item.image as usize;
            let (tw, th) = self.gfx.true_size("Items", idx);
            let ix = cx + (40 - tw) / 2;
            let iy = cy + (32 - th) / 2;
            self.draw_image(canvas, "Items", idx, ix, iy, false);
            if item.count > 1 {
                self.draw_text(canvas, &item.count.to_string(), cx + 23, cy + 17, 10,
                    Color::RGB(255, 255, 0));
            }
            self.draw_text(canvas, &item.name, cx + 44, cy, 12, Color::WHITE);
            let info = self.game.item_data.get(&item.item_index);
            let price = (user_item_price(item, info) as f32 * dialog.rate) as u32;
            let price_text = if dialog.use_pearls {
                format!("价格：{price} 颗珍珠")
            } else {
                format!("价格：{price} 金币")
            };
            self.draw_text(canvas, &price_text, cx + 44, cy + 14, 11,
                Color::RGB(220, 220, 220));
            let multiple = dialog.goods.iter().filter(|g| g.item_index == item.item_index).count() > 1;
            if !sub && multiple {
                self.draw_image(canvas, "Prguse", 550, cx + 190, cy + 5, false);
            }
        }
    }

    fn drop_panel_info(&mut self, dialog: &NpcDialog) -> String {
        let prefix = match dialog.drop_type {
            panel_type::SELL => "出售：",
            panel_type::REPAIR => "修理：",
            panel_type::SPECIAL_REPAIR => "特殊修理：",
            _ => return String::new(),
        };
        let Some(uid) = dialog.drop_selected else { return prefix.to_string() };
        let Some(item) = self.inventory_item_by_uid(uid).cloned() else { return prefix.to_string() };
        let info = self.game.item_data.get(&item.item_index);
        let text = match dialog.drop_type {
            panel_type::SELL => (user_item_price(&item, info) / 2) as f32 * dialog.rate,
            panel_type::REPAIR => user_item_repair_price(&item, info) as f32 * dialog.rate,
            panel_type::SPECIAL_REPAIR => user_item_repair_price(&item, info) as f32 * 3.0 * dialog.rate,
            _ => 0.0,
        };
        format!("{prefix}{}{}", text as u32, "金币")
    }

    fn inventory_item_by_uid(&self, unique_id: u64) -> Option<&UserItemView> {
        self.game.inventory.iter().find(|it| it.unique_id == unique_id && it.unique_id != 0)
    }

    fn draw_npc_drop_dialog(&mut self, canvas: &mut Canvas<Window>, dialog: &NpcDialog, y: i32) {
        if !dialog.drop_open { return; }
        let (dx, dy) = (264i32, y);
        self.draw_image(canvas, "Prguse2", 351, dx, dy, false);
        let info = self.drop_panel_info(dialog);
        self.draw_text(canvas, &info, dx + 30, dy + 10, 12, Color::WHITE);
        let hold_normal = if dialog.drop_hold { 295 } else { 293 };
        self.draw_lib_button(canvas, "Title", hold_normal, 294, 295, dx + 114, dy + 36, 48, 25, true);
        self.draw_lib_button(canvas, "Title", 290, 291, 292, dx + 114, dy + 62, 48, 25, true);
        if let Some(uid) = dialog.drop_selected {
            if let Some(item) = self.inventory_item_by_uid(uid).cloned() {
                canvas.set_draw_color(Color::RGB(0, 255, 0));
                let _ = canvas.draw_rect(Rect::new(dx + 38, dy + 72, 36, 32));
                let idx = item.image as usize;
                let (tw, th) = self.gfx.true_size("Items", idx);
                let ix = dx + 38 + (36 - tw) / 2;
                let iy = dy + 72 + (32 - th) / 2;
                self.draw_image(canvas, "Items", idx, ix, iy, false);
            }
        }
    }

    fn draw_amount_box(&mut self, canvas: &mut Canvas<Window>) {
        let Some(state) = self.amount_box.clone() else { return };
        let (dx, dy) = ((SCREEN_W as i32 - 204) / 2, (SCREEN_H as i32 - 109) / 2);
        self.draw_image(canvas, "Prguse", 238, dx, dy, false);
        self.draw_text(canvas, &state.title, dx + 19, dy + 8, 12, Color::WHITE);
        let (tw, th) = self.gfx.true_size("Items", state.image as usize);
        let ix = dx + 15 + (38 - tw) / 2;
        let iy = dy + 34 + (34 - th) / 2;
        self.draw_image(canvas, "Items", state.image as usize, ix, iy, false);
        let parsed = state.value.parse::<u32>().ok();
        let border = match parsed {
            Some(v) if v == state.max => Color::RGB(255, 165, 0),
            Some(v) if v >= state.min => Color::RGB(0, 255, 0),
            _ => Color::RGB(255, 0, 0),
        };
        canvas.set_draw_color(border);
        let _ = canvas.draw_rect(Rect::new(dx + 58, dy + 43, 132, 19));
        canvas.set_draw_color(Color::RGB(24, 22, 20));
        let _ = canvas.fill_rect(Rect::new(dx + 59, dy + 44, 130, 17));
        if self.focus == InputFocus::Amount {
            let caret = if SystemTime::now().duration_since(UNIX_EPOCH)
                .map(|d| (d.as_millis() / 500) % 2 == 0).unwrap_or(true) { "|" } else { "" };
            self.draw_text(canvas, &format!("{}{}", state.value, caret), dx + 62, dy + 46, 12, Color::WHITE);
        } else {
            self.draw_text(canvas, &state.value, dx + 62, dy + 46, 12, Color::WHITE);
        }
        self.draw_lib_button(canvas, "Title", 200, 201, 202, dx + 23, dy + 76, 76, 25,
            parsed.is_some());
        self.draw_lib_button(canvas, "Title", 203, 204, 205, dx + 110, dy + 76, 76, 25, true);
        self.draw_lib_button(canvas, "Prguse2", 360, 361, 362, dx + 180, dy + 3, 24, 21, true);
    }

    fn draw_npc_dialog(&mut self, canvas: &mut Canvas<Window>, dialog: &NpcDialog) {
        let (text_lines, buttons) = extract_npc_big_buttons(&dialog.lines);
        let (_, has_text, big_y, total_height) = npc_big_button_layout(&dialog.lines);
        let scrollable = text_lines.len() > 8;
        self.draw_image(canvas, "Prguse", if scrollable { 385 } else { 384 }, 0, 0, false);
        let name = self.game.npcs.get(&dialog.object_id)
            .map(|n| n.name.split('_').next().unwrap_or(&n.name).to_string())
            .unwrap_or_default();
        if !name.is_empty() {
            self.draw_text(canvas, &name, 30, 6, 13, Color::RGB(222, 184, 135));
        }
        let tokens = self.npc_layout_tokens(&dialog.lines, dialog.scroll);
        for token in tokens {
            let color = if token.key.is_some() {
                let hovered = Rect::new(token.x, token.y, token.w.max(1) as u32, 18)
                    .contains((self.mouse.0 as i32, self.mouse.1 as i32));
                if hovered { Color::RGB(255, 0, 0) } else { Color::RGB(255, 224, 64) }
            } else if token.link.is_some() {
                let hovered = Rect::new(token.x, token.y, token.w.max(1) as u32, 18)
                    .contains((self.mouse.0 as i32, self.mouse.1 as i32));
                if hovered { Color::RGB(255, 165, 0) } else { Color::RGB(0, 255, 255) }
            } else {
                token.color
            };
            self.draw_text(canvas, &token.text, token.x, token.y, 12, color);
        }
        self.draw_lib_button(canvas, "Prguse2", 360, 361, 362, 413, 3, 24, 21, true);
        self.draw_lib_button(canvas, "Prguse2", 257, 258, 259, 390, 3, 24, 21, true);
        if scrollable {
            self.draw_lib_button(canvas, "Prguse2", 197, 198, 199, 417, 34, 16, 14, true);
            self.draw_lib_button(canvas, "Prguse2", 207, 208, 209, 417, 175, 16, 14, true);
            let interval = 108 / (text_lines.len() as i32 - 8).max(1);
            let bar_y = (48 + dialog.scroll as i32 * interval).clamp(47, 155);
            self.draw_lib_button(canvas, "Prguse2", 205, 206, 206, 417, bar_y, 12, 18, true);
        }
        if !buttons.is_empty() {
            let minimum = if has_text { 0 } else { 4 };
            let count = buttons.len().max(minimum);
            let rows = count.min(8);
            let mut offset = 0i32;
            for i in 0..rows {
                let idx = if count == 1 { 836 } else if i == 0 { 838 } else if i == count - 1 { 840 } else { 839 };
                let bg_x = 1 + if count == 1 { -1 } else { 0 };
                self.draw_image(canvas, "Title", idx, bg_x, big_y + offset, false);
                offset += match idx { 836 => 47, 838 => 43, 840 => 44, _ => 40 };
            }
            self.draw_image(canvas, "Title", 837, 0, big_y + offset, false);
            for row in 0..8usize {
                let Some(button) = buttons.get(dialog.big_scroll + row) else { break };
                let bx = 98i32;
                let by = big_y + 7 + row as i32 * 40;
                let hit = Rect::new(bx, by, 252, 33).contains((self.mouse.0 as i32, self.mouse.1 as i32));
                let frame = if self.mouse_down && hit { 843 } else if hit { 842 } else { 841 };
                self.draw_image(canvas, "Title", frame, bx, by, false);
                self.draw_centered(canvas, &button.label, bx, by + 4, 252, 25, 12, button.color);
            }
            if buttons.len() > 8 {
                self.draw_lib_button(canvas, "Prguse2", 197, 198, 199, 1 + 438 - 26, big_y + 17, 16, 14, true);
                self.draw_lib_button(canvas, "Prguse2", 207, 208, 209, 1 + 438 - 26,
                    big_y + (total_height - big_y) - 57, 16, 14, true);
            }
        }
        if dialog.goods_open {
            self.draw_npc_goods_dialog(canvas, dialog, total_height, false);
            if dialog.sub_open {
                self.draw_npc_goods_dialog(canvas, dialog, total_height, true);
            }
        }
        if dialog.drop_open {
            self.draw_npc_drop_dialog(canvas, dialog, total_height);
        }
        self.draw_amount_box(canvas);
    }
}

// ---------------------------------------------------------------------------
// 点击分发
// ---------------------------------------------------------------------------

impl App {
    fn npc_call(&mut self, dialog: &NpcDialog, key: &str) {
        if key.eq_ignore_ascii_case("@exit") {
            self.close_npc_dialog();
            return;
        }
        let now = Instant::now();
        if now < self.npc_click_at {
            return;
        }
        self.npc_click_at = now + Duration::from_secs(5);
        self.play_sound(10103);
        self.send(ClientMessage::CallNpc { object_id: dialog.object_id, key: key.to_string() });
    }

    fn npc_buy_selected(&mut self, sub: bool) {
        let Some(dialog) = self.game.npc_dialog.clone() else { return };
        let selected = if sub { dialog.sub_selected } else { dialog.goods_selected };
        let Some(goods_index) = selected else { return };
        let Some(item) = dialog.goods.get(goods_index).cloned() else { return };
        // 原版 NPCGoodsDialog.CheckSubGoods：珍珠商店不开包装子列表。
        if !sub && dialog.panel_type == panel_type::BUY && !dialog.use_pearls {
            let matching: Vec<usize> = dialog.goods.iter().enumerate()
                .filter(|(_, g)| g.item_index == item.item_index)
                .map(|(i, _)| i).collect();
            if matching.len() > 1 || dialog.sub_open {
                let mut sorted = matching;
                sorted.sort_by_key(|&i| {
                    let g = &dialog.goods[i];
                    user_item_price(g, self.game.item_data.get(&g.item_index))
                });
                if let Some(d) = self.game.npc_dialog.as_mut() {
                    d.sub_open = true;
                    d.sub_goods = sorted;
                    d.sub_start = 0;
                    d.sub_selected = None;
                }
                return;
            }
        }
        let info = self.game.item_data.get(&item.item_index).cloned();
        let stack_size = info.as_ref().map(|i| i.stack_size).unwrap_or(1).max(1);
        let total = user_item_price(&item, info.as_ref());
        let unit_price = ((total as f64 / item.count.max(1) as f64) * dialog.rate as f64) as u64;
        let buy_panel = if dialog.panel_type == panel_type::BUY_SUB {
            panel_type::BUY_SUB
        } else {
            panel_type::BUY
        };
        let balance = if dialog.use_pearls {
            self.game.pearl_count.max(0) as u64
        } else {
            self.game.gold as u64
        };
        let lack_text = if dialog.use_pearls { "你的珍珠不足。" } else { "金币不足。" };
        if stack_size > 1 {
            let affordable = if unit_price > 0 {
                (balance / unit_price).min(stack_size as u64)
            } else {
                stack_size as u64
            };
            let max_quantity = affordable.min(u16::MAX as u64) as u32;
            if max_quantity == 0 {
                self.push_hint(lack_text);
                return;
            }
            let default_amount = (item.count as u32).min(max_quantity).max(1);
            self.open_amount_box("购买数量：", item.image, max_quantity, default_amount,
                AmountAction::BuyItem { item_index: item.unique_id, panel_type: buy_panel });
        } else {
            let cost = (total as f64 * dialog.rate as f64) as u64;
            if balance < cost {
                self.push_hint(lack_text);
                return;
            }
            let free = (0..86usize).filter(|&i| self.inventory_item(i).is_none()).count();
            if free == 0 {
                self.push_hint("存储空间不足。");
                return;
            }
            self.play_sound(10103);
            self.send(ClientMessage::BuyItem {
                item_index: item.unique_id, count: 1, panel_type: buy_panel,
            });
        }
    }

    fn npc_drop_pick(&mut self, unique_id: u64) {
        let Some(dialog) = self.game.npc_dialog.as_mut() else { return };
        if !dialog.drop_open { return; }
        dialog.drop_selected = Some(unique_id);
        let hold = dialog.drop_hold;
        self.play_sound(10103);
        if hold {
            self.npc_confirm_drop();
        }
    }

    fn npc_confirm_drop(&mut self) {
        let Some(dialog) = self.game.npc_dialog.clone() else { return };
        let Some(unique_id) = dialog.drop_selected else { return };
        let Some(item) = self.inventory_item_by_uid(unique_id).cloned() else { return };
        let info = self.game.item_data.get(&item.item_index).cloned();
        match dialog.drop_type {
            panel_type::SELL => {
                let price = ((user_item_price(&item, info.as_ref()) / 2) as f64
                    * dialog.rate as f64) as u64;
                if self.game.gold as u64 + price > u32::MAX as u64 {
                    self.push_hint("无法携带更多金币。");
                    return;
                }
                self.play_sound(10103);
                self.send(ClientMessage::SellItem { unique_id, count: item.count });
            }
            panel_type::REPAIR => {
                let cost = (user_item_repair_price(&item, info.as_ref()) as f64
                    * dialog.rate as f64) as u64;
                if (self.game.gold as u64) < cost {
                    self.push_hint("金币不足。");
                    return;
                }
                self.play_sound(10103);
                self.send(ClientMessage::RepairItem { unique_id });
            }
            panel_type::SPECIAL_REPAIR => {
                let cost = (user_item_repair_price(&item, info.as_ref()) as f64 * 3.0
                    * dialog.rate as f64) as u64;
                if (self.game.gold as u64) < cost {
                    self.push_hint("金币不足。");
                    return;
                }
                self.play_sound(10103);
                self.send(ClientMessage::SRepairItem { unique_id });
            }
            _ => return,
        }
        if let Some(d) = self.game.npc_dialog.as_mut() {
            d.drop_selected = None;
        }
    }

    fn npc_goods_click_at(&mut self, ix: i32, iy: i32, y: i32, sub: bool, double: bool,
                          left: bool) -> bool {
        let gy = iy - y;
        if !(0..244).contains(&ix) || !(0..334).contains(&gy) {
            return false;
        }
        if !left { return true; }
        let Some((indices_len, start, is_craft)) = self.game.npc_dialog.as_ref().map(|dialog| {
            let len = if sub { dialog.sub_goods.len() } else { dialog.display_goods.len() };
            let start = if sub { dialog.sub_start } else { dialog.goods_start };
            (len, start, dialog.panel_type == panel_type::CRAFT)
        }) else { return false };
        if Rect::new(217, 3, 24, 21).contains((ix, gy)) {
            if sub {
                if let Some(d) = self.game.npc_dialog.as_mut() {
                    d.sub_open = false;
                    d.sub_selected = None;
                }
            } else if let Some(d) = self.game.npc_dialog.as_mut() {
                d.goods_open = false;
            }
            self.play_sound(10103);
            return true;
        }
        if indices_len > 8 && Rect::new(219, 35, 16, 14).contains((ix, gy)) {
            if let Some(d) = self.game.npc_dialog.as_mut() {
                if sub { d.sub_start = d.sub_start.saturating_sub(1); }
                else { d.goods_start = d.goods_start.saturating_sub(1); }
            }
            return true;
        }
        if indices_len > 8 && Rect::new(219, 284, 16, 14).contains((ix, gy)) {
            if let Some(d) = self.game.npc_dialog.as_mut() {
                if sub {
                    if d.sub_start + 8 < indices_len { d.sub_start += 1; }
                } else if d.goods_start + 8 < indices_len {
                    d.goods_start += 1;
                }
            }
            return true;
        }
        if !is_craft && Rect::new(77, 304, 80, 25).contains((ix, gy)) {
            self.npc_buy_selected(sub);
            return true;
        }
        for row in 0..8usize {
            let cy = 34 + row as i32 * 33;
            if Rect::new(10, cy, 205, 32).contains((ix, gy)) {
                let goods_index = {
                    let Some(d) = self.game.npc_dialog.as_ref() else { return true };
                    let list = if sub { &d.sub_goods } else { &d.display_goods };
                    list.get(start + row).copied()
                };
                let Some(goods_index) = goods_index else { return true };
                if let Some(d) = self.game.npc_dialog.as_mut() {
                    if sub { d.sub_selected = Some(goods_index); }
                    else { d.goods_selected = Some(goods_index); }
                }
                self.play_sound(10103);
                if double {
                    self.npc_buy_selected(sub);
                }
                return true;
            }
        }
        true
    }

    fn npc_drop_click_at(&mut self, ix: i32, iy: i32, y: i32, left: bool) -> bool {
        if !(264..440).contains(&ix) || !(y..y + 147).contains(&iy) {
            return false;
        }
        if !left { return true; }
        let dx = 264;
        let dy = y;
        if Rect::new(dx + 114, dy + 36, 48, 25).contains((ix, iy)) {
            if let Some(d) = self.game.npc_dialog.as_mut() { d.drop_hold = !d.drop_hold; }
            self.play_sound(10103);
            return true;
        }
        if Rect::new(dx + 114, dy + 62, 48, 25).contains((ix, iy)) {
            self.npc_confirm_drop();
            return true;
        }
        if Rect::new(dx + 20, dy + 55, 75, 75).contains((ix, iy)) {
            if let Some(uid) = self.game.selected_item {
                self.npc_drop_pick(uid);
            }
            return true;
        }
        true
    }

    fn npc_click(&mut self, ix: i32, iy: i32, double: bool, left: bool) -> bool {
        let Some(dialog) = self.game.npc_dialog.clone() else { return false };
        let (text_lines, buttons) = extract_npc_big_buttons(&dialog.lines);
        let (_, has_text, big_y, total_height) = npc_big_button_layout(&dialog.lines);
        if Rect::new(0, 0, 440, total_height as u32).contains((ix, iy)) {
            if !left { return true; }
            if Rect::new(413, 3, 24, 21).contains((ix, iy)) {
                self.play_sound(10103);
                self.close_npc_dialog();
                return true;
            }
            if Rect::new(390, 3, 24, 21).contains((ix, iy)) {
                self.play_sound(10103);
                self.show_help = true;
                if let Some(page) = ui::HELP_TITLES.iter().position(|t| *t == "购买") {
                    self.help_page = page;
                }
                return true;
            }
            for token in self.npc_layout_tokens(&dialog.lines, dialog.scroll) {
                if token.key.is_none() && token.link.is_none() { continue; }
                if Rect::new(token.x, token.y, token.w.max(1) as u32, 18).contains((ix, iy)) {
                    if let Some(key) = token.key {
                        self.npc_call(&dialog, &key);
                    }
                    // 原版 NewLink.Click 仅隐藏 tooltip，不触发 CallNPC。
                    return true;
                }
            }
            if !buttons.is_empty() {
                if buttons.len() > 8
                    && Rect::new(1 + 438 - 26, big_y + 17, 16, 14).contains((ix, iy))
                {
                    if let Some(d) = self.game.npc_dialog.as_mut() {
                        d.big_scroll = d.big_scroll.saturating_sub(1);
                    }
                    return true;
                }
                if buttons.len() > 8
                    && Rect::new(1 + 438 - 26, big_y + (total_height - big_y) - 57, 16, 14)
                        .contains((ix, iy))
                {
                    if let Some(d) = self.game.npc_dialog.as_mut() {
                        if d.big_scroll + 8 < buttons.len() { d.big_scroll += 1; }
                    }
                    return true;
                }
                for row in 0..8usize {
                    let by = big_y + 7 + row as i32 * 40;
                    if Rect::new(98, by, 252, 33).contains((ix, iy)) {
                        if let Some(button) = buttons.get(dialog.big_scroll + row) {
                            self.npc_call(&dialog, &button.key);
                        }
                        return true;
                    }
                }
            }
            let _ = (text_lines.len(), has_text);
            return true;
        }
        if dialog.goods_open {
            if dialog.sub_open && self.npc_goods_click_at(ix, iy, total_height, true, double, left) {
                return true;
            }
            if self.npc_goods_click_at(ix, iy, total_height, false, double, left) {
                return true;
            }
        }
        dialog.drop_open && self.npc_drop_click_at(ix, iy, total_height, left)
    }

    fn scroll_npc(&mut self, delta: i32) -> bool {
        let Some(dialog) = self.game.npc_dialog.clone() else { return false };
        let (mx, my) = (self.mouse.0 as i32, self.mouse.1 as i32);
        let (text_lines, buttons) = extract_npc_big_buttons(&dialog.lines);
        let (_, _, _, total_height) = npc_big_button_layout(&dialog.lines);
        if dialog.sub_open && (0..244).contains(&mx)
            && (total_height..total_height + 334).contains(&my)
        {
            if let Some(d) = self.game.npc_dialog.as_mut() {
                let len = d.sub_goods.len();
                if delta > 0 { d.sub_start = d.sub_start.saturating_sub(1); }
                else if d.sub_start + 8 < len { d.sub_start += 1; }
            }
            return true;
        }
        if dialog.goods_open && (0..244).contains(&mx)
            && (total_height..total_height + 334).contains(&my)
        {
            if let Some(d) = self.game.npc_dialog.as_mut() {
                let len = d.display_goods.len();
                if delta > 0 { d.goods_start = d.goods_start.saturating_sub(1); }
                else if d.goods_start + 8 < len { d.goods_start += 1; }
            }
            return true;
        }
        if (0..440).contains(&mx) && (0..total_height).contains(&my) {
            if text_lines.len() > 8 {
                if let Some(d) = self.game.npc_dialog.as_mut() {
                    let max_start = text_lines.len() - 8;
                    if delta > 0 { d.scroll = d.scroll.saturating_sub(1); }
                    else if d.scroll < max_start { d.scroll += 1; }
                }
            } else if buttons.len() > 8 {
                if let Some(d) = self.game.npc_dialog.as_mut() {
                    if delta > 0 { d.big_scroll = d.big_scroll.saturating_sub(1); }
                    else if d.big_scroll + 8 < buttons.len() { d.big_scroll += 1; }
                }
            }
            return true;
        }
        false
    }

    fn init_input_key(&mut self) {
        if self.input_key_letters.is_empty() {
            self.input_key_letters = "ABCDEFGHIJKLMNOPQRSTUVWXYZ".chars().collect();
            self.input_key_numbers = "0123456789".chars().collect();
        }
    }

    fn shuffle_input_key(&mut self) {
        self.init_input_key();
        let seed = SystemTime::now().duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64).unwrap_or(0x9e37_79b9_7f4a_7c15) | 1;
        let mut state = seed;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for v in [&mut self.input_key_letters, &mut self.input_key_numbers] {
            for i in (1..v.len()).rev() {
                let j = (next() as usize) % (i + 1);
                v.swap(i, j);
            }
        }
    }

    fn input_key_append(&mut self, ch: char) {
        if self.focus != InputFocus::LoginAccount {
            self.focus = InputFocus::LoginPassword;
        }
        let ch = ch.to_ascii_lowercase();
        let current = if self.focus == InputFocus::LoginAccount {
            self.account.clone()
        } else {
            self.password.clone()
        };
        let limit = if self.focus == InputFocus::LoginAccount {
            MAX_ACCOUNT_ID_LENGTH
        } else {
            MAX_PASSWORD_LENGTH
        };
        if current.chars().count() >= limit {
            return;
        }
        self.play_sound(10104);
        if let Some(field) = self.focused_text() {
            field.push(ch);
        }
    }

    fn input_key_delete(&mut self) {
        if self.focus != InputFocus::LoginAccount {
            self.focus = InputFocus::LoginPassword;
        }
        if let Some(field) = self.focused_text() {
            field.pop();
        }
    }

    fn input_key_click(&mut self, ix: i32, iy: i32) -> bool {
        let (dx, dy) = ((SCREEN_W as i32 - 216) / 2 + 285, (SCREEN_H as i32 - 278) / 2 + 150);
        if !Rect::new(dx, dy, 216, 278).contains((ix, iy)) {
            return false;
        }
        if Rect::new(dx + 12, dy + 12, 32, 32).contains((ix, iy)) {
            self.input_key_open = false;
            self.play_sound(10104);
            return true;
        }
        if Rect::new(dx + 140, dy + 76, 64, 32).contains((ix, iy)) {
            self.input_key_delete();
            return true;
        }
        if Rect::new(dx + 76, dy + 236, 64, 32).contains((ix, iy)) {
            self.shuffle_input_key();
            self.play_sound(10104);
            return true;
        }
        if Rect::new(dx + 140, dy + 236, 64, 32).contains((ix, iy)) {
            self.login();
            return true;
        }
        for (i, key) in self.input_key_numbers.clone().iter().enumerate() {
            let (x, y) = (dx + 12 + (i % 6) as i32 * 32, dy + 44 + (i / 6) as i32 * 32);
            if Rect::new(x, y, 32, 30).contains((ix, iy)) {
                self.input_key_append(*key);
                return true;
            }
        }
        for (i, key) in self.input_key_letters.clone().iter().enumerate() {
            let (x, y) = (dx + 12 + (i % 6) as i32 * 32, dy + 108 + (i / 6) as i32 * 32);
            if Rect::new(x, y, 32, 30).contains((ix, iy)) {
                self.input_key_append(*key);
                return true;
            }
        }
        true
    }

    fn login_click(&mut self, x: f32, y: f32) {
        if self.door_opening { return; }
        let (ix, iy) = (x as i32, y as i32);
        // 只有模态确认框/输入框才在登录场景走通用面板命中；避免旧游戏面板状态吞点击。
        if (self.confirm_box.is_some() || self.input_box.is_some())
            && self.panel_click(ix, iy, true, false)
        {
            return;
        }
        if !self.login_ready {
            let (mx, my) = ui::message_origin();
            if Rect::new(mx + 360, my + 157, 76, 25).contains((ix, iy)) {
                self.quit_requested = true;
            }
            return;
        }
        if self.change_open {
            let (dx, dy) = ((SCREEN_W as i32 - 348) / 2, (SCREEN_H as i32 - 268) / 2);
            if Rect::new(dx + 178, dy + 75, 136, 18).contains((ix, iy)) {
                self.focus = InputFocus::ChangeAccount;
            } else if Rect::new(dx + 178, dy + 113, 136, 18).contains((ix, iy)) {
                self.focus = InputFocus::ChangeCurrent;
            } else if Rect::new(dx + 178, dy + 151, 136, 18).contains((ix, iy)) {
                self.focus = InputFocus::ChangeNew1;
            } else if Rect::new(dx + 178, dy + 188, 136, 18).contains((ix, iy)) {
                self.focus = InputFocus::ChangeNew2;
            } else if Rect::new(dx + 80, dy + 236, 84, 25).contains((ix, iy)) {
                self.send_change_password();
            } else if Rect::new(dx + 222, dy + 236, 84, 25).contains((ix, iy)) {
                self.change_open = false;
                self.focus = InputFocus::LoginAccount;
                self.play_sound(10104);
            }
            return;
        }
        if self.register_open {
            let (dx, dy) = REGISTER_DIALOG;
            if Rect::new(dx + 226, dy + 103, 136, 18).contains((ix, iy)) {
                self.focus = InputFocus::RegAccount;
            } else if Rect::new(dx + 226, dy + 129, 136, 18).contains((ix, iy)) {
                self.focus = InputFocus::RegPassword;
            } else if Rect::new(dx + 226, dy + 155, 136, 18).contains((ix, iy)) {
                self.focus = InputFocus::RegConfirm;
            } else if Rect::new(dx + 226, dy + 189, 136, 18).contains((ix, iy)) {
                self.focus = InputFocus::RegUserName;
            } else if Rect::new(dx + 226, dy + 215, 136, 18).contains((ix, iy)) {
                self.focus = InputFocus::RegBirthDate;
            } else if Rect::new(dx + 226, dy + 250, 190, 18).contains((ix, iy)) {
                self.focus = InputFocus::RegQuestion;
            } else if Rect::new(dx + 226, dy + 276, 190, 18).contains((ix, iy)) {
                self.focus = InputFocus::RegAnswer;
            } else if Rect::new(dx + 226, dy + 311, 136, 18).contains((ix, iy)) {
                self.focus = InputFocus::RegEmail;
            } else if Rect::new(dx + 135, dy + 425, 76, 25).contains((ix, iy)) {
                self.register();
            } else if Rect::new(dx + 409, dy + 425, 76, 25).contains((ix, iy)) {
                self.register_open = false;
                self.focus = InputFocus::LoginAccount;
                self.play_sound(10104);
            }
            return;
        }
        if self.input_key_open && self.input_key_click(ix, iy) {
            return;
        }

        let (px, py) = LOGIN_PANEL;
        if Rect::new(px + 227, py + 81, 42, 42).contains((ix, iy)) {
            self.login();
        } else if Rect::new(px + 60, py + 163, 100, 25).contains((ix, iy)) {
            self.play_sound(10104);
            self.register_open = true;
            self.input_key_open = false;
            self.focus = InputFocus::RegAccount;
        } else if Rect::new(px + 166, py + 163, 100, 25).contains((ix, iy)) {
            self.play_sound(10104);
            self.change_open = true;
            self.input_key_open = false;
            self.change_account.clear();
            self.change_current.clear();
            self.change_new1.clear();
            self.change_new2.clear();
            self.focus = InputFocus::ChangeAccount;
        } else if Rect::new(px + 60, py + 189, 100, 25).contains((ix, iy)) {
            self.play_sound(10104);
            self.input_key_open = !self.input_key_open;
            if self.input_key_open {
                self.init_input_key();
                if self.focus != InputFocus::LoginAccount && self.focus != InputFocus::LoginPassword {
                    self.focus = InputFocus::LoginAccount;
                }
            }
        } else if Rect::new(px + 166, py + 189, 100, 25).contains((ix, iy)) {
            self.quit_requested = true;
        } else if Rect::new(px + 85, py + 85, 136, 18).contains((ix, iy)) {
            self.focus = InputFocus::LoginAccount;
        } else if Rect::new(px + 85, py + 108, 136, 18).contains((ix, iy)) {
            self.focus = InputFocus::LoginPassword;
        }
    }

    fn select_click(&mut self, x: f32, y: f32) {
        let (ix, iy) = (x as i32, y as i32);
        // 删除确认框/输入角色名框为模态层（panel_click 已实现按钮命中）。
        if self.confirm_box.is_some() || self.input_box.is_some() {
            self.panel_click(ix, iy, true, false);
            return;
        }
        if self.create_open {
            let (dx, dy) = CREATE_DIALOG;
            for i in 0..5 {
                if Rect::new(dx + 323 + i * 50, dy + 296, 44, 42).contains((ix, iy))
                    && self.class_id != i as u8 {
                        self.class_id = i as u8;
                        self.reset_select_anim();
                        self.play_sound(10103);
                    }
            }
            for i in 0..2 {
                if Rect::new(dx + 323 + i * 50, dy + 343, 44, 42).contains((ix, iy))
                    && self.gender != i as u8 {
                        self.gender = i as u8;
                        self.reset_select_anim();
                        self.play_sound(10103);
                    }
            }
            if Rect::new(dx + 325, dy + 268, 240, 20).contains((ix, iy)) {
                self.focus = InputFocus::NewName;
            } else if Rect::new(dx + 160, dy + 425, 60, 25).contains((ix, iy)) {
                if valid_character_name_field(&self.new_name) {
                    self.create_character();
                } else {
                    self.focus = InputFocus::NewName;
                    self.status = "角色名不可用".into();
                }
            } else if Rect::new(dx + 425, dy + 425, 60, 25).contains((ix, iy)) {
                self.create_open = false;
                self.focus = InputFocus::None;
                self.play_sound(10104);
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
                        self.play_sound(10103);
                    }
                }
            }
        }

        let xpoints = (SCREEN_W as i32 - 200) / 5;
        let bx = |p: i32| 100 + xpoints * p - xpoints / 2 - 50;
        let by = SCREEN_H as i32 - 32;
        if Rect::new(bx(1), by, 100, 25).contains((ix, iy)) {
            if self.selected.is_some() && !self.entering_game { self.start_game(); }
        } else if Rect::new(bx(2), by, 100, 25).contains((ix, iy)) {
            // 原版 NewCharacterButton 始终可点，是否还能创建由服务端上限校验决定。
            self.play_sound(10104);
            self.create_open = true;
            self.class_id = 0;
            self.gender = 0;
            self.new_name.clear();
            self.focus = InputFocus::NewName;
            self.reset_select_anim();
        } else if Rect::new(bx(3), by, 100, 25).contains((ix, iy)) {
            self.play_sound(10104);
            if let Some(info) = self.characters.iter().find(|c| Some(c.index) == self.selected).cloned() {
                // 原版删除角色二次确认：MessageBox 确认后，再输入完整角色名。
                self.open_confirm(&format!("您确定要删除角色 {} 吗？", info.name),
                    ConfirmAction::DeleteCharacter { index: info.index, name: info.name });
            }
        } else if Rect::new(bx(4), by, 100, 25).contains((ix, iy)) {
            // 原版 CreditsButton.Click 为空处理。
            self.play_sound(10104);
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
    // 死亡对象先播完 Die/Revive 动作再停在 Dead（C# `QueuedAction` 的 Die→Dead 队列），
    // 其它动作在死亡状态下直接显示 Dead；复活后的 ACT_DEAD 回到 Standing。
    let mut action = if dead && !matches!(action, ACT_DIE | ACT_DEAD | ACT_REVIVE) {
        ACT_DEAD
    } else if !dead && action == ACT_DEAD {
        ACT_STANDING
    } else {
        action
    };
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
    Npc {
        name: String, image: u16, dir: u8,
        name_colour: Option<u32>, hidden: bool,
    },
    Monster {
        name: String, level: u16, hp: i32, max_hp: i32, buffs: Vec<u8>, targeted: bool, neutral: bool,
        rarity: u8, name_colour: Option<u32>, hidden: bool,
        image: u16, dir: u8, stage: u8, phase_ms: u64,
        action: u8, elapsed_ms: u64, offset: (i32, i32),
    },
    Corpse { image: u16, dir: u8, stage: u8, elapsed_ms: u64 },
    Player {
        name: Option<String>, looks: PlayerLooks, dir: u8, action: u8, elapsed_ms: u64,
        offset: (i32, i32),
        name_colour: Option<u32>, hidden: bool,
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

/// .NET `Color.ToArgb()`（`0xAARRGGBB`，`S.ColourChanged` / `S.ObjectColourChanged`）→ SDL 颜色。
fn argb_colour(value: u32) -> Color {
    Color::RGB(((value >> 16) & 0xff) as u8, ((value >> 8) & 0xff) as u8, (value & 0xff) as u8)
}

/// 攻击模式提示（对应 `Localization/Chinese.json` 的 `AttackMode_*`，C# `ChangeAMode` 回包提示）。
fn attack_mode_hint(mode: u8) -> &'static str {
    match mode {
        0 => "[模式: 和平]",
        1 => "[模式: 队伍]",
        2 => "[模式: 公会]",
        3 => "[模式: 敌对公会]",
        4 => "[模式: 红名/棕名]",
        5 => "[模式: 攻击所有]",
        _ => "",
    }
}

/// 宠物模式提示（对应 `PetMode_*`）。
fn pet_mode_hint(mode: u8) -> &'static str {
    match mode {
        0 => "[宠物: 攻击并移动]",
        1 => "[宠物: 不攻击]",
        2 => "[宠物: 不移动]",
        3 => "[宠物: 不攻击也不移动]",
        4 => "[宠物: 集中主人目标]",
        _ => "",
    }
}

/// .NET `Color.FromName` 在原版 NPC 脚本里常用的命名颜色。
fn npc_named_color(name: &str) -> Color {
    match name.trim().to_ascii_uppercase().as_str() {
        "KHAKI" => Color::RGB(240, 230, 140),
        "GREENYELLOW" => Color::RGB(173, 255, 47),
        "SEAGREEN" => Color::RGB(46, 139, 87),
        "LIGHTSTEELBLUE" => Color::RGB(176, 196, 222),
        "GOLD" => Color::RGB(255, 215, 0),
        "ROYALBLUE" => Color::RGB(65, 105, 225),
        "GREEN" => Color::RGB(0, 128, 0),
        "RED" => Color::RGB(255, 0, 0),
        "YELLOW" => Color::RGB(255, 255, 0),
        "BLUE" => Color::RGB(0, 0, 255),
        "ORANGE" => Color::RGB(255, 165, 0),
        "CYAN" | "AQUA" => Color::RGB(0, 255, 255),
        "WHITE" => Color::RGB(255, 255, 255),
        "BLACK" => Color::RGB(0, 0, 0),
        "LIME" => Color::RGB(0, 255, 0),
        "DARKRED" => Color::RGB(139, 0, 0),
        "DARKBLUE" => Color::RGB(0, 0, 139),
        "DARKGREEN" => Color::RGB(0, 100, 0),
        "PURPLE" => Color::RGB(128, 0, 128),
        "MAGENTA" => Color::RGB(255, 0, 255),
        "PINK" => Color::RGB(255, 192, 203),
        "BROWN" => Color::RGB(165, 42, 42),
        "BURLYWOOD" => Color::RGB(222, 184, 135),
        "TOMATO" => Color::RGB(255, 99, 71),
        "CORAL" => Color::RGB(255, 127, 80),
        "LIMEGREEN" => Color::RGB(50, 205, 50),
        "CRIMSON" => Color::RGB(220, 20, 60),
        "SILVER" => Color::RGB(192, 192, 192),
        "GRAY" | "GREY" => Color::RGB(128, 128, 128),
        "LIGHTGREEN" => Color::RGB(144, 238, 144),
        "LIGHTBLUE" => Color::RGB(173, 216, 230),
        "LATEGRAY" => Color::RGB(119, 136, 153),
        _ => Color::RGB(255, 255, 255),
    }
}

/// 原版 `NPCDialog.MonsterLink/NPCLink/ItemLink` 的富链接。
#[derive(Clone, Debug, PartialEq, Eq)]
struct NpcLink {
    kind: u8,
    idx: i32,
    name: Option<String>,
}

mod npc_link_kind {
    pub const MONSTER: u8 = 0;
    pub const NPC: u8 = 1;
    pub const ITEM: u8 = 2;
}

#[derive(Clone, Debug)]
enum NpcToken {
    Text { text: String, color: Color },
    Button { label: String, key: String },
    Link { link: NpcLink },
}

#[derive(Clone, Debug)]
struct NpcBigButton {
    label: String,
    key: String,
    color: Color,
}

#[derive(Clone, Debug)]
struct NpcDrawToken {
    text: String,
    key: Option<String>,
    link: Option<NpcLink>,
    color: Color,
    x: i32,
    y: i32,
    w: i32,
}

/// 原版 `NPCDialog.B`：`<<文字/@KEY[/Color]>>` 大按钮。返回移除大按钮后的文本行和大按钮列表。
fn extract_npc_big_buttons(lines: &[String]) -> (Vec<String>, Vec<NpcBigButton>) {
    let mut buttons = Vec::new();
    let mut out = Vec::new();
    for line in lines {
        let mut rest = line.as_str();
        let mut remaining = String::new();
        while let Some(pos) = rest.find("<<") {
            remaining.push_str(&rest[..pos]);
            let after = &rest[pos + 2..];
            let Some(end) = after.find(">>") else {
                remaining.push_str(&rest[pos..]);
                rest = "";
                break;
            };
            let inner = &after[..end];
            if let Some(kpos) = inner.find("/@@").or_else(|| inner.find("/@")) {
                let label = inner[..kpos].trim().to_string();
                let tail = &inner[kpos + 1..];
                let mut pieces = tail.split('/');
                let key = scripts::normalize_key(pieces.next().unwrap_or(""));
                let color = pieces.next().map(npc_named_color).unwrap_or(Color::RGB(65, 105, 225));
                if !label.is_empty() && key != "@" {
                    buttons.push(NpcBigButton { label, key, color });
                }
            } else {
                remaining.push_str(&rest[pos..pos + 2 + end + 2]);
            }
            rest = &after[end + 2..];
        }
        remaining.push_str(rest);
        if !remaining.trim().is_empty() {
            out.push(remaining);
        }
    }
    (out, buttons)
}

/// 原版 `NPCDialog.MonsterLink / NPCLink / ItemLink`：
/// `[MONSTER:idx|name]` / `[NPC:idx|name]` / `[ITEM:idx|name]` 与
/// `<$MONSTER:idx>` / `<$NPC:idx>` / `<$ITEM:idx>`（忽略大小写）。
fn parse_npc_link(line: &str, start: usize) -> Option<(NpcLink, usize)> {
    let rest = &line[start..];
    let upper = rest.to_ascii_uppercase();
    let (kind, prefix, terminator) = if upper.starts_with("[MONSTER:") {
        (npc_link_kind::MONSTER, "[MONSTER:".len(), ']')
    } else if upper.starts_with("[NPC:") {
        (npc_link_kind::NPC, "[NPC:".len(), ']')
    } else if upper.starts_with("[ITEM:") {
        (npc_link_kind::ITEM, "[ITEM:".len(), ']')
    } else if upper.starts_with("<$MONSTER:") {
        (npc_link_kind::MONSTER, "<$MONSTER:".len(), '>')
    } else if upper.starts_with("<$NPC:") {
        (npc_link_kind::NPC, "<$NPC:".len(), '>')
    } else if upper.starts_with("<$ITEM:") {
        (npc_link_kind::ITEM, "<$ITEM:".len(), '>')
    } else {
        return None;
    };
    let prefix_len = prefix;
    let end_rel = rest.find(terminator)?;
    let body = &rest[prefix_len..end_rel];
    let (idx_str, name) = match body.split_once('|') {
        Some((idx, label)) => (idx, Some(label.to_string())),
        None => (body, None),
    };
    let idx = idx_str.trim().parse::<i32>().ok()?;
    Some((NpcLink { kind, idx, name }, start + end_rel + 1))
}

/// 把 `<文字/@KEY>`、`{文字/Color}` 与富链接解析成行内 token；普通文本保持原样。
fn parse_npc_tokens(line: &str) -> Vec<NpcToken> {
    let mut out = Vec::new();
    let mut plain = String::new();
    let bytes = line.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some((link, end)) = parse_npc_link(line, i) {
            if !plain.is_empty() {
                out.push(NpcToken::Text { text: std::mem::take(&mut plain), color: Color::WHITE });
            }
            out.push(NpcToken::Link { link });
            i = end;
            continue;
        }
        if bytes[i] == b'<' {
            if let Some(rel) = line[i + 1..].find('>') {
                let end = i + 1 + rel;
                let inner = &line[i + 1..end];
                if let Some(pos) = inner.find("/@@").or_else(|| inner.find("/@")) {
                    if !plain.is_empty() {
                        out.push(NpcToken::Text { text: std::mem::take(&mut plain), color: Color::WHITE });
                    }
                    let label = inner[..pos].trim().to_string();
                    let key = scripts::normalize_key(&inner[pos + 1..]);
                    if !label.is_empty() && key != "@" {
                        out.push(NpcToken::Button { label, key });
                    }
                    i = end + 1;
                    continue;
                }
            }
        } else if bytes[i] == b'{' {
            if let Some(rel) = line[i + 1..].find('}') {
                let end = i + 1 + rel;
                let inner = &line[i + 1..end];
                if let Some(pos) = inner.rfind('/') {
                    let text = inner[..pos].to_string();
                    let color = npc_named_color(&inner[pos + 1..]);
                    if !plain.is_empty() {
                        out.push(NpcToken::Text { text: std::mem::take(&mut plain), color: Color::WHITE });
                    }
                    if !text.is_empty() {
                        out.push(NpcToken::Text { text, color });
                    }
                    i = end + 1;
                    continue;
                }
            }
        }
        let ch = line[i..].chars().next().unwrap();
        plain.push(ch);
        i += ch.len_utf8();
    }
    if !plain.is_empty() {
        out.push(NpcToken::Text { text: plain, color: Color::WHITE });
    }
    out
}

/// 商品原版 `UserItem.Price()`：满持久且无附加属性时就是模板单价 × 数量。
fn user_item_price(item: &UserItemView, info: Option<&ItemDataView>) -> u32 {
    let price = info.map(|i| i.price).unwrap_or(0) as f32;
    let durability = info.map(|i| i.durability).unwrap_or(0) as f32;
    let mut p = price;
    if durability > 0.0 && item.max_dura > 0 {
        let mut cur = item.max_dura as f32 * ((price / 2.0) / durability);
        cur = (cur / 2.0 + (cur / 2.0) * (item.current_dura as f32 / item.max_dura as f32)
            + price / 2.0).floor();
        p = cur;
    }
    (p * item.count.max(1) as f32) as u32
}

/// 原版 `UserItem.RepairPrice()`（不含 Rate 与特殊修理 ×3）。
fn user_item_repair_price(item: &UserItemView, info: Option<&ItemDataView>) -> u32 {
    let Some(info) = info else { return 0 };
    if info.durability == 0 || item.max_dura == 0 {
        return 0;
    }
    let price = info.price as f32;
    let durability = info.durability as f32;
    let p = (item.max_dura as f32 * ((price / 2.0) / durability) + price / 2.0).floor() as u64;
    let cost = p.saturating_mul(item.count.max(1) as u64)
        .saturating_sub(user_item_price(item, Some(info)) as u64);
    cost.min(u32::MAX as u64) as u32
}

/// 大按钮对话框布局：返回 `(大按钮, 是否还有正文, BigDialog 相对 Y, NPC 总高度)`。
fn npc_big_button_layout(lines: &[String]) -> (Vec<NpcBigButton>, bool, i32, i32) {
    let (text_lines, buttons) = extract_npc_big_buttons(lines);
    let has_text = !text_lines.is_empty();
    if buttons.is_empty() {
        return (buttons, has_text, 0, 224);
    }
    let minimum = if has_text { 0 } else { 4 };
    let count = buttons.len().max(minimum);
    let rows = count.min(8);
    let big_y = if has_text { 224 - 33 } else { 27 };
    let mut height = 0i32;
    for i in 0..rows {
        let idx = if count == 1 { 836 } else if i == 0 { 838 } else if i == count - 1 { 840 } else { 839 };
        height += match idx {
            836 => 47,
            838 => 43,
            840 => 44,
            _ => 40,
        };
    }
    height += 32; // footer Title/837
    (buttons, has_text, big_y, big_y + height)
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

fn valid_account_id_field(value: &str) -> bool {
    (MIN_ACCOUNT_ID_LENGTH..=MAX_ACCOUNT_ID_LENGTH).contains(&value.len())
        && value.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn valid_password_field(value: &str) -> bool {
    (MIN_PASSWORD_LENGTH..=MAX_PASSWORD_LENGTH).contains(&value.len())
        && value.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn is_cjk(c: char) -> bool {
    ('\u{4e00}'..='\u{9fa5}').contains(&c)
}

/// 原版 `NewCharacterDialog` 的 `Reg`：
/// `^[A-Za-z0-9]|[\u4e00-\u9fa5]{3,15}$`，且 TextBox.MaxLength=15。
fn valid_character_name_field(name: &str) -> bool {
    let count = name.chars().count();
    if count == 0 || count > MAX_CHARACTER_NAME_LENGTH {
        return false;
    }
    let starts_ascii_alnum = name.chars().next()
        .map(|c| c.is_ascii_alphanumeric())
        .unwrap_or(false);
    let chinese_suffix = name.chars().rev().take_while(|c| is_cjk(*c)).count();
    starts_ascii_alnum || (3..=15).contains(&chinese_suffix)
}

fn valid_optional_user_name(value: &str) -> bool {
    value.chars().count() <= 20
}

fn valid_optional_question(value: &str) -> bool {
    value.chars().count() <= 30
}

fn valid_optional_email(value: &str) -> bool {
    if value.is_empty() {
        return true;
    }
    if value.chars().count() > 50 || !value.is_ascii() {
        return false;
    }
    // 原版正则：\w+([-+.]\w+)*@\w+([-.]\w+)*\.\w+([-.]\w+)*
    let Some((local, domain)) = value.split_once('@') else { return false };
    if local.is_empty() || domain.is_empty() || domain.contains('@') {
        return false;
    }
    let valid_atom = |part: &str, seps: &[char]| {
        !part.is_empty()
            && part.split(seps).all(|piece| {
                !piece.is_empty() && piece.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            })
    };
    if !valid_atom(local, &['-', '+', '.']) {
        return false;
    }
    let Some((host, suffix)) = domain.rsplit_once('.') else { return false };
    if host.is_empty() || suffix.is_empty() {
        return false;
    }
    if !suffix.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return false;
    }
    valid_atom(host, &['-', '.'])
}

/// 解析 `yyyy-MM-dd`（也接受 `yyyy/MM/dd`）为 .NET `DateTime.ToBinary()` 的 ticks；
/// 空字符串返回 `Some(0)`，非法日期返回 `None`。
fn parse_birth_date(value: &str) -> Option<i64> {
    let text = value.trim();
    if text.is_empty() {
        return Some(0);
    }
    if text.len() > 10 {
        return None;
    }
    let parts: Vec<&str> = text.split(['-', '/']).collect();
    if parts.len() != 3 || parts.iter().any(|p| p.is_empty()) {
        return None;
    }
    let year: i32 = parts[0].parse().ok()?;
    let month: u32 = parts[1].parse().ok()?;
    let day: u32 = parts[2].parse().ok()?;
    if !(1..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let month_days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if day > month_days[(month - 1) as usize] {
        return None;
    }
    // 公历日期 → 自 0001-01-01 起的天数（Howard Hinnant 算法）。
    let y = year as i64 - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = month as i64 + if month > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86_400 * 10_000_000)
}

/// .NET `DateTime.ToBinary()`（本地时间 ticks）→ `yyyy/MM/dd HH:mm:ss`。
/// 0 表示从未登录；无法解析的旧值只显示占位。
fn format_last_access(ticks: i64) -> String {
    if ticks <= 0 {
        return "从未登录".into();
    }
    let ticks = if ticks >= 0x4000_0000_0000_0000 { ticks & 0x3fff_ffff_ffff_ffff } else { ticks };
    let total_seconds = ticks / 10_000_000;
    let days = total_seconds / 86_400;
    let secs = total_seconds % 86_400;
    let (hour, minute, second) = (secs / 3_600, (secs % 3_600) / 60, secs % 60);
    // days since 0001-01-01 → civil date.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    year += if month <= 2 { 1 } else { 0 };
    format!("{year:04}/{month:02}/{day:02} {hour:02}:{minute:02}:{second:02}")
}

fn class_name(class_id: u8) -> &'static str {
    match class_id {
        0 => "战士", 1 => "法师", 2 => "道士", 3 => "刺客", 4 => "弓手", _ => "未知",
    }
}

fn class_description(class_id: u8) -> &'static str {
    match class_id {
        0 => "战士是力量和生命力极为强大的职业。他们在战斗中不易被击杀，并且能够使用各种重型武器和盔甲。因此，战士擅长近身物理伤害攻击。虽然在远程攻击方面较弱，但为战士专门打造的多样装备正好弥补了他们在远程战斗中的不足。",
        1 => "法师的力量和耐力较低，但能使用强大的法术。他们的攻击性法术非常有效，但因为施法需要时间，容易在此期间暴露于敌人的攻击之下。因此，实力较弱的法师必须保持安全距离来攻击敌人。",
        2 => "道士精通天文、医术等多种学问，除武功外也颇有造诣。他们通常不直接与敌人交战，而是以辅助队友为特长。道士可以召唤强大的生物，并且拥有很高的魔法抗性，是攻防均衡的职业。",
        3 => "刺客属于神秘组织，其历史鲜为人知。他们能在不被察觉的情况下隐藏自己并发动攻击，擅长迅速击杀目标。由于生命力和力量较弱，刺客必须避免与多个敌人正面交战。",
        4 => "弓箭手拥有极高的精准度与力量，擅长使用弓类技能从远距离造成致命伤害。与法师相似，他们依靠敏锐的直觉来闪避袭来的攻击，因为他们在正面战中容易暴露。然而，弓箭手的强大体能与致命的瞄准让任何被击中的敌人心生畏惧。",
        _ => "",
    }
}

fn wrap_cjk(text: &str, max_chars: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        let mut count = 0usize;
        for ch in paragraph.chars() {
            if count >= max_chars {
                lines.push(std::mem::take(&mut line));
                count = 0;
            }
            line.push(ch);
            count += 1;
        }
        if !line.is_empty() || paragraph.is_empty() {
            lines.push(line);
        }
    }
    lines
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

struct CliArgs {
    host: String,
    port: u16,
    resources: PathBuf,
    maps: PathBuf,
    /// 命令行是否显式给出 `--host` / `--port`（决定 `[Network] UseConfig` 能否覆盖它们）。
    host_set: bool,
    port_set: bool,
}

fn parse_args() -> CliArgs {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let exe = std::env::current_exe().unwrap_or_default();
    let base = exe.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
    let mut out = CliArgs {
        host: "127.0.0.1".to_string(),
        port: 7000,
        resources: base.clone(),
        maps: base.join("Map"),
        host_set: false,
        port_set: false,
    };
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--host" if i + 1 < args.len() => {
                out.host = args[i + 1].clone();
                out.host_set = true;
                i += 2;
            }
            "--port" if i + 1 < args.len() => {
                out.port = args[i + 1].parse().unwrap_or(7000);
                out.port_set = true;
                i += 2;
            }
            "--resources" if i + 1 < args.len() => {
                out.resources = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--maps" if i + 1 < args.len() => {
                out.maps = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            _ => i += 1,
        }
    }
    out
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = parse_args();
    // 与 C# `Settings.cs` 一致，`Mir2Config.ini` 取当前工作目录。
    // `[Network] UseConfig=True` 时，命令行未显式指定的 host/port 取自配置（命令行优先）。
    let config_path = PathBuf::from(config::FILE_NAME);
    let cfg = config::ClientConfig::load(&config_path);
    let host = if cfg.use_config && !cli.host_set { cfg.ip_address.clone() } else { cli.host };
    let port = if cfg.use_config && !cli.port_set { cfg.port } else { cli.port };
    let resources = cli.resources;
    let maps = cli.maps;
    let sdl = sdl3::init()?;
    let video = sdl.video()?;
    let window = video
        .window("RustCrystal 客户端", SCREEN_W, SCREEN_H)
        .position_centered()
        .build()
        .map_err(|e| e.to_string())?;
    let mut canvas: Canvas<Window> = window.into_canvas();
    let creator = canvas.texture_creator();

    // 注册网络唤醒自定义事件：网络线程收到入站包后推此事件，主循环阻塞等待时会被立即唤醒。
    let event_subsystem = sdl.event()?;
    event_subsystem.register_custom_event::<NetworkWake>()?;
    let mut app = App::new(host, port, resources, maps);
    app.config_path = Some(config_path);
    app.apply_client_config(&cfg);
    app.sdl_events = Some(event_subsystem);
    app.gfx.set_creator(creator);
    // 音效设备初始化失败时保持静音，不影响游戏主流程（同 C# Sdl3Audio.Ready 判断）。
    if let Ok(audio) = sdl.audio() {
        let sound_dir = app.resource_root.join("Sound");
        if let Some(engine) = SoundEngine::new(sound_dir, &audio) {
            engine.set_volume(app.volume);
            engine.play_ex(10146, true, 0);
            app.sound = Some(engine);
        }
    }

    let mut event_pump = sdl.event_pump()?;
    let mut text_input_on = false;
    let mut pending_events: VecDeque<Event> = VecDeque::new();
    let mut first_frame = true;
    'running: loop {
        let frame_start = Instant::now();
        // 处理上一轮 wait_event_timeout 拿到的事件 + 当前队列里的全部事件。
        let mut events: Vec<Event> = pending_events.drain(..).collect();
        events.extend(event_pump.poll_iter());
        let any_sdl_event = !events.is_empty();
        for event in events {
            match event {
                Event::Quit { .. } => break 'running,
                Event::KeyDown { keycode: Some(Keycode::LShift | Keycode::RShift), .. } => {
                    app.shift_down = true;
                }
                Event::KeyUp { keycode: Some(Keycode::LShift | Keycode::RShift), .. } => {
                    app.shift_down = false;
                }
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
                        if !app.scroll_npc(delta)
                            && !app.scroll_big_map(delta) {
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
            || app.focus == InputFocus::Chat || app.focus == InputFocus::InputBox
            || app.focus == InputFocus::Amount;
        if want_input != text_input_on {
            text_input_on = want_input;
            if want_input { video.text_input().start(canvas.window()); }
            else { video.text_input().stop(canvas.window()); }
        }

        let now = Instant::now();
        let before_screen = app.screen;
        app.ensure_login_connection(now);
        let had_network = app.pump_network();
        if let Some(sound) = &app.sound { sound.update(); }
        // 选人/游戏画面含持续动画，保持逐帧绘制；登录页静态空闲时由事件/网络唤醒驱动，
        // 仅保留 250ms 心跳用于连接重试与后台音乐更新，不再固定 16ms 空转重绘。
        let continuous = app.screen != Screen::Login;
        let should_draw = first_frame || any_sdl_event || had_network || continuous
            || app.screen != before_screen;
        if should_draw {
            first_frame = false;
            app.update_mouse_movement(now);
            app.update_auto_attack(now);
            app.tick_animation();
            match app.screen {
                Screen::Login => app.draw_login(&mut canvas),
                Screen::Select => app.draw_select(&mut canvas),
                Screen::Game => app.draw_game(&mut canvas),
            }
        }
        let wait = if continuous {
            Duration::from_millis(16).saturating_sub(frame_start.elapsed())
        } else if any_sdl_event || had_network || should_draw {
            Duration::ZERO
        } else {
            Duration::from_millis(250)
        };
        if wait.is_zero() {
            std::thread::yield_now();
            continue;
        }
        // 阻塞等待下一个 SDL 事件（网络线程推的 NetworkWake 会立即唤醒）；
        // 超时用于动画下一帧或登录页连接重试心跳，不再固定 sleep 空转。
        if let Some(event) = event_pump.wait_event_timeout(wait) {
            pending_events.push_back(event);
        }
    }
    // C# `CMain.Save`：正常退出前把可持久化的设置写回 Mir2Config.ini。
    app.save_client_config();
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
    fn login_field_validation_matches_crystal_limits() {
        assert!(valid_account_id_field("abc"));
        assert!(valid_account_id_field("Abc123456789XYZ"));
        assert!(!valid_account_id_field("ab"));
        assert!(!valid_account_id_field("Abc123456789XYZW"));
        assert!(!valid_account_id_field("bad_id"));
        assert!(valid_password_field("12345"));
        assert!(!valid_password_field("1234"));
        assert!(!valid_password_field("bad pass"));
        assert!(valid_character_name_field("A"));
        assert!(valid_character_name_field("甲乙丙"));
        assert!(valid_character_name_field("PK甲"));
        assert!(!valid_character_name_field("甲"));
        assert!(!valid_character_name_field("甲乙"));
        assert!(!valid_character_name_field("甲,乙丙"));
        assert!(!valid_character_name_field(&"甲".repeat(16)));
        assert!(parse_birth_date("").is_some());
        assert!(parse_birth_date("2000-02-29").is_some());
        assert!(parse_birth_date("2001-02-29").is_none());
        assert!(parse_birth_date("2024-13-01").is_none());
        let midnight = parse_birth_date("2024-01-02").unwrap();
        assert_eq!(format_last_access(midnight + (3 * 3600 + 4 * 60 + 5) * 10_000_000),
            "2024/01/02 03:04:05");
        assert_eq!(format_last_access(0), "从未登录");
    }

    #[test]
    fn login_buttons_open_register_password_and_input_key_dialogs() {
        let mut app = test_app();
        app.screen = Screen::Login;
        app.login_ready = true;
        let (px, py) = LOGIN_PANEL;
        app.account = "ab".into();
        app.password = "12345".into();
        app.login_click((px + 230) as f32, (py + 90) as f32);
        assert_eq!(app.focus, InputFocus::LoginAccount, "非法账号点 OK 应回到账号框");
        assert!(matches!(app.confirm_box.as_ref().map(|c| &c.action), Some(ConfirmAction::Notice)));
        app.confirm_message_box(true);
        app.account = "abc".into();
        app.login_click((px + 70) as f32, (py + 170) as f32);
        assert!(app.register_open);
        assert_eq!(app.focus, InputFocus::RegAccount);
        let (rdx, rdy) = REGISTER_DIALOG;
        app.login_click((rdx + 420) as f32, (rdy + 432) as f32);
        assert!(!app.register_open);
        app.login_click((px + 176) as f32, (py + 170) as f32);
        assert!(app.change_open);
        assert_eq!(app.focus, InputFocus::ChangeAccount);
        let (cdx, cdy) = ((SCREEN_W as i32 - 348) / 2, (SCREEN_H as i32 - 268) / 2);
        app.login_click((cdx + 230) as f32, (cdy + 242) as f32);
        assert!(!app.change_open);
        app.login_click((px + 70) as f32, (py + 196) as f32);
        assert!(app.input_key_open);
        assert_eq!(app.input_key_letters.len(), 26);
        assert_eq!(app.input_key_numbers.len(), 10);
        app.focus = InputFocus::LoginPassword;
        app.input_key_append('q');
        assert_eq!(app.password, "12345q");
        app.input_key_delete();
        assert_eq!(app.password, "12345");
        let mut letters = app.input_key_letters.clone();
        let mut numbers = app.input_key_numbers.clone();
        app.shuffle_input_key();
        let mut after_letters = app.input_key_letters.clone();
        let mut after_numbers = app.input_key_numbers.clone();
        letters.sort();
        after_letters.sort();
        numbers.sort();
        after_numbers.sort();
        assert_eq!(letters, after_letters);
        assert_eq!(numbers, after_numbers);
        let (kdx, kdy) = ((SCREEN_W as i32 - 216) / 2 + 285, (SCREEN_H as i32 - 278) / 2 + 150);
        assert!(app.input_key_click(kdx + 20, kdy + 50));
        assert_eq!(app.password.chars().count(), 6);
        assert!(app.input_key_click(kdx + 20, kdy + 20));
        assert!(!app.input_key_open);
    }

    #[test]
    fn register_dialog_validates_all_optional_fields() {
        let mut app = test_app();
        app.reg_account = "newuser".into();
        app.reg_password = "abc123".into();
        app.reg_confirm = "abc123".into();
        assert!(app.register_form_valid(), "所有可选项为空也应允许注册");
        app.reg_birth_date = "2001-02-29".into();
        assert!(!app.register_form_valid());
        app.reg_birth_date = "2000-02-29".into();
        app.reg_email = "bad-email".into();
        assert!(!app.register_form_valid());
        app.reg_email = "a.b+tag@example.com".into();
        app.reg_user_name = "玩家".into();
        app.reg_question = "问题".into();
        app.reg_answer = "答案".into();
        assert!(app.register_form_valid());
        app.reg_confirm = "abc124".into();
        assert!(!app.register_form_valid());
    }

    #[test]
    fn select_sorts_and_prepends_characters_and_spinner_follows_start_game() {
        let mut app = test_app();
        app.screen = Screen::Login;
        // 打开 DoorAnimation（Mir2Config.ini [Graphics] DoorAnimation=True）才播 19 帧开门动画。
        app.door_animation = true;
        app.handle_event(Ok(ServerMessage::LoginSuccess { characters: vec![
            SelectInfo { index: 1, name: "旧角色".into(), level: 10, class_id: 0, gender: 0, last_access: 100 },
            SelectInfo { index: 2, name: "新角色".into(), level: 20, class_id: 1, gender: 1, last_access: 200 },
        ] }));
        assert_eq!(app.characters.iter().map(|c| c.index).collect::<Vec<_>>(), vec![2, 1]);
        assert_eq!(app.selected, Some(2));
        assert!(app.door_opening);
        let t0 = app.login_frame_at;
        for i in 1..=19u64 {
            app.tick_animation_at(t0 + Duration::from_millis(100 * i));
        }
        assert_eq!(app.screen, Screen::Select);
        assert_eq!(app.select_fade, 0);
        app.tick_animation_at(t0 + Duration::from_millis(1975));
        assert_eq!(app.select_fade, 1);
        app.handle_event(Ok(ServerMessage::NewCharacterSuccess {
            info: SelectInfo { index: 3, name: "插队角色".into(), level: 1, class_id: 2, gender: 0, last_access: 0 },
        }));
        assert_eq!(app.characters[0].index, 3);
        assert_eq!(app.selected, Some(3));
        app.start_game();
        assert!(app.entering_game);
        let at = app.entering_spinner_at;
        app.start_game();
        assert_eq!(app.entering_spinner_at, at, "载入动画期间重复点击不应重发 StartGame");
        app.handle_event(Ok(ServerMessage::StartGame { result: 2, resolution: 1024, assist: true }));
        assert!(!app.entering_game);
    }

    #[test]
    fn select_new_delete_and_credits_buttons_follow_original_enabled_logic() {
        let mut app = test_app();
        app.screen = Screen::Select;
        let mut chars = Vec::new();
        for i in 0..4 {
            chars.push(SelectInfo { index: i + 1, name: format!("角色{i}"), level: 1,
                class_id: i as u8, gender: 0, last_access: i as i64 });
        }
        app.characters = chars;
        app.selected = Some(4);
        let bx = |p: i32| 100 + ((SCREEN_W as i32 - 200) / 5) * p - ((SCREEN_W as i32 - 200) / 5) / 2 - 50;
        let by = SCREEN_H as i32 - 32 + 10;
        app.select_click((bx(2) + 10) as f32, by as f32);
        assert!(app.create_open, "满 4 个角色时新建按钮仍可点，由服务端拒绝");
        assert!(app.new_name.is_empty());
        let (dx, dy) = CREATE_DIALOG;
        app.select_click((dx + 430) as f32, (dy + 432) as f32);
        assert!(!app.create_open);
        app.select_click((bx(4) + 10) as f32, by as f32);
        assert!(app.confirm_box.is_none(), "Credits 在原版为空处理，不应弹提示");
        app.select_click((bx(3) + 10) as f32, by as f32);
        assert!(matches!(app.confirm_box.as_ref().map(|c| &c.action),
            Some(ConfirmAction::DeleteCharacter { index: 4, .. })));
        app.confirm_message_box(true);
        assert!(matches!(app.input_box.as_ref().map(|b| &b.action),
            Some(InputAction::DeleteCharacterName { index: 4, .. })));
        app.input_box.as_mut().unwrap().value = "错误名字".into();
        app.confirm_input_box();
        assert!(app.input_box.is_none());
    }

    #[test]
    fn npc_markup_big_button_and_color_layout_match_original() {
        let lines = vec![
            "你好，冒险者。<购买/@Buy>".to_string(),
            "{金币/GOLD} <<创建英雄/@CreateHero/Green>>".to_string(),
        ];
        let (text_lines, buttons) = extract_npc_big_buttons(&lines);
        assert_eq!(text_lines.len(), 2);
        assert_eq!(buttons.len(), 1);
        assert_eq!(buttons[0].label, "创建英雄");
        assert_eq!(buttons[0].key, "@CREATEHERO");
        assert_eq!(buttons[0].color, Color::RGB(0, 128, 0));
        let tokens = parse_npc_tokens(&text_lines[0]);
        assert!(matches!(&tokens[0], NpcToken::Text { text, .. } if text == "你好，冒险者。"));
        assert!(matches!(&tokens[1], NpcToken::Button { label, key }
            if label == "购买" && key == "@BUY"));
        let color = parse_npc_tokens(&text_lines[1]);
        assert!(matches!(&color[0], NpcToken::Text { text, color }
            if text == "金币" && *color == Color::RGB(255, 215, 0)));
        let (_, has_text, big_y, total_height) = npc_big_button_layout(&lines);
        assert!(has_text);
        assert_eq!(big_y, 224 - 33);
        assert_eq!(total_height, 191 + 47 + 32, "单按钮 836 高 47 + footer 837 高 32");
        let only_big = vec!["<<传送/@Move/Red>>".to_string()];
        let (_, has_text, big_y, total_height) = npc_big_button_layout(&only_big);
        assert!(!has_text);
        assert_eq!(big_y, 27);
        assert_eq!(total_height, 27 + 43 + 40 + 40 + 44 + 32, "无正文至少 4 行大按钮");
    }

    #[test]
    fn npc_response_resets_and_goods_panel_groups_and_buys_stacks() {
        let mut app = test_app();
        app.screen = Screen::Game;
        app.game.last_npc_object_id = Some(7);
        app.game.npcs.insert(7, NpcView {
            name: "药店老板_测试".into(), x: 1, y: 1, image: 0, direction: 0,
            name_colour: None, hidden: false,
        });
        app.game.item_data.insert(658, ItemDataView {
            id: 658, name: "金创药(小)".into(), price: 100, stack_size: 10,
            kind: 13, ..Default::default()
        });
        app.handle_event(Ok(ServerMessage::NpcResponse {
            lines: vec!["你好旅行者。".into(), "<购买/@BUY> {金币/GOLD}".into()],
        }));
        let dialog = app.game.npc_dialog.as_ref().unwrap();
        assert_eq!(dialog.object_id, 7);
        assert_eq!(dialog.scroll, 0);
        assert!(!dialog.goods_open);
        assert!(!dialog.drop_open);
        let goods = vec![
            UserItemView { unique_id: 100, item_index: 658, name: "金创药(小)".into(),
                image: 112, count: 1, ..Default::default() },
            UserItemView { unique_id: 101, item_index: 658, name: "金创药(小)".into(),
                image: 112, count: 5, ..Default::default() },
        ];
        app.handle_event(Ok(ServerMessage::NpcGoods {
            items: goods, rate: 1.0, panel_type: panel_type::BUY, hide_added_stats: false,
        }));
        let dialog = app.game.npc_dialog.as_ref().unwrap();
        assert!(dialog.goods_open);
        assert_eq!(dialog.display_goods, vec![0], "普通商店同模板只显示一条，可打开子列表选包装数量");
        assert!(app.show_bag);
        // 点第一行选中、点购买打开包装子列表。
        assert!(app.npc_click(20, 224 + 34 + 5, false, true));
        assert_eq!(app.game.npc_dialog.as_ref().unwrap().goods_selected, Some(0));
        assert!(app.npc_click(80, 224 + 304 + 5, false, true));
        let dialog = app.game.npc_dialog.as_ref().unwrap();
        assert!(dialog.sub_open);
        assert_eq!(dialog.sub_goods, vec![0, 1]);
        // 选 5 个一组的商品，购买数量框默认 5、最多 10（金币足够且受堆叠上限约束）。
        app.game.gold = 100_000;
        assert!(app.npc_click(20, 224 + 34 + 33 + 5, false, true));
        assert!(app.npc_click(80, 224 + 304 + 5, false, true));
        let box_state = app.amount_box.as_ref().expect("堆叠商品应弹出购买数量框");
        assert_eq!(box_state.value, "5");
        assert_eq!(box_state.max, 10);
        assert_eq!(box_state.action, AmountAction::BuyItem {
            item_index: 101, panel_type: panel_type::BUY,
        });
        app.confirm_amount_box();
        assert!(app.amount_box.is_none());
    }

    #[test]
    fn npc_sell_and_repair_panel_prices_and_inventory_placement_match_original() {
        let mut app = test_app();
        app.screen = Screen::Game;
        app.game.gold = 100_000;
        app.game.item_data.insert(221, ItemDataView {
            id: 221, name: "木剑".into(), price: 1000, durability: 10000,
            stack_size: 1, kind: 1, ..Default::default()
        });
        let sword = UserItemView {
            unique_id: 777, item_index: 221, name: "木剑".into(), image: 30,
            count: 2, current_dura: 5000, max_dura: 10000,
            ..Default::default()
        };
        app.add_inventory_item(sword);
        assert_eq!(app.inventory_item(6).map(|i| i.unique_id), Some(777),
            "非消耗品按原版 AddItem 放入主背包第一格（槽位 6）");
        assert_eq!(user_item_price(app.inventory_item(6).unwrap(),
            app.game.item_data.get(&221)), 1750, "半持久木剑 ×2：Price()=875×2");
        assert_eq!(user_item_repair_price(app.inventory_item(6).unwrap(),
            app.game.item_data.get(&221)), 250, "RepairPrice ×2");
        app.game.last_npc_object_id = Some(9);
        app.handle_event(Ok(ServerMessage::NpcResponse { lines: vec!["需要修理吗?".into()] }));
        app.handle_event(Ok(ServerMessage::NpcRepair { rate: 1.0 }));
        let dialog = app.game.npc_dialog.as_ref().unwrap();
        assert!(dialog.drop_open);
        assert_eq!(dialog.drop_type, panel_type::REPAIR);
        assert_eq!(app.inventory_origin(), (445, 0));
        app.npc_drop_pick(777);
        let info = app.drop_panel_info(&app.game.npc_dialog.clone().unwrap());
        assert_eq!(info, "修理：250金币");
        app.npc_confirm_drop();
        assert!(app.game.npc_dialog.as_ref().unwrap().drop_selected.is_none());
        app.handle_event(Ok(ServerMessage::NpcRepair { rate: 1.0 }));
        app.npc_drop_pick(777);
        assert_eq!(app.drop_panel_info(&app.game.npc_dialog.clone().unwrap()), "修理：250金币");
        app.handle_event(Ok(ServerMessage::NpcSRepair { rate: 1.0 }));
        app.npc_drop_pick(777);
        assert_eq!(app.drop_panel_info(&app.game.npc_dialog.clone().unwrap()), "特殊修理：750金币");
        app.handle_event(Ok(ServerMessage::NpcSell));
        app.game.npc_dialog.as_mut().unwrap().drop_open = true;
        app.npc_drop_pick(777);
        assert_eq!(app.drop_panel_info(&app.game.npc_dialog.clone().unwrap()), "出售：875金币");
    }

    #[test]
    fn npc_big_button_click_sets_five_second_cooldown_and_close_clears_merchant_state() {
        let mut app = test_app();
        app.screen = Screen::Game;
        app.game.last_npc_object_id = Some(3);
        app.handle_event(Ok(ServerMessage::NpcResponse {
            lines: vec!["<<创建英雄/@CreateHero/Green>>".into()],
        }));
        let before = Instant::now();
        assert!(app.npc_click(110, 27 + 7 + 5, false, true));
        assert!(app.npc_click_at > before + Duration::from_secs(4),
            "点击 NPC 按钮后 5 秒内应防连点");
        // 关闭按钮 (413,3,24,21) 应同时关闭对话与商品/数量框。
        app.amount_box = Some(AmountBoxState {
            title: "购买数量：".into(), image: 112, value: "1".into(), min: 0, max: 1,
            action: AmountAction::BuyItem { item_index: 1, panel_type: panel_type::BUY },
        });
        app.focus = InputFocus::Amount;
        assert!(!app.escape_pressed());
        assert!(app.amount_box.is_none());
        assert!(app.game.npc_dialog.is_some(), "Esc 先关数量框，再关 NPC");
        assert!(!app.escape_pressed());
        assert!(app.game.npc_dialog.is_none());
        assert_eq!(app.inventory_origin(), (0, 0));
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
            name_colour: None, hidden: false,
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
        // 其他玩家 ObjectDied：按原版保留对象并标记死亡（ObjectRevived 原地复活）。
        app.handle_event(Ok(ServerMessage::ObjectDied {
            object_id: 9, x: 113, y: 110, direction: 2, kind: 0,
        }));
        let dead = app.game.others.get(&9).expect("其他玩家死亡后仍留在场上");
        assert!(dead.dead);
        assert_eq!(dead.action, ACT_DIE);
        // 死亡状态播完 Die 后停在 Dead。
        let (action, _, _) = player_anim_state(
            dead.action, dead.action_at, dead.move_from, (dead.x, dead.y), dead.dead,
            dead.action_at + Duration::from_millis(500));
        assert_eq!(action, ACT_DEAD);
        // ObjectRevived 原地复活并播放 Revive 动作+光效。
        app.handle_event(Ok(ServerMessage::ObjectRevived { object_id: 9, effect: true }));
        let alive = app.game.others.get(&9).unwrap();
        assert!(!alive.dead);
        assert_eq!(alive.action, ACT_REVIVE);
        assert!(app.game.spell_effects.iter().any(|fx|
            fx.lib == "Magic2" && fx.base == 1220 && fx.anchor_id == 9));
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
            name_colour: None, hidden: false,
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
        assert_eq!(app.game.inventory.len(), 2, "背包槽位保留，原槽置空");
        assert_eq!(app.game.inventory[1].unique_id, 0);
        assert_eq!(app.game.trade_item(3).map(|i| i.unique_id), Some(2));
        // 失败回包不移动物品。
        app.handle_event(Ok(ServerMessage::DepositTradeItem { from: 0, to: 4, success: false }));
        assert_eq!(app.game.inventory.len(), 2);
        assert_eq!(app.game.inventory[1].unique_id, 0);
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

    #[test]
    fn npc_request_input_opens_mir_input_box_and_confirms() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            use std::io::Read;
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut buf = Vec::new();
            loop {
                let mut chunk = [0u8; 4096];
                let n = stream.read(&mut chunk).unwrap();
                buf.extend_from_slice(&chunk[..n]);
                let frames = rustcrystal_common::protocol::take_frames(&mut buf).unwrap();
                for (id, body) in frames {
                    if let Some(rustcrystal_common::protocol::ClientMessage::NpcConfirmInput {
                        npc_id, page_name, value,
                    }) = rustcrystal_common::protocol::decode_client(id, &body).unwrap() {
                        return (npc_id, page_name, value);
                    }
                }
            }
        });

        let mut app = test_app();
        app.net = Some(NetClient::connect("127.0.0.1", addr.port()).unwrap());
        app.screen = Screen::Game;
        app.handle_event(Ok(ServerMessage::NpcResponse {
            lines: vec!["请输入名字：".into(), "<确认/@@ask_name>".into()],
        }));
        assert!(app.game.npc_dialog.is_some());
        app.handle_event(Ok(ServerMessage::NpcRequestInput {
            npc_id: 42, page_name: "[@@ASK_NAME]".into(),
        }));
        let box_state = app.input_box.as_ref().expect("应弹出 MirInputBox");
        assert_eq!(box_state.title, "请输入所需信息。");
        assert!(matches!(&box_state.action,
            InputAction::NpcInput { npc_id: 42, page_name } if page_name == "[@@ASK_NAME]"));
        assert_eq!(app.focus, InputFocus::InputBox);
        assert!(app.game.npc_dialog.is_some(), "输入框模态不应关闭 NPC 对话框");
        app.on_text("旅人");
        app.confirm_input_box();
        assert!(app.input_box.is_none());
        assert_eq!(app.focus, InputFocus::None);
        let (npc_id, page_name, value) = server.join().unwrap();
        assert_eq!((npc_id, page_name.as_str(), value.as_str()), (42, "[@@ASK_NAME]", "旅人"));

        // ESC 仅关闭输入框，保留 NPC 对话。
        app.handle_event(Ok(ServerMessage::NpcRequestInput {
            npc_id: 42, page_name: "[@@ASK_NAME]".into(),
        }));
        assert!(!app.escape_pressed());
        assert!(app.input_box.is_none());
        assert!(app.game.npc_dialog.is_some());

        // [@@输入页] 的行内按钮与大按钮均保留双 @ 前缀。
        let tokens = parse_npc_tokens("<确认/@@ask_name>");
        assert!(matches!(&tokens[0], NpcToken::Button { label, key }
            if label == "确认" && key == "@@ASK_NAME"));
        let (_, big_buttons) = extract_npc_big_buttons(&["<<确认/@@ask_name/Red>>".into()]);
        assert_eq!(big_buttons.len(), 1);
        assert_eq!(big_buttons[0].key, "@@ASK_NAME");
    }

    #[test]
    fn npc_rich_links_parse_and_show_original_tooltips() {
        let line = "击杀 [MONSTER:101|稻草人] 找 [NPC:5] 得 <$ITEM:221>";
        let tokens = parse_npc_tokens(line);
        assert!(tokens.iter().any(|t| matches!(t, NpcToken::Link { link }
            if link.kind == npc_link_kind::MONSTER && link.idx == 101
                && link.name.as_deref() == Some("稻草人"))));
        assert!(tokens.iter().any(|t| matches!(t, NpcToken::Link { link }
            if link.kind == npc_link_kind::NPC && link.idx == 5)));
        assert!(tokens.iter().any(|t| matches!(t, NpcToken::Link { link }
            if link.kind == npc_link_kind::ITEM && link.idx == 221)));

        let mut app = test_app();
        app.screen = Screen::Game;
        app.game.monster_data.insert(101, MonsterDataView {
            id: 101, name: "稻草人".into(), image: 101, level: 7,
            max_hp: 260, exp: 120, min_dc: 2, max_dc: 5,
            min_ac: 1, max_ac: 3, min_mac: 0, max_mac: 1, ..Default::default()
        });
        app.game.npc_info.insert(5, NpcDataView {
            id: 5, name: "商人_史密斯".into(), image: 12,
            map_index: 0, map_file: "0".into(), x: 288, y: 616,
        });
        app.game.item_data.insert(221, ItemDataView {
            id: 221, name: "木剑".into(), kind: 0, image: 221,
            required_level: 1, ..Default::default()
        });

        assert_eq!(app.npc_link_display(&NpcLink { kind: npc_link_kind::NPC, idx: 5, name: None }),
                   "商人_史密斯");
        assert_eq!(app.npc_link_display(&NpcLink { kind: npc_link_kind::ITEM, idx: 221, name: None }),
                   "木剑");
        let (monster_title, monster_lines, monster_img) = app.npc_link_tooltip(&NpcLink {
            kind: npc_link_kind::MONSTER, idx: 101, name: None,
        });
        assert_eq!(monster_title, "稻草人");
        assert!(monster_lines.contains(&"等级: 7".into()));
        assert!(monster_lines.contains(&"生命: 260".into()));
        assert!(monster_lines.contains(&"攻击: 2~5".into()));
        assert!(monster_img.is_some());
        let (npc_title, npc_lines, _) = app.npc_link_tooltip(&NpcLink {
            kind: npc_link_kind::NPC, idx: 5, name: None,
        });
        assert_eq!((npc_title.as_str(), npc_lines[2].as_str()), ("商人_史密斯", "坐标: (288, 616)"));
        let (item_title, item_lines, _) = app.npc_link_tooltip(&NpcLink {
            kind: npc_link_kind::ITEM, idx: 221, name: None,
        });
        assert_eq!(item_title, "木剑");
        assert!(item_lines.contains(&"类型: 武器".into()));
        assert!(item_lines.contains(&"等级要求 : 1".into()));

        app.handle_event(Ok(ServerMessage::NpcResponse { lines: vec![line.into()] }));
        let lines = app.game.npc_dialog.clone().unwrap().lines;
        let drawn = app.npc_layout_tokens(&lines, 0);
        let link_token = drawn.iter().find(|t| t.link.is_some()).unwrap();
        let (ax, ay, text, _) = app.npc_link_tooltip_at(link_token.x, link_token.y + 1).unwrap();
        assert_eq!((ax, ay), (link_token.x + 20, link_token.y + 20));
        assert!(text.starts_with("稻草人\n等级: 7"));
        // 原版 NewLink.Click 只隐藏 tooltip，不发送 CallNPC（防连点计时不变）。
        let before = app.npc_click_at;
        assert!(app.npc_click(link_token.x, link_token.y + 1, false, true));
        assert_eq!(app.npc_click_at, before);

        // 现有行内按钮/命名颜色/大按钮不受影响。
        let markup = vec!["{金币/GOLD} <购买/@BUY> <<开始/@START/Green>>".to_string()];
        let (text_lines, big) = extract_npc_big_buttons(&markup);
        assert_eq!(text_lines.len(), 1);
        let markup_tokens = parse_npc_tokens(&text_lines[0]);
        assert!(markup_tokens.iter().any(|t| matches!(t, NpcToken::Button { key, .. } if key == "@BUY")));
        assert!(markup_tokens.iter().any(|t| matches!(t, NpcToken::Text { color, .. }
            if *color == Color::RGB(255, 215, 0))));
        assert_eq!((big[0].key.as_str(), big[0].color), ("@START", Color::RGB(0, 128, 0)));
    }

    #[test]
    fn npc_pearl_goods_and_hide_added_stats_match_original() {
        let mut app = test_app();
        app.screen = Screen::Game;
        app.game.last_npc_object_id = Some(11);
        app.game.gold = 5_000;
        app.game.item_data.insert(221, ItemDataView {
            id: 221, name: "木剑".into(), price: 1000, durability: 10000,
            stack_size: 1, kind: 1, min_dc: 8, max_dc: 12, ..Default::default()
        });
        app.handle_event(Ok(ServerMessage::NpcResponse {
            lines: vec!["看看你需要什么.".into()],
        }));
        app.handle_event(Ok(ServerMessage::NpcGoods {
            items: vec![], rate: 1.0, panel_type: panel_type::BUY, hide_added_stats: true,
        }));
        {
            let dialog = app.game.npc_dialog.as_ref().unwrap();
            assert!(dialog.hide_added_stats);
            assert!(!dialog.use_pearls);
        }
        // 隐藏附加属性时仍显示物品基础定义属性（当前 UserItemView 无 AddedStats 字段）。
        let sword = UserItemView {
            unique_id: 30, item_index: 221, name: "木剑".into(), image: 30,
            count: 1, current_dura: 10000, max_dura: 10000, ..Default::default()
        };
        let tip = app.item_tooltip_text_with(&sword, true);
        assert!(tip.contains("木剑") && tip.contains("攻击"), "提示应保留基础属性：{tip}");
        assert_eq!(tip, app.item_tooltip_text_with(&sword, false));

        app.handle_event(Ok(ServerMessage::UpdateIntelligentCreatureList { pearl_count: 30 }));
        assert_eq!(app.game.pearl_count, 30);
        app.handle_event(Ok(ServerMessage::NpcPearlGoods {
            items: vec![sword], rate: 1.0, panel_type: panel_type::BUY,
        }));
        {
            let dialog = app.game.npc_dialog.as_ref().unwrap();
            assert!(dialog.use_pearls, "NPCPearlGoods 应启用珍珠面板");
            assert!(dialog.hide_added_stats, "珍珠包无 HideAddedStats，不覆盖原状态");
            assert_eq!(dialog.display_goods, vec![0]);
        }
        assert!(app.npc_click(20, 224 + 34 + 5, false, true));
        app.npc_buy_selected(false);
        assert!(app.game.chat.iter().any(|c| c == "你的珍珠不足。"));
        app.game.pearl_count = 2_000;
        app.npc_buy_selected(false);
        assert!(app.amount_box.is_none(), "非堆叠珍珠商品直接发送购买请求");
        assert_eq!(app.game.gold, 5_000, "客户端不应预扣金币");
    }

    #[test]
    fn npc_storage_packets_drive_grid_and_transfer() {
        use rustcrystal_common::protocol::decode_client;
        use crate::ui::{inventory_cell_pos, storage_cell_pos};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            use std::io::Read;
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut buf = Vec::new();
            let mut sent = Vec::new();
            while sent.len() < 2 {
                let mut chunk = [0u8; 4096];
                let n = stream.read(&mut chunk).unwrap();
                buf.extend_from_slice(&chunk[..n]);
                for (id, body) in rustcrystal_common::protocol::take_frames(&mut buf).unwrap() {
                    if let Some(msg) = decode_client(id, &body).unwrap() {
                        sent.push(msg);
                    }
                }
            }
            sent
        });

        let mut app = test_app();
        app.net = Some(NetClient::connect("127.0.0.1", addr.port()).unwrap());
        app.screen = Screen::Game;
        app.game.inventory = vec![UserItemView::default(); 86];
        let sword = UserItemView {
            unique_id: 777, item_index: 1, name: "木剑".into(), image: 1,
            count: 1, current_dura: 20, max_dura: 20, ..Default::default()
        };
        app.game.inventory[6] = sword.clone();

        // S.UserStorage(130) 保留服务端下发的 80 格长度；S.NPCStorage(110) 打开面板。
        app.handle_event(Ok(ServerMessage::UserStorage { items: vec![None; 80] }));
        assert_eq!(app.game.storage.len(), 80);
        assert!(app.show_bag);
        app.handle_event(Ok(ServerMessage::NpcStorage));
        assert!(app.game.storage_open);

        // 选中背包格 6（第一页第 0 格）后点击仓储格 3 → 发送 C.StoreItem。
        let (bx, by) = app.inventory_origin();
        let (ix, iy) = inventory_cell_pos(0, 0);
        let (ix, iy) = (bx + ix, by + iy);
        assert!(app.game_click_btn(ix as f32 + 5.0, iy as f32 + 5.0, 0, false));
        assert_eq!(app.game.selected_item, Some(777));
        let (sx, sy) = storage_cell_pos(3);
        assert!(app.game_click_btn(sx as f32 + 5.0, sy as f32 + 5.0, 0, false));

        // 回包按 original 下标移动，不压缩背包/仓储数组。
        app.handle_event(Ok(ServerMessage::StoreItem { from: 6, to: 3, success: true }));
        assert_eq!(app.game.inventory[6].unique_id, 0);
        assert_eq!(app.game.storage.len(), 80);
        assert_eq!(app.game.storage[3].unique_id, 777);

        // 选中仓储格 3 后点击背包空格 6 → 发送 C.TakeBackItem。
        assert!(app.game_click_btn(sx as f32 + 5.0, sy as f32 + 5.0, 0, false));
        assert_eq!(app.game.storage_selected, Some(3));
        assert!(app.game_click_btn(ix as f32 + 5.0, iy as f32 + 5.0, 0, false));
        app.handle_event(Ok(ServerMessage::TakeBackItem { from: 3, to: 6, success: true }));
        assert_eq!(app.game.storage[3].unique_id, 0);
        assert_eq!(app.game.inventory[6].unique_id, 777);
        assert_eq!(app.game.inventory[6].name, "木剑");

        let sent = server.join().unwrap();
        assert!(sent.iter().any(|m| matches!(m,
            ClientMessage::StoreItem { from: 6, to: 3 })));
        assert!(sent.iter().any(|m| matches!(m,
            ClientMessage::TakeBackItem { from: 3, to: 6 })));

        // ESC 关闭仓储面板。
        assert!(!app.escape_pressed());
        assert!(!app.game.storage_open);
        assert_eq!(app.game.storage_selected, None);
    }

    #[test]
    fn client_inventory_cell_actions_and_acks_mirror_server_slots() {
        let mut app = test_app();
        app.screen = Screen::Game;
        app.show_bag = true;
        app.game.inventory = vec![UserItemView::default(); BAG_SLOTS];
        app.game.item_data.insert(101, ItemDataView {
            id: 101, name: "金创药".into(), kind: 13, stack_size: 10,
            ..Default::default()
        });
        let item = |uid: u64, idx: i32, count: u16, name: &str| UserItemView {
            unique_id: uid, item_index: idx, name: name.into(), count,
            image: 1, ..Default::default()
        };
        app.game.inventory[6] = item(101, 221, 1, "木剑");
        app.game.inventory[7] = item(102, 222, 1, "布衣");
        app.game.inventory[8] = item(103, 101, 8, "金创药");
        app.game.inventory[9] = item(104, 101, 3, "金创药");
        let (bx, by) = app.inventory_origin();
        let click = |app: &mut App, slot: usize, button: u8, shift: bool| {
            let (cx, cy) = crate::ui::inventory_cell_pos((slot % 8) as i32, (slot / 8) as i32);
            app.shift_down = shift;
            app.game_click_btn((bx + cx + 5) as f32, (by + cy + 5) as f32, button, false);
        };

        // 1) 左键选中源格再点目标格 → C.MoveItem；回包交换两格（含空格占位）。
        app.test_sent.borrow_mut().clear();
        // 第一页第 i 格对应背包槽 6+i（0..6 为快捷栏）。
        click(&mut app, 0, 0, false);
        assert_eq!(app.game.selected_item, Some(101));
        click(&mut app, 1, 0, false);
        assert!(app.test_sent.borrow().iter().any(|m| matches!(m,
            ClientMessage::MoveItem { grid: 1, from: 6, to: 7 })));
        app.handle_event(Ok(ServerMessage::MoveItem { grid: 1, from: 6, to: 7, success: true }));
        assert_eq!(app.game.inventory[6].unique_id, 102);
        assert_eq!(app.game.inventory[7].unique_id, 101);

        // 2) Shift+左键堆叠 → MirAmountBox 拆分数量 → C.SplitItem / S.SplitItem1 + S.SplitItem。
        app.test_sent.borrow_mut().clear();
        click(&mut app, 2, 0, true);
        assert!(matches!(app.amount_box.as_ref().map(|b| &b.action),
            Some(AmountAction::SplitItem { grid: 1, unique_id: 103, max: 8 })
        ), "拆分最大数量应为原数量-1");
        assert_eq!(app.amount_box.as_ref().map(|b| b.max), Some(7));
        app.amount_box.as_mut().unwrap().value = "5".into();
        app.confirm_amount_box();
        assert!(app.test_sent.borrow().iter().any(|m| matches!(m,
            ClientMessage::SplitItem { grid: 1, unique_id: 103, count: 5 })));
        app.handle_event(Ok(ServerMessage::SplitItem1 { grid: 1, unique_id: 103, count: 5, success: true }));
        assert_eq!(app.game.inventory[8].count, 3);
        app.handle_event(Ok(ServerMessage::SplitItem {
            item: Some(item(105, 101, 5, "金创药")), grid: 1,
        }));
        assert_eq!(app.game.inventory[0].unique_id, 105, "药品拆分应优先落入快捷栏首个空格");
        assert_eq!(app.game.inventory[0].count, 5);

        // 3) 同模板未满堆叠 → C.MergeItem；回包按上限把源并入目标。
        app.test_sent.borrow_mut().clear();
        click(&mut app, 2, 0, false);
        click(&mut app, 3, 0, false);
        assert!(app.test_sent.borrow().iter().any(|m| matches!(m,
            ClientMessage::MergeItem { grid_from: 1, grid_to: 1, id_from: 103, id_to: 104 })));
        app.handle_event(Ok(ServerMessage::MergeItem {
            grid_from: 1, grid_to: 1, id_from: 103, id_to: 104, success: true,
        }));
        assert_eq!(app.game.inventory[8].unique_id, 0);
        assert_eq!(app.game.inventory[9].count, 6);

        // 4) 整理按钮 → C.SortInventory + C.RefreshInventory；S.InventoryRefresh 全量镜像 86 槽。
        app.test_sent.borrow_mut().clear();
        app.game_click_btn((bx + 241 + 5) as f32, (by + 6 + 5) as f32, 0, false);
        {
            let sent = app.test_sent.borrow();
            assert!(sent.iter().any(|m| matches!(m, ClientMessage::SortInventory)));
            assert!(sent.iter().any(|m| matches!(m, ClientMessage::RefreshInventory)));
        }
        let refreshed: Vec<Option<UserItemView>> = (0..BAG_SLOTS)
            .map(|i| (i == 6).then(|| item(999, 221, 1, "木剑"))).collect();
        app.handle_event(Ok(ServerMessage::InventoryRefresh { items: refreshed }));
        assert_eq!(app.game.inventory.len(), BAG_SLOTS);
        assert_eq!(app.game.inventory[6].unique_id, 999);

        // 5) 选中单件物品后点地图 → DropConfirmBox → C.DropItem(count=1)。
        click(&mut app, 0, 0, false);
        assert_eq!(app.game.selected_item, Some(999));
        app.game_click_btn(400.0, 300.0, 0, false);
        assert!(matches!(app.confirm_box.as_ref().map(|c| &c.action),
            Some(ConfirmAction::DropSingle { unique_id: 999 })));
        app.test_sent.borrow_mut().clear();
        app.confirm_message_box(true);
        assert!(app.test_sent.borrow().iter().any(|m| matches!(m,
            ClientMessage::DropItem { unique_id: 999, count: 1 })));
        assert_eq!(app.game.selected_item, None);

        // 6) S.UseItem 成功回包清理选中态（数量扣减由 S.DeleteItem 负责，不重复扣）。
        app.game.selected_item = Some(999);
        app.handle_event(Ok(ServerMessage::UseItem { unique_id: 999, success: true, grid: 1 }));
        assert_eq!(app.game.selected_item, None);
    }

    #[test]
    fn client_trade_cell_actions_and_acks_mirror_trade_slots() {
        let mut app = test_app();
        app.screen = Screen::Game;
        app.game.begin_trade("对手".into());
        app.game.item_data.insert(101, ItemDataView {
            id: 101, name: "金创药".into(), kind: 13, stack_size: 10,
            ..Default::default()
        });
        app.game.trade_items = vec![None; TRADE_SLOTS];
        app.game.trade_items[0] = Some(UserItemView {
            unique_id: 201, item_index: 222, name: "布衣".into(), count: 1,
            ..Default::default()
        });
        app.game.trade_items[1] = Some(UserItemView {
            unique_id: 202, item_index: 221, name: "木剑".into(), count: 1,
            ..Default::default()
        });
        let (dx, dy) = crate::ui::trade_origin();
        let click_slot = |app: &mut App, slot: usize| {
            let (cx, cy) = crate::ui::trade_cell_pos(slot);
            app.game_click_btn((dx + cx + 5) as f32, (dy + cy + 5) as f32, 0, false);
        };

        // 交易栏内左键换位。
        app.test_sent.borrow_mut().clear();
        click_slot(&mut app, 0);
        assert_eq!(app.game.selected_item, Some(201));
        click_slot(&mut app, 1);
        assert!(app.test_sent.borrow().iter().any(|m| matches!(m,
            ClientMessage::MoveItem { grid: 3, from: 0, to: 1 })));
        app.handle_event(Ok(ServerMessage::MoveItem { grid: 3, from: 0, to: 1, success: true }));
        assert_eq!(app.game.trade_item(0).map(|i| i.unique_id), Some(202));
        assert_eq!(app.game.trade_item(1).map(|i| i.unique_id), Some(201));

        // 交易栏内堆叠合并。
        app.game.trade_items[0] = Some(UserItemView {
            unique_id: 203, item_index: 101, count: 4, ..Default::default()
        });
        app.game.trade_items[2] = Some(UserItemView {
            unique_id: 204, item_index: 101, count: 3, ..Default::default()
        });
        app.test_sent.borrow_mut().clear();
        click_slot(&mut app, 0);
        click_slot(&mut app, 2);
        assert!(app.test_sent.borrow().iter().any(|m| matches!(m,
            ClientMessage::MergeItem { grid_from: 3, grid_to: 3, id_from: 203, id_to: 204 })));
        app.handle_event(Ok(ServerMessage::MergeItem {
            grid_from: 3, grid_to: 3, id_from: 203, id_to: 204, success: true,
        }));
        assert!(app.game.trade_item(0).is_none());
        assert_eq!(app.game.trade_item(2).map(|i| i.count), Some(7));
    }

    #[test]
    fn pk_and_pet_mode_packets_and_shortcuts_follow_crystal() {
        let mut app = test_app();
        app.screen = Screen::Game;

        // 回包更新状态并写入原版提示文案。
        app.handle_event(Ok(ServerMessage::ChangeAMode { mode: 1 }));
        assert_eq!(app.game.a_mode, 1);
        assert_eq!(app.game.chat.last().map(String::as_str), Some("[模式: 队伍]"));
        app.handle_event(Ok(ServerMessage::ChangePMode { mode: 2 }));
        assert_eq!(app.game.p_mode, 2);
        assert_eq!(app.game.chat.last().map(String::as_str), Some("[宠物: 不移动]"));

        // Ctrl+H：Group(1) → Guild(2)，300ms 内第二次按键被节流。
        app.test_sent.borrow_mut().clear();
        app.next_attack_mode_at = Instant::now() - Duration::from_secs(1);
        app.on_key(Keycode::H, Mod::LCTRLMOD);
        assert!(app.test_sent.borrow().iter().any(|m| matches!(m,
            ClientMessage::ChangeAMode { mode: 2 })));
        app.on_key(Keycode::H, Mod::LCTRLMOD);
        assert_eq!(app.test_sent.borrow().iter()
            .filter(|m| matches!(m, ClientMessage::ChangeAMode { .. })).count(), 1,
            "300ms 内不重复切换攻击模式");

        // 必须带 Ctrl，且 Shift 不能按下（原版 RequireCtrl=1 / RequireShift=0）。
        app.test_sent.borrow_mut().clear();
        app.next_attack_mode_at = Instant::now() - Duration::from_secs(1);
        app.on_key(Keycode::H, Mod::empty());
        app.on_key(Keycode::H, Mod::LCTRLMOD | Mod::LSHIFTMOD);
        assert!(app.test_sent.borrow().is_empty(), "普通 H 是帮助、Ctrl+Shift+H 不触发切换");

        // 服务端确认 All(5) 后 Ctrl+H 回到 Peace(0)。
        app.handle_event(Ok(ServerMessage::ChangeAMode { mode: 5 }));
        app.test_sent.borrow_mut().clear();
        app.next_attack_mode_at = Instant::now() - Duration::from_secs(1);
        app.on_key(Keycode::H, Mod::LCTRLMOD | Mod::RALTMOD);
        assert!(app.test_sent.borrow().iter().any(|m| matches!(m,
            ClientMessage::ChangeAMode { mode: 0 })));
        assert_eq!(app.game.chat.last().map(String::as_str), Some("[模式: 攻击所有]"));

        // Ctrl+A：宠物模式 AttackOnly(2) → None(3)，500ms 内不重复。
        app.test_sent.borrow_mut().clear();
        app.next_pet_mode_at = Instant::now() - Duration::from_secs(1);
        app.on_key(Keycode::A, Mod::LCTRLMOD);
        assert!(app.test_sent.borrow().iter().any(|m| matches!(m,
            ClientMessage::ChangePMode { mode: 3 })));
        app.on_key(Keycode::A, Mod::LCTRLMOD);
        assert_eq!(app.test_sent.borrow().iter()
            .filter(|m| matches!(m, ClientMessage::ChangePMode { .. })).count(), 1);
        // Alt 必须抬起（RequireAlt=0）。
        app.test_sent.borrow_mut().clear();
        app.next_pet_mode_at = Instant::now() - Duration::from_secs(1);
        app.on_key(Keycode::A, Mod::LCTRLMOD | Mod::LALTMOD);
        assert!(app.test_sent.borrow().is_empty());

        for (mode, text) in [(0, "[宠物: 攻击并移动]"), (1, "[宠物: 不攻击]"),
                              (3, "[宠物: 不攻击也不移动]"), (4, "[宠物: 集中主人目标]")] {
            app.handle_event(Ok(ServerMessage::ChangePMode { mode }));
            assert_eq!(app.game.chat.last().map(String::as_str), Some(text));
        }
    }

    #[test]
    fn death_prompt_town_revive_and_revived_follow_crystal() {
        let mut app = test_app();
        app.screen = Screen::Game;
        app.game.object_id = 1;
        app.game.x = 50; app.game.y = 60;
        app.game.target = Some(7);
        app.auto_path = vec![(51, 60)];

        app.handle_event(Ok(ServerMessage::Death { x: 50, y: 60, direction: 4 }));
        assert!(app.game.dead);
        assert!(app.game.dead_at.is_some());
        assert_eq!(app.game.self_anim.map(|a| a.action), Some(ACT_DIE));
        assert!(app.game.target.is_none());
        assert!(app.auto_path.is_empty());

        // 死亡期间禁止移动/攻击/施法（此时尚无确认框，按键不会被模态框吞掉）。
        app.test_sent.borrow_mut().clear();
        app.mouse = (700.0, 400.0);
        app.mouse_left = true;
        app.left_ui_block = false;
        app.next_move_at = app.game.dead_at.unwrap() - Duration::from_secs(1);
        app.update_mouse_movement(app.game.dead_at.unwrap() + Duration::from_millis(100));
        app.cast_slot(0);
        app.attack_target(7, 51, 60);
        app.on_key(Keycode::Space, Mod::empty());
        assert!(app.test_sent.borrow().is_empty(), "死亡期间不应发送移动/攻击/施法");

        // 死亡动画播完前不弹确认框；播完后弹原版 DiedTip（只弹一次）。
        let dead_at = app.game.dead_at.unwrap();
        app.tick_animation_at(dead_at + Duration::from_millis(100));
        assert!(app.confirm_box.is_none());
        app.tick_animation_at(dead_at + Duration::from_millis(450));
        let state = app.confirm_box.clone().expect("死亡动画播完应弹复活提示");
        assert_eq!(state.text, "你已经死亡，是否要在城镇复活？");
        assert!(matches!(state.action, ConfirmAction::TownRevive));

        // 模态框存在时移动仍被死亡状态拦截（不会发 Walk）。
        app.test_sent.borrow_mut().clear();
        app.update_mouse_movement(dead_at + Duration::from_millis(500));
        assert!(app.test_sent.borrow().is_empty());

        // 模态框已存在时不再覆盖；Yes → C.TownRevive。
        app.tick_animation_at(dead_at + Duration::from_millis(900));
        assert!(matches!(app.confirm_box.as_ref().map(|c| &c.action),
            Some(ConfirmAction::TownRevive)));
        app.confirm_message_box(true);
        assert!(app.test_sent.borrow().iter().any(|m| matches!(m, ClientMessage::TownRevive)));
        assert!(app.confirm_box.is_none());

        // S.Revived：清死亡状态、Magic2/1220 复活光效、回到站立。
        app.handle_event(Ok(ServerMessage::Revived));
        assert!(!app.game.dead);
        assert!(app.game.self_anim.is_none());
        assert!(app.game.spell_effects.iter().any(|fx|
            fx.lib == "Magic2" && fx.base == 1220 && fx.count == 20
                && fx.duration_ms == 2000 && fx.anchor_id == 1));

        // 复活后可正常移动。
        app.test_sent.borrow_mut().clear();
        app.next_move_at = Instant::now() - Duration::from_secs(1);
        let now = Instant::now() + Duration::from_millis(10);
        app.update_mouse_movement(now);
        assert!(app.test_sent.borrow().iter().any(|m| matches!(m,
            ClientMessage::Walk { .. } | ClientMessage::Run { .. } | ClientMessage::Turn { .. })));
    }

    #[test]
    fn request_reincarnation_prompts_accept_and_cancel_closes() {
        let mut app = test_app();
        app.screen = Screen::Game;
        app.game.object_id = 5;
        // 未死亡时收到 RequestReincarnation 不处理（原版 `if (!User.Dead) return;`）。
        app.handle_event(Ok(ServerMessage::RequestReincarnation));
        assert!(app.confirm_box.is_none());

        app.handle_event(Ok(ServerMessage::Death { x: 20, y: 20, direction: 0 }));
        // 死亡动画未播完时不弹。
        app.handle_event(Ok(ServerMessage::RequestReincarnation));
        assert!(app.confirm_box.is_none());

        app.game.dead_at = Some(Instant::now() - Duration::from_secs(1));
        app.handle_event(Ok(ServerMessage::RequestReincarnation));
        let state = app.confirm_box.clone().expect("应弹复生确认框");
        assert_eq!(state.text, "你想要复活吗？");
        assert!(matches!(state.action, ConfirmAction::AcceptReincarnation));
        app.test_sent.borrow_mut().clear();
        app.confirm_message_box(true);
        assert!(app.test_sent.borrow().iter().any(|m| matches!(m, ClientMessage::AcceptReincarnation)));

        // CancelReincarnation 关闭待确认的复生框。
        app.handle_event(Ok(ServerMessage::RequestReincarnation));
        assert!(app.confirm_box.is_some());
        app.handle_event(Ok(ServerMessage::CancelReincarnation));
        assert!(app.confirm_box.is_none());
    }

    #[test]
    fn colour_and_hidden_packets_update_entities_and_snapshot() {
        let mut app = test_app();
        app.screen = Screen::Game;
        app.game.object_id = 1;
        app.game.x = 50; app.game.y = 50;

        app.handle_event(Ok(ServerMessage::ColourChanged { name_colour: 0xFFFF0000 }));
        assert_eq!(app.game.name_colour, Some(0xFFFF0000));

        let mut mon = ObjectMonsterPacket::default();
        mon.object_id = 7; mon.name = "稻草人".into(); mon.x = 52; mon.y = 50;
        mon.name_colour = 0x87CEEB; mon.hidden = true;
        app.handle_event(Ok(ServerMessage::ObjectMonster(mon)));
        assert_eq!(app.game.monsters[&7].name_colour, Some(0x87CEEB));
        assert!(app.game.monsters[&7].hidden);
        app.handle_event(Ok(ServerMessage::ObjectColourChanged {
            object_id: 7, name_colour: 0xFFFF0000,
        }));
        assert_eq!(app.game.monsters[&7].name_colour, Some(0xFFFF0000));

        app.handle_event(Ok(ServerMessage::ObjectPlayer(protocol::ObjectPlayerPacket {
            object_id: 9, name: "路人".into(), x: 51, y: 50, ..Default::default()
        })));
        app.handle_event(Ok(ServerMessage::ObjectColourChanged {
            object_id: 9, name_colour: 0xFF8B4513,
        }));
        assert_eq!(app.game.others[&9].name_colour, Some(0xFF8B4513));
        app.handle_event(Ok(ServerMessage::ObjectHidden { object_id: 9, hidden: true }));
        assert!(app.game.others[&9].hidden);
        app.handle_event(Ok(ServerMessage::ObjectHidden { object_id: 9, hidden: false }));
        assert!(!app.game.others[&9].hidden);
        app.handle_event(Ok(ServerMessage::ObjectHidden { object_id: 1, hidden: true }));
        assert!(app.game.hidden);

        let ents = app.snapshot_world_entities(Instant::now());
        let mon_marker = ents.iter().find_map(|e| match &e.marker {
            WorldMarker::Monster { name, name_colour, hidden, .. } if name == "稻草人" =>
                Some((*name_colour, *hidden)),
            _ => None,
        }).expect("应生成怪物 marker");
        assert_eq!(mon_marker, (Some(0xFFFF0000), true));
        let player_marker = ents.iter().find_map(|e| match &e.marker {
            WorldMarker::Player { name: Some(n), name_colour, .. } if n == "路人" =>
                Some(*name_colour),
            _ => None,
        });
        assert_eq!(player_marker, Some(Some(0xFF8B4513)));
        let self_hidden = ents.iter().find_map(|e| match &e.marker {
            WorldMarker::Player { name: None, hidden, .. } => Some(*hidden),
            _ => None,
        });
        assert_eq!(self_hidden, Some(true));
        assert_eq!(argb_colour(0xFFFF0000), Color::RGB(255, 0, 0));
        assert_eq!(argb_colour(0xFF87CEEB), Color::RGB(135, 206, 235));
    }

    #[test]
    fn player_anim_state_plays_die_then_dead_and_revive_then_standing() {
        let t0 = Instant::now();
        assert_eq!(player_anim_state(ACT_DIE, t0, (0, 0), (0, 0), true,
            t0 + Duration::from_millis(200)).0, ACT_DIE);
        assert_eq!(player_anim_state(ACT_DIE, t0, (0, 0), (0, 0), true,
            t0 + Duration::from_millis(450)).0, ACT_DEAD);
        assert_eq!(player_anim_state(ACT_ATTACK1, t0, (0, 0), (0, 0), true, t0).0, ACT_DEAD);
        assert_eq!(player_anim_state(ACT_REVIVE, t0, (0, 0), (0, 0), false,
            t0 + Duration::from_millis(200)).0, ACT_REVIVE);
        assert_eq!(player_anim_state(ACT_REVIVE, t0, (0, 0), (0, 0), false,
            t0 + Duration::from_millis(450)).0, ACT_STANDING);
    }

    #[test]
    fn client_config_applies_mir2config_and_auto_logins_when_credentials_present() {
        let path = std::env::temp_dir().join(format!(
            "rustcrystal-client-auto-login-{}.ini", std::process::id()));
        std::fs::write(&path, [
            "[Graphics]", "DoorAnimation=False",
            "[Game]", "AccountID=cfguser", "Password=cfgpass", "SkillBar=False",
            "HPMPView=False", "UIScalePercent=150",
            "[Filter]", "FilterNormalChat=True",
        ].join("\r\n")).unwrap();
        let cfg = config::ClientConfig::load(&path);
        let _ = std::fs::remove_file(&path);

        let mut app = test_app();
        app.apply_client_config(&cfg);
        assert_eq!((app.account.as_str(), app.password.as_str()), ("cfguser", "cfgpass"));
        assert!(!app.skill_bar && !app.hp_view);
        assert!(app.chat_filters[0]);
        assert_eq!(app.ui_scale, 150);
        assert!(!app.door_animation);

        // 握手成功 → 配置里有合法账号密码时自动发送 C.Login（C# LoginDialog.Show）。
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let _hold = std::thread::spawn(move || {
            let _conn = listener.accept().unwrap();
            std::thread::sleep(Duration::from_millis(300));
        });
        app.screen = Screen::Login;
        app.net = Some(NetClient::connect("127.0.0.1", addr.port()).unwrap());
        app.test_sent.borrow_mut().clear();
        app.handle_event(Ok(ServerMessage::ClientVersion { result: 1 }));
        assert!(app.login_ready);
        assert!(app.test_sent.borrow().iter().any(|m| matches!(m,
            ClientMessage::Login { account, password, .. }
                if account.as_str() == "cfguser" && password.as_str() == "cfgpass")),
            "配置里的账号密码应触发自动登录");

        // 只有账号、没有密码时不自动登录。
        let mut app2 = test_app();
        app2.account = "onlyuser".into();
        app2.screen = Screen::Login;
        app2.handle_event(Ok(ServerMessage::ClientVersion { result: 1 }));
        assert!(app2.login_ready);
        assert!(app2.test_sent.borrow().is_empty());
        assert!(app2.confirm_box.is_none());
    }

    #[test]
    fn login_success_skips_door_animation_when_disabled() {
        let mut app = test_app();
        app.screen = Screen::Login;
        app.door_animation = false; // C# `Settings.DoorAnimation` 默认值
        app.characters.clear();
        app.handle_event(Ok(ServerMessage::LoginSuccess { characters: vec![
            SelectInfo { index: 1, name: "甲".into(), level: 1, class_id: 0, gender: 0,
                last_access: 0 },
        ] }));
        assert!(!app.door_opening, "DoorAnimation=False 不播开门动画");
        assert_eq!(app.screen, Screen::Select, "登录成功直接进入选人界面");
        assert_eq!(app.selected, Some(1));
        assert_eq!(app.characters.len(), 1);
    }

    #[test]
    fn save_client_config_round_trips_managed_settings_only() {
        let path = std::env::temp_dir().join(format!(
            "rustcrystal-client-save-cfg-{}.ini", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut app = test_app();
        // 没有 config_path（main 未设置的测试 App）时保存是空操作，不落盘。
        app.save_client_config();

        app.skill_mode = true;
        app.skill_bar = false;
        app.effect = false;
        app.drop_view = false;
        app.name_view = false;
        app.hp_view = false;
        app.transparent_chat = true;
        app.new_move = true;
        app.volume = 42;
        app.music_volume = 7;
        app.ui_scale = 150;
        app.chat_filters = [true, false, true, false, false, true, false, true];
        app.account = "should-not-be-written".into();
        app.password = "should-not-be-written".into();
        app.config_path = Some(path.clone());
        app.save_client_config();

        let cfg = config::ClientConfig::load(&path);
        assert_eq!(cfg.volume, 42);
        assert_eq!(cfg.music_volume, 7);
        assert!(cfg.skill_mode && !cfg.skill_bar && !cfg.effect && !cfg.drop_view);
        assert!(!cfg.name_view && !cfg.hp_view && cfg.transparent_chat && cfg.new_move);
        assert_eq!(cfg.ui_scale_percent, 150);
        assert_eq!(cfg.chat_filters, [true, false, true, false, false, true, false, true]);
        assert!(cfg.account.is_empty() && cfg.password.is_empty(),
            "账号密码是只读项，不会被客户端写入");
        assert!(!cfg.use_config && cfg.port == 7000, "Network 是只读项");
        let _ = std::fs::remove_file(&path);
    }

    /// C# `GameScene.UseSpell`：无目标时 `Location = NextMagicLocation`（鼠标所在格）、
    /// `Direction = NextMagicDirection`；锁定目标时取目标当前位置与朝向。
    /// 地面技能（火墙/爆裂火焰/冰咆哮等）依赖落点，客户端不能再固定发 (0,0)。
    #[test]
    fn magic_cast_packet_uses_mouse_cell_and_locked_target_like_crystal() {
        let mut app = test_app();
        app.screen = Screen::Game;
        app.game.object_id = 1;
        app.game.x = 50; app.game.y = 60; app.game.direction = 0;
        app.game.magics.push(ClientMagicView {
            spell: 39, name: "火墙".into(), level: 1, key: 1, base_cost: 30, level_cost: 5,
            range: 9, ..Default::default()
        });
        // 鼠标位于世界格 (53, 58)：dx=3, dy=-2 → 方向 1（右上）。
        let (sx, sy) = cell_floor_pos(50, 60, 53, 58);
        app.mouse = ((sx + 5) as f32, (sy + 5) as f32);
        app.test_sent.borrow_mut().clear();
        app.cast_slot(0);
        assert!(app.test_sent.borrow().iter().any(|m| matches!(m,
            ClientMessage::Magic { spell: 39, direction: 1, target_id: 0, x: 53, y: 58,
                spell_target_lock: false, .. })), "无目标施法应发送鼠标所在格与方向: {:?}",
            app.test_sent.borrow());

        // 锁定目标（怪物 10 在 (52, 61)，dx=2, dy=1 → 方向 3）：取目标位置与朝向。
        app.game.magics[0].key = 1;
        app.game.monsters.insert(10, MonsterView {
            name: "稻草人".into(), x: 52, y: 61, hp: 100, max_hp: 100, buffs: Vec::new(),
            name_colour: None, hidden: false, level: 1, image: 3, ai: 9, rarity: 0,
            direction: 0, stage: 0, dead: false, action: ACT_STANDING, action_at: Instant::now(),
            stand_phase_ms: 0, move_from: (52, 61),
        });
        app.game.target = Some(10);
        app.test_sent.borrow_mut().clear();
        app.cast_bar_slot(0, 0);
        assert!(app.test_sent.borrow().iter().any(|m| matches!(m,
            ClientMessage::Magic { spell: 39, direction: 3, target_id: 10, x: 52, y: 61, .. })),
            "锁定目标施法应发送目标格与朝向: {:?}", app.test_sent.borrow());

        // 死亡状态仍不施法。
        app.game.dead = true;
        app.test_sent.borrow_mut().clear();
        app.cast_slot(0);
        app.cast_bar_slot(0, 0);
        assert!(app.test_sent.borrow().is_empty());
    }

    #[test]
    fn spell_toggle_ui_matches_crystal_use_magic() {
        // C# `GameScene.UseMagic:1640-1743`：武器技能点击走开关/激活而非正常施法。
        let mut app = test_app();
        app.screen = Screen::Game;
        app.game.object_id = 1;
        app.game.mp = 10;
        // 被动剑术（Fencing=1）：点击无任何包。
        app.game.magics.push(ClientMagicView {
            spell: spell::FENCING, name: "基本剑术".into(), level: 1, key: 0, ..Default::default()
        });
        app.cast_slot(0);
        assert!(app.test_sent.borrow().is_empty(), "被动技能点击不应发包");
        // 切换型（刺杀剑术=3）：本地翻转 + 提示 + `C.SpellToggle{state:1}`。
        app.game.magics[0] = ClientMagicView {
            spell: spell::THRUSTING, name: "刺杀剑术".into(), level: 1, key: 0, ..Default::default()
        };
        app.cast_slot(0);
        assert!(app.test_sent.borrow().iter().any(|m| matches!(m,
            ClientMessage::SpellToggle { spell: 3, state: 1 })), "应发送开启开关: {:?}",
            app.test_sent.borrow());
        assert!(app.game.toggle_states.contains(&spell::THRUSTING), "本地开关应翻转");
        assert!(app.game.chat.iter().any(|c| c.contains("使用刺杀剑术")), "应输出开启提示");
        assert!(app.test_sent.borrow().iter().all(|m| !matches!(m, ClientMessage::Magic { .. })),
            "切换型不应走正常施法");
        // 再次点击 → 关闭；`ToggleTime` 1 秒节流内直接忽略。
        app.cast_slot(0);
        assert!(app.test_sent.borrow().iter().all(|m| !matches!(m,
            ClientMessage::SpellToggle { state: 0, .. })), "1 秒节流内第二次点击应被忽略");
        app.next_spell_toggle_at = Instant::now();
        app.cast_slot(0);
        assert!(app.test_sent.borrow().iter().any(|m| matches!(m,
            ClientMessage::SpellToggle { spell: 3, state: 0 })), "节流后应发送关闭开关");
        assert!(!app.game.toggle_states.contains(&spell::THRUSTING));
        assert!(app.game.chat.iter().any(|c| c.contains("不使用刺杀剑术")));
        // 激活型（双龙斩=6，cost = 1*5+30=35 > mp=10）：提示魔法力不足，不发包。
        app.game.magics[0] = ClientMagicView {
            spell: spell::TWIN_DRAKE_BLADE, name: "双龙斩".into(), level: 1, key: 0,
            base_cost: 30, level_cost: 5, ..Default::default()
        };
        app.test_sent.borrow_mut().clear();
        app.next_spell_toggle_at = Instant::now();
        app.cast_slot(0);
        assert!(app.test_sent.borrow().is_empty(), "MP 不足不应发包");
        assert!(app.game.chat.iter().any(|c| c.contains("魔法力不足")));
        // MP 足够：发 `C.SpellToggle{state:1}`，由服务端扣 MP 并下发 `S.SpellToggle`。
        app.game.mp = 100;
        app.next_spell_toggle_at = Instant::now();
        app.cast_slot(0);
        assert!(app.test_sent.borrow().iter().any(|m| matches!(m,
            ClientMessage::SpellToggle { spell: 6, state: 1 })), "MP 足够应发送激活");
        // 服务端 `S.SpellToggle` 回包 → `weapon_spells` 激活（攻击时写 `C.Attack.Spell`）。
        app.handle_event(Ok(ServerMessage::SpellToggle {
            object_id: 1, spell: spell::TWIN_DRAKE_BLADE, can_use: true,
        }));
        assert!(app.game.weapon_spells.contains(&spell::TWIN_DRAKE_BLADE));
    }

    /// 补齐审计中客户端未消费的 6 个服务端消息：升级/对象升级/金币/技能升级/技能延迟/移除技能，
    /// 按 C# `GameScene` 对应处理器更新本地状态、特效、提示与施法冷却。
    #[test]
    fn client_consumes_level_gold_magic_and_remove_messages() {
        let mut app = test_app();
        app.screen = Screen::Game;
        app.game.object_id = 7;
        app.game.x = 10; app.game.y = 20;
        app.game.level = 1; app.game.exp = 10;
        app.game.gold = 100;
        app.game.magics.push(ClientMagicView {
            spell: 31, name: "火球术".into(), level: 0, key: 1, ..Default::default()
        });

        // S.LevelChanged：等级/经验/上限 + Magic2/1200（20 帧 2000ms）+ 升级聊天提示。
        app.handle_event(Ok(ServerMessage::LevelChanged {
            level: 2, experience: 0, max_experience: 200,
        }));
        assert_eq!((app.game.level, app.game.exp, app.game.max_experience), (2, 0, 200));
        assert!(app.game.spell_effects.iter().any(|fx|
            (fx.lib, fx.base, fx.count, fx.duration_ms, fx.anchor_id)
                == ("Magic2", 1200, 20, 2000, 7)),
            "升级应播放 Magic2/1200 光效");
        assert!(app.game.chat.iter().any(|c| c.contains("升级")), "应输出升级提示");

        // S.ObjectLeveled：其他对象播放 Magic2/1180（16 帧 2500ms）；自己忽略。
        app.game.monsters.insert(10, MonsterView {
            name: "骷髅".into(), x: 12, y: 22, hp: 100, max_hp: 100, buffs: Vec::new(),
            name_colour: None, hidden: false, level: 5, image: 3, ai: 9, rarity: 0,
            direction: 0, stage: 0, dead: false, action: ACT_STANDING, action_at: Instant::now(),
            stand_phase_ms: 0, move_from: (12, 22),
        });
        app.handle_event(Ok(ServerMessage::ObjectLeveled { object_id: 10 }));
        assert!(app.game.spell_effects.iter().any(|fx|
            (fx.lib, fx.base, fx.count, fx.duration_ms, fx.anchor_id)
                == ("Magic2", 1180, 16, 2500, 10)),
            "其他对象升级应播放 Magic2/1180 光效");
        let before = app.game.spell_effects.len();
        app.handle_event(Ok(ServerMessage::ObjectLeveled { object_id: 7 }));
        app.handle_event(Ok(ServerMessage::ObjectLeveled { object_id: 999 }));
        assert_eq!(app.game.spell_effects.len(), before, "自己或未知对象不播放 ObjectLeveled 光效");

        // S.GainedGold：0 忽略，否则累加并提示。
        app.handle_event(Ok(ServerMessage::GainedGold { gold: 50 }));
        assert_eq!(app.game.gold, 150);
        assert!(app.game.chat.iter().any(|c| c.contains("50") && c.contains("金币")));
        app.handle_event(Ok(ServerMessage::GainedGold { gold: 0 }));
        assert_eq!(app.game.gold, 150);

        // S.MagicLeveled / S.MagicDelay：更新技能等级/经验与冷却时长。
        app.handle_event(Ok(ServerMessage::MagicLeveled {
            object_id: 7, spell: 31, level: 2, experience: 12,
        }));
        assert_eq!((app.game.magics[0].level, app.game.magics[0].experience), (2, 12));
        app.handle_event(Ok(ServerMessage::MagicDelay { object_id: 7, spell: 31, delay: 1800 }));
        app.game.magic_cast_at.insert(31, Instant::now());
        app.test_sent.borrow_mut().clear();
        app.cast_slot(0);
        assert!(app.test_sent.borrow().is_empty(), "CastTime + Delay 内不应发送 C.Magic");
        assert!(app.game.chat.iter().any(|c| c.contains("秒内无法施放")), "应提示剩余冷却秒数");
        // 冷却结束后恢复施法。
        app.game.magic_cast_at.insert(31, Instant::now() - Duration::from_millis(2000));
        app.cast_slot(0);
        assert!(app.test_sent.borrow().iter().any(|m| matches!(m,
            ClientMessage::Magic { spell: 31, .. })), "冷却结束应可再次施法");

        // S.RemoveMagic：按 PlaceId 下标删除技能并清理本地冷却记录；越界忽略。
        app.game.magics.push(ClientMagicView {
            spell: 34, name: "大火球".into(), level: 0, key: 2, ..Default::default()
        });
        app.handle_event(Ok(ServerMessage::RemoveMagic { place_id: 0 }));
        assert_eq!(app.game.magics.len(), 1);
        assert_eq!(app.game.magics[0].spell, 34);
        assert!(!app.game.magic_delay_ms.contains_key(&31));
        assert!(!app.game.magic_cast_at.contains_key(&31));
        app.handle_event(Ok(ServerMessage::RemoveMagic { place_id: 99 }));
        assert_eq!(app.game.magics.len(), 1, "越界 PlaceId 应忽略");
    }
}
