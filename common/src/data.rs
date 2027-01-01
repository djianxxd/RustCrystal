//! 读取 Crystal 现有的 ini / SQLite / MapInfo.txt / .map 数据文件。
//! 这一层只读，不改动原项目任何数据。

use crate::scripts::{load_scripts, NpcScript};
use rusqlite::types::ValueRef;
use rusqlite::{params, Connection, OpenFlags};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default)]
pub struct IniConfig {
    sections: HashMap<String, HashMap<String, String>>,
}

impl IniConfig {
    pub fn load(path: &Path) -> Result<Self, String> {
        let raw = fs::read(path)
            .map_err(|e| format!("读取 {} 失败：{e}", path.display()))?;
        let text = String::from_utf8_lossy(&raw);
        let text = text.trim_start_matches('\u{feff}');
        let mut config = Self::default();
        let mut current = String::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                current = line[1..line.len() - 1].trim().to_string();
                config.sections.entry(current.clone()).or_default();
                continue;
            }
            if let Some((key, value)) = line.split_once('=') {
                let section = if current.is_empty() { "General" } else { &current };
                config.sections
                    .entry(section.to_string())
                    .or_default()
                    .insert(key.trim().to_string(), value.trim().to_string());
            }
        }
        Ok(config)
    }

    pub fn get(&self, section: &str, key: &str) -> Option<&str> {
        self.sections.get(section)?.get(key).map(|s| s.as_str())
    }

    pub fn get_or<'a>(&'a self, section: &str, key: &str, default: &'a str) -> &'a str {
        self.get(section, key).unwrap_or(default)
    }

    pub fn bool(&self, section: &str, key: &str, default: bool) -> bool {
        match self.get(section, key) {
            Some(v) => v.eq_ignore_ascii_case("true") || v == "1" || v.eq_ignore_ascii_case("yes"),
            None => default,
        }
    }

    pub fn i32(&self, section: &str, key: &str, default: i32) -> i32 {
        self.get(section, key).and_then(|v| v.trim().parse().ok()).unwrap_or(default)
    }

    pub fn u16(&self, section: &str, key: &str, default: u16) -> u16 {
        self.get(section, key).and_then(|v| v.trim().parse().ok()).unwrap_or(default)
    }
}

#[derive(Clone, Debug, Default)]
pub struct MapInfoEntry {
    pub index: i32,
    pub file: String,
    pub title: String,
    pub light: u8,
    pub mini_map: u16,
    pub big_map: u16,
    pub map_light: u8,
    pub music: u16,
    pub weather: u16,
    pub start: Option<(i32, i32)>,
    /// C# `SAFEZONE(范围,X,Y)`：每项为 `(size, x, y)`，按切比雪夫距离 `max(|dx|,|dy|) <= size` 判定。
    pub safe_zones: Vec<(i32, i32, i32)>,
    /// C# `MapInfo.NoFight`：禁止玩家间与怪物战斗。
    pub no_fight: bool,
    /// C# `MapInfo.Fight`（`FIGHT` 标记）：战争区——行会战 PK 不涨 PK 点（C# `AtWar/WarZone`）。
    pub fight: bool,
    /// C# `MapInfo.NoDropPlayer`：玩家死亡不掉落物品。
    pub no_drop_player: bool,
    /// C# `MapInfo.NoDropMonster`：怪物死亡/清怪不掉落物品。
    pub no_drop_monster: bool,
    /// C# `MapInfo.NoPets`：禁止召唤宠物/宠物冻结。
    pub no_pets: bool,
    /// C# `MapInfo.NoReincarnation`：禁止施放复生。
    pub no_reincarnation: bool,
    /// C# `MapInfo.NoTeleport`：不能随机传送/回城（Teleport/Blink/StormEscape 检查）。
    pub no_teleport: bool,
    /// C# `MapInfo.FireWallLimit` / `FireWallCount`：`FIREWALLLIMIT` + `FIREWALLCOUNT(n)`。
    pub fire_wall_limit: bool,
    pub fire_wall_count: i32,
    /// C# `MapInfo.MineIndex`：`MINE(矿区编号)`，整图默认矿区（1-based，0 = 无矿区）。
    pub mine_index: u8,
    /// C# `MapInfo.MineZones`：`MINEZONE(X,Y,范围,矿区编号)` 覆盖/清空（编号 0 = 清除）。
    pub mine_zones: Vec<MineZone>,
    pub spawns: Vec<SpawnInfo>,
}

/// MapInfo.txt 中的 `MINEZONE(X,Y,范围,矿区编号)`（C# `MineZone`）。
/// 按切比雪夫距离 `max(|dx|,|dy|) < size` 覆盖 `mine_index`（编号 0 = 清除该区域矿区）。
#[derive(Clone, Debug, Default)]
pub struct MineZone {
    pub x: i32,
    pub y: i32,
    pub size: u16,
    pub mine: u8,
}

/// C# `MineDrop`（`Server/MirDatabase/MineInfo.cs:60-70`）。
/// 中文数据集的矿石名为"金矿/银矿/铜矿/黑铁矿石/铂金矿/红宝石矿/软玉矿石/紫水晶矿石"，
/// 对应 C# 英文源名（GoldOre/SilverOre/…），由 `item_by_name` 在结算时解析。
#[derive(Clone, Debug, Default)]
pub struct MineDrop {
    pub item_name: String,
    pub min_slot: u8,
    pub max_slot: u8,
    pub min_dura: u8,
    pub max_dura: u8,
    pub bonus_chance: u8,
    pub max_bonus_dura: u8,
}

/// C# `MineSet`（`Server/MirDatabase/MineInfo.cs:4-50`）：
/// 矿区产出配置（C# `Settings.LoadMines` 无 Mines.ini 时的两套默认）。
#[derive(Clone, Debug, Default)]
pub struct MineSet {
    pub name: String,
    pub spot_regen_rate: u8,
    pub max_stones: u8,
    pub hit_rate: u8,
    pub drop_rate: u8,
    pub total_slots: u32,
    pub drops: Vec<MineDrop>,
}

impl MineSet {
    fn new(mine_type: u8, name: &str) -> Self {
        let mut set = Self {
            name: name.to_string(),
            spot_regen_rate: 5,
            max_stones: 80,
            hit_rate: 25,
            drop_rate: 10,
            total_slots: 100,
            drops: Vec::new(),
        };
        // C# `MineSet(byte mineType)`：slot 段与持久范围两套默认一致，只差矿石名。
        let ores: &[&str] = if mine_type == 1 {
            set.total_slots = 120;
            &["金矿", "银矿", "铜矿", "黑铁矿石"]
        } else {
            &["铂金矿", "红宝石矿", "软玉矿石", "紫水晶矿石"]
        };
        let segments: [(u8, u8); 4] = [(1, 2), (3, 20), (21, 45), (46, 56)];
        for (i, ore) in ores.iter().enumerate() {
            set.drops.push(MineDrop {
                item_name: (*ore).to_string(),
                min_slot: segments[i].0,
                max_slot: segments[i].1,
                min_dura: 3,
                max_dura: 16,
                bonus_chance: 20,
                max_bonus_dura: 10,
            });
        }
        set
    }
}

/// C# `Settings.LoadMines`（`Server/Settings.cs:1927-1934`）无 Mines.ini 时的默认两套矿区。
pub fn default_mine_sets() -> Vec<MineSet> {
    vec![MineSet::new(1, "黑铁矿区"), MineSet::new(2, "宝石矿区")]
}

/// C# `Settings.LoadMines`（`Server/Settings.cs:1927-1967`）：读取 `Configs/Mines.ini`。
/// 文件缺失时用两套默认矿区（C# 行为一致）；节 `Mine{i}` 以 `SpotRegenRate != 255`
/// 为存在判据（C# `InIReader.ReadByte` 缺键返回 255），产出段以 `D{j}-MinSlot != 255`
/// 为判据；键缺失时回退 C# `MineSet` 构造默认（5/80/25/10/100）。
pub fn load_mine_sets(root: &Path) -> Vec<MineSet> {
    let path = root.join("Configs").join("Mines.ini");
    let Ok(config) = IniConfig::load(&path) else {
        return default_mine_sets();
    };
    let byte_or = |section: &str, key: &str, default: u8| -> u8 {
        let v = config.i32(section, key, default as i32);
        v.clamp(0, 255) as u8
    };
    let mut out = Vec::new();
    let mut i = 0u32;
    loop {
        let section = format!("Mine{i}");
        if byte_or(&section, "SpotRegenRate", 255) == 255 {
            break;
        }
        let mut set = MineSet {
            name: config.get_or(&section, "Name", "").to_string(),
            spot_regen_rate: byte_or(&section, "SpotRegenRate", 5),
            max_stones: byte_or(&section, "MaxStones", 80),
            hit_rate: byte_or(&section, "HitRate", 25),
            drop_rate: byte_or(&section, "DropRate", 10),
            total_slots: byte_or(&section, "TotalSlots", 100) as u32,
            drops: Vec::new(),
        };
        let mut j = 0u32;
        loop {
            let drop_key = format!("D{j}");
            if byte_or(&section, &format!("{drop_key}-MinSlot"), 255) == 255 {
                break;
            }
            set.drops.push(MineDrop {
                item_name: config.get_or(&section, &format!("{drop_key}-ItemName"), "").to_string(),
                min_slot: byte_or(&section, &format!("{drop_key}-MinSlot"), 255),
                max_slot: byte_or(&section, &format!("{drop_key}-MaxSlot"), 255),
                min_dura: byte_or(&section, &format!("{drop_key}-MinDura"), 255),
                max_dura: byte_or(&section, &format!("{drop_key}-MaxDura"), 255),
                bonus_chance: byte_or(&section, &format!("{drop_key}-BonusChance"), 255),
                max_bonus_dura: byte_or(&section, &format!("{drop_key}-MaxBonusDura"), 255),
            });
            j += 1;
        }
        out.push(set);
        i += 1;
    }
    out
}

/// MapInfo.txt 中的 RESPAWN(X,Y,怪物编号,数量,范围,间隔,随机间隔,朝向,刷怪编号)。
/// 可选后缀：`ROUTE[巡逻路线]` / `SAVETIME` / `TICKS(n)`（对应 C# `RespawnInfo`）。
#[derive(Clone, Debug, Default)]
pub struct SpawnInfo {
    pub x: i32,
    pub y: i32,
    pub monster_id: i32,
    pub count: i32,
    pub spread: i32,
    /// 刷完一轮后的补刷间隔（分钟；C# `RespawnInfo.Delay`）。
    pub interval: u32,
    /// 间隔随机波动（分钟；C# `RespawnInfo.RandomDelay`，0 表示固定间隔）。
    pub random_delay: u32,
    pub direction: u8,
    pub index: i32,
    /// 巡逻路线名（C# `RespawnInfo.RoutePath`；对应 `Envir/Routes/<路线>.txt`）。
    pub route: String,
    /// 全局刷新波次间隔（C# `RespawnInfo.RespawnTicks`，0 表示按本点自己的间隔）。
    pub respawn_ticks: u16,
    /// 是否跨重启保存刷新计时（C# `RespawnInfo.SaveRespawnTime`）。
    pub save_respawn_time: bool,
}

fn parse_spawn(raw: &str, serial: usize) -> Option<SpawnInfo> {
    // 前 9 个逗号字段是数字；第 9 个字段后可能带 `ROUTE[...]` / `SAVETIME` / `TICKS(n)` 后缀。
    let mut values: Vec<i32> = Vec::new();
    let mut suffix = String::new();
    for field in raw.split(',') {
        let field = field.trim();
        let mut parts = field.splitn(2, char::is_whitespace);
        let head = parts.next().unwrap_or("");
        match head.parse::<i32>() {
            Ok(value) => {
                values.push(value);
                if let Some(tail) = parts.next() {
                    suffix.push(' ');
                    suffix.push_str(tail.trim());
                }
            }
            Err(_) => {
                suffix.push(' ');
                suffix.push_str(field);
            }
        }
    }
    if values.len() < 6 {
        return None;
    }
    let route = suffix.find("ROUTE[")
        .and_then(|start| {
            let rest = &suffix[start + "ROUTE[".len()..];
            rest.find(']').map(|end| rest[..end].trim().to_string())
        })
        .unwrap_or_default();
    let respawn_ticks = suffix.find("TICKS(")
        .and_then(|start| {
            let rest = &suffix[start + "TICKS(".len()..];
            rest.find(')').and_then(|end| rest[..end].trim().parse::<u16>().ok())
        })
        .unwrap_or(0);
    let save_respawn_time = suffix.split_whitespace().any(|w| w == "SAVETIME");
    Some(SpawnInfo {
        x: values[0],
        y: values[1],
        monster_id: values[2],
        count: values[3].clamp(0, 1000),
        spread: values[4].clamp(0, 1000),
        interval: values[5].max(1) as u32,
        random_delay: values.get(6).copied().unwrap_or(0).max(0) as u32,
        direction: values.get(7).copied().unwrap_or(0).clamp(0, 7) as u8,
        index: values.get(8).copied().unwrap_or(serial as i32 + 1),
        route,
        respawn_ticks,
        save_respawn_time,
    })
}

/// 巡逻路线上的一个点（C# `RouteInfo`）：地图坐标与到达后的停留毫秒数。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RoutePoint {
    pub x: i32,
    pub y: i32,
    /// 到达该点后原地停留的时间（毫秒；C# `RouteInfo.Delay`，0 表示不停留）。
    pub delay_ms: u32,
}

/// 解析路线文件单行 `x,y[,delay毫秒]`（C# `RouteInfo.FromText`；格式错误返回 None）。
pub fn parse_route_line(line: &str) -> Option<RoutePoint> {
    let line = line.trim().trim_start_matches('\u{feff}').trim();
    if line.is_empty() {
        return None;
    }
    let parts: Vec<&str> = line.split(',').filter(|s| !s.trim().is_empty()).collect();
    if parts.len() < 2 {
        return None;
    }
    let x = parts[0].trim().parse::<i32>().ok()?;
    let y = parts[1].trim().parse::<i32>().ok()?;
    let delay_ms = parts.get(2)
        .and_then(|v| v.trim().parse::<i32>().ok())
        .unwrap_or(0)
        .max(0) as u32;
    Some(RoutePoint { x, y, delay_ms })
}

/// 读取巡逻路线文件 `<routes_dir>/<route>.txt`（C# `MapRespawn.LoadRoutes`）。
/// 路线名为空、文件不存在或读失败时返回空列表（不影响地图与其余刷怪点）。
pub fn load_route(routes_dir: &Path, route: &str) -> Vec<RoutePoint> {
    let route = route.trim();
    if route.is_empty() {
        return Vec::new();
    }
    let path = routes_dir.join(format!("{route}.txt"));
    let Ok(raw) = fs::read(&path) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&raw);
    let text = text.trim_start_matches('\u{feff}');
    text.lines().filter_map(parse_route_line).collect()
}

fn light_value(name: &str) -> u8 {
    match name.to_ascii_lowercase().as_str() {
        "dawn" => 1,
        "day" => 2,
        "evening" => 3,
        "night" => 4,
        _ => 0,
    }
}

fn weather_value(name: &str) -> u16 {
    match name.to_ascii_lowercase().as_str() {
        "fog" => 1,
        "redember" => 2,
        "whiteember" => 4,
        "yellowember" => 8,
        "fireparticle" => 16,
        "snow" => 32,
        "rain" => 64,
        "leaves" => 128,
        "fireyleaves" => 256,
        "purpleleaves" => 512,
        _ => 0,
    }
}

fn param(source: &str, name: &str) -> Option<String> {
    let needle = format!("{name}(");
    let start = source.find(&needle)? + needle.len();
    let end = source[start..].find(')')? + start;
    Some(source[start..end].trim().to_string())
}

fn param_i32(source: &str, name: &str, default: i32) -> i32 {
    param(source, name)
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn parse_point_pair(raw: &str) -> Option<(i32, i32)> {
    let mut parts = raw.split(',');
    let _range = parts.next()?;
    let x = parts.next()?.trim().parse().ok()?;
    let y = parts.next()?.trim().parse().ok()?;
    Some((x, y))
}

fn parse_safe_zone(raw: &str) -> Option<(i32, i32, i32)> {
    let mut parts = raw.split(',');
    let size = parts.next()?.trim().parse().ok()?;
    let x = parts.next()?.trim().parse().ok()?;
    let y = parts.next()?.trim().parse().ok()?;
    Some((size, x, y))
}

pub fn parse_map_info(path: &Path) -> Result<Vec<MapInfoEntry>, String> {
    let raw = fs::read(path).map_err(|e| format!("读取 {} 失败：{e}", path.display()))?;
    let text = String::from_utf8_lossy(&raw);
    let mut maps: Vec<MapInfoEntry> = Vec::new();
    for line in text.lines() {
        let line = line.trim().trim_start_matches('\u{feff}').trim();
        if line.is_empty() || line.starts_with("//") || line.starts_with(';') {
            continue;
        }
        // 地图头一定是 `[文件名 标题] ...`；普通行（如带 `ROUTE[...]` 后缀的 RESPAWN）
        // 即使含 `]` 也不能当头部吞掉。
        if line.starts_with('[') {
            let Some(close) = line.find(']') else { continue };
            let inside = line[1..close].trim();
            let mut words = inside.split_whitespace();
            let file = match words.next() {
                Some(v) => v.to_string(),
                None => continue,
            };
            let title = words.collect::<Vec<_>>().join(" ");
            let rest = &line[close + 1..];
            let mut entry = MapInfoEntry {
                index: param_i32(rest, "INDEX", maps.len() as i32 + 1),
                file,
                title,
                light: light_value(&param(rest, "LIGHT").unwrap_or_default()),
                mini_map: param_i32(rest, "MINIMAP", 0) as u16,
                big_map: param_i32(rest, "BIGMAP", 0) as u16,
                map_light: param_i32(rest, "MAPLIGHT", 0) as u8,
                music: param_i32(rest, "MUSIC", 0) as u16,
                weather: weather_value(&param(rest, "WEATHER").unwrap_or_default()),
                start: None,
                safe_zones: Vec::new(),
                no_fight: rest.split_whitespace().any(|w| w.eq_ignore_ascii_case("NOFIGHT")),
                fight: rest.split_whitespace().any(|w| w.eq_ignore_ascii_case("FIGHT")),
                no_pets: rest.split_whitespace().any(|w| w.eq_ignore_ascii_case("NOPETS")),
                no_reincarnation: rest.split_whitespace().any(|w| w.eq_ignore_ascii_case("NOREINCARNATION")),
                no_teleport: rest.split_whitespace().any(|w| w.eq_ignore_ascii_case("NOTELEPORT")),
                no_drop_player: rest.split_whitespace().any(|w| w.eq_ignore_ascii_case("NODROPPLAYER")),
                no_drop_monster: rest.split_whitespace().any(|w| w.eq_ignore_ascii_case("NODROPMONSTER")),
                fire_wall_limit: rest.split_whitespace().any(|w| w.eq_ignore_ascii_case("FIREWALLLIMIT")),
                fire_wall_count: param_i32(rest, "FIREWALLCOUNT", 0),
                mine_index: param_i32(rest, "MINE", 0).clamp(0, 255) as u8,
                mine_zones: Vec::new(),
                spawns: Vec::new(),
            };
            if let Some(point) = param(rest, "STARTZONE").and_then(|v| parse_point_pair(&v)) {
                entry.start = Some(point);
            }
            maps.push(entry);
            continue;
        }
        let Some(current) = maps.last_mut() else { continue };
        if let Some(raw) = line.strip_prefix("STARTZONE(") {
            if let Some(point) = raw.trim_end_matches(')').pipe(parse_point_pair) {
                current.start = Some(point);
            }
        } else if let Some(raw) = line.strip_prefix("SAFEZONE(") {
            if let Some(zone) = raw.trim_end_matches(')').pipe(parse_safe_zone) {
                current.safe_zones.push(zone);
            }
        } else if let Some(raw) = line.strip_prefix("RESPAWN(") {
            let inside = raw.split(')').next().unwrap_or(raw);
            if let Some(spawn) = parse_spawn(inside, current.spawns.len()) {
                current.spawns.push(spawn);
            }
        } else if let Some(raw) = line.strip_prefix("MINEZONE(") {
            // C# `MapInfoText.cs:96-110`：`MINEZONE(X,Y,范围,矿区编号)`。
            let parts: Vec<&str> = raw.trim_end_matches(')').split(',').map(str::trim).collect();
            if parts.len() >= 4 {
                if let (Ok(x), Ok(y), Ok(size), Ok(mine)) = (
                    parts[0].parse::<i32>(), parts[1].parse::<i32>(),
                    parts[2].parse::<u16>(), parts[3].parse::<u8>(),
                ) {
                    current.mine_zones.push(MineZone { x, y, size, mine });
                }
            }
        }
    }
    Ok(maps)
}

// 小工具：把值直接送进函数，写起来比嵌套 let 清楚。
trait Pipe: Sized {
    fn pipe<T>(self, f: impl FnOnce(Self) -> T) -> T {
        f(self)
    }
}
impl<T> Pipe for T {}

#[derive(Clone, Debug, Default)]
pub struct GameDataStats {
    pub counts: HashMap<String, i64>,
    pub sample_items: Vec<String>,
    pub map_entries: usize,
    pub map_files: usize,
    pub errors: Vec<String>,
}

impl GameDataStats {
    pub fn count(&self, table: &str) -> i64 {
        self.counts.get(table).copied().unwrap_or(0)
    }
}

#[derive(Clone, Debug)]
pub struct LoadedData {
    pub config: IniConfig,
    pub stats: GameDataStats,
    pub maps: Vec<MapInfoEntry>,
}

/// C# `MonsterObject.GetMonster` 中的城镇守卫类 AI：
/// 6 大刀卫士（Guard）、57 弓箭护卫（TownArcher）、58 道士守卫（Guard）、113 弓箭守卫（ArcherGuard）。
/// 它们不主动攻击普通玩家、不参与掉落；Client 侧按中立怪显示（天蓝色名字、无血条）。
pub fn is_guard_ai(ai: u8) -> bool {
    matches!(ai, 6 | 57 | 58 | 113)
}

/// AI 6/58/113 的守卫类在 C# 中重写了 `Attacked`/`Struck`，玩家无法造成伤害；
/// 57（TownArcher）虽可被攻击，但同样按中立守卫展示，本实现一并设为不可伤害。
pub fn is_invulnerable_guard_ai(ai: u8) -> bool {
    is_guard_ai(ai)
}

/// GameData.db 中怪物表的战斗相关字段。
#[derive(Clone, Debug, Default)]
pub struct MonsterInfo {
    pub id: i32,
    pub name: String,
    pub image: u16,
    pub ai: u8,
    pub effect: u8,
    pub level: u16,
    pub light: u8,
    pub view: i32,
    pub exp: u32,
    pub min_ac: i32,
    pub max_ac: i32,
    pub min_dc: i32,
    pub max_dc: i32,
    pub max_hp: i32,
    /// 数据库 `Monsters."攻击速度"` / `"移动速度"`（毫秒，C# `MonsterInfo` 默认 2500 / 1800）。
    pub attack_speed: i32,
    pub move_speed: i32,
    /// 数据库 `Monsters."不死系"`（C# `MonsterInfo.Undead`：雷电术等对不死系 1.5 倍伤害）。
    pub undead: bool,
    /// 数据库 `Monsters."属性_最小魔防"` / `"属性_最大魔防"`（C# `MonsterInfo.Stats[MinMAC/MaxMAC]`）。
    pub min_mac: i32,
    pub max_mac: i32,
    /// 数据库 `Monsters."属性_魔法躲避"`（C# `MonsterInfo.Stats[MagicResist]`：MAC 受击判定 miss）。
    pub magic_resist: i32,
    /// 数据库 `Monsters."属性_准确"` / `"属性_敏捷"`（C# `MonsterObject.Stats[Accuracy/Agility]`）。
    pub accuracy: i32,
    pub agility: i32,
    /// 数据库 `Monsters."可推动"`（C# `MonsterInfo.CanPush`，缺省 `true`）。
    pub can_push: bool,
    /// 数据库 `Monsters."可驯服"`（C# `MonsterInfo.CanTame`，诱惑之光判定，缺省 `true`）。
    pub can_tame: bool,
    /// 数据库 `Monsters."是Boss"`（C# `MonsterInfo.IsBoss`，Boss 驯服上限判定，缺省 `false`）。
    pub is_boss: bool,
    /// 数据库 `Monsters."反隐"`（C# `MonsterInfo.CoolEye`，战吼 BattleCry 判定 `== 100` 免疫）。
    pub cool_eye: u8,
}

/// GameData.db 中 NPC 表的展示相关字段。
#[derive(Clone, Debug, Default)]
pub struct NpcInfo {
    pub id: i32,
    pub script: String,
    pub map_index: i32,
    pub map_file: String,
    pub x: i32,
    pub y: i32,
    pub name: String,
    pub image: u16,
    /// NPCs."大地图显示" / "大地图图标" / "可传送至"（C# NPCInfo.ShowOnBigMap/BigMapIcon/CanTeleportTo）。
    pub show_on_big_map: bool,
    pub big_map_icon: i32,
    pub can_teleport_to: bool,
}

/// C# `Shared/Enums.cs:1030` `BindMode` 位标志（与 `GameData.db` 的 `绑定_*` 列一一对应）。
pub mod bind_mode {
    pub const DONT_DEATHDROP: i32 = 0x0001;
    pub const DONT_DROP: i32 = 0x0002;
    pub const DONT_SELL: i32 = 0x0004;
    pub const DONT_STORE: i32 = 0x0008;
    pub const DONT_TRADE: i32 = 0x0010;
    pub const DONT_REPAIR: i32 = 0x0020;
    pub const DONT_UPGRADE: i32 = 0x0040;
    pub const DESTROY_ON_DROP: i32 = 0x0080;
    pub const BREAK_ON_DEATH: i32 = 0x0100;
    pub const BIND_ON_EQUIP: i32 = 0x0200;
    pub const NO_SREPAIR: i32 = 0x0400;
    pub const NO_WEDDING_RING: i32 = 0x0800;
    pub const UNABLE_TO_RENT: i32 = 0x1000;
    pub const UNABLE_TO_DISASSEMBLE: i32 = 0x2000;
    pub const NO_MAIL: i32 = 0x4000;
    pub const NO_HERO: i32 = 0x8000;
    pub const HERO_ONLY: i32 = 0x10000;
}

/// C# `Shared/Enums.cs:1057` `SpecialItemMode` 位标志（与 `GameData.db` 的 `特殊_*` 列一一对应，
/// 列序 = `GameDataSqliteStore.cs:149-160` `ItemSpecialColumns`）。
pub mod special_item_mode {
    pub const PARALIZE: i16 = 0x0001;
    pub const TELEPORT: i16 = 0x0002;
    pub const CLEAR_RING: i16 = 0x0004;
    pub const PROTECTION: i16 = 0x0008;
    pub const REVIVAL: i16 = 0x0010;
    pub const MUSCLE: i16 = 0x0020;
    pub const FLAME: i16 = 0x0040;
    pub const HEALING: i16 = 0x0080;
    pub const PROBE: i16 = 0x0100;
    /// 技巧项链：佩戴时技能修炼经验 ×3（C# `HumanObject.cs:2012`）。
    pub const SKILL: i16 = 0x0200;
    pub const NO_DURA_LOSS: i16 = 0x0400;
    pub const BLINK: i16 = 0x0800;
}

/// GameData.db 中 Items 表的战斗/展示相关字段。
#[derive(Clone, Debug, Default)]
pub struct ItemInfo {
    pub id: i32,
    pub name: String,
    pub kind: u8,
    pub grade: u8,
    pub image: u16,
    /// `Items."外观"`：纸娃娃/图库索引（C# `ItemInfo.Shape`：衣服选 `CArmour/*`，武器选 `CWeapon/*`）。
    pub shape: u16,
    /// `Items."效果"`：外观特效号（C# `ItemInfo.Effect`：衣服→翅膀/光环，武器→发光）。
    pub effect: u16,
    pub stack_size: u16,
    pub durability: u16,
    pub price: u32,
    pub weight: u16,
    /// `Items."需要条件类型"`：0 等级、1 最大防御…11 最小道术（C# `RequiredType`）。
    pub required_type: u8,
    /// `Items."需要性别"`：0 不限、1 男、2 女（C# `RequiredGender` 编码）。
    pub required_gender: u8,
    /// `Items."需要职业"`：C# `ClassToCode` 编码（0/7 全职业、1 战士…6 战法道、100+ 为位掩码组合）。
    pub required_class: u8,
    pub required_level: i32,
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
    pub hp: i32,
    pub mp: i32,
    pub accuracy: i32,
    pub agility: i32,
    pub attack_speed: i32,
    pub luck: i32,
    pub bag_weight: i32,
    pub hand_weight: i32,
    pub wear_weight: i32,
    pub reflect: i32,
    pub strength: i32,
    pub holy: i32,
    pub freezing: i32,
    pub poison_attack: i32,
    pub magic_resist: i32,
    pub poison_resist: i32,
    pub health_recovery: i32,
    pub spell_recovery: i32,
    pub poison_recovery: i32,
    pub crit_rate: i32,
    pub crit_damage: i32,
    pub hp_rate_percent: i32,
    pub mp_rate_percent: i32,
    pub ac_rate_percent: i32,
    pub mac_rate_percent: i32,
    pub dc_rate_percent: i32,
    pub mc_rate_percent: i32,
    pub sc_rate_percent: i32,
    pub attack_speed_rate_percent: i32,
    pub hp_steal: i32,
    /// `Items."属性_挖矿速度%"`（C# `Stat.MineRatePercent`）：挖矿产出几率加成。
    pub mine_rate_percent: i32,
    /// `Items."镶嵌孔数"`（C# `ItemInfo.Slots`），决定 `UserItem.Save` 中 `Slots.Length`。
    pub slots: u8,
    /// `Items."需要鉴定"`（C# `ItemInfo.NeedIdentify`）。
    pub need_identify: bool,
    /// `Items."可挖矿"`（C# `ItemInfo.CanMine`）：武器可挖矿（鹤嘴锄）。
    pub can_mine: bool,
    /// `Items."绑定_*"` 列合成的 `BindMode` 位掩码（C# `ItemInfo.Bind`）。
    pub bind: i32,
    /// `Items."特殊_*"` 列合成的 `SpecialItemMode` 位掩码（C# `ItemInfo.Unique`）。
    pub special_item_mode: i16,
}

/// 装备的专属效果类别。数值由物品名称与模板字段共同判定，保持纵切实现的简单可验证。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemSpecial {
    None,
    Luck,
    Critical,
    Lifesteal,
    Vitality,
    Mana,
}

impl ItemInfo {
    /// 玩家可装备的物品槽位列表（含双戒指/双护腕槽位，按优先级排列）。
    pub fn equip_slots(&self) -> &'static [u8] {
        match self.kind {
            1 => &[0],      // Weapon
            2 => &[1],      // Armour
            4 => &[2],      // Helmet
            5 => &[4],      // Necklace
            6 => &[5, 6],   // Bracelet（左/右）
            7 => &[7, 8],   // Ring（左/右）
            8 => &[9],      // Amulet
            9 => &[10],     // Belt
            10 => &[11],    // Boots
            11 => &[12],    // Stone
            12 => &[3],     // Torch
            19 => &[13],    // Mount
            _ => &[],
        }
    }

    /// 玩家可装备的物品槽位（EquipmentSlot 的简化映射，取首个允许槽）。
    pub fn equip_slot(&self) -> Option<u8> {
        self.equip_slots().first().copied()
    }

    /// C# `ItemInfo.IsHeroBook`（`Shared/Data/ItemData.cs:49`）：英雄专用技能书
    /// （`Type == Book` 且 `Bind` 含 `HeroOnly`），只有英雄能学，玩家双击只提示不学。
    pub fn is_hero_book(&self) -> bool {
        self.kind == 20 && (self.bind & bind_mode::HERO_ONLY) != 0
    }

    /// 可穿戴的性别位掩码（C# `RequiredGender`：1 男、2 女、3 不限）。
    pub fn required_gender_mask(&self) -> u8 {
        match self.required_gender {
            1 => 1,
            2 => 2,
            _ => 3,
        }
    }

    /// 可穿戴的职业位掩码（C# `RequiredClass`：1 战士、2 法师、4 道士、8 刺客、16 弓手）。
    /// 数据库 `需要职业` 采用 `ClassToCode` 顺序编码，0/7 表示全部职业。
    pub fn required_class_mask(&self) -> u8 {
        match self.required_class {
            0 | 7 => 0x1F,
            1 => 1,
            2 => 2,
            3 => 4,
            4 => 8,
            5 => 16,
            6 => 1 | 2 | 4,
            code if code >= 100 => code - 100,
            _ => 0x1F,
        }
    }

    pub fn class_allowed(&self, class_id: u8) -> bool {
        let bit = 1u8 << class_id.min(4);
        self.required_class_mask() & bit != 0
    }

    pub fn gender_allowed(&self, gender: u8) -> bool {
        let bit = if gender == 1 { 2 } else { 1 };
        self.required_gender_mask() & bit != 0
    }

    /// 装备专属效果：优先认名字里的经典特效词，再退回属性列。
    pub fn special(&self) -> ItemSpecial {
        let name = self.name.as_str();
        if name.contains("幸运") || name.contains("命运") {
            ItemSpecial::Luck
        } else if name.contains("吸血") || name.contains("虹魔") {
            ItemSpecial::Lifesteal
        } else if name.contains("麻痹") || name.contains("裁决") || name.contains("骨玉")
            || name.contains("嗜魂") || name.contains("龙牙") || name.contains("怒斩") {
            ItemSpecial::Critical
        } else if self.hp >= 5 {
            ItemSpecial::Vitality
        } else if self.mp >= 5 {
            ItemSpecial::Mana
        } else {
            ItemSpecial::None
        }
    }
}

/// GameData.db 中 Magics 表的技能定义。
#[derive(Clone, Debug, Default)]
pub struct MagicInfo {
    pub spell: u8,
    pub name: String,
    pub base_cost: u8,
    pub level_cost: u8,
    pub icon: u8,
    pub need1: u16,
    pub level1: u8,
    pub need2: u16,
    pub level2: u8,
    pub need3: u16,
    pub level3: u8,
    pub delay: i32,
    /// 每级施法延迟减免（C# `MagicInfo.DelayReduction`，`UserMagic.GetDelay = DelayBase - Level * DelayReduction`）。
    pub delay_reduction: i32,
    pub power_min: i32,
    pub power_add: i32,
    pub magic_min: i32,
    pub magic_add: i32,
    pub mult_base: f32,
    pub mult_add: f32,
    pub range: u8,
}

/// 技能专属效果类别，供服务端分类结算。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MagicEffect {
    Damage,
    AreaDamage,
    Heal,
    MassHeal,
    Buff,
    Debuff,
    Teleport,
    Summon,
}

impl MagicInfo {
    pub fn effect(&self) -> MagicEffect {
        match self.spell {
            61 => MagicEffect::Heal,
            75 | 86 => MagicEffect::MassHeal,
            65 | 78 | 80 | 132 | 134 | 137 => MagicEffect::Summon,
            37 | 54 | 55 | 127 | 151 | 152 => MagicEffect::Teleport,
            12 | 43 | 51 | 77 | 84 | 93 | 95 | 129 | 131 | 139 | 141 => MagicEffect::Buff,
            63 | 81 | 82 | 83 | 99 | 103 | 104 | 135 | 136 | 140 => MagicEffect::Debuff,
            34 | 38 | 42 | 46 | 49 | 50 | 52 | 53 | 97 | 98 | 106 | 124 | 138 | 154 | 155 => MagicEffect::AreaDamage,
            _ => MagicEffect::Damage,
        }
    }
}

/// C# `SpellClasses.GetClass`（`Shared/SpellClasses.cs`）：技能枚举值 → 职业编号
/// （0 战士 / 1 法师 / 2 道士 / 3 刺客 / 4 弓手）；自定义技能与地图事件特效（0、151 以后等）返回 `None`。
pub fn spell_class(spell: u8) -> Option<u8> {
    match spell {
        1..=17 => Some(0),
        31..=55 => Some(1),
        61..=65 | 67..=86 => Some(2),
        91..=107 => Some(3),
        121..=141 => Some(4),
        _ => None,
    }
}

/// C# `MagicClassRules.CanUse`（`Server/MirDatabase/MagicClassRules.cs:22`）：该职业能不能用这个技能。
/// 有技能书时以书的「需要职业」为准（位掩码为 0 视为数据不可信，保留）；没有书时按 `SpellClasses`
/// 映射；两者都没有则保留。
pub fn class_can_use_spell(class_id: u8, spell: u8, book: Option<&ItemInfo>) -> bool {
    if let Some(book) = book {
        let mask = book.required_class_mask();
        if mask == 0 {
            return true;
        }
        return mask & (1u8 << class_id.min(4)) != 0;
    }
    match spell_class(spell) {
        Some(owner) => owner == class_id,
        None => true,
    }
}

/// Envir/Drops/<怪物名>.txt 中的一行掉落：`概率分子/分母 物品名 [数量]`。
#[derive(Clone, Debug, Default)]
pub struct DropEntry {
    pub numerator: i32,
    pub denominator: i32,
    pub item_name: String,
    pub count: u16,
}

#[derive(Clone, Debug, Default)]
pub struct GameEntities {
    pub monsters: HashMap<i32, MonsterInfo>,
    pub npcs: HashMap<i32, NpcInfo>,
    pub npcs_by_map: HashMap<String, Vec<i32>>,
    pub items: HashMap<i32, ItemInfo>,
    pub item_by_name: HashMap<String, i32>,
    /// 每个技能编号对应的第一本技能书物品编号（按 Items 表读取顺序，对应 C# `Envir.GetBook`）。
    pub book_by_spell: HashMap<u16, i32>,
    pub magics: HashMap<u8, MagicInfo>,
    pub drops: HashMap<String, Vec<DropEntry>>,
    /// Envir/NPCs 下的脚本文档，键为 NPC 表脚本字段的规范化路径。
    pub scripts: HashMap<String, NpcScript>,
}

impl GameEntities {
    /// C# `Envir.GetBook`（`Server/MirEnvir/Envir.cs:7018`）：按 `ItemInfoList` 顺序取第一本
    /// `Type == Book && Shape == spell` 的物品；英雄技能书排在普通书之后，因此不会被先取到。
    pub fn book_for_spell(&self, spell: u8) -> Option<&ItemInfo> {
        self.book_by_spell.get(&(spell as u16)).and_then(|id| self.items.get(id))
    }

    /// C# `MagicClassRules.CanUse` 的实体表版本（书按真实数据 `GetBook` 查找）。
    pub fn class_can_use_spell(&self, class_id: u8, spell: u8) -> bool {
        class_can_use_spell(class_id, spell, self.book_for_spell(spell))
    }
}

/// Crystal 的 Spell 枚举：把 Magics 表的英文技能名映射成协议里的 u8。
/// 名称比较忽略大小写、空白与下划线（脚本里 `Half Moon` 与枚举 `HalfMoon` 等价）。
const SPELL_NAMES: &[(&str, u8)] = &[
    ("fencing", 1),
    ("slaying", 2),
    ("thrusting", 3),
    ("halfmoon", 4),
    ("shoulderdash", 5),
    ("twindrakeblade", 6),
    ("entrapment", 7),
    ("flamingsword", 8),
    ("lionroar", 9),
    ("crosshalfmoon", 10),
    ("bladeavalanche", 11),
    ("protectionfield", 12),
    ("rage", 13),
    ("counterattack", 14),
    ("slashingburst", 15),
    ("fury", 16),
    ("immortalskin", 17),
    ("fireball", 31),
    ("repulsion", 32),
    ("electricshock", 33),
    ("greatfireball", 34),
    ("hellfire", 35),
    ("thunderbolt", 36),
    ("teleport", 37),
    ("firebang", 38),
    ("firewall", 39),
    ("lightning", 40),
    ("frostcrunch", 41),
    ("thunderstorm", 42),
    ("magicshield", 43),
    ("turnundead", 44),
    ("vampirism", 45),
    ("icestorm", 46),
    ("flamedisruptor", 47),
    ("mirroring", 48),
    ("flamefield", 49),
    ("blizzard", 50),
    ("magicbooster", 51),
    ("meteorstrike", 52),
    ("icethrust", 53),
    ("fastmove", 54),
    ("stormescape", 55),
    ("healing", 61),
    ("spiritsword", 62),
    ("poisoning", 63),
    ("soulfireball", 64),
    ("summonskeleton", 65),
    ("hiding", 67),
    ("masshiding", 68),
    ("soulshield", 69),
    ("revelation", 70),
    ("blessedarmour", 71),
    ("energyrepulsor", 72),
    ("traphexagon", 73),
    ("purification", 74),
    ("masshealing", 75),
    ("hallucination", 76),
    ("ultimateenhancer", 77),
    ("summonshinsu", 78),
    ("reincarnation", 79),
    ("summonholydeva", 80),
    ("curse", 81),
    ("plague", 82),
    ("poisoncloud", 83),
    ("energyshield", 84),
    ("petenhancer", 85),
    ("healingcircle", 86),
    ("fatalsword", 91),
    ("doubleslash", 92),
    ("haste", 93),
    ("flashdash", 94),
    ("lightbody", 95),
    ("heavenlysword", 96),
    ("fireburst", 97),
    ("trap", 98),
    ("poisonsword", 99),
    ("moonlight", 100),
    ("mpeater", 101),
    ("swiftfeet", 102),
    ("darkbody", 103),
    ("hemorrhage", 104),
    ("crescentslash", 105),
    ("moonmist", 106),
    ("cattongue", 107),
    ("focus", 121),
    ("straightshot", 122),
    ("doubleshot", 123),
    ("explosivetrap", 124),
    ("delayedexplosion", 125),
    ("meditation", 126),
    ("backstep", 127),
    ("elementalshot", 128),
    ("concentration", 129),
    ("stonetrap", 130),
    ("elementalbarrier", 131),
    ("summonvampire", 132),
    ("vampireshot", 133),
    ("summontoad", 134),
    ("poisonshot", 135),
    ("crippleshot", 136),
    ("summonsnakes", 137),
    ("napalmshot", 138),
    ("onewithnature", 139),
    ("bindingshot", 140),
    ("mentalstate", 141),
    ("blink", 151),
    ("portal", 152),
    ("battlecry", 153),
    ("firebounce", 154),
    ("meteorshower", 155),
];

pub fn normalize_spell_key(name: &str) -> String {
    name.chars().filter(|c| !c.is_whitespace() && *c != '_').collect::<String>().to_ascii_lowercase()
}

pub fn spell_pairs() -> &'static [(&'static str, u8)] { SPELL_NAMES }

pub fn spell_value(name: &str) -> u8 {
    let key = normalize_spell_key(name);
    SPELL_NAMES.iter().find(|(n, _)| *n == key).map(|(_, v)| *v).unwrap_or(0)
}

/// 把脚本里的技能名（英文枚举名或中文技能名）解析成 Spell 编号。
pub fn resolve_spell_name(name: &str, magics: &HashMap<u8, MagicInfo>) -> Option<u8> {
    let key = normalize_spell_key(name);
    if key.is_empty() { return None; }
    if let Some((_, id)) = SPELL_NAMES.iter().find(|(n, _)| *n == key) {
        return Some(*id);
    }
    magics.iter().find(|(_, info)| normalize_spell_key(&info.name) == key).map(|(id, _)| *id)
}
fn db_i64(row: &rusqlite::Row<'_>, index: usize) -> i64 {
    row.get::<_, i64>(index)
        .or_else(|_| row.get::<_, f64>(index).map(|v| v as i64))
        .or_else(|_| row.get::<_, String>(index).and_then(|s| s.trim().parse::<i64>().map_err(|_| rusqlite::Error::InvalidQuery)))
        .unwrap_or(0)
}

/// 怪物「外观」列：sqlite 里存的是 `Monster` 枚举名字符串（如 `"Oma"`），
/// 少数旧数据可能是数字；统一还原成 C# `(ushort)BaseImage` 数值。
fn db_monster_image(row: &rusqlite::Row<'_>, index: usize) -> u16 {
    if let Ok(v) = row.get::<_, i64>(index) {
        return v.clamp(0, u16::MAX as i64) as u16;
    }
    if let Ok(text) = row.get::<_, String>(index) {
        let text = text.trim();
        if let Ok(v) = text.parse::<i64>() {
            return v.clamp(0, u16::MAX as i64) as u16;
        }
        if let Some(v) = crate::monster::monster_image_from_name(text) {
            return v;
        }
    }
    0
}

/// 布尔列：`0/1` 整数或 `"true"/"false"` 文本均可；列缺失/为空时返回 `default`。
fn db_bool_or(row: &rusqlite::Row<'_>, index: usize, default: bool) -> bool {
    if let Ok(v) = row.get::<_, i64>(index) {
        return v != 0;
    }
    if let Ok(s) = row.get::<_, String>(index) {
        let t = s.trim();
        if !t.is_empty() {
            return matches!(t.to_ascii_lowercase().as_str(), "1" | "true" | "yes");
        }
    }
    default
}

fn db_str(row: &rusqlite::Row<'_>, index: usize) -> String {
    row.get::<_, String>(index).unwrap_or_default()
}

pub fn game_data_path(root: &Path) -> PathBuf {
    let config_path = root.join("Configs").join("Setup.ini");
    let folder = IniConfig::load(&config_path)
        .map(|c| c.get_or("Database", "SqliteFolder", ".\\Envir").to_string())
        .unwrap_or_else(|_| ".\\Envir".to_string());
    root.join(folder).join("GameData.db")
}

pub fn load_game_entities(root: &Path) -> Result<GameEntities, String> {
    let path = game_data_path(root);
    let conn = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| format!("打开 {} 失败：{e}", path.display()))?;
    let mut entities = GameEntities::default();

    let mut stmt = conn.prepare(
        "SELECT \"怪物编号\",\"怪物名称\",\"外观\",\"AI\",\"效果\",\"等级\",\"光照\",\"视野\",\"经验\", \
         \"属性_最小防御\",\"属性_最大防御\",\"属性_最小攻击\",\"属性_最大攻击\",\"属性_生命上限\", \
         \"攻击速度\",\"移动速度\",\"不死系\",\"属性_最小魔防\",\"属性_最大魔防\",\"属性_魔法躲避\", \
         \"可推动\",\"可驯服\",\"是Boss\",\"属性_准确\",\"属性_敏捷\",\"反隐\" FROM \"Monsters\""
    ).map_err(|e| format!("查询 Monsters 失败：{e}"))?;
    let rows = stmt.query_map([], |row| Ok(MonsterInfo {
        id: db_i64(row, 0) as i32,
        name: db_str(row, 1),
        image: db_monster_image(row, 2),
        ai: db_i64(row, 3) as u8,
        effect: db_i64(row, 4) as u8,
        level: db_i64(row, 5) as u16,
        light: db_i64(row, 6) as u8,
        view: db_i64(row, 7) as i32,
        exp: db_i64(row, 8).max(0) as u32,
        min_ac: db_i64(row, 9) as i32,
        max_ac: db_i64(row, 10) as i32,
        min_dc: db_i64(row, 11) as i32,
        max_dc: db_i64(row, 12) as i32,
        max_hp: db_i64(row, 13).max(1) as i32,
        attack_speed: db_i64(row, 14) as i32,
        move_speed: db_i64(row, 15) as i32,
        undead: db_i64(row, 16) != 0,
        min_mac: db_i64(row, 17) as i32,
        max_mac: db_i64(row, 18) as i32,
        magic_resist: db_i64(row, 19) as i32,
        // C# `MonsterInfo.CanPush = true, CanTame = true` / `IsBoss = false` 为默认值，
        // 数据库列缺失时保持同样的缺省行为。
        can_push: db_bool_or(row, 20, true),
        can_tame: db_bool_or(row, 21, true),
        is_boss: db_bool_or(row, 22, false),
        accuracy: db_i64(row, 23) as i32,
        agility: db_i64(row, 24) as i32,
        cool_eye: db_i64(row, 25) as u8,
    })).map_err(|e| e.to_string())?;
    for row in rows {
        let info = row.map_err(|e| e.to_string())?;
        entities.monsters.insert(info.id, info);
    }

    let mut stmt = conn.prepare(
        "SELECT \"编号\",\"脚本文件\",\"地图编号\",\"地图文件名\",\"X坐标\",\"Y坐标\",\"名称\",\"外观\",\"大地图显示\",\"大地图图标\",\"可传送至\" FROM \"NPCs\""
    ).map_err(|e| format!("查询 NPCs 失败：{e}"))?;
    let rows = stmt.query_map([], |row| Ok(NpcInfo {
        id: db_i64(row, 0) as i32,
        script: db_str(row, 1),
        map_index: db_i64(row, 2) as i32,
        map_file: db_str(row, 3),
        x: db_i64(row, 4) as i32,
        y: db_i64(row, 5) as i32,
        name: db_str(row, 6),
        image: db_i64(row, 7) as u16,
        show_on_big_map: db_i64(row, 8) != 0,
        big_map_icon: db_i64(row, 9) as i32,
        can_teleport_to: db_i64(row, 10) != 0,
    })).map_err(|e| e.to_string())?;
    for row in rows {
        let info = row.map_err(|e| e.to_string())?;
        entities.npcs_by_map.entry(info.map_file.clone()).or_default().push(info.id);
        entities.npcs.insert(info.id, info);
    }

    // 物品表：编号、名称、分类、品级、图像、堆叠、持久、价格、需求限制与全部属性列。
    let mut stmt = conn.prepare(
        "SELECT \"物品编号\",\"物品名称\",\"分类\",\"品级\",\"图像编号\",\"外观\",\"效果\",\"堆叠上限\",\"持久\",\"价格\", \
         \"重量\",\"需要条件类型\",\"需要性别\",\"需要职业\",\"需要条件数值\", \
         \"属性_最小防御\",\"属性_最大防御\",\"属性_最小魔防\",\"属性_最大魔防\", \
         \"属性_最小攻击\",\"属性_最大攻击\",\"属性_最小魔法\",\"属性_最大魔法\", \
         \"属性_最小道术\",\"属性_最大道术\",\"属性_生命上限\",\"属性_魔法上限\", \
         \"属性_准确\",\"属性_敏捷\",\"属性_攻击速度\",\"属性_幸运\", \
         \"属性_背包负重\",\"属性_腕力\",\"属性_穿戴负重\",\"属性_反伤\",\"属性_强度\", \
         \"属性_神圣\",\"属性_冰冻\",\"属性_毒攻\",\"属性_魔法躲避\",\"属性_毒物躲避\", \
         \"属性_生命恢复\",\"属性_魔法恢复\",\"属性_毒物恢复\",\"属性_暴击率\",\"属性_暴击伤害\", \
         \"属性_防御加成%\",\"属性_魔防加成%\",\"属性_攻击加成%\",\"属性_魔法加成%\",\"属性_道术加成%\", \
         \"属性_攻速加成%\",\"属性_生命加成%\",\"属性_魔法值加成%\",\"属性_生命吸取%\", \
         \"镶嵌孔数\",\"需要鉴定\", \
         \"绑定_死亡不掉落\",\"绑定_不可丢弃\",\"绑定_不可出售\",\"绑定_不可存仓\",\"绑定_不可交易\", \
         \"绑定_不可修理\",\"绑定_不可升级\",\"绑定_丢弃销毁\",\"绑定_死亡破碎\",\"绑定_装备绑定\", \
         \"绑定_不可特修\",\"绑定_不可婚戒\",\"绑定_不可租借\",\"绑定_不可分解\",\"绑定_不可邮寄\", \
         \"绑定_英雄不可用\",\"绑定_英雄专用\",\"可挖矿\",\"属性_挖矿速度%\", \
         \"特殊_麻痹\",\"特殊_传送\",\"特殊_净化\",\"特殊_保护\",\"特殊_复活\",\"特殊_神力\", \
         \"特殊_火焰\",\"特殊_治愈\",\"特殊_探测\",\"特殊_技能\",\"特殊_不掉持久\",\"特殊_闪现\" FROM \"Items\""
    ).map_err(|e| format!("查询 Items 失败：{e}"))?;
    let rows = stmt.query_map([], |row| {
        let g = |i: usize| db_i64(row, i) as i32;
        Ok(ItemInfo {
            id: g(0),
            name: db_str(row, 1),
            kind: g(2) as u8,
            grade: g(3) as u8,
            image: g(4) as u16,
            shape: g(5).max(0) as u16,
            effect: g(6).max(0) as u16,
            stack_size: g(7).max(1) as u16,
            durability: g(8) as u16,
            price: g(9).max(0) as u32,
            weight: g(10).clamp(0, u16::MAX as i32) as u16,
            required_type: g(11).clamp(0, 255) as u8,
            required_gender: g(12).clamp(0, 255) as u8,
            required_class: g(13).clamp(0, 255) as u8,
            required_level: g(14),
            min_ac: g(15), max_ac: g(16),
            min_mac: g(17), max_mac: g(18),
            min_dc: g(19), max_dc: g(20),
            min_mc: g(21), max_mc: g(22),
            min_sc: g(23), max_sc: g(24),
            hp: g(25), mp: g(26),
            accuracy: g(27),
            agility: g(28),
            attack_speed: g(29),
            luck: g(30),
            bag_weight: g(31),
            hand_weight: g(32),
            wear_weight: g(33),
            reflect: g(34),
            strength: g(35),
            holy: g(36),
            freezing: g(37),
            poison_attack: g(38),
            magic_resist: g(39),
            poison_resist: g(40),
            health_recovery: g(41),
            spell_recovery: g(42),
            poison_recovery: g(43),
            crit_rate: g(44),
            crit_damage: g(45),
            hp_rate_percent: g(46),
            mp_rate_percent: g(47),
            ac_rate_percent: g(48),
            mac_rate_percent: g(49),
            dc_rate_percent: g(50),
            mc_rate_percent: g(51),
            sc_rate_percent: g(52),
            attack_speed_rate_percent: g(53),
            hp_steal: g(54),
            slots: g(55).clamp(0, 255) as u8,
            need_identify: g(56) != 0,
            bind: {
                let bits = [
                    bind_mode::DONT_DEATHDROP, bind_mode::DONT_DROP, bind_mode::DONT_SELL,
                    bind_mode::DONT_STORE, bind_mode::DONT_TRADE, bind_mode::DONT_REPAIR,
                    bind_mode::DONT_UPGRADE, bind_mode::DESTROY_ON_DROP, bind_mode::BREAK_ON_DEATH,
                    bind_mode::BIND_ON_EQUIP, bind_mode::NO_SREPAIR, bind_mode::NO_WEDDING_RING,
                    bind_mode::UNABLE_TO_RENT, bind_mode::UNABLE_TO_DISASSEMBLE,
                    bind_mode::NO_MAIL, bind_mode::NO_HERO, bind_mode::HERO_ONLY,
                ];
                bits.iter().enumerate().fold(0, |mask, (i, bit)| {
                    if g(57 + i) != 0 { mask | *bit } else { mask }
                })
            },
            can_mine: g(74) != 0,
            mine_rate_percent: g(75),
            special_item_mode: {
                // 列序 = C# `ItemSpecialColumns`（`GameDataSqliteStore.cs:149-160`）。
                let bits = [
                    special_item_mode::PARALIZE, special_item_mode::TELEPORT,
                    special_item_mode::CLEAR_RING, special_item_mode::PROTECTION,
                    special_item_mode::REVIVAL, special_item_mode::MUSCLE,
                    special_item_mode::FLAME, special_item_mode::HEALING,
                    special_item_mode::PROBE, special_item_mode::SKILL,
                    special_item_mode::NO_DURA_LOSS, special_item_mode::BLINK,
                ];
                bits.iter().enumerate().fold(0i16, |mask, (i, bit)| {
                    if g(76 + i) != 0 { mask | *bit } else { mask }
                })
            },
        })
    }).map_err(|e| e.to_string())?;
    for row in rows {
        let info = row.map_err(|e| e.to_string())?;
        entities.item_by_name.insert(info.name.clone(), info.id);
        // C# `ItemInfoList` 按数据库行序追加，`GetBook` 取第一本匹配的书。
        if info.kind == 20 {
            entities.book_by_spell.entry(info.shape).or_insert(info.id);
        }
        entities.items.insert(info.id, info);
    }

    // 技能表：英文名映射为协议 Spell 值，倍率列是浮点。
    let mut stmt = conn.prepare(
        "SELECT \"名称\",\"技能\",\"基础消耗\",\"每级消耗\",\"图标\",\"1级需求\",\"1级等级\", \
         \"2级需求\",\"2级等级\",\"3级需求\",\"3级等级\",\"基础延迟\",\"延迟减免\",\"威力下限\",\"威力追加\", \
         \"魔威下限\",\"魔威追加\",\"倍率基础\",\"倍率追加\",\"射程\" FROM \"Magics\""
    ).map_err(|e| format!("查询 Magics 失败：{e}"))?;
    let rows = stmt.query_map([], |row| {
        let english: String = row.get::<_, String>(1).unwrap_or_default();
        let mult_base: f64 = db_f64(row, 17);
        let mult_add: f64 = db_f64(row, 18);
        Ok(MagicInfo {
            spell: spell_value(english.trim()),
            name: db_str(row, 0),
            base_cost: db_i64(row, 2) as u8,
            level_cost: db_i64(row, 3) as u8,
            icon: db_i64(row, 4) as u8,
            need1: db_i64(row, 5) as u16, level1: db_i64(row, 6) as u8,
            need2: db_i64(row, 7) as u16, level2: db_i64(row, 8) as u8,
            need3: db_i64(row, 9) as u16, level3: db_i64(row, 10) as u8,
            delay: db_i64(row, 11) as i32,
            delay_reduction: db_i64(row, 12) as i32,
            power_min: db_i64(row, 13) as i32, power_add: db_i64(row, 14) as i32,
            magic_min: db_i64(row, 15) as i32, magic_add: db_i64(row, 16) as i32,
            mult_base: mult_base as f32, mult_add: mult_add as f32,
            range: db_i64(row, 19) as u8,
        })
    }).map_err(|e| e.to_string())?;
    for row in rows {
        let info = row.map_err(|e| e.to_string())?;
        if info.spell != 0 {
            entities.magics.insert(info.spell, info);
        }
    }

    // 掉落文件按怪物名分文件；Crystal 默认放在数据库目录（SqliteFolder）下的 Drops 子目录。
    let drop_dir = path.parent().unwrap_or(root).join("Drops");
    if drop_dir.is_dir() {
        if let Ok(entries) = fs::read_dir(&drop_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|s| s.to_str()) != Some("txt") {
                    continue;
                }
                let Some(monster_name) = path.file_stem().and_then(|s| s.to_str()) else { continue };
                let raw = fs::read(&path).unwrap_or_default();
                let text = String::from_utf8_lossy(&raw);
                let mut drops = Vec::new();
                for line in text.lines() {
                    let line = line.trim();
                    if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
                        continue;
                    }
                    let mut parts = line.split_whitespace();
                    let chance = parts.next().unwrap_or("");
                    let Some((num, den)) = chance.split_once('/') else { continue };
                    let (Ok(numerator), Ok(denominator)) = (num.parse::<i32>(), den.parse::<i32>()) else { continue };
                    if denominator <= 0 || numerator <= 0 {
                        continue;
                    }
                    let Some(item_name) = parts.next() else { continue };
                    let count = parts.next().and_then(|v| v.parse::<u16>().ok()).unwrap_or(1).max(1);
                    drops.push(DropEntry {
                        numerator,
                        denominator,
                        item_name: item_name.to_string(),
                        count,
                    });
                }
                if !drops.is_empty() {
                    entities.drops.insert(monster_name.to_string(), drops);
                }
            }
        }
    }
    // NPC 脚本文本（Envir/NPCs 下递归 .txt）。缺失时服务端会退化为简单问候。
    let npc_dir = path.parent().unwrap_or(root).join("NPCs");
    match load_scripts(&npc_dir) {
        Ok(scripts) => entities.scripts = scripts,
        Err(e) => eprintln!("[NPC脚本] 加载失败：{e}"),
    }
    Ok(entities)
}

fn db_f64(row: &rusqlite::Row<'_>, index: usize) -> f64 {
    row.get::<_, f64>(index)
        .or_else(|_| row.get::<_, i64>(index).map(|v| v as f64))
        .unwrap_or(0.0)
}

fn count_table(conn: &Connection, table: &str) -> Result<i64, String> {
    // 表名来自本文件内的固定列表，不接受外部输入。
    let sql = format!("SELECT COUNT(*) FROM \"{table}\"");
    conn.query_row(&sql, [], |row| row.get(0)).map_err(|e| format!("{table}: {e}"))
}

pub fn load_all(root: &Path) -> Result<LoadedData, String> {
    let config_path = root.join("Configs").join("Setup.ini");
    let config = IniConfig::load(&config_path)?;

    let mut stats = GameDataStats::default();
    let database_dir = root.join(config.get_or("Database", "SqliteFolder", ".\\Envir"));
    let db_path = database_dir.join("GameData.db");
    match Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY) {
        Ok(conn) => {
            for table in ["Items", "Monsters", "Magics", "NPCs", "GameShop", "Quests"] {
                match count_table(&conn, table) {
                    Ok(count) => {
                        stats.counts.insert(table.to_string(), count);
                    }
                    Err(e) => stats.errors.push(e),
                }
            }
            if let Ok(mut stmt) = conn.prepare("SELECT \"物品名称\" FROM \"Items\" LIMIT 8") {
                let mut rows = stmt.query([]).ok();
                if let Some(rows) = rows.as_mut() {
                    while let Ok(Some(row)) = rows.next() {
                        if let Ok(name) = row.get::<_, String>(0) {
                            stats.sample_items.push(name);
                        }
                    }
                }
            }
        }
        Err(e) => stats.errors.push(format!("GameData.db: {e}")),
    }

    let map_info_path = database_dir.join("MapInfo.txt");
    let maps = match parse_map_info(&map_info_path) {
        Ok(maps) => maps,
        Err(e) => {
            stats.errors.push(e);
            Vec::new()
        }
    };
    stats.map_entries = maps.len();
    let maps_dir = root.join("Maps");
    stats.map_files = match fs::read_dir(&maps_dir) {
        Ok(entries) => entries.filter(|e| e.as_ref().map(|x| {
            x.path().extension().and_then(|s| s.to_str()) == Some("map")
        }).unwrap_or(false)).count(),
        Err(_) => 0,
    };

    Ok(LoadedData { config, stats, maps })
}

/// 服务端「数据库」菜单支持的表：表名 + 中文菜单标题（对应 C# `Server.MirForms/Database` 编辑器）。
pub const DATA_TABLES: &[(&str, &str)] = &[
    ("Items", "物品数据"),
    ("Monsters", "怪物数据"),
    ("Magics", "技能数据"),
    ("NPCs", "NPC数据"),
    ("Quests", "任务数据"),
];

/// 数据库只读预览：列名、总数与最多 `limit` 行文本值，供服务端窗体列表显示。
#[derive(Clone, Debug, Default)]
pub struct DataTableView {
    pub table: String,
    pub title: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub total: i64,
    pub error: Option<String>,
}

/// 从 `GameData.db` 读取一张表的列表。`search` 非空时对所有列做文本模糊匹配。
/// 表名只允许来自 `DATA_TABLES`，避免菜单传参拼接出任意 SQL。
pub fn query_game_data_table(root: &Path, table: &str, search: &str, limit: usize) -> DataTableView {
    let Some((_, title)) = DATA_TABLES.iter().find(|(name, _)| *name == table) else {
        return DataTableView {
            table: table.to_string(),
            error: Some(format!("不支持的数据表：{table}")),
            ..Default::default()
        };
    };
    let mut view = DataTableView {
        table: table.to_string(),
        title: title.to_string(),
        ..Default::default()
    };
    let path = game_data_path(root);
    let conn = match Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY) {
        Ok(conn) => conn,
        Err(e) => {
            view.error = Some(format!("打开 {} 失败：{e}", path.display()));
            return view;
        }
    };
    let pragma = format!("PRAGMA table_info(\"{table}\")");
    let mut stmt = match conn.prepare(&pragma) {
        Ok(stmt) => stmt,
        Err(e) => {
            view.error = Some(e.to_string());
            return view;
        }
    };
    let columns = match stmt.query_map([], |row| row.get::<_, String>(1)) {
        Ok(rows) => rows.filter_map(|r| r.ok()).collect::<Vec<_>>(),
        Err(e) => {
            view.error = Some(e.to_string());
            return view;
        }
    };
    drop(stmt);
    if columns.is_empty() {
        view.error = Some(format!("{table} 表没有可读字段"));
        return view;
    }
    view.columns = columns.clone();

    let pattern = format!("%{}%", search.trim());
    let filtering = !search.trim().is_empty();
    let where_clause = if filtering {
        format!(
            "WHERE {}",
            columns.iter()
                .map(|c| format!("CAST(\"{c}\" AS TEXT) LIKE ?1"))
                .collect::<Vec<_>>().join(" OR ")
        )
    } else {
        String::new()
    };
    let count_sql = format!("SELECT COUNT(*) FROM \"{table}\" {where_clause}");
    view.total = if filtering {
        conn.query_row(&count_sql, params![pattern], |row| row.get::<_, i64>(0)).unwrap_or(0)
    } else {
        conn.query_row(&count_sql, [], |row| row.get::<_, i64>(0)).unwrap_or(0)
    };

    let select = columns.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(", ");
    let query = if filtering {
        let sql = format!("SELECT {select} FROM \"{table}\" {where_clause} LIMIT ?2");
        conn.prepare(&sql).and_then(|mut stmt| {
            stmt.query(params![pattern, limit as i64])?.mapped(|row| {
                (0..columns.len())
                    .map(|i| row.get_ref(i).map(data_cell_string))
                    .collect::<Result<Vec<_>, _>>()
            }).collect::<Result<Vec<_>, _>>()
        })
    } else {
        let sql = format!("SELECT {select} FROM \"{table}\" LIMIT ?1");
        conn.prepare(&sql).and_then(|mut stmt| {
            stmt.query(params![limit as i64])?.mapped(|row| {
                (0..columns.len())
                    .map(|i| row.get_ref(i).map(data_cell_string))
                    .collect::<Result<Vec<_>, _>>()
            }).collect::<Result<Vec<_>, _>>()
        })
    };
    match query {
        Ok(rows) => view.rows = rows,
        Err(e) => view.error = Some(e.to_string()),
    }
    view
}

fn data_cell_string(value: ValueRef<'_>) -> String {
    match value {
        ValueRef::Null => String::new(),
        ValueRef::Integer(v) => v.to_string(),
        ValueRef::Real(v) => {
            let text = format!("{v:.4}");
            text.trim_end_matches('0').trim_end_matches('.').to_string()
        }
        ValueRef::Text(bytes) => String::from_utf8_lossy(bytes).into_owned(),
        ValueRef::Blob(_) => "<BLOB>".to_string(),
    }
}

/// 地图格子的渲染字段，字段名与 C# `Client.MirObjects.CellInfo` 一致。
/// 每格都保留原始图号/图库槽位，渲染时按 C# `MapControl` 的规则解出 Back/Middle/Front 图层。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MapCell {
    pub back_index: i16,
    pub back_image: i32,
    pub middle_index: i16,
    pub middle_image: i16,
    pub front_index: i16,
    pub front_image: i16,
    pub door_index: u8,
    pub door_offset: u8,
    pub front_anim_frame: u8,
    pub front_anim_tick: u8,
    pub middle_anim_frame: u8,
    pub middle_anim_tick: u8,
    pub tile_anim_image: i16,
    pub tile_anim_offset: i16,
    pub tile_anim_frames: u8,
    pub light: u8,
}

#[derive(Clone, Debug)]
pub struct MapGrid {
    pub width: usize,
    pub height: usize,
    pub walkable: Vec<bool>,
    /// 按 `y * width + x` 索引的格子渲染数据，与 `walkable` 同一布局。
    pub cells: Vec<MapCell>,
}

impl MapGrid {
    /// 地图文件缺失时的兜底网格：按出生点与所有 RESPAWN 点的坐标范围
    /// 构造一个略大的全可走网格，保证刷怪点落格、玩家进图能看见怪，
    /// 而不是退化成 1×1 假格子导致全场无怪（2026-12-17 实际故障）。
    pub fn spawn_fallback(start: Option<(i32, i32)>, spawns: &[SpawnInfo]) -> Self {
        let mut max_x = start.map(|p| p.0).unwrap_or(0);
        let mut max_y = start.map(|p| p.1).unwrap_or(0);
        for s in spawns {
            max_x = max_x.max(s.x + s.spread + 1);
            max_y = max_y.max(s.y + s.spread + 1);
        }
        let width = (max_x.max(64) as usize + 1).min(2048);
        let height = (max_y.max(64) as usize + 1).min(2048);
        Self {
            width,
            height,
            walkable: vec![true; width * height],
            cells: vec![Default::default(); width * height],
        }
    }

    pub fn in_bounds(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && (x as usize) < self.width && (y as usize) < self.height
    }

    pub fn is_walkable(&self, x: i32, y: i32) -> bool {
        if !self.in_bounds(x, y) {
            return false;
        }
        self.walkable[y as usize * self.width + x as usize]
    }

    pub fn cell(&self, x: i32, y: i32) -> Option<&MapCell> {
        if !self.in_bounds(x, y) {
            return None;
        }
        self.cells.get(y as usize * self.width + x as usize)
    }

    pub fn find_walkable(&self, preferred: Option<(i32, i32)>) -> Option<(i32, i32)> {
        if let Some((x, y)) = preferred {
            if self.is_walkable(x, y) {
                return Some((x, y));
            }
        }
        let cx = (self.width / 2) as i32;
        let cy = (self.height / 2) as i32;
        for radius in 0..64 {
            for dy in -radius..=radius {
                for dx in -radius..=radius {
                    let x = cx + dx;
                    let y = cy + dy;
                    if self.is_walkable(x, y) {
                        return Some((x, y));
                    }
                }
            }
        }
        self.walkable.iter().position(|v| *v).map(|i| {
            ((i % self.width) as i32, (i / self.width) as i32)
        })
    }
}

fn u16at(b: &[u8], offset: usize) -> Result<u16, String> {
    let bytes = b.get(offset..offset + 2)
        .ok_or_else(|| format!("地图文件在偏移 {offset} 处截断"))?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn i32at(b: &[u8], offset: usize) -> Result<i32, String> {
    let bytes = b.get(offset..offset + 4)
        .ok_or_else(|| format!("地图文件在偏移 {offset} 处截断"))?;
    Ok(i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn i16at(b: &[u8], offset: usize) -> Result<i16, String> {
    Ok(u16at(b, offset)? as i16)
}

fn byte(b: &[u8], offset: usize) -> Result<u8, String> {
    b.get(offset).copied().ok_or_else(|| format!("地图文件在偏移 {offset} 处截断"))
}

fn detect_type(b: &[u8]) -> u8 {
    if b.len() < 24 {
        return 0;
    }
    if b[2] == 0x43 && b[3] == 0x23 {
        return 100;
    }
    if b[0] == 0 {
        return 5;
    }
    if b[0] == 0x0F && b[5] == 0x53 && b[14] == 0x33 {
        return 6;
    }
    if b[0] == 0x15 && b[4] == 0x32 && b[6] == 0x41 && b[19] == 0x31 {
        return 4;
    }
    if b[0] == 0x10 && b[2] == 0x61 && b[7] == 0x31 && b[14] == 0x31 {
        return 1;
    }
    if b[4] == 0x0F || (b[4] == 0x03 && b[18] == 0x0D && b[19] == 0x0A) {
        let w = b[0] as usize + ((b[1] as usize) << 8);
        let h = b[2] as usize + ((b[3] as usize) << 8);
        return if b.len() > 52 + w * h * 14 { 3 } else { 2 };
    }
    if b[0] == 0x0D && b[1] == 0x4C && b[7] == 0x20 && b[11] == 0x6D {
        return 7;
    }
    0
}

pub fn parse_map_bytes(b: &[u8]) -> Result<MapGrid, String> {
    let kind = detect_type(b);
    let (width, height, cell_size, offset): (usize, usize, usize, usize) = match kind {
        100 => {
            if b[0] != 1 || b[1] != 0 {
                return Err("只支持 v1 的 0x43 0x23 地图".into());
            }
            (u16at(b, 4)? as usize, u16at(b, 6)? as usize, 26, 8)
        }
        1 => {
            let xor = u16at(b, 23)?;
            let w = (u16at(b, 21)? ^ xor) as usize;
            let h = (u16at(b, 25)? ^ xor) as usize;
            (w, h, 15, 54)
        }
        2 => (u16at(b, 0)? as usize, u16at(b, 2)? as usize, 14, 52),
        3 => (u16at(b, 0)? as usize, u16at(b, 2)? as usize, 36, 52),
        4 => {
            let xor = u16at(b, 33)?;
            ((u16at(b, 31)? ^ xor) as usize, (u16at(b, 35)? ^ xor) as usize, 14, 64)
        }
        5 => {
            let w = u16at(b, 22)? as usize;
            let h = u16at(b, 24)? as usize;
            let skip = 28 + 3 * ((w / 2) + (w % 2)) * (h / 2);
            (w, h, 14, skip)
        }
        6 => (u16at(b, 16)? as usize, u16at(b, 18)? as usize, 20, 40),
        7 => (u16at(b, 21)? as usize, u16at(b, 25)? as usize, 15, 54),
        _ => (u16at(b, 0)? as usize, u16at(b, 2)? as usize, 12, 52),
    };

    if width == 0 || height == 0 || width > 4096 || height > 4096 {
        return Err(format!("地图尺寸非法：{width}x{height}"));
    }
    if offset + width * height * cell_size > b.len() {
        return Err(format!(
            "地图数据长度不足：类型 {kind}，{width}x{height}，需要 {} 字节，实际 {}",
            width * height * cell_size + offset,
            b.len()
        ));
    }

    let mut walkable = vec![true; width * height];
    let mut cells = vec![MapCell::default(); width * height];
    let xor = if kind == 1 || kind == 4 { u16at(b, if kind == 1 { 23 } else { 33 })? } else { 0 };
    for x in 0..width {
        for y in 0..height {
            let base = offset + (x * height + y) * cell_size;
            let mut cell = MapCell::default();
            let blocked = match kind {
                100 => {
                    // 自定义格式 v1（0.map 等）：26 字节/格，字段顺序同 C# LoadMapType100。
                    cell.back_index = i16at(b, base)?;
                    cell.back_image = i32at(b, base + 2)?;
                    cell.middle_index = i16at(b, base + 6)?;
                    cell.middle_image = i16at(b, base + 8)?;
                    cell.front_index = i16at(b, base + 10)?;
                    cell.front_image = i16at(b, base + 12)?;
                    cell.door_index = byte(b, base + 14)? & 0x7F;
                    cell.door_offset = byte(b, base + 15)?;
                    cell.front_anim_frame = byte(b, base + 16)?;
                    cell.front_anim_tick = byte(b, base + 17)?;
                    cell.middle_anim_frame = byte(b, base + 18)?;
                    cell.middle_anim_tick = byte(b, base + 19)?;
                    cell.tile_anim_image = i16at(b, base + 20)?;
                    cell.tile_anim_offset = i16at(b, base + 22)?;
                    cell.tile_anim_frames = byte(b, base + 24)?;
                    cell.light = byte(b, base + 25)?;
                    (cell.back_image & 0x2000_0000) != 0
                        || (cell.front_image as u16 & 0x8000) != 0
                }
                1 => {
                    // 2010 异或格式（3.map 等）：15 字节/格，同 C# LoadMapType1。
                    cell.back_index = 0;
                    cell.back_image = i32at(b, base)? ^ 0xAA38_AA38u32 as i32;
                    cell.middle_index = 1;
                    cell.middle_image = (u16at(b, base + 4)? ^ xor) as i16;
                    cell.front_image = (u16at(b, base + 6)? ^ xor) as i16;
                    cell.door_index = byte(b, base + 8)? & 0x7F;
                    cell.door_offset = byte(b, base + 9)?;
                    cell.front_anim_frame = byte(b, base + 10)?;
                    cell.front_anim_tick = byte(b, base + 11)?;
                    let mut fi = byte(b, base + 12)? as i16 + 2;
                    if fi == 102 { fi = 90; }
                    if fi >= 255 { fi = -1; }
                    cell.front_index = fi;
                    cell.light = byte(b, base + 13)?;
                    (cell.back_image & 0x2000_0000) != 0
                        || (cell.front_image as u16 & 0x8000) != 0
                }
                2 | 3 => {
                    // 传奇 2 经典格式（14/36 字节）：同 C# LoadMapType2/3。
                    let mut bi = i16at(b, base)?;
                    if (bi as u16 & 0x8000) != 0 {
                        bi = ((bi as u16 & 0x7FFF) | 0x2000) as i16;
                    }
                    cell.back_image = bi as i32;
                    cell.middle_image = i16at(b, base + 2)?;
                    cell.front_image = i16at(b, base + 4)?;
                    cell.door_index = byte(b, base + 6)? & 0x7F;
                    cell.door_offset = byte(b, base + 7)?;
                    cell.front_anim_frame = byte(b, base + 8)?;
                    cell.front_anim_tick = byte(b, base + 9)?;
                    cell.front_index = byte(b, base + 10)? as i16 + 120;
                    cell.light = byte(b, base + 11)?;
                    cell.back_index = byte(b, base + 12)? as i16 + 100;
                    cell.middle_index = byte(b, base + 13)? as i16 + 110;
                    if kind == 3 {
                        cell.tile_anim_image = i16at(b, base + 14)?;
                        cell.tile_anim_frames = byte(b, base + 21)?;
                        cell.tile_anim_offset = i16at(b, base + 22)?;
                    }
                    let _ = cell.back_index;
                    (u16at(b, base)? & 0x8000) != 0
                        || (u16at(b, base + 2)? & 0x8000) != 0
                        || (u16at(b, base + 4)? & 0x8000) != 0
                }
                4 => {
                    cell.back_image = (u16at(b, base)? ^ xor) as i16 as i32;
                    cell.middle_index = 1;
                    cell.middle_image = (u16at(b, base + 2)? ^ xor) as i16;
                    cell.front_image = (u16at(b, base + 4)? ^ xor) as i16;
                    cell.door_index = byte(b, base + 6)? & 0x7F;
                    cell.door_offset = byte(b, base + 7)?;
                    cell.front_anim_frame = byte(b, base + 8)?;
                    cell.front_anim_tick = byte(b, base + 9)?;
                    cell.front_index = byte(b, base + 10)? as i16 + 2;
                    cell.light = byte(b, base + 11)?;
                    if ((cell.back_image as u16) & 0x8000) != 0 {
                        cell.back_image = ((cell.back_image as u16 & 0x7FFF) | 0x2000) as i16 as i32;
                    }
                    (u16at(b, base)? & 0x8000) != 0
                        || (u16at(b, base + 2)? & 0x8000) != 0
                        || ((u16at(b, base + 4)? ^ xor) & 0x8000) != 0
                }
                5 | 6 => {
                    // Mir3 地图：渲染字段同 C# LoadMapType5/6（主要供地图切换后显示）。
                    let flags = byte(b, base)?;
                    if kind == 5 {
                        // 格式 5 的每格数据落在 14 字节内（同 C# LoadMapType5 的 rest 段）。
                        cell.middle_anim_frame = byte(b, base + 1)?;
                        let faf = byte(b, base + 2)?;
                        cell.front_anim_frame = if faf == 255 { 0 } else { faf & 0x8F };
                        let fi = byte(b, base + 3)?;
                        cell.front_index = if fi != 255 { fi as i16 + 200 } else { -1 };
                        let mi = byte(b, base + 4)?;
                        cell.middle_index = if mi != 255 { mi as i16 + 200 } else { -1 };
                        cell.middle_image = (u16at(b, base + 5)? + 1) as i16;
                        cell.front_image = (u16at(b, base + 7)? + 1) as i16;
                        if cell.front_image == 1 && cell.front_index == 200 { cell.front_index = -1; }
                        cell.light = byte(b, base + 12)? & 0x0F;
                        if flags & 0x02 != 2 { cell.front_image = (cell.front_image as u16 | 0x8000) as i16; }
                    } else {
                        let bi = byte(b, base + 1)?;
                        let mi = byte(b, base + 2)?;
                        let fi = byte(b, base + 3)?;
                        cell.back_index = if bi != 255 { bi as i16 + 300 } else { -1 };
                        cell.middle_index = if mi != 255 { mi as i16 + 300 } else { -1 };
                        cell.front_index = if fi != 255 { fi as i16 + 300 } else { -1 };
                        cell.back_image = i16at(b, base + 4)? as i32 + 1;
                        cell.middle_image = i16at(b, base + 6)? + 1;
                        cell.front_image = i16at(b, base + 8)? + 1;
                        if cell.front_image == 1 && cell.front_index == 200 { cell.front_index = -1; }
                        cell.middle_anim_frame = byte(b, base + 10)?;
                        let faf = byte(b, base + 11)?;
                        cell.front_anim_frame = if faf == 255 { 0 } else if faf > 0x0F { faf & 0x0F } else { faf };
                        cell.middle_anim_tick = 1;
                        cell.front_anim_tick = 1;
                        cell.light = byte(b, base + 12)? & 0x0F;
                        if flags & 0x01 != 1 { cell.back_image |= 0x2000_0000; }
                        if flags & 0x02 != 2 { cell.front_image = (cell.front_image as u16 | 0x8000) as i16; }
                    }
                    flags & 0x01 != 1 || flags & 0x02 != 2
                }
                7 => {
                    cell.back_index = 0;
                    cell.back_image = i32at(b, base)?;
                    cell.middle_index = 1;
                    cell.middle_image = i16at(b, base + 4)?;
                    cell.front_image = i16at(b, base + 6)?;
                    cell.door_index = byte(b, base + 8)? & 0x7F;
                    cell.door_offset = byte(b, base + 9)?;
                    cell.front_anim_frame = byte(b, base + 10)?;
                    cell.front_anim_tick = byte(b, base + 11)?;
                    cell.front_index = byte(b, base + 12)? as i16 + 2;
                    cell.light = byte(b, base + 13)?;
                    if (cell.back_image & 0x8000) != 0 {
                        cell.back_image = (cell.back_image & 0x7FFF) | 0x2000_0000;
                    }
                    (u16at(b, base)? & 0x8000) != 0 || (u16at(b, base + 6)? & 0x8000) != 0
                }
                _ => {
                    // 旧式 12 字节格式（同 C# LoadMapType0）。
                    cell.back_index = 0;
                    cell.back_image = i16at(b, base)? as i32;
                    cell.middle_index = 1;
                    cell.middle_image = i16at(b, base + 2)?;
                    cell.front_image = i16at(b, base + 4)?;
                    cell.door_index = byte(b, base + 6)? & 0x7F;
                    cell.door_offset = byte(b, base + 7)?;
                    cell.front_anim_frame = byte(b, base + 8)?;
                    cell.front_anim_tick = byte(b, base + 9)?;
                    cell.front_index = byte(b, base + 10)? as i16 + 2;
                    cell.light = byte(b, base + 11)?;
                    if ((cell.back_image as u16) & 0x8000) != 0 {
                        cell.back_image = ((cell.back_image as u16 & 0x7FFF) | 0x2000) as i16 as i32;
                    }
                    (u16at(b, base)? & 0x8000) != 0
                        || (u16at(b, base + 2)? & 0x8000) != 0
                        || (u16at(b, base + 4)? & 0x8000) != 0
                }
            };
            walkable[y * width + x] = !blocked;
            cells[y * width + x] = cell;
        }
    }
    Ok(MapGrid { width, height, walkable, cells })
}

pub fn load_map_grid(maps_dir: &Path, file: &str) -> Result<MapGrid, String> {
    let path = maps_dir.join(format!("{file}.map"));
    let bytes = fs::read(&path).map_err(|e| format!("读取 {} 失败：{e}", path.display()))?;
    parse_map_bytes(&bytes)
}

pub fn map_file_path(root: &Path, file: &str) -> PathBuf {
    root.join("Maps").join(format!("{file}.map"))
}

/// 读取服务端提示文案（C# `Settings.Load` 的 `General/Language` → `Localization\<Language>.json`
/// → `GameLanguage.LoadServerLanguage`）。中文文案以真实运行目录的 `Localization/Chinese.json`
/// 的 `Text` 对象为准；文件缺失时返回空表，调用方回退到内置英文键名。
pub fn load_localization(root: &Path) -> HashMap<String, String> {
    let language = IniConfig::load(&root.join("Configs").join("Setup.ini")).ok()
        .map(|config| config.get_or("General", "Language", "Chinese").trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "Chinese".to_string());
    let path = root.join("Localization").join(format!("{language}.json"));
    let Ok(raw) = fs::read(&path) else {
        return HashMap::new();
    };
    let text = String::from_utf8_lossy(&raw);
    parse_text_map(text.trim_start_matches('\u{feff}'))
}

/// 解析 C# `TextMap` JSON（`{"Text": {"Key": "文案", ...}, "Enum": {...}}`）里的 `Text` 映射。
/// 只接受扁平字符串对象，值支持标准 JSON 转义（含 `\uXXXX` 与代理对）。
pub fn parse_text_map(json: &str) -> HashMap<String, String> {
    let chars: Vec<char> = json.chars().collect();
    let mut out = HashMap::new();
    let Some(key_pos) = json.find("\"Text\"") else {
        return out;
    };
    let mut i = json[..key_pos].chars().count() + "\"Text\"".chars().count();
    skip_json_ws(&chars, &mut i);
    if chars.get(i) != Some(&':') {
        return out;
    }
    i += 1;
    skip_json_ws(&chars, &mut i);
    if chars.get(i) != Some(&'{') {
        return out;
    }
    i += 1;
    loop {
        skip_json_ws(&chars, &mut i);
        match chars.get(i) {
            None => break,
            Some('}') => break,
            Some(',') => {
                i += 1;
                continue;
            }
            Some('"') => {}
            Some(_) => {
                i += 1;
                continue;
            }
        }
        let Some(key) = parse_json_string(&chars, &mut i) else {
            break;
        };
        skip_json_ws(&chars, &mut i);
        if chars.get(i) != Some(&':') {
            break;
        }
        i += 1;
        skip_json_ws(&chars, &mut i);
        let Some(value) = parse_json_string(&chars, &mut i) else {
            break;
        };
        out.insert(key, value);
    }
    out
}

fn skip_json_ws(chars: &[char], i: &mut usize) {
    while *i < chars.len() && chars[*i].is_whitespace() {
        *i += 1;
    }
}

fn parse_json_string(chars: &[char], i: &mut usize) -> Option<String> {
    while *i < chars.len() && chars[*i] != '"' {
        *i += 1;
    }
    if *i >= chars.len() {
        return None;
    }
    *i += 1;
    let mut out = String::new();
    while *i < chars.len() {
        let c = chars[*i];
        *i += 1;
        match c {
            '"' => return Some(out),
            '\\' => {
                let escape = *chars.get(*i)?;
                *i += 1;
                match escape {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'b' => out.push('\u{0008}'),
                    'f' => out.push('\u{000C}'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'u' => {
                        let hi = read_json_hex4(chars, i)?;
                        if (0xD800..=0xDBFF).contains(&hi)
                            && chars.get(*i) == Some(&'\\')
                            && chars.get(*i + 1) == Some(&'u')
                        {
                            *i += 2;
                            let lo = read_json_hex4(chars, i)?;
                            let code = 0x10000 + (((hi - 0xD800) as u32) << 10) + (lo.wrapping_sub(0xDC00) as u32);
                            out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
                        } else {
                            out.push(char::from_u32(hi as u32).unwrap_or('\u{FFFD}'));
                        }
                    }
                    other => out.push(other),
                }
            }
            other => out.push(other),
        }
    }
    None
}

fn read_json_hex4(chars: &[char], i: &mut usize) -> Option<u16> {
    let mut value = 0u16;
    for _ in 0..4 {
        let digit = chars.get(*i)?.to_digit(16)? as u16;
        value = (value << 4) | digit;
        *i += 1;
    }
    Some(value)
}

/// C# `BuffType`（`Shared/Enums.cs:1336-1416`）。
pub mod buff_type {
    pub const NONE: u8 = 0;
    // Magics
    pub const TEMPORAL_FLUX: u8 = 1;
    pub const HIDING: u8 = 2;
    pub const HASTE: u8 = 3;
    pub const SWIFT_FEET: u8 = 4;
    pub const FURY: u8 = 5;
    pub const SOUL_SHIELD: u8 = 6;
    pub const BLESSED_ARMOUR: u8 = 7;
    pub const LIGHT_BODY: u8 = 8;
    pub const ULTIMATE_ENHANCER: u8 = 9;
    pub const PROTECTION_FIELD: u8 = 10;
    pub const RAGE: u8 = 11;
    pub const CURSE: u8 = 12;
    pub const MOON_LIGHT: u8 = 13;
    pub const DARK_BODY: u8 = 14;
    pub const CONCENTRATION: u8 = 15;
    pub const VAMPIRE_SHOT: u8 = 16;
    pub const POISON_SHOT: u8 = 17;
    pub const COUNTER_ATTACK: u8 = 18;
    pub const MENTAL_STATE: u8 = 19;
    pub const ENERGY_SHIELD: u8 = 20;
    pub const MAGIC_BOOSTER: u8 = 21;
    pub const PET_ENHANCER: u8 = 22;
    pub const IMMORTAL_SKIN: u8 = 23;
    pub const MAGIC_SHIELD: u8 = 24;
    pub const ELEMENTAL_BARRIER: u8 = 25;
    // Monster
    pub const HORNED_ARCHER_BUFF: u8 = 50;
    pub const COLD_ARCHER_BUFF: u8 = 51;
    pub const GENERAL_MEOW_MEOW_SHIELD: u8 = 52;
    pub const RHINO_PRIEST_DEBUFF: u8 = 53;
    pub const POWER_BEAD_BUFF: u8 = 54;
    pub const HORNED_WARRIOR_SHIELD: u8 = 55;
    pub const HORNED_COMMANDER_SHIELD: u8 = 56;
    pub const BLINDNESS: u8 = 57;
    // Special
    pub const GAME_MASTER: u8 = 100;
    pub const GENERAL: u8 = 101;
    pub const EXP: u8 = 102;
    pub const DROP: u8 = 103;
    pub const GOLD: u8 = 104;
    pub const BAG_WEIGHT: u8 = 105;
    pub const TRANSFORM: u8 = 106;
    pub const LOVER: u8 = 107;
    pub const MENTEE: u8 = 108;
    pub const MENTOR: u8 = 109;
    pub const GUILD: u8 = 110;
    pub const PRISON: u8 = 111;
    pub const RESTED: u8 = 112;
    pub const SKILL: u8 = 113;
    pub const CLEAR_RING: u8 = 114;
    pub const NEWBIE: u8 = 115;
    // Stats
    pub const IMPACT: u8 = 200;
    pub const MAGIC: u8 = 201;
    pub const TAOIST: u8 = 202;
    pub const STORM: u8 = 203;
    pub const HEALTH_AID: u8 = 204;
    pub const MANA_AID: u8 = 205;
    pub const DEFENCE: u8 = 206;
    pub const MAGIC_DEFENCE: u8 = 207;
    pub const WONDER_DRUG: u8 = 208;
    pub const KNAPSACK: u8 = 209;
}

/// C# `PoisonType`（`Shared/Enums.cs:1012-1026`，位标志）。
pub mod poison_type {
    pub const NONE: u16 = 0;
    pub const GREEN: u16 = 1;
    pub const RED: u16 = 2;
    pub const SLOW: u16 = 4;
    pub const FROZEN: u16 = 8;
    pub const STUN: u16 = 16;
    pub const PARALYSIS: u16 = 32;
    pub const DELAYED_EXPLOSION: u16 = 64;
    pub const BLEEDING: u16 = 128;
    pub const LR_PARALYSIS: u16 = 256;
    pub const BLINDNESS: u16 = 512;
    pub const DAZED: u16 = 1024;
}

/// C# `BuffStackType`（`Shared/Enums.cs:1418-1428`）。
pub mod buff_stack {
    pub const NONE: u8 = 0;
    pub const RESET_DURATION: u8 = 1;
    pub const STACK_DURATION: u8 = 2;
    pub const STACK_STAT: u8 = 3;
    pub const STACK_STAT_AND_DURATION: u8 = 4;
    pub const INFINITE: u8 = 5;
    pub const RESET_STAT: u8 = 6;
    pub const RESET_STAT_AND_DURATION: u8 = 7;
}

/// C# `BuffProperty`（`Shared/Enums.cs:1396-1406`）。
pub mod buff_property {
    pub const NONE: u8 = 0;
    pub const REMOVE_ON_DEATH: u8 = 1;
    pub const REMOVE_ON_EXIT: u8 = 2;
    pub const DEBUFF: u8 = 4;
    pub const PAUSE_IN_SAFE_ZONE: u8 = 8;
}

/// C# `BuffInfo`（`Server/MirDatabase/BuffInfo.cs:6-16`）：由 `BuffInfo.Load()` 硬编码的表。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BuffInfo {
    pub buff_type: u8,
    pub stack_type: u8,
    pub properties: u8,
    pub icon: i32,
    pub visible: bool,
}

impl BuffInfo {
    pub fn has_property(&self, flag: u8) -> bool {
        self.properties & flag != 0
    }
}

const fn bi(buff_type: u8, stack_type: u8, properties: u8, visible: bool) -> BuffInfo {
    BuffInfo { buff_type, stack_type, properties, icon: 0, visible }
}

/// 对应 C# `BuffInfo.Load()`（`BuffInfo.cs:19-84`）的完整硬编码表，顺序与 C# 一致。
/// 注：`GameMaster` 的 `Visible` 取 `Settings.GameMasterEffect` 默认值 `false`（`Settings.cs:303`）。
pub const BUFF_INFOS: &[BuffInfo] = &[
    // Magics
    bi(buff_type::TEMPORAL_FLUX, buff_stack::RESET_DURATION, 0, false),
    bi(buff_type::HIDING, buff_stack::RESET_DURATION, 0, false),
    bi(buff_type::HASTE, buff_stack::RESET_DURATION, 0, false),
    bi(buff_type::SWIFT_FEET, buff_stack::RESET_DURATION, 0, true),
    bi(buff_type::FURY, buff_stack::RESET_DURATION, 0, true),
    bi(buff_type::SOUL_SHIELD, buff_stack::RESET_DURATION, 0, false),
    bi(buff_type::BLESSED_ARMOUR, buff_stack::RESET_DURATION, 0, false),
    bi(buff_type::LIGHT_BODY, buff_stack::RESET_DURATION, 0, false),
    bi(buff_type::ULTIMATE_ENHANCER, buff_stack::RESET_STAT_AND_DURATION, 0, false),
    bi(buff_type::PROTECTION_FIELD, buff_stack::RESET_DURATION, 0, false),
    bi(buff_type::RAGE, buff_stack::RESET_DURATION, 0, false),
    bi(buff_type::CURSE, buff_stack::RESET_DURATION,
        buff_property::REMOVE_ON_DEATH | buff_property::DEBUFF, false),
    bi(buff_type::MOON_LIGHT, buff_stack::RESET_DURATION, 0, true),
    bi(buff_type::DARK_BODY, buff_stack::RESET_DURATION, 0, true),
    bi(buff_type::CONCENTRATION, buff_stack::RESET_DURATION, 0, false),
    bi(buff_type::VAMPIRE_SHOT, buff_stack::RESET_DURATION, 0, true),
    bi(buff_type::POISON_SHOT, buff_stack::RESET_DURATION, 0, true),
    bi(buff_type::COUNTER_ATTACK, buff_stack::RESET_DURATION, 0, true),
    bi(buff_type::MENTAL_STATE, buff_stack::INFINITE, 0, false),
    bi(buff_type::ENERGY_SHIELD, buff_stack::RESET_DURATION, 0, true),
    bi(buff_type::MAGIC_BOOSTER, buff_stack::RESET_DURATION, 0, true),
    bi(buff_type::PET_ENHANCER, buff_stack::RESET_DURATION, 0, true),
    bi(buff_type::IMMORTAL_SKIN, buff_stack::RESET_DURATION, 0, true),
    bi(buff_type::MAGIC_SHIELD, buff_stack::RESET_DURATION, 0, false),
    bi(buff_type::ELEMENTAL_BARRIER, buff_stack::RESET_DURATION, 0, false),
    // Monsters
    bi(buff_type::HORNED_ARCHER_BUFF, buff_stack::RESET_DURATION, 0, true),
    bi(buff_type::COLD_ARCHER_BUFF, buff_stack::RESET_DURATION, 0, true),
    bi(buff_type::GENERAL_MEOW_MEOW_SHIELD, buff_stack::RESET_DURATION, 0, true),
    bi(buff_type::RHINO_PRIEST_DEBUFF, buff_stack::RESET_DURATION, buff_property::DEBUFF, false),
    bi(buff_type::POWER_BEAD_BUFF, buff_stack::RESET_DURATION, 0, true),
    bi(buff_type::HORNED_WARRIOR_SHIELD, buff_stack::RESET_DURATION, 0, true),
    bi(buff_type::HORNED_COMMANDER_SHIELD, buff_stack::RESET_DURATION, 0, true),
    bi(buff_type::BLINDNESS, buff_stack::RESET_DURATION,
        buff_property::REMOVE_ON_DEATH | buff_property::DEBUFF, false),
    // Special
    bi(buff_type::GAME_MASTER, buff_stack::INFINITE, 0, false),
    bi(buff_type::MENTEE, buff_stack::INFINITE, 0, false),
    bi(buff_type::MENTOR, buff_stack::INFINITE, 0, false),
    bi(buff_type::GUILD, buff_stack::INFINITE, 0, false),
    bi(buff_type::SKILL, buff_stack::INFINITE, 0, false),
    bi(buff_type::CLEAR_RING, buff_stack::INFINITE, 0, false),
    bi(buff_type::TRANSFORM, buff_stack::NONE, 0, false),
    bi(buff_type::LOVER, buff_stack::INFINITE, buff_property::REMOVE_ON_EXIT, false),
    bi(buff_type::RESTED, buff_stack::RESET_DURATION, 0, false),
    bi(buff_type::PRISON, buff_stack::NONE, 0, false),
    bi(buff_type::GENERAL, buff_stack::NONE, 0, false),
    bi(buff_type::NEWBIE, buff_stack::INFINITE, buff_property::REMOVE_ON_EXIT, false),
    // Stats
    bi(buff_type::EXP, buff_stack::STACK_DURATION, buff_property::PAUSE_IN_SAFE_ZONE, false),
    bi(buff_type::DROP, buff_stack::STACK_DURATION, buff_property::PAUSE_IN_SAFE_ZONE, false),
    bi(buff_type::GOLD, buff_stack::STACK_DURATION, buff_property::PAUSE_IN_SAFE_ZONE, false),
    bi(buff_type::BAG_WEIGHT, buff_stack::STACK_DURATION, 0, false),
    bi(buff_type::IMPACT, buff_stack::STACK_DURATION, 0, false),
    bi(buff_type::MAGIC, buff_stack::STACK_DURATION, 0, false),
    bi(buff_type::TAOIST, buff_stack::STACK_DURATION, 0, false),
    bi(buff_type::STORM, buff_stack::STACK_DURATION, 0, false),
    bi(buff_type::HEALTH_AID, buff_stack::STACK_DURATION, 0, false),
    bi(buff_type::MANA_AID, buff_stack::STACK_DURATION, 0, false),
    bi(buff_type::DEFENCE, buff_stack::STACK_DURATION, 0, false),
    bi(buff_type::MAGIC_DEFENCE, buff_stack::STACK_DURATION, 0, false),
    bi(buff_type::WONDER_DRUG, buff_stack::STACK_DURATION, 0, false),
    bi(buff_type::KNAPSACK, buff_stack::STACK_DURATION, 0, false),
];

/// 查 Buff 静态信息（C# `Envir.GetBuffInfo`）。未知类型返回 `None`。
pub fn buff_info(buff_type: u8) -> Option<&'static BuffInfo> {
    BUFF_INFOS.iter().find(|b| b.buff_type == buff_type)
}

/// `Stats`（C# `Shared/Data/Stat.cs:96-167`）里与 Rust `CharacterDerived` 对应的键。
pub mod stat {
    pub const MIN_AC: u8 = 0;
    pub const MAX_AC: u8 = 1;
    pub const MIN_MAC: u8 = 2;
    pub const MAX_MAC: u8 = 3;
    pub const MIN_DC: u8 = 4;
    pub const MAX_DC: u8 = 5;
    pub const MIN_MC: u8 = 6;
    pub const MAX_MC: u8 = 7;
    pub const MIN_SC: u8 = 8;
    pub const MAX_SC: u8 = 9;
    pub const ACCURACY: u8 = 10;
    pub const AGILITY: u8 = 11;
    pub const HP: u8 = 12;
    pub const MP: u8 = 13;
    pub const ATTACK_SPEED: u8 = 14;
    pub const LUCK: u8 = 15;
    pub const BAG_WEIGHT: u8 = 16;
    pub const HAND_WEIGHT: u8 = 17;
    pub const WEAR_WEIGHT: u8 = 18;
    pub const REFLECT: u8 = 19;
    pub const STRONG: u8 = 20;
    pub const HOLY: u8 = 21;
    pub const FREEZING: u8 = 22;
    pub const POISON_ATTACK: u8 = 23;
    pub const MAGIC_RESIST: u8 = 30;
    pub const POISON_RESIST: u8 = 31;
    pub const HEALTH_RECOVERY: u8 = 32;
    pub const SPELL_RECOVERY: u8 = 33;
    pub const POISON_RECOVERY: u8 = 34;
    pub const CRITICAL_RATE: u8 = 35;
    pub const CRITICAL_DAMAGE: u8 = 36;
    pub const MAX_AC_RATE_PERCENT: u8 = 40;
    pub const MAX_MAC_RATE_PERCENT: u8 = 41;
    pub const MAX_DC_RATE_PERCENT: u8 = 42;
    pub const MAX_MC_RATE_PERCENT: u8 = 43;
    pub const MAX_SC_RATE_PERCENT: u8 = 44;
    pub const ATTACK_SPEED_RATE_PERCENT: u8 = 45;
    pub const HP_RATE_PERCENT: u8 = 46;
    pub const MP_RATE_PERCENT: u8 = 47;
    pub const HP_DRAIN_RATE_PERCENT: u8 = 48;
    pub const EXP_RATE_PERCENT: u8 = 100;
    pub const ITEM_DROP_RATE_PERCENT: u8 = 101;
    pub const GOLD_DROP_RATE_PERCENT: u8 = 102;
    /// C# `Stat.MineRatePercent`：挖矿产出几率加成（`Next(100) < DropRate + MineRatePercent`）。
    pub const MINE_RATE_PERCENT: u8 = 103;
    pub const SKILL_GAIN_MULTIPLIER: u8 = 107;
    pub const DAMAGE_REDUCTION_PERCENT: u8 = 124;
    /// C# `Stat.ManaPenaltyPercent`：全部技能额外蓝耗百分比（MagicBooster/EnergyShield 等 Buff）。
    pub const MANA_PENALTY_PERCENT: u8 = 127;
    /// C# `Stat.TeleportManaPenaltyPercent`：传送类技能（Teleport/Blink/StormEscape）额外蓝耗百分比。
    pub const TELEPORT_MANA_PENALTY_PERCENT: u8 = 128;
    pub const ENERGY_SHIELD_PERCENT: u8 = 125;
    pub const ENERGY_SHIELD_HP_GAIN: u8 = 126;
}

pub const CONQUEST_GUARD: u8 = 0;
pub const CONQUEST_GATE: u8 = 1;
pub const CONQUEST_WALL: u8 = 2;

/// `Envir/ConquestInfoList.txt` 中的单座城设施（GUARD/GATE/WALL 细节行）。
#[derive(Clone, Debug)]
pub struct ConquestFacilityInfo {
    pub kind: u8,
    pub index: i32,
    pub x: i32,
    pub y: i32,
    pub mob_index: i32,
    pub name: String,
    pub repair_cost: i32,
}

/// `Envir/ConquestInfoList.txt` 中的单座城配置（对应 C# `ConquestInfo`）。
#[derive(Clone, Debug, Default)]
pub struct ConquestInfo {
    pub index: i32,
    pub name: String,
    pub map: i32,
    pub palace: i32,
    pub start_hour: i32,
    pub war_length: i32,
    pub facilities: Vec<ConquestFacilityInfo>,
}

/// 解析 C# 的 `Envir/ConquestInfoList.txt`（忽略 `//` 与 `;` 注释）。
/// 头部行为 `[Conquest N] KEY(VALUE) ...`，细节行为 `GUARD|GATE|WALL(编号|X|Y|怪物|名字|修理费)`。
pub fn parse_conquest_info_list(path: &Path) -> Result<Vec<ConquestInfo>, String> {
    let text = fs::read_to_string(path)
        .map_err(|e| format!("读取 {} 失败：{e}", path.display()))?;
    let mut out = Vec::new();
    for raw in text.lines() {
        let line = raw.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with("//") || line.starts_with(';') {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[').and_then(|s| s.find(']').map(|end| &s[..end])) {
            let mut parts = rest.split_whitespace();
            if !parts.next().map(|w| w.eq_ignore_ascii_case("Conquest")).unwrap_or(false) {
                continue;
            }
            let Some(index) = parts.next().and_then(|v| v.parse::<i32>().ok()) else { continue };
            let mut info = ConquestInfo { index, ..Default::default() };
            let attrs = line[line.find(']').map(|e| e + 1).unwrap_or(line.len())..].trim();
            for token in attrs.split_whitespace() {
                let Some((key, val)) = token.split_once('(')
                    .and_then(|(k, v)| v.strip_suffix(')').map(|v| (k, v))) else { continue };
                match key.to_ascii_uppercase().as_str() {
                    "NAME" => info.name = val.to_string(),
                    "MAP" => info.map = val.parse().unwrap_or(0),
                    "PALACE" => info.palace = val.parse().unwrap_or(0),
                    "STARTHOUR" => info.start_hour = val.parse().unwrap_or(0),
                    "WARLENGTH" => info.war_length = val.parse().unwrap_or(0),
                    _ => {}
                }
            }
            out.push(info);
            continue;
        }
        let Some((tag, body)) = line.split_once('(') else { continue };
        let Some(body) = body.strip_suffix(')') else { continue };
        let kind = match tag.to_ascii_uppercase().as_str() {
            "GUARD" => CONQUEST_GUARD,
            "GATE" => CONQUEST_GATE,
            "WALL" => CONQUEST_WALL,
            _ => continue,
        };
        let fields: Vec<&str> = body.split('|').collect();
        if fields.len() < 6 { continue; }
        if let Some(info) = out.last_mut() {
            info.facilities.push(ConquestFacilityInfo {
                kind,
                index: fields[0].parse().unwrap_or(0),
                x: fields[1].parse().unwrap_or(0),
                y: fields[2].parse().unwrap_or(0),
                mob_index: fields[3].parse().unwrap_or(0),
                name: fields[4].to_string(),
                repair_cost: fields[5].parse().unwrap_or(0),
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_mine_sets_reads_mines_ini() {
        // C# `Settings.LoadMines`：节 `Mine{i}` 以 SpotRegenRate!=255 为判据，
        // 产出段以 `D{j}-MinSlot != 255` 结束；键缺失回退 MineSet 构造默认。
        let dir = std::env::temp_dir().join(format!("rustcrystal-mines-test-{}", std::process::id()));
        fs::create_dir_all(dir.join("Configs")).unwrap();
        let ini = "\
[Mine0]
Name=测试矿区
SpotRegenRate=7
MaxStones=60
HitRate=30
DropRate=15
TotalSlots=50
D0-ItemName=金矿
D0-MinSlot=1
D0-MaxSlot=2
D0-MinDura=3
D0-MaxDura=16
D0-BonusChance=20
D0-MaxBonusDura=10
D1-ItemName=银矿
D1-MinSlot=3
D1-MaxSlot=20
D2-MinSlot=255

[Mine1]
SpotRegenRate=5

[Mine2]
SpotRegenRate=255
";
        fs::write(dir.join("Configs").join("Mines.ini"), ini).unwrap();
        let sets = load_mine_sets(&dir);
        assert_eq!(sets.len(), 2, "Mine2 的 SpotRegenRate=255 应终止节循环");
        assert_eq!(sets[0].name, "测试矿区");
        assert_eq!(sets[0].spot_regen_rate, 7);
        assert_eq!(sets[0].max_stones, 60);
        assert_eq!(sets[0].hit_rate, 30);
        assert_eq!(sets[0].drop_rate, 15);
        assert_eq!(sets[0].total_slots, 50);
        assert_eq!(sets[0].drops.len(), 2, "D2-MinSlot=255 应终止产出段循环");
        assert_eq!(sets[0].drops[0].item_name, "金矿");
        assert_eq!((sets[0].drops[0].min_slot, sets[0].drops[0].max_slot), (1, 2));
        assert_eq!((sets[0].drops[0].min_dura, sets[0].drops[0].max_dura), (3, 16));
        assert_eq!((sets[0].drops[0].bonus_chance, sets[0].drops[0].max_bonus_dura), (20, 10));
        assert_eq!(sets[0].drops[1].item_name, "银矿");
        // 缺失键回退 C# `MineSet` 默认（BonusChance=0/MaxBonusDura=1 为 C# MineDrop 字段默认，
        // 但 LoadMines 以 255 为读取缺省——按 C# 行为取 255）。
        assert_eq!((sets[0].drops[1].bonus_chance, sets[0].drops[1].max_bonus_dura), (255, 255));
        // Mine1 只有 SpotRegenRate：其余键回退 MineSet 构造默认（5/80/25/10/100）。
        assert_eq!(sets[1].name, "");
        assert_eq!((sets[1].max_stones, sets[1].hit_rate), (80, 25));
        assert_eq!((sets[1].drop_rate, sets[1].total_slots), (10, 100));
        assert!(sets[1].drops.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_mine_sets_falls_back_to_defaults_when_missing() {
        // C# `LoadMines`：文件不存在时加入两套默认矿区（MineSet(1)/MineSet(2)）。
        let dir = std::env::temp_dir().join(format!("rustcrystal-mines-none-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let sets = load_mine_sets(&dir);
        let defaults = default_mine_sets();
        assert_eq!(sets.len(), 2);
        assert_eq!(sets[0].name, defaults[0].name);
        assert_eq!(sets[0].total_slots, defaults[0].total_slots);
        assert_eq!(sets[0].drops.len(), 4);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn loads_existing_crystal_data() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let data = load_all(&root).unwrap();
        assert!(data.stats.count("Items") > 1000, "物品表应读到真实数据");
        assert!(data.maps.len() > 100, "MapInfo.txt 应读到地图条目");
        assert!(data.maps.iter().any(|m| m.start.is_some()), "应能解析出生安全区");
    }

    #[test]
    fn spawn_fallback_covers_spawn_points_and_start() {
        use crate::data::{MapGrid, SpawnInfo};
        let spawns = vec![
            SpawnInfo { x: 288, y: 616, spread: 40, ..Default::default() },
            SpawnInfo { x: 100, y: 90, spread: 5, ..Default::default() },
        ];
        let grid = MapGrid::spawn_fallback(Some((288, 616)), &spawns);
        // 出生点与刷怪点都必须在兜底网格内且可走。
        assert!(grid.is_walkable(288, 616));
        assert!(grid.is_walkable(100, 90));
        assert!(grid.is_walkable(288 + 40, 616 + 40));
        assert!(grid.width > 300 && grid.height > 650);
    }

    #[test]
    fn loads_monsters_npcs_and_spawns() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let entities = load_game_entities(&root).unwrap();
        assert!(entities.monsters.len() > 500, "怪物表应读到真实数据");
        assert!(entities.npcs.len() > 300, "NPC 表应读到真实数据");
        assert!(entities.monsters.get(&29).is_some(), "比奇省刷怪应能找到怪物 29");
        // 「外观」列是枚举名字符串，必须还原成数值（母鸡 = Hen = 3，半兽人 = Oma = 9）。
        assert_eq!(entities.monsters.get(&29).map(|m| m.image), Some(3));
        assert_eq!(entities.monsters.get(&48).map(|m| m.image), Some(9));
        assert!(entities.monsters.values().any(|m| m.image > 0), "怪物外观不应全为 0");
        assert!(entities.npcs_by_map.get("0").is_some(), "比奇省应有 NPC");
        assert!(entities.scripts.len() > 100, "应读到 NPC 脚本文档");

        let maps = parse_map_info(&root.join("Envir").join("MapInfo.txt")).unwrap();
        let bichuan = maps.iter().find(|m| m.file == "0").unwrap();
        assert!(!bichuan.no_teleport, "比奇省不应有 NOTELEPORT");
        let arena = maps.iter().find(|m| m.index == 22).expect("0137 竞技之地");
        assert!(arena.no_teleport, "0137 竞技之地带 NOTELEPORT 标记");
        assert!(!bichuan.spawns.is_empty(), "MapInfo.txt 应解析出 RESPAWN 刷怪点");
        assert!(bichuan.spawns.iter().all(|s| s.interval >= 1));
        let all_spawns: Vec<&SpawnInfo> = maps.iter().flat_map(|m| m.spawns.iter()).collect();
        assert!(all_spawns.iter().any(|s| s.count > 80), "Count 不应被旧上限 80 截断");
        assert!(all_spawns.iter().any(|s| s.spread > 200), "Spread 不应被旧上限 200 截断");
        assert!(bichuan.spawns.iter().any(|s| s.x == 331 && s.y == 215 && s.count == 0),
            "Count=0 的刷怪点不应被抬成 1");
        let guard_route = bichuan.spawns.iter()
            .find(|s| s.route == "BichonWall/Guard-NorthEast")
            .expect("ROUTE[...] 后缀应解析到 SpawnInfo.route");
        assert_eq!((guard_route.x, guard_route.y), (353, 238));
        assert_eq!(guard_route.index, 345);
        assert_eq!(guard_route.direction, 0);
        // 其余刷怪点的 random_delay 应解析自第 7 个字段（现有数据均为 0）。
        assert!(bichuan.spawns.iter().all(|s| s.random_delay == 0));
        assert!(!bichuan.spawns.iter().any(|s| s.save_respawn_time));
    }

    #[test]
    fn parse_spawn_reads_random_delay_and_optional_suffix() {
        let spawn = parse_spawn("350,200,29,5,25,15,3,4,12 TICKS(7) SAVETIME", 0).unwrap();
        assert_eq!((spawn.x, spawn.y, spawn.monster_id), (350, 200, 29));
        assert_eq!((spawn.count, spawn.spread), (5, 25));
        assert_eq!((spawn.interval, spawn.random_delay), (15, 3));
        assert_eq!((spawn.direction, spawn.index), (4, 12));
        assert_eq!(spawn.respawn_ticks, 7);
        assert!(spawn.save_respawn_time);
        let route = parse_spawn("353,238,502,1,0,0,0,0,345 ROUTE[BichonWall/Guard-NorthEast]", 0).unwrap();
        assert_eq!(route.route, "BichonWall/Guard-NorthEast");
        assert_eq!((route.interval, route.random_delay, route.index), (1, 0, 345));
    }

    #[test]
    fn loads_patrol_routes_from_crystal_routes_directory() {
        // 路线文件格式：`x,y` 或 `x,y,停留毫秒`（C# RouteInfo.FromText）。
        assert_eq!(parse_route_line("353,238"), Some(RoutePoint { x: 353, y: 238, delay_ms: 0 }));
        assert_eq!(parse_route_line("266,190,300000"),
            Some(RoutePoint { x: 266, y: 190, delay_ms: 300_000 }));
        assert_eq!(parse_route_line("  10 , 20 , "), Some(RoutePoint { x: 10, y: 20, delay_ms: 0 }));
        assert_eq!(parse_route_line("// 注释"), None);
        assert_eq!(parse_route_line("abc,1"), None);
        assert_eq!(parse_route_line(""), None);

        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let routes_dir = root.join("Envir").join("Routes");
        let guard = load_route(&routes_dir, "BichonWall/Guard-NorthEast");
        assert_eq!(guard, vec![
            RoutePoint { x: 353, y: 238, delay_ms: 0 },
            RoutePoint { x: 390, y: 201, delay_ms: 0 },
            RoutePoint { x: 393, y: 204, delay_ms: 0 },
            RoutePoint { x: 356, y: 241, delay_ms: 0 },
        ]);
        let archer = load_route(&routes_dir, "BichonWall/Archer-NorthEast");
        assert_eq!(archer.len(), 5, "弓箭护卫路线应有 5 个点");
        assert_eq!(archer[0], RoutePoint { x: 266, y: 190, delay_ms: 0 });
        assert_eq!(archer[4], RoutePoint { x: 266, y: 190, delay_ms: 300_000 },
            "路线点停留时间单位为毫秒，应原样保留");
        assert!(load_route(&routes_dir, "NoSuch/Route").is_empty(), "缺失路线文件返回空列表");
        assert!(load_route(&routes_dir, "").is_empty());
    }

    #[test]
    fn dist_server_carries_npc_scripts() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("dist").join("server");
        if !root.join("Envir/NPCs/传送员/传送员.txt").exists() { return; }
        let entities = load_game_entities(&root).unwrap();
        assert!(entities.scripts.len() > 100, "发布目录应带上 NPC 脚本文档");
        assert!(crate::scripts::lookup(&entities.scripts, "传送员/传送员").is_some(),
            "发布目录应能按数据库脚本字段找到传送员脚本");
    }

    #[test]
    fn query_game_data_table_reads_all_server_database_views() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        for (table, title) in DATA_TABLES {
            let view = query_game_data_table(&root, table, "", 5);
            assert!(view.error.is_none(), "{title} 查询失败：{:?}", view.error);
            assert!(!view.columns.is_empty(), "{title} 应有列名");
            assert!(view.total > 0, "{title} 应有数据");
            assert!(!view.rows.is_empty(), "{title} 应返回预览行");
            assert_eq!(view.rows[0].len(), view.columns.len());
        }
        let items = query_game_data_table(&root, "Items", "木剑", 20);
        assert!(items.rows.iter().any(|row| row.iter().any(|v| v.contains("木剑"))));
        let unknown = query_game_data_table(&root, "BadTable", "", 5);
        assert!(unknown.error.is_some());
    }

    #[test]
    fn item_bind_flags_and_need_identify_load_from_real_gamedb() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let entities = load_game_entities(&root).unwrap();
        // 神秘头盔（120）需要鉴定；赤血魔剑（1256）装备绑定 + 死亡不掉落。
        let helmet = entities.items.get(&120).expect("神秘头盔 120 应在真实物品表");
        assert_eq!(helmet.name, "神秘头盔");
        assert!(helmet.need_identify, "NeedIdentify=1 应读到");
        assert_eq!(helmet.bind, 0);
        let sword = entities.items.get(&1256).expect("赤血魔剑 1256 应在真实物品表");
        assert_eq!(sword.name, "赤血魔剑");
        assert!(!sword.need_identify);
        assert_ne!(sword.bind & bind_mode::BIND_ON_EQUIP, 0, "装备绑定位应读到");
        assert_ne!(sword.bind & bind_mode::DONT_DEATHDROP, 0, "死亡不掉落位应读到");
        assert_eq!(sword.bind & bind_mode::DONT_TRADE, 0, "未设置不可交易位");
        // 真实数据中存在镶嵌孔数的物品（ItemInfo.Slots）。
        assert!(entities.items.values().any(|i| i.slots > 0), "应读到镶嵌孔数 > 0 的物品");
    }

    #[test]
    fn loads_items_magics_and_drops() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let entities = load_game_entities(&root).unwrap();
        assert!(entities.items.len() > 1000, "物品表应读到真实数据");
        assert!(entities.items.get(&658).map(|i| i.name.as_str()) == Some("金创药(小)"));
        assert!(entities.item_by_name.get("木剑") == Some(&221));
        // 纸娃娃外观列：武器/衣服的 Shape（选图库索引）与 Effect（翅膀/发光特效）。
        let sword = entities.items.get(&221).unwrap();
        assert_eq!((sword.shape, sword.effect), (0, 0), "木剑 外观/效果");
        assert_eq!(entities.items.get(&1).map(|i| (i.shape, i.effect)), Some((13, 0)), "祈祷之刃");
        assert_eq!(entities.items.get(&317).map(|i| (i.shape, i.effect)), Some((1, 0)), "布衣(男)");
        assert_eq!(entities.items.get(&45).map(|i| (i.shape, i.effect)), Some((10, 2)), "天龙不死圣铠");
        assert!(entities.magics.len() > 80, "技能表应读到真实数据");
        assert!(entities.magics.get(&31).is_some(), "火球术应映射到 Spell=31");
        assert!(entities.magics.get(&31).unwrap().base_cost > 0);
        assert!(!entities.drops.is_empty(), "应读到 Envir/Drops 掉落文件");
        let drops = entities.drops.values().find(|v| v.iter().any(|e| e.item_name == "Gold"));
        assert!(drops.is_some(), "掉落文件里应有 Gold 条目");
        // 掉落文件里的物品名应能映射到真实物品（验证 PICK_UP 时不会掉空）。
        let mut resolved = 0;
        for entries in entities.drops.values() {
            for entry in entries.iter().take(3) {
                if entry.item_name.eq_ignore_ascii_case("gold") { continue; }
                if entities.item_by_name.contains_key(entry.item_name.trim()) { resolved += 1; }
            }
        }
        assert!(resolved > 20, "掉落物品名应能映射到 Items 表，实际 {resolved}");
    }

    #[test]
    fn parses_bichuan_and_map_3() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release").join("Maps");
        for name in ["0", "3"] {
            let bytes = fs::read(root.join(format!("{name}.map"))).unwrap();
            let grid = parse_map_bytes(&bytes).unwrap();
            assert!(grid.width > 100 && grid.height > 100, "{name}.map 尺寸解析错误");
            assert!(grid.walkable.iter().any(|v| *v), "{name}.map 没有可走格");
            assert_eq!(grid.cells.len(), grid.walkable.len(), "{name}.map 格子渲染表长度不一致");
        }

        // 比奇省 0.map（v100 / 26 字节格）：核对 C# LoadMapType100 的字段位置与图号分布。
        let bytes = fs::read(root.join("0.map")).unwrap();
        let grid = parse_map_bytes(&bytes).unwrap();
        let cell = *grid.cell(10, 10).unwrap();
        assert_eq!(cell.back_index, 0);
        assert_eq!(cell.back_image & 0x1FFF_FFFF, 0x73E, "BackImage 去掉可走位后应是 Tiles 图号+1");
        assert_ne!(cell.back_image & 0x2000_0000, 0, "该格可走标志位应保留");
        assert_eq!(cell.middle_index, 1);
        assert_eq!(cell.middle_image, 0);
        assert_eq!(cell.front_index, 2);
        assert_eq!(cell.front_image, 0);
        let mut backed = 0usize;
        let mut fronted = 0usize;
        let mut tall_front = 0usize;
        for y in 0..grid.height {
            for x in 0..grid.width {
                let c = *grid.cell(x as i32, y as i32).unwrap();
                if (c.back_image & 0x1FFF_FFFF) > 0 { backed += 1; }
                let f = (c.front_image as u16 & 0x7FFF) as i32 - 1;
                if f >= 0 && c.front_index >= 0 { fronted += 1; }
                if c.front_index == 2 && (0..9999).contains(&f) { tall_front += 1; }
            }
        }
        assert!(backed > 200_000, "0.map 应有大量地面图块，实际 {backed}");
        assert!(fronted > 10_000, "0.map 应有大量前景物体，实际 {fronted}");
        assert!(tall_front > 5_000, "0.map 应有 Objects 前景，实际 {tall_front}");

        // 盟重省 3.map（v1 异或格式 / 15 字节格）：BackImage 已按 0xAA38AA38 解异或。
        let bytes = fs::read(root.join("3.map")).unwrap();
        let grid = parse_map_bytes(&bytes).unwrap();
        let mut xor_backed = 0usize;
        let mut with_front = 0usize;
        for y in 0..grid.height {
            for x in 0..grid.width {
                let c = *grid.cell(x as i32, y as i32).unwrap();
                if (c.back_image & 0x1FFF_FFFF) > 0 { xor_backed += 1; }
                if ((c.front_image as u16) & 0x7FFF) > 0 { with_front += 1; }
            }
        }
        assert!(xor_backed > 100_000, "3.map 地面图块数量异常：{xor_backed}");
        assert!(with_front > 10_000, "3.map 前景物体数量异常：{with_front}");
    }

    #[test]
    fn guard_ai_and_database_records_match_original_monsters() {
        assert!(is_guard_ai(6) && is_guard_ai(57) && is_guard_ai(58) && is_guard_ai(113));
        assert!(!is_guard_ai(1));
        assert!(is_invulnerable_guard_ai(57));

        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..").join("Crystal").join("Build").join("Server").join("Release");
        let entities = load_game_entities(&root).unwrap();
        let sword = entities.monsters.get(&502).expect("比奇_卫士应在数据库中");
        assert_eq!(sword.ai, 6);
        assert_eq!(sword.image, crate::monster::monster_image_from_name("Guard").unwrap());
        assert_eq!(sword.max_hp, 999_999);
        let archer = entities.monsters.get(&503).expect("比奇_弓箭护卫应在数据库中");
        assert_eq!(archer.ai, 57);
        assert_eq!(archer.image, crate::monster::monster_image_from_name("ArcherGuard").unwrap());
        assert_eq!(archer.name, "比奇_弓箭护卫");
    }

    #[test]
    fn spell_classes_and_magic_class_rules_match_csharp() {
        // C# Shared/SpellClasses.cs：五职业分段映射，自定义/地图事件不归属任何职业。
        assert_eq!(spell_class(1), Some(0));
        assert_eq!(spell_class(17), Some(0));
        assert_eq!(spell_class(31), Some(1));
        assert_eq!(spell_class(55), Some(1));
        assert_eq!(spell_class(61), Some(2));
        assert_eq!(spell_class(66), None);
        assert_eq!(spell_class(86), Some(2));
        assert_eq!(spell_class(91), Some(3));
        assert_eq!(spell_class(107), Some(3));
        assert_eq!(spell_class(121), Some(4));
        assert_eq!(spell_class(141), Some(4));
        assert_eq!(spell_class(151), None);
        assert_eq!(spell_class(200), None);

        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..").join("Crystal").join("Build").join("Server").join("Release");
        let entities = load_game_entities(&root).unwrap();
        // C# Envir.GetBook：按 Items 行序取第一本匹配的书（普通书 973 先于英雄书 1641）。
        let book = entities.book_for_spell(1).expect("技能 1 应有技能书");
        assert_eq!(book.id, 973);
        assert_eq!(book.name, "基本剑术");
        assert!(!book.is_hero_book());
        let hero = entities.items.get(&1641).expect("英雄基本剑术");
        assert!(hero.is_hero_book());
        assert!(!entities.items.get(&973).unwrap().is_hero_book());
        // 真实数据：基本剑术需职业=战士、等级 7。
        assert!(entities.class_can_use_spell(0, 1));
        assert!(!entities.class_can_use_spell(1, 1));
        assert!(!entities.class_can_use_spell(2, 1));
        // 稀有度/真实性抽查：火球术(31) 书为法师专修。
        let fire = entities.book_for_spell(31).expect("火球术技能书");
        assert_eq!(fire.name, "火球术");
        assert!(entities.class_can_use_spell(1, 31));
        assert!(!entities.class_can_use_spell(0, 31));
        // 无书 + 枚举映射兜底；自定义技能（151）无书且不属任何职业 → 保留。
        assert!(class_can_use_spell(2, 151, None));
        assert!(class_can_use_spell(1, 36, None));
        assert!(!class_can_use_spell(0, 36, None));
        // 书的存在职业位掩码为 0（数据不可信）时保留。
        let mut invalid = entities.book_for_spell(31).unwrap().clone();
        invalid.required_class = 100; // 100 + 0 = 0 位掩码
        assert!(class_can_use_spell(0, 31, Some(&invalid)));
    }

    #[test]
    fn server_localization_loads_real_chinese_text_map() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..").join("Crystal").join("Build").join("Server").join("Release");
        let text = load_localization(&root);
        assert!(text.len() > 500, "Chinese.json 应读到完整提示文案，实际 {}", text.len());
        assert_eq!(text.get("LowLevel").map(String::as_str), Some("你的等级不足。"));
        assert_eq!(text.get("WarriorsCannotUseItem").map(String::as_str), Some("战士不能使用该物品。"));
        assert_eq!(text.get("WizardsCannotUseItem").map(String::as_str), Some("法师不能使用该物品。"));
        assert_eq!(text.get("TaoistsCannotUseItem").map(String::as_str), Some("道士不能使用该物品。"));
        assert_eq!(text.get("AssassinsCannotUseItem").map(String::as_str), Some("刺客无法使用该物品。"));
        assert_eq!(text.get("ArchersCannotUseItem").map(String::as_str), Some("弓箭手无法使用该物品。"));
        assert_eq!(text.get("NotFemale").map(String::as_str), Some("你不是女性角色。"));
        assert_eq!(text.get("YouNotEnoughAC").map(String::as_str), Some("你的物理防御不足。"));
        assert_eq!(text.get("YouNoBaseSC").map(String::as_str), Some("你的基础道术攻击不足。"));
        // 转义与代理对解析。
        let parsed = parse_text_map(r#"{"Text":{"A":"x\"y\\z\n","B":"\u4f60\u597d","C":"\ud83d\ude00"},"Enum":{}}"#);
        assert_eq!(parsed.get("A").map(String::as_str), Some("x\"y\\z\n"));
        assert_eq!(parsed.get("B").map(String::as_str), Some("你好"));
        assert_eq!(parsed.get("C").map(String::as_str), Some("😀"));
        // 缺失目录时返回空表，不 panic。
        assert!(load_localization(Path::new("Z:/definitely-not-exists")).is_empty());
    }

    #[test]
    fn buff_info_table_matches_csharp_buff_load() {
        // 对照 `Server/MirDatabase/BuffInfo.cs:19-84` 的硬编码表。
        assert_eq!(BUFF_INFOS.len(), 59);
        let magic_shield = buff_info(buff_type::MAGIC_SHIELD).expect("魔法盾 BuffInfo");
        assert_eq!((magic_shield.stack_type, magic_shield.visible), (buff_stack::RESET_DURATION, false));
        assert_eq!(magic_shield.properties, buff_property::NONE);
        let energy_shield = buff_info(buff_type::ENERGY_SHIELD).unwrap();
        assert!(energy_shield.visible, "EnergyShield 在 C# 表中 Visible=true");
        let ultimate = buff_info(buff_type::ULTIMATE_ENHANCER).unwrap();
        assert_eq!(ultimate.stack_type, buff_stack::RESET_STAT_AND_DURATION);
        assert_eq!(buff_info(buff_type::MENTAL_STATE).unwrap().stack_type, buff_stack::INFINITE);
        let curse = buff_info(buff_type::CURSE).unwrap();
        assert!(curse.has_property(buff_property::REMOVE_ON_DEATH));
        assert!(curse.has_property(buff_property::DEBUFF));
        let exp = buff_info(buff_type::EXP).unwrap();
        assert_eq!(exp.stack_type, buff_stack::STACK_DURATION);
        assert!(exp.has_property(buff_property::PAUSE_IN_SAFE_ZONE));
        assert!(!buff_info(buff_type::GOLD).unwrap().has_property(buff_property::DEBUFF));
        assert_eq!(buff_info(buff_type::LOVER).unwrap().properties, buff_property::REMOVE_ON_EXIT);
        assert_eq!(buff_info(buff_type::TRANSFORM).unwrap().stack_type, buff_stack::NONE);
        assert_eq!(buff_type::IMPACT, 200);
        assert_eq!(buff_type::KNAPSACK, 209);
        assert_eq!(buff_type::BLINDNESS, 57);
        assert!(buff_info(99).is_none(), "未知 Buff 类型返回 None");
        // BuffType 枚举值与 `Stat` 键不能串。
        assert_eq!(stat::CRITICAL_DAMAGE, 36);
        assert_eq!(stat::HP_RATE_PERCENT, 46);
        assert_eq!(stat::ENERGY_SHIELD_HP_GAIN, 126);
    }

    #[test]
    fn conquest_info_list_matches_real_sabuk_config() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release");
        let conquests = parse_conquest_info_list(
            &root.join("Envir").join("ConquestInfoList.txt")
        ).unwrap();
        assert_eq!(conquests.len(), 1);
        let sabuk = &conquests[0];
        assert_eq!(sabuk.index, 1);
        assert_eq!(sabuk.name, "沙巴克");
        assert_eq!((sabuk.map, sabuk.palace, sabuk.start_hour, sabuk.war_length),
                   (172, 245, 18, 30));
        assert_eq!(sabuk.facilities.len(), 16);
        assert_eq!(sabuk.facilities.iter().filter(|f| f.kind == CONQUEST_GUARD).count(), 12);
        assert_eq!(sabuk.facilities.iter().filter(|f| f.kind == CONQUEST_GATE).count(), 1);
        assert_eq!(sabuk.facilities.iter().filter(|f| f.kind == CONQUEST_WALL).count(), 3);
        let gate = sabuk.facilities.iter().find(|f| f.kind == CONQUEST_GATE).unwrap();
        assert_eq!((gate.index, gate.mob_index, gate.repair_cost), (1, 568, 1000));
        assert_eq!(sabuk.facilities.iter()
            .find(|f| f.kind == CONQUEST_WALL && f.index == 1).unwrap().name, "南墙壁");
    }
}
