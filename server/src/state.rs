//! 服务端内存状态与演示账号库。

use rustcrystal_common::data::{load_game_entities, load_map_grid, GameEntities, ItemSpecial, MapGrid, SpawnInfo};
use rustcrystal_common::protocol::SelectInfo;
use std::time::Instant;
use std::sync::Arc;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

const PASSWORD_SALT: u64 = 0x9E37_79B9_7F4A_7C15;

/// 角色背包/装备里的一个物品实例（名字与图标由 item_index 查 GameEntities）。
#[derive(Clone, Debug, Default)]
pub struct CharacterItem {
    pub unique_id: u64,
    pub item_index: i32,
    pub count: u16,
    pub current_dura: u16,
    pub max_dura: u16,
}

/// 角色已学会的一项技能。
#[derive(Clone, Debug, Default)]
pub struct CharacterMagic {
    pub spell: u8,
    pub level: u8,
    pub experience: u16,
}

/// 角色身上临时增益：1 护盾、2 攻击、3 魔法、4 迅捷。
#[derive(Clone, Debug)]
pub struct CharacterBuff {
    pub kind: u8,
    pub until: Instant,
    pub value: i32,
}

#[derive(Clone, Debug)]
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
    pub inventory: Vec<CharacterItem>,
    pub equipment: Vec<Option<CharacterItem>>,
    pub magics: Vec<CharacterMagic>,
    /// 临时 Buff 不写账号库，进图后由技能产生并在世界 tick 中过期。
    pub buffs: Vec<CharacterBuff>,
}

impl Character {
    pub fn to_select_info(&self) -> SelectInfo {
        SelectInfo {
            index: self.index,
            name: self.name.clone(),
            level: self.level,
            class_id: self.class_id,
            gender: self.gender,
            last_access: 0,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Account {
    pub password_hash: u64,
    pub characters: Vec<Character>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Login,
    Select,
    Game,
}

impl Stage {
    pub fn label(&self) -> &'static str {
        match self {
            Stage::Login => "登录",
            Stage::Select => "选人",
            Stage::Game => "游戏",
        }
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
    pub tx: Sender<Vec<u8>>,
}

#[derive(Clone, Debug)]
pub struct SessionView {
    pub id: u64,
    pub ip: String,
    pub account: String,
    pub stage: String,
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
    pub light: u8,
    pub level: u16,
    pub view: i32,
    pub exp: u32,
    pub min_ac: i32,
    pub max_ac: i32,
    pub min_dc: i32,
    pub max_dc: i32,
    pub x: i32,
    pub y: i32,
    pub direction: u8,
    pub hp: i32,
    pub max_hp: i32,
    pub spawn: SpawnInfo,
    pub respawn_at: Option<Instant>,
    pub last_attack: Option<Instant>,
    /// 1 中毒、2 麻痹、3 冰冻；客户端按字节显示图标。
    pub buffs: Vec<u8>,
    pub poison_damage: i32,
    pub poison_ticks: u32,
    /// 召唤兽：跟随主人攻击，不攻击玩家，主人下线后移除。
    pub is_pet: bool,
    pub owner_session: Option<u64>,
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
}

#[derive(Clone, Debug, Default)]
pub struct GameWorld {
    pub map_file: String,
    pub monsters: HashMap<u32, Monster>,
    pub npcs: HashMap<u32, Npc>,
    pub ground_items: HashMap<u32, GroundItem>,
    pub next_object_id: u32,
}

/// 装备与临时增益汇总出来的专属效果。
#[derive(Clone, Copy, Debug, Default)]
pub struct CharacterEffects {
    pub hp_bonus: i32,
    pub mp_bonus: i32,
    pub luck: i32,
    pub crit: i32,
    pub lifesteal: i32,
    pub attack_bonus: i32,
    pub magic_bonus: i32,
    pub defence_bonus: i32,
}

pub struct RuntimeState {
    pub accounts: HashMap<String, Account>,
    pub sessions: HashMap<u64, Session>,
    pub next_session_id: u64,
    pub next_object_id: u32,
    pub next_character_id: i32,
    pub allow_new_account: bool,
    pub start_map: String,
    pub start_pos: (i32, i32),
    pub maps_dir: PathBuf,
    pub accounts_path: PathBuf,
    pub current_map: String,
    pub grid: Option<Arc<MapGrid>>,
    /// 每张地图的持久世界。`world` 是当前活动地图的镜像，其余地图保存在这里。
    pub worlds: HashMap<String, GameWorld>,
    pub grids: HashMap<String, Arc<MapGrid>>,
    pub entities: Arc<GameEntities>,
    pub world: GameWorld,
    pub rng: u64,
    pub monster_cap: usize,
    pub next_item_unique_id: u64,
}

impl RuntimeState {
    pub fn new(root: &Path, accounts_path: PathBuf, allow_new_account: bool) -> Self {
        let accounts = load_accounts(&accounts_path);
        let next_item_unique_id = load_max_item_id(&accounts) + 1;
        let next_character_id = accounts.values()
            .flat_map(|a| a.characters.iter().map(|c| c.index))
            .max()
            .unwrap_or(0) + 1;
        Self {
            accounts,
            sessions: HashMap::new(),
            next_session_id: 1,
            next_object_id: 1,
            next_character_id,
            allow_new_account,
            start_map: "0".to_string(),
            start_pos: (288, 616),
            maps_dir: root.join("Maps"),
            accounts_path,
            current_map: "0".to_string(),
            grid: None,
            worlds: HashMap::new(),
            grids: HashMap::new(),
            entities: Arc::new(load_game_entities(root).unwrap_or_default()),
            world: GameWorld::default(),
            rng: 0x9E3779B97F4A7C15,
            monster_cap: 180,
            next_item_unique_id,
        }
    }

    pub fn next_item_id(&mut self) -> u64 {
        let id = self.next_item_unique_id;
        self.next_item_unique_id = self.next_item_unique_id.saturating_add(1);
        id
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

    /// 所有已构建过的地图，AI 循环会逐张切换处理。
    pub fn active_maps(&self) -> Vec<String> {
        let mut maps: Vec<String> = self.worlds.keys().cloned().collect();
        if !maps.contains(&self.current_map) {
            maps.push(self.current_map.clone());
        }
        maps.sort();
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
        let (stack_size, durability) = {
            let info = self.entities.items.get(&item_index)?;
            (info.stack_size.max(1), info.durability)
        };
        let id = self.next_item_id();
        Some(CharacterItem {
            unique_id: id,
            item_index,
            count: count.max(1).min(stack_size),
            current_dura: durability,
            max_dura: durability,
        })
    }

    /// 新角色的初始背包/装备/技能（对应 Crystal 的新人物品发放的纵切版本）。
    pub fn starter_loadout(&mut self, class_id: u8) -> (Vec<CharacterItem>, Vec<Option<CharacterItem>>, Vec<CharacterMagic>, u32) {
        let mut inventory = Vec::new();
        // 通用消耗品：金创药(小) 658、魔法药(小) 659。
        for index in [658, 659] {
            if let Some(item) = self.make_item(index, 5) {
                inventory.push(item);
            }
        }
        // 按职业给一件初始武器和对应技能。
        let (weapon, spells): (i32, &[u8]) = match class_id {
            1 => (990, &[31, 32]),            // 法师：火球术、抗拒火环
            2 => (990, &[61, 62]),            // 道士：治愈术、灵魂火符
            3 => (990, &[121, 122]),          // 刺客：集中、直刺
            4 => (990, &[121, 122]),          // 弓手：集中、直刺
            _ => (221, &[1, 2]),              // 战士：木剑、基础剑术、攻杀剑术
        };
        let mut equipment = vec![None; 14];
        if let Some(item) = self.make_item(weapon, 1) {
            equipment[0] = Some(item);
        }
        let magics = spells.iter().map(|&spell| CharacterMagic {
            spell, level: 1, experience: 0,
        }).collect();
        (inventory, equipment, magics, 5000)
    }

    /// 角色身上的装备属性合计：(min_dc, max_dc, min_mc, max_mc, min_sc, max_sc,
    /// min_ac, max_ac, min_mac, max_mac)。
    pub fn character_stats(&self, character: &Character) -> (i32, i32, i32, i32, i32, i32, i32, i32, i32, i32) {
        let mut dc = (1, 2);
        let mut mc = (0, 0);
        let mut sc = (0, 0);
        let mut ac = (0, 0);
        let mut mac = (0, 0);
        for slot in character.equipment.iter().filter_map(|v| v.as_ref()) {
            if let Some(info) = self.entities.items.get(&slot.item_index) {
                dc.0 += info.min_dc; dc.1 += info.max_dc;
                mc.0 += info.min_mc; mc.1 += info.max_mc;
                sc.0 += info.min_sc; sc.1 += info.max_sc;
                ac.0 += info.min_ac; ac.1 += info.max_ac;
                mac.0 += info.min_mac; mac.1 += info.max_mac;
            }
        }
        (dc.0, dc.1, mc.0, mc.1, sc.0, sc.1, ac.0, ac.1, mac.0, mac.1)
    }

    /// 装备专属属性与临时 Buff 的汇总，供战斗、掉落和客户端属性面板共用。
    pub fn character_effects(&self, character: &Character) -> CharacterEffects {
        let mut effects = CharacterEffects::default();
        for item in character.equipment.iter().filter_map(|v| v.as_ref()) {
            if let Some(info) = self.entities.items.get(&item.item_index) {
                effects.hp_bonus += info.hp;
                effects.mp_bonus += info.mp;
                match info.special() {
                    ItemSpecial::Luck => effects.luck += 2,
                    ItemSpecial::Critical => effects.crit += 12,
                    ItemSpecial::Lifesteal => effects.lifesteal += 8,
                    ItemSpecial::Vitality => effects.hp_bonus += 5,
                    ItemSpecial::Mana => effects.mp_bonus += 5,
                    ItemSpecial::None => {}
                }
            }
        }
        let now = Instant::now();
        for buff in character.buffs.iter().filter(|b| b.until > now) {
            match buff.kind {
                1 => effects.defence_bonus += buff.value,
                2 => effects.attack_bonus += buff.value,
                3 => effects.magic_bonus += buff.value,
                4 => effects.attack_bonus += buff.value / 2,
                _ => {}
            }
        }
        effects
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

    pub fn monster_cell_taken(&self, x: i32, y: i32) -> bool {
        self.world.monsters.values().any(|m| m.respawn_at.is_none() && m.x == x && m.y == y)
    }

    pub fn session_views(&self) -> Vec<SessionView> {
        let mut views: Vec<SessionView> = self.sessions.values().map(|s| SessionView {
            id: s.id,
            ip: s.ip.clone(),
            account: s.account.clone().unwrap_or_default(),
            stage: s.stage.label().to_string(),
        }).collect();
        views.sort_by_key(|v| v.id);
        views
    }

    pub fn save(&self) {
        if let Err(e) = save_accounts(&self.accounts_path, &self.accounts) {
            eprintln!("保存账号库失败：{e}");
        }
    }
}

pub fn hash_password(password: &str) -> u64 {
    // 演示用的稳定散列：不落盘明文口令，也不引入额外的加密依赖。
    let mut hash = PASSWORD_SALT;
    for byte in password.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100_0000_01B3);
    }
    hash
}

/// 物品实例编码：unique_id:item_index:count:current_dura:max_dura。
fn encode_item(item: &CharacterItem) -> String {
    format!("{}:{}:{}:{}:{}", item.unique_id, item.item_index,
        item.count, item.current_dura, item.max_dura)
}

fn decode_item(raw: &str) -> Option<CharacterItem> {
    let p: Vec<&str> = raw.split(':').collect();
    if p.len() < 5 {
        return None;
    }
    Some(CharacterItem {
        unique_id: p[0].parse().ok()?,
        item_index: p[1].parse().ok()?,
        count: p[2].parse().ok()?,
        current_dura: p[3].parse().ok()?,
        max_dura: p[4].parse().ok()?,
    })
}

/// 角色字段用逗号分隔，因此物品/技能列表里的字段改用冒号、条目用竖线。
fn load_accounts(path: &Path) -> HashMap<String, Account> {
    let mut result = HashMap::new();
    let Ok(text) = fs::read_to_string(path) else { return result };
    for line in text.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() < 2 {
            continue;
        }
        let Ok(hash) = u64::from_str_radix(fields[1], 16) else { continue };
        let mut account = Account { password_hash: hash, characters: Vec::new() };
        if let Some(list) = fields.get(2) {
            for entry in list.split(';').filter(|s| !s.is_empty()) {
                let parts: Vec<&str> = entry.split(',').collect();
                if parts.len() < 8 {
                    continue;
                }
                let inventory = parts.get(12).map(|raw| {
                    raw.split('|').filter_map(|v| decode_item(v)).collect::<Vec<_>>()
                }).unwrap_or_default();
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
                    inventory,
                    equipment,
                    magics,
                    buffs: Vec::new(),
                });
            }
        }
        result.insert(fields[0].to_string(), account);
    }
    result
}

fn load_max_item_id(accounts: &HashMap<String, Account>) -> u64 {
    accounts.values()
        .flat_map(|a| a.characters.iter())
        .flat_map(|c| c.inventory.iter()
            .chain(c.equipment.iter().filter_map(|v| v.as_ref())))
        .map(|item| item.unique_id)
        .max()
        .unwrap_or(1000)
}

fn save_accounts(path: &Path, accounts: &HashMap<String, Account>) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut lines = Vec::new();
    let mut names: Vec<&String> = accounts.keys().collect();
    names.sort();
    for name in names {
        let account = &accounts[name];
        let chars = account.characters.iter().map(|c| {
            let inv = c.inventory.iter().map(encode_item).collect::<Vec<_>>().join("|");
            let equ = c.equipment.iter().enumerate()
                .filter_map(|(slot, item)| item.as_ref().map(|it| format!("{}@{}", slot, encode_item(it))))
                .collect::<Vec<_>>().join("|");
            let mag = c.magics.iter()
                .map(|m| format!("{}:{}:{}", m.spell, m.level, m.experience))
                .collect::<Vec<_>>().join("|");
            format!("{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}", c.index, c.name,
                c.gender, c.class_id, c.level, c.x, c.y, c.direction, c.map, c.hp, c.mp, c.exp,
                inv, equ, mag, c.gold)
        }).collect::<Vec<_>>().join(";");
        lines.push(format!("{}\t{:016x}\t{}", name, account.password_hash, chars));
    }
    fs::write(path, lines.join("\n")).map_err(|e| e.to_string())
}
