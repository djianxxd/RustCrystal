//! 服务端独立设置窗体的数据模型。
//!
//! 字段、默认值、分页和 `Setup.ini` 键名与 C# `ConfigForm` / `Settings` 保持一致。
//! 这里不依赖 egui，读取、校验、写回与“关闭时自动保存”都可以单独测试。

use rustcrystal_common::data::IniConfig;
use std::fs;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsTab {
    Version,
    Network,
    Permission,
    Rates,
    Features,
}

impl SettingsTab {
    pub const ALL: [Self; 5] = [
        Self::Version,
        Self::Network,
        Self::Permission,
        Self::Rates,
        Self::Features,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Version => "版本",
            Self::Network => "网络",
            Self::Permission => "权限",
            Self::Rates => "倍率",
            Self::Features => "游戏功能",
        }
    }
}

/// 保存后可以立即应用到主控制台 / 运行态的值。
#[derive(Clone, Debug, PartialEq)]
pub struct AppliedSettings {
    pub ip: String,
    pub port: u16,
    pub allow_registration: bool,
    pub spawn_multiplier: i32,
    pub pk_delay_seconds: u64,
    pub debug_mode: bool,
    pub auto_start_server: bool,
}

#[derive(Clone, Debug)]
pub struct ServerSettingsForm {
    pub path: PathBuf,
    pub active_tab: SettingsTab,
    pub status: String,
    pub status_is_error: bool,

    // 版本
    pub version_path: String,
    pub check_version: bool,
    pub database_provider: u8,
    pub sqlite_folder: String,
    pub mysql_host: String,
    pub mysql_port: String,
    pub mysql_user: String,
    pub mysql_password: String,
    pub mysql_database: String,

    // 网络
    pub ip_address: String,
    pub port: String,
    pub timeout: String,
    pub max_user: String,
    pub max_ip: String,
    pub max_packet: String,
    pub relog_delay: String,
    pub save_delay: String,
    pub auto_backup_data: bool,
    pub backup_keep_count: String,
    pub start_http_service: bool,
    pub http_ip_address: String,
    pub http_trusted_ip_address: String,
    pub news_url: String,

    // 权限
    pub allow_new_account: bool,
    pub allow_change_password: bool,
    pub allow_login: bool,
    pub allow_new_character: bool,
    pub allow_delete_character: bool,
    pub allow_start_game: bool,
    pub allow_create_assassin: bool,
    pub allow_create_archer: bool,
    pub require_storage_password: bool,
    pub auto_loot_to_bag: bool,
    pub acc_quit_game: bool,
    pub game_shop_items_to_bag: bool,
    pub right_click_hero_bag: bool,
    pub enable_assist: bool,
    pub allow_observe: bool,
    pub max_resolution: String,
    pub safe_zone_border: bool,
    pub safe_zone_healing: bool,
    pub game_master_effect: bool,
    pub line_message_timer: String,

    // 倍率
    pub exp_rate: String,
    pub drop_rate: String,
    pub spawn_multiplier: String,
    pub rested_period: String,
    pub rested_buff_length: String,
    pub rested_exp_bonus: String,
    pub rested_max_bonus: String,

    // 游戏功能
    pub auto_start_server: bool,
    pub pk_delay: String,
    pub lua_enabled: bool,
    pub debug_mode: bool,

    /// 最近一次成功读取 / 保存时的字段快照，用于判断是否有未保存修改。
    baseline: Vec<String>,
}

impl ServerSettingsForm {
    /// 打开设置窗体时调用：每次都从磁盘重新读取。
    pub fn load(path: impl Into<PathBuf>) -> Result<Self, String> {
        let path = path.into();
        let ini = IniConfig::load(&path)?;
        let mut form = Self::from_ini(&ini, path);
        form.status = format!("已读取配置文件：{}", form.path.display());
        Ok(form)
    }

    fn from_ini(ini: &IniConfig, path: PathBuf) -> Self {
        let b = |section: &str, key: &str, default: bool| ini.bool(section, key, default);
        let s = |section: &str, key: &str, default: &str| {
            ini.get_or(section, key, default).to_string()
        };
        let mut form = Self {
            path,
            active_tab: SettingsTab::Version,
            status: String::new(),
            status_is_error: false,

            version_path: s("General", "VersionPath", ".\\Mir2.Exe"),
            check_version: b("General", "CheckVersion", true),
            database_provider: ini.i32("Database", "Provider", 0).clamp(0, 1) as u8,
            sqlite_folder: s("Database", "SqliteFolder", ".\\Envir"),
            mysql_host: s("Database", "MySqlHost", ""),
            mysql_port: s("Database", "MySqlPort", "3306"),
            mysql_user: s("Database", "MySqlUser", ""),
            mysql_password: s("Database", "MySqlPassword", ""),
            mysql_database: s("Database", "MySqlDatabase", ""),

            ip_address: s("Network", "IPAddress", "127.0.0.1"),
            port: s("Network", "Port", "7000"),
            timeout: s("Network", "TimeOut", "10000"),
            max_user: s("Network", "MaxUser", "50"),
            max_ip: s("Network", "MaxIP", "5"),
            max_packet: s("Network", "MaxPacket", "50"),
            relog_delay: s("General", "RelogDelay", "50"),
            save_delay: s("Database", "SaveDelay", "5"),
            auto_backup_data: b("Database", "AutoBackupData", true),
            backup_keep_count: s("Database", "BackupKeepCount", "20"),
            start_http_service: b("Network", "StartHTTPService", false),
            http_ip_address: s("Network", "HTTPIPAddress", "http://127.0.0.1:5679/"),
            http_trusted_ip_address: s("Network", "HTTPTrustedIPAddress", "127.0.0.1"),
            news_url: s("Network", "NewsUrl", ""),

            allow_new_account: b("Permission", "AllowNewAccount", true),
            allow_change_password: b("Permission", "AllowChangePassword", true),
            allow_login: b("Permission", "AllowLogin", true),
            allow_new_character: b("Permission", "AllowNewCharacter", true),
            allow_delete_character: b("Permission", "AllowDeleteCharacter", true),
            allow_start_game: b("Permission", "AllowStartGame", false),
            allow_create_assassin: b("Permission", "AllowCreateAssassin", true),
            allow_create_archer: b("Permission", "AllowCreateArcher", true),
            require_storage_password: b("Permission", "RequireStoragePassword", true),
            auto_loot_to_bag: b("Game", "AutoLootToBag", false),
            acc_quit_game: b("Game", "AccQuitGame", true),
            game_shop_items_to_bag: b("Permission", "GameShopItemsToBag", false),
            right_click_hero_bag: b("Permission", "RightClickHeroBag", false),
            enable_assist: b("Game", "EnableAssist", true),
            allow_observe: b("Observe", "AllowObserve", false),
            max_resolution: s("Permission", "MaxResolution", "1024"),
            safe_zone_border: b("Optional", "SafeZoneBorder", false),
            safe_zone_healing: b("Optional", "SafeZoneHealing", false),
            game_master_effect: b("Optional", "GameMasterEffect", false),
            line_message_timer: s("Optional", "LineMessageTimer", "10"),

            exp_rate: s("Game", "ExpRate", "1"),
            drop_rate: s("Game", "DropRate", "1"),
            spawn_multiplier: s("Game", "SpawnMultiplier", "1"),
            rested_period: s("Rested", "Period", "60"),
            rested_buff_length: s("Rested", "BuffLength", "10"),
            rested_exp_bonus: s("Rested", "ExpBonus", "5"),
            rested_max_bonus: s("Rested", "MaxBonus", "24"),

            auto_start_server: b("Server", "AutoStartServer", false),
            pk_delay: s("Game", "PKDelay", "12"),
            lua_enabled: b("Lua", "Enabled", true),
            debug_mode: b("General", "DebugMode", false),

            baseline: Vec::new(),
        };
        form.baseline = form.snapshot();
        form
    }

    pub fn is_dirty(&self) -> bool {
        self.snapshot() != self.baseline
    }

    /// 放弃未保存的修改，并从磁盘重新读取。
    pub fn reload_from_disk(&mut self) -> Result<(), String> {
        let ini = IniConfig::load(&self.path)?;
        let active_tab = self.active_tab;
        *self = Self::from_ini(&ini, self.path.clone());
        self.active_tab = active_tab;
        self.status = "已从配置文件重新加载设置。".to_string();
        Ok(())
    }

    /// 对齐 C# `ConfigForm.Save`：校验失败时不修改文件、不更新基线。
    pub fn save_to_disk(&mut self) -> Result<AppliedSettings, String> {
        let errors = self.validation_errors();
        if !errors.is_empty() {
            self.status = format!("保存失败：{}", errors.join("；"));
            self.status_is_error = true;
            return Err(self.status.clone());
        }

        let mut document = IniDocument::load_or_empty(&self.path)?;
        for ((section, key), value) in self.ini_values() {
            document.set(section, key, &value);
        }
        document.save(&self.path)?;

        self.baseline = self.snapshot();
        self.status = format!("设置已保存到 {}。", self.path.display());
        self.status_is_error = false;
        Ok(self.applied_settings())
    }

    pub fn applied_settings(&self) -> AppliedSettings {
        AppliedSettings {
            ip: self.ip_address.trim().to_string(),
            port: self.port.trim().parse::<u16>().unwrap_or(7000),
            allow_registration: self.allow_new_account,
            spawn_multiplier: self
                .spawn_multiplier
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .map(|v| (v.round_ties_even() as i32).max(1))
                .unwrap_or(1),
            pk_delay_seconds: self
                .pk_delay
                .trim()
                .parse::<u64>()
                .ok()
                .filter(|v| *v >= 1)
                .unwrap_or(12),
            debug_mode: self.debug_mode,
            auto_start_server: self.auto_start_server,
        }
    }

    pub fn validation_errors(&self) -> Vec<String> {
        let mut errors = Vec::new();

        if self.sqlite_folder.trim().is_empty() {
            errors.push("「SQLite 目录」不能为空".to_string());
        }
        if !matches!(self.database_provider, 0 | 1) {
            errors.push("数据库类型只能是 SQLite 或 MySQL".to_string());
        }
        if self.mysql_port.trim().parse::<u16>().map(|p| p == 0).unwrap_or(true) {
            errors.push("MySQL 端口必须是 1-65535".to_string());
        }
        if self.database_provider == 1 {
            if self.mysql_host.trim().is_empty() {
                errors.push("选择 MySQL 时「地址」不能为空".to_string());
            }
            if self.mysql_user.trim().is_empty() {
                errors.push("选择 MySQL 时「用户名」不能为空".to_string());
            }
            if self.mysql_database.trim().is_empty() {
                errors.push("选择 MySQL 时「数据库名称」不能为空".to_string());
            }
        }

        if self.ip_address.trim().parse::<IpAddr>().is_err() {
            errors.push(format!("IP 地址不合法：{}", self.ip_address.trim()));
        }
        check_u16(&mut errors, "端口", &self.port, 1);
        check_u16(&mut errors, "超时", &self.timeout, 1);
        check_u16(&mut errors, "最大用户数", &self.max_user, 1);
        check_u16(&mut errors, "每个 IP 的最大连接数", &self.max_ip, 1);
        check_u16(&mut errors, "每 5 秒最大包数", &self.max_packet, 1);
        check_u16(&mut errors, "重登延迟", &self.relog_delay, 0);

        if self.save_delay.trim().parse::<u32>().map(|v| v > 1440).unwrap_or(true) {
            errors.push("保存延迟必须是 0-1440 分钟".to_string());
        }
        if self.backup_keep_count.trim().parse::<u32>().map(|v| v == 0 || v > 100_000).unwrap_or(true) {
            errors.push("备份保留份数必须是 1-100000".to_string());
        }
        if self.start_http_service {
            let url = self.http_ip_address.trim();
            if !((url.starts_with("http://") || url.starts_with("https://")) && url.ends_with('/')) {
                errors.push("HTTP 服务地址必须以 http:// 或 https:// 开头并以 / 结尾".to_string());
            }
            let trusted = self.http_trusted_ip_address.trim();
            if trusted.is_empty()
                || trusted
                    .split(',')
                    .map(str::trim)
                    .any(|ip| ip.is_empty() || ip.parse::<IpAddr>().is_err())
            {
                errors.push("HTTP 可信 IP 地址必须是合法的 IP，多个地址用逗号分隔".to_string());
            }
        }

        check_i32(&mut errors, "允许的最大分辨率", &self.max_resolution, 1, 100_000);
        check_i32(&mut errors, "滚动消息频率", &self.line_message_timer, 0, 86_400);

        check_rate(&mut errors, "经验倍率", &self.exp_rate);
        check_rate(&mut errors, "掉落倍率", &self.drop_rate);
        check_rate(&mut errors, "刷怪倍率", &self.spawn_multiplier);
        check_i32(&mut errors, "休息周期", &self.rested_period, 0, 1_000_000);
        check_i32(&mut errors, "增益持续时间", &self.rested_buff_length, 0, 1_000_000);
        check_i32(&mut errors, "休息经验加成", &self.rested_exp_bonus, 0, 1_000_000);
        check_i32(&mut errors, "休息经验最大加成", &self.rested_max_bonus, 0, 1_000_000);

        check_i32(&mut errors, "PK 点衰减间隔", &self.pk_delay, 1, 86_400);
        errors
    }

    fn snapshot(&self) -> Vec<String> {
        let mut out = Vec::with_capacity(64);
        out.push(self.version_path.clone());
        out.push(snapshot_bool(self.check_version));
        out.push(self.database_provider.to_string());
        out.push(self.sqlite_folder.clone());
        out.push(self.mysql_host.clone());
        out.push(self.mysql_port.clone());
        out.push(self.mysql_user.clone());
        out.push(self.mysql_password.clone());
        out.push(self.mysql_database.clone());
        out.push(self.ip_address.clone());
        out.push(self.port.clone());
        out.push(self.timeout.clone());
        out.push(self.max_user.clone());
        out.push(self.max_ip.clone());
        out.push(self.max_packet.clone());
        out.push(self.relog_delay.clone());
        out.push(self.save_delay.clone());
        out.push(snapshot_bool(self.auto_backup_data));
        out.push(self.backup_keep_count.clone());
        out.push(snapshot_bool(self.start_http_service));
        out.push(self.http_ip_address.clone());
        out.push(self.http_trusted_ip_address.clone());
        out.push(self.news_url.clone());
        out.push(snapshot_bool(self.allow_new_account));
        out.push(snapshot_bool(self.allow_change_password));
        out.push(snapshot_bool(self.allow_login));
        out.push(snapshot_bool(self.allow_new_character));
        out.push(snapshot_bool(self.allow_delete_character));
        out.push(snapshot_bool(self.allow_start_game));
        out.push(snapshot_bool(self.allow_create_assassin));
        out.push(snapshot_bool(self.allow_create_archer));
        out.push(snapshot_bool(self.require_storage_password));
        out.push(snapshot_bool(self.auto_loot_to_bag));
        out.push(snapshot_bool(self.acc_quit_game));
        out.push(snapshot_bool(self.game_shop_items_to_bag));
        out.push(snapshot_bool(self.right_click_hero_bag));
        out.push(snapshot_bool(self.enable_assist));
        out.push(snapshot_bool(self.allow_observe));
        out.push(self.max_resolution.clone());
        out.push(snapshot_bool(self.safe_zone_border));
        out.push(snapshot_bool(self.safe_zone_healing));
        out.push(snapshot_bool(self.game_master_effect));
        out.push(self.line_message_timer.clone());
        out.push(self.exp_rate.clone());
        out.push(self.drop_rate.clone());
        out.push(self.spawn_multiplier.clone());
        out.push(self.rested_period.clone());
        out.push(self.rested_buff_length.clone());
        out.push(self.rested_exp_bonus.clone());
        out.push(self.rested_max_bonus.clone());
        out.push(snapshot_bool(self.auto_start_server));
        out.push(self.pk_delay.clone());
        out.push(snapshot_bool(self.lua_enabled));
        out.push(snapshot_bool(self.debug_mode));
        out
    }

    fn ini_values(&self) -> Vec<((&'static str, &'static str), String)> {
        let b = |value: bool| if value { "True" } else { "False" }.to_string();
        let sqlite = {
            let trimmed = self.sqlite_folder.trim();
            if trimmed.to_ascii_lowercase().ends_with(".db") {
                Path::new(trimmed)
                    .parent()
                    .map(|p| p.to_string_lossy().into_owned())
                    .filter(|p| !p.is_empty())
                    .unwrap_or_else(|| ".".to_string())
            } else {
                trimmed.to_string()
            }
        };
        vec![
            (("General", "VersionPath"), self.version_path.trim().to_string()),
            (("General", "CheckVersion"), b(self.check_version)),
            (("General", "RelogDelay"), self.relog_delay.trim().to_string()),
            (("General", "DebugMode"), b(self.debug_mode)),
            (("Lua", "Enabled"), b(self.lua_enabled)),
            (("Database", "Provider"), self.database_provider.to_string()),
            (("Database", "MySqlHost"), self.mysql_host.trim().to_string()),
            (("Database", "MySqlPort"), self.mysql_port.trim().to_string()),
            (("Database", "MySqlUser"), self.mysql_user.trim().to_string()),
            (("Database", "MySqlPassword"), self.mysql_password.clone()),
            (("Database", "MySqlDatabase"), self.mysql_database.trim().to_string()),
            (("Database", "SqliteFolder"), sqlite),
            (("Database", "SaveDelay"), self.save_delay.trim().to_string()),
            (("Database", "AutoBackupData"), b(self.auto_backup_data)),
            (("Database", "BackupKeepCount"), self.backup_keep_count.trim().to_string()),
            (("Network", "IPAddress"), self.ip_address.trim().to_string()),
            (("Network", "Port"), self.port.trim().to_string()),
            (("Network", "TimeOut"), self.timeout.trim().to_string()),
            (("Network", "MaxUser"), self.max_user.trim().to_string()),
            (("Network", "MaxIP"), self.max_ip.trim().to_string()),
            (("Network", "MaxPacket"), self.max_packet.trim().to_string()),
            (("Network", "StartHTTPService"), b(self.start_http_service)),
            (("Network", "HTTPIPAddress"), self.http_ip_address.trim().to_string()),
            (("Network", "HTTPTrustedIPAddress"), self.http_trusted_ip_address.trim().to_string()),
            (("Network", "NewsUrl"), self.news_url.trim().to_string()),
            (("Permission", "AllowNewAccount"), b(self.allow_new_account)),
            (("Permission", "AllowChangePassword"), b(self.allow_change_password)),
            (("Permission", "AllowLogin"), b(self.allow_login)),
            (("Permission", "AllowNewCharacter"), b(self.allow_new_character)),
            (("Permission", "AllowDeleteCharacter"), b(self.allow_delete_character)),
            (("Permission", "AllowStartGame"), b(self.allow_start_game)),
            (("Permission", "AllowCreateAssassin"), b(self.allow_create_assassin)),
            (("Permission", "AllowCreateArcher"), b(self.allow_create_archer)),
            (("Permission", "RequireStoragePassword"), b(self.require_storage_password)),
            (("Permission", "MaxResolution"), self.max_resolution.trim().to_string()),
            (("Permission", "GameShopItemsToBag"), b(self.game_shop_items_to_bag)),
            (("Permission", "RightClickHeroBag"), b(self.right_click_hero_bag)),
            (("Optional", "SafeZoneBorder"), b(self.safe_zone_border)),
            (("Optional", "SafeZoneHealing"), b(self.safe_zone_healing)),
            (("Optional", "GameMasterEffect"), b(self.game_master_effect)),
            (("Optional", "LineMessageTimer"), self.line_message_timer.trim().to_string()),
            (("Game", "DropRate"), self.drop_rate.trim().to_string()),
            (("Game", "ExpRate"), self.exp_rate.trim().to_string()),
            (("Game", "SpawnMultiplier"), self.spawn_multiplier.trim().to_string()),
            (("Game", "AutoLootToBag"), b(self.auto_loot_to_bag)),
            (("Game", "EnableAssist"), b(self.enable_assist)),
            (("Game", "AccQuitGame"), b(self.acc_quit_game)),
            (("Game", "PKDelay"), self.pk_delay.trim().to_string()),
            (("Observe", "AllowObserve"), b(self.allow_observe)),
            (("Server", "AutoStartServer"), b(self.auto_start_server)),
            (("Rested", "Period"), self.rested_period.trim().to_string()),
            (("Rested", "BuffLength"), self.rested_buff_length.trim().to_string()),
            (("Rested", "ExpBonus"), self.rested_exp_bonus.trim().to_string()),
            (("Rested", "MaxBonus"), self.rested_max_bonus.trim().to_string()),
        ]
    }
}

fn check_u16(errors: &mut Vec<String>, label: &str, value: &str, min: u16) {
    match value.trim().parse::<u16>() {
        Ok(v) if v >= min => {}
        _ => errors.push(format!("{label}必须是 {min}-65535 的整数")),
    }
}

fn snapshot_bool(value: bool) -> String {
    if value { "1" } else { "0" }.to_string()
}

fn check_i32(errors: &mut Vec<String>, label: &str, value: &str, min: i32, max: i32) {
    match value.trim().parse::<i32>() {
        Ok(v) if (min..=max).contains(&v) => {}
        _ => errors.push(format!("{label}必须是 {min}-{max} 的整数")),
    }
}

fn check_rate(errors: &mut Vec<String>, label: &str, value: &str) {
    match value.trim().parse::<f32>() {
        Ok(v) if v.is_finite() && (0.01..=1000.0).contains(&v) => {}
        _ => errors.push(format!("{label}必须是 0.01-1000 之间的数字")),
    }
}

/// 保留原 Setup.ini 注释、顺序和未知键的轻量 INI 写入器。
#[derive(Clone, Debug)]
struct IniDocument {
    lines: Vec<String>,
    newline: String,
    bom: bool,
}

impl IniDocument {
    fn load_or_empty(path: &Path) -> Result<Self, String> {
        match fs::read(path) {
            Ok(raw) => {
                let bom = raw.starts_with(&[0xEF, 0xBB, 0xBF]);
                let body = if bom { &raw[3..] } else { &raw[..] };
                let text = String::from_utf8_lossy(body);
                let newline = if text.contains("\r\n") {
                    "\r\n"
                } else if text.contains('\n') {
                    "\n"
                } else {
                    "\r\n"
                };
                Ok(Self {
                    lines: text.lines().map(str::to_string).collect(),
                    newline: newline.to_string(),
                    bom,
                })
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self {
                lines: Vec::new(),
                newline: "\r\n".to_string(),
                bom: false,
            }),
            Err(e) => Err(format!("读取 {} 失败：{e}", path.display())),
        }
    }

    fn set(&mut self, section: &str, key: &str, value: &str) {
        let mut current = String::new();
        let mut insert_at: Option<usize> = None;

        for i in 0..self.lines.len() {
            let trimmed = self.lines[i].trim().to_string();
            if trimmed.starts_with('[') && trimmed.ends_with(']') {
                let name = trimmed[1..trimmed.len() - 1].trim();
                if !current.is_empty() && current.eq_ignore_ascii_case(section) {
                    break;
                }
                current = name.to_string();
                if current.eq_ignore_ascii_case(section) {
                    insert_at = Some(i + 1);
                }
                continue;
            }

            if current.eq_ignore_ascii_case(section)
                && !trimmed.is_empty()
                && !trimmed.starts_with(';')
                && !trimmed.starts_with('#')
            {
                if let Some((lhs, _)) = trimmed.split_once('=') {
                    if lhs.trim().eq_ignore_ascii_case(key) {
                        let original_key = lhs.trim();
                        self.lines[i] = format!("{original_key}={value}");
                        return;
                    }
                    insert_at = Some(i + 1);
                }
            }
        }

        match insert_at {
            Some(index) => self.lines.insert(index, format!("{key}={value}")),
            None => {
                if !self.lines.is_empty() && !self.lines.last().map(|l| l.trim().is_empty()).unwrap_or(false) {
                    self.lines.push(String::new());
                }
                self.lines.push(format!("[{section}]"));
                self.lines.push(format!("{key}={value}"));
            }
        }
    }

    fn render(&self) -> String {
        let mut text = self.lines.join(&self.newline);
        if !text.is_empty() {
            text.push_str(&self.newline);
        }
        if self.bom {
            text.insert(0, '\u{feff}');
        }
        text
    }

    fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("创建配置目录 {} 失败：{e}", parent.display()))?;
            }
        }
        fs::write(path, self.render())
            .map_err(|e| format!("写入 {} 失败：{e}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rustcrystal_settings_{name}_{}_{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("Configs")).unwrap();
        dir
    }

    fn sample_ini() -> &'static str {
        "; 顶部注释必须保留\r\n[General]\r\nVersionPath=.\\Mir2.Exe\r\nCheckVersion=True\r\nUnknownKey=keep-me\r\n\r\n[Network]\r\nIPAddress=127.0.0.1\r\nPort=7000\r\nMaxUser=50\r\n\r\n[Permission]\r\nAllowNewAccount=True\r\nAllowStartGame=False\r\n\r\n[Game]\r\nExpRate=1\r\nDropRate=1\r\nSpawnMultiplier=1\r\nPKDelay=12\r\n\r\n[Server]\r\nAutoStartServer=False\r\n"
    }

    fn write_sample(root: &Path) -> PathBuf {
        let path = root.join("Configs").join("Setup.ini");
        fs::write(&path, sample_ini()).unwrap();
        path
    }

    #[test]
    fn load_reads_csharp_keys_and_missing_keys_use_defaults() {
        let root = temp_dir("load");
        let path = write_sample(&root);
        let form = ServerSettingsForm::load(&path).unwrap();
        assert_eq!(form.version_path, ".\\Mir2.Exe");
        assert_eq!(form.port, "7000");
        assert!(form.allow_new_account);
        assert!(!form.allow_start_game);
        assert_eq!(form.mysql_port, "3306");
        assert!(form.rested_buff_length == "10");
        assert!(!form.is_dirty());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn save_roundtrip_preserves_comments_unknown_keys_and_crlf() {
        let root = temp_dir("roundtrip");
        let path = write_sample(&root);
        let mut form = ServerSettingsForm::load(&path).unwrap();
        form.port = "7100".into();
        form.ip_address = "0.0.0.0".into();
        form.exp_rate = "2.5".into();
        form.spawn_multiplier = "3".into();
        form.allow_new_account = false;
        form.auto_start_server = true;
        form.mysql_database = "mirdb".into();
        assert!(form.is_dirty());

        let applied = form.save_to_disk().unwrap();
        assert_eq!(applied.port, 7100);
        assert_eq!(applied.ip, "0.0.0.0");
        assert_eq!(applied.spawn_multiplier, 3);
        assert!(!applied.allow_registration);
        assert!(applied.auto_start_server);
        assert!(!form.is_dirty());

        let raw = fs::read_to_string(&path).unwrap();
        assert!(raw.starts_with("; 顶部注释必须保留\r\n"));
        assert!(raw.contains("UnknownKey=keep-me\r\n"));
        assert!(raw.contains("[Network]\r\nIPAddress=0.0.0.0\r\nPort=7100\r\n"));
        assert!(raw.contains("[Game]\r\nExpRate=2.5\r\nDropRate=1\r\nSpawnMultiplier=3\r\n"));
        assert!(!raw.contains("\n\n[Network]") || raw.contains("\r\n\r\n[Network]"));

        let reloaded = ServerSettingsForm::load(&path).unwrap();
        assert_eq!(reloaded.port, "7100");
        assert_eq!(reloaded.spawn_multiplier, "3");
        assert!(!reloaded.allow_new_account);
        assert!(reloaded.auto_start_server);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn save_appends_missing_sections_and_keys() {
        let root = temp_dir("append");
        let path = root.join("Configs").join("Setup.ini");
        fs::write(&path, "[General]\r\nVersionPath=.\\Mir2.Exe\r\n").unwrap();
        let mut form = ServerSettingsForm::load(&path).unwrap();
        form.port = "7001".into();
        form.debug_mode = true;
        form.save_to_disk().unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        assert!(raw.contains("[Network]\r\nIPAddress=127.0.0.1\r\nPort=7001\r\n"));
        assert!(raw.contains("[General]\r\nVersionPath=.\\Mir2.Exe\r\n"));
        assert!(raw.contains("DebugMode=True\r\n"));
        assert!(raw.contains("[Network]\r\nIPAddress="));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn invalid_values_are_rejected_without_touching_the_file() {
        let root = temp_dir("invalid");
        let path = write_sample(&root);
        let before = fs::read(&path).unwrap();
        let mut form = ServerSettingsForm::load(&path).unwrap();
        form.ip_address = "not-an-ip".into();
        form.port = "70000".into();
        form.database_provider = 1;
        form.mysql_database.clear();
        form.exp_rate = "-1".into();
        form.start_http_service = true;
        form.http_ip_address = "127.0.0.1:5679".into();

        let errors = form.validation_errors();
        assert!(errors.iter().any(|e| e.contains("IP 地址")));
        assert!(errors.iter().any(|e| e.contains("端口")));
        assert!(errors.iter().any(|e| e.contains("数据库名称")));
        assert!(errors.iter().any(|e| e.contains("经验倍率")));
        assert!(errors.iter().any(|e| e.contains("HTTP 服务地址")));
        assert!(form.save_to_disk().is_err());
        assert!(form.status_is_error);
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(fs::read_to_string(&path).unwrap(), String::from_utf8(before).unwrap());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn reload_discards_unsaved_edits() {
        let root = temp_dir("reload");
        let path = write_sample(&root);
        let mut form = ServerSettingsForm::load(&path).unwrap();
        form.port = "9999".into();
        form.active_tab = SettingsTab::Rates;
        assert!(form.is_dirty());
        form.reload_from_disk().unwrap();
        assert_eq!(form.port, "7000");
        assert_eq!(form.active_tab, SettingsTab::Rates);
        assert!(!form.is_dirty());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn sqlite_db_file_path_is_written_as_its_folder() {
        let root = temp_dir("sqlite_path");
        let path = write_sample(&root);
        let mut form = ServerSettingsForm::load(&path).unwrap();
        form.sqlite_folder = ".\\Data\\GameData.db".into();
        form.save_to_disk().unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        assert!(raw.contains("SqliteFolder=.\\Data\r\n"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn missing_config_is_reported_instead_of_overwriting_with_defaults() {
        let root = temp_dir("missing");
        let path = root.join("Configs").join("Setup.ini");
        let err = ServerSettingsForm::load(&path).unwrap_err();
        assert!(err.contains("读取"));
        assert!(!path.exists());
        let _ = fs::remove_dir_all(root);
    }
}
