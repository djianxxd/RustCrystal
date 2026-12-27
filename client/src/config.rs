//! 客户端 `Mir2Config.ini` 读写（对应 C# `Client/Settings.cs` 的 `Load()` / `Save()`）。
//!
//! 只读写 Rust 客户端实际已接入的设置项，其余键、注释、分节顺序与换行风格在保存时原样保留；
//! `AccountID` / `Password` 与 `[Network]` 只读（C# 客户端也刻意不把登录框里新输入的账号密码落盘）。

use rustcrystal_common::data::IniConfig;
use std::fs;
use std::path::Path;

pub const FILE_NAME: &str = "Mir2Config.ini";

/// `[Filter]` 八个频道键，顺序与 `ClientConfig::chat_filters` 一致（true = 隐藏该频道）。
pub const FILTER_KEYS: [&str; 8] = [
    "FilterNormalChat", "FilterWhisperChat", "FilterShoutChat", "FilterSystemChat",
    "FilterLoverChat", "FilterMentorChat", "FilterGroupChat", "FilterGuildChat",
];

/// C# `Settings` 已接入 Rust 客户端的设置子集。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientConfig {
    // [Graphics]
    pub door_animation: bool,
    // [Network]（只读；`UseConfig=True` 时覆盖命令行未显式指定的连接地址）
    pub use_config: bool,
    pub ip_address: String,
    pub port: u16,
    // [Sound]
    pub volume: u8,
    pub music_volume: u8,
    // [Game]
    pub account: String,
    pub password: String,
    pub skill_mode: bool,
    pub skill_bar: bool,
    pub effect: bool,
    pub drop_view: bool,
    pub name_view: bool,
    pub hp_view: bool,
    pub transparent_chat: bool,
    pub new_move: bool,
    pub ui_scale_percent: u16,
    // [Filter]
    pub chat_filters: [bool; 8],
}

impl Default for ClientConfig {
    /// 默认值与 C# `Client/Settings.cs` 的静态字段初值一致。
    fn default() -> Self {
        Self {
            door_animation: false,
            use_config: false,
            ip_address: "127.0.0.1".to_string(),
            port: 7000,
            volume: 100,
            music_volume: 100,
            account: String::new(),
            password: String::new(),
            skill_mode: false,
            skill_bar: true,
            effect: true,
            drop_view: true,
            name_view: true,
            hp_view: true,
            transparent_chat: false,
            new_move: false,
            ui_scale_percent: 100,
            chat_filters: [false; 8],
        }
    }
}

/// C# `bool.TryParse`：只认 "True"/"False"（忽略大小写与首尾空白），其它值回退默认值。
fn parse_bool(value: Option<&str>, default: bool) -> bool {
    match value.map(str::trim) {
        Some(v) if v.eq_ignore_ascii_case("true") => true,
        Some(v) if v.eq_ignore_ascii_case("false") => false,
        _ => default,
    }
}

/// C# `int.TryParse` + `byte.TryParse` 的等效整数读取：非法值回退默认值。
fn parse_i32(value: Option<&str>, default: i32) -> i32 {
    value.and_then(|v| v.trim().parse::<i32>().ok()).unwrap_or(default)
}

impl ClientConfig {
    /// 读取 `Mir2Config.ini`；文件缺失或无法读取时全部使用默认值（同 C# 首次运行的 `InIReader`）。
    pub fn load(path: &Path) -> Self {
        let mut cfg = Self::default();
        let Ok(ini) = IniConfig::load(path) else {
            return cfg;
        };
        cfg.door_animation = parse_bool(
            ini.get("Graphics", "DoorAnimation"), cfg.door_animation);

        // [Network]：C# `Settings.Load` 只在 UseConfig 为 true 时读取 IPAddress/Port。
        cfg.use_config = parse_bool(ini.get("Network", "UseConfig"), cfg.use_config);
        if cfg.use_config {
            if let Some(ip) = ini.get("Network", "IPAddress") {
                let ip = ip.trim();
                if !ip.is_empty() {
                    cfg.ip_address = ip.to_string();
                }
            }
            cfg.port = parse_i32(ini.get("Network", "Port"), cfg.port as i32)
                .clamp(1, u16::MAX as i32) as u16;
        }

        // C# `Volume` / `MusicVolume` 的 setter：>100 → 100，<=0 → 0。
        cfg.volume = parse_i32(ini.get("Sound", "Volume"), cfg.volume as i32)
            .clamp(0, 100) as u8;
        cfg.music_volume = parse_i32(ini.get("Sound", "Music"), cfg.music_volume as i32)
            .clamp(0, 100) as u8;

        cfg.account = ini.get("Game", "AccountID").unwrap_or_default().trim().to_string();
        cfg.password = ini.get("Game", "Password").unwrap_or_default().to_string();
        cfg.skill_mode = parse_bool(ini.get("Game", "SkillMode"), cfg.skill_mode);
        cfg.skill_bar = parse_bool(ini.get("Game", "SkillBar"), cfg.skill_bar);
        cfg.effect = parse_bool(ini.get("Game", "Effect"), cfg.effect);
        cfg.drop_view = parse_bool(ini.get("Game", "DropView"), cfg.drop_view);
        cfg.name_view = parse_bool(ini.get("Game", "NameView"), cfg.name_view);
        cfg.hp_view = parse_bool(ini.get("Game", "HPMPView"), cfg.hp_view);
        cfg.transparent_chat = parse_bool(
            ini.get("Game", "TransparentChat"), cfg.transparent_chat);
        cfg.new_move = parse_bool(ini.get("Game", "NewMove"), cfg.new_move);
        // C# 选项面板只给 100/125/150/200；配置里其它值按窗口缩放的夹取范围 100..=200 处理。
        cfg.ui_scale_percent = parse_i32(
            ini.get("Game", "UIScalePercent"), cfg.ui_scale_percent as i32)
            .clamp(100, 200) as u16;

        for (i, key) in FILTER_KEYS.iter().enumerate() {
            cfg.chat_filters[i] = parse_bool(ini.get("Filter", key), false);
        }
        cfg
    }

    /// 把设置写回 `Mir2Config.ini`（对应 C# `Settings.Save` 中本客户端已接入的键子集）。
    /// 复用磁盘上的当前内容：保留注释/未知键/分节顺序/换行风格；账号、密码与 `[Network]` 不在写入清单。
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let mut doc = IniDocument::load_or_empty(path)?;
        let b = |value: bool| if value { "True" } else { "False" }.to_string();
        doc.set("Sound", "Volume", &self.volume.to_string());
        doc.set("Sound", "Music", &self.music_volume.to_string());
        doc.set("Game", "SkillMode", &b(self.skill_mode));
        doc.set("Game", "SkillBar", &b(self.skill_bar));
        doc.set("Game", "Effect", &b(self.effect));
        doc.set("Game", "DropView", &b(self.drop_view));
        doc.set("Game", "NameView", &b(self.name_view));
        doc.set("Game", "HPMPView", &b(self.hp_view));
        doc.set("Game", "TransparentChat", &b(self.transparent_chat));
        doc.set("Game", "NewMove", &b(self.new_move));
        doc.set("Game", "UIScalePercent", &self.ui_scale_percent.to_string());
        for (i, key) in FILTER_KEYS.iter().enumerate() {
            doc.set("Filter", key, &b(self.chat_filters[i]));
        }
        doc.save(path)
    }
}

/// 保留注释、顺序与未知键的轻量 INI 写入器（与 `server/src/settings_ui.rs` 同一做法）。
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

    /// 更新 `[section] key=value`：已存在则就地替换（保留原键名），否则插到该节最后一个键之后；
    /// 节不存在时在文件末尾追加新节。注释与无关行保持不动。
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
                if !self.lines.is_empty()
                    && !self.lines.last().map(|l| l.trim().is_empty()).unwrap_or(false)
                {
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
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);

    fn temp_path(name: &str) -> PathBuf {
        let id = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "rustcrystal-client-config-{}-{id}-{name}", std::process::id()))
    }

    /// 与 C# `Build/Client/Release/Mir2Config.ini` 同构的样例：含注释、未知键与 CRLF。
    fn sample_ini() -> String {
        [
            "; 本机配置（注释必须保留）",
            "[Graphics]",
            "FullScreen=True",
            "DoorAnimation=True",
            "Resolution=1024",
            "",
            "[Network]",
            "UseConfig=False",
            "IPAddress=10.0.0.5",
            "Port=7100",
            "",
            "[Sound]",
            "Volume=80",
            "Music=60",
            "",
            "[Game]",
            "AccountID=tester",
            "Password=secret",
            "SkillMode=True",
            "SkillBar=False",
            "Effect=False",
            "DropView=False",
            "NameView=False",
            "HPMPView=False",
            "TransparentChat=True",
            "NewMove=True",
            "UIScalePercent=125",
            "FontName=微软雅黑",
            "",
            "[Filter]",
            "FilterNormalChat=True",
            "FilterGuildChat=True",
            "",
        ].join("\r\n")
    }

    fn write_sample(path: &Path) {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(sample_ini().as_bytes());
        fs::write(path, bytes).unwrap();
    }

    #[test]
    fn load_reads_csharp_keys_and_missing_file_uses_defaults() {
        let path = temp_path("load.ini");
        let missing = ClientConfig::load(&path);
        assert_eq!(missing, ClientConfig::default(), "文件缺失应全部取 C# 默认值");
        assert!(!missing.door_animation, "C# DoorAnimation 默认 false（不播开门动画）");
        assert!(!missing.use_config);
        assert_eq!(missing.ip_address, "127.0.0.1");
        assert_eq!(missing.port, 7000);

        write_sample(&path);
        let cfg = ClientConfig::load(&path);
        assert!(cfg.door_animation, "Graphics.DoorAnimation");
        assert!(!cfg.use_config, "UseConfig=False 时忽略 IP/Port");
        assert_eq!(cfg.ip_address, "127.0.0.1");
        assert_eq!(cfg.port, 7000);
        assert_eq!((cfg.volume, cfg.music_volume), (80, 60));
        assert_eq!(cfg.account, "tester");
        assert_eq!(cfg.password, "secret");
        assert!(cfg.skill_mode && !cfg.skill_bar && !cfg.effect && !cfg.drop_view);
        assert!(!cfg.name_view && !cfg.hp_view && cfg.transparent_chat && cfg.new_move);
        assert_eq!(cfg.ui_scale_percent, 125);
        assert_eq!(cfg.chat_filters, [true, false, false, false, false, false, false, true]);

        fs::write(&path, "[Game]\r\nAccountID=  spaced  \r\n").unwrap();
        assert_eq!(ClientConfig::load(&path).account, "spaced", "AccountID 去首尾空白");
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn network_use_config_and_invalid_values_are_sanitized() {
        let path = temp_path("net.ini");
        let text = [
            "[Network]", "UseConfig=True", "IPAddress=192.168.1.9", "Port=7555",
            "[Sound]", "Volume=250", "Music=-3",
            "[Game]", "SkillMode=yes", "UIScalePercent=999", "HPMPView=1",
            "[Filter]", "FilterNormalChat=notabool",
        ].join("\r\n");
        fs::write(&path, text).unwrap();
        let cfg = ClientConfig::load(&path);
        assert!(cfg.use_config);
        assert_eq!(cfg.ip_address, "192.168.1.9");
        assert_eq!(cfg.port, 7555);
        assert_eq!(cfg.volume, 100, "C# Volume setter 把 >100 夹到 100");
        assert_eq!(cfg.music_volume, 0, "C# MusicVolume setter 把 <=0 夹到 0");
        // C# bool.TryParse 不认 yes/1：非法值回退默认。
        assert!(!cfg.skill_mode);
        assert!(cfg.hp_view, "非法布尔回退默认 true");
        assert_eq!(cfg.ui_scale_percent, 200, "UI 缩放夹到 100..=200");
        assert!(!cfg.chat_filters[0]);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn save_preserves_comments_unknown_keys_bom_and_crlf() {
        let path = temp_path("save.ini");
        write_sample(&path);
        let mut cfg = ClientConfig::load(&path);
        cfg.door_animation = false;
        cfg.volume = 33;
        cfg.skill_mode = false;
        cfg.chat_filters[1] = true;
        cfg.save(&path).unwrap();

        let raw = fs::read(&path).unwrap();
        assert!(raw.starts_with(&[0xEF, 0xBB, 0xBF]), "保留 UTF-8 BOM");
        let text = String::from_utf8(raw[3..].to_vec()).unwrap();
        assert!(text.contains("\r\n"), "保留 CRLF");
        assert!(!text.replace("\r\n", "").contains('\n'), "不应混入单独的 LF");
        assert!(text.contains("; 本机配置（注释必须保留）"));
        assert!(text.contains("FullScreen=True"), "未知键保留");
        assert!(text.contains("FontName=微软雅黑"));
        assert!(text.contains("AccountID=tester") && text.contains("Password=secret"),
            "账号密码是只读项，保存不得改动");
        assert!(text.contains("IPAddress=10.0.0.5") && text.contains("Port=7100"));
        assert!(text.contains("DoorAnimation=True"), "DoorAnimation 不在写入清单也保持原值");
        assert!(text.contains("Volume=33"));
        assert!(text.contains("SkillMode=False"));
        assert!(text.contains("FilterWhisperChat=True"));
        assert!(text.contains("FilterNormalChat=True"), "未改动的过滤项保持 True");
        let count = text.matches("[Game]").count();
        assert_eq!(count, 1, "不应产生重复分节");

        // 再次读取应得到写入后的值（且 DoorAnimation 读回原值）。
        let again = ClientConfig::load(&path);
        assert!(!again.skill_mode && again.chat_filters[1]);
        assert_eq!(again.volume, 33);
        assert!(again.door_animation);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn save_appends_missing_keys_and_sections_on_empty_file() {
        let path = temp_path("empty.ini");
        let cfg = ClientConfig::default();
        cfg.save(&path).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("[Sound]\r\nVolume=100\r\nMusic=100"));
        assert!(text.contains("[Game]\r\nSkillMode=False\r\nSkillBar=True"));
        assert!(text.contains("HPMPView=True"));
        assert!(text.contains("UIScalePercent=100"));
        assert!(text.contains("[Filter]\r\nFilterNormalChat=False"));
        assert!(text.contains("FilterGuildChat=False"));
        let loaded = ClientConfig::load(&path);
        assert_eq!(loaded, ClientConfig::default(), "默认值写出再读回应完全一致");
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn save_inserts_missing_key_inside_existing_section() {
        let path = temp_path("insert.ini");
        fs::write(&path, "; head\r\n[Game]\r\nAccountID=a\r\n\r\n[Other]\r\nX=1\r\n").unwrap();
        let mut cfg = ClientConfig::default();
        cfg.skill_mode = true;
        cfg.save(&path).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        let game_start = text.find("[Game]").unwrap();
        let other_start = text.find("[Other]").unwrap();
        let key_pos = text.find("SkillMode=True").unwrap();
        assert!(game_start < key_pos && key_pos < other_start,
            "缺失键应插在 [Game] 节内部而不是追加成新节");
        assert_eq!(text.matches("[Game]").count(), 1);
        assert!(text.contains("X=1"), "其它节保留");
        assert!(text.starts_with("; head\r\n"));
        let _ = fs::remove_file(&path);
    }
}
