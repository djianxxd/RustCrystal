//! 服务端内存状态与演示账号库。

use rustcrystal_common::data::{load_game_entities, load_map_grid, GameEntities, MapGrid, SpawnInfo};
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
    /// 快捷栏绑定键：0 未绑定，1..8 F1..F8，9..16 Ctrl+F1..F8，17..24 Shift+F1..F8。
    pub key: u8,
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
    /// PK 值：C# `PlayerObject.PKPoints`，达到 200 为红名，守卫才会攻击。
    pub pk_points: i32,
    pub inventory: Vec<CharacterItem>,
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

#[derive(Clone, Debug, Default)]
pub struct Account {
    pub password_hash: u64,
    pub characters: Vec<Character>,
    pub friends: Vec<FriendRecord>,
    /// 账号级收件箱（纵切简化：邮件按账号而非角色存放）。
    pub mails: Vec<MailRecord>,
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
    /// 数据库攻击/移动间隔（毫秒，C# `MonsterInfo.AttackSpeed/MoveSpeed`）。
    pub attack_speed_ms: u32,
    pub move_speed_ms: u32,
    /// 上次移动时间，用于按数据库移动速度节流（原版每 1800ms 一步）。
    pub last_move: Option<Instant>,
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
    /// 在线队伍：每项为队员 session id 列表，首项为队长（对应 C# `GroupMembers`）。
    pub groups: Vec<Vec<u64>>,
    /// 内存行会表（简化版行会系统，重启后重置）。
    pub guilds: Vec<GuildRecord>,
    pub rng: u64,
    pub monster_cap: usize,
    pub next_item_unique_id: u64,
    pub next_mail_id: u64,
    /// 各等级升级所需经验（`Configs/ExpList.ini` 的 `[Exp] LevelN`，索引 N-1）。
    pub exp_table: Vec<i64>,
}

impl RuntimeState {
    pub fn new(root: &Path, accounts_path: PathBuf, allow_new_account: bool) -> Self {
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
            groups: Vec::new(),
            guilds: Vec::new(),
            rng: 0x9E3779B97F4A7C15,
            monster_cap: 180,
            next_item_unique_id,
            next_mail_id,
            exp_table,
        }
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
    pub fn starter_loadout(&mut self, class_id: u8, gender: u8) -> (Vec<CharacterItem>, Vec<Option<CharacterItem>>, Vec<CharacterMagic>, u32) {
        let mut inventory = Vec::new();
        // 通用消耗品：金创药(小) 658、魔法药(小) 659。
        for index in [658, 659] {
            if let Some(item) = self.make_item(index, 5) {
                inventory.push(item);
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
            spell, level: 1, experience: 0, key: (i + 1) as u8,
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
            bag_weight: bag_w, wear_weight: wear_w, hand_weight: hand_w,
            cur_bag_weight: 0, cur_wear_weight: 0, cur_hand_weight: 0,
            max_experience: 0, exp: character.exp,
            bag_slots: BAG_SLOTS, free_slots: 0,
        };
        let (mut hp_pct, mut mp_pct, mut ac_pct, mut mac_pct) = (0, 0, 0, 0);
        let (mut dc_pct, mut mc_pct, mut sc_pct, mut as_pct) = (0, 0, 0, 0);

        for item in character.inventory.iter() {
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
            hp_pct += info.hp_rate_percent;
            mp_pct += info.mp_rate_percent;
            ac_pct += info.ac_rate_percent;
            mac_pct += info.mac_rate_percent;
            dc_pct += info.dc_rate_percent;
            mc_pct += info.mc_rate_percent;
            sc_pct += info.sc_rate_percent;
            as_pct += info.attack_speed_rate_percent;
        }

        // 临时 Buff：1 护盾、2 攻击、3 魔法、4 迅捷。
        let now = Instant::now();
        for buff in character.buffs.iter().filter(|b| b.until > now) {
            match buff.kind {
                1 => { d.min_ac += buff.value; d.max_ac += buff.value; }
                2 => { d.min_dc += buff.value; d.max_dc += buff.value; }
                3 => { d.min_mc += buff.value; d.max_mc += buff.value; }
                4 => { let v = buff.value / 2; d.min_dc += v; d.max_dc += v; }
                _ => {}
            }
        }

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
        let used = character.inventory.len().min(BAG_SLOTS as usize) as u16;
        d.free_slots = BAG_SLOTS.saturating_sub(used);
        d
    }

    /// 装备/等级/性别/条件校验；返回可发给客户端的失败提示。
    pub fn equip_block_reason(&self, character: &Character, info: &rustcrystal_common::data::ItemInfo) -> Option<String> {
        let Some(slot) = info.equip_slot() else {
            return Some("该物品不能穿戴".into());
        };
        let _ = slot;
        if !info.gender_allowed(character.gender) {
            return Some(if character.gender == 1 { "女性角色不能穿戴该物品".into() } else { "男性角色不能穿戴该物品".into() });
        }
        if !info.class_allowed(character.class_id) {
            return Some("当前职业不能使用该物品".into());
        }
        let d = self.derived_stats(character);
        let (current, label) = match info.required_type {
            0 => return if (character.level as i32) < info.required_level {
                Some(format!("等级不足，需要 {} 级", info.required_level))
            } else { None },
            1 => (d.max_ac, "防御力不足"),
            2 => (d.max_mac, "魔防不足"),
            3 => (d.max_dc, "攻击力不足"),
            4 => (d.max_mc, "魔法力不足"),
            5 => (d.max_sc, "道术不足"),
            6 => return if (character.level as i32) > info.required_level {
                Some(format!("等级超过上限 {} 级", info.required_level))
            } else { None },
            7 => (d.min_ac, "基础防御不足"),
            8 => (d.min_mac, "基础魔防不足"),
            9 => (d.min_dc, "基础攻击不足"),
            10 => (d.min_mc, "基础魔法不足"),
            11 => (d.min_sc, "基础道术不足"),
            _ => return None,
        };
        if current < info.required_level {
            Some(format!("{label}，需要 {}", info.required_level))
        } else {
            None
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
        let mut account = Account {
            password_hash: hash,
            characters: Vec::new(),
            friends: Vec::new(),
            mails: Vec::new(),
        };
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
                            key: p.get(3).and_then(|v| v.parse().ok()).unwrap_or(0),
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
                .map(|m| format!("{}:{}:{}:{}", m.spell, m.level, m.experience, m.key))
                .collect::<Vec<_>>().join("|");
            format!("{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
                c.index, c.name,
                c.gender, c.class_id, c.level, c.x, c.y, c.direction, c.map, c.hp, c.mp, c.exp,
                inv, equ, mag, c.gold,
                c.lover_index, c.lover_date, c.mentor_index, c.mentee_exp,
                if c.allow_marriage { 1 } else { 0 },
                if c.allow_mentor { 1 } else { 0 }, c.pk_points)
        }).collect::<Vec<_>>().join(";");
        let friends = account.friends.iter().map(|f| {
            format!("{}|{}|{}|{}", f.index, if f.blocked { 1 } else { 0 },
                escape_friend(&f.memo), escape_friend(&f.name))
        }).collect::<Vec<_>>().join(";");
        let mails = account.mails.iter().map(encode_mail).collect::<Vec<_>>().join(";");
        lines.push(format!("{}\t{:016x}\t{}\t{}\t{}",
            name, account.password_hash, chars, friends, mails));
    }
    fs::write(path, lines.join("\n")).map_err(|e| e.to_string())
}
