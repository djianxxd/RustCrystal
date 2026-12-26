//! NPC 脚本文本解析：只实现 Rust 服务端纵切需要的页/段/条件/动作子集。
//!
//! 支持的写法沿用 Crystal：
//!   [@MAIN] / #IF / #SAY / #ACT / #ELSESAY / #ELSEACT / GOTO / MOVE / ...
//! 对话里的 `<文字/@KEY>` 会原样下发给客户端，客户端据此渲染按钮。

use std::collections::HashMap;
use std::fs;
use std::path::Path;

/// C# `Globals.FlagIndexCount`：`PlayerInfo.Flags` 的合法下标范围 0..1999。
pub const FLAG_INDEX_COUNT: u16 = 1999;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompareOp {
    Greater,
    GreaterEqual,
    Less,
    LessEqual,
    Equal,
    NotEqual,
}

impl CompareOp {
    pub fn matches(self, left: i64, right: i64) -> bool {
        match self {
            CompareOp::Greater => left > right,
            CompareOp::GreaterEqual => left >= right,
            CompareOp::Less => left < right,
            CompareOp::LessEqual => left <= right,
            CompareOp::Equal => left == right,
            CompareOp::NotEqual => left != right,
        }
    }
}

#[derive(Clone, Debug)]
pub enum ScriptCheck {
    Level { op: CompareOp, value: i64 },
    Gold { op: CompareOp, value: i64 },
    PkPoint { op: CompareOp, value: i64 },
    Class { op: CompareOp, value: i64 },
    /// `CHECKGENDER Male/Female`（0 男 / 1 女）。
    Gender(u8),
    /// `CHECKCLASS Wizard` 等具名职业（0 战士 / 1 法师 / 2 道士 / 3 刺客 / 4 弓手）。
    ClassId(u8),
    Random { op: CompareOp, value: i64 },
    Map(String),
    Item { name: String, count: i64 },
    BagSpace,
    /// `CHECK [index] 0|1`：检查 `PlayerInfo.Flags[index]`（C# `CheckType.Check`）。
    Flag { index: u16, on: bool },
    /// `PETCOUNT <op> <count>`：比较当前召唤兽数量（C# `CheckType.PetCount`）。
    PetCount { op: CompareOp, value: i64 },
    /// `PETLEVEL <op> <level>`：逐只比较宠物等级，最后一只的结果为准（C# `CheckType.PetLevel`）。
    PetLevel { op: CompareOp, value: i64 },
    /// `CHECKPET <怪物名>`：是否存在同名召唤兽（C# `CheckType.CheckPet`）。
    CheckPet(String),
    /// `CHECKMON <op> <数量> <地图名> [实例号]`：比较目标地图怪物总数（C# `CheckType.CheckMon`）。
    MonCount { op: CompareOp, value: i64, map: String, instance: i32 },
    /// `ISADMIN`：检查玩家是否具备 GM 权限（C# `CheckType.IsAdmin` → `PlayerObject.IsGM`）。
    IsAdmin,
    /// `CHECKQUEST <index> ACTIVE|COMPLETE`：C# `CheckType.CheckQuest`。
    /// 原版仅 `ACTIVE`（忽略大小写）检查进行中任务，其余参数一律检查已完成任务；
    /// 真实脚本中的 `1` / `0` 因此同样按已完成任务判定。
    Quest { index: i32, active: bool },
    /// `CONQUESTOWNER <城编号>`：玩家所在行会是否为该城城主（C# `CheckType.ConquestOwner`）。
    ConquestOwner(i32),
    /// `AFFORDGUARD|AFFORDGATE|AFFORDWALL <城编号> <设施编号>`：行会金库能否支付修理费。
    AffordConquest { kind: u8, conquest: i32, index: i32 },
}

#[derive(Clone, Debug)]
pub enum ScriptAction {
    Move { map: String, x: i32, y: i32 },
    Goto(String),
    GiveGold(i64),
    TakeGold(i64),
    GiveItem { name: String, count: u16 },
    TakeItem { name: String, count: u16 },
    GiveExp(i64),
    GiveHp(i32),
    GiveMp(i32),
    /// 播放音效（原版 NPC 脚本 `PLAYSOUND <编号>` / `PLAYMUSIC <编号>`）。
    PlaySound(i32),
    LocalMessage(String),
    /// 学习技能（原版 `GIVESKILL <技能名> <等级>`）。
    GiveSkill { name: String, level: u8 },
    /// 遗忘技能（原版 `REMOVESKILL <技能名>`，`Server/MirObjects/NPC/NPCSegment.cs:3994`）。
    RemoveSkill { name: String },
    /// 改职业并清理新职业用不了的技能（原版 `CHANGECLASS <职业>`，`NPCSegment.cs:3926`）。
    ChangeClass { class_name: String },
    /// `SET [index] 0|1`：设置 `PlayerInfo.Flags[index]`（C# `ActionType.Set`）。
    SetFlag { index: u16, on: bool },
    /// `GIVEPET <怪物名> [数量] [等级]`（C# `ActionType.GivePet`，数量≤5、等级≤7）。
    GivePet { name: String, count: u8, level: u8 },
    /// `CLEARPETS`（C# `ActionType.ClearPets`）。
    ClearPets,
    /// `REMOVEPET <怪物名>`（C# `ActionType.RemovePet`）。
    RemovePet(String),
    /// `PARAM1 <地图名> [实例号]`：设置段内刷怪目标地图（C# `ActionType.Param1`）。
    SetParam1 { map: String, instance: i32 },
    /// `PARAM2 <X>`：设置段内刷怪坐标 X（C# `ActionType.Param2`）。
    SetParam2(i32),
    /// `PARAM3 <Y>`：设置段内刷怪坐标 Y（C# `ActionType.Param3`）。
    SetParam3(i32),
    /// `MONGEN <怪物名> <数量>`：按段内 PARAM1/2/3 刷怪（C# `ActionType.Mongen`）。
    MonGen { name: String, count: u8 },
    /// `MONCLEAR <地图名> [实例号] [怪物名]`：清空目标地图怪物（C# `ActionType.MonClear`）。
    MonClear { map: String, instance: i32, monster_name: String },
    /// 含 `%INPUTSTR` 的动态动作行：执行时按 NPC 输入展开后重新解析
    /// （对应 C# `NPCSegment.Act` 对 `param[j]` 的 `%INPUTSTR` 替换）。
    /// `CONQUESTGUARD|CONQUESTGATE|CONQUESTWALL <城编号> <设施编号>`：重新雇佣/修复城防设施。
    ConquestRepair { kind: u8, conquest: i32, index: i32 },
    Raw(String),
    Break,
}

#[derive(Clone, Debug, Default)]
pub struct NpcSegment {
    pub checks: Vec<ScriptCheck>,
    pub say: Vec<String>,
    pub acts: Vec<ScriptAction>,
    pub else_say: Vec<String>,
    pub else_acts: Vec<ScriptAction>,
}

#[derive(Clone, Debug, Default)]
pub struct NpcPage {
    pub key: String,
    pub segments: Vec<NpcSegment>,
}

#[derive(Clone, Debug, Default)]
pub struct ShopGood {
    pub name: String,
    pub count: u16,
}

#[derive(Clone, Debug, Default)]
pub struct NpcScript {
    pub file: String,
    pub pages: HashMap<String, NpcPage>,
    pub goods: Vec<ShopGood>,
    /// `[Types]` 段：允许在本 NPC 出售/修理的物品类型（C# `NPCScript.Types`）。
    pub types: Vec<u8>,
    /// `[UsedTypes]` 段：允许进入二手商品的物品类型（C# `NPCScript.UsedTypes`）。
    pub used_types: Vec<u8>,
}

impl NpcScript {
    pub fn page(&self, key: &str) -> Option<&NpcPage> {
        self.pages.get(&normalize_key(key))
    }

    /// 当前页可见的按钮，服务端用它做最基本的跳转校验。
    pub fn buttons(&self, key: &str) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(page) = self.page(key) {
            for segment in &page.segments {
                for line in segment.say.iter().chain(segment.else_say.iter()) {
                    for button in buttons_in(line) {
                        if !out.contains(&button) {
                            out.push(button);
                        }
                    }
                }
                for action in segment.acts.iter().chain(segment.else_acts.iter()) {
                    if let ScriptAction::Goto(target) = action {
                        if !out.contains(target) {
                            out.push(target.clone());
                        }
                    }
                }
            }
        }
        out
    }
}

/// 对话行里的 `<显示文字/@KEY>`，返回标准化后的 `@KEY`。
pub fn buttons_in(line: &str) -> Vec<String> {
    let bytes = line.as_bytes();
    let mut buttons = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        let Some(end) = line[i + 1..].find('>') else { break };
        let end = i + 1 + end;
        let inner = &line[i + 1..end];
        if let Some(pos) = inner.find("/@@").or_else(|| inner.find("/@")) {
            let key = inner[pos + 1..].trim();
            if !key.is_empty() {
                let key = normalize_key(key);
                if !buttons.contains(&key) {
                    buttons.push(key);
                }
            }
        }
        i = end + 1;
    }
    buttons
}

/// 保留原版 `[@@输入页]` 的双 `@` 标记，其余页键归一化为 `@KEY` 并大写。
pub fn normalize_key(raw: &str) -> String {
    let raw = raw.trim().trim_matches('[').trim_matches(']').trim();
    let (prefix, rest) = if let Some(rest) = raw.strip_prefix("@@") {
        ("@@", rest.trim_start_matches('@').trim())
    } else {
        ("@", raw.trim_start_matches('@').trim())
    };
    let mut key = String::from(prefix);
    key.push_str(&rest.to_ascii_uppercase());
    key
}

/// C# `NPCScript.Call` 的 `[@@` 输入页判定（对应 `key.StartsWith("[@@")`）。
pub fn is_input_page(key: &str) -> bool {
    let trimmed = key.trim();
    trimmed.starts_with("[@@") || trimmed.starts_with("@@")
}

/// C# `NPCSegment.Act` 的 `%INPUTSTR` 替换。
pub fn expand_input_str(text: &str, input: Option<&str>) -> String {
    match input {
        Some(value) => text.replace("%INPUTSTR", value),
        None => text.to_string(),
    }
}

/// 展开动作中的 `%INPUTSTR`；`Raw` 动作在展开后按同一套规则重新解析。
pub fn expand_script_action(action: &ScriptAction, input: Option<&str>) -> Option<ScriptAction> {
    if let ScriptAction::Raw(raw) = action {
        return parse_action(&expand_input_str(raw, input));
    }
    let expand = |s: &str| expand_input_str(s, input);
    Some(match action {
        ScriptAction::Move { map, x, y } => ScriptAction::Move {
            map: expand(map), x: *x, y: *y,
        },
        ScriptAction::Goto(target) => ScriptAction::Goto(normalize_key(&expand(target))),
        ScriptAction::GiveGold(v) => ScriptAction::GiveGold(*v),
        ScriptAction::TakeGold(v) => ScriptAction::TakeGold(*v),
        ScriptAction::GiveItem { name, count } => ScriptAction::GiveItem {
            name: expand(name), count: *count,
        },
        ScriptAction::TakeItem { name, count } => ScriptAction::TakeItem {
            name: expand(name), count: *count,
        },
        ScriptAction::GiveExp(v) => ScriptAction::GiveExp(*v),
        ScriptAction::GiveHp(v) => ScriptAction::GiveHp(*v),
        ScriptAction::GiveMp(v) => ScriptAction::GiveMp(*v),
        ScriptAction::PlaySound(v) => ScriptAction::PlaySound(*v),
        ScriptAction::LocalMessage(msg) => ScriptAction::LocalMessage(expand(msg)),
        ScriptAction::GiveSkill { name, level } => ScriptAction::GiveSkill {
            name: expand(name), level: *level,
        },
        ScriptAction::RemoveSkill { name } => ScriptAction::RemoveSkill { name: expand(name) },
        ScriptAction::ChangeClass { class_name } => ScriptAction::ChangeClass {
            class_name: expand(class_name),
        },
        ScriptAction::SetFlag { index, on } => ScriptAction::SetFlag { index: *index, on: *on },
        ScriptAction::GivePet { name, count, level } => ScriptAction::GivePet {
            name: expand(name), count: *count, level: *level,
        },
        ScriptAction::ClearPets => ScriptAction::ClearPets,
        ScriptAction::RemovePet(name) => ScriptAction::RemovePet(expand(name)),
        ScriptAction::SetParam1 { map, instance } => ScriptAction::SetParam1 {
            map: expand(map), instance: *instance,
        },
        ScriptAction::SetParam2(v) => ScriptAction::SetParam2(*v),
        ScriptAction::SetParam3(v) => ScriptAction::SetParam3(*v),
        ScriptAction::MonGen { name, count } => ScriptAction::MonGen {
            name: expand(name), count: *count,
        },
        ScriptAction::MonClear { map, instance, monster_name } => ScriptAction::MonClear {
            map: expand(map), instance: *instance, monster_name: expand(monster_name),
        },
        ScriptAction::ConquestRepair { kind, conquest, index } => ScriptAction::ConquestRepair {
            kind: *kind, conquest: *conquest, index: *index,
        },
        ScriptAction::Raw(raw) => ScriptAction::Raw(expand(raw)),
        ScriptAction::Break => ScriptAction::Break,
    })
}

fn normalize_path(raw: &str) -> String {
    raw.trim().trim_matches('"').replace('\\', "/")
        .trim_start_matches("./").trim_end_matches(".txt")
        .trim().to_ascii_lowercase()
}

/// 递归读取 Envir/NPCs 下所有 .txt，键是 NPC 表脚本字段的规范化路径。
pub fn load_scripts(dir: &Path) -> Result<HashMap<String, NpcScript>, String> {
    let mut out = HashMap::new();
    if dir.is_dir() {
        load_scripts_dir(dir, dir, &mut out)?;
    }
    Ok(out)
}

fn load_scripts_dir(root: &Path, dir: &Path, out: &mut HashMap<String, NpcScript>) -> Result<(), String> {
    let entries = fs::read_dir(dir)
        .map_err(|e| format!("读取 {} 失败：{e}", dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            load_scripts_dir(root, &path, out)?;
            continue;
        }
        if path.extension().and_then(|s| s.to_str()) != Some("txt") {
            continue;
        }
        let raw = match fs::read(&path) {
            Ok(raw) => raw,
            Err(_) => continue,
        };
        let text = String::from_utf8_lossy(&raw);
        let text = text.trim_start_matches('\u{feff}');
        let relative = path.strip_prefix(root).unwrap_or(&path);
        let file = relative.to_string_lossy();
        let script = parse_script(&file, text);
        out.insert(normalize_path(&file), script);
    }
    Ok(())
}

pub fn lookup<'a>(scripts: &'a HashMap<String, NpcScript>, script_name: &str) -> Option<&'a NpcScript> {
    scripts.get(&normalize_path(script_name))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    None,
    Check,
    Say,
    Act,
    ElseSay,
    ElseAct,
}

fn parse_script(file: &str, text: &str) -> NpcScript {
    let mut script = NpcScript { file: file.to_string(), ..Default::default() };
    let mut current_page: Option<String> = None;
    let mut section = String::new();
    let mut mode = Mode::None;
    let mut segment = NpcSegment::default();

    for raw_line in text.lines() {
        let line = raw_line.trim_end();
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with(';') {
            continue;
        }

        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            flush_segment(&mut script, current_page.as_deref(), &mut segment);
            mode = Mode::None;
            let inner = trimmed[1..trimmed.len() - 1].trim();
            if inner.starts_with('@') {
                let key = normalize_key(inner);
                script.pages.entry(key.clone()).or_insert_with(|| NpcPage {
                    key: key.clone(),
                    segments: Vec::new(),
                });
                current_page = Some(key);
                section.clear();
            } else {
                current_page = None;
                section = inner.to_ascii_uppercase();
            }
            continue;
        }

        if section == "TRADE" {
            parse_good(trimmed, &mut script.goods);
            continue;
        }
        if section == "TYPES" {
            if let Ok(kind) = trimmed.parse::<u8>() {
                if !script.types.contains(&kind) {
                    script.types.push(kind);
                }
            }
            continue;
        }
        if section == "USEDTYPES" {
            if let Ok(kind) = trimmed.parse::<u8>() {
                if !script.used_types.contains(&kind) {
                    script.used_types.push(kind);
                }
            }
            continue;
        }
        if !section.is_empty() || current_page.is_none() {
            continue;
        }

        if let Some(directive) = trimmed.strip_prefix('#') {
            let directive = directive.split_whitespace().next().unwrap_or("").to_ascii_uppercase();
            match directive.as_str() {
                "IF" => {
                    // #IF 开启一个新段；同一页可以有多段条件。
                    if !segment_is_empty(&segment) {
                        flush_segment(&mut script, current_page.as_deref(), &mut segment);
                    }
                    mode = Mode::Check;
                }
                "SAY" => mode = Mode::Say,
                "ACT" => mode = Mode::Act,
                "ELSESAY" => mode = Mode::ElseSay,
                "ELSEACT" => mode = Mode::ElseAct,
                _ => mode = Mode::None,
            }
            continue;
        }

        if mode == Mode::None {
            continue;
        }
        match mode {
            Mode::Check => {
                if let Some(check) = parse_check(trimmed) {
                    segment.checks.push(check);
                }
            }
            Mode::Say => segment.say.push(line.to_string()),
            Mode::Act => {
                if let Some(action) = parse_action(trimmed) {
                    segment.acts.push(action);
                }
            }
            Mode::ElseSay => segment.else_say.push(line.to_string()),
            Mode::ElseAct => {
                if let Some(action) = parse_action(trimmed) {
                    segment.else_acts.push(action);
                }
            }
            Mode::None => {}
        }
    }
    flush_segment(&mut script, current_page.as_deref(), &mut segment);
    script
}

fn segment_is_empty(segment: &NpcSegment) -> bool {
    segment.checks.is_empty() && segment.say.is_empty() && segment.acts.is_empty()
        && segment.else_say.is_empty() && segment.else_acts.is_empty()
}

fn flush_segment(script: &mut NpcScript, page: Option<&str>, segment: &mut NpcSegment) {
    if segment_is_empty(segment) {
        return;
    }
    if let Some(key) = page {
        if let Some(page) = script.pages.get_mut(key) {
            page.segments.push(std::mem::take(segment));
        }
    } else {
        *segment = NpcSegment::default();
    }
}

fn parse_good(line: &str, goods: &mut Vec<ShopGood>) {
    let mut parts = line.split_whitespace();
    let Some(name) = parts.next() else { return };
    let count = parts.next().and_then(|v| v.parse::<u16>().ok()).unwrap_or(1).max(1);
    goods.push(ShopGood { name: name.to_string(), count });
}

fn parse_compare_op(text: &str) -> Option<CompareOp> {
    match text {
        ">=" => Some(CompareOp::GreaterEqual),
        "<=" => Some(CompareOp::LessEqual),
        "==" | "=" => Some(CompareOp::Equal),
        "!=" | "<>" => Some(CompareOp::NotEqual),
        ">" => Some(CompareOp::Greater),
        "<" => Some(CompareOp::Less),
        _ => None,
    }
}

fn parse_compare(rest: &str) -> Option<(CompareOp, i64)> {
    let rest = rest.trim();
    for text in [">=", "<=", "==", "!=", "<>", ">", "<", "="] {
        if let Some(pos) = rest.find(text) {
            let value = rest[pos + text.len()..].trim().parse().ok()?;
            return Some((parse_compare_op(text)?, value));
        }
    }
    None
}

fn gender_from_name(raw: &str) -> Option<u8> {
    match raw.trim().to_ascii_uppercase().as_str() {
        "MALE" | "MAN" | "男" => Some(0),
        "FEMALE" | "WOMAN" | "女" => Some(1),
        _ => None,
    }
}

fn class_id_from_name(raw: &str) -> Option<u8> {
    match raw.trim().to_ascii_uppercase().as_str() {
        "WARRIOR" | "战士" => Some(0),
        "WIZARD" | "MAGE" | "法师" => Some(1),
        "TAOIST" | "道士" => Some(2),
        "ASSASSIN" | "刺客" => Some(3),
        "ARCHER" | "弓手" => Some(4),
        _ => None,
    }
}

/// C# `regexFlag.Match(parts[1])` + `uint.TryParse(parts[2])` + `Convert.ToBoolean`。
/// `CHECK`/`SET` 均不接受变量替换（原版注释「cant use stored var」）。
fn parse_flag_args(line: &str) -> Option<(u16, bool)> {
    let words: Vec<&str> = line.split_whitespace().collect();
    if words.len() < 3 {
        return None;
    }
    let raw = words[1];
    let start = raw.find('[')?;
    let end = raw[start + 1..].find(']')? + start + 1;
    let index = raw[start + 1..end].trim().parse::<u16>().ok()?;
    if index >= FLAG_INDEX_COUNT {
        return None;
    }
    let on = words[2].parse::<u32>().ok()? != 0;
    Some((index, on))
}

fn parse_check(line: &str) -> Option<ScriptCheck> {
    let mut parts = line.split_whitespace();
    let command = parts.next()?.to_ascii_uppercase();
    let rest = line[command.len()..].trim();
    match command.as_str() {
        "LEVEL" => {
            let (op, value) = parse_compare(rest)?;
            Some(ScriptCheck::Level { op, value })
        }
        "CHECKGOLD" => {
            let (op, value) = parse_compare(rest)?;
            Some(ScriptCheck::Gold { op, value })
        }
        "CHECKPKPOINT" => {
            let (op, value) = parse_compare(rest)?;
            Some(ScriptCheck::PkPoint { op, value })
        }
        "CHECKCLASS" => {
            if let Some((op, value)) = parse_compare(rest) {
                Some(ScriptCheck::Class { op, value })
            } else {
                class_id_from_name(rest).map(ScriptCheck::ClassId)
            }
        }
        "CHECKGENDER" => gender_from_name(rest).map(ScriptCheck::Gender),
        "RANDOM" => {
            let (op, value) = parse_compare(rest)?;
            Some(ScriptCheck::Random { op, value })
        }
        "CHECKMAP" => Some(ScriptCheck::Map(rest.to_string())),
        "CHECKITEM" | "CHECKEQUIP" => {
            let mut words = rest.split_whitespace();
            let name = words.next()?.to_string();
            let count = words.next().and_then(|v| v.parse().ok()).unwrap_or(1);
            Some(ScriptCheck::Item { name, count })
        }
        "HASBAGSPACE" => Some(ScriptCheck::BagSpace),
        "CHECK" => {
            let (index, on) = parse_flag_args(line)?;
            Some(ScriptCheck::Flag { index, on })
        }
        "PETCOUNT" => {
            let (op, value) = parse_compare(rest)?;
            Some(ScriptCheck::PetCount { op, value })
        }
        "PETLEVEL" => {
            let (op, value) = parse_compare(rest)?;
            Some(ScriptCheck::PetLevel { op, value })
        }
        "CHECKPET" => Some(ScriptCheck::CheckPet(parts.next()?.to_string())),
        "CHECKMON" => {
            // C# `CheckType.CheckMon`：`CHECKMON <op> <数量> <地图名> [实例号=1]`。
            let words: Vec<&str> = rest.split_whitespace().collect();
            if words.len() < 3 { return None; }
            let op = parse_compare_op(words[0])?;
            let value = words[1].parse().ok()?;
            let map = words[2].to_string();
            let instance = words.get(3).and_then(|v| v.parse::<i32>().ok()).unwrap_or(1).max(1);
            Some(ScriptCheck::MonCount { op, value, map, instance })
        }
        "ISADMIN" => Some(ScriptCheck::IsAdmin),
        "CHECKQUEST" => {
            let words: Vec<&str> = rest.split_whitespace().collect();
            if words.len() < 2 { return None; }
            let index = words[0].parse::<i32>().ok()?;
            let active = words[1].eq_ignore_ascii_case("ACTIVE");
            Some(ScriptCheck::Quest { index, active })
        }
        "CONQUESTOWNER" => rest.parse::<i32>().ok().map(ScriptCheck::ConquestOwner),
        "AFFORDGUARD" | "AFFORDGATE" | "AFFORDWALL" => {
            let kind = match command.as_str() {
                "AFFORDGUARD" => crate::data::CONQUEST_GUARD,
                "AFFORDGATE" => crate::data::CONQUEST_GATE,
                _ => crate::data::CONQUEST_WALL,
            };
            let words: Vec<&str> = rest.split_whitespace().collect();
            if words.len() < 2 { return None; }
            Some(ScriptCheck::AffordConquest {
                kind,
                conquest: words[0].parse().ok()?,
                index: words[1].parse().ok()?,
            })
        }
        _ => None,
    }
}

fn parse_action(line: &str) -> Option<ScriptAction> {
    parse_action_inner(line).or_else(|| {
        line.to_ascii_uppercase().contains("%INPUTSTR")
            .then(|| ScriptAction::Raw(line.to_string()))
    })
}

fn parse_action_inner(line: &str) -> Option<ScriptAction> {
    let mut parts = line.split_whitespace();
    let command = parts.next()?.to_ascii_uppercase();
    match command.as_str() {
        "MOVE" => {
            let map = parts.next()?.to_string();
            let x = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
            let y = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
            Some(ScriptAction::Move { map, x, y })
        }
        "GOTO" | "GROUPGOTO" | "CALL" => {
            let target = parts.next()?;
            Some(ScriptAction::Goto(normalize_key(target)))
        }
        "GIVEGOLD" => Some(ScriptAction::GiveGold(parts.next()?.parse().ok()?)),
        "TAKEGOLD" => Some(ScriptAction::TakeGold(parts.next()?.parse().ok()?)),
        "GIVEEXP" => Some(ScriptAction::GiveExp(parts.next()?.parse().ok()?)),
        "GIVEHP" => Some(ScriptAction::GiveHp(parts.next()?.parse().ok()?)),
        "GIVEMP" => Some(ScriptAction::GiveMp(parts.next()?.parse().ok()?)),
        "PLAYSOUND" | "PLAYMUSIC" => Some(ScriptAction::PlaySound(parts.next()?.parse().ok()?)),
        "GIVEITEM" => {
            let name = parts.next()?.to_string();
            let count = parts.next().and_then(|v| v.parse().ok()).unwrap_or(1);
            Some(ScriptAction::GiveItem { name, count })
        }
        "TAKEITEM" => {
            let name = parts.next()?.to_string();
            let count = parts.next().and_then(|v| v.parse().ok()).unwrap_or(1);
            Some(ScriptAction::TakeItem { name, count })
        }
        "LOCALMESSAGE" | "GLOBALMESSAGE" => {
            let message = line[command.len()..].trim().to_string();
            if message.is_empty() { None } else { Some(ScriptAction::LocalMessage(message)) }
        }
        "GIVESKILL" => {
            // C# NPCSegment.cs:815：`GIVESKILL <技能名> <等级>`，技能名只有一个词、等级取第 3 段；
            // 少于 3 段直接忽略。等级解析失败按 0，超过 3 按 3。
            let name = parts.next()?.to_string();
            let level = parts.next()?.parse::<u8>().map(|v| v.min(3)).unwrap_or(0);
            Some(ScriptAction::GiveSkill { name, level })
        }
        "REMOVESKILL" => {
            // C# NPCSegment.cs:822：`REMOVESKILL <技能名>`。
            let name = parts.next()?.to_string();
            Some(ScriptAction::RemoveSkill { name })
        }
        "CHANGECLASS" => {
            // C# NPCSegment.cs:776：`CHANGECLASS <职业>`。
            let class_name = parts.next()?.to_string();
            Some(ScriptAction::ChangeClass { class_name })
        }
        "SET" => {
            let (index, on) = parse_flag_args(line)?;
            Some(ScriptAction::SetFlag { index, on })
        }
        "GIVEPET" => {
            let name = parts.next()?.to_string();
            let count = parts.next().and_then(|v| v.parse::<u8>().ok()).unwrap_or(1).min(5);
            let level = parts.next().and_then(|v| v.parse::<u8>().ok()).unwrap_or(0).min(7);
            Some(ScriptAction::GivePet { name, count, level })
        }
        "REMOVEPET" => Some(ScriptAction::RemovePet(parts.next()?.to_string())),
        "CLEARPETS" => Some(ScriptAction::ClearPets),
        "PARAM1" => {
            // C# `ActionType.Param1`：param[0] 为地图名，param[1] 为地图实例号（默认 1）。
            let map = parts.next()?.to_string();
            let instance = parts.next().and_then(|v| v.parse::<i32>().ok()).unwrap_or(1).max(1);
            Some(ScriptAction::SetParam1 { map, instance })
        }
        "PARAM2" => Some(ScriptAction::SetParam2(parts.next()?.parse().ok()?)),
        "PARAM3" => Some(ScriptAction::SetParam3(parts.next()?.parse().ok()?)),
        "MONGEN" => {
            // C# `ActionType.Mongen`：`MONGEN <怪物名> [数量=1]`，数量按 byte 解析。
            let name = parts.next()?.to_string();
            let count = parts.next().and_then(|v| v.parse::<u8>().ok()).unwrap_or(1);
            Some(ScriptAction::MonGen { name, count })
        }
        "MONCLEAR" => {
            // C# `ActionType.MonClear`：`MONCLEAR <地图名> [实例号=1] [怪物名]`。
            let map = parts.next()?.to_string();
            let instance = parts.next().and_then(|v| v.parse::<i32>().ok()).unwrap_or(1).max(1);
            let monster_name = parts.next().unwrap_or("").to_string();
            Some(ScriptAction::MonClear { map, instance, monster_name })
        }
        "CONQUESTGUARD" | "CONQUESTGATE" | "CONQUESTWALL" => {
            let kind = match command.as_str() {
                "CONQUESTGUARD" => crate::data::CONQUEST_GUARD,
                "CONQUESTGATE" => crate::data::CONQUEST_GATE,
                _ => crate::data::CONQUEST_WALL,
            };
            let conquest = parts.next()?.parse().ok()?;
            let index = parts.next()?.parse().ok()?;
            Some(ScriptAction::ConquestRepair { kind, conquest, index })
        }
        "BREAK" => Some(ScriptAction::Break),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pages_segments_buttons_and_actions() {
        let text = r#"
[@MAIN]
#IF
CHECKGOLD > 1999
#SAY
<盟重土城/@BichonWall> <关闭/@exit>
#ACT
MOVE 3 330 330
TAKEGOLD 2000
#ELSEACT
GOTO @gold

[@gold]
#SAY
金币不足。

[TRADE]
金创药(小) 5
魔法药(小) 10
"#;
        let script = parse_script("传送员/传送员.txt", text);
        let main = script.page("@main").unwrap();
        assert_eq!(main.segments.len(), 1);
        let segment = &main.segments[0];
        assert!(matches!(segment.checks[0], ScriptCheck::Gold { op: CompareOp::Greater, value: 1999 }));
        assert_eq!(buttons_in(&segment.say[0]), vec!["@BICHONWALL", "@EXIT"]);
        assert!(segment.acts.iter().any(|a| matches!(a, ScriptAction::Move { map, .. } if map == "3")));
        assert!(segment.acts.iter().any(|a| matches!(a, ScriptAction::TakeGold(2000))));
        assert!(script.page("@gold").is_some());
        assert_eq!(script.goods.len(), 2);
    }

    #[test]
    fn loads_existing_npc_scripts() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
            .join("Crystal").join("Build").join("Server").join("Release")
            .join("Envir").join("NPCs");
        let scripts = load_scripts(&root).unwrap();
        assert!(scripts.len() > 100, "应读到至少 100 个 NPC 脚本文档，实际 {}", scripts.len());
        let teleport = lookup(&scripts, "传送员/传送员").expect("应读到传送员脚本");
        assert!(teleport.page("@main").is_some());
        assert!(teleport.page("@safezone").is_some());
        assert!(teleport.page("@go_safebichon_city").unwrap().segments.iter()
            .any(|s| s.acts.iter().any(|a| matches!(a, ScriptAction::Move { map, x: 328, y: 264, .. } if map == "0"))));
    }

    #[test]
    fn parses_skill_and_class_actions_like_csharp_npc_segment() {
        // C# NPCSegment.cs:776 / 815 / 822：GIVESKILL 取第 2 段技能名与第 3 段等级，少于 3 段忽略；
        // `GIVESKILL Half Moon 3` 在 C# 里技能名是 "Half"、等级段是 "Moon"（解析失败按 0），
        // 不会把 "Half Moon" 拼成技能名。
        assert!(matches!(
            parse_action("GIVESKILL Fencing 3"),
            Some(ScriptAction::GiveSkill { name, level: 3 }) if name == "Fencing"
        ));
        assert!(matches!(
            parse_action("GIVESKILL Fencing 9"),
            Some(ScriptAction::GiveSkill { name, level: 3 }) if name == "Fencing"
        ));
        assert!(matches!(
            parse_action("GIVESKILL Half Moon 3"),
            Some(ScriptAction::GiveSkill { name, level: 0 }) if name == "Half"
        ));
        assert!(parse_action("GIVESKILL Fencing").is_none());
        assert!(matches!(
            parse_action("REMOVESKILL Fencing"),
            Some(ScriptAction::RemoveSkill { name }) if name == "Fencing"
        ));
        assert!(parse_action("REMOVESKILL").is_none());
        assert!(matches!(
            parse_action("CHANGECLASS Wizard"),
            Some(ScriptAction::ChangeClass { class_name }) if class_name == "Wizard"
        ));
        assert!(parse_action("CHANGECLASS").is_none());
    }

    #[test]
    fn parses_input_pages_and_expands_input_str_like_csharp() {
        let text = r#"
[@MAIN]
#SAY
<输入名字/@@ask_name>

[@@ask_name]
#ACT
LOCALMESSAGE 你好 %INPUTSTR
TAKEGOLD %INPUTSTR
"#;
        let script = parse_script("input_test.txt", text);
        assert_eq!(buttons_in(&script.page("@main").unwrap().segments[0].say[0]),
                   vec!["@@ASK_NAME"]);
        let input_page = script.page("[@@ask_name]").expect("[@@ 输入页应保留双 @");
        assert!(is_input_page(&input_page.key));
        let acts = &input_page.segments[0].acts;
        assert_eq!(acts.len(), 2);
        assert!(matches!(acts[1], ScriptAction::Raw(_)));
        assert!(matches!(
            expand_script_action(&acts[0], Some("旅人")),
            Some(ScriptAction::LocalMessage(msg)) if msg == "你好 旅人"
        ));
        assert!(matches!(
            expand_script_action(&acts[1], Some("50")),
            Some(ScriptAction::TakeGold(50))
        ));
        assert_eq!(normalize_key("[@MAIN]"), "@MAIN");
        assert_eq!(normalize_key("[@@ASK_NAME]"), "@@ASK_NAME");
    }

    #[test]
    fn parses_usedtypes_section_like_csharp_npc_script() {
        let text = r#"
[@MAIN]
#SAY
你好

[Types]
1
2

[UsedTypes]
1
3

[Trade]
木剑
"#;
        let script = parse_script("usedtypes_test.txt", text);
        assert_eq!(script.types, vec![1, 2]);
        assert_eq!(script.used_types, vec![1, 3]);
        assert_eq!(script.goods.len(), 1);
        assert_eq!(script.goods[0].name, "木剑");
    }

    #[test]
    fn parses_flag_check_and_set_like_csharp_npc_segment() {
        // 直接取自真实脚本「比奇省/半兽人洞穴/神秘的石头.txt」的写法。
        let text = r#"
[@MAIN]
#IF
CHECK [536] 1
#SAY
神秘的石头与远古符号.

[@MAIN-1]
#IF
CHECK [535] 1
#ACT
SET [536] 1
SET [535] 0
"#;
        let script = parse_script("flag_test.txt", text);
        assert!(matches!(
            script.page("@MAIN").unwrap().segments[0].checks[0],
            ScriptCheck::Flag { index: 536, on: true }
        ));
        let acts = &script.page("@MAIN-1").unwrap().segments[0].acts;
        assert_eq!(acts.len(), 2);
        assert!(matches!(acts[0], ScriptAction::SetFlag { index: 536, on: true }));
        assert!(matches!(acts[1], ScriptAction::SetFlag { index: 535, on: false }));
        assert!(matches!(
            expand_script_action(&acts[0], Some("旅人")),
            Some(ScriptAction::SetFlag { index: 536, on: true })
        ));
        // C# `Globals.FlagIndexCount = 1999`：越界与格式错误均忽略。
        assert!(parse_check("CHECK [1999] 1").is_none());
        assert!(parse_action("SET [1999] 1").is_none());
        assert!(parse_check("CHECK [536]").is_none());
        assert!(parse_action("SET 536 1").is_none());
    }

    #[test]
    fn parses_pet_commands_like_csharp_npc_segment() {
        let text = r#"
[@MAIN]
#IF
PETCOUNT == 0
#ACT
GIVEPET WickedTong 5 7
CLEARPETS

[@CHECK]
#IF
PETLEVEL >= 3
CHECKPET WickedTong
#SAY
欢迎回来
"#;
        let script = parse_script("pet_test.txt", text);
        let main = script.page("@MAIN").unwrap();
        assert!(matches!(main.segments[0].checks[0],
            ScriptCheck::PetCount { op: CompareOp::Equal, value: 0 }));
        assert!(matches!(main.segments[0].acts[0],
            ScriptAction::GivePet { ref name, count: 5, level: 7 } if name == "WickedTong"));
        assert!(matches!(main.segments[0].acts[1], ScriptAction::ClearPets));

        let check = script.page("@CHECK").unwrap();
        assert!(matches!(check.segments[0].checks[0],
            ScriptCheck::PetLevel { op: CompareOp::GreaterEqual, value: 3 }));
        assert!(matches!(check.segments[0].checks[1],
            ScriptCheck::CheckPet(ref name) if name == "WickedTong"));

        // C# 数量上限 5、等级上限 7；缺失段按 1 / 0；REMOVEPET 需名称。
        assert!(matches!(parse_action("GIVEPET 红蛇1 9 9"),
            Some(ScriptAction::GivePet { count: 5, level: 7, .. })));
        assert!(matches!(parse_action("GIVEPET 红蛇1"),
            Some(ScriptAction::GivePet { count: 1, level: 0, .. })));
        assert!(matches!(parse_action("REMOVEPET WickedTong"),
            Some(ScriptAction::RemovePet(ref name)) if name == "WickedTong"));
        assert!(parse_action("REMOVEPET").is_none());
    }

    #[test]
    fn parses_mongen_param_and_checkmon_like_csharp_npc_segment() {
        // 取自真实脚本「比奇省/活动/开始.txt」的活动关卡写法。
        let text = r#"
[@check18]
#IF
CHECKMON >= 1 em001
#ACT
GOTO @say35

[@spawn18]
#ACT
Param1 EM001
Param2 13
Param3 16
MonGen 沃玛卫士 1
"#;
        let script = parse_script("mongen_test.txt", text);
        assert!(matches!(
            script.page("@CHECK18").unwrap().segments[0].checks[0],
            ScriptCheck::MonCount { op: CompareOp::GreaterEqual, value: 1, ref map, instance: 1 }
            if map.eq_ignore_ascii_case("em001")
        ));
        let acts = &script.page("@SPAWN18").unwrap().segments[0].acts;
        assert_eq!(acts.len(), 4);
        assert!(matches!(acts[0], ScriptAction::SetParam1 { ref map, instance: 1 }
            if map.eq_ignore_ascii_case("EM001")));
        assert!(matches!(acts[1], ScriptAction::SetParam2(13)));
        assert!(matches!(acts[2], ScriptAction::SetParam3(16)));
        assert!(matches!(acts[3], ScriptAction::MonGen { ref name, count: 1 } if name == "沃玛卫士"));

        // MONCLEAR 的三段可选参数与 CHECKMON 的显式实例号。
        assert!(matches!(parse_action("MONCLEAR EM002"),
            Some(ScriptAction::MonClear { ref map, instance: 1, ref monster_name })
            if map.eq_ignore_ascii_case("EM002") && monster_name.is_empty()));
        assert!(matches!(parse_action("MONCLEAR EM002 2 沃玛教主"),
            Some(ScriptAction::MonClear { ref map, instance: 2, ref monster_name })
            if map.eq_ignore_ascii_case("EM002") && monster_name == "沃玛教主"));
        assert!(matches!(parse_check("CHECKMON < 2 EM003 3"),
            Some(ScriptCheck::MonCount { op: CompareOp::Less, value: 2, ref map, instance: 3 })
            if map.eq_ignore_ascii_case("EM003")));
        assert!(parse_check("CHECKMON >= 1").is_none());
        assert!(parse_action("MONGEN").is_none());

        // 原版管理员脚本「管理员/管理员-武器.txt」的 #IF ISADMIN。
        assert!(matches!(parse_check("ISADMIN"), Some(ScriptCheck::IsAdmin)));
        let admin_script = parse_script("admin_test.txt", "[@Main]\n#IF\nISADMIN\n#SAY\n管理员欢迎.\n");
        assert!(matches!(admin_script.page("@Main").unwrap().segments[0].checks[0],
            ScriptCheck::IsAdmin));

        // 原版脚本的 CHECKQUEST：仅 ACTIVE 查进行中，COMPLETE / 1 / 0 一律查已完成。
        assert!(matches!(parse_check("CHECKQUEST 155 1"),
            Some(ScriptCheck::Quest { index: 155, active: false })));
        assert!(matches!(parse_check("CHECKQUEST 105 0"),
            Some(ScriptCheck::Quest { index: 105, active: false })));
        assert!(matches!(parse_check("CHECKQUEST 154 COMPLETE"),
            Some(ScriptCheck::Quest { index: 154, active: false })));
        assert!(matches!(parse_check("CHECKQUEST 154 active"),
            Some(ScriptCheck::Quest { index: 154, active: true })));
        assert!(parse_check("CHECKQUEST abc COMPLETE").is_none());
        assert!(parse_check("CHECKQUEST 154").is_none());

        // 原版沙巴克管理员与 GM 脚本的攻城条件/动作。
        assert!(matches!(parse_check("CONQUESTOWNER 1"),
            Some(ScriptCheck::ConquestOwner(1))));
        assert!(matches!(parse_check("AFFORDGUARD 1 1"),
            Some(ScriptCheck::AffordConquest { kind: 0, conquest: 1, index: 1 })));
        assert!(matches!(parse_check("AFFORDGATE 1 1"),
            Some(ScriptCheck::AffordConquest { kind: 1, conquest: 1, index: 1 })));
        assert!(matches!(parse_check("AFFORDWALL 1 3"),
            Some(ScriptCheck::AffordConquest { kind: 2, conquest: 1, index: 3 })));
        assert!(matches!(parse_action("CONQUESTGUARD 1 1"),
            Some(ScriptAction::ConquestRepair { kind: 0, conquest: 1, index: 1 })));
        assert!(matches!(parse_action("CONQUESTGATE 1 1"),
            Some(ScriptAction::ConquestRepair { kind: 1, conquest: 1, index: 1 })));
        assert!(matches!(parse_action("CONQUESTWALL 1 2"),
            Some(ScriptAction::ConquestRepair { kind: 2, conquest: 1, index: 2 })));
        assert!(parse_check("AFFORDGUARD 1").is_none());
        assert!(parse_action("CONQUESTWALL 1").is_none());
    }
}
