//! 服务端内存状态与演示账号库。

use rustcrystal_common::data::{
    load_game_entities, load_map_grid, stat, GameEntities, MapGrid, MapInfoEntry, RoutePoint, SpawnInfo,
};
use crate::pk::PkConfig;
use crate::persistence::{write_atomic, PersistSnapshot, PersistWorker, RespawnSnapshot};
use argon2::{
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use rand_core::OsRng;
use crate::rarity::MonsterRarity;
use rustcrystal_common::protocol::SelectInfo;
use std::time::{Duration, Instant};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::net::{Shutdown, TcpStream};
use std::path::{Path, PathBuf};

const PASSWORD_SALT: u64 = 0x9E37_79B9_7F4A_7C15;
/// 登录 / GM 认证限流：60 秒窗口内连续失败 5 次，锁定 30 秒。
const AUTH_MAX_FAILURES: u32 = 5;
const AUTH_FAILURE_WINDOW: Duration = Duration::from_secs(60);
const AUTH_LOCKOUT: Duration = Duration::from_secs(30);
/// 限流表的键数量上限（防止攻击者用随机账号名无限占内存）；超过后清理过期项，仍满则不再记录新键。
const AUTH_FAILURE_KEYS_LIMIT: usize = 4096;

/// 角色背包/装备里的一个物品实例（名字与图标由 item_index 查 GameEntities）。
#[derive(Clone, Debug)]
pub struct CharacterItem {
    pub unique_id: u64,
    pub item_index: i32,
    pub count: u16,
    pub current_dura: u16,
    pub max_dura: u16,
    /// C# `UserItem.SoulBoundId`（-1 = 未绑定）；绑定后只有该角色能装备/镶嵌。
    pub soul_bound_id: i32,
    /// C# `UserItem.Identified`（NeedIdentify 物品穿戴时鉴定并下发 `S.RefreshItem`）。
    pub identified: bool,
    /// C# `UserItem.Cursed`（诅咒装备卸下/被替换需要 `UnlockCurse` 神水）。
    pub cursed: bool,
    /// C# `UserItem.WeddingRing`（-1 = 非婚戒）；不可卸下、不可被替换、死亡不掉落。
    pub wedding_ring: i32,
    /// C# `UserItem.BuybackExpiryDate` 的时间戳（毫秒，对应 `RuntimeState.time_ms`）。
    /// 到期后由 `npc::process_goods_timers` 转入对应 NPC 的二手商品列表。
    pub buyback_expiry_date_ms: u64,
    /// C# `UserItem.AddedStats`：物品实例附加属性（祝福油/诅咒等写入，按 key 升序）。
    pub added_stats: Vec<(u8, i32)>,
}

impl CharacterItem {
    /// 读取一项附加属性（C# `AddedStats[Stat]`），缺省 0。
    pub fn added_stat(&self, key: u8) -> i32 {
        self.added_stats.iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| *v)
            .unwrap_or(0)
    }

    /// 累加一项附加属性并保持 key 升序（C# `AddedStats[Stat] += value`）。
    pub fn add_stat(&mut self, key: u8, value: i32) {
        match self.added_stats.iter_mut().find(|(k, _)| *k == key) {
            Some((_, v)) => *v += value,
            None => {
                self.added_stats.push((key, value));
                self.added_stats.sort_by_key(|(k, _)| *k);
            }
        }
    }
}

impl Default for CharacterItem {
    fn default() -> Self {
        Self {
            unique_id: 0,
            item_index: 0,
            count: 1,
            current_dura: 0,
            max_dura: 0,
            soul_bound_id: -1,
            identified: true,
            cursed: false,
            wedding_ring: -1,
            buyback_expiry_date_ms: 0,
            added_stats: Vec::new(),
        }
    }
}

/// 角色已学会的一项技能。
#[derive(Clone, Debug, Default)]
pub struct CharacterMagic {
    pub spell: u8,
    pub level: u8,
    pub experience: u16,
    /// 快捷栏绑定键：0 未绑定，1..8 F1..F8，9..16 Ctrl+F1..F8，17..24 Shift+F1..F8。
    pub key: u8,
    /// C# `UserMagic.CastTime`（成功施法时刻的 `Envir.Time` 毫秒）：
    /// 下次施法要求 `now >= CastTime + GetDelay()`（`MagicInfo.DelayBase - Level * DelayReduction`）。
    pub cast_time_ms: i64,
}

/// 角色身上的一个 Buff（对应 C# `Buff`：`Server/MirDatabase/BuffInfo.cs:90-290`）。
/// 时间字段使用服务端逻辑时钟 `RuntimeState.time_ms`（毫秒），与 C# `Envir.Time` 对应。
#[derive(Clone, Debug)]
pub struct CharacterBuff {
    /// Buff 类型（`rustcrystal_common::data::buff_type`）。
    pub buff_type: u8,
    /// C# `Buff.ObjectID`：持有者对象 ID（`ClientBuff.ObjectID`）。
    pub object_id: u32,
    /// 剩余时长（毫秒；C# `Buff.ExpireTime` 每 1000ms 扣减经过时间）。
    pub expire_time_ms: i64,
    /// 无限时长（C# `StackType == BuffStackType.Infinite`）。
    pub infinite: bool,
    pub paused: bool,
    /// 施加者名字与对象 ID（C# `Buff.Caster`）。
    pub caster_name: String,
    pub caster_object_id: u32,
    /// C# `Buff.Stats`（`Stat` 数值表，按 key 升序）。
    pub stats: Vec<(u8, i32)>,
    /// C# `Buff.Values`（如 Transform 的外观编号）。
    pub values: Vec<i32>,
    pub flag_for_removal: bool,
    /// C# `Buff.Caster.Attacked` 等状态：最近一次结算与下次结算时刻（毫秒）。
    pub last_time_ms: i64,
    pub next_time_ms: i64,
}

impl CharacterBuff {
    /// C# `Buff.ToClientBuff()`（`BuffInfo.cs:256-273`）。
    pub fn client_view(&self, visible: bool) -> rustcrystal_common::protocol::ClientBuffView {
        rustcrystal_common::protocol::ClientBuffView {
            buff_type: self.buff_type,
            visible,
            object_id: self.object_id,
            expire_time: self.expire_time_ms,
            infinite: self.infinite,
            paused: self.paused,
            stats: self.stats.clone(),
            values: self.values.clone(),
        }
    }
}

/// C# `Poison`（`Server/MirObjects/MapObject.cs:1020-1050`）：中毒/减速/冰冻等状态条目。
#[derive(Clone, Debug, Default)]
pub struct Poison {
    /// 施加者会话（玩家施法时）；怪物/场景施加为 `None`。
    pub owner_session: Option<u64>,
    /// 施加者对象 ID（`C# Poison.Owner.ObjectID`）。
    pub owner_object_id: u32,
    /// `PoisonType` 位标志（`rustcrystal_common::data::poison_type`）。
    pub ptype: u16,
    /// 绿色中毒每跳伤害 / 红毒等强度值（`C# Poison.Value`）。
    pub value: i32,
    /// 持续跳数（`C# Poison.Duration`）；`time >= duration` 到期。
    pub duration: i64,
    /// 已跳次数（`C# Poison.Time`）。
    pub time: i64,
    /// 下次结算时刻（毫秒，`C# Poison.TickTime`）。
    pub tick_time: i64,
    /// 每跳间隔（毫秒，`C# Poison.TickSpeed`）。
    pub tick_speed: i64,
}

/// 怪物身上的 Buff（C# `MonsterObject.Buffs`，字段与 `CharacterBuff` 对应的子集）。
#[derive(Clone, Debug)]
pub struct MonsterBuff {
    pub buff_type: u8,
    pub object_id: u32,
    pub expire_time_ms: i64,
    pub infinite: bool,
    pub paused: bool,
    #[allow(dead_code)]
    pub caster_name: String,
    #[allow(dead_code)]
    pub caster_object_id: u32,
    pub stats: Vec<(u8, i32)>,
    pub values: Vec<i32>,
    pub flag_for_removal: bool,
    pub last_time_ms: i64,
    pub next_time_ms: i64,
}

/// C# `SpellObject`（`Server/MirObjects/SpellObject.cs:9-560`）：地面持续法术对象。
/// 目前承载火墙/毒云的 `ObjectSpell` 广播与逐跳结算；其余技能在阶段 37/38 接入。
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct SpellObject {
    pub object_id: u32,
    pub map: String,
    pub x: i32,
    pub y: i32,
    /// C# `SpellObject.CastLocation`：`GetInfo` 对 PoisonCloud/HealingCircle 下发的坐标。
    pub cast_x: i32,
    pub cast_y: i32,
    pub spell: u8,
    pub direction: u8,
    /// C# `ObjectSpell.Param`（`SpellObject.Show` / `SpellObject.Decoration` 等布尔位）。
    pub param: bool,
    /// C# `SpellObject.Target`（TrapHexagon 的中心怪物 object_id；0 表示无）。
    pub target_object_id: u32,
    pub caster_session: u64,
    pub caster_account: String,
    pub caster_index: i32,
    pub caster_object_id: u32,
    /// 伤害/治疗量（C# `SpellObject.Value`）。
    pub value: i32,
    /// 每跳间隔毫秒（C# `SpellObject.TickSpeed`）。
    pub tick_speed_ms: u64,
    /// 额外伤害（C# `SpellObject.BonusDmg`）。
    pub bonus_dmg: i32,
    /// 下次结算时刻（C# `SpellObject.TickTime`）。
    pub tick_time_ms: u64,
    /// 生效起始时刻（C# `SpellObject.StartTime`）。
    pub start_time_ms: u64,
    /// 消失时刻（C# `MapObject.ExpireTime`）。
    pub expire_time_ms: u64,
    pub show: bool,
    pub decoration: bool,
    /// C# `SpellObject.CastInstanceId`：同一批火墙的编号（`FIREWALLLIMIT` 回收最旧一批用）。
    pub cast_instance_id: u32,
    /// C# `SpellObject.ExplosiveTrapID / ExplosiveTrapCount`（爆炸陷阱联动与上限判定）。
    pub explosive_trap_id: i32,
    pub explosive_trap_count: u8,
}

/// 延时动作 `DelayedAction(DelayedType.Magic)` 的目标引用（C# 按对象引用，这里按对象 ID/会话）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MagicTargetRef {
    Monster(u32),
    Player(u64),
}

/// 延时魔法结算类型（对应 C# `CompleteMagic` 中本轮已对齐的分支）。
#[derive(Clone, Debug)]
pub enum PendingMagicKind {
    /// FireBall/GreatFireBall/ThunderBolt/SoulFireBall 等单体直接伤害：
    /// 目标在 `target(TargetLocation)` 两格内才结算 `Attacked(this, damage, DefenceType.MAC, false)`。
    SingleDamage { target: MagicTargetRef, target_x: i32, target_y: i32, damage: i32 },
    /// Healing：目标为友方，未满血时累加 `HealAmount`。
    Heal { target: MagicTargetRef, amount: i32 },
    /// HellFire：沿 `dir` 每次前进一格造成 `damage`，首步在施法 +500ms，之后每步重排 +100ms。
    /// `location_x/location_y` 为 C# `DelayedAction` 携带的起点（当前格），`remaining` 为参数 `count`：
    /// 每次结算先 `PointMove(1)` 并 `remaining -= 1`；落点 `!ValidPoint` 直接终止（C# `return`）。
    HellFireStep { location_x: i32, location_y: i32, dir: u8, remaining: u8, damage: i32 },
    /// FireBang/IceStorm（radius=1）与 ThunderStorm/FlameField（radius=2）：
    /// 以 `(x, y)` 为中心的 `(2*radius+1)` 方形范围，跳过 `!cell.Valid` 格。
    /// `thunder_storm=true` 时非不死系目标伤害 `/10` 且命中任意攻击目标即训练成功；
    /// 否则全额伤害，仅 `Attacked > 0` 才训练成功（C# `Map.cs:1013-1058,1365-1407`）。
    AreaDamage { x: i32, y: i32, radius: i32, damage: i32, thunder_storm: bool },
    /// Lightning：从 `(x, y)` 沿 `dir` 前进 `steps` 格（不检查可走性，越界/非可走格跳过），
    /// 每格只对第一个可攻击目标结算 `Attacked`（C# `Map.cs:1251-1282`）。
    LineDamage { x: i32, y: i32, dir: u8, steps: u8, damage: i32 },
    /// MassHealing：以 `(x, y)` 为中心 3×3，对可走格内友方未满血目标累加 `HealAmount`
    ///（上限 `ushort.MaxValue`），命中至少一个目标即训练成功（C# `Map.cs:1317-1363`）。
    AreaHeal { x: i32, y: i32, amount: i32 },
    /// Poisoning：延时 500ms 给目标施毒（`shape` 1=绿毒 / 2=红毒，`value=GetDamage(SC)`）。
    Poisoning { target: MagicTargetRef, value: i32, shape: u8 },
    /// SummonSkeleton/Shinsu/HolyDeva：延时后在 `front` 生成宠物（`Map.cs:980-999`）。
    SummonPet { pet: Box<Monster>, front_x: i32, front_y: i32 },
    /// 召唤兽召回延时动作（`MonsterObject.PetRecall`）。
    /// `to` 为 `Some((x,y))` 时按 C# 弓手召唤同名的 `PetRecall(target)` 直接传送到该位置；
    /// `None` 时按基类 `PetRecall()` 召回主人背后。
    RecallPet { pet_id: u32, to: Option<(i32, i32)> },
    /// Hiding：延时 500ms 给自己加隐身 Buff。
    Hiding { value: i32 },
    /// MassHiding：3×3 友方获取隐身 Buff。
    MassHiding { x: i32, y: i32, value: i32 },
    /// SoulShield(69) / BlessedArmour(71)：7×7 友方获取魔防/防御 Buff。
    ShieldBuff { spell: u8, x: i32, y: i32, value: i32 },
    /// Purification：清除目标 Debuff Buff 与 PoisonList。
    Purification { target: MagicTargetRef },
    /// Revelation：显形/反隐（`RevTime = now + value * 1000`）。
    Revelation { target: MagicTargetRef, value: i32 },
    /// PoisonCloud：3×3 逐格生成毒云地面法术。
    PoisonCloud { x: i32, y: i32, damage: i32, bonus: u8 },
    /// TrapHexagon：中心怪物 `ShockTime` 与 8 个可见法术对象。
    TrapHexagon { x: i32, y: i32, value: i32 },
    /// Reincarnation：到点给目标发 `S.RequestReincarnation`（若 `ReincarnationReady`）。
    ReincarnationComplete { target: u64 },
    /// Hallucination：几率重置怪物 `HallucinationTime`。
    Hallucination { target: MagicTargetRef },
    /// Curse：7×7 减速毒与负属性 Buff。
    Curse { x: i32, y: i32, value: i32, value2: i32 },
    /// PetEnhancer：给友方怪物加攻防 Buff。
    PetEnhancer { target: MagicTargetRef, duration: i32 },
    /// Plague：3×3 随机中毒并攻击。
    Plague { x: i32, y: i32, damage: i32, ptype: u16 },
    /// HealingCircle：3×3 逐格生成治愈圈地面法术。
    HealingCircle { x: i32, y: i32, damage: i32 },
    /// FireWall：延时 500ms 后在目标格与上/右/下/左各生成一格火墙（C# `Map.cs:1167`）。
    FireWall { x: i32, y: i32, damage: i32, cast_id: u32 },
    /// MagicShield：延时 500ms 给自身加魔法盾 Buff（C# `HumanObject.cs:6252`）。
    MagicShield { value: i32 },
    /// MagicBooster：延时 500ms 给自身加魔力强化 Buff（C# `HumanObject.cs:6282-6294,4396-4401`）。
    MagicBooster { bonus: i32 },
    /// Teleport：延时 200ms 由 `MagicTeleport` 在绑定地图随机落点
    /// （C# `HumanObject.cs:3587-3590,6150-6163`、`PlayerObject.MagicTeleport`）。
    Teleport,
    /// StormEscape：+750ms 在当前地图指定落点随机逃脱
    /// （C# `HumanObject.cs:3632-3638,6134-6146`）。
    StormEscape { x: i32, y: i32 },
    /// IceThrust：+1500ms 后在正前 3×3 区域结算近/远两档伤害并概率附 SLOW/FROZEN
    /// （C# `HumanObject.cs:4382-4394`、`Map.cs:1561-1636`）。
    IceThrust { x: i32, y: i32, direction: u8, near: i32, far: i32 },
    /// Blizzard：5×5 逐格生成冰系地面法术（C# `Map.cs:1696-1751`）。
    Blizzard { x: i32, y: i32, damage: i32 },
    /// MeteorStrike：5×5 逐格生成流星地面法术（C# `Map.cs:1757-1812`）。
    MeteorStrike { x: i32, y: i32, damage: i32 },
    /// TurnUndead：+500ms 后对不死系怪物结算 `Die()`（C# `HumanObject.cs:6265-6276`）。
    TurnUndead { target: u32 },
    /// 诱惑之光(ElectricShock)：+500ms 后按 C# `HumanObject.ElectricShock` 判定麻痹/驯服
    /// （`HumanObject.cs:3569-3571,6087-6091,4060-4154`）。
    ElectricShock { target: u32 },
    /// 分身术(Mirroring)：+500ms 后让已有的同名分身 `Die()`（C# `Map.cs:1675-1687` `finish=true`）。
    MirroringKill { pet_id: u32 },
    /// 分身术(Mirroring)：+500ms 在朝向前一格生成新分身，非法格则落在施法者处
    /// （C# `HumanObject.Mirroring` / `Map.cs:1675-1687` `finish=false`）。
    MirroringSpawn { pet: Box<Monster>, front_x: i32, front_y: i32 },
    /// 金刚咒/困魔咒(Entrapment)：+500ms 对目标怪物施加麻痹并拉近
    /// （C# `HumanObject.cs:6367-6393`）。
    Entrapment { target: u32 },
    /// 狮吼功(LionRoar)：+500ms 5×5 范围内对不高于自身 +3 级的怪物造成 LRParalysis
    /// （C# `Map.cs:1460-1496`）。
    /// `battle_cry=true` 时走自定义战吼(BattleCry)：5×5 内怪物按技能等级阈值（90/70/50/30）
    /// 判定是否被吸引目标（C# `Map.cs:2313-2352`）。
    LionRoar { x: i32, y: i32, battle_cry: bool },
    /// 自定义传送门(Portal)：+500ms 在目标格生成传送门法术对象
    /// （C# `HumanObject.cs:5844-5862` / `Map.cs:2244-2266`）。
    Portal { x: i32, y: i32, duration: i32, passthrough: i32 },
    /// 战士反击(CounterAttack)被击反击：延时到 `AttackTime` 对攻击者结算一次 AC 伤害
    /// （C# `HumanObject.cs:5266-5291` 的 `DelayedType.Damage`）。
    CounterAttack { target: MagicTargetRef, x: i32, y: i32, damage: i32 },
    /// 逐日剑法(SlashingBurst)：+500ms 沿朝向 2 格伤害并冲刺到第 2 格
    /// （C# `HumanObject.cs:5213-5252` / `Map.cs:1640-1671`）。
    SlashingBurst { x: i32, y: i32, direction: u8, damage: i32 },
    /// 战士自身增益（Fury / ImmortalSkin）：+500ms 由 `CompleteMagic` 加 Buff
    /// （C# `HumanObject.cs:6212-6238`）。
    WarriorBuff { spell: u8 },
    /// 刺客 Haste / LightBody：+500ms 由 `CompleteMagic` 加 Buff（`HumanObject.cs:6168-6210`）。
    Haste { spell: u8 },
    /// 刺客 HeavenlySword：+500ms 沿朝向 3 格造成 MAC 伤害（C# `Map.cs:1284-1314`）。
    HeavenlySword { x: i32, y: i32, direction: u8, damage: i32 },
    /// 刺客 MoonMist：+500ms 以自身 5×5 范围造成 AC 伤害并回复月光术
    /// （C# `Map.cs:1409-1458`）。
    MoonMist { x: i32, y: i32, damage: i32 },
    /// 刺客 Trap：+500ms 使目标怪物麻痹并生成陷阱法术对象（C# `Map.cs:2109-2160`）。
    Trap { target: u32, value: i32 },
    /// 刺客 CatTongue：延时的单体 AC 伤害并概率眩晕/减速/冰冻（C# `HumanObject.cs:6442-6467`）。
    CatTongue { target: MagicTargetRef, x: i32, y: i32, damage: i32 },
    /// 刺客 CrescentSlash：+AttackSpeed 对除身后三格外的 5 格造成 AC 伤害
    /// （C# `HumanObject.cs:5419-5464`）。
    CrescentSlash { direction: u8, damage: i32 },
    /// 弓手技能（StraightShot/DoubleShot/SpecialArrowShot/NapalmShot/DelayedExplosion/BindingShot）。
    ArrowShot {
        target: MagicTargetRef,
        x: i32,
        y: i32,
        damage: i32,
        kind: u8,
    },
    /// 弓手 BackStep：立即/延时后撤（由施法即时处理，不排延时）。
    /// 弓手 ElementalShot：延时 MAC 伤害并击退，耗尽元素球（C# `HumanObject.cs:6469-6514`）。
    ElementalShot { target: MagicTargetRef, x: i32, y: i32, damage: i32 },
    /// 弓手 DelayedExplosion：延时 MAC 伤害并施放延时爆炸毒（C# `HumanObject.cs:6516-6539`）。
    DelayedExplosion { target: MagicTargetRef, x: i32, y: i32, damage: i32 },
    /// 弓手 ElementalBarrier：+500ms 加元素屏障 Buff，消耗元素球（C# `HumanObject.cs:6469-6492`）。
    ElementalBarrier { barrier_power: i32 },
    /// 弓手 Concentration：即时 Buff + `S.SetConcentration`（C# `HumanObject.cs:3833-3850`）。
    /// 弓手 BindingShot：延时使 3×3 怪物麻痹并广播 `S.SetBindingShot`（C# `HumanObject.cs:6541-6603`）。
    BindingShot { target: MagicTargetRef, x: i32, y: i32, value: i32 },
    /// 弓手 OneWithNature：+500ms 5×5 范围 MAC 伤害并触发箭矢 Buff（C# `Map.cs:2162-2240`）。
    OneWithNature { x: i32, y: i32, damage: i32 },
    /// 弓手召唤兽（SummonVampire/SummonToad/SummonSnakes/Stonetrap）：+500ms 生成宠物
    /// （C# `HumanObject.cs:5773-5826` / `Map.cs:978-1011`）。
    ArcherSummon {
        pet: Box<Monster>,
        front_x: i32,
        front_y: i32,
        /// 召唤兽存活截止时刻（Vampire/Toad/Snake 的 C# `AliveTime`）；Rust 怪物暂无该字段，
        /// 目前只计算不生效（见 DOC/UNFINISHED.md）。
        #[allow(dead_code)]
        alive_until_ms: u64,
        stonetrap_until_ms: u64,
        /// 召唤完成时把宠物 `Target` 指向的目标（C# `monster.Target = target`）。
        target: Option<MagicTargetRef>,
    },
    /// 弓手 ExplosiveTrap：+500ms 在目标格与左右两格生成爆炸陷阱（C# `Map.cs:1962-2032`）。
    ExplosiveTrap { x: i32, y: i32, direction: u8, damage: i32, trap_id: i32 },
    /// 武器技能追加一击：DoubleSlash / TwinDrakeBlade 的 +400ms 二段伤害
    /// （C# `HumanObject.cs:3203-3237`；`TwinDrakeBlade` 命中后追加麻痹判定）。
    WeaponFinalHit { target: MagicTargetRef, x: i32, y: i32, damage: i32 },
    /// 武器普攻延时伤害（两段式第二段）：近战 `Attack:3246-3253` +300ms、
    /// 远程 `RangeAttack:2880-2882` +`distance*50+550`ms，均为
    /// `DelayedType.Damage`（`DefenceType.ACAgility` + damageWeapon=true），
    /// 由 `CompleteAttack:6829-6887` 结算（`FatalSword` 转 Agility、
    /// 命中训练剑术、扣武器持久）。
    WeaponDamage { target: MagicTargetRef, x: i32, y: i32, damage: i32 },
    /// 弓手远程普攻未命中的延时 Miss 飘字（C# `DelayedType.DamageIndicator` →
    /// `CompleteDamageIndicator:6915-6922`：目标有效才广播 `DamageType.Miss`）。
    RangedMiss { target: MagicTargetRef, x: i32, y: i32 },
    /// 挖矿碎屑动画延时结算（C# `DelayedType.Mine` +400ms → `CompleteMine:6819-6826`）：
    /// 广播 `S.MapEffect{SpellEffect.Mine}` 并让脚下碎屑（Rubble）方向 +1（堆叠层数）。
    /// `x, y` 为施法时玩家脚下的碎屑位置。
    Mine { x: i32, y: i32 },
}

/// 延时魔法动作：C# `ActionList` 中的 `DelayedAction(DelayedType.Magic, time, ...)`。
#[derive(Clone, Debug)]
pub struct PendingMagic {
    pub due_ms: u64,
    /// 施法时所在地图（对应 C# `CurrentMap.ActionList`，延时动作留在施法地图结算）。
    pub map: String,
    pub caster_session: u64,
    pub caster_account: String,
    pub caster_index: i32,
    pub caster_object_id: u32,
    pub spell: u8,
    /// 施法时的 `UserMagic.Level`（C# `CompleteMagic` 各分支共用，当前已对齐分支未直接读取）。
    #[allow(dead_code)]
    pub level: u8,
    pub kind: PendingMagicKind,
}

/// `Teleport` 已选好绑定地图落点、等待本 world tick 结束后真正换图的队列项。
/// 换图会切换 `RuntimeState.world/current_map/grid` 并重跑可见性同步，不能在世界 tick
/// 遍历活动地图的中途执行；由 `world::process_pending_teleports` 在所有地图 tick 完成后处理。
#[derive(Clone, Debug)]
pub struct PendingTeleport {
    pub session_id: u64,
    pub account: String,
    pub char_index: i32,
    pub object_id: u32,
    pub spell: u8,
    pub map: String,
    pub x: i32,
    pub y: i32,
}

/// 动作/施法锁定期间的施法请求排队（C# `MirConnection._retryList`）：
/// 收到 `C.Magic` 时若 `now < ActionTime` 或 `now < SpellTime` 则入队，世界 tick 解锁后重试。
#[derive(Clone, Debug)]
pub struct RetryCast {
    pub session_id: u64,
    pub spell: u8,
    pub direction: u8,
    pub target_id: u32,
    pub x: i32,
    pub y: i32,
    pub spell_target_lock: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Character {
    pub index: i32,
    pub name: String,
    pub gender: u8,
    pub class_id: u8,
    pub level: u16,
    pub x: i32,
    pub y: i32,
    pub direction: u8,
    pub map: String,
    pub hp: i32,
    pub mp: i32,
    pub exp: i64,
    pub gold: u32,
    /// PK 值：C# `PlayerObject.PKPoints`，达到 200 为红名，守卫才会攻击。
    pub pk_points: i32,
    /// 攻击模式（C# `AttackMode`：0 Peace / 1 Group / 2 Guild / 3 EnemyGuild / 4 RedBrown / 5 All）。
    pub a_mode: u8,
    /// 宠物模式（C# `PetMode`：0 Both / 1 MoveOnly / 2 AttackOnly / 3 None / 4 FocusMasterTarget）。
    pub p_mode: u8,
    /// 是否死亡（C# `PlayerObject.Dead`），死后需 `C.TownRevive` 复活。
    pub dead: bool,
    /// 棕名截止时刻（C# `BrownTime`，基于 `RuntimeState.time_ms`）。
    pub brown_until_ms: u64,
    /// 上次 PK 点衰减时刻（C# `PKPointTime`）。
    pub pk_point_at_ms: u64,
    /// 最后击中自己的攻击者 object_id（C# `LastHitter`）。
    pub last_hitter: u32,
    /// `LastHitter` 失效时刻（C# `LastHitTime = now + 10000`）。
    pub last_hit_at_ms: u64,
    /// 绑定复活点（C# `BindMapIndex` / `BindLocation`）。
    pub bind_map: String,
    pub bind_x: i32,
    pub bind_y: i32,
    pub inventory: Bag,
    pub equipment: Vec<Option<CharacterItem>>,
    pub magics: Vec<CharacterMagic>,
    /// 临时 Buff 不写账号库，进图后由技能产生并在世界 tick 中过期。
    pub buffs: Vec<CharacterBuff>,
    /// 配偶角色索引（0 = 未婚）与结婚时间（Unix 秒）。
    pub lover_index: i32,
    pub lover_date: i64,
    /// 师父角色索引（0 = 无师父）；自己是师父时由徒弟的该字段反查。
    pub mentor_index: i32,
    /// 累计获得的徒弟经验（展示在师徒面板）。
    pub mentee_exp: i64,
    /// 是否允许求婚 / 拜师（对应 C# `AllowMarriage` / `AllowMentor`）。
    pub allow_marriage: bool,
    pub allow_mentor: bool,
    /// C# `HumanObject.HealAmount` / `HealTime`：延时治疗累计量与下次结算时刻（毫秒）。
    pub heal_amount: u16,
    pub heal_time_ms: u64,
    /// C# `MapObject.VampAmount` / `HumanObject.VampTime`：吸血术累计回复量与下次结算时刻（毫秒）。
    pub vamp_amount: u16,
    pub vamp_time_ms: u64,
    /// C# `HumanObject.ActionTime` / `SpellTime`：动作与施法锁定截止时刻（毫秒）。
    pub action_time_ms: u64,
    pub spell_time_ms: u64,
    /// C# `HumanObject.AttackTime`：普攻锁定截止时刻（毫秒）。
    pub attack_time_ms: u64,
    /// C# `MapObject.OperateTime`（`HumanObject.SetOperateTime`）：最近一次被唤醒时刻；
    /// `0` 表示「立刻可行动」（`OperateTime = 0` 打断当前动作，见 `magic.rs::reset_operate_time`）。
    pub operate_time_ms: u64,
    /// 进入当前地图的顺序号（C# `Cell.Objects` 追加序）：AoE/群疗按此顺序结算。
    pub enter_seq: u64,
    /// C# `MapObject.PoisonList`：中毒/减速/冰冻状态（运行时字段，不写存档）。
    pub poisons: Vec<Poison>,
    /// C# `MapObject.Hidden`：隐身状态（Hiding 等 Buff）。
    pub hidden: bool,
    /// C# `HumanObject._fireWallCastSeq`：火墙施法批次号（`FIREWALLLIMIT` 回收最旧一批用）。
    pub fire_wall_cast_seq: u32,
    /// C# `HumanObject.ActiveBlizzard`：冰咆哮/流星打击等待结算期间为 true（受击/换图/法术对象到期清除）。
    pub active_blizzard: bool,
    /// C# `MapObject.RevTime`：显形截止时刻（`Revelation`）。
    pub rev_time_ms: u64,
    /// C# `HumanObject.ReincarnationHost`：等待自己复生的施法者会话。
    pub reincarnation_host: Option<u64>,
    /// C# `HumanObject.ReincarnationReady / ActiveReincarnation / ReincarnationTarget / ReincarnationExpireTime`。
    pub reincarnation_ready: bool,
    pub active_reincarnation: bool,
    pub reincarnation_target: Option<u64>,
    pub reincarnation_expire_time_ms: u64,
    /// C# `HumanObject.CurrentPoison`：最近一次广播给客户端的中毒位掩码（`S.Poisoned`）。
    pub current_poison: u16,
    /// C# `CharacterInfo.LastLogoutDate.ToBinary()`：选人界面“最后在线”与排序依据。
    pub last_access: i64,
    /// C# `CharacterInfo.PearlCount`：珍珠商店货币余额（默认 0，兼容旧档第 31 列缺失）。
    pub pearl_count: i32,
    /// C# `PlayerInfo.Flags`：NPC 脚本 `SET [index] 0|1` / `CHECK [index] 0|1` 的标志位。
    /// 只保存为 true 的下标（升序、去重，范围 0..1999），兼容旧档第 32 列缺失。
    pub flags: Vec<u16>,
    /// C# `PlayerObject.CurrentQuests`：进行中的任务编号，兼容旧档第 33 列缺失。
    pub current_quests: Vec<i32>,
    /// C# `PlayerObject.CompletedQuests`：已完成的任务编号（升序去重），兼容旧档第 34 列缺失。
    pub completed_quests: Vec<i32>,
}

impl Character {
    /// C# `NPCSegment.Act ActionType.Set`：`player.Info.Flags[flagIndex] = flagIsOn`。
    pub fn set_flag(&mut self, index: u16, on: bool) -> bool {
        if index >= rustcrystal_common::scripts::FLAG_INDEX_COUNT {
            return false;
        }
        if on {
            match self.flags.binary_search(&index) {
                Ok(_) => {}
                Err(pos) => self.flags.insert(pos, index),
            }
        } else if let Ok(pos) = self.flags.binary_search(&index) {
            self.flags.remove(pos);
        }
        true
    }

    /// C# `@SETQUEST <index> <state>`：先从进行中移除；state 0=取消完成、1=标记完成。
    pub fn set_quest_state(&mut self, index: i32, state: i32) -> bool {
        if index < 1 { return false; }
        self.current_quests.retain(|v| *v != index);
        match state {
            0 => self.completed_quests.retain(|v| *v != index),
            1 => {
                if let Err(pos) = self.completed_quests.binary_search(&index) {
                    self.completed_quests.insert(pos, index);
                }
            }
            _ => {}
        }
        true
    }
}

/// 一次经验结算的结果（对应 C# `PlayerObject.GainExperience` 的升级循环）。
#[derive(Clone, Copy, Debug, Default)]
pub struct ExpGain {
    pub level: u16,
    pub exp: i64,
    pub max_experience: i64,
    pub leveled: bool,
}

/// 指定等级升到下一级所需经验；等级表缺失时退回 100。
pub fn max_experience_for(exp_table: &[i64], level: u16) -> i64 {
    exp_table
        .get((level.max(1) as usize).saturating_sub(1))
        .copied()
        .filter(|v| *v > 0)
        .unwrap_or(100)
}

/// 给角色加经验并处理连续升级（C# `while (experience >= MaxExperience)`）。
pub fn grant_experience(character: &mut Character, exp_table: &[i64], amount: u32) -> ExpGain {
    let mut max_exp = max_experience_for(exp_table, character.level);
    if amount > 0 {
        character.exp = character.exp.saturating_add(amount as i64);
    }
    let mut leveled = false;
    while character.exp >= max_exp && character.level < u16::MAX {
        character.level = character.level.saturating_add(1);
        character.exp -= max_exp;
        leveled = true;
        max_exp = max_experience_for(exp_table, character.level);
    }
    ExpGain {
        level: character.level,
        exp: character.exp,
        max_experience: max_exp,
        leveled,
    }
}

impl Character {
    pub fn to_select_info(&self) -> SelectInfo {
        SelectInfo {
            index: self.index,
            name: self.name.clone(),
            level: self.level,
            class_id: self.class_id,
            gender: self.gender,
            last_access: self.last_access,
        }
    }
}

/// 账号好友/黑名单记录（对应 C# `FriendInfo`，按角色索引关联）。
#[derive(Clone, Debug, Default)]
pub struct FriendRecord {
    pub index: i32,
    pub name: String,
    pub memo: String,
    pub blocked: bool,
}

/// 账号邮箱中的一封邮件（对应 C# `MailInfo` / `ClientMail` 的纵切字段）。
#[derive(Clone, Debug, Default)]
pub struct MailRecord {
    pub mail_id: u64,
    pub sender_name: String,
    pub message: String,
    pub opened: bool,
    pub locked: bool,
    pub can_reply: bool,
    pub collected: bool,
    pub date_sent: i64,
    pub gold: u32,
    pub items: Vec<CharacterItem>,
}

/// 行会职位/成员（简化版：仅保存显示与权限所需字段，行会数据保存在内存中）。
#[derive(Clone, Debug, Default)]
pub struct GuildMemberRecord {
    pub name: String,
    pub id: i32,
    pub rank: u8,
    pub last_login: i64,
    pub has_voted: bool,
}

/// 行会（简化版，对应 C# `GuildInfo` 的核心展示字段）。
#[derive(Clone, Debug, Default)]
pub struct GuildRecord {
    pub name: String,
    pub level: u8,
    pub experience: i64,
    pub max_experience: i64,
    pub gold: u32,
    pub notice: Vec<String>,
    /// 0 = 会长（拥有全部权限），1 = 成员。
    pub members: Vec<GuildMemberRecord>,
}

/// 行会战状态（C# `GuildAtWar`，`GuildObject.cs:1031`）。
#[derive(Clone, Debug)]
pub struct GuildWarState {
    /// 进攻方/守方行会（`RuntimeState.guilds` 下标；C# `GuildAtWar.GuildA/GuildB`）。
    pub a: usize,
    pub b: usize,
    /// 结束时刻（C# `GuildAtWar.TimeRemaining` = `Guild_WarTime` 分钟）。
    pub until_ms: u64,
}

/// C# `Settings.Guild_WarTime = 180`（分钟）与 `Settings.Guild_WarCost = 3000`（行会金库金币）。
pub const GUILD_WAR_TIME_MS: u64 = 180 * 60 * 1000;
pub const GUILD_WAR_COST: u32 = 3000;

/// 城防设施运行态（C# `ConquestGuildArcherInfo` / `ConquestGuildWallInfo` / `ConquestGuildGateInfo`）。
#[derive(Clone, Debug)]
pub struct ConquestFacilityState {
    pub info: rustcrystal_common::data::ConquestFacilityInfo,
    /// 弓箭手是否存活（`ArcherMonster != null && !Dead`）。
    pub alive: bool,
    /// 城门/城墙当前 HP（弓箭手不使用）。
    pub hp: i32,
    pub max_hp: i32,
}

/// 单座城的运行态，来自真实 `Envir/ConquestInfoList.txt`。
#[derive(Clone, Debug)]
pub struct ConquestState {
    pub info: rustcrystal_common::data::ConquestInfo,
    /// 城主在 `RuntimeState.guilds` 中的下标（对应 C# `ConquestGuildInfo.Owner`）。
    pub owner_guild: Option<usize>,
    pub gold_storage: u32,
    pub npc_rate: u32,
    /// 攻城方行会在 `RuntimeState.guilds` 中的下标（`-1` 表示无）。
    pub attacker_guild: Option<usize>,
    pub facilities: Vec<ConquestFacilityState>,
}

impl ConquestState {
    pub fn facility(&self, kind: u8, index: i32) -> Option<&ConquestFacilityState> {
        self.facilities.iter()
            .find(|f| f.info.kind == kind && f.info.index == index)
    }

    pub fn facility_mut(&mut self, kind: u8, index: i32) -> Option<&mut ConquestFacilityState> {
        self.facilities.iter_mut()
            .find(|f| f.info.kind == kind && f.info.index == index)
    }

    /// C# `ConquestGuild*Info.GetRepairCost`：弓箭手死亡收全额；城门/城墙按
    /// `RepairCost / (MaxHP / (MaxHP - HP))`（整除）计价，完好时为 0。
    pub fn repair_cost(&self, kind: u8, index: i32) -> i32 {
        let Some(f) = self.facility(kind, index) else { return 0 };
        if kind == rustcrystal_common::data::CONQUEST_GUARD {
            return if f.alive { 0 } else { f.info.repair_cost };
        }
        if f.max_hp <= 0 || f.hp >= f.max_hp { return 0; }
        let divisor = f.max_hp / (f.max_hp - f.hp).max(1);
        if divisor <= 0 { 0 } else { f.info.repair_cost / divisor }
    }

    /// 将设施恢复至完好状态（弓箭手重新雇佣、城门/城墙满 HP）。
    pub fn repair(&mut self, kind: u8, index: i32) -> bool {
        let Some(f) = self.facility_mut(kind, index) else { return false };
        if kind == rustcrystal_common::data::CONQUEST_GUARD {
            f.alive = true;
        } else {
            f.hp = f.max_hp;
        }
        true
    }
}

/// 账号仓储基础格数（C# `Globals.StorageGridSize` / `AccountInfo.Storage`）。
pub const STORAGE_SLOTS: usize = 80;

pub fn empty_storage() -> Vec<Option<CharacterItem>> {
    vec![None; STORAGE_SLOTS]
}

/// C# `AccountInfo.IsValidStorageIndex`：基础 80 格；租用扩展仓库后可用第 80..159 格。
pub fn is_valid_storage_index(index: usize, has_expanded_storage: bool) -> bool {
    let level = index / STORAGE_SLOTS;
    level <= if has_expanded_storage { 1 } else { 0 }
}

#[derive(Clone, Debug)]
pub struct Account {
    /// 旧版固定盐 FNV 散列：只为兼容历史存档保留；新密码一律写入 `password_hash_v2` 并把此字段清零。
    pub password_hash: u64,
    /// Argon2id PHC 字符串（`$argon2id$v=19$m=19456,t=2,p=1$<随机盐>$<摘要>`）；
    /// `Some` 时登录验证只使用它，不再使用旧版 `password_hash`。
    pub password_hash_v2: Option<String>,
    pub characters: Vec<Character>,
    pub friends: Vec<FriendRecord>,
    /// 账号级收件箱（纵切简化：邮件按账号而非角色存放）。
    pub mails: Vec<MailRecord>,
    /// 账号级仓储（C# `AccountInfo.Storage = new UserItem[80]`），空格保留槽位下标。
    pub storage: Vec<Option<CharacterItem>>,
    /// C# `AccountInfo.HasExpandedStorage`。
    pub has_expanded_storage: bool,
    /// C# `AccountInfo.AdminAccount`：管理员账号登录后即具备 GM 权限（`ISADMIN`）。
    pub admin_account: bool,
}

impl Default for Account {
    fn default() -> Self {
        Self {
            password_hash: 0,
            password_hash_v2: None,
            characters: Vec::new(),
            friends: Vec::new(),
            mails: Vec::new(),
            storage: empty_storage(),
            has_expanded_storage: false,
            admin_account: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Login,
    Select,
    Game,
}

/// 每个会话最多排队的出站消息数。世界 tick 一次可能竞争产生大量广播，
/// 慢客户端必须先被断开而不是让无界 channel 无限吃内存。
pub const SESSION_OUTBOX_CAPACITY: usize = 1024;

/// 有界会话发送端：正常消息走 `try_send`，队列满时关闭该连接的读写两端，
/// 让读线程尽快退出并由正常断线清理流程移除会话。
#[derive(Clone)]
pub struct SessionOutbox {
    tx: mpsc::SyncSender<Vec<u8>>,
    shutdown_stream: Option<Arc<TcpStream>>,
    overflowed: Arc<AtomicBool>,
}

impl SessionOutbox {
    pub fn new(tx: mpsc::SyncSender<Vec<u8>>, shutdown_stream: TcpStream) -> Self {
        Self {
            tx,
            shutdown_stream: Some(Arc::new(shutdown_stream)),
            overflowed: Arc::new(AtomicBool::new(false)),
        }
    }

    #[cfg(test)]
    pub fn for_test(tx: mpsc::SyncSender<Vec<u8>>) -> Self {
        Self {
            tx,
            shutdown_stream: None,
            overflowed: Arc::new(AtomicBool::new(false)),
        }
    }

    /// 非阻塞入队。队列满或写线程已退出时返回 Err，调用方无需等待网络写入。
    pub fn send(&self, data: Vec<u8>) -> Result<(), ()> {
        // 空帧不是合法的线格式（编码超限时 encode() 会返回空 Vec），不要入队。
        if data.is_empty() {
            return Err(());
        }
        if self.overflowed.load(Ordering::Relaxed) {
            return Err(());
        }
        match self.tx.try_send(data) {
            Ok(()) => Ok(()),
            Err(mpsc::TrySendError::Full(_)) => {
                if !self.overflowed.swap(true, Ordering::Relaxed) {
                    if let Some(stream) = &self.shutdown_stream {
                        let _ = stream.shutdown(Shutdown::Both);
                    }
                }
                Err(())
            }
            Err(mpsc::TrySendError::Disconnected(_)) => Err(()),
        }
    }

    #[cfg(test)]
    pub fn is_overflowed(&self) -> bool {
        self.overflowed.load(Ordering::Relaxed)
    }
}

pub struct Session {
    pub id: u64,
    pub ip: String,
    pub nonce: String,
    pub stage: Stage,
    pub account: Option<String>,
    pub char_index: Option<i32>,
    pub object_id: u32,
    /// 最近对话的 NPC 与页面，供脚本按钮跳转使用。
    pub npc_object_id: Option<u32>,
    pub npc_page: String,
    /// C# `PlayerObject.NPCData["NPCInputStr"]`：输入页 `[@@...]` 确认后的临时输入值。
    pub npc_input_str: Option<String>,
    /// 是否允许组队（原版 `PlayerObject.AllowGroup`，默认开启）。
    pub allow_group: bool,
    /// 当前收到的组队邀请发起者 session id（原版 `GroupInvitation`）。
    pub group_invite: Option<u64>,
    /// 待应答的求婚 / 离婚 / 拜师邀请发起者 session id。
    pub marriage_invite: Option<u64>,
    pub divorce_invite: Option<u64>,
    pub mentor_invite: Option<u64>,
    /// 本次会话是否已经下发过 `S.WorldMapSetupInfo`（原版 `Connection.WorldMapSetupSent`）。
    pub world_map_setup_sent: bool,
    /// 坐标传送冷却（原版 `PlayerObject._nextTeleportTime`，1 秒）。
    pub next_teleport_at: Option<Instant>,
    /// 近战攻击冷却（原版 `GameScene.AttackTime` / `User.AttackSpeed`，约 500ms）。
    pub next_attack_at: Option<Instant>,
    /// 客户端当前已知（已下发实体包、尚未移除）的 object_id 集合：
    /// 视野裁剪（C# `Globals.DataRange`）用来增量下发/移除同图实体。
    pub visible: HashSet<u32>,
    /// 进图握手包（StartGame/MapInformation/UserInformation/...）与首次视野同步是否已全部下发：
    /// 为 false 时世界 tick 与其它玩家的视野广播不会向该会话插入实体包，避免抢在握手包之前。
    pub world_ready: bool,
    /// 是否允许他人向自己发起交易（C# `PlayerObject.AllowTrade`，默认允许）。
    pub allow_trade: bool,
    /// 向自己发起交易邀请的对方 session id（C# `TradeInvitation`）。
    pub trade_invite: Option<u64>,
    /// 当前交易伙伴 session id（C# `TradePartner`）。
    pub trade_partner: Option<u64>,
    /// 自己放入交易栏的物品（10 格，C# `Info.Trade`）。
    pub trade_items: Vec<Option<CharacterItem>>,
    /// 自己放入交易栏的金币（C# `TradeGoldAmount`）。
    pub trade_gold: u32,
    /// 自己是否已锁定交易（C# `TradeLocked`）。
    pub trade_locked: bool,
    /// 下一次允许发起交易请求的时刻（C# `NextTradeTime`，间隔 `TradeDelay`）。
    pub next_trade_at: Option<Instant>,
    /// 玩家已使用神秘水，允许卸下/替换诅咒装备一次（C# `PlayerObject.UnlockCurse`）。
    pub unlock_curse: bool,
    /// 当前会话是否具备 GM 权限（C# `HumanObject.IsGM`；账号管理员或 `@LOGIN` + GMPassword）。
    pub is_gm: bool,
    /// 是否已发 `@LOGIN`、正在等待下一条聊天输入 GM 密码（C# `PlayerObject.GMLogin`）。
    pub gm_login: bool,
    /// 普通药（C# `ItemType.Potion.Shape==0`）累积的回血/回蓝缓冲，`ProcessRegen` 按
    /// `PotDelay(200ms)`、每跳 `5 + Level/10` 平滑消耗（C# `HumanObject.PotHealthAmount`）。
    pub pot_health_amount: u16,
    pub pot_mana_amount: u16,
    /// 下一次药效缓冲消耗时刻（`RuntimeState.time_ms` 时基，C# `HumanObject.PotTime`）。
    pub pot_time_ms: u64,
    pub tx: SessionOutbox,
}

/// 「在线玩家」页的一行，对应 C# `SMain.CreateListView(CharacterInfo)`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OnlinePlayerView {
    pub index: i32,
    pub name: String,
    pub level: u16,
    pub class_id: u8,
    pub gender: u8,
    pub map: String,
}

/// 「行会」页的一行，对应 C# `SMain` 的 GuildListView。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuildView {
    pub index: usize,
    pub name: String,
    pub leader: String,
    pub members: usize,
    pub level: u8,
    pub gold: u32,
    pub sieges: String,
}

#[allow(dead_code)] // info_id / max_ac 保留给后续技能与防御细分。
#[derive(Clone, Debug)]
pub struct Monster {
    pub object_id: u32,
    pub info_id: i32,
    pub name: String,
    pub image: u16,
    pub ai: u8,
    pub effect: u8,
    /// 怪物稀有度（C# `MonsterType`：0 普通 / 1 罕见 / 2 稀有 / 3 精英）。
    pub rarity: u8,
    pub light: u8,
    pub level: u16,
    pub view: i32,
    pub exp: u32,
    pub min_ac: i32,
    pub max_ac: i32,
    pub min_mac: i32,
    pub max_mac: i32,
    pub min_dc: i32,
    pub max_dc: i32,
    /// C# `MonsterObject.Undead`（来自 `MonsterInfo.Undead`，雷电术 1.5 倍伤害）。
    pub undead: bool,
    /// C# `MonsterObject.Stats[Stat.MagicResist]`（来自 `MonsterInfo` 属性_魔法躲避）。
    pub magic_resist: i32,
    pub x: i32,
    pub y: i32,
    pub direction: u8,
    pub hp: i32,
    pub max_hp: i32,
    pub spawn: SpawnInfo,
    /// 所属 RESPAWN 刷怪点在 `GameWorld.respawns` 中的下标；召唤兽/宠物为 None。
    pub spawn_slot: Option<usize>,
    /// 出生后到该时刻前不行动（C# `MonsterObject.Spawned` 的 `ActionTime = now + 2000`）。
    pub wake_at: Instant,
    pub last_attack: Option<Instant>,
    /// 数据库攻击/移动间隔（毫秒，C# `MonsterInfo.AttackSpeed/MoveSpeed`）。
    pub attack_speed_ms: u32,
    pub move_speed_ms: u32,
    /// 上次移动时间，用于按数据库移动速度节流（原版每 1800ms 一步）。
    pub last_move: Option<Instant>,
    /// 可见 Buff 类型列表（C# `ObjectMonster.Buffs`，只含 `Info.Visible` 的项）。
    pub buffs: Vec<u8>,
    /// C# `MapObject.PoisonList`：中毒/减速/冰冻等状态。
    pub poisons: Vec<Poison>,
    /// C# `MonsterObject.ShockTime`（TrapHexagon 麻痹截止时刻）。
    pub shock_time_ms: u64,
    /// C# `MonsterObject.HallucinationTime`（诱惑/幻觉截止时刻）。
    pub hallucination_time_ms: u64,
    /// C# `MapObject.Hidden`（群体隐身等）。
    pub hidden: bool,
    /// C# `MapObject.RevTime`：显形截止时刻（`Revelation`）。
    pub rev_time_ms: u64,
    /// C# `MonsterObject.Buffs`（PetEnhancer/Curse/SoulShield 等怪物 Buff）。
    pub monster_buffs: Vec<MonsterBuff>,
    /// 数据库原始移动/攻击速度（Slow 毒到期时恢复，C# `Info.MoveSpeed / Info.AttackSpeed`）。
    pub base_move_speed_ms: u32,
    pub base_attack_speed_ms: u32,
    /// 召唤兽：跟随主人攻击，不攻击玩家，主人下线后移除。
    pub is_pet: bool,
    pub owner_session: Option<u64>,
    /// C# `MonsterObject.PetLevel / MaxPetLevel / PetExperience`（召唤兽等级与成长）。
    pub pet_level: u8,
    pub max_pet_level: u8,
    pub pet_experience: u32,
    /// 巡逻路线（C# `MonsterObject.Route`）：生成时从刷怪点的路线复制，空表示无路线。
    pub route: Vec<RoutePoint>,
    /// 当前要前往的路线点下标（C# `RoutePoint`）。
    pub route_point: usize,
    /// 已到达带停留时间的路线点并正在等待（C# `Waiting`）。
    pub route_waiting: bool,
    /// 下次可执行巡逻寻路的时刻（C# `RoamTime`：普通寻路 +500ms，停留点 +1000ms+Delay）。
    pub roam_at: Option<Instant>,
    /// 进入当前地图的顺序号（C# `Cell.Objects` 追加序）：AoE 按此顺序结算。
    pub enter_seq: u64,
    /// C# `MapObject.HealAmount` / `HealTime`：宠物被群疗时的延时治疗累计量与下次结算时刻。
    pub heal_amount: u16,
    pub heal_time_ms: u64,
    /// C# `MapObject.OperateTime`（`= 0` 表示立刻可行动）。
    pub operate_time_ms: u64,
    /// C# `MonsterObject.Target`（BattleCry 的 `target.Target = player`）：强制锁定的玩家
    /// 会话。AI 每帧按 `MonsterObject.Process:1325-1326` 校验——换图 / 不可攻击（隐身、
    /// 安全区等）/ 超出 `DataRange(16)` 时清除，否则跳过最近玩家选择直接锁定。
    pub forced_target_session: Option<u64>,
    /// C# 弓手召唤兽的 `AliveTime`（VampireSpider/SpittingToad/SnakeTotem/CharmedSnake）
    /// 或石陷阱的 `DieTime`：`!= 0` 且超过该时刻即自毁（`Die()`），`0` 表示无限期。
    /// 主人不在同图或 15 格外同样自毁（见 world 召唤兽 AI）。
    pub alive_until_ms: u64,
    /// C# `MonsterObject.EXPOwner`（由每次受击的 `LastHitter` 更新）：击杀归属玩家会话，
    /// 死亡时决定掉落物 `ItemObject.Owner` 与经验归属（宠物/英雄打死归主人）。
    pub exp_owner_session: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct Npc {
    pub object_id: u32,
    pub info_id: i32,
    pub name: String,
    pub image: u16,
    pub x: i32,
    pub y: i32,
    pub direction: u8,
}

/// 地面掉落物（怪物死亡时生成，玩家点击拾取）。
///
/// C# `Settings.ItemTimeOut = 30` 分钟（普通掉落）、`PlayerDiedItemTimeOut = 120` 分钟
/// （死亡掉落）；掉落归属 `ItemObject.Owner = EXPOwner`，`OwnerTime = now + Minute`。
pub const ITEM_TIME_OUT_MS: u64 = 30 * 60_000;
pub const PLAYER_DIED_ITEM_TIME_OUT_MS: u64 = 120 * 60_000;
/// C# `Settings.Minute`：掉落归属时长（`ItemObject.OwnerTime = Envir.Time + Minute`）。
pub const DROP_OWNER_MS: u64 = 60_000;

#[derive(Clone, Debug)]
pub struct GroundItem {
    pub object_id: u32,
    pub item: CharacterItem,
    pub name: String,
    pub image: u16,
    pub grade: u8,
    pub x: i32,
    pub y: i32,
    pub from_monster: bool,
    /// 金币掉落不占物品模板，拾取后直接增加角色金币。
    pub is_gold: bool,
    pub gold_amount: u32,
    /// C# `ItemObject.Owner`：击杀者（`EXPOwner`）会话；`None` = 无归属（玩家丢弃）。
    /// 拾取校验：`Owner != null && Owner != this && !IsGroupMember(Owner)` 时失败。
    pub owner_session: Option<u64>,
    /// C# `ItemObject.OwnerTime = Envir.Time + Settings.Minute`：归属 60 秒后失效。
    pub owner_until_ms: u64,
    /// C# `ItemObject.ExpireTime`：普通掉落 `ItemTimeOut(30)` 分钟、死亡掉落
    /// `PlayerDiedItemTimeOut(120)` 分钟，超时由世界 tick 删除并广播 `ObjectRemove`。
    pub expire_time_ms: u64,
}

/// 单个 RESPAWN 刷怪点的运行时状态（对应 C# `MapRespawn`）。
#[derive(Clone, Debug)]
pub struct RespawnPoint {
    pub spawn: SpawnInfo,
    /// 该点当前存活的怪物数（对应 C# `MapRespawn.Count`）。
    pub alive: i32,
    /// 下一次补刷时刻（对应 C# `MapRespawn.RespawnTime`；`RespawnTicks == 0` 时使用）。
    pub next_at: Option<Instant>,
    /// 下一次波次补刷的计数器目标（对应 C# `MapRespawn.NextSpawnTick`；`RespawnTicks != 0` 时使用）。
    pub next_tick: u64,
    /// 连续生成失败次数（对应 C# `MapRespawn.ErrorCount`）。
    pub error_count: u32,
    /// 该点怪物的巡逻路线（C# `MapRespawn.Route`，构建世界时从路线文件读入）。
    pub route: Vec<RoutePoint>,
}

/// SAVETIME 刷怪点跨重启保存的进度（C# `RespawnSave`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RespawnSaveEntry {
    /// 下一次波次补刷目标（C# `RespawnSave.NextSpawnTick`）。
    pub next_tick: u64,
    /// 保存时该点是否满员（C# `RespawnSave.Spawned`：`alive >= count * SpawnMultiplier`）。
    pub spawned: bool,
}

/// 读取 `Configs/RespawnSaves.txt`（C# 把 `SavedSpawns` 存在全局库里；这里用独立文本文件）。
/// 每行：`地图文件名<TAB>刷怪编号<TAB>next_tick<TAB>spawned(0/1)`；坏行跳过。
pub fn load_respawn_saves(path: &Path) -> HashMap<(String, i32), RespawnSaveEntry> {
    let mut out = HashMap::new();
    let Ok(text) = fs::read_to_string(path) else { return out };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() < 4 {
            continue;
        }
        let Ok(index) = parts[1].trim().parse::<i32>() else { continue };
        let Ok(next_tick) = parts[2].trim().parse::<u64>() else { continue };
        let spawned = match parts[3].trim() {
            "1" | "true" | "True" => true,
            "0" | "false" | "False" => false,
            _ => continue,
        };
        out.insert((parts[0].trim().to_string(), index), RespawnSaveEntry { next_tick, spawned });
    }
    out
}

/// 刷怪波次计时的一项玩家数选项（C# `RespawnTickOption`）。
#[derive(Clone, Debug)]
pub struct RespawnTickOption {
    /// 在线玩家数达到该值（含）时启用本项倍率。
    pub user_count: i32,
    /// 波次间隔时间倍率（0.5 = 间隔减半 = 波次快一倍）。
    pub delay_loss: f64,
}

/// 全局刷怪波次计时器（C# `RespawnTimer`）：每隔 `BaseSpawnRate × 倍率` 分钟把
/// `current_tick_counter` 加一；`TICKS(n)` 刷怪点在计数器达到 `next_tick` 时补刷。
/// 配置来自 `Envir/SpawnTick.txt`（BASERATE=分钟、OPTION 玩家数 倍率）。
#[derive(Clone, Debug)]
pub struct RespawnTimer {
    /// 基准波次间隔（分钟，默认 20；C# `BaseSpawnRate`）。
    pub base_spawn_rate: u8,
    pub current_tick_counter: u64,
    pub last_tick: Option<Instant>,
    pub last_user_count: i32,
    pub current_delay: Duration,
    pub options: Vec<RespawnTickOption>,
}

impl Default for RespawnTimer {
    fn default() -> Self {
        let base_spawn_rate = 20u8;
        Self {
            base_spawn_rate,
            current_tick_counter: 0,
            last_tick: None,
            last_user_count: -1,
            current_delay: Duration::from_secs(base_spawn_rate as u64 * 60),
            options: vec![RespawnTickOption { user_count: 0, delay_loss: 1.0 }],
        }
    }
}

impl RespawnTimer {
    /// 读取 `<root>/Envir/SpawnTick.txt`；文件不存在或没有有效配置时用默认值。
    pub fn load(root: &Path) -> Self {
        let path = root.join("Envir").join("SpawnTick.txt");
        match fs::read(&path) {
            Ok(raw) => Self::from_text(&String::from_utf8_lossy(&raw)),
            Err(_) => Self::default(),
        }
    }

    /// 解析 `SpawnTick.txt` 文本（C# `RespawnTickText.Load` 的逐行容错规则）：
    /// `BASERATE=n`（0 按 1 处理）、`OPTION 玩家数 倍率`；坏行跳过，不影响其它行。
    pub fn from_text(text: &str) -> Self {
        let text = text.trim_start_matches('\u{feff}');
        let mut timer = Self::default();
        let mut options = Vec::new();
        let mut loaded = false;
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with("//") || line.starts_with(';') {
                continue;
            }
            if let Some(eq) = line.find('=') {
                let key = line[..eq].trim();
                let value = line[eq + 1..].trim();
                if !key.eq_ignore_ascii_case("BASERATE") {
                    continue;
                }
                if let Ok(rate) = value.parse::<u8>() {
                    timer.base_spawn_rate = if rate == 0 { 1 } else { rate };
                    loaded = true;
                }
                continue;
            }
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() < 3 || !parts[0].eq_ignore_ascii_case("OPTION") {
                continue;
            }
            let Ok(user_count) = parts[1].parse::<i32>() else { continue };
            let Ok(delay_loss) = parts[2].parse::<f64>() else { continue };
            if user_count < 0 || !(delay_loss > 0.0) || !delay_loss.is_finite() {
                continue;
            }
            options.push(RespawnTickOption { user_count, delay_loss });
            loaded = true;
        }
        if loaded {
            if !options.is_empty() {
                timer.options = options;
            }
            // 与 C# 一致：只有 BASERATE 时保留默认选项；下次 process 重算间隔。
            timer.last_user_count = -1;
            timer.current_delay = Duration::from_secs(timer.base_spawn_rate as u64 * 60);
        }
        timer
    }

    /// 按在线玩家数计算波次间隔倍率（C# `GetTickSpeed`：取满足条件的选项里最小倍率）。
    fn delay_loss_for(&self, user_count: i32) -> f64 {
        let mut bonus = 1.0f64;
        for option in &self.options {
            if option.user_count <= user_count {
                bonus = bonus.min(option.delay_loss);
            }
        }
        bonus
    }

    pub fn get_tick_speed(&mut self, user_count: i32) {
        if self.last_user_count == user_count {
            return;
        }
        self.last_user_count = user_count;
        let bonus = self.delay_loss_for(user_count);
        let ms = (self.base_spawn_rate as f64 * 60_000.0 * bonus).round().max(0.0) as u64;
        self.current_delay = Duration::from_millis(ms);
    }

    /// 主循环推进（C# `RespawnTimer.Process`）：到达间隔则波次 +1。
    pub fn process(&mut self, now: Instant, user_count: i32) {
        self.get_tick_speed(user_count);
        let due = self.last_tick
            .map(|last| now.duration_since(last) >= self.current_delay)
            .unwrap_or(true);
        if due {
            self.current_tick_counter = self.current_tick_counter.saturating_add(1);
            if self.current_tick_counter >= i64::MAX as u64 {
                self.current_tick_counter = 0;
            }
            self.last_tick = Some(now);
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct GameWorld {
    pub map_file: String,
    /// 是否已按 RESPAWN / NPC 初始化过（空地图也能区分「未构建」和「构建后无怪」）。
    pub built: bool,
    /// 本图刷怪点（按 MapInfo 中有效怪物定义顺序）。
    pub respawns: Vec<RespawnPoint>,
    pub monsters: HashMap<u32, Monster>,
    /// 怪物占位索引：(x, y) → 该格上的怪物数量（允许多只怪同格）。
    /// 每次怪物移动的占位检查由 O(怪物数) 线性扫描降为 O(1)。
    pub occupied_cells: HashMap<(i32, i32), u32>,
    /// 占位索引是否与 `monsters` 同步；直接批量改动 `monsters`（换图、测试注入）后置 false，
    /// 下次 `monster_cell_taken` 或世界 tick 开始时重建。
    pub occupancy_valid: bool,
    pub npcs: HashMap<u32, Npc>,
    pub ground_items: HashMap<u32, GroundItem>,
    pub next_object_id: u32,
}

impl GameWorld {
    /// 从当前 `monsters` 全量重建占位计数（每个世界 tick 开始调用一次，确保与任何直接改动同步）。
    pub fn rebuild_occupancy(&mut self) {
        self.occupied_cells.clear();
        for monster in self.monsters.values() {
            *self.occupied_cells.entry((monster.x, monster.y)).or_insert(0) += 1;
        }
        self.occupancy_valid = true;
    }

    /// 新怪加入 `monsters` 后登记其格子；索引尚未建立时无需处理（首次查询会重建）。
    pub fn occupancy_add(&mut self, x: i32, y: i32) {
        if self.occupancy_valid {
            *self.occupied_cells.entry((x, y)).or_insert(0) += 1;
        }
    }

    /// 怪物从 `monsters` 移除后注销其格子。
    pub fn occupancy_remove(&mut self, x: i32, y: i32) {
        if !self.occupancy_valid {
            return;
        }
        if let Some(count) = self.occupied_cells.get_mut(&(x, y)) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.occupied_cells.remove(&(x, y));
            }
        }
    }

    /// 怪物从 `from` 移动到 `to` 后同步占位索引。
    pub fn occupancy_move(&mut self, from: (i32, i32), to: (i32, i32)) {
        if from != to {
            self.occupancy_remove(from.0, from.1);
            self.occupancy_add(to.0, to.1);
        }
    }

    /// 查询格子是否被至少一只怪物占据（要求索引有效；由调用方保证已重建或维护）。
    pub fn occupancy_contains(&self, x: i32, y: i32) -> bool {
        self.occupied_cells.get(&(x, y)).copied().unwrap_or(0) > 0
    }
}

/// 角色完整属性汇总：职业等级基础属性 + 装备属性 + 临时 Buff，
/// 以及负重、经验上限与背包容量（对应 C# `UserObject.RefreshStats`）。
#[derive(Clone, Copy, Debug, Default)]
pub struct CharacterDerived {
    pub max_hp: i32,
    pub max_mp: i32,
    pub min_ac: i32,
    pub max_ac: i32,
    pub min_mac: i32,
    pub max_mac: i32,
    pub min_dc: i32,
    pub max_dc: i32,
    pub min_mc: i32,
    pub max_mc: i32,
    pub min_sc: i32,
    pub max_sc: i32,
    pub accuracy: i32,
    pub agility: i32,
    pub attack_speed: i32,
    /// 毫秒制攻击间隔：`1400 - (攻击速度*60 + min(370, 等级*14))`，最低 550。
    pub attack_speed_ms: i32,
    pub luck: i32,
    pub crit: i32,
    pub crit_damage: i32,
    pub lifesteal: i32,
    pub magic_resist: i32,
    pub poison_resist: i32,
    pub health_recovery: i32,
    pub spell_recovery: i32,
    pub poison_recovery: i32,
    pub holy: i32,
    pub freezing: i32,
    pub poison_attack: i32,
    /// C# `Stat.TeleportManaPenaltyPercent`：传送类技能（Teleport/Blink/StormEscape）额外蓝耗百分比。
    pub teleport_mana_penalty_percent: i32,
    /// C# `Stat.ManaPenaltyPercent`：全部技能额外蓝耗百分比（如魔法盾/魔力源泉类 Buff）。
    pub mana_penalty_percent: i32,
    /// C# `Stat.DamageReductionPercent`：受击伤害减免百分比（MagicShield / ElementalBarrier）。
    pub damage_reduction_percent: i32,
    /// C# `Stat.MineRatePercent`：挖矿产出几率加成（装备 + Buff 聚合）。
    pub mine_rate_percent: i32,
    /// C# `Stat.ExpRatePercent`：经验加成百分比（经验卷 Buff，C# `GainExp` 消费）。
    pub exp_rate_percent: i32,
    /// C# `Stat.ItemDropRatePercent`：物品掉落几率加成百分比（掉落卷 Buff）。
    pub item_drop_rate_percent: i32,
    /// C# `Stat.SkillGainMultiplier`（107）：技能修炼经验倍率。
    /// 基础 1（`HumanObject.cs:1856`），佩戴 `特殊_技能` 物品置 3（`HumanObject.cs:2012`），
    /// `BuffType.Skill`（行会技能 Buff）的 Buff 值累加（C# `GuildData.cs:145`）。
    pub skill_gain_multiplier: i32,
    pub bag_weight: i32,
    pub wear_weight: i32,
    pub hand_weight: i32,
    pub cur_bag_weight: i32,
    pub cur_wear_weight: i32,
    pub cur_hand_weight: i32,
    pub max_experience: i64,
    pub exp: i64,
    pub bag_slots: u16,
    pub free_slots: u16,
}

/// 角色背包总容量：6 个腰带格 + 80 个背包格（C# `InventoryDialog` 两页 40 格）。
pub const BAG_SLOTS: u16 = 86;
/// 交易栏格子数（C# `UserItem[10]`，客户端 5×2 格）。
pub const TRADE_SLOTS: usize = 10;
/// C# `HumanObject.cs:178-182` 与 `PlayerObject.cs:8405`：快捷栏与背包整理范围。
pub const BELT_SIZE: usize = 6;
pub const POTION_BELT_MINIMUM: usize = 0;
pub const POTION_BELT_MAXIMUM: usize = 4;
pub const AMULET_BELT_MINIMUM: usize = 4;
pub const AMULET_BELT_MAXIMUM: usize = 6;
pub const VISIBLE_BAG_SLOTS: usize = 80;

/// C# `Info.Inventory` 是含空位的定长 `UserItem[86]`，槽位下标即协议格号。
pub type Bag = Vec<Option<CharacterItem>>;

pub fn empty_bag() -> Bag {
    vec![None; BAG_SLOTS as usize]
}

/// 旧存档里紧凑物品列表读入后按原顺序填入槽位，保持存档格式向后兼容。
pub fn bag_from_compact(items: Vec<CharacterItem>) -> Bag {
    let mut bag = empty_bag();
    for (slot, item) in items.into_iter().take(BAG_SLOTS as usize).enumerate() {
        bag[slot] = Some(item);
    }
    bag
}

pub fn bag_items(bag: &Bag) -> impl Iterator<Item = &CharacterItem> {
    bag.iter().flatten()
}

pub fn bag_free_slots(bag: &Bag) -> usize {
    bag.iter().filter(|slot| slot.is_none()).count()
}

/// 从 `start` 起环形查找第一个空格（C# `HumanObject` 找格顺序）。
pub fn bag_first_free(bag: &Bag, start: usize) -> Option<usize> {
    let len = bag.len();
    if len == 0 { return None; }
    let start = start % len;
    (start..len).chain(0..start).find(|&i| bag[i].is_none())
}

pub fn bag_push(bag: &mut Bag, item: CharacterItem, start: usize) -> bool {
    if let Some(slot) = bag_first_free(bag, start) {
        bag[slot] = Some(item);
        true
    } else {
        false
    }
}

pub fn bag_position_by_uid(bag: &Bag, unique_id: u64) -> Option<usize> {
    bag.iter().position(|slot| slot.as_ref().map(|i| i.unique_id == unique_id).unwrap_or(false))
}

pub fn bag_take(bag: &mut Bag, pos: usize) -> Option<CharacterItem> {
    if pos < bag.len() { bag[pos].take() } else { None }
}

/// 消耗堆叠中的一个；返回 false 表示槽位为空。
pub fn bag_consume_one(bag: &mut Bag, pos: usize) -> bool {
    match bag.get_mut(pos).and_then(|slot| slot.as_mut()) {
        Some(item) if item.count > 1 => { item.count -= 1; true }
        Some(_) => { bag[pos] = None; true }
        None => false,
    }
}

/// 严格对应 C# `HumanObject.AddItem`（`HumanObject.cs:1614`）：
/// 可堆叠先按 `ItemInfo` 合并所有已有堆叠，再按物品类型选择快捷栏/背包区空格，
/// 兜底只在背包区（BeltSize..86）查找，绝不再塞进快捷栏。
pub fn bag_add_item(
    bag: &mut Bag,
    mut item: CharacterItem,
    kind: u8,
    effect: u16,
    stack_size: u16,
) -> bool {
    const ITEM_TYPE_AMULET: u8 = 8;
    const ITEM_TYPE_POTION: u8 = 13;
    const ITEM_TYPE_SCROLL: u8 = 17;
    const ITEM_TYPE_SCRIPT: u8 = 21;

    if stack_size > 1 {
        for slot in bag.iter_mut().flatten() {
            if slot.item_index != item.item_index || slot.count >= stack_size {
                continue;
            }
            if item.count + slot.count <= stack_size {
                slot.count += item.count;
                return true;
            }
            item.count -= stack_size - slot.count;
            slot.count = stack_size;
        }
    }

    let is_potion = kind == ITEM_TYPE_POTION
        || kind == ITEM_TYPE_SCROLL
        || (kind == ITEM_TYPE_SCRIPT && effect == 1);
    let start = if is_potion {
        Some(POTION_BELT_MINIMUM..POTION_BELT_MAXIMUM)
    } else if kind == ITEM_TYPE_AMULET {
        Some(AMULET_BELT_MINIMUM..AMULET_BELT_MAXIMUM)
    } else {
        None
    };
    if let Some(range) = start {
        for i in range {
            if bag.get(i).map(|s| s.is_none()).unwrap_or(false) {
                bag[i] = Some(item);
                return true;
            }
        }
    } else {
        for i in BELT_SIZE..bag.len() {
            if bag[i].is_none() {
                bag[i] = Some(item);
                return true;
            }
        }
    }
    for i in BELT_SIZE..bag.len() {
        if bag[i].is_none() {
            bag[i] = Some(item);
            return true;
        }
    }
    false
}

fn calc_stat(level: i32, base: f32, gain: f32) -> i32 {
    if gain == 0.0 { return base as i32; }
    (base + level as f32 / gain) as i32
}

fn calc_health(class_id: u8, level: i32, base: f32, gain: f32, rate: f32) -> i32 {
    if gain == 0.0 { return base as i32; }
    let lv = level as f32;
    let value = if class_id == 0 {
        base + (lv / gain + rate + lv / 20.0) * lv
    } else {
        base + (lv / gain + rate) * lv
    };
    value as i32
}

fn calc_mana(class_id: u8, level: i32, base: f32, gain: f32, rate: f32) -> i32 {
    if gain == 0.0 { return base as i32; }
    let lv = level as f32;
    let value = match class_id {
        1 => base + ((lv / gain + 2.0) * 2.2 * lv) + lv * rate,
        2 => base + lv / gain * 2.2 * lv + lv * rate,
        _ => base + lv * gain + lv * rate,
    };
    value as i32
}

fn calc_weight(level: i32, base: f32, gain: f32) -> i32 {
    if gain == 0.0 { return base as i32; }
    (base + (level as f32 / gain) * level as f32) as i32
}

/// C# `Settings.LoadGoods()`（`Configs/GoodsSystem.ini [Goods]`）的商品转售配置。
#[derive(Clone, Copy, Debug)]
pub struct GoodsConfig {
    pub on: bool,
    pub max_stored: u32,
    pub buy_back_time_minutes: u32,
    pub buy_back_max_stored: u32,
    pub hide_added_stats: bool,
}

impl Default for GoodsConfig {
    fn default() -> Self {
        Self {
            on: true,
            max_stored: 15,
            buy_back_time_minutes: 60,
            buy_back_max_stored: 20,
            hide_added_stats: true,
        }
    }
}

impl GoodsConfig {
    pub fn load(root: &Path) -> Self {
        let mut config = Self::default();
        let Ok(ini) = rustcrystal_common::data::IniConfig::load(
            &root.join("Configs").join("GoodsSystem.ini"),
        ) else {
            return config;
        };
        config.on = ini.bool("Goods", "On", config.on);
        config.max_stored = ini.i32("Goods", "MaxStored", config.max_stored as i32).max(0) as u32;
        config.buy_back_time_minutes = ini.i32("Goods", "BuyBackTime", config.buy_back_time_minutes as i32).max(0) as u32;
        config.buy_back_max_stored = ini.i32("Goods", "BuyBackMaxStored", config.buy_back_max_stored as i32).max(0) as u32;
        config.hide_added_stats = ini.bool("Goods", "HideAddedStats", config.hide_added_stats);
        config
    }
}

/// 玩家运行时技能状态（C# `HumanObject` 的武器技能标记、元素球与精神专注等运行时字段，
/// 不进存档；按会话 id 存放在 `RuntimeState::player_skills`）。
#[derive(Clone, Debug, Default)]
pub struct PlayerSkillState {
    /// C# `HumanObject.FatalSword`。
    pub fatal_sword: bool,
    /// C# `CharacterInfo.Thrusting / HalfMoon / CrossHalfMoon / DoubleSlash`（开关型武器技能）。
    pub thrusting: bool,
    pub half_moon: bool,
    pub cross_half_moon: bool,
    pub double_slash: bool,
    /// C# `HumanObject.Slaying`。
    pub slaying: bool,
    /// C# `HumanObject.TwinDrakeBlade`。
    pub twin_drake_blade: bool,
    /// C# `HumanObject.FlamingSword` / `FlamingSwordTime`。
    pub flaming_sword: bool,
    pub flaming_sword_until_ms: u64,
    /// C# `HumanObject.MPEater` / `MPEaterCount`。
    pub mpeater: bool,
    pub mpeater_count: i32,
    /// C# `HumanObject.Hemorrhage` / `HemorrhageAttackCount`。
    pub hemorrhage: bool,
    pub hemorrhage_count: i32,
    /// C# `HumanObject.CounterAttack` / `CounterAttackTime`。
    pub counter_attack: bool,
    pub counter_attack_until_ms: u64,
    /// C# `HumanObject.ActiveSwiftFeet`。
    pub active_swift_feet: bool,
    /// C# `HumanObject.HasElemental` / `ElementsLevel`。
    pub has_elemental: bool,
    pub elements_level: i32,
    /// C# `CharacterInfo.MentalState`（0 强攻 / 1 精准 / 2 群攻）。
    pub mental_state: u8,
    /// C# `HumanObject.BindingShotCenter`：被束缚射击锁定的中心怪物。
    pub binding_shot_target: Option<u32>,
}

/// 每格矿区状态（C# `MineSpot`，`Server/MirDatabase/MineInfo.cs:53-58`）。
#[derive(Clone, Debug, Default)]
pub struct MineSpot {
    /// 剩余可挖次数（C# `StonesLeft`，耗尽后按 `SpotRegenRate` 分钟再生）。
    pub stones_left: u8,
    /// 上次再生时间（C# `LastRegenTick`，服务器毫秒）。
    pub last_regen_tick: u64,
}

pub struct RuntimeState {
    pub accounts: HashMap<String, Account>,
    pub sessions: HashMap<u64, Session>,
    pub next_session_id: u64,
    pub next_object_id: u32,
    pub next_character_id: i32,
    /// `Setup.ini [Permission] AllowNewAccount`：是否允许在登录界面注册新账号。
    /// 与下面的 `allow_new_account`（Rust 演示用的“首次登录自动建号”）语义不同。
    pub allow_registration: bool,
    /// Rust 演示开关：首次登录不存在的账号时自动建号；原版默认关闭。
    pub allow_new_account: bool,
    pub start_map: String,
    pub start_pos: (i32, i32),
    pub maps_dir: PathBuf,
    /// 巡逻路线目录（`<root>/Envir/Routes`）。
    pub routes_dir: PathBuf,
    pub current_map: String,
    pub grid: Option<Arc<MapGrid>>,
    /// 每张地图的持久世界。`world` 是当前活动地图的镜像，其余地图保存在这里。
    pub worlds: HashMap<String, GameWorld>,
    pub grids: HashMap<String, Arc<MapGrid>>,
    /// 全局单调世界对象 ID（NPC / 怪物 / 地面物品 / 宠物），切图时同步各图 `world.next_object_id`，
    /// 避免脚本跨地图刷怪时不同地图生成相同的 `object_id`（C# `Envir.ObjectID` 全服唯一）。
    pub next_world_object_id: u32,
    pub entities: Arc<GameEntities>,
    pub world: GameWorld,
    /// 在线队伍：每项为队员 session id 列表，首项为队长（对应 C# `GroupMembers`）。
    pub groups: Vec<Vec<u64>>,
    /// 内存行会表（简化版行会系统，重启后重置）。
    pub guilds: Vec<GuildRecord>,
    /// 攻城状态（来自真实 `Envir/ConquestInfoList.txt`，重启后重置为初始完好状态）。
    pub conquests: Vec<ConquestState>,
    /// 种子化随机数状态（xorshift64）。
    pub rng: u64,
    /// 按会话 id 存放的玩家运行时技能状态（武器技能标记/元素球/精神专注等）。
    pub player_skills: HashMap<u64, PlayerSkillState>,
    pub next_item_unique_id: u64,
    pub next_mail_id: u64,
    /// 各等级升级所需经验（`Configs/ExpList.ini` 的 `[Exp] LevelN`，索引 N-1）。
    pub exp_table: Vec<i64>,
    /// 全局刷怪波次计时器（C# `Envir.RespawnTick`，配置见 `Envir/SpawnTick.txt`）。
    pub respawn_tick: RespawnTimer,
    /// SAVETIME 刷怪进度的存档路径（`Configs/RespawnSaves.txt`）。
    pub respawn_saves_path: PathBuf,
    /// 启动时读入的 SAVETIME 刷怪进度，键为 (地图文件名, 刷怪编号)。
    pub respawn_saves: HashMap<(String, i32), RespawnSaveEntry>,
    /// NPC 商店买回（原版 `NPCObject.BuyBack[玩家]`，这里按 NPC + session 暂存，重启清空）。
    pub npc_buyback: HashMap<(u32, u64), Vec<CharacterItem>>,
    /// NPC 二手商品（原版 `NPCObject.UsedGoods`：买回过期后转入并按 NPC 全局共享）。
    pub npc_used_goods: HashMap<u32, Vec<CharacterItem>>,
    /// 下次 `NPCObject.ProcessGoods` 结算时刻（`RuntimeState.time_ms`）。
    pub next_goods_process_ms: u64,
    /// C# `Configs/GoodsSystem.ini [Goods]` 商品转售配置。
    pub goods_config: GoodsConfig,
    /// 怪物稀有度配置（`Configs/MonsterRarity.ini`）。
    pub monster_rarity: MonsterRarity,
    /// 刷怪数量倍率（C# `Envir.SpawnMultiplier`，`Setup.ini [Game] SpawnMultiplier`）。
    pub spawn_multiplier: i32,
    /// 行会战列表（C# `Envir.GuildsAtWar` / `GuildAtWar`）：双方为 `RuntimeState.guilds` 下标，
    /// `until_ms` 为结束时刻（C# `Guild_WarTime` 分钟，默认 180）。
    pub guild_wars: Vec<GuildWarState>,
    /// 地图元数据（`Envir/MapInfo.txt`），提供安全区与 `NoFight` 判定。
    pub maps: Vec<MapInfoEntry>,
    /// 服务端逻辑时钟（毫秒，C# `Envir.Time`），每 world tick 递增 250ms。
    pub time_ms: u64,
    /// PK / 死亡掉落 / 红名监狱配置（C# `Setup.ini`）。
    pub pk_config: PkConfig,
    /// GM 聊天认证密码（`Configs/Setup.ini [General] GMPassword`；留空表示禁用 `@LOGIN`）。
    pub gm_password: String,
    /// 服务端提示文案（`Localization/<Language>.json` 的 `Text`，对应 C# `GameLanguage.ServerTextMap`）。
    pub localization: HashMap<String, String>,
    /// 延时魔法结算队列（C# 各角色 `ActionList` 中的 `DelayedType.Magic`）。
    pub pending_magic: Vec<PendingMagic>,
    /// 已选好落点、等待世界 tick 结束后执行的传送（Teleport 用）。
    pub pending_teleports: Vec<PendingTeleport>,
    /// 行动/施法锁定期间排队的施法请求（C# `MirConnection._retryList`）。
    pub retry_casts: Vec<RetryCast>,
    /// 地面持续法术对象（C# `Map.Spells` / `SpellObject`），按施法地图结算。
    pub spell_objects: Vec<SpellObject>,
    /// 矿区产出配置（C# `Settings.MineSetList`，`MineSet` 下标 = 编号-1）。
    pub mine_sets: Vec<rustcrystal_common::data::MineSet>,
    /// 每格矿区状态（C# `Map.Mine[x,y]` 的 `MineSpot`）：剩余可挖次数与再生时间。
    /// 键为 `(地图文件名, x, y)`，首次挖矿时惰性创建。
    pub mine_spots: std::collections::HashMap<(String, i32, i32), MineSpot>,
    /// 地面法术对象 ID 计数器（C# `MapObject.ObjectID` 分配中的法术段）。
    pub next_spell_object_id: u32,
    /// 进入地图的对象顺序号计数器（C# `Cell.Objects` 追加序）。
    pub next_enter_seq: u64,
    /// `Setup.ini [Items]` 的判定权重（C# `Settings.*`）。
    pub magic_resist_weight: i32,
    pub critical_rate_weight: i32,
    pub critical_damage_weight: i32,
    pub max_luck: i32,
    /// 账号/刷怪进度的后台顺序写入器；`save_account*()` 只投递增量快照，不阻塞游戏线程。
    persistence: PersistWorker,
    /// 自上次生成增量快照以来修改过、等待写入的账号名。
    dirty_accounts: HashSet<String>,
    /// 刷怪进度是否有未写入的修改。
    dirty_respawns: bool,
    /// 登录 / GM 认证失败限流：key（如 `login:<账号小写>`、`gm:<session_id>`）→ (连续失败次数, 最近失败时间)。
    auth_failures: HashMap<String, (u32, Instant)>,
}

impl RuntimeState {
    /// 测试与无界面调用使用；服务端 GUI 走 [`RuntimeState::new_with_reporter`] 注入错误上报。
    #[allow(dead_code)]
    pub fn new(root: &Path, accounts_path: PathBuf, allow_new_account: bool) -> Self {
        Self::new_with_reporter(root, accounts_path, allow_new_account, None)
    }

    /// 允许注入持久化错误上报回调的构造；服务端 GUI 用它把写盘失败显示到界面日志。
    pub fn new_with_reporter(
        root: &Path,
        accounts_path: PathBuf,
        allow_new_account: bool,
        reporter: Option<crate::persistence::ErrorReporter>,
    ) -> Self {
        let accounts = load_accounts(&accounts_path);
        let next_item_unique_id = load_max_item_id(&accounts) + 1;
        let next_mail_id = accounts.values()
            .flat_map(|a| a.mails.iter().map(|m| m.mail_id))
            .max()
            .unwrap_or(0) + 1;
        let next_character_id = accounts.values()
            .flat_map(|a| a.characters.iter().map(|c| c.index))
            .max()
            .unwrap_or(0) + 1;
        let exp_table = Self::exp_table_from_ini(&root.join("Configs").join("ExpList.ini"));
        let respawn_saves_path = root.join("Configs").join("RespawnSaves.txt");
        let respawn_saves = load_respawn_saves(&respawn_saves_path);
        let item_settings = rustcrystal_common::data::IniConfig::load(
            &root.join("Configs").join("Setup.ini"),
        ).unwrap_or_default();
        let allow_registration = item_settings.bool("Permission", "AllowNewAccount", true);
        let persistence = match reporter {
            Some(reporter) => PersistWorker::spawn_with_reporter(
                accounts_path.clone(), respawn_saves_path.clone(), reporter,
            ),
            None => PersistWorker::spawn(accounts_path.clone(), respawn_saves_path.clone()),
        };
        let entities = Arc::new(load_game_entities(root).unwrap_or_default());
        let conquests = load_conquests(root, &entities);
        Self {
            accounts,
            sessions: HashMap::new(),
            next_session_id: 1,
            next_object_id: 1,
            next_character_id,
            allow_registration,
            allow_new_account,
            start_map: "0".to_string(),
            start_pos: (288, 616),
            maps_dir: root.join("Maps"),
            routes_dir: root.join("Envir").join("Routes"),
            current_map: "0".to_string(),
            grid: None,
            worlds: HashMap::new(),
            grids: HashMap::new(),
            next_world_object_id: crate::world::WORLD_OBJECT_BASE,
            entities,
            world: GameWorld::default(),
            groups: Vec::new(),
            guilds: Vec::new(),
            guild_wars: Vec::new(),
            conquests,
            npc_buyback: HashMap::new(),
            npc_used_goods: HashMap::new(),
            next_goods_process_ms: 0,
            goods_config: GoodsConfig::load(root),
            rng: 0x9E3779B97F4A7C15,
            next_item_unique_id,
            next_mail_id,
            exp_table,
            respawn_tick: RespawnTimer::load(root),
            respawn_saves_path,
            respawn_saves,
            monster_rarity: MonsterRarity::load(root),
            spawn_multiplier: crate::rarity::load_spawn_multiplier(root),
            maps: Vec::new(),
            time_ms: 0,
            pk_config: PkConfig::load(root),
            gm_password: item_settings.get("General", "GMPassword")
                .unwrap_or_default().trim().to_string(),
            localization: rustcrystal_common::data::load_localization(root),
            pending_magic: Vec::new(),
            pending_teleports: Vec::new(),
            retry_casts: Vec::new(),
            spell_objects: Vec::new(),
            mine_sets: rustcrystal_common::data::load_mine_sets(root),
            mine_spots: std::collections::HashMap::new(),
            next_spell_object_id: 0x4000_0000,
            next_enter_seq: 1,
            player_skills: HashMap::new(),
            magic_resist_weight: item_settings.i32("Items", "MagicResistWeight", 10).max(1),
            critical_rate_weight: item_settings.i32("Items", "CriticalRateWeight", 5).max(0),
            critical_damage_weight: item_settings.i32("Items", "CriticalDamageWeight", 50).max(1),
            max_luck: item_settings.i32("Items", "MaxLuck", 10).max(1),
            persistence,
            dirty_accounts: HashSet::new(),
            dirty_respawns: false,
            auth_failures: HashMap::new(),
        }
    }

    /// 对应认证 key 是否处于失败锁定窗口内。
    pub fn auth_throttled(&self, key: &str) -> bool {
        self.auth_failures
            .get(key)
            .map(|(failures, last)| *failures >= AUTH_MAX_FAILURES && last.elapsed() < AUTH_LOCKOUT)
            .unwrap_or(false)
    }

    /// 记录一次认证失败；超过时间窗口会重新计数，表大小有上限避免内存被随机账号名放大。
    pub fn record_auth_failure(&mut self, key: &str) {
        let now = Instant::now();
        if !self.auth_failures.contains_key(key)
            && self.auth_failures.len() >= AUTH_FAILURE_KEYS_LIMIT
        {
            self.auth_failures
                .retain(|_, (_, last)| last.elapsed() <= AUTH_FAILURE_WINDOW);
            if self.auth_failures.len() >= AUTH_FAILURE_KEYS_LIMIT {
                return;
            }
        }
        let entry = self
            .auth_failures
            .entry(key.to_string())
            .or_insert((0, now));
        if now.duration_since(entry.1) > AUTH_FAILURE_WINDOW {
            *entry = (0, now);
        }
        entry.0 = entry.0.saturating_add(1);
        entry.1 = now;
    }

    /// 认证成功后清除该 key 的失败记录。
    pub fn clear_auth_failure(&mut self, key: &str) {
        self.auth_failures.remove(key);
    }

    /// 取服务端提示文案（C# `GameLanguage.ServerTextMap.GetLocalization`）：优先用
    /// `Localization/<Language>.json` 的真实中文文案，缺失时回退为键名。
    pub fn text(&self, key: &str) -> String {
        self.localization.get(key).cloned().unwrap_or_else(|| key.to_string())
    }

    /// 读取 `Configs/ExpList.ini` 的 `[Exp] Level1..Level500`，缺失时沿用上一级数值
    /// （与 C# `Settings.LoadEXP` 一致）。
    fn exp_table_from_ini(path: &Path) -> Vec<i64> {
        let Ok(config) = rustcrystal_common::data::IniConfig::load(path) else {
            return Vec::new();
        };
        let mut list = Vec::new();
        let mut previous = 100i64;
        for level in 1..=500 {
            let value = config.get("Exp", &format!("Level{level}"))
                .and_then(|v| v.trim().parse::<i64>().ok())
                .unwrap_or(previous);
            previous = value;
            list.push(value);
        }
        list
    }

    pub fn next_item_id(&mut self) -> u64 {
        let id = self.next_item_unique_id;
        self.next_item_unique_id = self.next_item_unique_id.saturating_add(1);
        id
    }

    /// 分配进入地图的顺序号（C# `Cell.Objects` 追加序）。
    pub fn alloc_enter_seq(&mut self) -> u64 {
        let seq = self.next_enter_seq;
        self.next_enter_seq = self.next_enter_seq.saturating_add(1);
        seq
    }

    /// 角色所在地图（会话与角色数据都在锁内时调用）。
    pub fn character_map(&self, session_id: u64) -> Option<String> {
        let session = self.sessions.get(&session_id)?;
        let account = session.account.as_ref()?;
        self.accounts.get(account)?
            .characters.iter()
            .find(|c| Some(c.index) == session.char_index)
            .map(|c| c.map.clone())
    }

    /// 当前有在线玩家的地图列表。AI 与刷怪循环只处理这些地图
    /// （对应 C# `MonsterObject.Process` 对无玩家地图直接短路）。
    pub fn active_maps(&self) -> Vec<String> {
        let mut maps: Vec<String> = self.sessions.values()
            .filter(|s| s.stage == Stage::Game)
            .filter_map(|s| self.character_map(s.id))
            .collect();
        maps.sort();
        maps.dedup();
        maps
    }

    /// 把另一张地图的世界切换到活动位置；当前地图的改动会先存回 worlds。
    pub fn activate_world(&mut self, map: &str) {
        if self.current_map == map {
            return;
        }
        let previous = std::mem::take(&mut self.world);
        self.worlds.insert(self.current_map.clone(), previous);
        self.world = self.worlds.remove(map).unwrap_or_default();
        self.world.map_file = map.to_string();
        self.current_map = map.to_string();
        let grid = self.grids.get(map).cloned().or_else(|| {
            load_map_grid(&self.maps_dir, map).ok().map(Arc::new)
        });
        self.grid = grid;
        // 跨地图对象 ID 全服单调：目标地图的分配起点必须不低于已发出的任何 ID。
        let next_id = self.next_world_object_id.max(self.world.next_object_id);
        self.world.next_object_id = next_id;
        self.next_world_object_id = next_id;
    }

    /// 取得指定地图的 grid，不存在时从 Maps 目录读取并缓存。
    pub fn grid_for_map(&mut self, map: &str) -> Option<Arc<MapGrid>> {
        if let Some(grid) = self.grids.get(map) {
            return Some(grid.clone());
        }
        let grid = Arc::new(load_map_grid(&self.maps_dir, map).ok()?);
        self.grids.insert(map.to_string(), grid.clone());
        Some(grid)
    }

    /// 用物品模板创建实例；找不到模板时返回 None。
    pub fn make_item(&mut self, item_index: i32, count: u16) -> Option<CharacterItem> {
        let (stack_size, durability, need_identify) = {
            let info = self.entities.items.get(&item_index)?;
            (info.stack_size.max(1), info.durability, info.need_identify)
        };
        let id = self.next_item_id();
        Some(CharacterItem {
            unique_id: id,
            item_index,
            count: count.max(1).min(stack_size),
            current_dura: durability,
            max_dura: durability,
            identified: !need_identify,
            ..Default::default()
        })
    }

    /// 新角色的初始背包/装备/技能（对应 Crystal 的新人物品发放的纵切版本）。
    pub fn starter_loadout(&mut self, class_id: u8, gender: u8) -> (Bag, Vec<Option<CharacterItem>>, Vec<CharacterMagic>, u32) {
        let mut inventory = empty_bag();
        // 通用消耗品：金创药(小) 658、魔法药(小) 659，优先放快捷栏。
        for index in [658, 659] {
            if let Some(item) = self.make_item(index, 5) {
                bag_push(&mut inventory, item, POTION_BELT_MINIMUM);
            }
        }
        // 按职业给一件初始武器和对应技能（战法道 木剑 221，刺客 铁刀 281，弓手 木弓 298）。
        let (weapon, spells): (i32, &[u8]) = match class_id {
            1 => (222, &[31, 32]),            // 法师：匕首、火球术、抗拒火环
            2 => (222, &[61, 62]),            // 道士：匕首、治愈术、灵魂火符
            3 => (281, &[121, 122]),          // 刺客：铁刀、集中、直刺
            4 => (298, &[121, 122]),          // 弓手：木弓、集中、直刺
            _ => (221, &[1, 2]),              // 战士：木剑、基础剑术、攻杀剑术
        };
        let mut equipment = vec![None; 14];
        if let Some(item) = self.make_item(weapon, 1) {
            equipment[0] = Some(item);
        }
        // 初始布衣（外观 1）：男 317 / 女 318，直接穿在衣服槽，进图纸娃娃即有衣服。
        let armour = if gender == 1 { 318 } else { 317 };
        if let Some(item) = self.make_item(armour, 1) {
            equipment[1] = Some(item);
        }
        let magics = spells.iter().enumerate().map(|(i, &spell)| CharacterMagic {
            spell, level: 1, experience: 0, key: (i + 1) as u8, cast_time_ms: 0,
        }).collect();
        (inventory, equipment, magics, 5000)
    }

    /// 角色当前完整属性：职业等级基础 + 装备属性 + 临时 Buff + 负重/经验/容量。
    pub fn derived_stats(&self, character: &Character) -> CharacterDerived {
        let lv = character.level.max(1) as i32;
        let class_id = character.class_id.min(4);

        // 各职业 CoreStats（C# `BaseStats` 构造）：HP/MP/负重/腕力/穿戴负重与基础战斗属性。
        let (base_hp, base_mp) = match class_id {
            1 => (calc_health(class_id, lv, 14.0, 15.0, 1.8), calc_mana(class_id, lv, 13.0, 5.0, 0.0)),
            2 => (calc_health(class_id, lv, 14.0, 6.0, 2.5), calc_mana(class_id, lv, 13.0, 8.0, 0.0)),
            3 => (calc_health(class_id, lv, 14.0, 4.0, 3.25), calc_mana(class_id, lv, 11.0, 5.0, 0.0)),
            4 => (calc_health(class_id, lv, 14.0, 4.0, 3.25), calc_mana(class_id, lv, 11.0, 4.0, 0.0)),
            _ => (calc_health(0, lv, 14.0, 4.0, 4.5), calc_mana(0, lv, 11.0, 3.5, 0.0)),
        };
        let (bag_w, wear_w, hand_w) = match class_id {
            1 => (calc_weight(lv, 50.0, 5.0), calc_weight(lv, 15.0, 100.0), calc_weight(lv, 12.0, 90.0)),
            2 => (calc_weight(lv, 50.0, 4.0), calc_weight(lv, 15.0, 50.0), calc_weight(lv, 12.0, 42.0)),
            3 => (calc_weight(lv, 50.0, 3.5), calc_weight(lv, 15.0, 33.0), calc_weight(lv, 12.0, 30.0)),
            4 => (calc_weight(lv, 50.0, 4.0), calc_weight(lv, 15.0, 33.0), calc_weight(lv, 12.0, 30.0)),
            _ => (calc_weight(lv, 50.0, 3.0), calc_weight(lv, 15.0, 20.0), calc_weight(lv, 12.0, 13.0)),
        };
        let (accuracy, agility, min_ac, max_ac, min_mac, max_mac,
             min_dc, max_dc, min_mc, max_mc, min_sc, max_sc) = match class_id {
            0 => {
                let dc = calc_stat(lv, 0.0, 5.0);
                (5, 15, 0, calc_stat(lv, 0.0, 7.0), 0, 0, dc, dc, 0, 0, 0, 0)
            }
            1 => {
                let v = calc_stat(lv, 0.0, 7.0);
                (5, 15, 0, 0, 0, 0, v, v, v, v, 0, 0)
            }
            2 => {
                let v = calc_stat(lv, 0.0, 7.0);
                (5, 18, 0, 0, calc_stat(lv, 0.0, 12.0), calc_stat(lv, 0.0, 6.0),
                 v, v, 0, 0, v, v)
            }
            3 => {
                let v = calc_stat(lv, 0.0, 8.0);
                (5, 20, 0, 0, 0, 0, v, v, 0, 0, 0, 0)
            }
            _ => {
                let v = calc_stat(lv, 0.0, 8.0);
                (8, 15, 0, 0, 0, 0, v, v, v, v, 0, 0)
            }
        };

        let mut d = CharacterDerived {
            max_hp: base_hp,
            max_mp: base_mp,
            min_ac, max_ac, min_mac, max_mac,
            min_dc, max_dc, min_mc, max_mc, min_sc, max_sc,
            accuracy, agility,
            attack_speed: 0, attack_speed_ms: 1400,
            luck: 0, crit: 0, crit_damage: 0, lifesteal: 0,
            magic_resist: 0, poison_resist: 0,
            health_recovery: 0, spell_recovery: 0, poison_recovery: 0,
            holy: 0, freezing: 0, poison_attack: 0,
            teleport_mana_penalty_percent: 0, mana_penalty_percent: 0,
            damage_reduction_percent: 0, mine_rate_percent: 0,
            exp_rate_percent: 0, item_drop_rate_percent: 0,
            skill_gain_multiplier: 1,
            bag_weight: bag_w, wear_weight: wear_w, hand_weight: hand_w,
            cur_bag_weight: 0, cur_wear_weight: 0, cur_hand_weight: 0,
            max_experience: 0, exp: character.exp,
            bag_slots: BAG_SLOTS, free_slots: 0,
        };
        let (mut hp_pct, mut mp_pct, mut ac_pct, mut mac_pct) = (0, 0, 0, 0);
        let (mut dc_pct, mut mc_pct, mut sc_pct, mut as_pct) = (0, 0, 0, 0);
        let mut damage_reduction_percent = 0;
        let mut mana_penalty_percent = 0;
        let mut teleport_mana_penalty_percent = 0;

        for item in bag_items(&character.inventory) {
            if let Some(info) = self.entities.items.get(&item.item_index) {
                let weight = if info.stack_size > 1 {
                    info.weight as i32 * item.count.max(1) as i32
                } else {
                    info.weight as i32
                };
                d.cur_bag_weight += weight;
            }
        }
        for (slot, entry) in character.equipment.iter().enumerate() {
            let Some(item) = entry else { continue };
            let Some(info) = self.entities.items.get(&item.item_index) else { continue };
            // 武器(1)/火把(12) 计腕力，其余计穿戴负重（与 C# RefreshEquipmentStats 一致）。
            if info.kind == 1 || info.kind == 12 {
                d.cur_hand_weight += info.weight as i32;
            } else if slot < 14 {
                d.cur_wear_weight += info.weight as i32;
            }
            if item.current_dura == 0 && info.durability > 0 {
                continue;
            }
            d.max_hp += info.hp;
            d.max_mp += info.mp;
            d.min_ac += info.min_ac; d.max_ac += info.max_ac;
            d.min_mac += info.min_mac; d.max_mac += info.max_mac;
            d.min_dc += info.min_dc; d.max_dc += info.max_dc;
            d.min_mc += info.min_mc; d.max_mc += info.max_mc;
            d.min_sc += info.min_sc; d.max_sc += info.max_sc;
            d.accuracy += info.accuracy;
            d.agility += info.agility;
            d.attack_speed += info.attack_speed;
            d.luck += info.luck;
            d.bag_weight += info.bag_weight;
            d.hand_weight += info.hand_weight;
            d.wear_weight += info.wear_weight;
            d.holy += info.holy;
            d.freezing += info.freezing;
            d.poison_attack += info.poison_attack;
            d.magic_resist += info.magic_resist;
            d.poison_resist += info.poison_resist;
            d.health_recovery += info.health_recovery;
            d.spell_recovery += info.spell_recovery;
            d.poison_recovery += info.poison_recovery;
            d.crit += info.crit_rate;
            d.crit_damage += info.crit_damage;
            d.lifesteal += info.hp_steal;
            d.mine_rate_percent += info.mine_rate_percent;
            // C# `HumanObject.cs:2012`：佩戴 `SpecialItemMode.Skill` 物品直接置 3（非累加）。
            if info.special_item_mode & rustcrystal_common::data::special_item_mode::SKILL != 0 {
                d.skill_gain_multiplier = 3;
            }
            // C# `Stats.Add(temp.AddedStats)`：物品实例附加属性（祝福油/诅咒只写 Luck）。
            d.luck += item.added_stat(rustcrystal_common::data::stat::LUCK);
            hp_pct += info.hp_rate_percent;
            mp_pct += info.mp_rate_percent;
            ac_pct += info.ac_rate_percent;
            mac_pct += info.mac_rate_percent;
            dc_pct += info.dc_rate_percent;
            mc_pct += info.mc_rate_percent;
            sc_pct += info.sc_rate_percent;
            as_pct += info.attack_speed_rate_percent;
        }

        // C# `HumanObject.RefreshSkills:2339`：技能等级带来的固定属性加成（在装备之后、Buff 之前）。
        const SPIRIT_SWORD_LV_PLUS: [i32; 4] = [0, 3, 5, 8];
        const SLAYING_LV_PLUS: [i32; 4] = [5, 6, 7, 8];
        for magic in &character.magics {
            let level = (magic.level as usize).min(3);
            match magic.spell {
                1 => d.accuracy += magic.level as i32 * 3, // Fencing
                2 => {
                    // Slaying
                    d.accuracy += magic.level as i32;
                    d.max_dc += SLAYING_LV_PLUS[level];
                }
                62 => d.accuracy += SPIRIT_SWORD_LV_PLUS[level], // SpiritSword
                _ => {}
            }
        }

        // 临时 Buff 属性（C# `HumanObject.RefreshBuffs:2366-2395`）：`Stats.Add(buff.Stats)`，
        // `Paused` 的 Buff 不参与；百分比键累加到下面统一结算。
        for buff in character.buffs.iter().filter(|b| !b.paused) {
            for (key, value) in &buff.stats {
                let value = *value;
                if value == 0 {
                    continue;
                }
                match *key {
                    stat::MIN_AC => d.min_ac += value,
                    stat::MAX_AC => d.max_ac += value,
                    stat::MIN_MAC => d.min_mac += value,
                    stat::MAX_MAC => d.max_mac += value,
                    stat::MIN_DC => d.min_dc += value,
                    stat::MAX_DC => d.max_dc += value,
                    stat::MIN_MC => d.min_mc += value,
                    stat::MAX_MC => d.max_mc += value,
                    stat::MIN_SC => d.min_sc += value,
                    stat::MAX_SC => d.max_sc += value,
                    stat::ACCURACY => d.accuracy += value,
                    stat::AGILITY => d.agility += value,
                    stat::HP => d.max_hp += value,
                    stat::MP => d.max_mp += value,
                    stat::ATTACK_SPEED => d.attack_speed += value,
                    stat::LUCK => d.luck += value,
                    stat::BAG_WEIGHT => d.bag_weight += value,
                    stat::HAND_WEIGHT => d.hand_weight += value,
                    stat::WEAR_WEIGHT => d.wear_weight += value,
                    stat::HOLY => d.holy += value,
                    stat::FREEZING => d.freezing += value,
                    stat::POISON_ATTACK => d.poison_attack += value,
                    stat::MAGIC_RESIST => d.magic_resist += value,
                    stat::POISON_RESIST => d.poison_resist += value,
                    stat::HEALTH_RECOVERY => d.health_recovery += value,
                    stat::SPELL_RECOVERY => d.spell_recovery += value,
                    stat::POISON_RECOVERY => d.poison_recovery += value,
                    stat::CRITICAL_RATE => d.crit += value,
                    stat::CRITICAL_DAMAGE => d.crit_damage += value,
                    stat::MAX_AC_RATE_PERCENT => ac_pct += value,
                    stat::MAX_MAC_RATE_PERCENT => mac_pct += value,
                    stat::MAX_DC_RATE_PERCENT => dc_pct += value,
                    stat::MAX_MC_RATE_PERCENT => mc_pct += value,
                    stat::MAX_SC_RATE_PERCENT => sc_pct += value,
                    stat::ATTACK_SPEED_RATE_PERCENT => as_pct += value,
                    stat::HP_RATE_PERCENT => hp_pct += value,
                    stat::MP_RATE_PERCENT => mp_pct += value,
                    stat::DAMAGE_REDUCTION_PERCENT => damage_reduction_percent += value,
                    stat::MINE_RATE_PERCENT => d.mine_rate_percent += value,
                    stat::EXP_RATE_PERCENT => d.exp_rate_percent += value,
                    stat::SKILL_GAIN_MULTIPLIER => d.skill_gain_multiplier += value,
                    stat::ITEM_DROP_RATE_PERCENT => d.item_drop_rate_percent += value,
                    stat::MANA_PENALTY_PERCENT => mana_penalty_percent += value,
                    stat::TELEPORT_MANA_PENALTY_PERCENT => {
                        teleport_mana_penalty_percent += value;
                    }
                    // 其余键（掉落/经验/能量盾等）由调用方按状态读取，暂未接入。
                    _ => {}
                }
            }
        }
        d.damage_reduction_percent = damage_reduction_percent;
        d.mana_penalty_percent = mana_penalty_percent;
        d.teleport_mana_penalty_percent = teleport_mana_penalty_percent;

        // 百分比加成（C# RefreshStats 尾部）。
        d.max_hp += d.max_hp * hp_pct / 100;
        d.max_mp += d.max_mp * mp_pct / 100;
        d.max_ac += d.max_ac * ac_pct / 100;
        d.max_mac += d.max_mac * mac_pct / 100;
        d.max_dc += d.max_dc * dc_pct / 100;
        d.max_mc += d.max_mc * mc_pct / 100;
        d.max_sc += d.max_sc * sc_pct / 100;
        d.attack_speed += d.attack_speed * as_pct / 100;

        // C# `RefreshStatCaps` 的属性上限。
        d.magic_resist = d.magic_resist.min(2);
        d.poison_resist = d.poison_resist.min(6);
        d.crit = d.crit.min(18);
        d.crit_damage = d.crit_damage.min(10);
        d.freezing = d.freezing.min(6);
        d.poison_attack = d.poison_attack.min(6);
        d.health_recovery = d.health_recovery.min(8);
        d.spell_recovery = d.spell_recovery.min(8);
        d.poison_recovery = d.poison_recovery.min(6);

        d.max_hp = d.max_hp.max(1);
        d.max_mp = d.max_mp.max(1);
        d.attack_speed_ms = 1400 - ((d.attack_speed * 60) + (lv * 14).min(370));
        d.attack_speed_ms = d.attack_speed_ms.max(550);

        d.max_experience = self.exp_table
            .get((character.level.max(1) as usize) - 1)
            .copied()
            .filter(|v| *v > 0)
            .unwrap_or(100);
        let used = (BAG_SLOTS as usize).saturating_sub(bag_free_slots(&character.inventory)) as u16;
        d.free_slots = BAG_SLOTS.saturating_sub(used);
        d
    }

    /// 穿戴校验，判定顺序对齐 C# `HumanObject.CanEquipItem:7947`：
    /// 槽位类型 → 性别 → 职业 → RequiredType → 腕力/穿戴负重。
    pub fn equip_block_reason(
        &self,
        character: &Character,
        info: &rustcrystal_common::data::ItemInfo,
        slot: usize,
        weight: i32,
    ) -> Option<String> {
        let slot_ok = match slot {
            0 => info.kind == 1,
            1 => info.kind == 2,
            2 => info.kind == 4,
            3 => info.kind == 12,
            4 => info.kind == 5,
            5 => info.kind == 6,
            6 => info.kind == 6 || info.kind == 8,
            7 | 8 => info.kind == 7,
            9 => info.kind == 8,
            10 => info.kind == 9,
            11 => info.kind == 10,
            12 => info.kind == 11,
            13 => info.kind == 19,
            _ => false,
        };
        if !slot_ok {
            return Some("装备位置不匹配".into());
        }
        if !info.gender_allowed(character.gender) {
            return Some(if character.gender == 1 { "女性角色不能穿戴该物品".into() } else { "男性角色不能穿戴该物品".into() });
        }
        if !info.class_allowed(character.class_id) {
            return Some("当前职业不能使用该物品".into());
        }
        let d = self.derived_stats(character);
        // C# `HumanObject.CanEquipItem:8094..8101`：武器/火把按腕力，其余按穿戴负重，
        // 差值需扣除当前槽位原装备重量。
        let weight_error = || -> Option<String> {
            let equipped_weight = character.equipment.get(slot)
                .and_then(|e| e.as_ref())
                .and_then(|it| self.entities.items.get(&it.item_index))
                .map(|i| i.weight as i32)
                .unwrap_or(0);
            let delta = weight - equipped_weight;
            if info.kind == 1 || info.kind == 12 {
                let need = delta + d.cur_hand_weight;
                if need > d.hand_weight {
                    return Some(format!("腕力不足（需要 {need}，上限 {}）", d.hand_weight));
                }
            } else {
                let need = delta + d.cur_wear_weight;
                if need > d.wear_weight {
                    return Some(format!("负重不足（需要 {need}，上限 {}）", d.wear_weight));
                }
            }
            None
        };
        let (current, label) = match info.required_type {
            0 => return if (character.level as i32) < info.required_level {
                Some(format!("等级不足，需要 {} 级", info.required_level))
            } else { weight_error() },
            1 => (d.max_ac, "防御力不足"),
            2 => (d.max_mac, "魔防不足"),
            3 => (d.max_dc, "攻击力不足"),
            4 => (d.max_mc, "魔法力不足"),
            5 => (d.max_sc, "道术不足"),
            6 => return if (character.level as i32) > info.required_level {
                Some(format!("等级超过上限 {} 级", info.required_level))
            } else { weight_error() },
            7 => (d.min_ac, "基础防御不足"),
            8 => (d.min_mac, "基础魔防不足"),
            9 => (d.min_dc, "基础攻击不足"),
            10 => (d.min_mc, "基础魔法不足"),
            11 => (d.min_sc, "基础道术不足"),
            _ => return weight_error(),
        };
        if current < info.required_level {
            Some(format!("{label}，需要 {}", info.required_level))
        } else {
            weight_error()
        }
    }

    /// 确定性伪随机，避免引入额外依赖，也方便测试复现。
    pub fn rand(&mut self) -> u32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        (x >> 16) as u32
    }

    pub fn rand_between(&mut self, min: i32, max: i32) -> i32 {
        if max <= min { return min; }
        min + (self.rand() as i32 % (max - min + 1))
    }

    pub fn monster_cell_taken(&mut self, x: i32, y: i32) -> bool {
        if !self.world.occupancy_valid {
            self.world.rebuild_occupancy();
        }
        self.world.occupancy_contains(x, y)
    }

    /// 当前真正进入游戏世界的角色，供控制台「在线玩家」页显示。
    pub fn online_player_views(&self) -> Vec<OnlinePlayerView> {
        let mut views: Vec<OnlinePlayerView> = self
            .sessions
            .values()
            .filter(|s| s.stage == Stage::Game)
            .filter_map(|session| {
                let account = session.account.as_ref()?;
                let character = self.accounts.get(account)?.characters.iter()
                    .find(|c| Some(c.index) == session.char_index)?;
                let map = self.maps.iter()
                    .find(|m| m.file == character.map)
                    .map(|m| {
                        if m.title.trim().is_empty() { m.file.clone() } else { m.title.clone() }
                    })
                    .unwrap_or_else(|| character.map.clone());
                Some(OnlinePlayerView {
                    index: character.index,
                    name: character.name.clone(),
                    level: character.level,
                    class_id: character.class_id,
                    gender: character.gender,
                    map,
                })
            })
            .collect();
        views.sort_by(|a, b| a.index.cmp(&b.index).then_with(|| a.name.cmp(&b.name)));
        views
    }

    /// 行会列表，供控制台「行会」页显示；攻城列显示该行会当前占领的城池名。
    pub fn guild_views(&self) -> Vec<GuildView> {
        self.guilds
            .iter()
            .enumerate()
            .map(|(index, guild)| {
                let leader = guild
                    .members
                    .iter()
                    .find(|m| m.rank == 0)
                    .or_else(|| guild.members.first())
                    .map(|m| m.name.clone())
                    .unwrap_or_else(|| "-".to_string());
                let sieges = self
                    .conquests
                    .iter()
                    .filter(|c| c.owner_guild == Some(index))
                    .map(|c| c.info.name.clone())
                    .collect::<Vec<_>>()
                    .join("、");
                GuildView {
                    index,
                    name: guild.name.clone(),
                    leader,
                    members: guild.members.len(),
                    level: guild.level,
                    gold: guild.gold,
                    sieges: if sieges.is_empty() { "-".to_string() } else { sieges },
                }
            })
            .collect()
    }

    /// 两个行会当前是否处于战争状态（C# `GuildObject.IsEnemy`，`GuildObject.cs:763`）。
    pub fn guild_at_war(&self, guild_a: usize, guild_b: usize) -> bool {
        self.guild_wars.iter().any(|w| {
            (w.a == guild_a && w.b == guild_b) || (w.a == guild_b && w.b == guild_a)
        })
    }

    /// 建立行会战（C# `GuildObject.GoToWar`，`GuildObject.cs:709`）。
    /// 已在战中返回 `false`，否则登记新战争并返回 `true`。
    pub fn go_to_war(&mut self, guild_a: usize, guild_b: usize, now: u64) -> bool {
        if self.guild_at_war(guild_a, guild_b) {
            return false;
        }
        self.guild_wars.push(GuildWarState {
            a: guild_a,
            b: guild_b,
            until_ms: now + GUILD_WAR_TIME_MS,
        });
        true
    }

    /// 清理到期战争，返回已结束的 `(行会A下标, 行会B下标)` 列表
    /// （C# `GuildAtWar.Process` → `EndWar`，由 world tick 周期调用）。
    pub fn expire_guild_wars(&mut self, now: u64) -> Vec<(usize, usize)> {
        let mut ended = Vec::new();
        let mut remaining = Vec::new();
        for war in self.guild_wars.drain(..) {
            if war.until_ms <= now {
                ended.push((war.a, war.b));
            } else {
                remaining.push(war);
            }
        }
        self.guild_wars = remaining;
        ended
    }

    /// 批量/复杂操作的兼容入口：把所有账号和刷怪进度都标记为脏后生成快照。
    /// 高频单账号操作应改用 `save_account` / `save_session`，避免在全局锁内克隆全部账号。
    pub fn save(&mut self) {
        let all: Vec<String> = self.accounts.keys().cloned().collect();
        self.dirty_accounts.extend(all);
        self.dirty_respawns = true;
        self.flush_dirty_snapshot();
    }

    /// 单个账号发生变化：只克隆该账号生成增量快照，交给后台单写线程合并落盘。
    pub fn save_account(&mut self, account: &str) {
        if self.accounts.contains_key(account) {
            self.dirty_accounts.insert(account.to_string());
        }
        self.flush_dirty_snapshot();
    }

    /// 同一次操作修改多个账号（如交易双方）：合并成一个增量快照。
    pub fn save_accounts(&mut self, accounts: &[&str]) {
        for account in accounts {
            if self.accounts.contains_key(*account) {
                self.dirty_accounts.insert((*account).to_string());
            }
        }
        self.flush_dirty_snapshot();
    }

    /// 以会话当前绑定的账号作为脏账号保存（未登录/账号为空时不做事）。
    pub fn save_session(&mut self, session_id: u64) {
        let account = self.sessions.get(&session_id)
            .and_then(|session| session.account.clone());
        if let Some(account) = account {
            self.save_account(&account);
        }
    }

    /// 多个会话涉及的账号在同一操作中变化（如交易双方）：分别标记后合并成一个增量快照。
    pub fn save_sessions(&mut self, session_ids: &[u64]) {
        let mut accounts: Vec<String> = Vec::new();
        for session_id in session_ids {
            if let Some(account) = self.sessions.get(session_id)
                .and_then(|session| session.account.clone())
            {
                if !accounts.contains(&account) {
                    accounts.push(account);
                }
            }
        }
        let names: Vec<&str> = accounts.iter().map(String::as_str).collect();
        self.save_accounts(&names);
    }

    /// 把已标记的脏账号/脏刷怪进度合并成一个增量快照投递给后台写线程。
    /// 后台线程使用单槽覆盖式队列与去抖写盘，因此这里只做少量内存操作。
    fn flush_dirty_snapshot(&mut self) {
        if self.dirty_accounts.is_empty() && !self.dirty_respawns {
            return;
        }
        let mut accounts = HashMap::with_capacity(self.dirty_accounts.len());
        for name in self.dirty_accounts.drain() {
            if let Some(account) = self.accounts.get(&name) {
                accounts.insert(name, account.clone());
            }
        }
        let respawns = if self.dirty_respawns {
            self.dirty_respawns = false;
            Some(self.respawn_snapshot())
        } else {
            None
        };
        self.persistence.enqueue(PersistSnapshot { accounts, respawns });
    }

    /// 等待后台保存线程写完此前投递的全部快照（停服与测试使用）。
    pub fn flush_persistence(&self) {
        self.persistence.flush();
    }

    /// 从当前内存世界收集已构建地图里 `SAVETIME + TICKS` 刷怪点的进度快照。
    fn respawn_snapshot(&self) -> RespawnSnapshot {
        let mut snapshot = HashMap::new();
        for world in self.worlds.values().chain(std::iter::once(&self.world)) {
            if !world.built || world.map_file.is_empty() {
                continue;
            }
            for point in &world.respawns {
                if !point.spawn.save_respawn_time || point.spawn.respawn_ticks == 0 {
                    continue;
                }
                let target = (point.spawn.count * self.spawn_multiplier).max(0);
                snapshot.insert(
                    (world.map_file.clone(), point.spawn.index),
                    RespawnSaveEntry {
                        next_tick: point.next_tick,
                        spawned: point.alive >= target,
                    },
                );
            }
        }
        snapshot
    }

    /// 同步保存刷怪进度（测试/停服显式调用）。普通游戏操作应使用 `save()` 异步保存，
    /// 不在全局状态锁内做磁盘 I/O。
    pub fn save_respawn_saves(&self) {
        if let Err(e) = write_respawn_saves(&self.respawn_saves_path, &self.respawn_snapshot()) {
            eprintln!("保存刷怪进度失败：{e}");
        }
    }
}

/// 旧版固定盐 FNV 散列：只用于校验历史存档，登录成功后会升级为 Argon2id 并清零该字段。
pub fn hash_password(password: &str) -> u64 {
    let mut hash = PASSWORD_SALT;
    for byte in password.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100_0000_01B3);
    }
    hash
}

/// 生产构建使用 `Argon2::default()`（Argon2id、19MiB 内存、t=2、p=1）；
/// 测试构建改用较轻参数（4MiB、t=1），避免大量登录用例在 debug 构建下耗时数分钟——
/// PHC 字符串自带参数，测试生成的散列在发布构建中同样可验证。
fn password_hasher() -> Argon2<'static> {
    #[cfg(test)]
    {
        use argon2::{Algorithm, Params, Version};
        let params = Params::new(4096, 1, 1, None).expect("argon2 test params");
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
    }
    #[cfg(not(test))]
    {
        Argon2::default()
    }
}

/// 生成新的密码散列并写入账号：Argon2id（每次随机盐）。
/// 成功后旧版 `password_hash` 清零，避免旧散列继续留在磁盘上被离线爆破。
pub fn set_password(account: &mut Account, password: &str) {
    let salt = SaltString::generate(&mut OsRng);
    match password_hasher().hash_password(password.as_bytes(), &salt) {
        Ok(hash) => {
            account.password_hash_v2 = Some(hash.to_string());
            account.password_hash = 0;
        }
        Err(_) => {
            // Argon2 失败（理论上仅参数/系统熵异常）：退回旧版散列，至少不写入可登录的弱状态。
            account.password_hash_v2 = None;
            account.password_hash = hash_password(password);
        }
    }
}

/// 校验密码：存在 Argon2id 散列时只认它；否则按旧版固定盐散列校验（随后由登录流程升级）。
pub fn verify_password(account: &Account, password: &str) -> bool {
    if let Some(stored) = account.password_hash_v2.as_deref() {
        let Ok(parsed) = PasswordHash::new(stored) else {
            return false;
        };
        return password_hasher()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok();
    }
    account.password_hash != 0 && account.password_hash == hash_password(password)
}

/// 物品实例编码：unique_id:item_index:count:current_dura:max_dura。
fn encode_item(item: &CharacterItem) -> String {
    // 第 10 列为附加属性 `key_value,key_value`（C# `AddedStats`；旧档无此列时为空）。
    let added = item.added_stats.iter()
        .map(|(k, v)| format!("{k}_{v}"))
        .collect::<Vec<_>>().join(",");
    format!("{}:{}:{}:{}:{}:{}:{}:{}:{}:{}", item.unique_id, item.item_index,
        item.count, item.current_dura, item.max_dura,
        item.soul_bound_id, if item.identified { 1 } else { 0 },
        if item.cursed { 1 } else { 0 }, item.wedding_ring, added)
}

/// 定长背包存档编码：空格写 `-`，保持槽位下标；兼容旧紧凑档（见 `decode_bag`）。
fn encode_bag(bag: &[Option<CharacterItem>]) -> String {
    bag.iter().map(|slot| match slot {
        Some(item) => encode_item(item),
        None => "-".to_string(),
    }).collect::<Vec<_>>().join("|")
}

fn decode_bag(raw: &str) -> Vec<Option<CharacterItem>> {
    let parts: Vec<&str> = raw.split('|').collect();
    if parts.contains(&"-") {
        let mut bag = empty_bag();
        for (slot, part) in parts.into_iter().take(BAG_SLOTS as usize).enumerate() {
            if part != "-" {
                bag[slot] = decode_item(part);
            }
        }
        bag
    } else {
        // 旧档：紧凑非空列表按槽位顺序读入。
        bag_from_compact(parts.iter().filter_map(|p| decode_item(p)).collect())
    }
}

/// 仓储存档：稀疏 `槽位@物品|...`，保持槽位下标；旧档无此列时默认 80 空格。
fn encode_storage(storage: &[Option<CharacterItem>]) -> String {
    storage.iter().enumerate()
        .filter_map(|(slot, item)| item.as_ref().map(|it| format!("{}@{}", slot, encode_item(it))))
        .collect::<Vec<_>>().join("|")
}

fn decode_storage(raw: &str) -> Vec<Option<CharacterItem>> {
    let mut storage = empty_storage();
    for entry in raw.split('|').filter(|s| !s.is_empty()) {
        let mut sp = entry.splitn(2, '@');
        if let (Some(slot), Some(item_raw)) = (
            sp.next().and_then(|v| v.parse::<usize>().ok()),
            sp.next(),
        ) {
            if slot < storage.len() {
                storage[slot] = decode_item(item_raw);
            }
        }
    }
    storage
}

fn decode_item(raw: &str) -> Option<CharacterItem> {
    let p: Vec<&str> = raw.split(':').collect();
    if p.len() < 5 {
        return None;
    }
    // 旧档只有前 5 列；旧档物品按已鉴定、未绑定、未诅咒处理以保持向后兼容。
    Some(CharacterItem {
        unique_id: p[0].parse().ok()?,
        item_index: p[1].parse().ok()?,
        count: p[2].parse().ok()?,
        current_dura: p[3].parse().ok()?,
        max_dura: p[4].parse().ok()?,
        soul_bound_id: p.get(5).and_then(|v| v.parse().ok()).unwrap_or(-1),
        identified: p.get(6).map(|v| *v != "0").unwrap_or(true),
        cursed: p.get(7).map(|v| *v == "1").unwrap_or(false),
        wedding_ring: p.get(8).and_then(|v| v.parse().ok()).unwrap_or(-1),
        buyback_expiry_date_ms: 0,
        // 第 10 列：`key_value,key_value` 附加属性；旧档缺列保持为空。
        added_stats: p.get(9)
            .map(|raw| raw.split(',')
                .filter_map(|pair| {
                    let mut kv = pair.splitn(2, '_');
                    Some((
                        kv.next()?.parse::<u8>().ok()?,
                        kv.next()?.parse::<i32>().ok()?,
                    ))
                })
                .collect())
            .unwrap_or_default(),
    })
}

/// 加载真实 `Envir/ConquestInfoList.txt` 并初始化城防设施（初始均完好）。
fn load_conquests(root: &Path, entities: &rustcrystal_common::data::GameEntities) -> Vec<ConquestState> {
    let Ok(infos) = rustcrystal_common::data::parse_conquest_info_list(
        &root.join("Envir").join("ConquestInfoList.txt")
    ) else { return Vec::new() };
    infos.into_iter().map(|info| {
        let facilities = info.facilities.iter().map(|f| {
            let max_hp = entities.monsters.get(&f.mob_index)
                .map(|m| m.max_hp).unwrap_or(1).max(1);
            ConquestFacilityState { info: f.clone(), alive: true, hp: max_hp, max_hp }
        }).collect();
        ConquestState {
            info,
            owner_guild: None,
            gold_storage: 0,
            npc_rate: 10,
            attacker_guild: None,
            facilities,
        }
    }).collect()
}

/// 角色字段用逗号分隔，因此物品/技能列表里的字段改用冒号、条目用竖线。
pub(crate) fn load_accounts(path: &Path) -> HashMap<String, Account> {
    let mut result = HashMap::new();
    let Ok(text) = fs::read_to_string(path) else { return result };
    for line in text.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() < 2 {
            continue;
        }
        let Ok(hash) = u64::from_str_radix(fields[1], 16) else { continue };
        let mut account = Account {
            password_hash: hash,
            ..Default::default()
        };
        // 第 9 列（下标 8）可选：Argon2id PHC 字符串；旧存档没有该列时继续使用旧版散列校验。
        account.password_hash_v2 = fields
            .get(8)
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        if let Some(raw) = fields.get(5) {
            account.storage = decode_storage(raw);
        }
        account.has_expanded_storage = fields.get(6).map(|v| *v == "1").unwrap_or(false);
        account.admin_account = fields.get(7).map(|v| *v == "1").unwrap_or(false);
        if let Some(raw) = fields.get(4) {
            account.mails = raw.split(';').filter(|s| !s.is_empty())
                .filter_map(decode_mail).collect();
        }
        if let Some(raw) = fields.get(3) {
            for entry in raw.split(';').filter(|s| !s.is_empty()) {
                let parts: Vec<&str> = entry.split('|').collect();
                if parts.len() < 4 { continue; }
                let Some(index) = parts[0].parse::<i32>().ok() else { continue };
                account.friends.push(FriendRecord {
                    index,
                    blocked: parts[1] == "1",
                    memo: unescape_friend(parts[2]),
                    name: unescape_friend(parts[3]),
                });
            }
        }
        if let Some(list) = fields.get(2) {
            for entry in list.split(';').filter(|s| !s.is_empty()) {
                let parts: Vec<&str> = entry.split(',').collect();
                if parts.len() < 8 {
                    continue;
                }
                let inventory = parts.get(12).map(|raw| decode_bag(raw)).unwrap_or_else(empty_bag);
                let mut equipment = vec![None; 14];
                for slot_raw in parts.get(13).unwrap_or(&"").split('|').filter(|s| !s.is_empty()) {
                    let mut sp = slot_raw.splitn(2, '@');
                    if let (Some(slot), Some(item_raw)) = (
                        sp.next().and_then(|v| v.parse::<usize>().ok()),
                        sp.next(),
                    ) {
                        if slot < equipment.len() {
                            equipment[slot] = decode_item(item_raw);
                        }
                    }
                }
                let magics = parts.get(14).map(|raw| {
                    raw.split('|').filter_map(|v| {
                        let p: Vec<&str> = v.split(':').collect();
                        if p.len() < 3 { return None; }
                        Some(CharacterMagic {
                            spell: p[0].parse().ok()?,
                            level: p[1].parse().ok()?,
                            experience: p[2].parse().ok()?,
                            key: p.get(3).and_then(|v| v.parse().ok()).unwrap_or(0),
                            // 兼容旧档：无第 5 列时 CastTime 视为 0（可立即施法）。
                            cast_time_ms: p.get(4).and_then(|v| v.parse().ok()).unwrap_or(0),
                        })
                    }).collect::<Vec<_>>()
                }).unwrap_or_default();
                account.characters.push(Character {
                    index: parts[0].parse().unwrap_or(0),
                    name: parts[1].to_string(),
                    gender: parts[2].parse().unwrap_or(0),
                    class_id: parts[3].parse().unwrap_or(0),
                    level: parts[4].parse().unwrap_or(1),
                    x: parts[5].parse().unwrap_or(0),
                    y: parts[6].parse().unwrap_or(0),
                    direction: parts[7].parse().unwrap_or(0),
                    map: parts.get(8).copied().unwrap_or("0").to_string(),
                    hp: parts.get(9).and_then(|v| v.parse().ok()).unwrap_or(100),
                    mp: parts.get(10).and_then(|v| v.parse().ok()).unwrap_or(100),
                    exp: parts.get(11).and_then(|v| v.parse().ok()).unwrap_or(0),
                    gold: parts.get(15).and_then(|v| v.parse().ok()).unwrap_or(0),
                    pk_points: parts.get(22).and_then(|v| v.parse().ok()).unwrap_or(0),
                    inventory,
                    equipment,
                    magics,
                    buffs: Vec::new(),
                    lover_index: parts.get(16).and_then(|v| v.parse().ok()).unwrap_or(0),
                    lover_date: parts.get(17).and_then(|v| v.parse().ok()).unwrap_or(0),
                    mentor_index: parts.get(18).and_then(|v| v.parse().ok()).unwrap_or(0),
                    mentee_exp: parts.get(19).and_then(|v| v.parse().ok()).unwrap_or(0),
                    allow_marriage: parts.get(20).map(|v| *v == "1").unwrap_or(true),
                    allow_mentor: parts.get(21).map(|v| *v == "1").unwrap_or(true),
                    a_mode: parts.get(23).and_then(|v| v.parse().ok()).unwrap_or(0),
                    p_mode: parts.get(24).and_then(|v| v.parse().ok()).unwrap_or(0),
                    dead: parts.get(25).map(|v| *v == "1").unwrap_or(false),
                    bind_map: parts.get(26).copied().unwrap_or("0").to_string(),
                    bind_x: parts.get(27).and_then(|v| v.parse().ok()).unwrap_or(0),
                    bind_y: parts.get(28).and_then(|v| v.parse().ok()).unwrap_or(0),
                    last_access: parts.get(29).and_then(|v| v.parse().ok()).unwrap_or(0),
                    brown_until_ms: 0,
                    pk_point_at_ms: 0,
                    last_hitter: 0,
                    last_hit_at_ms: 0,
                    heal_amount: 0,
                    heal_time_ms: 0,
                    vamp_amount: 0,
                    vamp_time_ms: 0,
                    action_time_ms: 0,
                    spell_time_ms: 0,
                    attack_time_ms: 0,
                    operate_time_ms: 0,
                    enter_seq: 0,
                      poisons: Vec::new(),
                      hidden: false,
                      fire_wall_cast_seq: 0,
                      active_blizzard: false,
                      rev_time_ms: 0,
                    reincarnation_host: None,
                    reincarnation_ready: false,
                    active_reincarnation: false,
                    reincarnation_target: None,
                    reincarnation_expire_time_ms: 0,
                    current_poison: 0,
                    pearl_count: parts.get(30).and_then(|v| v.parse().ok()).unwrap_or(0),
                    flags: parts.get(31).map(|raw| {
                        let mut flags: Vec<u16> = raw.split('_')
                            .filter_map(|v| v.parse::<u16>().ok())
                            .filter(|v| *v < rustcrystal_common::scripts::FLAG_INDEX_COUNT)
                            .collect();
                        flags.sort_unstable();
                        flags.dedup();
                        flags
                    }).unwrap_or_default(),
                    current_quests: parts.get(32).map(|raw| {
                        raw.split('_').filter_map(|v| v.parse::<i32>().ok())
                            .filter(|v| *v >= 1).collect()
                    }).unwrap_or_default(),
                    completed_quests: parts.get(33).map(|raw| {
                        let mut quests: Vec<i32> = raw.split('_')
                            .filter_map(|v| v.parse::<i32>().ok())
                            .filter(|v| *v >= 1).collect();
                        quests.sort_unstable();
                        quests.dedup();
                        quests
                    }).unwrap_or_default(),
                });
            }
        }
        result.insert(fields[0].to_string(), account);
    }
    result
}

fn load_max_item_id(accounts: &HashMap<String, Account>) -> u64 {
    // 邮件附件里的物品同样是已分配过 unique_id 的实体；只扫背包/装备会在重启后
    // 复用附件 ID，附件领取后可能与新生成的物品撞号。
    let mut max_id = 1000u64;
    for account in accounts.values() {
        for character in &account.characters {
            for item in bag_items(&character.inventory)
                .chain(character.equipment.iter().filter_map(|slot| slot.as_ref()))
            {
                max_id = max_id.max(item.unique_id);
            }
        }
        for mail in &account.mails {
            for item in &mail.items {
                max_id = max_id.max(item.unique_id);
            }
        }
        for item in account.storage.iter().filter_map(|slot| slot.as_ref()) {
            max_id = max_id.max(item.unique_id);
        }
    }
    max_id
}

/// 好友备注可能包含分隔符，写入 accounts.txt 前按百分号转义。
fn escape_friend(raw: &str) -> String {
    raw.replace('%', "%25").replace(';', "%3B").replace('|', "%7C")
}

fn unescape_friend(raw: &str) -> String {
    raw.replace("%7C", "|").replace("%3B", ";").replace("%25", "%")
}

/// 邮件正文可能含制表符/换行/逗号，写入 accounts.txt 第 5 列前统一百分号转义。
fn escape_field(raw: &str) -> String {
    escape_friend(raw)
        .replace('\t', "%09").replace('\n', "%0A").replace('\r', "%0D")
        .replace(',', "%2C")
}

fn unescape_field(raw: &str) -> String {
    unescape_friend(raw)
        .replace("%2C", ",").replace("%0D", "\r")
        .replace("%0A", "\n").replace("%09", "\t")
}

fn encode_mail(mail: &MailRecord) -> String {
    let items = mail.items.iter().map(encode_item).collect::<Vec<_>>().join("~");
    format!("{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
        mail.mail_id,
        escape_field(&mail.sender_name),
        escape_field(&mail.message),
        if mail.opened { 1 } else { 0 },
        if mail.locked { 1 } else { 0 },
        if mail.can_reply { 1 } else { 0 },
        if mail.collected { 1 } else { 0 },
        mail.date_sent,
        mail.gold,
        items)
}

fn decode_mail(raw: &str) -> Option<MailRecord> {
    let p: Vec<&str> = raw.split('|').collect();
    if p.len() < 10 { return None; }
    Some(MailRecord {
        mail_id: p[0].parse().ok()?,
        sender_name: unescape_field(p[1]),
        message: unescape_field(p[2]),
        opened: p[3] == "1",
        locked: p[4] == "1",
        can_reply: p[5] == "1",
        collected: p[6] == "1",
        date_sent: p[7].parse().ok()?,
        gold: p[8].parse().ok()?,
        items: p[9].split('~').filter(|s| !s.is_empty())
            .filter_map(decode_item).collect(),
    })
}

pub(crate) fn write_respawn_saves(path: &Path, current: &RespawnSnapshot) -> Result<(), String> {
    let old = load_respawn_saves(path);
    let mut merged = old.clone();
    for (key, entry) in current {
        merged.insert(key.clone(), *entry);
    }
    if merged == old {
        return Ok(());
    }
    if merged.is_empty() {
        let _ = fs::remove_file(path);
        return Ok(());
    }
    let mut lines: Vec<String> = merged.iter().map(|((map, index), entry)| {
        format!("{map}\t{index}\t{}\t{}", entry.next_tick, if entry.spawned { 1 } else { 0 })
    }).collect();
    lines.sort();
    write_atomic(path, (lines.join("\n") + "\n").as_bytes())
}

fn serialize_accounts(accounts: &HashMap<String, Account>) -> String {
    let mut lines = Vec::new();
    let mut names: Vec<&String> = accounts.keys().collect();
    names.sort();
    for name in names {
        let account = &accounts[name];
        let chars = account.characters.iter().map(|c| {
            let inv = encode_bag(&c.inventory);
            let equ = c.equipment.iter().enumerate()
                .filter_map(|(slot, item)| item.as_ref().map(|it| format!("{}@{}", slot, encode_item(it))))
                .collect::<Vec<_>>().join("|");
            let mag = c.magics.iter()
                .map(|m| format!("{}:{}:{}:{}:{}", m.spell, m.level, m.experience, m.key, m.cast_time_ms))
                .collect::<Vec<_>>().join("|");
            format!("{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
                c.index, c.name,
                c.gender, c.class_id, c.level, c.x, c.y, c.direction, c.map, c.hp, c.mp, c.exp,
                inv, equ, mag, c.gold,
                c.lover_index, c.lover_date, c.mentor_index, c.mentee_exp,
                if c.allow_marriage { 1 } else { 0 },
                if c.allow_mentor { 1 } else { 0 }, c.pk_points,
                c.a_mode, c.p_mode, if c.dead { 1 } else { 0 },
                c.bind_map, c.bind_x, c.bind_y, c.last_access, c.pearl_count,
                c.flags.iter().map(|v| v.to_string()).collect::<Vec<_>>().join("_"),
                c.current_quests.iter().map(|v| v.to_string()).collect::<Vec<_>>().join("_"),
                c.completed_quests.iter().map(|v| v.to_string()).collect::<Vec<_>>().join("_"))
        }).collect::<Vec<_>>().join(";");
        let friends = account.friends.iter().map(|f| {
            format!("{}|{}|{}|{}", f.index, if f.blocked { 1 } else { 0 },
                escape_friend(&f.memo), escape_friend(&f.name))
        }).collect::<Vec<_>>().join(";");
        let mails = account.mails.iter().map(encode_mail).collect::<Vec<_>>().join(";");
        let storage = encode_storage(&account.storage);
        lines.push(format!("{}\t{:016x}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            name, account.password_hash, chars, friends, mails, storage,
            if account.has_expanded_storage { 1 } else { 0 },
            if account.admin_account { 1 } else { 0 },
            account.password_hash_v2.as_deref().unwrap_or("")));
    }
    lines.join("\n")
}

pub(crate) fn save_accounts(path: &Path, accounts: &HashMap<String, Account>) -> Result<(), String> {
    let text = serialize_accounts(accounts);
    write_atomic(path, text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_archive_is_backward_compatible_and_preserves_bind_flags() {
        // 旧档只有 5 列：按已鉴定、未绑定、未诅咒、非婚戒兼容。
        let legacy = decode_item("123:45:2:10:20").unwrap();
        assert_eq!((legacy.unique_id, legacy.item_index, legacy.count), (123, 45, 2));
        assert_eq!(legacy.current_dura, 10);
        assert_eq!(legacy.max_dura, 20);
        assert_eq!(legacy.soul_bound_id, -1);
        assert!(legacy.identified);
        assert!(!legacy.cursed);
        assert_eq!(legacy.wedding_ring, -1);

        let item = CharacterItem {
            unique_id: 9,
            item_index: 1256,
            count: 1,
            current_dura: 50,
            max_dura: 50,
            soul_bound_id: 3,
            identified: false,
            cursed: true,
            wedding_ring: 8,
            buyback_expiry_date_ms: 0,
            added_stats: vec![(12, 1), (15, 3)],
        };
        let encoded = encode_item(&item);
        assert_eq!(encoded, "9:1256:1:50:50:3:0:1:8:12_1,15_3");
        let decoded = decode_item(&encoded).unwrap();
        assert_eq!(decoded.soul_bound_id, 3);
        assert!(!decoded.identified);
        assert!(decoded.cursed);
        assert_eq!(decoded.wedding_ring, 8);
        // 附加属性按 key 升序存取（C# AddedStats）。
        assert_eq!(decoded.added_stats, vec![(12, 1), (15, 3)]);
        assert_eq!(decoded.added_stat(15), 3);
        assert_eq!(decoded.added_stat(9), 0);
        // 旧档（9 列）向后兼容：附加属性为空。
        let legacy_encoded = "9:1256:1:50:50:3:0:1:8";
        let legacy_decoded = decode_item(legacy_encoded).unwrap();
        assert!(legacy_decoded.added_stats.is_empty());

        // 定长背包存档保留空格位置；旧紧凑档仍按序填入前几格。
        let mut bag = empty_bag();
        bag[20] = Some(item);
        let encoded_bag = encode_bag(&bag);
        let restored = decode_bag(&encoded_bag);
        assert_eq!(restored.len(), BAG_SLOTS as usize);
        assert!(restored[..20].iter().all(|s| s.is_none()));
        assert_eq!(restored[20].as_ref().unwrap().unique_id, 9);
        assert_eq!(restored[20].as_ref().unwrap().soul_bound_id, 3);
        let legacy_bag = decode_bag("9:1256:1:50:50:3:0:1:8|123:45:2:10:20");
        assert_eq!(legacy_bag[0].as_ref().unwrap().unique_id, 9);
        assert_eq!(legacy_bag[1].as_ref().unwrap().unique_id, 123);
        assert!(legacy_bag[2].is_none());
    }

    #[test]
    fn async_save_flushes_atomically_without_leaving_temp_files() {
        let name = format!("rustcrystal-async-save-{}.txt", std::process::id());
        let path = PathBuf::from("target").join(&name);
        let _ = fs::remove_file(&path);
        let mut state = RuntimeState::new(Path::new("target"), path.clone(), false);
        state.accounts.insert("async_user".into(), Account {
            password_hash: 0x1234_5678,
            ..Default::default()
        });
        state.save();
        state.flush_persistence();

        let loaded = load_accounts(&path);
        assert_eq!(loaded.get("async_user").map(|a| a.password_hash), Some(0x1234_5678));
        let tmp_prefix = format!(".{name}.");
        let leftovers: Vec<String> = fs::read_dir("target").unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|file| file.starts_with(&tmp_prefix) && file.ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "原子保存后不应残留临时文件：{leftovers:?}");
        drop(state);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn dirty_account_snapshots_merge_into_full_file_and_flush_on_drop() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let name = format!("rustcrystal-dirty-save-{}-{stamp}.txt", std::process::id());
        let path = PathBuf::from("target").join(&name);
        let _ = fs::remove_file(&path);
        let mut state = RuntimeState::new(Path::new("target"), path.clone(), false);
        state.accounts.insert("alice".into(), Account { password_hash: 1, ..Default::default() });
        state.accounts.insert("bob".into(), Account { password_hash: 2, ..Default::default() });
        // 只保存 alice：bob 从未标记为脏，不应出现在磁盘上（证明不是全量账号克隆/写盘）。
        state.save_account("alice");
        state.flush_persistence();
        let loaded = load_accounts(&path);
        assert_eq!(loaded.get("alice").map(|a| a.password_hash), Some(1));
        assert!(!loaded.contains_key("bob"), "未修改账号不应被写入增量快照");

        // 连续快速修改同一账号 + 另一个账号：单槽合并后落盘的是最新值。
        for round in 0..20u64 {
            if let Some(alice) = state.accounts.get_mut("alice") {
                alice.password_hash = 100 + round;
            }
            state.save_account("alice");
            if round % 3 == 0 {
                if let Some(bob) = state.accounts.get_mut("bob") {
                    bob.password_hash = 200 + round;
                }
                state.save_account("bob");
            }
        }
        // 不显式 flush：依赖 Drop 时写线程把待写槽落盘。
        drop(state);
        let loaded = load_accounts(&path);
        assert_eq!(loaded.get("alice").map(|a| a.password_hash), Some(119));
        assert_eq!(loaded.get("bob").map(|a| a.password_hash), Some(218));
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn unique_item_id_generation_scans_mail_attachments() {
        let name = format!("rustcrystal-mail-id-{}.txt", std::process::id());
        let path = PathBuf::from("target").join(&name);
        let _ = fs::remove_file(&path);
        let mut account = Account::default();
        let mut character = Character::default();
        character.inventory = empty_bag();
        character.equipment = vec![None; 14];
        character.inventory[6] = Some(CharacterItem {
            unique_id: 1_200, item_index: 4, ..Default::default()
        });
        account.characters.push(character);
        account.mails.push(MailRecord {
            mail_id: 1,
            items: vec![CharacterItem { unique_id: 9_000, item_index: 4, ..Default::default() }],
            ..Default::default()
        });
        let mut accounts = HashMap::new();
        accounts.insert("mail_holder".into(), account);
        assert_eq!(load_max_item_id(&accounts), 9_000);
        save_accounts(&path, &accounts).unwrap();

        let state = RuntimeState::new(Path::new("target"), path.clone(), false);
        assert_eq!(state.next_item_unique_id, 9_001,
            "重启后的新物品 ID 必须排在邮件附件已占用 ID 之后");
        drop(state);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn session_outbox_is_bounded_and_marks_overflow() {
        let (tx, _rx) = mpsc::sync_channel(1);
        let outbox = SessionOutbox::for_test(tx);
        assert!(outbox.send(vec![1]).is_ok(), "队列未满时应正常入队");
        assert!(outbox.send(vec![2]).is_err(), "队列满时必须立即拒绝而不是阻塞");
        assert!(outbox.is_overflowed(), "溢出标记应置位，生产连接据此关闭慢客户端");
        assert!(outbox.send(vec![3]).is_err(), "溢出后继续发送仍应立即失败");
    }

    #[test]
    fn session_outbox_shuts_down_the_connection_when_full() {
        use std::io::Read;
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let mut client = TcpStream::connect(addr).unwrap();
        let (server, _) = listener.accept().unwrap();
        client.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let (tx, _rx) = mpsc::sync_channel(1);
        let outbox = SessionOutbox::new(tx, server.try_clone().unwrap());
        assert!(outbox.send(vec![1]).is_ok());
        assert!(outbox.send(vec![2]).is_err(), "第二条消息应触发队列溢出");

        let mut byte = [0u8; 1];
        match client.read(&mut byte) {
            Ok(0) => {}
            Err(e) if matches!(
                e.kind(),
                std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted
            ) => {}
            other => panic!("队列溢出后服务端应关闭套接字，客户端读取结果：{other:?}"),
        }
    }

    #[test]
    fn storage_archive_is_backward_compatible_and_respects_expansion() {
        assert!(is_valid_storage_index(0, false));
        assert!(is_valid_storage_index(79, false));
        assert!(!is_valid_storage_index(80, false));
        assert!(is_valid_storage_index(80, true));
        assert!(is_valid_storage_index(159, true));
        assert!(!is_valid_storage_index(160, true));

        let name = format!("rustcrystal-storage-archive-{}.txt", std::process::id());
        let path = PathBuf::from("target").join(&name);
        let _ = fs::remove_file(&path);
        // 旧档只有 5 个制表符字段，应默认补出 80 格空仓储。
        fs::write(&path, "legacy_user\t0000000000001234\t\t\t").unwrap();
        let mut accounts = load_accounts(&path);
        let account = accounts.get_mut("legacy_user").unwrap();
        assert_eq!(account.storage.len(), STORAGE_SLOTS);
        assert!(!account.has_expanded_storage);
        assert!(account.storage.iter().all(|slot| slot.is_none()));
        account.storage[12] = Some(CharacterItem { unique_id: 4_242, item_index: 1, ..Default::default() });
        account.has_expanded_storage = true;
        save_accounts(&path, &accounts).unwrap();

        let reloaded = load_accounts(&path);
        let account = reloaded.get("legacy_user").unwrap();
        assert_eq!(account.storage.len(), STORAGE_SLOTS);
        assert_eq!(account.storage[12].as_ref().map(|it| it.unique_id), Some(4_242));
        assert!(account.has_expanded_storage);
        assert_eq!(load_max_item_id(&reloaded), 4_242);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn npc_flag_bits_archive_is_backward_compatible() {
        let mut character = Character {
            index: 1, name: "标志测试".into(), ..Default::default()
        };
        assert!(character.set_flag(536, true));
        assert!(character.set_flag(535, true));
        assert!(character.set_flag(536, true), "重复置 1 应幂等");
        assert_eq!(character.flags, vec![535, 536]);
        assert!(character.set_flag(535, false));
        assert_eq!(character.flags, vec![536]);
        assert!(!character.set_flag(1999, true), "C# FlagIndexCount=1999，下标 1999 越界");
        assert!(!character.set_flag(65535, true));

        let mut accounts = HashMap::new();
        accounts.insert("flag_user".into(), Account {
            password_hash: 0x1234,
            characters: vec![character],
            ..Default::default()
        });
        let name = format!("rustcrystal-flags-archive-{}.txt", std::process::id());
        let path = PathBuf::from("target").join(&name);
        let _ = fs::remove_file(&path);
        save_accounts(&path, &accounts).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        let cols: Vec<&str> = text.lines().next().unwrap()
            .split('\t').nth(2).unwrap().split(',').collect();
        assert_eq!(cols.get(31), Some(&"536"), "标志位应追加为角色第 32 列");
        let reloaded = load_accounts(&path);
        assert_eq!(reloaded.get("flag_user").unwrap().characters[0].flags, vec![536]);

        // 旧档第 32 列缺失时默认无标志。
        let legacy_character = text.lines().next().unwrap()
            .split('\t').nth(2).unwrap()
            .split(';').next().unwrap()
            .split(',').take(31).collect::<Vec<_>>().join(",");
        fs::write(&path, format!("legacy_user\t0000000000001234\t{legacy_character}\t\t\t")).unwrap();
        let legacy = load_accounts(&path);
        assert!(legacy.get("legacy_user").unwrap().characters[0].flags.is_empty());
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn admin_account_archive_is_backward_compatible() {
        let name = format!("rustcrystal-admin-archive-{}.txt", std::process::id());
        let path = PathBuf::from("target").join(&name);
        let _ = fs::remove_file(&path);
        fs::write(&path, "legacy_user\t0000000000001234\t\t\t").unwrap();
        let mut accounts = load_accounts(&path);
        assert!(!accounts.get("legacy_user").unwrap().admin_account);
        accounts.get_mut("legacy_user").unwrap().admin_account = true;
        save_accounts(&path, &accounts).unwrap();
        assert!(load_accounts(&path).get("legacy_user").unwrap().admin_account);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn quest_archive_is_backward_compatible_and_set_quest_state_matches_gm_command() {
        let mut character = Character { index: 1, name: "任务测试".into(), ..Default::default() };
        assert!(character.current_quests.is_empty() && character.completed_quests.is_empty());
        assert!(!character.set_quest_state(0, 1));
        assert!(character.set_quest_state(155, 1));
        assert!(character.set_quest_state(155, 1));
        assert_eq!(character.completed_quests, vec![155]);
        assert!(character.set_quest_state(105, 1));
        assert_eq!(character.completed_quests, vec![105, 155]);
        assert!(character.set_quest_state(155, 0));
        assert_eq!(character.completed_quests, vec![105]);
        let mut accounts = HashMap::new();
        accounts.insert("quest_user".into(), Account {
            password_hash: 0x1234,
            characters: vec![character],
            ..Default::default()
        });
        let name = format!("rustcrystal-quest-archive-{}.txt", std::process::id());
        let path = PathBuf::from("target").join(&name);
        let _ = fs::remove_file(&path);
        save_accounts(&path, &accounts).unwrap();
        let reloaded = load_accounts(&path);
        assert_eq!(reloaded.get("quest_user").unwrap().characters[0].completed_quests, vec![105]);
        // 旧档第 33/34 列缺失时默认为空。
        let legacy_character = fs::read_to_string(&path).unwrap().lines().next().unwrap()
            .split('\t').nth(2).unwrap().split(';').next().unwrap()
            .split(',').take(31).collect::<Vec<_>>().join(",");
        fs::write(&path, format!("legacy_user\t0000000000001234\t{legacy_character}\t\t\t")).unwrap();
        let legacy = load_accounts(&path);
        assert!(legacy.get("legacy_user").unwrap().characters[0].completed_quests.is_empty());
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn passwords_use_salted_argon2id_and_legacy_hash_still_verifies() {
        let mut modern = Account::default();
        set_password(&mut modern, "secret123");
        let stored = modern.password_hash_v2.clone().expect("应生成 Argon2id 散列");
        assert!(stored.starts_with("$argon2id$"), "应为 Argon2id PHC 字符串：{stored}");
        assert_eq!(modern.password_hash, 0, "升级后旧版散列应清零");
        assert!(verify_password(&modern, "secret123"));
        assert!(!verify_password(&modern, "wrong-password"));
        let mut other = Account::default();
        set_password(&mut other, "secret123");
        assert_ne!(other.password_hash_v2, modern.password_hash_v2, "随机盐应使两次散列不同");

        let legacy = Account { password_hash: hash_password("oldpass"), ..Default::default() };
        assert!(verify_password(&legacy, "oldpass"));
        assert!(!verify_password(&legacy, "bad"));
    }

    #[test]
    fn argon2_hash_round_trips_through_account_file() {
        let name = format!("rustcrystal-argon2-{}.txt", std::process::id());
        let path = PathBuf::from("target").join(name);
        let mut accounts = HashMap::new();
        let mut account = Account::default();
        set_password(&mut account, "pw12345");
        accounts.insert("argon_user".into(), account);
        save_accounts(&path, &accounts).unwrap();
        let loaded = load_accounts(&path);
        let account = loaded.get("argon_user").expect("账号应可重载");
        assert!(account.password_hash_v2.as_deref().unwrap_or("").starts_with("$argon2id$"));
        assert!(verify_password(account, "pw12345"));
        assert_eq!(account.password_hash, 0);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn auth_throttle_blocks_after_five_failures_and_clears_on_success() {
        let mut state = RuntimeState::new(
            Path::new("target"),
            PathBuf::from("target/rustcrystal-auth-throttle-unused.txt"),
            false,
        );
        let key = "login:alice";
        for _ in 0..5 {
            assert!(!state.auth_throttled(key));
            state.record_auth_failure(key);
        }
        assert!(state.auth_throttled(key), "连续 5 次失败后应锁定");
        state.clear_auth_failure(key);
        assert!(!state.auth_throttled(key), "认证成功后应解除锁定");
    }
}
