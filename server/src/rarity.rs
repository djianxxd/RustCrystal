//! 怪物稀有度（对应 C# `Settings.LoadMonsterRarity` + `MonsterRarityData` +
//! `MonsterObject.ApplyMonsterTypeBonuses` / 掉落加成）。
//!
//! 配置来自 `Configs/MonsterRarity.ini`：
//! `[General] Enabled / UncommonChancePercent / RareChancePercent / EliteChancePercent`，
//! `[Uncommon] / [Rare] / [Elite]` 下的倍率与掉落加成百分比。缺失或非法值回退到
//! C# 默认值，不影响其它配置项。

use rustcrystal_common::data::{IniConfig, MonsterInfo};
use std::path::Path;

/// 稀有度等级（与 C# `MonsterType` 及协议 `ObjectMonsterPacket.rarity` 一致）。
pub const RARITY_NORMAL: u8 = 0;
pub const RARITY_UNCOMMON: u8 = 1;
pub const RARITY_RARE: u8 = 2;
pub const RARITY_ELITE: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RarityProfile {
    pub hp: f64,
    pub defense: f64,
    pub damage: f64,
    pub exp: f64,
    pub gold: f64,
    pub item_drop_bonus: i32,
    pub gold_drop_bonus: i32,
}

impl RarityProfile {
    const NORMAL: Self = Self {
        hp: 1.0, defense: 1.0, damage: 1.0, exp: 1.0, gold: 1.0,
        item_drop_bonus: 0, gold_drop_bonus: 0,
    };
    const UNCOMMON: Self = Self {
        hp: 1.25, defense: 1.15, damage: 1.15, exp: 1.20, gold: 1.25,
        item_drop_bonus: 15, gold_drop_bonus: 15,
    };
    const RARE: Self = Self {
        hp: 1.60, defense: 1.30, damage: 1.35, exp: 1.60, gold: 1.75,
        item_drop_bonus: 35, gold_drop_bonus: 35,
    };
    const ELITE: Self = Self {
        hp: 2.25, defense: 1.55, damage: 1.65, exp: 2.20, gold: 2.50,
        item_drop_bonus: 75, gold_drop_bonus: 75,
    };
}

#[derive(Clone, Debug, PartialEq)]
pub struct MonsterRarity {
    pub enabled: bool,
    /// 概率百分比（0..=100；C# 默认 3.0 / 0.75 / 0.1）。
    pub uncommon_chance: f64,
    pub rare_chance: f64,
    pub elite_chance: f64,
    /// 索引 0 普通 / 1 罕见 / 2 稀有 / 3 精英。
    pub profiles: [RarityProfile; 4],
}

impl Default for MonsterRarity {
    fn default() -> Self {
        Self {
            enabled: true,
            uncommon_chance: 3.0,
            rare_chance: 0.75,
            elite_chance: 0.1,
            profiles: [
                RarityProfile::NORMAL,
                RarityProfile::UNCOMMON,
                RarityProfile::RARE,
                RarityProfile::ELITE,
            ],
        }
    }
}

impl MonsterRarity {
    /// 读取 `<root>/Configs/MonsterRarity.ini`；缺失时用默认配置。
    pub fn load(root: &Path) -> Self {
        let path = root.join("Configs").join("MonsterRarity.ini");
        match IniConfig::load(&path) {
            Ok(config) => Self::from_config(&config),
            Err(_) => Self::default(),
        }
    }

    pub fn from_config(config: &IniConfig) -> Self {
        let mut rarity = Self::default();
        rarity.enabled = config.bool("General", "Enabled", rarity.enabled);
        rarity.uncommon_chance = read_percent(config, "UncommonChancePercent", rarity.uncommon_chance);
        rarity.rare_chance = read_percent(config, "RareChancePercent", rarity.rare_chance);
        rarity.elite_chance = read_percent(config, "EliteChancePercent", rarity.elite_chance);
        rarity.profiles[1] = read_profile(config, "Uncommon", rarity.profiles[1]);
        rarity.profiles[2] = read_profile(config, "Rare", rarity.profiles[2]);
        rarity.profiles[3] = read_profile(config, "Elite", rarity.profiles[3]);
        rarity
    }

    pub fn profile(&self, rarity: u8) -> RarityProfile {
        self.profiles.get(rarity as usize).copied().unwrap_or(RarityProfile::NORMAL)
    }

    /// 按 `0..10000` 的随机值掷稀有度（C# `MonsterRarityData.Roll`：先判精英，再稀有，
    /// 再罕见，其余普通）；未启用时恒为普通。
    pub fn roll_with(&self, roll: u32) -> u8 {
        if !self.enabled {
            return RARITY_NORMAL;
        }
        let roll = roll % 10_000;
        let elite = percent_to_basis_points(self.elite_chance);
        let rare = percent_to_basis_points(self.rare_chance);
        let uncommon = percent_to_basis_points(self.uncommon_chance);
        if roll < elite {
            RARITY_ELITE
        } else if roll < elite + rare {
            RARITY_RARE
        } else if roll < elite + rare + uncommon {
            RARITY_UNCOMMON
        } else {
            RARITY_NORMAL
        }
    }

    /// 稀有度对应的名字颜色（C# `MonsterRarityData` 默认 `NameColour`；
    /// 白色普通怪沿用协议默认 `-1`，由调用方决定）。
    pub fn name_colour(&self, rarity: u8) -> i32 {
        match rarity {
            RARITY_UNCOMMON => 0x90EE90, // Color.LightGreen
            RARITY_RARE => 0x00BFFF,     // Color.DeepSkyBlue
            RARITY_ELITE => 0xFFD700,    // Color.Gold
            _ => -1,
        }
    }

    /// 把稀有度倍率套到怪物基础属性上（C# `ApplyMonsterTypeBonuses`）：
    /// HP / 防御 / 攻击 / 经验按倍率四舍五入，0 值保持 0。
    pub fn scaled_monster(&self, info: &MonsterInfo, rarity: u8) -> (i32, i32, i32, i32, i32, u32) {
        let p = self.profile(rarity);
        let max_hp = scale_stat(info.max_hp.clamp(1, 100_000), p.hp).max(1);
        (
            max_hp,
            scale_stat(info.min_ac, p.defense),
            scale_stat(info.max_ac, p.defense),
            scale_stat(info.min_dc, p.damage),
            scale_stat(info.max_dc, p.damage),
            (info.exp.min(100_000) as f64 * p.exp).round().clamp(0.0, 100_000.0) as u32,
        )
    }
}

fn scale_stat(value: i32, multiplier: f64) -> i32 {
    if value == 0 || (multiplier - 1.0).abs() < f64::EPSILON {
        return value;
    }
    (value as f64 * multiplier).round() as i32
}

fn read_percent(config: &IniConfig, key: &str, default: f64) -> f64 {
    match config.get("General", key).and_then(|v| v.trim().parse::<f64>().ok()) {
        Some(v) if v.is_finite() => v.clamp(0.0, 100.0),
        _ => default,
    }
}

fn read_f64(config: &IniConfig, section: &str, key: &str, default: f64) -> f64 {
    match config.get(section, key).and_then(|v| v.trim().parse::<f64>().ok()) {
        Some(v) if v.is_finite() && v >= 0.0 => v,
        _ => default,
    }
}

fn read_profile(config: &IniConfig, section: &str, default: RarityProfile) -> RarityProfile {
    RarityProfile {
        hp: read_f64(config, section, "HpMultiplier", default.hp),
        defense: read_f64(config, section, "DefenseMultiplier", default.defense),
        damage: read_f64(config, section, "DamageMultiplier", default.damage),
        exp: read_f64(config, section, "ExpMultiplier", default.exp),
        gold: read_f64(config, section, "GoldMultiplier", default.gold),
        item_drop_bonus: read_percent_i32(config, section, "ItemDropBonusPercent", default.item_drop_bonus),
        gold_drop_bonus: read_percent_i32(config, section, "GoldDropBonusPercent", default.gold_drop_bonus),
    }
}

fn read_percent_i32(config: &IniConfig, section: &str, key: &str, default: i32) -> i32 {
    match config.get(section, key).and_then(|v| v.trim().parse::<i32>().ok()) {
        Some(v) => v.clamp(0, 100),
        None => default,
    }
}

fn percent_to_basis_points(percent: f64) -> u32 {
    (percent.clamp(0.0, 100.0) * 100.0).round() as u32
}

/// 读取 `Configs/Setup.ini` 的 `[Game] SpawnMultiplier`（C# `Envir.SpawnMultiplier`：
/// 四舍五入后至少为 1）。
pub fn load_spawn_multiplier(root: &Path) -> i32 {
    let path = root.join("Configs").join("Setup.ini");
    let value = IniConfig::load(&path).ok()
        .and_then(|c| c.get("Game", "SpawnMultiplier").and_then(|v| v.trim().parse::<f64>().ok()))
        .filter(|v| v.is_finite())
        .unwrap_or(1.0);
    (value.round_ties_even() as i32).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config_from(text: &str) -> IniConfig {
        let path = std::env::temp_dir().join(format!(
            "rustcrystal_rarity_test_{}_{}.ini",
            std::process::id(),
            text.len()
        ));
        std::fs::write(&path, text).unwrap();
        let config = IniConfig::load(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        config
    }

    #[test]
    fn parses_monster_rarity_ini_with_defaults_for_missing_keys() {
        let cfg = config_from("[General]\nEnabled=True\n[Uncommon]\nHpMultiplier=1.5\n");
        let rarity = MonsterRarity::from_config(&cfg);
        assert!(rarity.enabled);
        assert_eq!(rarity.uncommon_chance, 3.0, "未配置的概率沿用默认值");
        assert!((rarity.profiles[1].hp - 1.5).abs() < 1e-9);
        assert_eq!(rarity.profiles[1].item_drop_bonus, 15, "未配置的字段保持默认");
        assert!((rarity.profiles[3].hp - 2.25).abs() < 1e-9);

        let disabled = MonsterRarity::from_config(&config_from("[General]\nEnabled=False\n"));
        assert!(!disabled.enabled);
        for roll in [0u32, 1, 50, 999] {
            assert_eq!(disabled.roll_with(roll), RARITY_NORMAL);
        }
    }

    #[test]
    fn rolls_rarity_by_basis_point_thresholds() {
        let rarity = MonsterRarity::default();
        // 默认：精英 0.1%（<10bp）、稀有 0.75%（<85bp）、罕见 3%（<385bp）。
        assert_eq!(rarity.roll_with(0), RARITY_ELITE);
        assert_eq!(rarity.roll_with(9), RARITY_ELITE);
        assert_eq!(rarity.roll_with(10), RARITY_RARE);
        assert_eq!(rarity.roll_with(84), RARITY_RARE);
        assert_eq!(rarity.roll_with(85), RARITY_UNCOMMON);
        assert_eq!(rarity.roll_with(384), RARITY_UNCOMMON);
        assert_eq!(rarity.roll_with(385), RARITY_NORMAL);
        assert_eq!(rarity.roll_with(9_999), RARITY_NORMAL);
    }

    #[test]
    fn scales_monster_stats_and_reports_name_colours() {
        let rarity = MonsterRarity::default();
        let info = MonsterInfo {
            id: 1, name: "测试".into(), image: 1, ai: 0, effect: 0, level: 1, light: 0,
            view: 5, exp: 100, min_ac: 4, max_ac: 6, min_dc: 5, max_dc: 8,
            min_mac: 0, max_mac: 0, undead: false, magic_resist: 0,
            max_hp: 100, attack_speed: 2000, move_speed: 1800,
            can_push: true, can_tame: true, is_boss: false, accuracy: 5, agility: 15,
            cool_eye: 0,
        };
        let (hp, min_ac, max_ac, min_dc, max_dc, exp) = rarity.scaled_monster(&info, RARITY_ELITE);
        assert_eq!(hp, 225);
        assert_eq!((min_ac, max_ac), (6, 9));
        assert_eq!((min_dc, max_dc), (8, 13));
        assert_eq!(exp, 220);
        let normal = rarity.scaled_monster(&info, RARITY_NORMAL);
        assert_eq!(normal, (100, 4, 6, 5, 8, 100));
        assert_eq!(rarity.name_colour(RARITY_NORMAL), -1);
        assert_eq!(rarity.name_colour(RARITY_UNCOMMON), 0x90EE90);
        assert_eq!(rarity.name_colour(RARITY_RARE), 0x00BFFF);
        assert_eq!(rarity.name_colour(RARITY_ELITE), 0xFFD700);
    }
}
