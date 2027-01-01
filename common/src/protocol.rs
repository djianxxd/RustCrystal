//! 与 Crystal C# 服务端/客户端兼容的二进制封包协议。
//!
//! 帧格式：`u16 length | i16 packet_id | body`。length 包含 4 字节包头。
//! body 使用 .NET BinaryWriter 的编码：小端整数、bool 为 1 字节、
//! string 为 7-bit 编码的 UTF-8 字节数 + 字节内容。

pub mod ids {
    pub mod c {
        pub const CLIENT_VERSION: i16 = 0;
        pub const DISCONNECT: i16 = 1;
        pub const KEEP_ALIVE: i16 = 2;
        pub const NEW_ACCOUNT: i16 = 3;
        pub const CHANGE_PASSWORD: i16 = 4;
        pub const LOGIN: i16 = 5;
        pub const NEW_CHARACTER: i16 = 6;
        pub const DELETE_CHARACTER: i16 = 7;
        pub const START_GAME: i16 = 8;
        pub const LOGOUT: i16 = 9;
        pub const TURN: i16 = 10;
        pub const WALK: i16 = 11;
        pub const RUN: i16 = 12;
        pub const CHAT: i16 = 13;
        pub const MOVE_ITEM: i16 = 14;
        /// C# `ClientPacketIds.StoreItem / TakeBackItem`（15 / 16）：账号仓储存取。
        pub const STORE_ITEM: i16 = 15;
        pub const TAKE_BACK_ITEM: i16 = 16;
        pub const EQUIP_ITEM: i16 = 18;
        pub const REMOVE_ITEM: i16 = 19;
        pub const USE_ITEM: i16 = 22;
        pub const DROP_ITEM: i16 = 23;
        pub const PICK_UP: i16 = 35;
        pub const ATTACK: i16 = 47;
        /// 弓手远程攻击（C# `ClientPacketIds.RangeAttack`）。
        pub const RANGE_ATTACK: i16 = 48;
        pub const CALL_NPC: i16 = 50;
        pub const MAGIC: i16 = 58;
        /// 武器技能开关/触发（C# `ClientPacketIds.SpellToggle` = 69）。
        pub const SPELL_TOGGLE: i16 = 69;
        /// 组队（C# 包号 59..62）。
        pub const SWITCH_GROUP: i16 = 59;
        pub const ADD_MEMBER: i16 = 60;
        pub const DEL_MEMBER: i16 = 61;
        pub const GROUP_INVITE: i16 = 62;
        /// 婚姻/师徒（C# 包号 87..95）。
        pub const MARRIAGE_REQUEST: i16 = 87;
        pub const MARRIAGE_REPLY: i16 = 88;
        pub const CHANGE_MARRIAGE: i16 = 89;
        pub const DIVORCE_REQUEST: i16 = 90;
        pub const ADD_MENTOR: i16 = 92;
        pub const ALLOW_MENTOR: i16 = 94;
        pub const CANCEL_MENTOR: i16 = 95;
        /// 大地图传送到 NPC（C# 包号 40）。
        pub const TELEPORT_TO_NPC: i16 = 40;
        /// 婚姻/师徒应答（C# 包号 87..95）。
        pub const DIVORCE_REPLY: i16 = 91;
        pub const MENTOR_REPLY: i16 = 93;
        /// 大地图与地图搜索（C# 包号 36 / 41）。
        pub const REQUEST_MAP_INFO: i16 = 36;
        pub const SEARCH_MAP: i16 = 41;
        /// 大地图右键坐标传送（C# 包号 156，`C.TeleportTo`）。
        pub const TELEPORT_TO: i16 = 156;
        /// 行会（C# 包号 80..86）。
        pub const EDIT_GUILD_NOTICE: i16 = 80;
        pub const GUILD_NAME_RETURN: i16 = 82;
        pub const REQUEST_GUILD_INFO: i16 = 83;
        /// 宣战（C# `C.GuildWarReturn`，`ClientPacketIds.GuildWarReturn`）。
        pub const GUILD_WAR_RETURN: i16 = 86;
        /// 邮件（C# 包号 117..123）。
        pub const SEND_MAIL: i16 = 117;
        pub const READ_MAIL: i16 = 118;
        pub const COLLECT_PARCEL: i16 = 119;
        pub const DELETE_MAIL: i16 = 120;
        pub const LOCK_MAIL: i16 = 121;
        pub const MAIL_COST: i16 = 123;
        /// 纵切扩展：请求服务端下发它从 GameData.db 读取的怪物/物品定义与指定地图刷怪点
        /// （对应原版 `RequestMonsterInfo` / `RequestAllItemInfo`，这里合并为一次批量同步）。
        pub const REQUEST_GAME_DATA: i16 = 157;
        /// 好友（C# 包号 127..130）。
        pub const ADD_FRIEND: i16 = 127;
        pub const REMOVE_FRIEND: i16 = 128;
        pub const REFRESH_FRIENDS: i16 = 129;
        pub const ADD_MEMO: i16 = 130;
        /// 玩家交易（C# 包号 30 / 31 / 46 / 96..100）。
        pub const DEPOSIT_TRADE_ITEM: i16 = 30;
        pub const RETRIEVE_TRADE_ITEM: i16 = 31;
        pub const CHANGE_TRADE: i16 = 46;
        pub const TRADE_REQUEST: i16 = 96;
        pub const TRADE_REPLY: i16 = 97;
        pub const TRADE_GOLD: i16 = 98;
        pub const TRADE_CONFIRM: i16 = 99;
        pub const TRADE_CANCEL: i16 = 100;
        /// 商店 / 修理 / 整理（C# `ClientPacketIds` 51..57，17 / 21）。
        pub const BUY_ITEM: i16 = 51;
        pub const SELL_ITEM: i16 = 52;
        pub const CRAFT_ITEM: i16 = 53;
        pub const REPAIR_ITEM: i16 = 54;
        pub const BUY_ITEM_BACK: i16 = 55;
        pub const S_REPAIR_ITEM: i16 = 56;
        pub const MAGIC_KEY: i16 = 57;
        pub const MERGE_ITEM: i16 = 17;
        pub const SPLIT_ITEM: i16 = 21;
        /// C# `ClientPacketIds.SortInventory` / `RefreshInventory`。
        pub const SORT_INVENTORY: i16 = 155;
        pub const REFRESH_INVENTORY: i16 = 158;
        /// C# `ClientPacketIds.ChangeAMode / ChangePMode / TownRevive`（44 / 45 / 68）。
        pub const CHANGE_A_MODE: i16 = 44;
        pub const CHANGE_P_MODE: i16 = 45;
        pub const TOWN_REVIVE: i16 = 68;
        /// C# `ClientPacketIds.AcceptReincarnation / CancelReincarnation`（108 / 109，空负载）。
        pub const ACCEPT_REINCARNATION: i16 = 108;
        pub const CANCEL_REINCARNATION: i16 = 109;
        /// C# `ClientPacketIds.NPCConfirmInput`（132）：ObjectID(u32) + PageName + Value。
        pub const NPC_CONFIRM_INPUT: i16 = 132;
    }

    /// C# `MirGridType`（`Shared/Enums.cs:925`）。
    pub mod grid_type {
        pub const NONE: u8 = 0;
        pub const INVENTORY: u8 = 1;
        pub const EQUIPMENT: u8 = 2;
        pub const TRADE: u8 = 3;
        pub const STORAGE: u8 = 4;
        pub const BUY_BACK: u8 = 5;
        pub const DROP_PANEL: u8 = 6;
        pub const INSPECT: u8 = 7;
        pub const TRUST_MERCHANT: u8 = 8;
        pub const GUILD_STORAGE: u8 = 9;
        pub const GUEST_TRADE: u8 = 10;
        pub const MOUNT: u8 = 11;
        pub const FISHING: u8 = 12;
        pub const QUEST_INVENTORY: u8 = 13;
        pub const AWAKEN_ITEM: u8 = 14;
        pub const MAIL: u8 = 15;
        pub const REFINE: u8 = 16;
        pub const RENTING: u8 = 17;
        pub const GUEST_RENTING: u8 = 18;
    }

    /// C# `PanelType`（`S.NPCGoods.Type` / `C.BuyItem.Type`）。
    pub mod panel_type {
        pub const BUY: u8 = 0;
        pub const BUY_SUB: u8 = 1;
        pub const CRAFT: u8 = 2;
        pub const SELL: u8 = 3;
        pub const REPAIR: u8 = 4;
        pub const SPECIAL_REPAIR: u8 = 5;
        pub const CONSIGN: u8 = 6;
        pub const REFINE: u8 = 7;
        pub const CHECK_REFINE: u8 = 8;
        pub const DISASSEMBLE: u8 = 9;
        pub const DOWNGRADE: u8 = 10;
        pub const RESET: u8 = 11;
        pub const COLLECT_REFINE: u8 = 12;
        pub const REPLACE_WED_RING: u8 = 13;
    }

    pub mod s {
        pub const CONNECTED: i16 = 0;
        pub const CLIENT_VERSION: i16 = 1;
        pub const DISCONNECT: i16 = 2;
        pub const KEEP_ALIVE: i16 = 3;
        pub const NEW_ACCOUNT: i16 = 4;
        pub const CHANGE_PASSWORD: i16 = 5;
        pub const LOGIN: i16 = 7;
        pub const LOGIN_SUCCESS: i16 = 9;
        pub const NEW_CHARACTER: i16 = 10;
        pub const NEW_CHARACTER_SUCCESS: i16 = 11;
        pub const DELETE_CHARACTER: i16 = 12;
        pub const DELETE_CHARACTER_SUCCESS: i16 = 13;
        pub const START_GAME: i16 = 14;
        pub const MAP_INFORMATION: i16 = 17;
        pub const USER_INFORMATION: i16 = 21;
        pub const USER_LOCATION: i16 = 23;
        pub const OBJECT_PLAYER: i16 = 24;
        pub const OBJECT_REMOVE: i16 = 26;
        pub const OBJECT_TURN: i16 = 27;
        pub const OBJECT_WALK: i16 = 28;
        pub const OBJECT_RUN: i16 = 29;
        pub const CHAT: i16 = 30;
        pub const OBJECT_MONSTER: i16 = 71;
        pub const OBJECT_ATTACK: i16 = 72;
        pub const STRUCK: i16 = 73;
        pub const OBJECT_STRUCK: i16 = 74;
        pub const DAMAGE_INDICATOR: i16 = 75;
        pub const HEALTH_CHANGED: i16 = 77;
        /// 怪物血量百分比（C# 包号 139）。
        pub const OBJECT_HEALTH: i16 = 139;
        /// 远程攻击动画（C# `ServerPacketIds.ObjectRangeAttack`，包号 143）。
        pub const OBJECT_RANGE_ATTACK: i16 = 143;
        /// 服务端触发音效（C# `ServerPacketIds.PlaySound`，包号 268）。
        pub const PLAY_SOUND: i16 = 268;
        pub const DEATH: i16 = 80;
        pub const OBJECT_DIED: i16 = 81;
        pub const GAIN_EXPERIENCE: i16 = 85;
        pub const OBJECT_NPC: i16 = 92;
        pub const NPC_RESPONSE: i16 = 93;
        pub const NEW_ITEM_INFO: i16 = 32;
        pub const OBJECT_ITEM: i16 = 64;
        pub const GAINED_ITEM: i16 = 66;
        pub const DELETE_ITEM: i16 = 79;
        /// C# `S.UseItem`（包号 52）：物品使用结果。
        pub const USE_ITEM: i16 = 52;
        pub const NEW_MAGIC: i16 = 117;
        pub const MAGIC: i16 = 120;
        pub const MAGIC_CAST: i16 = 122;
        pub const OBJECT_MAGIC: i16 = 123;
        /// C# `S.ObjectEffect`（124）。
        pub const OBJECT_EFFECT: i16 = 124;
        /// C# `S.ObjectProjectile`（125）。
        pub const OBJECT_PROJECTILE: i16 = 125;
        /// [Rust 扩展] 角色全量属性同步（C# 无此包）。原占位 124 与 C# `ObjectEffect` 冲突，
        /// 与 `GAIN_GOLD`/`OBJECT_GOLD`/`EQUIPPED_ITEM`/`GAME_DATA` 一并迁至 C# 最大值 286 之后。
        pub const CHARACTER_STATS: i16 = 287;
        /// [Rust 扩展] 拾取金币结果（带当前总额）。
        pub const GAIN_GOLD: i16 = 288;
        /// [Rust 扩展] 地面金币堆（原占位 126 与 C# `RangeAttack` 冲突）。
        pub const OBJECT_GOLD: i16 = 289;
        /// C# `S.AddBuff`/`S.RemoveBuff`/`S.PauseBuff`（144..146）。
        pub const ADD_BUFF: i16 = 144;
        pub const REMOVE_BUFF: i16 = 145;
        pub const PAUSE_BUFF: i16 = 146;
        /// C# `S.ObjectSpell`（149）：地面持续法术对象（火墙/毒云等）。
        pub const OBJECT_SPELL: i16 = 149;
        /// C# `S.MapEffect`（141）：地图特效（挖矿 Mine=12、碎屑 Rubble=201 等）。
        pub const MAP_EFFECT: i16 = 141;
        /// C# `S.SetConcentration`（216）与 `S.SetElemental`（217）。
        pub const SET_CONCENTRATION: i16 = 216;
        pub const SET_ELEMENTAL: i16 = 217;
        /// C# `S.SpellToggle`（138）：武器技能开关/触发广播。
        pub const SPELL_TOGGLE: i16 = 138;
        /// C# 冲刺/后撤包：`UserDash`(150) `ObjectDash`(151) `UserDashFail`(152) `ObjectDashFail`(153)
        /// 与 `UserBackStep`(209) `ObjectBackStep`(210) `UserDashAttack`(211) `ObjectDashAttack`(212)。
        pub const USER_DASH: i16 = 150;
        pub const OBJECT_DASH: i16 = 151;
        pub const USER_DASH_FAIL: i16 = 152;
        pub const OBJECT_DASH_FAIL: i16 = 153;
        pub const USER_BACK_STEP: i16 = 209;
        pub const OBJECT_BACK_STEP: i16 = 210;
        pub const USER_DASH_ATTACK: i16 = 211;
        pub const OBJECT_DASH_ATTACK: i16 = 212;
        /// C# `S.RemoveDelayedExplosion`（218）与 `S.SetBindingShot`（222）。
        pub const REMOVE_DELAYED_EXPLOSION: i16 = 218;
        pub const SET_BINDING_SHOT: i16 = 222;
        /// C# `S.ObjectHidden`（147）：ObjectID(u32) + Hidden(bool)。
        pub const OBJECT_HIDDEN: i16 = 147;
        /// C# `S.Poisoned`（96）与 `S.ObjectPoisoned`（97）：毒状态位掩码。
        pub const POISONED: i16 = 96;
        pub const OBJECT_POISONED: i16 = 97;
        /// C# `S.CancelReincarnation`（207）与 `S.RequestReincarnation`（208），均空负载。
        pub const CANCEL_REINCARNATION: i16 = 207;
        pub const REQUEST_REINCARNATION: i16 = 208;
        pub const MAP_CHANGED: i16 = 98;
        pub const EQUIP_ITEM: i16 = 38;
        /// 物品格操作（C# `ServerPacketIds` 37 / 39 / 40 / 44 / 45 / 148 / 282）。
        pub const MOVE_ITEM: i16 = 37;
        pub const MERGE_ITEM: i16 = 39;
        pub const REMOVE_ITEM: i16 = 40;
        /// C# `ServerPacketIds.TakeBackItem / StoreItem`（42 / 43）：仓储存取结果。
        pub const TAKE_BACK_ITEM: i16 = 42;
        pub const STORE_ITEM: i16 = 43;
        /// C# `ServerPacketIds.NPCStorage`（110）：打开仓储面板；`UserStorage`（130）：仓储内容。
        pub const NPC_STORAGE: i16 = 110;
        pub const USER_STORAGE: i16 = 130;
        pub const REFRESH_ITEM: i16 = 148;
        pub const SPLIT_ITEM: i16 = 44;
        pub const SPLIT_ITEM1: i16 = 45;
        pub const INVENTORY_REFRESH: i16 = 282;
        /// PK / 复活（C# `ServerPacketIds` 62 / 63 / 80 / 82 / 83 / 136 / 137）。
        pub const CHANGE_A_MODE: i16 = 62;
        pub const CHANGE_P_MODE: i16 = 63;
        pub const COLOUR_CHANGED: i16 = 82;
        pub const OBJECT_COLOUR_CHANGED: i16 = 83;
        pub const REVIVED: i16 = 136;
        pub const OBJECT_REVIVED: i16 = 137;
        /// S.PlayerUpdate（C# 包号 56）：其他玩家外观（衣服/武器/特效）变化。
        pub const PLAYER_UPDATE: i16 = 56;
        /// [Rust 扩展] 进图同步装备槽物品（C# 199 是语义不同的 `EquipSlotItem`，此处迁至 290）。
        pub const EQUIPPED_ITEM: i16 = 290;
        /// 组队（C# 包号 131..135）。
        pub const SWITCH_GROUP: i16 = 131;
        pub const DELETE_GROUP: i16 = 132;
        pub const DELETE_MEMBER: i16 = 133;
        pub const GROUP_INVITE: i16 = 134;
        pub const ADD_MEMBER: i16 = 135;
        /// 好友 / 婚姻 / 师徒状态推送（C# 包号 245..247）。
        /// 大地图 / 世界地图（C# 包号 18..20）。
        pub const NEW_MAP_INFO: i16 = 18;
        pub const WORLD_MAP_SETUP: i16 = 19;
        pub const SEARCH_MAP_RESULT: i16 = 20;
        /// 行会（C# 包号 166..175）。
        pub const GUILD_NOTICE_CHANGE: i16 = 166;
        pub const GUILD_MEMBER_CHANGE: i16 = 167;
        pub const GUILD_STATUS: i16 = 168;
        pub const GUILD_NAME_REQUEST: i16 = 171;
        /// 宣战输入框（C# `S.GuildRequestWar`）。
        pub const GUILD_REQUEST_WAR: i16 = 175;
        pub const FRIEND_UPDATE: i16 = 245;
        pub const LOVER_UPDATE: i16 = 246;
        pub const MENTOR_UPDATE: i16 = 247;
        /// 婚姻 / 师徒邀请请求（C# 包号 189..191）。
        pub const MARRIAGE_REQUEST: i16 = 189;
        pub const DIVORCE_REQUEST: i16 = 190;
        pub const MENTOR_REQUEST: i16 = 191;
        /// 邮件（C# 包号 231..236）。
        pub const RECEIVE_MAIL: i16 = 231;
        pub const MAIL_SEND_REQUEST: i16 = 233;
        pub const MAIL_SENT: i16 = 234;
        pub const PARCEL_COLLECTED: i16 = 235;
        pub const MAIL_COST: i16 = 236;
        /// 纵切扩展：服务端批量下发它从 GameData.db 读取的数据（原版逐条 NewMonsterInfo/NewItemInfo）。
        /// C# 269 是 `SetTimer`，扩展包迁至 291。
        pub const GAME_DATA: i16 = 291;
        /// 玩家交易（C# 包号 50 / 51 / 68 / 192..197）。
        pub const DEPOSIT_TRADE_ITEM: i16 = 50;
        pub const RETRIEVE_TRADE_ITEM: i16 = 51;
        pub const LOSE_GOLD: i16 = 68;
        pub const TRADE_REQUEST: i16 = 192;
        pub const TRADE_ACCEPT: i16 = 193;
        pub const TRADE_GOLD: i16 = 194;
        pub const TRADE_ITEM: i16 = 195;
        pub const TRADE_CONFIRM: i16 = 196;
        pub const TRADE_CANCEL: i16 = 197;
        /// 金币增加（C# `ServerPacketIds.GainedGold`，包号 67）。
        pub const GAINED_GOLD: i16 = 67;
        /// 装备持久变化（C# 包号 76）。
        pub const DURA_CHANGED: i16 = 76;
        /// 升级（C# 包号 87 / 89）。
        pub const LEVEL_CHANGED: i16 = 87;
        pub const OBJECT_LEVELED: i16 = 89;
        /// NPC 商店 / 出售 / 修理（C# 包号 102..105）。
        pub const NPC_GOODS: i16 = 102;
        pub const NPC_SELL: i16 = 103;
        pub const NPC_REPAIR: i16 = 104;
        pub const NPC_S_REPAIR: i16 = 105;
        /// 出售 / 合成 / 修理结果（C# 包号 111..114）。
        pub const SELL_ITEM: i16 = 111;
        pub const CRAFT_ITEM: i16 = 112;
        pub const REPAIR_ITEM: i16 = 113;
        pub const ITEM_REPAIRED: i16 = 114;
        /// 技能移除 / 升级 / 延迟（C# 包号 118 / 119 / 121）。
        pub const REMOVE_MAGIC: i16 = 118;
        pub const MAGIC_LEVELED: i16 = 119;
        pub const MAGIC_DELAY: i16 = 121;
        /// C# `ServerPacketIds.NPCRequestInput`（249）：NPCID(u32) + PageName。
        pub const NPC_REQUEST_INPUT: i16 = 249;
        /// C# `ServerPacketIds.NPCPearlGoods`（243）：珍珠商店商品列表。
        pub const NPC_PEARL_GOODS: i16 = 243;
        /// C# `ServerPacketIds.UpdateIntelligentCreatureList`（240）：宠物列表与珍珠余额。
        pub const UPDATE_INTELLIGENT_CREATURE_LIST: i16 = 240;
        /// [Rust 扩展] NPC 定义表（对应 C# `GameScene.NPCInfoList`，用于 `[NPC:idx]` 富链接提示）。
        pub const NPC_INFO_LIST: i16 = 292;
    }
}

#[derive(Clone, Debug, Default)]
pub struct SelectInfo {
    pub index: i32,
    pub name: String,
    pub level: u16,
    pub class_id: u8,
    pub gender: u8,
    pub last_access: i64,
}

impl SelectInfo {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = PacketWriter::new();
        w.i32(self.index);
        w.string(&self.name);
        w.u16(self.level);
        w.u8(self.class_id);
        w.u8(self.gender);
        w.i64(self.last_access);
        w.into_inner()
    }

    pub fn decode(r: &mut PacketReader) -> Result<Self, String> {
        Ok(Self {
            index: r.i32()?,
            name: r.string()?,
            level: r.u16()?,
            class_id: r.u8()?,
            gender: r.u8()?,
            last_access: r.i64()?,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct MapInfoPacket {
    pub map_index: i32,
    pub file_name: String,
    pub title: String,
    pub mini_map: u16,
    pub big_map: u16,
    pub light: u8,
    pub lightning: bool,
    pub fire: bool,
    pub dark_light: u8,
    pub music: u16,
    pub weather: u16,
}

#[derive(Clone, Debug, Default)]
pub struct UserInfoPacket {
    pub object_id: u32,
    pub real_id: u32,
    pub name: String,
    pub class_id: u8,
    pub gender: u8,
    pub level: u16,
    pub x: i32,
    pub y: i32,
    pub direction: u8,
    pub hair: u8,
    pub hp: i32,
    pub mp: i32,
    pub experience: i64,
    pub max_experience: i64,
    pub gold: u32,
    pub credit: u32,
}

#[derive(Clone, Debug)]
pub struct ObjectPlayerPacket {
    pub object_id: u32,
    pub name: String,
    pub class_id: u8,
    pub gender: u8,
    pub level: u16,
    pub x: i32,
    pub y: i32,
    pub direction: u8,
    /// 发型（C# `ObjectPlayer.Hair`，对应 `CHair/*.Lib`；当前角色统一 0）。
    pub hair: u8,
    /// 武器外观 Shape（-1 = 空手；对应 `CWeapon/*` / `AWeapon/*` / `ARWeapon/*`）。
    pub weapon: i16,
    /// 武器发光特效号（0 = 无）。
    pub weapon_effect: i16,
    /// 衣服外观 Shape（0 = 布衣默认；对应 `CArmour/*` / `AArmour/*` / `ARArmour/*`）。
    pub armour: i16,
    /// 衣服特效（1..99 = 翅膀 `CHumEffect/*`，>=100 为特殊光效）。
    pub wing_effect: u8,
}

impl Default for ObjectPlayerPacket {
    fn default() -> Self {
        Self {
            object_id: 0, name: String::new(), class_id: 0, gender: 0, level: 0,
            x: 0, y: 0, direction: 0, hair: 0, weapon: -1, weapon_effect: 0,
            armour: 0, wing_effect: 0,
        }
    }
}

/// S.ObjectMonster：字段顺序与 Crystal ServerPackets.cs 完全一致。
#[derive(Clone, Debug, Default)]
pub struct ObjectMonsterPacket {
    pub object_id: u32,
    pub name: String,
    pub name_colour: i32,
    pub x: i32,
    pub y: i32,
    pub image: u16,
    pub direction: u8,
    pub effect: u8,
    pub ai: u8,
    pub light: u8,
    pub dead: bool,
    pub skeleton: bool,
    pub poison: u16,
    pub hidden: bool,
    pub shock_time: i64,
    pub binding_shot_center: bool,
    pub extra: bool,
    pub extra_byte: u8,
    pub master_id: u32,
    pub rarity: u8,
    pub buffs: Vec<u8>,
    /// 纵切扩展：真实血量（原版通过 ObjectHealth 百分比单独同步，这里随实体包一起下发，
    /// 保证进图时怪物血条即为满值，受击后由 DamageIndicator 递减）。
    pub hp: i32,
    pub max_hp: i32,
}

#[derive(Clone, Debug, Default)]
pub struct ObjectNpcPacket {
    pub object_id: u32,
    pub name: String,
    pub name_colour: i32,
    pub image: u16,
    pub colour: i32,
    pub x: i32,
    pub y: i32,
    pub direction: u8,
    pub quest_ids: Vec<i32>,
}

/// 玩家背包装备栏里的一个物品实例（对应 C# UserItem 的核心字段）。
#[derive(Clone, Debug)]
pub struct UserItemView {
    pub unique_id: u64,
    pub item_index: i32,
    pub name: String,
    pub image: u16,
    pub count: u16,
    pub current_dura: u16,
    pub max_dura: u16,
    pub grade: u8,
    /// 物品外观 Shape（装备时决定纸娃娃图库索引，对应 C# `ItemInfo.Shape`）。
    pub shape: u16,
    /// 物品外观特效（对应 C# `ItemInfo.Effect`）。
    pub effect: u16,
    /// 灵魂绑定角色编号，-1 为未绑定（C# `UserItem.SoulBoundId`）。
    pub soul_bound_id: i32,
    /// 是否已鉴定（C# `UserItem.Identified`，`Bools & 0x01`）。
    pub identified: bool,
    /// 是否诅咒（C# `UserItem.Cursed`，`Bools & 0x02`）。
    pub cursed: bool,
    /// 婚礼戒指配对角色编号，-1 为无（C# `UserItem.WeddingRing`）。
    pub wedding_ring: i32,
    /// 物品实例附加属性（C# `UserItem.AddedStats`，祝福油/诅咒写入；按 key 升序）。
    pub added_stats: Vec<(u8, i32)>,
}

impl UserItemView {
    /// C# `AddedStats[Stat.Luck]`（祝福油/诅咒只写该键）。
    pub fn luck(&self) -> i32 {
        self.added_stats.iter()
            .find(|(k, _)| *k == 15) // C# `Stat.Luck = 15`
            .map(|(_, v)| *v)
            .unwrap_or(0)
    }
}

impl Default for UserItemView {
    fn default() -> Self {
        Self {
            unique_id: 0,
            item_index: 0,
            name: String::new(),
            image: 0,
            count: 0,
            current_dura: 0,
            max_dura: 0,
            grade: 0,
            shape: 0,
            effect: 0,
            soul_bound_id: -1,
            identified: false,
            cursed: false,
            wedding_ring: -1,
            added_stats: Vec::new(),
        }
    }
}

impl UserItemView {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = PacketWriter::new();
        w.u64(self.unique_id);
        w.i32(self.item_index);
        w.string(&self.name);
        w.u16(self.image);
        w.u16(self.count);
        w.u16(self.current_dura);
        w.u16(self.max_dura);
        w.u8(self.grade);
        w.u16(self.shape);
        w.u16(self.effect);
        w.into_inner()
    }

    pub fn decode(r: &mut PacketReader) -> Result<Self, String> {
        Ok(Self {
            unique_id: r.u64()?,
            item_index: r.i32()?,
            name: r.string()?,
            image: r.u16()?,
            count: r.u16()?,
            current_dura: r.u16()?,
            max_dura: r.u16()?,
            grade: r.u8()?,
            shape: r.u16()?,
            effect: r.u16()?,
            ..Default::default()
        })
    }
}

/// 按 C# `Shared/Data/ItemData.cs:480` `UserItem.Save(BinaryWriter)` 的精确字节布局编码一个物品实例。
///
/// 用于与 C# 客户端互通的包（`S.SplitItem` / `S.InventoryRefresh` / `S.RefreshItem`）。
/// 本服务端暂未实现附加属性/宝石/觉醒/过期/租赁/封印/GM 标记，故这些字段按 C# 新建 `UserItem` 的默认值写入。
/// `slots_len` 对应 `UserItem.Slots.Length`（由 `ItemInfo.Slots` 决定；待物品表补充该列后填入）。
pub fn encode_csharp_user_item(item: &UserItemView, slots_len: usize) -> Vec<u8> {
    let mut w = PacketWriter::new();
    w.u64(item.unique_id);
    w.i32(item.item_index);
    w.u16(item.current_dura);
    w.u16(item.max_dura);
    w.u16(item.count);
    w.i32(item.soul_bound_id); // SoulBoundId
    let mut bools = 0u8;
    if item.identified { bools |= 0x01; }
    if item.cursed { bools |= 0x02; }
    w.u8(bools); // Bools: Identified / Cursed
    w.i32(slots_len as i32);
    for _ in 0..slots_len {
        w.bool(true); // Slots[i] == null
    }
    w.u16(0); // GemCount
    // C# `Stats.Save`：`i32 count` + 每项 `u8 key, i32 value`（UserItem.AddedStats）。
    w.i32(item.added_stats.len() as i32);
    for (key, value) in &item.added_stats {
        w.u8(*key);
        w.i32(*value);
    }
    w.u8(0); // Awake.Type
    w.i32(0); // Awake.listAwake.Count
    w.u8(0); // RefinedValue
    w.u8(0); // RefineAdded
    w.i32(0); // RefineSuccessChance
    w.i32(item.wedding_ring); // WeddingRing
    w.bool(false); // ExpireInfo
    w.bool(false); // RentalInformation
    w.bool(false); // IsShopItem
    w.bool(false); // SealedInfo
    w.bool(false); // GMMade
    w.into_inner()
}

/// 解析 `encode_csharp_user_item` 生成的字节（与 C# `UserItem(BinaryReader)` 空附加状态对应）。
pub fn decode_csharp_user_item(r: &mut PacketReader) -> Result<UserItemView, String> {
    let unique_id = r.u64()?;
    let item_index = r.i32()?;
    let current_dura = r.u16()?;
    let max_dura = r.u16()?;
    let count = r.u16()?;
    let soul_bound_id = r.i32()?;
    let bools = r.u8()?;
    let slots_len = r.i32()?;
    if !(0..=32).contains(&slots_len) {
        return Err("UserItem.Slots 数量非法".into());
    }
    for _ in 0..slots_len {
        let is_null = r.bool()?;
        if !is_null {
            return Err("暂不支持嵌套镶嵌物品".into());
        }
    }
    let _gem_count = r.u16()?;
    // C# `Stats(BinaryReader)`：`i32 count` + 每项 `u8 key, i32 value`（UserItem.AddedStats）。
    let stats_count = r.i32()?;
    if !(0..=64).contains(&stats_count) {
        return Err("UserItem.AddedStats 数量非法".into());
    }
    let mut added_stats = Vec::with_capacity(stats_count as usize);
    for _ in 0..stats_count {
        added_stats.push((r.u8()?, r.i32()?));
    }
    let _awake_type = r.u8()?;
    let awake_len = r.i32()?;
    if awake_len != 0 {
        return Err("暂不支持觉醒条目".into());
    }
    let _refined_value = r.u8()?;
    let _refine_added = r.u8()?;
    let _refine_success_chance = r.i32()?;
    let wedding_ring = r.i32()?;
    if r.bool()? || r.bool()? || r.bool()? || r.bool()? || r.bool()? {
        return Err("暂不支持限时/租赁/封印/GM 物品".into());
    }
    Ok(UserItemView {
        unique_id,
        item_index,
        name: String::new(),
        image: 0,
        count,
        current_dura,
        max_dura,
        grade: 0,
        shape: 0,
        effect: 0,
        soul_bound_id,
        identified: (bools & 0x01) != 0,
        cursed: (bools & 0x02) != 0,
        wedding_ring,
        added_stats,
    })
}

/// 物品模板说明（S.NewItemInfo）：把物品索引对应的名称/图标/分类下发，供客户端展示。
#[derive(Clone, Debug, Default)]
pub struct ItemInfoView {
    pub item_index: i32,
    pub name: String,
    pub image: u16,
    pub kind: u8,
}

/// 纵切扩展：服务端从 GameData.db 读取后下发的怪物定义（对应原版 `ClientMonsterInfo`）。
/// 客户端据此在怪物名字/图鉴/大地图刷怪点提示中展示，无需自带数据库。
#[derive(Clone, Debug, Default)]
pub struct MonsterDataView {
    pub id: i32,
    pub name: String,
    pub image: u16,
    pub ai: u8,
    pub effect: u8,
    pub level: u16,
    pub view: i32,
    pub exp: u32,
    pub max_hp: i32,
    pub attack_speed: i32,
    pub move_speed: i32,
    /// 原版 `MonsterTooltipDC/MC/AC/MAC` 展示用属性（与 `MonsterInfo` 同源）。
    pub min_ac: i32,
    pub max_ac: i32,
    pub min_mac: i32,
    pub max_mac: i32,
    pub min_dc: i32,
    pub max_dc: i32,
}

/// 纵切扩展：服务端下发的 NPC 定义表（对应原版 `GameScene.NPCInfoList`，
/// 供 NPC 对话框 `[NPC:idx]` / `<$NPC:idx>` 富链接显示名称与位置提示）。
#[derive(Clone, Debug, Default)]
pub struct NpcDataView {
    pub id: i32,
    pub name: String,
    pub image: u16,
    pub map_index: i32,
    pub map_file: String,
    pub x: i32,
    pub y: i32,
}

/// 纵切扩展：服务端下发的物品完整定义（客户端物品提示/穿戴需求展示用，对应原版 `ItemInfo`）。
#[derive(Clone, Debug, Default)]
pub struct ItemDataView {
    pub id: i32,
    pub name: String,
    pub kind: u8,
    pub grade: u8,
    pub image: u16,
    pub shape: u16,
    pub effect: u16,
    pub stack_size: u16,
    pub durability: u16,
    pub price: u32,
    pub required_type: u8,
    pub required_gender: u8,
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
}

/// 纵切扩展：MapInfo.txt 的 RESPAWN 刷怪点，服务端下发供客户端在大地图标记怪物分布。
#[derive(Clone, Debug, Default)]
pub struct SpawnPointView {
    pub map_file: String,
    pub x: i32,
    pub y: i32,
    pub monster_id: i32,
    pub count: i32,
    pub spread: i32,
    pub interval: u32,
    /// 补刷间隔的随机波动（分钟；0 表示固定间隔）。
    pub random_delay: u32,
    pub direction: u8,
    pub index: i32,
    /// 全局波次间隔（C# `RespawnInfo.RespawnTicks`，0 表示按本点间隔补刷）。
    pub respawn_ticks: u16,
    /// 巡逻路线名（C# `RespawnInfo.RoutePath`，空表示无路线）。
    pub route: String,
}

/// 纵切扩展：`S.GameData` 单批数据载荷，配合 `game_data_kind` 标记本批类型。
#[derive(Clone, Debug, Default)]
pub struct GameData {
    pub kind: u8,
    pub chunk: u16,
    pub chunks: u16,
    pub monsters: Vec<MonsterDataView>,
    pub items: Vec<ItemDataView>,
    pub spawns: Vec<SpawnPointView>,
}

/// 纵切扩展：`S.GameData` 一次性数据的种类标记（与 `ServerMessage::GameData` 配套）。
pub mod game_data_kind {
    pub const MONSTERS: u8 = 0;
    pub const ITEMS: u8 = 1;
    pub const SPAWNS: u8 = 2;
}

impl MonsterDataView {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = PacketWriter::new();
        w.i32(self.id); w.string(&self.name); w.u16(self.image);
        w.u8(self.ai); w.u8(self.effect); w.u16(self.level);
        w.i32(self.view); w.u32(self.exp); w.i32(self.max_hp);
        w.i32(self.attack_speed); w.i32(self.move_speed);
        w.i32(self.min_ac); w.i32(self.max_ac); w.i32(self.min_mac); w.i32(self.max_mac);
        w.i32(self.min_dc); w.i32(self.max_dc);
        w.into_inner()
    }
    pub fn decode(r: &mut PacketReader) -> Result<Self, String> {
        Ok(Self {
            id: r.i32()?, name: r.string()?, image: r.u16()?,
            ai: r.u8()?, effect: r.u8()?, level: r.u16()?,
            view: r.i32()?, exp: r.u32()?, max_hp: r.i32()?,
            attack_speed: r.i32()?, move_speed: r.i32()?,
            min_ac: r.i32()?, max_ac: r.i32()?, min_mac: r.i32()?, max_mac: r.i32()?,
            min_dc: r.i32()?, max_dc: r.i32()?,
        })
    }
}

impl NpcDataView {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = PacketWriter::new();
        w.i32(self.id); w.string(&self.name); w.u16(self.image);
        w.i32(self.map_index); w.string(&self.map_file);
        w.i32(self.x); w.i32(self.y);
        w.into_inner()
    }
    pub fn decode(r: &mut PacketReader) -> Result<Self, String> {
        Ok(Self {
            id: r.i32()?, name: r.string()?, image: r.u16()?,
            map_index: r.i32()?, map_file: r.string()?,
            x: r.i32()?, y: r.i32()?,
        })
    }
}

impl ItemDataView {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = PacketWriter::new();
        w.i32(self.id); w.string(&self.name); w.u8(self.kind); w.u8(self.grade);
        w.u16(self.image); w.u16(self.shape); w.u16(self.effect);
        w.u16(self.stack_size); w.u16(self.durability); w.u32(self.price);
        w.u8(self.required_type); w.u8(self.required_gender); w.u8(self.required_class);
        w.i32(self.required_level);
        w.i32(self.min_ac); w.i32(self.max_ac); w.i32(self.min_mac); w.i32(self.max_mac);
        w.i32(self.min_dc); w.i32(self.max_dc); w.i32(self.min_mc); w.i32(self.max_mc);
        w.i32(self.min_sc); w.i32(self.max_sc);
        w.into_inner()
    }
    pub fn decode(r: &mut PacketReader) -> Result<Self, String> {
        Ok(Self {
            id: r.i32()?, name: r.string()?, kind: r.u8()?, grade: r.u8()?,
            image: r.u16()?, shape: r.u16()?, effect: r.u16()?,
            stack_size: r.u16()?, durability: r.u16()?, price: r.u32()?,
            required_type: r.u8()?, required_gender: r.u8()?, required_class: r.u8()?,
            required_level: r.i32()?,
            min_ac: r.i32()?, max_ac: r.i32()?, min_mac: r.i32()?, max_mac: r.i32()?,
            min_dc: r.i32()?, max_dc: r.i32()?, min_mc: r.i32()?, max_mc: r.i32()?,
            min_sc: r.i32()?, max_sc: r.i32()?,
        })
    }
}

impl SpawnPointView {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = PacketWriter::new();
        w.string(&self.map_file); w.i32(self.x); w.i32(self.y);
        w.i32(self.monster_id); w.i32(self.count); w.i32(self.spread);
        w.u32(self.interval); w.u32(self.random_delay);
        w.u8(self.direction); w.i32(self.index);
        w.u16(self.respawn_ticks); w.string(&self.route);
        w.into_inner()
    }
    pub fn decode(r: &mut PacketReader) -> Result<Self, String> {
        Ok(Self {
            map_file: r.string()?, x: r.i32()?, y: r.i32()?,
            monster_id: r.i32()?, count: r.i32()?, spread: r.i32()?,
            interval: r.u32()?, random_delay: r.u32()?,
            direction: r.u8()?, index: r.i32()?,
            respawn_ticks: r.u16()?, route: r.string()?,
        })
    }
}

/// 客户端技能栏里的一项（对应 C# ClientMagic）。
#[derive(Clone, Debug, Default)]
pub struct ClientMagicView {
    pub spell: u8,
    pub name: String,
    pub level: u8,
    pub experience: u16,
    pub icon: u8,
    pub base_cost: u8,
    pub level_cost: u8,
    pub range: u8,
    /// 快捷栏绑定键：0 未绑定，1..8 F1..F8，9..16 Ctrl+F1..F8，17..24 Shift+F1..F8。
    pub key: u8,
    pub need1: u16,
    pub need2: u16,
    pub need3: u16,
    pub level1: u8,
    pub level2: u8,
    pub level3: u8,
}

impl ClientMagicView {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = PacketWriter::new();
        w.u8(self.spell);
        w.string(&self.name);
        w.u8(self.level);
        w.u16(self.experience);
        w.u8(self.icon);
        w.u8(self.base_cost);
        w.u8(self.level_cost);
        w.u8(self.range);
        w.u8(self.key);
        w.u16(self.need1);
        w.u16(self.need2);
        w.u16(self.need3);
        w.u8(self.level1);
        w.u8(self.level2);
        w.u8(self.level3);
        w.into_inner()
    }

    pub fn decode(r: &mut PacketReader) -> Result<Self, String> {
        Ok(Self {
            spell: r.u8()?,
            name: r.string()?,
            level: r.u8()?,
            experience: r.u16()?,
            icon: r.u8()?,
            base_cost: r.u8()?,
            level_cost: r.u8()?,
            range: r.u8()?,
            key: r.u8()?,
            need1: r.u16()?,
            need2: r.u16()?,
            need3: r.u16()?,
            level1: r.u8()?,
            level2: r.u8()?,
            level3: r.u8()?,
        })
    }
}

/// 角色当前战斗属性与装备专属效果汇总（Rust 端扩展包）。
#[derive(Clone, Debug, Default)]
pub struct CharacterStatsView {
    pub max_hp: i32,
    pub max_mp: i32,
    pub min_dc: i32,
    pub max_dc: i32,
    pub min_mc: i32,
    pub max_mc: i32,
    pub min_sc: i32,
    pub max_sc: i32,
    pub min_ac: i32,
    pub max_ac: i32,
    pub luck: i32,
    pub crit: i32,
    pub lifesteal: i32,
    pub gold: u32,
    pub min_mac: i32,
    pub max_mac: i32,
    pub attack_speed: i32,
    pub accuracy: i32,
    pub agility: i32,
    pub crit_damage: i32,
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

impl CharacterStatsView {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = PacketWriter::new();
        w.i32(self.max_hp); w.i32(self.max_mp);
        w.i32(self.min_dc); w.i32(self.max_dc);
        w.i32(self.min_mc); w.i32(self.max_mc);
        w.i32(self.min_sc); w.i32(self.max_sc);
        w.i32(self.min_ac); w.i32(self.max_ac);
        w.i32(self.luck); w.i32(self.crit); w.i32(self.lifesteal);
        w.u32(self.gold);
        w.i32(self.min_mac); w.i32(self.max_mac);
        w.i32(self.attack_speed); w.i32(self.accuracy); w.i32(self.agility);
        w.i32(self.crit_damage);
        w.i32(self.magic_resist); w.i32(self.poison_resist);
        w.i32(self.health_recovery); w.i32(self.spell_recovery); w.i32(self.poison_recovery);
        w.i32(self.holy); w.i32(self.freezing); w.i32(self.poison_attack);
        w.i32(self.bag_weight); w.i32(self.wear_weight); w.i32(self.hand_weight);
        w.i32(self.cur_bag_weight); w.i32(self.cur_wear_weight); w.i32(self.cur_hand_weight);
        w.i64(self.max_experience); w.i64(self.exp);
        w.u16(self.bag_slots); w.u16(self.free_slots);
        w.into_inner()
    }

    pub fn decode(r: &mut PacketReader) -> Result<Self, String> {
        Ok(Self {
            max_hp: r.i32()?, max_mp: r.i32()?,
            min_dc: r.i32()?, max_dc: r.i32()?,
            min_mc: r.i32()?, max_mc: r.i32()?,
            min_sc: r.i32()?, max_sc: r.i32()?,
            min_ac: r.i32()?, max_ac: r.i32()?,
            luck: r.i32()?, crit: r.i32()?, lifesteal: r.i32()?,
            gold: r.u32()?,
            min_mac: r.i32()?, max_mac: r.i32()?,
            attack_speed: r.i32()?, accuracy: r.i32()?, agility: r.i32()?,
            crit_damage: r.i32()?,
            magic_resist: r.i32()?, poison_resist: r.i32()?,
            health_recovery: r.i32()?, spell_recovery: r.i32()?, poison_recovery: r.i32()?,
            holy: r.i32()?, freezing: r.i32()?, poison_attack: r.i32()?,
            bag_weight: r.i32()?, wear_weight: r.i32()?, hand_weight: r.i32()?,
            cur_bag_weight: r.i32()?, cur_wear_weight: r.i32()?, cur_hand_weight: r.i32()?,
            max_experience: r.i64()?, exp: r.i64()?,
            bag_slots: r.u16()?, free_slots: r.u16()?,
        })
    }
}

/// 地面掉落物（S.ObjectItem）。
#[derive(Clone, Debug, Default)]
pub struct ObjectItemPacket {
    pub object_id: u32,
    pub name: String,
    pub name_colour: i32,
    pub x: i32,
    pub y: i32,
    pub image: u16,
    pub grade: u8,
    pub from_monster: bool,
}

/// 好友/黑名单条目（对应 C# `ClientFriend` / `S.FriendUpdate`）。
#[derive(Clone, Debug, Default)]
pub struct FriendView {
    pub index: i32,
    pub name: String,
    pub memo: String,
    pub blocked: bool,
    pub online: bool,
}

impl FriendView {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = PacketWriter::new();
        w.i32(self.index);
        w.string(&self.name);
        w.string(&self.memo);
        w.bool(self.blocked);
        w.bool(self.online);
        w.into_inner()
    }

    pub fn decode(r: &mut PacketReader) -> Result<Self, String> {
        Ok(Self {
            index: r.i32()?,
            name: r.string()?,
            memo: r.string()?,
            blocked: r.bool()?,
            online: r.bool()?,
        })
    }
}


/// 大地图上的传送点（对应 C# `ClientMovementInfo`）。
#[derive(Clone, Debug, Default)]
pub struct MapMovementView {
    pub destination: i32,
    pub title: String,
    pub x: i32,
    pub y: i32,
    pub icon: i32,
}

impl MapMovementView {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = PacketWriter::new();
        w.i32(self.destination);
        w.string(&self.title);
        w.i32(self.x);
        w.i32(self.y);
        w.i32(self.icon);
        w.into_inner()
    }

    pub fn decode(r: &mut PacketReader) -> Result<Self, String> {
        Ok(Self {
            destination: r.i32()?,
            title: r.string()?,
            x: r.i32()?,
            y: r.i32()?,
            icon: r.i32()?,
        })
    }
}

/// 大地图上的 NPC 条目（对应 C# `ClientNPCInfo`）。
#[derive(Clone, Debug, Default)]
pub struct MapNpcView {
    pub index: i32,
    pub file_name: String,
    pub name: String,
    pub map_index: i32,
    pub x: i32,
    pub y: i32,
    pub image: u16,
    pub rate: u16,
    pub show_on_big_map: bool,
    pub big_map_icon: i32,
    pub object_id: u32,
    pub icon: i32,
    pub can_teleport_to: bool,
}

impl MapNpcView {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = PacketWriter::new();
        w.i32(self.index);
        w.string(&self.file_name);
        w.string(&self.name);
        w.i32(self.map_index);
        w.i32(self.x);
        w.i32(self.y);
        w.u16(self.image);
        w.u16(self.rate);
        w.bool(self.show_on_big_map);
        w.i32(self.big_map_icon);
        w.u32(self.object_id);
        w.i32(self.icon);
        w.bool(self.can_teleport_to);
        w.into_inner()
    }

    pub fn decode(r: &mut PacketReader) -> Result<Self, String> {
        let index = r.i32()?;
        let file_name = r.string()?;
        let name = r.string()?;
        let map_index = r.i32()?;
        let x = r.i32()?;
        let y = r.i32()?;
        let image = r.u16()?;
        let rate = r.u16()?;
        let show_on_big_map = r.bool()?;
        let big_map_icon = r.i32()?;
        let object_id = r.u32()?;
        let mut icon = r.i32()?;
        let can_teleport_to = r.bool()?;
        if icon == 0 && big_map_icon != 0 {
            icon = big_map_icon;
        }
        Ok(Self {
            index, file_name, name, map_index, x, y, image, rate,
            show_on_big_map, big_map_icon, object_id, icon, can_teleport_to,
        })
    }
}

/// 一张地图的大地图记录（对应 C# `ClientMapInfo` / `S.NewMapInfo`）。
#[derive(Clone, Debug, Default)]
pub struct MapRecordView {
    pub title: String,
    pub width: i32,
    pub height: i32,
    pub big_map: i32,
    pub movements: Vec<MapMovementView>,
    pub npcs: Vec<MapNpcView>,
}

impl MapRecordView {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = PacketWriter::new();
        w.string(&self.title);
        w.i32(self.width);
        w.i32(self.height);
        w.i32(self.big_map);
        w.i32(self.movements.len() as i32);
        for m in &self.movements {
            w.bytes(&m.encode());
        }
        w.i32(self.npcs.len() as i32);
        for n in &self.npcs {
            w.bytes(&n.encode());
        }
        w.into_inner()
    }

    pub fn decode(r: &mut PacketReader) -> Result<Self, String> {
        let title = r.string()?;
        let width = r.i32()?;
        let height = r.i32()?;
        let big_map = r.i32()?;
        let movement_count = r.i32()?;
        if !(0..=256).contains(&movement_count) {
            return Err("传送点数量非法".into());
        }
        let mut movements = Vec::with_capacity(movement_count as usize);
        for _ in 0..movement_count {
            movements.push(MapMovementView::decode(r)?);
        }
        let npc_count = r.i32()?;
        if !(0..=2048).contains(&npc_count) {
            return Err("NPC 数量非法".into());
        }
        let mut npcs = Vec::with_capacity(npc_count as usize);
        for _ in 0..npc_count {
            npcs.push(MapNpcView::decode(r)?);
        }
        Ok(Self { title, width, height, big_map, movements, npcs })
    }
}

/// 世界地图图标（对应 C# `WorldMapIcon`）。
#[derive(Clone, Debug, Default)]
pub struct WorldMapIconView {
    pub image_index: i32,
    pub title: String,
    pub map_index: i32,
}

impl WorldMapIconView {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = PacketWriter::new();
        w.i32(self.image_index);
        w.string(&self.title);
        w.i32(self.map_index);
        w.into_inner()
    }

    pub fn decode(r: &mut PacketReader) -> Result<Self, String> {
        Ok(Self {
            image_index: r.i32()?,
            title: r.string()?,
            map_index: r.i32()?,
        })
    }
}

/// 世界地图配置（对应 C# `WorldMapSetup`）。
#[derive(Clone, Debug, Default)]
pub struct WorldMapSetupView {
    pub enabled: bool,
    pub icons: Vec<WorldMapIconView>,
}

impl WorldMapSetupView {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = PacketWriter::new();
        w.bool(self.enabled);
        w.i32(self.icons.len() as i32);
        for icon in &self.icons {
            w.bytes(&icon.encode());
        }
        w.into_inner()
    }

    pub fn decode(r: &mut PacketReader) -> Result<Self, String> {
        let enabled = r.bool()?;
        let count = r.i32()?;
        if !(0..=256).contains(&count) {
            return Err("世界地图图标数量非法".into());
        }
        let mut icons = Vec::with_capacity(count as usize);
        for _ in 0..count {
            icons.push(WorldMapIconView::decode(r)?);
        }
        Ok(Self { enabled, icons })
    }
}

/// 行会状态（对应 C# `S.GuildStatus`，包号 168）。
#[derive(Clone, Debug, Default)]
pub struct GuildStatusView {
    pub guild_name: String,
    pub guild_rank_name: String,
    pub level: u8,
    pub experience: i64,
    pub max_experience: i64,
    pub gold: u32,
    pub spare_points: u8,
    pub member_count: i32,
    pub max_members: i32,
    pub voting: bool,
    pub item_count: u8,
    pub buff_count: u8,
    pub my_options: u8,
    pub my_rank_id: i32,
}

impl GuildStatusView {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = PacketWriter::new();
        w.string(&self.guild_name);
        w.string(&self.guild_rank_name);
        w.u8(self.level);
        w.i64(self.experience);
        w.i64(self.max_experience);
        w.u32(self.gold);
        w.u8(self.spare_points);
        w.i32(self.member_count);
        w.i32(self.max_members);
        w.bool(self.voting);
        w.u8(self.item_count);
        w.u8(self.buff_count);
        w.u8(self.my_options);
        w.i32(self.my_rank_id);
        w.into_inner()
    }

    pub fn decode(r: &mut PacketReader) -> Result<Self, String> {
        Ok(Self {
            guild_name: r.string()?,
            guild_rank_name: r.string()?,
            level: r.u8()?,
            experience: r.i64()?,
            max_experience: r.i64()?,
            gold: r.u32()?,
            spare_points: r.u8()?,
            member_count: r.i32()?,
            max_members: r.i32()?,
            voting: r.bool()?,
            item_count: r.u8()?,
            buff_count: r.u8()?,
            my_options: r.u8()?,
            my_rank_id: r.i32()?,
        })
    }
}

/// 行会成员（对应 C# `GuildMember`，仅下发给客户端展示用字段）。
#[derive(Clone, Debug, Default)]
pub struct GuildMemberView {
    pub name: String,
    pub id: i32,
    pub last_login: i64,
    pub has_voted: bool,
    pub online: bool,
}

impl GuildMemberView {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = PacketWriter::new();
        w.string(&self.name);
        w.i32(self.id);
        w.i64(self.last_login);
        w.bool(self.has_voted);
        w.bool(self.online);
        w.into_inner()
    }

    pub fn decode(r: &mut PacketReader) -> Result<Self, String> {
        Ok(Self {
            name: r.string()?,
            id: r.i32()?,
            last_login: r.i64()?,
            has_voted: r.bool()?,
            online: r.bool()?,
        })
    }
}

/// 行会职位及其成员（对应 C# `GuildRank`）。
#[derive(Clone, Debug, Default)]
pub struct GuildRankView {
    pub name: String,
    pub options: u8,
    pub index: i32,
    pub members: Vec<GuildMemberView>,
}

impl GuildRankView {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = PacketWriter::new();
        w.string(&self.name);
        w.u8(self.options);
        w.i32(self.index);
        w.i32(self.members.len() as i32);
        for m in &self.members {
            w.bytes(&m.encode());
        }
        w.into_inner()
    }

    pub fn decode(r: &mut PacketReader) -> Result<Self, String> {
        let name = r.string()?;
        let options = r.u8()?;
        let index = r.i32()?;
        let count = r.i32()?;
        if !(0..=1024).contains(&count) {
            return Err("行会成员数量非法".into());
        }
        let mut members = Vec::with_capacity(count as usize);
        for _ in 0..count {
            members.push(GuildMemberView::decode(r)?);
        }
        Ok(Self { name, options, index, members })
    }
}

/// 一封邮件（对应 C# `ClientMail` / `S.ReceiveMail`）。
#[derive(Clone, Debug, Default)]
pub struct MailView {
    pub mail_id: u64,
    pub sender_name: String,
    pub message: String,
    pub opened: bool,
    pub locked: bool,
    pub can_reply: bool,
    pub collected: bool,
    /// .NET `DateTime.ToBinary()` 值；本实现按 Unix 秒下发，仅用于展示。
    pub date_sent: i64,
    pub gold: u32,
    pub items: Vec<UserItemView>,
}

impl MailView {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = PacketWriter::new();
        w.u64(self.mail_id);
        w.string(&self.sender_name);
        w.string(&self.message);
        w.bool(self.opened);
        w.bool(self.locked);
        w.bool(self.can_reply);
        w.bool(self.collected);
        w.i64(self.date_sent);
        w.u32(self.gold);
        w.i32(self.items.len() as i32);
        for item in &self.items {
            w.bytes(&item.encode());
        }
        w.into_inner()
    }

    pub fn decode(r: &mut PacketReader) -> Result<Self, String> {
        let mail_id = r.u64()?;
        let sender_name = r.string()?;
        let message = r.string()?;
        let opened = r.bool()?;
        let locked = r.bool()?;
        let can_reply = r.bool()?;
        let collected = r.bool()?;
        let date_sent = r.i64()?;
        let gold = r.u32()?;
        let count = r.i32()?;
        if !(0..=64).contains(&count) {
            return Err("邮件物品数量非法".into());
        }
        let mut items = Vec::with_capacity(count as usize);
        for _ in 0..count {
            items.push(UserItemView::decode(r)?);
        }
        Ok(Self {
            mail_id, sender_name, message, opened, locked, can_reply, collected,
            date_sent, gold, items,
        })
    }
}

/// 客户端 -> 服务端。
#[derive(Clone, Debug)]
pub enum ClientMessage {
    ClientVersion { hash: Vec<u8> },
    Disconnect,
    KeepAlive { time: i64 },
    NewAccount {
        account: String,
        password: String,
        /// .NET `DateTime.ToBinary()`；0 表示未填写。
        birth_date: i64,
        user_name: String,
        secret_question: String,
        secret_answer: String,
        email: String,
    },
    ChangePassword {
        account: String,
        current_password: String,
        new_password: String,
    },
    Login {
        account: String,
        password: String,
        nonce: String,
    },
    NewCharacter {
        name: String,
        gender: u8,
        class_id: u8,
    },
    DeleteCharacter {
        index: i32,
    },
    StartGame {
        index: i32,
    },
    Logout,
    Turn {
        direction: u8,
    },
    Walk {
        direction: u8,
    },
    Run {
        direction: u8,
    },
    Chat {
        message: String,
    },
    Attack {
        direction: u8,
        spell: u8,
    },
    /// 武器技能开关/触发（C# `C.SpellToggle`：`Spell` + `CanUse`，0=切换 1=开 2=关）。
    SpellToggle {
        spell: u8,
        state: u8,
    },
    /// 弓手远程攻击（C# `C.RangeAttack`：朝向、自身格、目标 object_id 与目标格）。
    RangeAttack {
        direction: u8,
        x: i32,
        y: i32,
        target_id: u32,
        target_x: i32,
        target_y: i32,
    },
    CallNpc {
        object_id: u32,
        key: String,
    },
    PickUp {
        object_id: u32,
    },
    UseItem {
        unique_id: u64,
    },
    DropItem {
        unique_id: u64,
        count: u16,
    },
    // ---- 物品格操作（字段与 C# 同名包一致）----
    MoveItem { grid: u8, from: i32, to: i32 },
    MergeItem { grid_from: u8, grid_to: u8, id_from: u64, id_to: u64 },
    SplitItem { grid: u8, unique_id: u64, count: u16 },
    SortInventory,
    RefreshInventory,
    /// C# `C.EquipItem`：Grid(u8) + UniqueID(u64) + To(i32)。
    EquipItem {
        grid: u8,
        unique_id: u64,
        to: i32,
    },
    /// C# `C.RemoveItem`：Grid(u8) + UniqueID(u64) + To(i32)。
    RemoveItem {
        grid: u8,
        unique_id: u64,
        to: i32,
    },
    /// C# `C.MagicKey`（包号 57）：Spell(u8) + Key(u8) + OldKey(u8)。
    MagicKey {
        spell: u8,
        key: u8,
        old_key: u8,
    },
    /// C# `C.Magic`（包号 58）：ObjectID(u32) + Spell(u8) + Direction(u8) + TargetID(u32)
    /// + Location(i32, i32) + SpellTargetLock(bool)。
    Magic {
        object_id: u32,
        spell: u8,
        direction: u8,
        target_id: u32,
        x: i32,
        y: i32,
        spell_target_lock: bool,
    },
    // ---- 玩家交易（字段与 C# 同名包一致）----
    DepositTradeItem { from: i32, to: i32 },
    RetrieveTradeItem { from: i32, to: i32 },
    ChangeTrade { allow: bool },
    TradeRequest,
    TradeReply { accept: bool },
    TradeGold { amount: u32 },
    TradeConfirm { locked: bool },
    TradeCancel,
    // ---- 社交（组队 / 婚姻 / 师徒 / 好友），字段与 C# 同名包一致 ----
    SwitchGroup { allow: bool },
    AddMember { name: String },
    DelMember { name: String },
    GroupInvite { accept: bool },
    /// 纵切扩展：原 C# 为空包（由当前选中目标决定），这里带上对方角色名。
    MarriageRequest { name: String },
    MarriageReply { accept: bool },
    DivorceReply { accept: bool },
    ChangeMarriage,
    DivorceRequest,
    AddMentor { name: String },
    MentorReply { accept: bool },
    AllowMentor,
    CancelMentor,
    AddFriend { name: String, blocked: bool },
    RemoveFriend { index: i32 },
    RefreshFriends,
    AddMemo { index: i32, memo: String },
    // ---- 大地图 / 行会 ----
    RequestMapInfo { map_index: i32 },
    SearchMap { text: String },
    RequestGuildInfo { kind: u8 },
    GuildNameReturn { name: String },
    /// 宣战（C# `C.GuildWarReturn`）：输入行会名发起行会战。
    GuildWarReturn { name: String },
    EditGuildNotice { notice: Vec<String> },
    // ---- 大地图传送与邮件 ----
    TeleportToNpc { object_id: u32 },
    /// 大地图右键坐标传送（需传送戒指，服务端校验可走格）。
    TeleportTo { x: i32, y: i32 },
    /// `items_idx` 固定 5 项（对应 C# `ulong[] ItemsIdx`）。
    SendMail { name: String, message: String, gold: u32, items_idx: Vec<u64>, stamped: bool },
    ReadMail { mail_id: u64 },
    CollectParcel { mail_id: u64 },
    DeleteMail { mail_id: u64 },
    LockMail { mail_id: u64, lock: bool },
    MailCost { gold: u32, items_idx: Vec<u64>, stamped: bool },
    /// 纵切扩展：请求服务端下发它读取的怪物/物品定义与指定地图刷怪点。
    RequestGameData { map_file: String },
    // ---- NPC 商店 / 出售 / 修理（字段与 C# 同名包一致）----
    BuyItem { item_index: u64, count: u16, panel_type: u8 },
    SellItem { unique_id: u64, count: u16 },
    RepairItem { unique_id: u64 },
    SRepairItem { unique_id: u64 },
    BuyItemBack { unique_id: u64, count: u16 },
    // ---- PK 与复活（字段与 C# 同名包一致）----
    ChangeAMode { mode: u8 },
    ChangePMode { mode: u8 },
    TownRevive,
    /// C# `C.AcceptReincarnation`（108，空负载）：接受复活。
    AcceptReincarnation,
    /// C# `C.CancelReincarnation`（109，空负载）：取消复生。
    CancelReincarnation,
    /// C# `C.NPCConfirmInput`（132）：确认 NPC 输入框内容。
    NpcConfirmInput { npc_id: u32, page_name: String, value: String },
    /// C# `C.StoreItem`（15）：背包/快捷栏从 `from` 存入仓储第 `to` 格。
    StoreItem { from: i32, to: i32 },
    /// C# `C.TakeBackItem`（16）：仓储第 `from` 格取回背包/快捷栏第 `to` 格。
    TakeBackItem { from: i32, to: i32 },
}

/// C# `ClientBuff`（`Shared/Data/ClientData.cs:575-633`）：`S.AddBuff` 的负载。
/// `stats` 对应 `Stats`（`Shared/Data/Stat.cs:1-70`）：序列化为 `count(i32)` + `(Stat:u8, value:i32)`*
/// （C# `SortedDictionary` 按 `Stat` 升序，`Value == 0` 的条目不落盘）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClientBuffView {
    pub buff_type: u8,
    pub visible: bool,
    pub object_id: u32,
    pub expire_time: i64,
    pub infinite: bool,
    pub paused: bool,
    pub stats: Vec<(u8, i32)>,
    pub values: Vec<i32>,
}

impl ClientBuffView {
    /// 追加 `ClientBuff.Save` 的字节（不含包号/长度）。
    pub fn encode_body(&self, w: &mut PacketWriter) {
        w.u8(self.buff_type);
        w.bool(self.visible);
        w.u32(self.object_id);
        w.i64(self.expire_time);
        w.bool(self.infinite);
        w.bool(self.paused);
        // C# `Stats.Values` 为 `SortedDictionary<Stat,int>`：按 key 升序且不重复。
        let mut stats: Vec<(u8, i32)> = self.stats.iter().copied().filter(|(_, v)| *v != 0).collect();
        stats.sort_by_key(|(k, _)| *k);
        stats.dedup_by_key(|(k, _)| *k);
        w.i32(stats.len() as i32);
        for (k, v) in stats {
            w.u8(k);
            w.i32(v);
        }
        w.i32(self.values.len() as i32);
        for v in &self.values {
            w.i32(*v);
        }
    }

    pub fn decode_body(r: &mut PacketReader) -> Result<Self, String> {
        let buff_type = r.u8()?;
        let visible = r.bool()?;
        let object_id = r.u32()?;
        let expire_time = r.i64()?;
        let infinite = r.bool()?;
        let paused = r.bool()?;
        let count = r.i32()?;
        if !(0..=256).contains(&count) {
            return Err("Buff 属性数量非法".into());
        }
        let mut stats = Vec::with_capacity(count as usize);
        for _ in 0..count {
            stats.push((r.u8()?, r.i32()?));
        }
        let value_count = r.i32()?;
        if !(0..=64).contains(&value_count) {
            return Err("Buff 数值数量非法".into());
        }
        let mut values = Vec::with_capacity(value_count as usize);
        for _ in 0..value_count {
            values.push(r.i32()?);
        }
        Ok(Self { buff_type, visible, object_id, expire_time, infinite, paused, stats, values })
    }
}

/// 服务端 -> 客户端。
#[derive(Clone, Debug)]
pub enum ServerMessage {
    Connected { nonce: String },
    ClientVersion { result: u8 },
    Disconnect { reason: u8 },
    KeepAlive { time: i64 },
    Login { result: u8 },
    NewAccount { result: u8 },
    ChangePassword { result: u8 },
    LoginSuccess { characters: Vec<SelectInfo> },
    NewCharacter { result: u8 },
    NewCharacterSuccess { info: SelectInfo },
    DeleteCharacter { result: u8 },
    DeleteCharacterSuccess { index: i32 },
    StartGame { result: u8, resolution: i32, assist: bool },
    MapInformation(MapInfoPacket),
    UserInformation(UserInfoPacket),
    UserLocation { x: i32, y: i32, direction: u8 },
    ObjectPlayer(ObjectPlayerPacket),
    ObjectRemove { object_id: u32 },
    ObjectTurn { object_id: u32, direction: u8 },
    ObjectWalk { object_id: u32, x: i32, y: i32, direction: u8 },
    ObjectRun { object_id: u32, x: i32, y: i32, direction: u8 },
    Chat { message: String, chat_type: u8 },
    ObjectMonster(ObjectMonsterPacket),
    ObjectNpc(ObjectNpcPacket),
    ObjectAttack { object_id: u32, x: i32, y: i32, direction: u8, spell: u8, level: u8, kind: u8 },
    /// 远程攻击动画（C# `S.ObjectRangeAttack` 的纵切字段）。
    ObjectRangeAttack {
        object_id: u32,
        x: i32,
        y: i32,
        direction: u8,
        target_id: u32,
        target_x: i32,
        target_y: i32,
        spell: u8,
    },
    Struck { attacker_id: u32 },
    ObjectStruck { object_id: u32, attacker_id: u32, x: i32, y: i32, direction: u8 },
    DamageIndicator { damage: i32, kind: u8, object_id: u32 },
    HealthChanged { hp: i32, mp: i32 },
    /// 怪物血量百分比（C# `S.ObjectHealth`）。
    ObjectHealth { object_id: u32, percent: u8, expire: u8 },
    /// 服务端触发音效（C# `S.PlaySound`，body 为 int sound）。
    PlaySound { sound: i32 },
    /// 纵切扩展：服务端批量下发它从 GameData.db/MapInfo.txt 读取的数据。
    /// `kind` 取 `game_data_kind::{MONSTERS,ITEMS,SPAWNS}`；`chunk/chunks` 描述分批进度，
    /// 每批只有对应类型的 vec 非空。客户端收到后合并进本地数据表。
    GameData(GameData),
    /// C# `S.Death`：`Location(X,Y)` + `Direction`（与 C# 字段一致）。
    Death { x: i32, y: i32, direction: u8 },
    ObjectDied { object_id: u32, x: i32, y: i32, direction: u8, kind: u8 },
    GainExperience { amount: u32 },
    NpcResponse { lines: Vec<String> },
    /// S.MapChanged：换图后客户端重建地图并刷新坐标。
    MapChanged {
        info: MapInfoPacket,
        x: i32,
        y: i32,
        direction: u8,
    },
    NewItemInfo(ItemInfoView),
    ObjectItem(ObjectItemPacket),
    /// [Rust 扩展] 进图时同步某个装备槽里的物品（C# 用逐格 `S.EquippedItem` 类似物，此处带完整物品视图）。
    EquippedItem { slot: u8, item: UserItemView },
    /// 其他玩家换了装备/外观（对应 C# `S.PlayerUpdate`）。
    PlayerUpdate {
        object_id: u32,
        weapon: i16,
        weapon_effect: i16,
        armour: i16,
        wing_effect: u8,
    },
    GainedItem(UserItemView),
    DeleteItem { unique_id: u64, count: u16 },
    /// C# `S.UseItem`（包号 52）：UniqueID(u64) + Success(bool) + Grid(u8)。
    /// 成功时客户端自行把对应格数量减 1（`Count>1`）或清空，服务端不再另发 `DeleteItem`。
    UseItem { unique_id: u64, success: bool, grid: u8 },
    // ---- 物品格操作（字段与 C# 同名包一致）----
    MoveItem { grid: u8, from: i32, to: i32, success: bool },
    MergeItem { grid_from: u8, grid_to: u8, id_from: u64, id_to: u64, success: bool },
    SplitItem { item: Option<UserItemView>, grid: u8 },
    SplitItem1 { grid: u8, unique_id: u64, count: u16, success: bool },
    InventoryRefresh { items: Vec<Option<UserItemView>> },
    NewMagic(ClientMagicView),
    /// C# `S.RemoveMagic`（包号 118）：PlaceId(i32)，按技能栏下标移除一个技能。
    RemoveMagic { place_id: i32 },
    /// C# `S.EquipItem`（包号 38）：Grid(u8) + UniqueID(u64) + To(i32) + Success(bool)。
    EquipItem { grid: u8, unique_id: u64, to: i32, success: bool },
    /// C# `S.RemoveItem`（包号 40）：Grid(u8) + UniqueID(u64) + To(i32) + Success(bool)。
    RemoveItem { grid: u8, unique_id: u64, to: i32, success: bool },
    /// C# `S.RefreshItem`（包号 148）：单个物品实例刷新（鉴定/绑定/诅咒状态变化）。
    /// `slots_len` 仅用于编码时按 `ItemInfo.Slots` 填写 `UserItem.Save` 的 `Slots.Length`，不额外占字节。
    RefreshItem { item: UserItemView, slots_len: usize },
    /// C# `S.Magic`（包号 120）：Spell(u8) + TargetID(u32) + Target(i32,i32) + Cast(bool)
    /// + Level(u8) + SecondaryTargetIDs(i32 数量 + u32 列表)。施法者本人回包。
    Magic {
        spell: u8,
        target_id: u32,
        x: i32,
        y: i32,
        cast: bool,
        level: u8,
        secondary_target_ids: Vec<u32>,
    },
    /// C# `S.MagicDelay`（包号 121）：ObjectID(u32) + Spell(u8) + Delay(i64)。
    MagicDelay { object_id: u32, spell: u8, delay: i64 },
    /// C# `S.MagicCast`（包号 122）：仅 Spell(u8)。
    MagicCast { spell: u8 },
    /// C# `S.ObjectMagic`（包号 123）：ObjectID(u32) + Location(i32,i32) + Direction(u8) + Spell(u8)
    /// + TargetID(u32) + Target(i32,i32) + Cast(bool) + Level(u8) + SelfBroadcast(bool)
    /// + SecondaryTargetIDs(i32 数量 + u32 列表)。
    ObjectMagic {
        object_id: u32,
        x: i32,
        y: i32,
        direction: u8,
        spell: u8,
        target_id: u32,
        target_x: i32,
        target_y: i32,
        cast: bool,
        level: u8,
        self_broadcast: bool,
        secondary_target_ids: Vec<u32>,
    },
    CharacterStats(CharacterStatsView),
    GainGold { amount: u32, total: u32 },
    /// C# `S.LoseGold`（包号 68）：交易放入金币时从玩家身上扣除。
    LoseGold { gold: u32 },
    ObjectGold { object_id: u32, amount: u32, x: i32, y: i32 },
    /// C# `S.ObjectEffect`（包号 124）：ObjectID + Effect + EffectType + DelayTime + Time。
    /// `Effect` 取 `SpellEffect`（服务端 `magic.rs::spell_effect`）；暴击、魔法盾升降、治疗等。
    ObjectEffect { object_id: u32, effect: u8, effect_type: u32, delay_time: u32, time: u32 },
    /// C# `S.ObjectProjectile`（包号 125）：Spell + Source + Destination。
    ObjectProjectile { spell: u8, source: u32, destination: u32 },
    /// C# `S.AddBuff`（包号 144）：内嵌 `ClientBuff`。
    AddBuff(ClientBuffView),
    /// C# `S.RemoveBuff`（包号 145）：Type + ObjectID。
    RemoveBuff { buff_type: u8, object_id: u32 },
    /// C# `S.PauseBuff`（包号 146）：Type + ObjectID + Paused。
    PauseBuff { buff_type: u8, object_id: u32, paused: bool },
    /// C# `S.ObjectSpell`（包号 149）：ObjectID + Location + Spell + Direction + Param。
    ObjectSpell { object_id: u32, x: i32, y: i32, spell: u8, direction: u8, param: bool },
    /// C# `S.MapEffect`（包号 141）：Location + SpellEffect + Value。
    /// 挖矿碎屑动画（`SpellEffect.Mine = 12`）与地图事件（`Rubble = 201` 等）共用。
    MapEffect { x: i32, y: i32, effect: u8, value: u8 },
    /// C# `S.SetConcentration`（包号 216）：ObjectID + Enabled + Interrupted。
    SetConcentration { object_id: u32, enabled: bool, interrupted: bool },
    /// C# `S.SetElemental`（包号 217）：ObjectID + Enabled + Casted + Value + ElementType + ExpLast。
    SetElemental {
        object_id: u32, enabled: bool, casted: bool,
        value: u32, element_type: u32, exp_last: u32,
    },
    /// C# `S.SpellToggle`（包号 138）：ObjectID + Spell + CanUse。
    SpellToggle { object_id: u32, spell: u8, can_use: bool },
    /// C# `S.UserDash`（包号 150）：Location + Direction（战士野蛮冲撞）。
    UserDash { x: i32, y: i32, direction: u8 },
    /// C# `S.ObjectDash`（包号 151）：ObjectID + Location + Direction。
    ObjectDash { object_id: u32, x: i32, y: i32, direction: u8 },
    /// C# `S.UserDashFail`（包号 152）：Location + Direction。
    UserDashFail { x: i32, y: i32, direction: u8 },
    /// C# `S.ObjectDashFail`（包号 153）：ObjectID + Location + Direction。
    ObjectDashFail { object_id: u32, x: i32, y: i32, direction: u8 },
    /// C# `S.UserBackStep`（包号 209）：Location + Direction。
    UserBackStep { x: i32, y: i32, direction: u8 },
    /// C# `S.ObjectBackStep`（包号 210）：ObjectID + Location + Direction + Distance。
    ObjectBackStep { object_id: u32, x: i32, y: i32, direction: u8, distance: i32 },
    /// C# `S.UserDashAttack`（包号 211）：Location + Direction（刺客瞬步）。
    UserDashAttack { x: i32, y: i32, direction: u8 },
    /// C# `S.ObjectDashAttack`（包号 212）：ObjectID + Location + Direction + Distance。
    ObjectDashAttack { object_id: u32, x: i32, y: i32, direction: u8, distance: i32 },
    /// C# `S.RemoveDelayedExplosion`（包号 218）：ObjectID。
    RemoveDelayedExplosion { object_id: u32 },
    /// C# `S.SetBindingShot`（包号 222）：ObjectID + Enabled + Value(i64)。
    SetBindingShot { object_id: u32, enabled: bool, value: i64 },
    // ---- 社交状态推送 ----
    SwitchGroup { allow: bool },
    DeleteGroup,
    DeleteMember { name: String },
    GroupInvite { name: String },
    AddMember { name: String },
    FriendUpdate { friends: Vec<FriendView> },
    LoverUpdate { name: String, date: i64, map_name: String, married_days: i16 },
    MentorUpdate { name: String, level: u16, online: bool, mentee_exp: i64 },
    // ---- 大地图 / 行会 ----
    NewMapInfo { map_index: i32, info: MapRecordView },
    WorldMapSetupInfo { setup: WorldMapSetupView, teleport_to_npc_cost: i32 },
    SearchMapResult { map_index: i32, npc_index: u32 },
    GuildNameRequest,
    /// 宣战输入框（C# `S.GuildRequestWar`，包号 175）：客户端弹出行会名输入框。
    GuildRequestWar,
    GuildNoticeChange { notice: Vec<String> },
    GuildMemberChange { name: String, rank_index: u8, status: u8, ranks: Vec<GuildRankView> },
    GuildStatus(GuildStatusView),
    // ---- 婚姻 / 师徒邀请 ----
    MarriageRequest { name: String },
    DivorceRequest { name: String },
    MentorRequest { name: String, level: u16 },
    // ---- 邮件 ----
    ReceiveMail { mails: Vec<MailView> },
    MailSendRequest,
    MailSent { result: u8 },
    ParcelCollected { result: u8 },
    MailCost { cost: u32 },
    // ---- 玩家交易 ----
    DepositTradeItem { from: i32, to: i32, success: bool },
    RetrieveTradeItem { from: i32, to: i32, success: bool },
    TradeRequest { name: String },
    TradeAccept { name: String },
    TradeGold { amount: u32 },
    /// 对方交易栏 10 格的当前内容（`None` 表示空格）。
    TradeItem { trade_items: Vec<Option<UserItemView>> },
    TradeConfirm,
    TradeCancel { unlock: bool },
    // ---- 商店 / 出售 / 修理 / 成长 / 耐久 ----
    /// C# `S.NPCGoods`：{列表, 价格系数, 面板类型, 是否隐藏附加属性}。
    NpcGoods {
        items: Vec<UserItemView>,
        rate: f32,
        panel_type: u8,
        hide_added_stats: bool,
    },
    /// C# `S.NPCPearlGoods`（243）：{列表, 价格系数, 面板类型}，无 HideAddedStats 字段。
    NpcPearlGoods {
        items: Vec<UserItemView>,
        rate: f32,
        panel_type: u8,
    },
    /// C# `S.UpdateIntelligentCreatureList`（241）：宠物列表（本服务端为空）+ 珍珠余额。
    UpdateIntelligentCreatureList { pearl_count: i32 },
    NpcSell,
    NpcRepair { rate: f32 },
    NpcSRepair { rate: f32 },
    SellItem { unique_id: u64, count: u16, success: bool },
    RepairItem { unique_id: u64 },
    ItemRepaired { unique_id: u64, max_dura: u16, current_dura: u16 },
    MagicLeveled { object_id: u32, spell: u8, level: u8, experience: u16 },
    LevelChanged { level: u16, experience: i64, max_experience: i64 },
    ObjectLeveled { object_id: u32 },
    DuraChanged { unique_id: u64, current_dura: u16 },
    GainedGold { gold: u32 },
    // ---- PK 与复活（字段与 C# 同名包一致）----
    ChangeAMode { mode: u8 },
    ChangePMode { mode: u8 },
    ColourChanged { name_colour: u32 },
    ObjectColourChanged { object_id: u32, name_colour: u32 },
    Revived,
    ObjectRevived { object_id: u32, effect: bool },
    /// C# `S.ObjectHidden`（147）：ObjectID + Hidden。
    ObjectHidden { object_id: u32, hidden: bool },
    /// C# `S.Poisoned`（96）：当前毒状态位掩码（仅发本人）。
    Poisoned { poison: u16 },
    /// C# `S.ObjectPoisoned`（97）：对象毒状态位掩码变化广播。
    ObjectPoisoned { object_id: u32, poison: u16 },
    /// C# `S.CancelReincarnation`（207，空负载）。
    CancelReincarnation,
    /// C# `S.RequestReincarnation`（208，空负载）。
    RequestReincarnation,
    /// C# `S.NPCRequestInput`（249）：请求玩家在 MirInputBox 输入信息。
    NpcRequestInput { npc_id: u32, page_name: String },
    /// [Rust 扩展] NPC 定义表（292）：供 `[NPC:idx]` 富链接显示名称与位置。
    NpcInfoList { npcs: Vec<NpcDataView> },
    /// C# `S.NPCStorage`（110，空负载）：通知客户端打开仓储面板。
    NpcStorage,
    /// C# `S.UserStorage`（130）：仓储槽位内容（`None` 表示空格）。
    UserStorage { items: Vec<Option<UserItemView>> },
    /// C# `S.StoreItem`（43）：存入结果。
    StoreItem { from: i32, to: i32, success: bool },
    /// C# `S.TakeBackItem`（42）：取回结果。
    TakeBackItem { from: i32, to: i32, success: bool },
}

pub struct PacketWriter {
    buf: Vec<u8>,
}

impl PacketWriter {
    pub fn new() -> Self {
        Self { buf: Vec::new() }
    }

    pub fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    pub fn bool(&mut self, v: bool) {
        self.u8(if v { 1 } else { 0 });
    }

    pub fn i16(&mut self, v: i16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn i32(&mut self, v: i32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn i64(&mut self, v: i64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn f32(&mut self, v: f32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn bytes(&mut self, v: &[u8]) {
        self.buf.extend_from_slice(v);
    }

    pub fn string(&mut self, value: &str) {
        let bytes = value.as_bytes();
        write_7bit_len(&mut self.buf, bytes.len());
        self.buf.extend_from_slice(bytes);
    }

    pub fn into_inner(self) -> Vec<u8> {
        self.buf
    }
}

impl Default for PacketWriter {
    fn default() -> Self {
        Self::new()
    }
}

fn write_7bit_len(out: &mut Vec<u8>, mut value: usize) {
    while value >= 0x80 {
        out.push((value as u8) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

pub struct PacketReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> PacketReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        if self.pos + n > self.data.len() {
            return Err(format!("封包体越界：需要 {} 字节，剩余 {}", n, self.data.len() - self.pos));
        }
        let slice = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(slice)
    }

    pub fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    pub fn bool(&mut self) -> Result<bool, String> {
        Ok(self.u8()? != 0)
    }

    pub fn i16(&mut self) -> Result<i16, String> {
        let b = self.take(2)?;
        Ok(i16::from_le_bytes([b[0], b[1]]))
    }

    pub fn u16(&mut self) -> Result<u16, String> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    pub fn i32(&mut self) -> Result<i32, String> {
        let b = self.take(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn u32(&mut self) -> Result<u32, String> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn i64(&mut self) -> Result<i64, String> {
        let b = self.take(8)?;
        Ok(i64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]))
    }

    pub fn u64(&mut self) -> Result<u64, String> {
        let b = self.take(8)?;
        Ok(u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]))
    }

    pub fn f32(&mut self) -> Result<f32, String> {
        let b = self.take(4)?;
        Ok(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn bytes(&mut self, n: usize) -> Result<Vec<u8>, String> {
        Ok(self.take(n)?.to_vec())
    }

    pub fn string(&mut self) -> Result<String, String> {
        let mut len = 0usize;
        let mut shift = 0;
        loop {
            let b = self.u8()?;
            len |= ((b & 0x7F) as usize) << shift;
            if b & 0x80 == 0 {
                break;
            }
            shift += 7;
            if shift > 35 {
                return Err("字符串长度字段非法".into());
            }
        }
        if len > self.data.len() - self.pos {
            return Err(format!("字符串长度 {} 超过剩余 {}", len, self.data.len() - self.pos));
        }
        let bytes = self.take(len)?;
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }

    pub fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }
}

fn framed(id: i16, body: Vec<u8>) -> Vec<u8> {
    let Some(len) = 4usize
        .checked_add(body.len())
        .filter(|len| *len <= u16::MAX as usize)
    else {
        // 保留 encode() 的旧签名（返回空 Vec）；需要感知失败的调用方应使用 try_encode()。
        // 这里记录日志，避免超长消息被静默丢弃而无从排查。
        eprintln!(
            "[protocol] 消息帧超出单帧上限：包 {id} 正文 {} 字节，单帧正文上限 {} 字节",
            body.len(),
            u16::MAX as usize - 4
        );
        return Vec::new();
    };
    let mut out = Vec::with_capacity(len);
    out.extend_from_slice(&(len as u16).to_le_bytes());
    out.extend_from_slice(&id.to_le_bytes());
    out.extend_from_slice(&body);
    out
}

/// 从累积缓冲中拆出完整帧；半包留在缓冲里，未知包 ID 直接跳过。
pub fn take_frames(buffer: &mut Vec<u8>) -> Result<Vec<(i16, Vec<u8>)>, String> {
    let mut frames = Vec::new();
    loop {
        if buffer.len() < 4 {
            break;
        }
        let len = u16::from_le_bytes([buffer[0], buffer[1]]) as usize;
        let id = i16::from_le_bytes([buffer[2], buffer[3]]);
        if len < 4 {
            return Err(format!("非法包长度 {len}"));
        }
        if buffer.len() < len {
            break;
        }
        frames.push((id, buffer[4..len].to_vec()));
        buffer.drain(..len);
    }
    Ok(frames)
}

pub fn decode_client(id: i16, body: &[u8]) -> Result<Option<ClientMessage>, String> {
    let mut r = PacketReader::new(body);
    let msg = match id {
        ids::c::CLIENT_VERSION => {
            let n = r.i32()?;
            if n < 0 || n as usize > r.remaining() {
                return Err("版本哈希长度非法".into());
            }
            ClientMessage::ClientVersion { hash: r.bytes(n as usize)? }
        }
        ids::c::DISCONNECT => ClientMessage::Disconnect,
        ids::c::KEEP_ALIVE => ClientMessage::KeepAlive { time: r.i64()? },
        ids::c::NEW_ACCOUNT => ClientMessage::NewAccount {
            account: r.string()?,
            password: r.string()?,
            birth_date: r.i64()?,
            user_name: r.string()?,
            secret_question: r.string()?,
            secret_answer: r.string()?,
            email: r.string()?,
        },
        ids::c::CHANGE_PASSWORD => ClientMessage::ChangePassword {
            account: r.string()?,
            current_password: r.string()?,
            new_password: r.string()?,
        },
        ids::c::LOGIN => ClientMessage::Login {
            account: r.string()?,
            password: r.string()?,
            nonce: r.string()?,
        },
        ids::c::NEW_CHARACTER => ClientMessage::NewCharacter {
            name: r.string()?,
            gender: r.u8()?,
            class_id: r.u8()?,
        },
        ids::c::DELETE_CHARACTER => ClientMessage::DeleteCharacter { index: r.i32()? },
        ids::c::START_GAME => ClientMessage::StartGame { index: r.i32()? },
        ids::c::LOGOUT => ClientMessage::Logout,
        ids::c::TURN => ClientMessage::Turn { direction: r.u8()? },
        ids::c::WALK => ClientMessage::Walk { direction: r.u8()? },
        ids::c::RUN => ClientMessage::Run { direction: r.u8()? },
        ids::c::CHAT => {
            let message = r.string()?;
            // LinkedItems 数量，Rust 客户端固定发 0。
            let _count = r.i32()?;
            ClientMessage::Chat { message }
        }
        ids::c::ACCEPT_REINCARNATION => ClientMessage::AcceptReincarnation,
        ids::c::CANCEL_REINCARNATION => ClientMessage::CancelReincarnation,
        ids::c::NPC_CONFIRM_INPUT => ClientMessage::NpcConfirmInput {
            npc_id: r.u32()?,
            page_name: r.string()?,
            value: r.string()?,
        },
        ids::c::STORE_ITEM => ClientMessage::StoreItem {
            from: r.i32()?,
            to: r.i32()?,
        },
        ids::c::TAKE_BACK_ITEM => ClientMessage::TakeBackItem {
            from: r.i32()?,
            to: r.i32()?,
        },
        ids::c::ATTACK => ClientMessage::Attack {
            direction: r.u8()?,
            spell: r.u8()?,
        },
        ids::c::SPELL_TOGGLE => ClientMessage::SpellToggle {
            spell: r.u8()?,
            state: r.u8()?,
        },
        ids::c::RANGE_ATTACK => ClientMessage::RangeAttack {
            direction: r.u8()?,
            x: r.i32()?,
            y: r.i32()?,
            target_id: r.u32()?,
            target_x: r.i32()?,
            target_y: r.i32()?,
        },
        ids::c::CALL_NPC => ClientMessage::CallNpc {
            object_id: r.u32()?,
            key: r.string()?,
        },
        // 纵切自定义 PickUp：带地面物品 object_id（原 C# PickUp 为空包）。
        ids::c::PICK_UP => ClientMessage::PickUp { object_id: r.u32()? },
        ids::c::USE_ITEM => ClientMessage::UseItem { unique_id: r.u64()? },
        ids::c::DROP_ITEM => ClientMessage::DropItem {
            unique_id: r.u64()?,
            count: r.u16()?,
        },
        ids::c::EQUIP_ITEM => ClientMessage::EquipItem {
            grid: r.u8()?,
            unique_id: r.u64()?,
            to: r.i32()?,
        },
        ids::c::REMOVE_ITEM => ClientMessage::RemoveItem {
            grid: r.u8()?,
            unique_id: r.u64()?,
            to: r.i32()?,
        },
        ids::c::MAGIC_KEY => ClientMessage::MagicKey {
            spell: r.u8()?,
            key: r.u8()?,
            old_key: r.u8()?,
        },
        ids::c::MAGIC => ClientMessage::Magic {
            object_id: r.u32()?,
            spell: r.u8()?,
            direction: r.u8()?,
            target_id: r.u32()?,
            x: r.i32()?,
            y: r.i32()?,
            spell_target_lock: r.bool()?,
        },
        ids::c::SWITCH_GROUP => ClientMessage::SwitchGroup { allow: r.bool()? },
        ids::c::ADD_MEMBER => ClientMessage::AddMember { name: r.string()? },
        ids::c::DEL_MEMBER => ClientMessage::DelMember { name: r.string()? },
        ids::c::GROUP_INVITE => ClientMessage::GroupInvite { accept: r.bool()? },
        ids::c::MARRIAGE_REQUEST => ClientMessage::MarriageRequest { name: r.string()? },
        ids::c::MARRIAGE_REPLY => ClientMessage::MarriageReply { accept: r.bool()? },
        ids::c::DIVORCE_REPLY => ClientMessage::DivorceReply { accept: r.bool()? },
        ids::c::MENTOR_REPLY => ClientMessage::MentorReply { accept: r.bool()? },
        ids::c::CHANGE_MARRIAGE => ClientMessage::ChangeMarriage,
        ids::c::DIVORCE_REQUEST => ClientMessage::DivorceRequest,
        ids::c::ADD_MENTOR => ClientMessage::AddMentor { name: r.string()? },
        ids::c::ALLOW_MENTOR => ClientMessage::AllowMentor,
        ids::c::CANCEL_MENTOR => ClientMessage::CancelMentor,
        ids::c::ADD_FRIEND => ClientMessage::AddFriend {
            name: r.string()?,
            blocked: r.bool()?,
        },
        ids::c::REMOVE_FRIEND => ClientMessage::RemoveFriend { index: r.i32()? },
        ids::c::REFRESH_FRIENDS => ClientMessage::RefreshFriends,
        ids::c::ADD_MEMO => ClientMessage::AddMemo {
            index: r.i32()?,
            memo: r.string()?,
        },
        ids::c::REQUEST_GAME_DATA => ClientMessage::RequestGameData { map_file: r.string()? },
        ids::c::REQUEST_MAP_INFO => ClientMessage::RequestMapInfo { map_index: r.i32()? },
        ids::c::SEARCH_MAP => ClientMessage::SearchMap { text: r.string()? },
        ids::c::REQUEST_GUILD_INFO => ClientMessage::RequestGuildInfo { kind: r.u8()? },
        ids::c::GUILD_NAME_RETURN => ClientMessage::GuildNameReturn { name: r.string()? },
        ids::c::GUILD_WAR_RETURN => ClientMessage::GuildWarReturn { name: r.string()? },
        ids::c::EDIT_GUILD_NOTICE => {
            let count = r.i32()?;
            if !(0..=256).contains(&count) {
                return Err("行会公告行数非法".into());
            }
            let mut notice = Vec::with_capacity(count as usize);
            for _ in 0..count {
                notice.push(r.string()?);
            }
            ClientMessage::EditGuildNotice { notice }
        }
        ids::c::TELEPORT_TO_NPC => ClientMessage::TeleportToNpc { object_id: r.u32()? },
        ids::c::TELEPORT_TO => ClientMessage::TeleportTo { x: r.i32()?, y: r.i32()? },
        ids::c::SEND_MAIL => {
            let name = r.string()?;
            let message = r.string()?;
            let gold = r.u32()?;
            let mut items_idx = Vec::with_capacity(5);
            for _ in 0..5 { items_idx.push(r.u64()?); }
            ClientMessage::SendMail { name, message, gold, items_idx, stamped: r.bool()? }
        }
        ids::c::READ_MAIL => ClientMessage::ReadMail { mail_id: r.u64()? },
        ids::c::COLLECT_PARCEL => ClientMessage::CollectParcel { mail_id: r.u64()? },
        ids::c::DELETE_MAIL => ClientMessage::DeleteMail { mail_id: r.u64()? },
        ids::c::LOCK_MAIL => ClientMessage::LockMail { mail_id: r.u64()?, lock: r.bool()? },
        ids::c::MAIL_COST => {
            let gold = r.u32()?;
            let mut items_idx = Vec::with_capacity(5);
            for _ in 0..5 { items_idx.push(r.u64()?); }
            ClientMessage::MailCost { gold, items_idx, stamped: r.bool()? }
        }
        ids::c::DEPOSIT_TRADE_ITEM => ClientMessage::DepositTradeItem {
            from: r.i32()?,
            to: r.i32()?,
        },
        ids::c::RETRIEVE_TRADE_ITEM => ClientMessage::RetrieveTradeItem {
            from: r.i32()?,
            to: r.i32()?,
        },
        ids::c::CHANGE_TRADE => ClientMessage::ChangeTrade { allow: r.bool()? },
        ids::c::TRADE_REQUEST => ClientMessage::TradeRequest,
        ids::c::TRADE_REPLY => ClientMessage::TradeReply { accept: r.bool()? },
        ids::c::TRADE_GOLD => ClientMessage::TradeGold { amount: r.u32()? },
        ids::c::TRADE_CONFIRM => ClientMessage::TradeConfirm { locked: r.bool()? },
        ids::c::TRADE_CANCEL => ClientMessage::TradeCancel,
        ids::c::BUY_ITEM => ClientMessage::BuyItem {
            item_index: r.u64()?,
            count: r.u16()?,
            panel_type: r.u8()?,
        },
        ids::c::SELL_ITEM => ClientMessage::SellItem {
            unique_id: r.u64()?,
            count: r.u16()?,
        },
        ids::c::REPAIR_ITEM => ClientMessage::RepairItem { unique_id: r.u64()? },
        ids::c::S_REPAIR_ITEM => ClientMessage::SRepairItem { unique_id: r.u64()? },
        ids::c::BUY_ITEM_BACK => ClientMessage::BuyItemBack {
            unique_id: r.u64()?,
            count: r.u16()?,
        },
        ids::c::MOVE_ITEM => ClientMessage::MoveItem {
            grid: r.u8()?,
            from: r.i32()?,
            to: r.i32()?,
        },
        ids::c::MERGE_ITEM => ClientMessage::MergeItem {
            grid_from: r.u8()?,
            grid_to: r.u8()?,
            id_from: r.u64()?,
            id_to: r.u64()?,
        },
        ids::c::SPLIT_ITEM => ClientMessage::SplitItem {
            grid: r.u8()?,
            unique_id: r.u64()?,
            count: r.u16()?,
        },
        ids::c::SORT_INVENTORY => ClientMessage::SortInventory,
        ids::c::REFRESH_INVENTORY => ClientMessage::RefreshInventory,
        ids::c::CHANGE_A_MODE => ClientMessage::ChangeAMode { mode: r.u8()? },
        ids::c::CHANGE_P_MODE => ClientMessage::ChangePMode { mode: r.u8()? },
        ids::c::TOWN_REVIVE => ClientMessage::TownRevive,
        _ => return Ok(None),
    };
    Ok(Some(msg))
}

pub fn decode_server(id: i16, body: &[u8]) -> Result<Option<ServerMessage>, String> {
    let mut r = PacketReader::new(body);
    let msg = match id {
        ids::s::CONNECTED => ServerMessage::Connected { nonce: r.string()? },
        ids::s::CLIENT_VERSION => ServerMessage::ClientVersion { result: r.u8()? },
        ids::s::DISCONNECT => ServerMessage::Disconnect { reason: r.u8()? },
        ids::s::KEEP_ALIVE => ServerMessage::KeepAlive { time: r.i64()? },
        ids::s::LOGIN => ServerMessage::Login { result: r.u8()? },
        ids::s::NEW_ACCOUNT => ServerMessage::NewAccount { result: r.u8()? },
        ids::s::CHANGE_PASSWORD => ServerMessage::ChangePassword { result: r.u8()? },
        ids::s::LOGIN_SUCCESS => {
            let count = r.i32()?;
            if !(0..=512).contains(&count) {
                return Err("角色数量非法".into());
            }
            let mut characters = Vec::with_capacity(count as usize);
            for _ in 0..count {
                characters.push(SelectInfo::decode(&mut r)?);
            }
            ServerMessage::LoginSuccess { characters }
        }
        ids::s::NEW_CHARACTER => ServerMessage::NewCharacter { result: r.u8()? },
        ids::s::NEW_CHARACTER_SUCCESS => ServerMessage::NewCharacterSuccess {
            info: SelectInfo::decode(&mut r)?,
        },
        ids::s::DELETE_CHARACTER => ServerMessage::DeleteCharacter { result: r.u8()? },
        ids::s::DELETE_CHARACTER_SUCCESS => ServerMessage::DeleteCharacterSuccess { index: r.i32()? },
        ids::s::START_GAME => ServerMessage::StartGame {
            result: r.u8()?,
            resolution: r.i32()?,
            assist: r.bool()?,
        },
        ids::s::MAP_INFORMATION => {
            let map_index = r.i32()?;
            let file_name = r.string()?;
            let title = r.string()?;
            let mini_map = r.u16()?;
            let big_map = r.u16()?;
            let light = r.u8()?;
            let flags = r.u8()?;
            ServerMessage::MapInformation(MapInfoPacket {
                map_index,
                file_name,
                title,
                mini_map,
                big_map,
                light,
                lightning: flags & 0x01 != 0,
                fire: flags & 0x02 != 0,
                dark_light: r.u8()?,
                music: r.u16()?,
                weather: r.u16()?,
            })
        }
        ids::s::USER_INFORMATION => {
            let object_id = r.u32()?;
            let real_id = r.u32()?;
            let name = r.string()?;
            let _guild = r.string()?;
            let _rank = r.string()?;
            let _colour = r.i32()?;
            let class_id = r.u8()?;
            let gender = r.u8()?;
            let level = r.u16()?;
            let x = r.i32()?;
            let y = r.i32()?;
            let direction = r.u8()?;
            let hair = r.u8()?;
            let hp = r.i32()?;
            let mp = r.i32()?;
            let experience = r.i64()?;
            let max_experience = r.i64()?;
            // 后续字段（技能/物品等）由 Rust 客户端按需跳过；服务器固定发空表。
            ServerMessage::UserInformation(UserInfoPacket {
                object_id,
                real_id,
                name,
                class_id,
                gender,
                level,
                x,
                y,
                direction,
                hair,
                hp,
                mp,
                experience,
                max_experience,
                gold: 0,
                credit: 0,
            })
        }
        ids::s::USER_LOCATION => ServerMessage::UserLocation {
            x: r.i32()?,
            y: r.i32()?,
            direction: r.u8()?,
        },
        ids::s::OBJECT_PLAYER => {
            let object_id = r.u32()?;
            let name = r.string()?;
            let _guild = r.string()?;
            let _rank = r.string()?;
            let _colour = r.i32()?;
            let class_id = r.u8()?;
            let gender = r.u8()?;
            let level = r.u16()?;
            let x = r.i32()?;
            let y = r.i32()?;
            let direction = r.u8()?;
            let hair = r.u8()?;
            let _light = r.u8()?;
            let weapon = r.i16()?;
            let weapon_effect = r.i16()?;
            let armour = r.i16()?;
            let _poison = r.u16()?;
            let _dead = r.bool()?;
            let _hidden = r.bool()?;
            let _effect = r.u8()?;
            let wing_effect = r.u8()?;
            let _extra = r.bool()?;
            let _mount_type = r.i16()?;
            let _riding_mount = r.bool()?;
            let _fishing = r.bool()?;
            let _transform_type = r.i16()?;
            let _orb_effect = r.u32()?;
            let _orb_lvl = r.u32()?;
            let _orb_max = r.u32()?;
            let buff_count = r.i32()?.max(0);
            for _ in 0..buff_count.min(64) { let _ = r.u8()?; }
            let _level_effects = r.u16()?;
            ServerMessage::ObjectPlayer(ObjectPlayerPacket {
                object_id,
                name,
                class_id,
                gender,
                level,
                x,
                y,
                direction,
                hair,
                weapon,
                weapon_effect,
                armour,
                wing_effect,
            })
        }
        ids::s::OBJECT_REMOVE => ServerMessage::ObjectRemove { object_id: r.u32()? },
        ids::s::OBJECT_TURN => ServerMessage::ObjectTurn {
            object_id: r.u32()?,
            direction: r.u8()?,
        },
        ids::s::OBJECT_WALK => ServerMessage::ObjectWalk {
            object_id: r.u32()?,
            x: r.i32()?,
            y: r.i32()?,
            direction: r.u8()?,
        },
        ids::s::OBJECT_RUN => ServerMessage::ObjectRun {
            object_id: r.u32()?,
            x: r.i32()?,
            y: r.i32()?,
            direction: r.u8()?,
        },
        ids::s::CHAT => ServerMessage::Chat {
            message: r.string()?,
            chat_type: r.u8()?,
        },
        ids::s::OBJECT_MONSTER => ServerMessage::ObjectMonster(ObjectMonsterPacket {
            object_id: r.u32()?,
            name: r.string()?,
            name_colour: r.i32()?,
            x: r.i32()?,
            y: r.i32()?,
            image: r.u16()?,
            direction: r.u8()?,
            effect: r.u8()?,
            ai: r.u8()?,
            light: r.u8()?,
            dead: r.bool()?,
            skeleton: r.bool()?,
            poison: r.u16()?,
            hidden: r.bool()?,
            shock_time: r.i64()?,
            binding_shot_center: r.bool()?,
            extra: r.bool()?,
            extra_byte: r.u8()?,
            master_id: r.u32()?,
            rarity: r.u8()?,
            buffs: {
                let count = r.i32()?;
                if !(0..=64).contains(&count) {
                    return Err("怪物 Buff 数量非法".into());
                }
                let mut buffs = Vec::with_capacity(count as usize);
                for _ in 0..count {
                    buffs.push(r.u8()?);
                }
                buffs
            },
            hp: r.i32()?,
            max_hp: r.i32()?,
        }),
        ids::s::OBJECT_NPC => {
            let object_id = r.u32()?;
            let name = r.string()?;
            let name_colour = r.i32()?;
            let image = r.u16()?;
            let colour = r.i32()?;
            let x = r.i32()?;
            let y = r.i32()?;
            let direction = r.u8()?;
            let count = r.i32()?;
            if !(0..=128).contains(&count) {
                return Err("NPC 任务数量非法".into());
            }
            let mut quest_ids = Vec::with_capacity(count as usize);
            for _ in 0..count {
                quest_ids.push(r.i32()?);
            }
            ServerMessage::ObjectNpc(ObjectNpcPacket {
                object_id, name, name_colour, image, colour, x, y, direction, quest_ids,
            })
        }
        ids::s::OBJECT_ATTACK => ServerMessage::ObjectAttack {
            object_id: r.u32()?, x: r.i32()?, y: r.i32()?, direction: r.u8()?,
            spell: r.u8()?, level: r.u8()?, kind: r.u8()?,
        },
        ids::s::OBJECT_RANGE_ATTACK => ServerMessage::ObjectRangeAttack {
            object_id: r.u32()?, x: r.i32()?, y: r.i32()?, direction: r.u8()?,
            target_id: r.u32()?, target_x: r.i32()?, target_y: r.i32()?, spell: r.u8()?,
        },
        ids::s::STRUCK => ServerMessage::Struck { attacker_id: r.u32()? },
        ids::s::OBJECT_STRUCK => ServerMessage::ObjectStruck {
            object_id: r.u32()?, attacker_id: r.u32()?, x: r.i32()?, y: r.i32()?, direction: r.u8()?,
        },
        ids::s::DAMAGE_INDICATOR => ServerMessage::DamageIndicator {
            damage: r.i32()?, kind: r.u8()?, object_id: r.u32()?,
        },
        ids::s::HEALTH_CHANGED => ServerMessage::HealthChanged { hp: r.i32()?, mp: r.i32()? },
        ids::s::OBJECT_HEALTH => ServerMessage::ObjectHealth {
            object_id: r.u32()?, percent: r.u8()?, expire: r.u8()?,
        },
        ids::s::PLAY_SOUND => ServerMessage::PlaySound { sound: r.i32()? },
        ids::s::GAME_DATA => {
            let kind = r.u8()?;
            let chunk = r.u16()?;
            let chunks = r.u16()?;
            let mcount = r.i32()?;
            if !(0..=1024).contains(&mcount) { return Err("怪物数据批次过大".into()); }
            let mut monsters = Vec::with_capacity(mcount as usize);
            for _ in 0..mcount { monsters.push(MonsterDataView::decode(&mut r)?); }
            let icount = r.i32()?;
            if !(0..=1024).contains(&icount) { return Err("物品数据批次过大".into()); }
            let mut items = Vec::with_capacity(icount as usize);
            for _ in 0..icount { items.push(ItemDataView::decode(&mut r)?); }
            let scount = r.i32()?;
            if !(0..=1024).contains(&scount) { return Err("刷怪点批次过大".into()); }
            let mut spawns = Vec::with_capacity(scount as usize);
            for _ in 0..scount { spawns.push(SpawnPointView::decode(&mut r)?); }
            ServerMessage::GameData(GameData { kind, chunk, chunks, monsters, items, spawns })
        }
        ids::s::DEATH => ServerMessage::Death {
            x: r.i32()?, y: r.i32()?, direction: r.u8()?,
        },
        ids::s::OBJECT_DIED => ServerMessage::ObjectDied {
            object_id: r.u32()?, x: r.i32()?, y: r.i32()?, direction: r.u8()?, kind: r.u8()?,
        },
        ids::s::GAIN_EXPERIENCE => ServerMessage::GainExperience { amount: r.u32()? },
        ids::s::NPC_RESPONSE => {
            let count = r.i32()?;
            if !(0..=64).contains(&count) {
                return Err("NPC 对话行数非法".into());
            }
            let mut lines = Vec::with_capacity(count as usize);
            for _ in 0..count {
                lines.push(r.string()?);
            }
            ServerMessage::NpcResponse { lines }
        }
        ids::s::MAP_CHANGED => {
            let map_index = r.i32()?;
            let file_name = r.string()?;
            let title = r.string()?;
            let mini_map = r.u16()?;
            let big_map = r.u16()?;
            let light = r.u8()?;
            let flags = r.u8()?;
            let info = MapInfoPacket {
                map_index,
                file_name,
                title,
                mini_map,
                big_map,
                light,
                lightning: flags & 0x01 != 0,
                fire: flags & 0x02 != 0,
                dark_light: r.u8()?,
                music: r.u16()?,
                weather: r.u16()?,
            };
            ServerMessage::MapChanged {
                info,
                x: r.i32()?,
                y: r.i32()?,
                direction: r.u8()?,
            }
        }
        ids::s::NEW_ITEM_INFO => ServerMessage::NewItemInfo(ItemInfoView {
            item_index: r.i32()?,
            name: r.string()?,
            image: r.u16()?,
            kind: r.u8()?,
        }),
        ids::s::OBJECT_ITEM => ServerMessage::ObjectItem(ObjectItemPacket {
            object_id: r.u32()?,
            name: r.string()?,
            name_colour: r.i32()?,
            x: r.i32()?,
            y: r.i32()?,
            image: r.u16()?,
            grade: r.u8()?,
            from_monster: r.bool()?,
        }),
        ids::s::GAINED_ITEM => ServerMessage::GainedItem(UserItemView::decode(&mut r)?),
        ids::s::EQUIPPED_ITEM => ServerMessage::EquippedItem {
            slot: r.u8()?,
            item: UserItemView::decode(&mut r)?,
        },
        ids::s::PLAYER_UPDATE => ServerMessage::PlayerUpdate {
            object_id: r.u32()?,
            weapon: r.i16()?,
            weapon_effect: r.i16()?,
            armour: r.i16()?,
            wing_effect: r.u8()?,
        },
        ids::s::DELETE_ITEM => ServerMessage::DeleteItem {
            unique_id: r.u64()?,
            count: r.u16()?,
        },
        ids::s::USE_ITEM => ServerMessage::UseItem {
            unique_id: r.u64()?,
            success: r.bool()?,
            grid: r.u8()?,
        },
        ids::s::NEW_MAGIC => ServerMessage::NewMagic(ClientMagicView::decode(&mut r)?),
        ids::s::REMOVE_MAGIC => ServerMessage::RemoveMagic { place_id: r.i32()? },
        ids::s::EQUIP_ITEM => ServerMessage::EquipItem {
            grid: r.u8()?,
            unique_id: r.u64()?,
            to: r.i32()?,
            success: r.bool()?,
        },
        ids::s::REMOVE_ITEM => ServerMessage::RemoveItem {
            grid: r.u8()?,
            unique_id: r.u64()?,
            to: r.i32()?,
            success: r.bool()?,
        },
        ids::s::REFRESH_ITEM => ServerMessage::RefreshItem {
            item: decode_csharp_user_item(&mut r)?,
            slots_len: 0,
        },
        ids::s::MAGIC => {
            let spell = r.u8()?;
            let target_id = r.u32()?;
            let x = r.i32()?;
            let y = r.i32()?;
            let cast = r.bool()?;
            let level = r.u8()?;
            let count = r.i32()?;
            if !(0..=256).contains(&count) {
                return Err("技能副目标数量非法".into());
            }
            let mut secondary_target_ids = Vec::with_capacity(count as usize);
            for _ in 0..count {
                secondary_target_ids.push(r.u32()?);
            }
            ServerMessage::Magic { spell, target_id, x, y, cast, level, secondary_target_ids }
        }
        ids::s::MAGIC_DELAY => ServerMessage::MagicDelay {
            object_id: r.u32()?,
            spell: r.u8()?,
            delay: r.i64()?,
        },
        ids::s::MAGIC_CAST => ServerMessage::MagicCast { spell: r.u8()? },
        ids::s::OBJECT_MAGIC => {
            let object_id = r.u32()?;
            let x = r.i32()?;
            let y = r.i32()?;
            let direction = r.u8()?;
            let spell = r.u8()?;
            let target_id = r.u32()?;
            let target_x = r.i32()?;
            let target_y = r.i32()?;
            let cast = r.bool()?;
            let level = r.u8()?;
            let self_broadcast = r.bool()?;
            let count = r.i32()?;
            if !(0..=256).contains(&count) {
                return Err("技能副目标数量非法".into());
            }
            let mut secondary_target_ids = Vec::with_capacity(count as usize);
            for _ in 0..count {
                secondary_target_ids.push(r.u32()?);
            }
            ServerMessage::ObjectMagic {
                object_id, x, y, direction, spell, target_id, target_x, target_y,
                cast, level, self_broadcast, secondary_target_ids,
            }
        }
        ids::s::CHARACTER_STATS => ServerMessage::CharacterStats(CharacterStatsView::decode(&mut r)?),
        ids::s::GAIN_GOLD => ServerMessage::GainGold {
            amount: r.u32()?, total: r.u32()?,
        },
        ids::s::OBJECT_GOLD => ServerMessage::ObjectGold {
            object_id: r.u32()?, amount: r.u32()?, x: r.i32()?, y: r.i32()?,
        },
        ids::s::OBJECT_EFFECT => ServerMessage::ObjectEffect {
            object_id: r.u32()?,
            effect: r.u8()?,
            effect_type: r.u32()?,
            delay_time: r.u32()?,
            time: r.u32()?,
        },
        ids::s::OBJECT_PROJECTILE => ServerMessage::ObjectProjectile {
            spell: r.u8()?,
            source: r.u32()?,
            destination: r.u32()?,
        },
        ids::s::ADD_BUFF => ServerMessage::AddBuff(ClientBuffView::decode_body(&mut r)?),
        ids::s::REMOVE_BUFF => ServerMessage::RemoveBuff {
            buff_type: r.u8()?,
            object_id: r.u32()?,
        },
        ids::s::PAUSE_BUFF => ServerMessage::PauseBuff {
            buff_type: r.u8()?,
            object_id: r.u32()?,
            paused: r.bool()?,
        },
        ids::s::OBJECT_SPELL => ServerMessage::ObjectSpell {
            object_id: r.u32()?,
            x: r.i32()?,
            y: r.i32()?,
            spell: r.u8()?,
            direction: r.u8()?,
            param: r.bool()?,
        },
        ids::s::MAP_EFFECT => ServerMessage::MapEffect {
            x: r.i32()?,
            y: r.i32()?,
            effect: r.u8()?,
            value: r.u8()?,
        },
        ids::s::SET_CONCENTRATION => ServerMessage::SetConcentration {
            object_id: r.u32()?,
            enabled: r.bool()?,
            interrupted: r.bool()?,
        },
        ids::s::SET_ELEMENTAL => ServerMessage::SetElemental {
            object_id: r.u32()?,
            enabled: r.bool()?,
            casted: r.bool()?,
            value: r.u32()?,
            element_type: r.u32()?,
            exp_last: r.u32()?,
        },
        ids::s::SPELL_TOGGLE => ServerMessage::SpellToggle {
            object_id: r.u32()?,
            spell: r.u8()?,
            can_use: r.bool()?,
        },
        ids::s::USER_DASH => ServerMessage::UserDash {
            x: r.i32()?, y: r.i32()?, direction: r.u8()?,
        },
        ids::s::OBJECT_DASH => ServerMessage::ObjectDash {
            object_id: r.u32()?, x: r.i32()?, y: r.i32()?, direction: r.u8()?,
        },
        ids::s::USER_DASH_FAIL => ServerMessage::UserDashFail {
            x: r.i32()?, y: r.i32()?, direction: r.u8()?,
        },
        ids::s::OBJECT_DASH_FAIL => ServerMessage::ObjectDashFail {
            object_id: r.u32()?, x: r.i32()?, y: r.i32()?, direction: r.u8()?,
        },
        ids::s::USER_BACK_STEP => ServerMessage::UserBackStep {
            x: r.i32()?, y: r.i32()?, direction: r.u8()?,
        },
        ids::s::OBJECT_BACK_STEP => ServerMessage::ObjectBackStep {
            object_id: r.u32()?, x: r.i32()?, y: r.i32()?, direction: r.u8()?,
            distance: r.i32()?,
        },
        ids::s::USER_DASH_ATTACK => ServerMessage::UserDashAttack {
            x: r.i32()?, y: r.i32()?, direction: r.u8()?,
        },
        ids::s::OBJECT_DASH_ATTACK => ServerMessage::ObjectDashAttack {
            object_id: r.u32()?, x: r.i32()?, y: r.i32()?, direction: r.u8()?,
            distance: r.i32()?,
        },
        ids::s::REMOVE_DELAYED_EXPLOSION => ServerMessage::RemoveDelayedExplosion {
            object_id: r.u32()?,
        },
        ids::s::SET_BINDING_SHOT => ServerMessage::SetBindingShot {
            object_id: r.u32()?,
            enabled: r.bool()?,
            value: r.i64()?,
        },
        ids::s::OBJECT_HIDDEN => ServerMessage::ObjectHidden {
            object_id: r.u32()?,
            hidden: r.bool()?,
        },
        ids::s::CANCEL_REINCARNATION => ServerMessage::CancelReincarnation,
        ids::s::REQUEST_REINCARNATION => ServerMessage::RequestReincarnation,
        ids::s::POISONED => ServerMessage::Poisoned { poison: r.u16()? },
        ids::s::OBJECT_POISONED => ServerMessage::ObjectPoisoned {
            object_id: r.u32()?,
            poison: r.u16()?,
        },
        ids::s::NPC_REQUEST_INPUT => ServerMessage::NpcRequestInput {
            npc_id: r.u32()?,
            page_name: r.string()?,
        },
        ids::s::NPC_INFO_LIST => {
            let count = r.i32()?;
            if !(0..=4096).contains(&count) { return Err("NPC 定义数量非法".into()); }
            let mut npcs = Vec::with_capacity(count as usize);
            for _ in 0..count { npcs.push(NpcDataView::decode(&mut r)?); }
            ServerMessage::NpcInfoList { npcs }
        }
        ids::s::SWITCH_GROUP => ServerMessage::SwitchGroup { allow: r.bool()? },
        ids::s::DELETE_GROUP => ServerMessage::DeleteGroup,
        ids::s::DELETE_MEMBER => ServerMessage::DeleteMember { name: r.string()? },
        ids::s::ADD_MEMBER => ServerMessage::AddMember { name: r.string()? },
        ids::s::GROUP_INVITE => ServerMessage::GroupInvite { name: r.string()? },
        ids::s::FRIEND_UPDATE => {
            let count = r.i32()?;
            if !(0..=512).contains(&count) {
                return Err("好友数量非法".into());
            }
            let mut friends = Vec::with_capacity(count as usize);
            for _ in 0..count {
                friends.push(FriendView::decode(&mut r)?);
            }
            ServerMessage::FriendUpdate { friends }
        }
        ids::s::LOVER_UPDATE => ServerMessage::LoverUpdate {
            name: r.string()?,
            date: r.i64()?,
            map_name: r.string()?,
            married_days: r.i16()?,
        },
        ids::s::MENTOR_UPDATE => ServerMessage::MentorUpdate {
            name: r.string()?,
            level: r.u16()?,
            online: r.bool()?,
            mentee_exp: r.i64()?,
        },
        ids::s::NEW_MAP_INFO => ServerMessage::NewMapInfo {
            map_index: r.i32()?,
            info: MapRecordView::decode(&mut r)?,
        },
        ids::s::WORLD_MAP_SETUP => ServerMessage::WorldMapSetupInfo {
            setup: WorldMapSetupView::decode(&mut r)?,
            teleport_to_npc_cost: r.i32()?,
        },
        ids::s::SEARCH_MAP_RESULT => ServerMessage::SearchMapResult {
            map_index: r.i32()?,
            npc_index: r.u32()?,
        },
        ids::s::GUILD_NAME_REQUEST => ServerMessage::GuildNameRequest,
        ids::s::GUILD_REQUEST_WAR => ServerMessage::GuildRequestWar,
        ids::s::GUILD_NOTICE_CHANGE => {
            let count = r.i32()?;
            if !(0..=256).contains(&count) {
                return Err("行会公告行数非法".into());
            }
            let mut notice = Vec::with_capacity(count as usize);
            for _ in 0..count {
                notice.push(r.string()?);
            }
            ServerMessage::GuildNoticeChange { notice }
        }
        ids::s::GUILD_MEMBER_CHANGE => {
            let name = r.string()?;
            let rank_index = r.u8()?;
            let status = r.u8()?;
            let mut ranks = Vec::new();
            if status > 5 {
                let count = r.i32()?;
                if !(0..=64).contains(&count) {
                    return Err("行会职位数量非法".into());
                }
                for _ in 0..count {
                    ranks.push(GuildRankView::decode(&mut r)?);
                }
            }
            ServerMessage::GuildMemberChange { name, rank_index, status, ranks }
        }
        ids::s::GUILD_STATUS => ServerMessage::GuildStatus(GuildStatusView::decode(&mut r)?),
        ids::s::MARRIAGE_REQUEST => ServerMessage::MarriageRequest { name: r.string()? },
        ids::s::DIVORCE_REQUEST => ServerMessage::DivorceRequest { name: r.string()? },
        ids::s::MENTOR_REQUEST => ServerMessage::MentorRequest {
            name: r.string()?,
            level: r.u16()?,
        },
        ids::s::RECEIVE_MAIL => {
            let count = r.i32()?;
            if !(0..=256).contains(&count) {
                return Err("邮件数量非法".into());
            }
            let mut mails = Vec::with_capacity(count as usize);
            for _ in 0..count { mails.push(MailView::decode(&mut r)?); }
            ServerMessage::ReceiveMail { mails }
        }
        ids::s::MAIL_SEND_REQUEST => ServerMessage::MailSendRequest,
        ids::s::MAIL_SENT => ServerMessage::MailSent { result: r.u8()? },
        ids::s::PARCEL_COLLECTED => ServerMessage::ParcelCollected { result: r.u8()? },
        ids::s::MAIL_COST => ServerMessage::MailCost { cost: r.u32()? },
        ids::s::LOSE_GOLD => ServerMessage::LoseGold { gold: r.u32()? },
        ids::s::DEPOSIT_TRADE_ITEM => ServerMessage::DepositTradeItem {
            from: r.i32()?,
            to: r.i32()?,
            success: r.bool()?,
        },
        ids::s::RETRIEVE_TRADE_ITEM => ServerMessage::RetrieveTradeItem {
            from: r.i32()?,
            to: r.i32()?,
            success: r.bool()?,
        },
        ids::s::TRADE_REQUEST => ServerMessage::TradeRequest { name: r.string()? },
        ids::s::TRADE_ACCEPT => ServerMessage::TradeAccept { name: r.string()? },
        ids::s::TRADE_GOLD => ServerMessage::TradeGold { amount: r.u32()? },
        ids::s::TRADE_ITEM => {
            let count = r.i32()?;
            if !(0..=16).contains(&count) {
                return Err("交易物品数量非法".into());
            }
            let mut trade_items = Vec::with_capacity(count as usize);
            for _ in 0..count {
                if r.bool()? {
                    trade_items.push(Some(UserItemView::decode(&mut r)?));
                } else {
                    trade_items.push(None);
                }
            }
            ServerMessage::TradeItem { trade_items }
        }
        ids::s::TRADE_CONFIRM => ServerMessage::TradeConfirm,
        ids::s::TRADE_CANCEL => ServerMessage::TradeCancel { unlock: r.bool()? },
        ids::s::GAINED_GOLD => ServerMessage::GainedGold { gold: r.u32()? },
        ids::s::DURA_CHANGED => ServerMessage::DuraChanged {
            unique_id: r.u64()?,
            current_dura: r.u16()?,
        },
        ids::s::LEVEL_CHANGED => ServerMessage::LevelChanged {
            level: r.u16()?,
            experience: r.i64()?,
            max_experience: r.i64()?,
        },
        ids::s::OBJECT_LEVELED => ServerMessage::ObjectLeveled { object_id: r.u32()? },
        ids::s::NPC_GOODS => {
            let count = r.i32()?;
            if !(0..=256).contains(&count) {
                return Err("NPC 商品数量非法".into());
            }
            let mut items = Vec::with_capacity(count as usize);
            for _ in 0..count {
                items.push(UserItemView::decode(&mut r)?);
            }
            ServerMessage::NpcGoods {
                items,
                rate: r.f32()?,
                panel_type: r.u8()?,
                hide_added_stats: r.bool()?,
            }
        }
        ids::s::NPC_PEARL_GOODS => {
            let count = r.i32()?;
            if !(0..=256).contains(&count) {
                return Err("珍珠商店商品数量非法".into());
            }
            let mut items = Vec::with_capacity(count as usize);
            for _ in 0..count {
                items.push(UserItemView::decode(&mut r)?);
            }
            ServerMessage::NpcPearlGoods {
                items,
                rate: r.f32()?,
                panel_type: r.u8()?,
            }
        }
        ids::s::UPDATE_INTELLIGENT_CREATURE_LIST => {
            let count = r.i32()?;
            if !(0..=64).contains(&count) {
                return Err("宠物列表数量非法".into());
            }
            if count > 0 {
                // 后续 CreatureRules / Filter 在 C# 中还有额外字段；本服务端只下发空列表。
                return Err("暂不支持非空宠物列表".into());
            }
            let _summoned = r.bool()?;
            let _summoned_type = r.u8()?;
            ServerMessage::UpdateIntelligentCreatureList { pearl_count: r.i32()? }
        }
        ids::s::NPC_SELL => ServerMessage::NpcSell,
        ids::s::NPC_REPAIR => ServerMessage::NpcRepair { rate: r.f32()? },
        ids::s::NPC_S_REPAIR => ServerMessage::NpcSRepair { rate: r.f32()? },
        ids::s::SELL_ITEM => ServerMessage::SellItem {
            unique_id: r.u64()?,
            count: r.u16()?,
            success: r.bool()?,
        },
        ids::s::REPAIR_ITEM => ServerMessage::RepairItem { unique_id: r.u64()? },
        ids::s::ITEM_REPAIRED => ServerMessage::ItemRepaired {
            unique_id: r.u64()?,
            max_dura: r.u16()?,
            current_dura: r.u16()?,
        },
        ids::s::MAGIC_LEVELED => ServerMessage::MagicLeveled {
            object_id: r.u32()?,
            spell: r.u8()?,
            level: r.u8()?,
            experience: r.u16()?,
        },
        ids::s::MOVE_ITEM => ServerMessage::MoveItem {
            grid: r.u8()?,
            from: r.i32()?,
            to: r.i32()?,
            success: r.bool()?,
        },
        ids::s::MERGE_ITEM => ServerMessage::MergeItem {
            grid_from: r.u8()?,
            grid_to: r.u8()?,
            id_from: r.u64()?,
            id_to: r.u64()?,
            success: r.bool()?,
        },
        ids::s::SPLIT_ITEM => ServerMessage::SplitItem {
            item: if r.bool()? { Some(decode_csharp_user_item(&mut r)?) } else { None },
            grid: r.u8()?,
        },
        ids::s::SPLIT_ITEM1 => ServerMessage::SplitItem1 {
            grid: r.u8()?,
            unique_id: r.u64()?,
            count: r.u16()?,
            success: r.bool()?,
        },
        ids::s::INVENTORY_REFRESH => {
            let count = r.i32()?;
            if !(0..=256).contains(&count) {
                return Err("InventoryRefresh 物品数量非法".into());
            }
            let mut items = Vec::with_capacity(count as usize);
            for _ in 0..count {
                items.push(if r.bool()? { Some(decode_csharp_user_item(&mut r)?) } else { None });
            }
            ServerMessage::InventoryRefresh { items }
        }
        ids::s::CHANGE_A_MODE => ServerMessage::ChangeAMode { mode: r.u8()? },
        ids::s::CHANGE_P_MODE => ServerMessage::ChangePMode { mode: r.u8()? },
        ids::s::COLOUR_CHANGED => ServerMessage::ColourChanged { name_colour: r.u32()? },
        ids::s::OBJECT_COLOUR_CHANGED => ServerMessage::ObjectColourChanged {
            object_id: r.u32()?, name_colour: r.u32()?,
        },
        ids::s::REVIVED => ServerMessage::Revived,
        ids::s::OBJECT_REVIVED => ServerMessage::ObjectRevived {
            object_id: r.u32()?, effect: r.bool()?,
        },
        ids::s::NPC_STORAGE => ServerMessage::NpcStorage,
        ids::s::USER_STORAGE => {
            // C# `UserStorage.ReadPacket`：bool Storage != null + int Length + 每格(bool Present + UserItem.Save)。
            if !r.bool()? {
                ServerMessage::UserStorage { items: Vec::new() }
            } else {
                let count = r.i32()?;
                if !(0..=256).contains(&count) {
                    return Err("仓储格数量非法".into());
                }
                let mut items = Vec::with_capacity(count as usize);
                for _ in 0..count {
                    items.push(if r.bool()? { Some(decode_csharp_user_item(&mut r)?) } else { None });
                }
                ServerMessage::UserStorage { items }
            }
        }
        ids::s::STORE_ITEM => ServerMessage::StoreItem {
            from: r.i32()?,
            to: r.i32()?,
            success: r.bool()?,
        },
        ids::s::TAKE_BACK_ITEM => ServerMessage::TakeBackItem {
            from: r.i32()?,
            to: r.i32()?,
            success: r.bool()?,
        },
        _ => return Ok(None),
    };
    Ok(Some(msg))
}

impl ServerMessage {
    /// 编码为线格式帧；正文超过单帧上限（65531 字节）时返回错误。
    pub fn try_encode(&self) -> Result<Vec<u8>, String> {
        let bytes = self.encode();
        if bytes.is_empty() {
            Err(format!(
                "服务端消息帧超出单帧上限（正文上限 {} 字节）",
                u16::MAX as usize - 4
            ))
        } else {
            Ok(bytes)
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        match self {
            ServerMessage::Connected { nonce } => {
                let mut w = PacketWriter::new();
                w.string(nonce);
                framed(ids::s::CONNECTED, w.into_inner())
            }
            ServerMessage::ClientVersion { result } => {
                let mut w = PacketWriter::new();
                w.u8(*result);
                framed(ids::s::CLIENT_VERSION, w.into_inner())
            }
            ServerMessage::Disconnect { reason } => {
                let mut w = PacketWriter::new();
                w.u8(*reason);
                framed(ids::s::DISCONNECT, w.into_inner())
            }
            ServerMessage::KeepAlive { time } => {
                let mut w = PacketWriter::new();
                w.i64(*time);
                framed(ids::s::KEEP_ALIVE, w.into_inner())
            }
            ServerMessage::Login { result } => {
                let mut w = PacketWriter::new();
                w.u8(*result);
                framed(ids::s::LOGIN, w.into_inner())
            }
            ServerMessage::NewAccount { result } => {
                let mut w = PacketWriter::new();
                w.u8(*result);
                framed(ids::s::NEW_ACCOUNT, w.into_inner())
            }
            ServerMessage::ChangePassword { result } => {
                let mut w = PacketWriter::new();
                w.u8(*result);
                framed(ids::s::CHANGE_PASSWORD, w.into_inner())
            }
            ServerMessage::LoginSuccess { characters } => {
                let mut w = PacketWriter::new();
                w.i32(characters.len() as i32);
                for c in characters {
                    w.bytes(&c.encode());
                }
                framed(ids::s::LOGIN_SUCCESS, w.into_inner())
            }
            ServerMessage::NewCharacter { result } => {
                let mut w = PacketWriter::new();
                w.u8(*result);
                framed(ids::s::NEW_CHARACTER, w.into_inner())
            }
            ServerMessage::NewCharacterSuccess { info } => {
                framed(ids::s::NEW_CHARACTER_SUCCESS, info.encode())
            }
            ServerMessage::DeleteCharacter { result } => {
                let mut w = PacketWriter::new();
                w.u8(*result);
                framed(ids::s::DELETE_CHARACTER, w.into_inner())
            }
            ServerMessage::DeleteCharacterSuccess { index } => {
                let mut w = PacketWriter::new();
                w.i32(*index);
                framed(ids::s::DELETE_CHARACTER_SUCCESS, w.into_inner())
            }
            ServerMessage::StartGame { result, resolution, assist } => {
                let mut w = PacketWriter::new();
                w.u8(*result);
                w.i32(*resolution);
                w.bool(*assist);
                framed(ids::s::START_GAME, w.into_inner())
            }
            ServerMessage::MapInformation(info) => {
                let mut w = PacketWriter::new();
                w.i32(info.map_index);
                w.string(&info.file_name);
                w.string(&info.title);
                w.u16(info.mini_map);
                w.u16(info.big_map);
                w.u8(info.light);
                let mut flags = 0u8;
                if info.lightning { flags |= 1; }
                if info.fire { flags |= 2; }
                w.u8(flags);
                w.u8(info.dark_light);
                w.u16(info.music);
                w.u16(info.weather);
                framed(ids::s::MAP_INFORMATION, w.into_inner())
            }
            ServerMessage::UserInformation(u) => {
                let mut w = PacketWriter::new();
                w.u32(u.object_id);
                w.u32(u.real_id);
                w.string(&u.name);
                w.string("");
                w.string("");
                w.i32(-1); // Color.FromArgb(白)
                w.u8(u.class_id);
                w.u8(u.gender);
                w.u16(u.level);
                w.i32(u.x);
                w.i32(u.y);
                w.u8(u.direction);
                w.u8(u.hair);
                w.i32(u.hp);
                w.i32(u.mp);
                w.i64(u.experience);
                w.i64(u.max_experience);
                w.u16(0); // LevelEffects
                w.bool(false); // HasHero
                w.u8(0); // HeroBehaviour
                w.bool(false); // Inventory
                w.bool(false); // Equipment
                w.bool(false); // QuestInventory
                w.u32(u.gold);
                w.u32(u.credit);
                w.bool(false); // HasExpandedStorage
                w.bool(false); // HasStoragePassword
                w.bool(false); // RequireStoragePassword
                w.i64(0); // StoragePasswordLastSet = DateTime.MinValue.ToBinary()
                w.i64(0); // ExpandedStorageExpiryTime
                w.i32(0); // Magics
                w.i32(0); // IntelligentCreatures
                w.u8(0); // SummonedCreatureType
                w.bool(false); // CreatureSummoned
                w.bool(false); // AllowObserve
                w.bool(false); // Observer
                w.bool(true); // AccQuitGame
                w.bool(false); // RightClickHeroBag
                framed(ids::s::USER_INFORMATION, w.into_inner())
            }
            ServerMessage::UserLocation { x, y, direction } => {
                let mut w = PacketWriter::new();
                w.i32(*x);
                w.i32(*y);
                w.u8(*direction);
                framed(ids::s::USER_LOCATION, w.into_inner())
            }
            ServerMessage::ObjectPlayer(p) => {
                let mut w = PacketWriter::new();
                w.u32(p.object_id);
                w.string(&p.name);
                w.string("");
                w.string("");
                w.i32(-1);
                w.u8(p.class_id);
                w.u8(p.gender);
                w.u16(p.level);
                w.i32(p.x);
                w.i32(p.y);
                w.u8(p.direction);
                w.u8(p.hair); // Hair
                w.u8(0); // Light
                w.i16(p.weapon); // Weapon
                w.i16(p.weapon_effect); // WeaponEffect
                w.i16(p.armour); // Armour
                w.u16(0); // Poison
                w.bool(false); // Dead
                w.bool(false); // Hidden
                w.u8(0); // Effect
                w.u8(p.wing_effect); // WingEffect
                w.bool(false); // Extra
                w.i16(0); // MountType
                w.bool(false); // RidingMount
                w.bool(false); // Fishing
                w.i16(0); // TransformType
                w.u32(0); // ElementOrbEffect
                w.u32(0); // ElementOrbLvl
                w.u32(0); // ElementOrbMax
                w.i32(0); // Buffs
                w.u16(0); // LevelEffects
                framed(ids::s::OBJECT_PLAYER, w.into_inner())
            }
            ServerMessage::ObjectRemove { object_id } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id);
                framed(ids::s::OBJECT_REMOVE, w.into_inner())
            }
            ServerMessage::ObjectTurn { object_id, direction } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id);
                w.u8(*direction);
                framed(ids::s::OBJECT_TURN, w.into_inner())
            }
            ServerMessage::ObjectWalk { object_id, x, y, direction }
            | ServerMessage::ObjectRun { object_id, x, y, direction } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id);
                w.i32(*x);
                w.i32(*y);
                w.u8(*direction);
                let id = match self {
                    ServerMessage::ObjectWalk { .. } => ids::s::OBJECT_WALK,
                    _ => ids::s::OBJECT_RUN,
                };
                framed(id, w.into_inner())
            }
            ServerMessage::Chat { message, chat_type } => {
                let mut w = PacketWriter::new();
                w.string(message);
                w.u8(*chat_type);
                framed(ids::s::CHAT, w.into_inner())
            }
            ServerMessage::ObjectMonster(m) => {
                let mut w = PacketWriter::new();
                w.u32(m.object_id);
                w.string(&m.name);
                w.i32(m.name_colour);
                w.i32(m.x);
                w.i32(m.y);
                w.u16(m.image);
                w.u8(m.direction);
                w.u8(m.effect);
                w.u8(m.ai);
                w.u8(m.light);
                w.bool(m.dead);
                w.bool(m.skeleton);
                w.u16(m.poison);
                w.bool(m.hidden);
                w.i64(m.shock_time);
                w.bool(m.binding_shot_center);
                w.bool(m.extra);
                w.u8(m.extra_byte);
                w.u32(m.master_id);
                w.u8(m.rarity);
                w.i32(m.buffs.len() as i32);
                for buff in &m.buffs { w.u8(*buff); }
                w.i32(m.hp);
                w.i32(m.max_hp);
                framed(ids::s::OBJECT_MONSTER, w.into_inner())
            }
            ServerMessage::ObjectNpc(n) => {
                let mut w = PacketWriter::new();
                w.u32(n.object_id);
                w.string(&n.name);
                w.i32(n.name_colour);
                w.u16(n.image);
                w.i32(n.colour);
                w.i32(n.x);
                w.i32(n.y);
                w.u8(n.direction);
                w.i32(n.quest_ids.len() as i32);
                for id in &n.quest_ids { w.i32(*id); }
                framed(ids::s::OBJECT_NPC, w.into_inner())
            }
            ServerMessage::ObjectAttack { object_id, x, y, direction, spell, level, kind } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id);
                w.i32(*x);
                w.i32(*y);
                w.u8(*direction);
                w.u8(*spell);
                w.u8(*level);
                w.u8(*kind);
                framed(ids::s::OBJECT_ATTACK, w.into_inner())
            }
            ServerMessage::ObjectRangeAttack { object_id, x, y, direction, target_id, target_x, target_y, spell } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id); w.i32(*x); w.i32(*y); w.u8(*direction);
                w.u32(*target_id); w.i32(*target_x); w.i32(*target_y); w.u8(*spell);
                framed(ids::s::OBJECT_RANGE_ATTACK, w.into_inner())
            }
            ServerMessage::Struck { attacker_id } => {
                let mut w = PacketWriter::new();
                w.u32(*attacker_id);
                framed(ids::s::STRUCK, w.into_inner())
            }
            ServerMessage::ObjectStruck { object_id, attacker_id, x, y, direction } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id);
                w.u32(*attacker_id);
                w.i32(*x);
                w.i32(*y);
                w.u8(*direction);
                framed(ids::s::OBJECT_STRUCK, w.into_inner())
            }
            ServerMessage::DamageIndicator { damage, kind, object_id } => {
                let mut w = PacketWriter::new();
                w.i32(*damage);
                w.u8(*kind);
                w.u32(*object_id);
                framed(ids::s::DAMAGE_INDICATOR, w.into_inner())
            }
            ServerMessage::HealthChanged { hp, mp } => {
                let mut w = PacketWriter::new();
                w.i32(*hp);
                w.i32(*mp);
                framed(ids::s::HEALTH_CHANGED, w.into_inner())
            }
            ServerMessage::ObjectHealth { object_id, percent, expire } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id);
                w.u8(*percent);
                w.u8(*expire);
                framed(ids::s::OBJECT_HEALTH, w.into_inner())
            }
            ServerMessage::PlaySound { sound } => {
                let mut w = PacketWriter::new();
                w.i32(*sound);
                framed(ids::s::PLAY_SOUND, w.into_inner())
            }
            ServerMessage::GameData(data) => {
                let mut w = PacketWriter::new();
                w.u8(data.kind); w.u16(data.chunk); w.u16(data.chunks);
                w.i32(data.monsters.len() as i32);
                for m in &data.monsters { w.bytes(&m.encode()); }
                w.i32(data.items.len() as i32);
                for i in &data.items { w.bytes(&i.encode()); }
                w.i32(data.spawns.len() as i32);
                for s in &data.spawns { w.bytes(&s.encode()); }
                framed(ids::s::GAME_DATA, w.into_inner())
            }
            ServerMessage::Death { x, y, direction } => {
                let mut w = PacketWriter::new();
                w.i32(*x);
                w.i32(*y);
                w.u8(*direction);
                framed(ids::s::DEATH, w.into_inner())
            }
            ServerMessage::ObjectDied { object_id, x, y, direction, kind } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id);
                w.i32(*x);
                w.i32(*y);
                w.u8(*direction);
                w.u8(*kind);
                framed(ids::s::OBJECT_DIED, w.into_inner())
            }
            ServerMessage::GainExperience { amount } => {
                let mut w = PacketWriter::new();
                w.u32(*amount);
                framed(ids::s::GAIN_EXPERIENCE, w.into_inner())
            }
            ServerMessage::NpcResponse { lines } => {
                let mut w = PacketWriter::new();
                w.i32(lines.len() as i32);
                for line in lines { w.string(line); }
                framed(ids::s::NPC_RESPONSE, w.into_inner())
            }
            ServerMessage::MapChanged { info, x, y, direction } => {
                let mut w = PacketWriter::new();
                w.i32(info.map_index);
                w.string(&info.file_name);
                w.string(&info.title);
                w.u16(info.mini_map);
                w.u16(info.big_map);
                w.u8(info.light);
                let mut flags = 0u8;
                if info.lightning { flags |= 1; }
                if info.fire { flags |= 2; }
                w.u8(flags);
                w.u8(info.dark_light);
                w.u16(info.music);
                w.u16(info.weather);
                w.i32(*x);
                w.i32(*y);
                w.u8(*direction);
                framed(ids::s::MAP_CHANGED, w.into_inner())
            }
            ServerMessage::NewItemInfo(info) => {
                let mut w = PacketWriter::new();
                w.i32(info.item_index);
                w.string(&info.name);
                w.u16(info.image);
                w.u8(info.kind);
                framed(ids::s::NEW_ITEM_INFO, w.into_inner())
            }
            ServerMessage::ObjectItem(item) => {
                let mut w = PacketWriter::new();
                w.u32(item.object_id);
                w.string(&item.name);
                w.i32(item.name_colour);
                w.i32(item.x);
                w.i32(item.y);
                w.u16(item.image);
                w.u8(item.grade);
                w.bool(item.from_monster);
                framed(ids::s::OBJECT_ITEM, w.into_inner())
            }
            ServerMessage::GainedItem(item) => {
                framed(ids::s::GAINED_ITEM, item.encode())
            }
            ServerMessage::EquippedItem { slot, item } => {
                let mut w = PacketWriter::new();
                w.u8(*slot);
                w.bytes(&item.encode());
                framed(ids::s::EQUIPPED_ITEM, w.into_inner())
            }
            ServerMessage::PlayerUpdate { object_id, weapon, weapon_effect, armour, wing_effect } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id);
                w.i16(*weapon);
                w.i16(*weapon_effect);
                w.i16(*armour);
                w.u8(*wing_effect);
                framed(ids::s::PLAYER_UPDATE, w.into_inner())
            }
            ServerMessage::DeleteItem { unique_id, count } => {
                let mut w = PacketWriter::new();
                w.u64(*unique_id);
                w.u16(*count);
                framed(ids::s::DELETE_ITEM, w.into_inner())
            }
            ServerMessage::UseItem { unique_id, success, grid } => {
                let mut w = PacketWriter::new();
                w.u64(*unique_id);
                w.bool(*success);
                w.u8(*grid);
                framed(ids::s::USE_ITEM, w.into_inner())
            }
            ServerMessage::NewMagic(magic) => {
                framed(ids::s::NEW_MAGIC, magic.encode())
            }
            ServerMessage::RemoveMagic { place_id } => {
                let mut w = PacketWriter::new();
                w.i32(*place_id);
                framed(ids::s::REMOVE_MAGIC, w.into_inner())
            }
            ServerMessage::EquipItem { grid, unique_id, to, success } => {
                let mut w = PacketWriter::new();
                w.u8(*grid);
                w.u64(*unique_id);
                w.i32(*to);
                w.bool(*success);
                framed(ids::s::EQUIP_ITEM, w.into_inner())
            }
            ServerMessage::RemoveItem { grid, unique_id, to, success } => {
                let mut w = PacketWriter::new();
                w.u8(*grid);
                w.u64(*unique_id);
                w.i32(*to);
                w.bool(*success);
                framed(ids::s::REMOVE_ITEM, w.into_inner())
            }
            ServerMessage::RefreshItem { item, slots_len } => {
                framed(ids::s::REFRESH_ITEM, encode_csharp_user_item(item, *slots_len))
            }
            ServerMessage::Magic {
                spell, target_id, x, y, cast, level, secondary_target_ids,
            } => {
                let mut w = PacketWriter::new();
                w.u8(*spell);
                w.u32(*target_id);
                w.i32(*x);
                w.i32(*y);
                w.bool(*cast);
                w.u8(*level);
                w.i32(secondary_target_ids.len() as i32);
                for id in secondary_target_ids {
                    w.u32(*id);
                }
                framed(ids::s::MAGIC, w.into_inner())
            }
            ServerMessage::MagicDelay { object_id, spell, delay } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id);
                w.u8(*spell);
                w.i64(*delay);
                framed(ids::s::MAGIC_DELAY, w.into_inner())
            }
            ServerMessage::MagicCast { spell } => {
                let mut w = PacketWriter::new();
                w.u8(*spell);
                framed(ids::s::MAGIC_CAST, w.into_inner())
            }
            ServerMessage::ObjectMagic {
                object_id, x, y, direction, spell, target_id, target_x, target_y,
                cast, level, self_broadcast, secondary_target_ids,
            } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id);
                w.i32(*x);
                w.i32(*y);
                w.u8(*direction);
                w.u8(*spell);
                w.u32(*target_id);
                w.i32(*target_x);
                w.i32(*target_y);
                w.bool(*cast);
                w.u8(*level);
                w.bool(*self_broadcast);
                w.i32(secondary_target_ids.len() as i32);
                for id in secondary_target_ids {
                    w.u32(*id);
                }
                framed(ids::s::OBJECT_MAGIC, w.into_inner())
            }
            ServerMessage::CharacterStats(stats) => {
                framed(ids::s::CHARACTER_STATS, stats.encode())
            }
            ServerMessage::GainGold { amount, total } => {
                let mut w = PacketWriter::new();
                w.u32(*amount); w.u32(*total);
                framed(ids::s::GAIN_GOLD, w.into_inner())
            }
            ServerMessage::ObjectGold { object_id, amount, x, y } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id); w.u32(*amount); w.i32(*x); w.i32(*y);
                framed(ids::s::OBJECT_GOLD, w.into_inner())
            }
            ServerMessage::ObjectEffect { object_id, effect, effect_type, delay_time, time } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id); w.u8(*effect); w.u32(*effect_type); w.u32(*delay_time); w.u32(*time);
                framed(ids::s::OBJECT_EFFECT, w.into_inner())
            }
            ServerMessage::ObjectProjectile { spell, source, destination } => {
                let mut w = PacketWriter::new();
                w.u8(*spell); w.u32(*source); w.u32(*destination);
                framed(ids::s::OBJECT_PROJECTILE, w.into_inner())
            }
            ServerMessage::AddBuff(buff) => {
                let mut w = PacketWriter::new();
                buff.encode_body(&mut w);
                framed(ids::s::ADD_BUFF, w.into_inner())
            }
            ServerMessage::RemoveBuff { buff_type, object_id } => {
                let mut w = PacketWriter::new();
                w.u8(*buff_type); w.u32(*object_id);
                framed(ids::s::REMOVE_BUFF, w.into_inner())
            }
            ServerMessage::PauseBuff { buff_type, object_id, paused } => {
                let mut w = PacketWriter::new();
                w.u8(*buff_type); w.u32(*object_id); w.bool(*paused);
                framed(ids::s::PAUSE_BUFF, w.into_inner())
            }
            ServerMessage::ObjectSpell { object_id, x, y, spell, direction, param } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id); w.i32(*x); w.i32(*y); w.u8(*spell); w.u8(*direction); w.bool(*param);
                framed(ids::s::OBJECT_SPELL, w.into_inner())
            }
            ServerMessage::MapEffect { x, y, effect, value } => {
                let mut w = PacketWriter::new();
                w.i32(*x); w.i32(*y); w.u8(*effect); w.u8(*value);
                framed(ids::s::MAP_EFFECT, w.into_inner())
            }
            ServerMessage::SetConcentration { object_id, enabled, interrupted } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id); w.bool(*enabled); w.bool(*interrupted);
                framed(ids::s::SET_CONCENTRATION, w.into_inner())
            }
            ServerMessage::SetElemental { object_id, enabled, casted, value, element_type, exp_last } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id); w.bool(*enabled); w.bool(*casted);
                w.u32(*value); w.u32(*element_type); w.u32(*exp_last);
                framed(ids::s::SET_ELEMENTAL, w.into_inner())
            }
            ServerMessage::SpellToggle { object_id, spell, can_use } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id); w.u8(*spell); w.bool(*can_use);
                framed(ids::s::SPELL_TOGGLE, w.into_inner())
            }
            ServerMessage::UserDash { x, y, direction } => {
                let mut w = PacketWriter::new();
                w.i32(*x); w.i32(*y); w.u8(*direction);
                framed(ids::s::USER_DASH, w.into_inner())
            }
            ServerMessage::ObjectDash { object_id, x, y, direction } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id); w.i32(*x); w.i32(*y); w.u8(*direction);
                framed(ids::s::OBJECT_DASH, w.into_inner())
            }
            ServerMessage::UserDashFail { x, y, direction } => {
                let mut w = PacketWriter::new();
                w.i32(*x); w.i32(*y); w.u8(*direction);
                framed(ids::s::USER_DASH_FAIL, w.into_inner())
            }
            ServerMessage::ObjectDashFail { object_id, x, y, direction } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id); w.i32(*x); w.i32(*y); w.u8(*direction);
                framed(ids::s::OBJECT_DASH_FAIL, w.into_inner())
            }
            ServerMessage::UserBackStep { x, y, direction } => {
                let mut w = PacketWriter::new();
                w.i32(*x); w.i32(*y); w.u8(*direction);
                framed(ids::s::USER_BACK_STEP, w.into_inner())
            }
            ServerMessage::ObjectBackStep { object_id, x, y, direction, distance } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id); w.i32(*x); w.i32(*y); w.u8(*direction); w.i32(*distance);
                framed(ids::s::OBJECT_BACK_STEP, w.into_inner())
            }
            ServerMessage::UserDashAttack { x, y, direction } => {
                let mut w = PacketWriter::new();
                w.i32(*x); w.i32(*y); w.u8(*direction);
                framed(ids::s::USER_DASH_ATTACK, w.into_inner())
            }
            ServerMessage::ObjectDashAttack { object_id, x, y, direction, distance } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id); w.i32(*x); w.i32(*y); w.u8(*direction); w.i32(*distance);
                framed(ids::s::OBJECT_DASH_ATTACK, w.into_inner())
            }
            ServerMessage::RemoveDelayedExplosion { object_id } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id);
                framed(ids::s::REMOVE_DELAYED_EXPLOSION, w.into_inner())
            }
            ServerMessage::SetBindingShot { object_id, enabled, value } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id); w.bool(*enabled); w.i64(*value);
                framed(ids::s::SET_BINDING_SHOT, w.into_inner())
            }
            ServerMessage::ObjectHidden { object_id, hidden } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id);
                w.bool(*hidden);
                framed(ids::s::OBJECT_HIDDEN, w.into_inner())
            }
            ServerMessage::CancelReincarnation => {
                framed(ids::s::CANCEL_REINCARNATION, Vec::new())
            }
            ServerMessage::RequestReincarnation => {
                framed(ids::s::REQUEST_REINCARNATION, Vec::new())
            }
            ServerMessage::Poisoned { poison } => {
                let mut w = PacketWriter::new();
                w.u16(*poison);
                framed(ids::s::POISONED, w.into_inner())
            }
            ServerMessage::ObjectPoisoned { object_id, poison } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id);
                w.u16(*poison);
                framed(ids::s::OBJECT_POISONED, w.into_inner())
            }
            ServerMessage::NpcRequestInput { npc_id, page_name } => {
                let mut w = PacketWriter::new();
                w.u32(*npc_id);
                w.string(page_name);
                framed(ids::s::NPC_REQUEST_INPUT, w.into_inner())
            }
            ServerMessage::NpcInfoList { npcs } => {
                let mut w = PacketWriter::new();
                w.i32(npcs.len() as i32);
                for npc in npcs { w.bytes(&npc.encode()); }
                framed(ids::s::NPC_INFO_LIST, w.into_inner())
            }
            ServerMessage::SwitchGroup { allow } => {
                let mut w = PacketWriter::new();
                w.bool(*allow);
                framed(ids::s::SWITCH_GROUP, w.into_inner())
            }
            ServerMessage::DeleteGroup => framed(ids::s::DELETE_GROUP, Vec::new()),
            ServerMessage::DeleteMember { name } => {
                let mut w = PacketWriter::new();
                w.string(name);
                framed(ids::s::DELETE_MEMBER, w.into_inner())
            }
            ServerMessage::AddMember { name } => {
                let mut w = PacketWriter::new();
                w.string(name);
                framed(ids::s::ADD_MEMBER, w.into_inner())
            }
            ServerMessage::GroupInvite { name } => {
                let mut w = PacketWriter::new();
                w.string(name);
                framed(ids::s::GROUP_INVITE, w.into_inner())
            }
            ServerMessage::FriendUpdate { friends } => {
                let mut w = PacketWriter::new();
                w.i32(friends.len() as i32);
                for f in friends { w.bytes(&f.encode()); }
                framed(ids::s::FRIEND_UPDATE, w.into_inner())
            }
            ServerMessage::LoverUpdate { name, date, map_name, married_days } => {
                let mut w = PacketWriter::new();
                w.string(name); w.i64(*date); w.string(map_name); w.i16(*married_days);
                framed(ids::s::LOVER_UPDATE, w.into_inner())
            }
            ServerMessage::MentorUpdate { name, level, online, mentee_exp } => {
                let mut w = PacketWriter::new();
                w.string(name); w.u16(*level); w.bool(*online); w.i64(*mentee_exp);
                framed(ids::s::MENTOR_UPDATE, w.into_inner())
            }
            ServerMessage::NewMapInfo { map_index, info } => {
                let mut w = PacketWriter::new();
                w.i32(*map_index);
                w.bytes(&info.encode());
                framed(ids::s::NEW_MAP_INFO, w.into_inner())
            }
            ServerMessage::WorldMapSetupInfo { setup, teleport_to_npc_cost } => {
                let mut w = PacketWriter::new();
                w.bytes(&setup.encode());
                w.i32(*teleport_to_npc_cost);
                framed(ids::s::WORLD_MAP_SETUP, w.into_inner())
            }
            ServerMessage::SearchMapResult { map_index, npc_index } => {
                let mut w = PacketWriter::new();
                w.i32(*map_index);
                w.u32(*npc_index);
                framed(ids::s::SEARCH_MAP_RESULT, w.into_inner())
            }
            ServerMessage::GuildNameRequest => framed(ids::s::GUILD_NAME_REQUEST, Vec::new()),
            ServerMessage::GuildRequestWar => framed(ids::s::GUILD_REQUEST_WAR, Vec::new()),
            ServerMessage::GuildNoticeChange { notice } => {
                let mut w = PacketWriter::new();
                w.i32(notice.len() as i32);
                for line in notice {
                    w.string(line);
                }
                framed(ids::s::GUILD_NOTICE_CHANGE, w.into_inner())
            }
            ServerMessage::GuildMemberChange { name, rank_index, status, ranks } => {
                let mut w = PacketWriter::new();
                w.string(name);
                w.u8(*rank_index);
                w.u8(*status);
                if *status > 5 {
                    w.i32(ranks.len() as i32);
                    for rank in ranks {
                        w.bytes(&rank.encode());
                    }
                }
                framed(ids::s::GUILD_MEMBER_CHANGE, w.into_inner())
            }
            ServerMessage::GuildStatus(status) => {
                framed(ids::s::GUILD_STATUS, status.encode())
            }
            ServerMessage::MarriageRequest { name } => {
                let mut w = PacketWriter::new();
                w.string(name);
                framed(ids::s::MARRIAGE_REQUEST, w.into_inner())
            }
            ServerMessage::DivorceRequest { name } => {
                let mut w = PacketWriter::new();
                w.string(name);
                framed(ids::s::DIVORCE_REQUEST, w.into_inner())
            }
            ServerMessage::MentorRequest { name, level } => {
                let mut w = PacketWriter::new();
                w.string(name); w.u16(*level);
                framed(ids::s::MENTOR_REQUEST, w.into_inner())
            }
            ServerMessage::ReceiveMail { mails } => {
                let mut w = PacketWriter::new();
                w.i32(mails.len() as i32);
                for mail in mails { w.bytes(&mail.encode()); }
                framed(ids::s::RECEIVE_MAIL, w.into_inner())
            }
            ServerMessage::MailSendRequest => framed(ids::s::MAIL_SEND_REQUEST, Vec::new()),
            ServerMessage::MailSent { result } => {
                let mut w = PacketWriter::new();
                w.u8(*result);
                framed(ids::s::MAIL_SENT, w.into_inner())
            }
            ServerMessage::ParcelCollected { result } => {
                let mut w = PacketWriter::new();
                w.u8(*result);
                framed(ids::s::PARCEL_COLLECTED, w.into_inner())
            }
            ServerMessage::MailCost { cost } => {
                let mut w = PacketWriter::new();
                w.u32(*cost);
                framed(ids::s::MAIL_COST, w.into_inner())
            }
            ServerMessage::LoseGold { gold } => {
                let mut w = PacketWriter::new();
                w.u32(*gold);
                framed(ids::s::LOSE_GOLD, w.into_inner())
            }
            ServerMessage::DepositTradeItem { from, to, success } => {
                let mut w = PacketWriter::new();
                w.i32(*from);
                w.i32(*to);
                w.bool(*success);
                framed(ids::s::DEPOSIT_TRADE_ITEM, w.into_inner())
            }
            ServerMessage::RetrieveTradeItem { from, to, success } => {
                let mut w = PacketWriter::new();
                w.i32(*from);
                w.i32(*to);
                w.bool(*success);
                framed(ids::s::RETRIEVE_TRADE_ITEM, w.into_inner())
            }
            ServerMessage::TradeRequest { name } => {
                let mut w = PacketWriter::new();
                w.string(name);
                framed(ids::s::TRADE_REQUEST, w.into_inner())
            }
            ServerMessage::TradeAccept { name } => {
                let mut w = PacketWriter::new();
                w.string(name);
                framed(ids::s::TRADE_ACCEPT, w.into_inner())
            }
            ServerMessage::TradeGold { amount } => {
                let mut w = PacketWriter::new();
                w.u32(*amount);
                framed(ids::s::TRADE_GOLD, w.into_inner())
            }
            ServerMessage::TradeItem { trade_items } => {
                let mut w = PacketWriter::new();
                w.i32(trade_items.len() as i32);
                for item in trade_items {
                    w.bool(item.is_some());
                    if let Some(item) = item {
                        w.bytes(&item.encode());
                    }
                }
                framed(ids::s::TRADE_ITEM, w.into_inner())
            }
            ServerMessage::TradeConfirm => framed(ids::s::TRADE_CONFIRM, Vec::new()),
            ServerMessage::TradeCancel { unlock } => {
                let mut w = PacketWriter::new();
                w.bool(*unlock);
                framed(ids::s::TRADE_CANCEL, w.into_inner())
            }
            ServerMessage::GainedGold { gold } => {
                let mut w = PacketWriter::new();
                w.u32(*gold);
                framed(ids::s::GAINED_GOLD, w.into_inner())
            }
            ServerMessage::DuraChanged { unique_id, current_dura } => {
                let mut w = PacketWriter::new();
                w.u64(*unique_id);
                w.u16(*current_dura);
                framed(ids::s::DURA_CHANGED, w.into_inner())
            }
            ServerMessage::LevelChanged { level, experience, max_experience } => {
                let mut w = PacketWriter::new();
                w.u16(*level);
                w.i64(*experience);
                w.i64(*max_experience);
                framed(ids::s::LEVEL_CHANGED, w.into_inner())
            }
            ServerMessage::ObjectLeveled { object_id } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id);
                framed(ids::s::OBJECT_LEVELED, w.into_inner())
            }
            ServerMessage::NpcGoods { items, rate, panel_type, hide_added_stats } => {
                let mut w = PacketWriter::new();
                w.i32(items.len() as i32);
                for item in items {
                    w.bytes(&item.encode());
                }
                w.f32(*rate);
                w.u8(*panel_type);
                w.bool(*hide_added_stats);
                framed(ids::s::NPC_GOODS, w.into_inner())
            }
            ServerMessage::NpcPearlGoods { items, rate, panel_type } => {
                let mut w = PacketWriter::new();
                w.i32(items.len() as i32);
                for item in items {
                    w.bytes(&item.encode());
                }
                w.f32(*rate);
                w.u8(*panel_type);
                framed(ids::s::NPC_PEARL_GOODS, w.into_inner())
            }
            ServerMessage::UpdateIntelligentCreatureList { pearl_count } => {
                let mut w = PacketWriter::new();
                w.i32(0); // CreatureList.Count
                w.bool(false); // CreatureSummoned
                w.u8(0); // SummonedCreatureType = None
                w.i32(*pearl_count);
                framed(ids::s::UPDATE_INTELLIGENT_CREATURE_LIST, w.into_inner())
            }
            ServerMessage::NpcSell => framed(ids::s::NPC_SELL, Vec::new()),
            ServerMessage::NpcRepair { rate } => {
                let mut w = PacketWriter::new();
                w.f32(*rate);
                framed(ids::s::NPC_REPAIR, w.into_inner())
            }
            ServerMessage::NpcSRepair { rate } => {
                let mut w = PacketWriter::new();
                w.f32(*rate);
                framed(ids::s::NPC_S_REPAIR, w.into_inner())
            }
            ServerMessage::SellItem { unique_id, count, success } => {
                let mut w = PacketWriter::new();
                w.u64(*unique_id);
                w.u16(*count);
                w.bool(*success);
                framed(ids::s::SELL_ITEM, w.into_inner())
            }
            ServerMessage::RepairItem { unique_id } => {
                let mut w = PacketWriter::new();
                w.u64(*unique_id);
                framed(ids::s::REPAIR_ITEM, w.into_inner())
            }
            ServerMessage::ItemRepaired { unique_id, max_dura, current_dura } => {
                let mut w = PacketWriter::new();
                w.u64(*unique_id);
                w.u16(*max_dura);
                w.u16(*current_dura);
                framed(ids::s::ITEM_REPAIRED, w.into_inner())
            }
            ServerMessage::MagicLeveled { object_id, spell, level, experience } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id);
                w.u8(*spell);
                w.u8(*level);
                w.u16(*experience);
                framed(ids::s::MAGIC_LEVELED, w.into_inner())
            }
            ServerMessage::MoveItem { grid, from, to, success } => {
                let mut w = PacketWriter::new();
                w.u8(*grid);
                w.i32(*from);
                w.i32(*to);
                w.bool(*success);
                framed(ids::s::MOVE_ITEM, w.into_inner())
            }
            ServerMessage::MergeItem { grid_from, grid_to, id_from, id_to, success } => {
                let mut w = PacketWriter::new();
                w.u8(*grid_from);
                w.u8(*grid_to);
                w.u64(*id_from);
                w.u64(*id_to);
                w.bool(*success);
                framed(ids::s::MERGE_ITEM, w.into_inner())
            }
            ServerMessage::SplitItem { item, grid } => {
                let mut w = PacketWriter::new();
                w.bool(item.is_some());
                if let Some(item) = item {
                    w.bytes(&encode_csharp_user_item(item, 0));
                }
                w.u8(*grid);
                framed(ids::s::SPLIT_ITEM, w.into_inner())
            }
            ServerMessage::SplitItem1 { grid, unique_id, count, success } => {
                let mut w = PacketWriter::new();
                w.u8(*grid);
                w.u64(*unique_id);
                w.u16(*count);
                w.bool(*success);
                framed(ids::s::SPLIT_ITEM1, w.into_inner())
            }
            ServerMessage::InventoryRefresh { items } => {
                let mut w = PacketWriter::new();
                w.i32(items.len() as i32);
                for item in items {
                    w.bool(item.is_some());
                    if let Some(item) = item {
                        w.bytes(&encode_csharp_user_item(item, 0));
                    }
                }
                framed(ids::s::INVENTORY_REFRESH, w.into_inner())
            }
            ServerMessage::ChangeAMode { mode } => {
                let mut w = PacketWriter::new();
                w.u8(*mode);
                framed(ids::s::CHANGE_A_MODE, w.into_inner())
            }
            ServerMessage::ChangePMode { mode } => {
                let mut w = PacketWriter::new();
                w.u8(*mode);
                framed(ids::s::CHANGE_P_MODE, w.into_inner())
            }
            ServerMessage::ColourChanged { name_colour } => {
                let mut w = PacketWriter::new();
                w.u32(*name_colour);
                framed(ids::s::COLOUR_CHANGED, w.into_inner())
            }
            ServerMessage::ObjectColourChanged { object_id, name_colour } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id);
                w.u32(*name_colour);
                framed(ids::s::OBJECT_COLOUR_CHANGED, w.into_inner())
            }
            ServerMessage::Revived => framed(ids::s::REVIVED, Vec::new()),
            ServerMessage::ObjectRevived { object_id, effect } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id);
                w.bool(*effect);
                framed(ids::s::OBJECT_REVIVED, w.into_inner())
            }
            ServerMessage::NpcStorage => framed(ids::s::NPC_STORAGE, Vec::new()),
            ServerMessage::UserStorage { items } => {
                let mut w = PacketWriter::new();
                w.bool(true);
                w.i32(items.len() as i32);
                for item in items {
                    w.bool(item.is_some());
                    if let Some(item) = item {
                        w.bytes(&encode_csharp_user_item(item, 0));
                    }
                }
                framed(ids::s::USER_STORAGE, w.into_inner())
            }
            ServerMessage::StoreItem { from, to, success } => {
                let mut w = PacketWriter::new();
                w.i32(*from);
                w.i32(*to);
                w.bool(*success);
                framed(ids::s::STORE_ITEM, w.into_inner())
            }
            ServerMessage::TakeBackItem { from, to, success } => {
                let mut w = PacketWriter::new();
                w.i32(*from);
                w.i32(*to);
                w.bool(*success);
                framed(ids::s::TAKE_BACK_ITEM, w.into_inner())
            }
        }
    }
}

impl ClientMessage {
    /// 编码为线格式帧；正文超过单帧上限（65531 字节）时返回错误。
    pub fn try_encode(&self) -> Result<Vec<u8>, String> {
        let bytes = self.encode();
        if bytes.is_empty() {
            Err(format!(
                "客户端消息帧超出单帧上限（正文上限 {} 字节）",
                u16::MAX as usize - 4
            ))
        } else {
            Ok(bytes)
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        match self {
            ClientMessage::ClientVersion { hash } => {
                let mut w = PacketWriter::new();
                w.i32(hash.len() as i32);
                w.bytes(hash);
                framed(ids::c::CLIENT_VERSION, w.into_inner())
            }
            ClientMessage::Disconnect => framed(ids::c::DISCONNECT, Vec::new()),
            ClientMessage::KeepAlive { time } => {
                let mut w = PacketWriter::new();
                w.i64(*time);
                framed(ids::c::KEEP_ALIVE, w.into_inner())
            }
            ClientMessage::NewAccount {
                account, password, birth_date, user_name, secret_question, secret_answer, email,
            } => {
                let mut w = PacketWriter::new();
                w.string(account);
                w.string(password);
                w.i64(*birth_date);
                w.string(user_name);
                w.string(secret_question);
                w.string(secret_answer);
                w.string(email);
                framed(ids::c::NEW_ACCOUNT, w.into_inner())
            }
            ClientMessage::ChangePassword { account, current_password, new_password } => {
                let mut w = PacketWriter::new();
                w.string(account);
                w.string(current_password);
                w.string(new_password);
                framed(ids::c::CHANGE_PASSWORD, w.into_inner())
            }
            ClientMessage::Login { account, password, nonce } => {
                let mut w = PacketWriter::new();
                w.string(account);
                w.string(password);
                w.string(nonce);
                framed(ids::c::LOGIN, w.into_inner())
            }
            ClientMessage::NewCharacter { name, gender, class_id } => {
                let mut w = PacketWriter::new();
                w.string(name);
                w.u8(*gender);
                w.u8(*class_id);
                framed(ids::c::NEW_CHARACTER, w.into_inner())
            }
            ClientMessage::DeleteCharacter { index } => {
                let mut w = PacketWriter::new();
                w.i32(*index);
                framed(ids::c::DELETE_CHARACTER, w.into_inner())
            }
            ClientMessage::StartGame { index } => {
                let mut w = PacketWriter::new();
                w.i32(*index);
                framed(ids::c::START_GAME, w.into_inner())
            }
            ClientMessage::Logout => framed(ids::c::LOGOUT, Vec::new()),
            ClientMessage::Turn { direction }
            | ClientMessage::Walk { direction }
            | ClientMessage::Run { direction } => {
                let mut w = PacketWriter::new();
                w.u8(*direction);
                let id = match self {
                    ClientMessage::Turn { .. } => ids::c::TURN,
                    ClientMessage::Walk { .. } => ids::c::WALK,
                    _ => ids::c::RUN,
                };
                framed(id, w.into_inner())
            }
            ClientMessage::AcceptReincarnation => {
                framed(ids::c::ACCEPT_REINCARNATION, Vec::new())
            }
            ClientMessage::CancelReincarnation => {
                framed(ids::c::CANCEL_REINCARNATION, Vec::new())
            }
            ClientMessage::NpcConfirmInput { npc_id, page_name, value } => {
                let mut w = PacketWriter::new();
                w.u32(*npc_id);
                w.string(page_name);
                w.string(value);
                framed(ids::c::NPC_CONFIRM_INPUT, w.into_inner())
            }
            ClientMessage::Chat { message } => {
                let mut w = PacketWriter::new();
                w.string(message);
                w.i32(0); // LinkedItems
                framed(ids::c::CHAT, w.into_inner())
            }
            ClientMessage::Attack { direction, spell } => {
                let mut w = PacketWriter::new();
                w.u8(*direction);
                w.u8(*spell);
                framed(ids::c::ATTACK, w.into_inner())
            }
            ClientMessage::SpellToggle { spell, state } => {
                let mut w = PacketWriter::new();
                w.u8(*spell);
                w.u8(*state);
                framed(ids::c::SPELL_TOGGLE, w.into_inner())
            }
            ClientMessage::RangeAttack { direction, x, y, target_id, target_x, target_y } => {
                let mut w = PacketWriter::new();
                w.u8(*direction); w.i32(*x); w.i32(*y);
                w.u32(*target_id); w.i32(*target_x); w.i32(*target_y);
                framed(ids::c::RANGE_ATTACK, w.into_inner())
            }
            ClientMessage::CallNpc { object_id, key } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id);
                w.string(key);
                framed(ids::c::CALL_NPC, w.into_inner())
            }
            ClientMessage::PickUp { object_id } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id);
                framed(ids::c::PICK_UP, w.into_inner())
            }
            ClientMessage::UseItem { unique_id } => {
                let mut w = PacketWriter::new();
                w.u64(*unique_id);
                framed(ids::c::USE_ITEM, w.into_inner())
            }
            ClientMessage::DropItem { unique_id, count } => {
                let mut w = PacketWriter::new();
                w.u64(*unique_id);
                w.u16(*count);
                framed(ids::c::DROP_ITEM, w.into_inner())
            }
            ClientMessage::EquipItem { grid, unique_id, to } => {
                let mut w = PacketWriter::new();
                w.u8(*grid);
                w.u64(*unique_id);
                w.i32(*to);
                framed(ids::c::EQUIP_ITEM, w.into_inner())
            }
            ClientMessage::RemoveItem { grid, unique_id, to } => {
                let mut w = PacketWriter::new();
                w.u8(*grid);
                w.u64(*unique_id);
                w.i32(*to);
                framed(ids::c::REMOVE_ITEM, w.into_inner())
            }
            ClientMessage::MagicKey { spell, key, old_key } => {
                let mut w = PacketWriter::new();
                w.u8(*spell);
                w.u8(*key);
                w.u8(*old_key);
                framed(ids::c::MAGIC_KEY, w.into_inner())
            }
            ClientMessage::Magic {
                object_id, spell, direction, target_id, x, y, spell_target_lock,
            } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id);
                w.u8(*spell);
                w.u8(*direction);
                w.u32(*target_id);
                w.i32(*x);
                w.i32(*y);
                w.bool(*spell_target_lock);
                framed(ids::c::MAGIC, w.into_inner())
            }
            ClientMessage::SwitchGroup { allow } => {
                let mut w = PacketWriter::new();
                w.bool(*allow);
                framed(ids::c::SWITCH_GROUP, w.into_inner())
            }
            ClientMessage::AddMember { name } | ClientMessage::DelMember { name } => {
                let mut w = PacketWriter::new();
                w.string(name);
                let id = match self {
                    ClientMessage::AddMember { .. } => ids::c::ADD_MEMBER,
                    _ => ids::c::DEL_MEMBER,
                };
                framed(id, w.into_inner())
            }
            ClientMessage::GroupInvite { accept } => {
                let mut w = PacketWriter::new();
                w.bool(*accept);
                framed(ids::c::GROUP_INVITE, w.into_inner())
            }
            ClientMessage::MarriageRequest { name } => {
                let mut w = PacketWriter::new();
                w.string(name);
                framed(ids::c::MARRIAGE_REQUEST, w.into_inner())
            }
            ClientMessage::MarriageReply { accept } => {
                let mut w = PacketWriter::new();
                w.bool(*accept);
                framed(ids::c::MARRIAGE_REPLY, w.into_inner())
            }
            ClientMessage::ChangeMarriage => framed(ids::c::CHANGE_MARRIAGE, Vec::new()),
            ClientMessage::DivorceRequest => framed(ids::c::DIVORCE_REQUEST, Vec::new()),
            ClientMessage::DivorceReply { accept } => {
                let mut w = PacketWriter::new();
                w.bool(*accept);
                framed(ids::c::DIVORCE_REPLY, w.into_inner())
            }
            ClientMessage::AddMentor { name } => {
                let mut w = PacketWriter::new();
                w.string(name);
                framed(ids::c::ADD_MENTOR, w.into_inner())
            }
            ClientMessage::MentorReply { accept } => {
                let mut w = PacketWriter::new();
                w.bool(*accept);
                framed(ids::c::MENTOR_REPLY, w.into_inner())
            }
            ClientMessage::AllowMentor => framed(ids::c::ALLOW_MENTOR, Vec::new()),
            ClientMessage::CancelMentor => framed(ids::c::CANCEL_MENTOR, Vec::new()),
            ClientMessage::AddFriend { name, blocked } => {
                let mut w = PacketWriter::new();
                w.string(name);
                w.bool(*blocked);
                framed(ids::c::ADD_FRIEND, w.into_inner())
            }
            ClientMessage::RemoveFriend { index } => {
                let mut w = PacketWriter::new();
                w.i32(*index);
                framed(ids::c::REMOVE_FRIEND, w.into_inner())
            }
            ClientMessage::RefreshFriends => framed(ids::c::REFRESH_FRIENDS, Vec::new()),
            ClientMessage::RequestGameData { map_file } => {
                let mut w = PacketWriter::new();
                w.string(map_file);
                framed(ids::c::REQUEST_GAME_DATA, w.into_inner())
            }
            ClientMessage::AddMemo { index, memo } => {
                let mut w = PacketWriter::new();
                w.i32(*index);
                w.string(memo);
                framed(ids::c::ADD_MEMO, w.into_inner())
            }
            ClientMessage::RequestMapInfo { map_index } => {
                let mut w = PacketWriter::new();
                w.i32(*map_index);
                framed(ids::c::REQUEST_MAP_INFO, w.into_inner())
            }
            ClientMessage::SearchMap { text } => {
                let mut w = PacketWriter::new();
                w.string(text);
                framed(ids::c::SEARCH_MAP, w.into_inner())
            }
            ClientMessage::RequestGuildInfo { kind } => {
                let mut w = PacketWriter::new();
                w.u8(*kind);
                framed(ids::c::REQUEST_GUILD_INFO, w.into_inner())
            }
            ClientMessage::GuildNameReturn { name } => {
                let mut w = PacketWriter::new();
                w.string(name);
                framed(ids::c::GUILD_NAME_RETURN, w.into_inner())
            }
            ClientMessage::GuildWarReturn { name } => {
                let mut w = PacketWriter::new();
                w.string(name);
                framed(ids::c::GUILD_WAR_RETURN, w.into_inner())
            }
            ClientMessage::EditGuildNotice { notice } => {
                let mut w = PacketWriter::new();
                w.i32(notice.len() as i32);
                for line in notice {
                    w.string(line);
                }
                framed(ids::c::EDIT_GUILD_NOTICE, w.into_inner())
            }
            ClientMessage::TeleportToNpc { object_id } => {
                let mut w = PacketWriter::new();
                w.u32(*object_id);
                framed(ids::c::TELEPORT_TO_NPC, w.into_inner())
            }
            ClientMessage::TeleportTo { x, y } => {
                let mut w = PacketWriter::new();
                w.i32(*x); w.i32(*y);
                framed(ids::c::TELEPORT_TO, w.into_inner())
            }
            ClientMessage::SendMail { name, message, gold, items_idx, stamped } => {
                let mut w = PacketWriter::new();
                w.string(name); w.string(message); w.u32(*gold);
                for i in 0..5 { w.u64(items_idx.get(i).copied().unwrap_or(0)); }
                w.bool(*stamped);
                framed(ids::c::SEND_MAIL, w.into_inner())
            }
            ClientMessage::ReadMail { mail_id } => {
                let mut w = PacketWriter::new();
                w.u64(*mail_id);
                framed(ids::c::READ_MAIL, w.into_inner())
            }
            ClientMessage::CollectParcel { mail_id } => {
                let mut w = PacketWriter::new();
                w.u64(*mail_id);
                framed(ids::c::COLLECT_PARCEL, w.into_inner())
            }
            ClientMessage::DeleteMail { mail_id } => {
                let mut w = PacketWriter::new();
                w.u64(*mail_id);
                framed(ids::c::DELETE_MAIL, w.into_inner())
            }
            ClientMessage::LockMail { mail_id, lock } => {
                let mut w = PacketWriter::new();
                w.u64(*mail_id); w.bool(*lock);
                framed(ids::c::LOCK_MAIL, w.into_inner())
            }
            ClientMessage::MailCost { gold, items_idx, stamped } => {
                let mut w = PacketWriter::new();
                w.u32(*gold);
                for i in 0..5 { w.u64(items_idx.get(i).copied().unwrap_or(0)); }
                w.bool(*stamped);
                framed(ids::c::MAIL_COST, w.into_inner())
            }
            ClientMessage::DepositTradeItem { from, to } => {
                let mut w = PacketWriter::new();
                w.i32(*from);
                w.i32(*to);
                framed(ids::c::DEPOSIT_TRADE_ITEM, w.into_inner())
            }
            ClientMessage::RetrieveTradeItem { from, to } => {
                let mut w = PacketWriter::new();
                w.i32(*from);
                w.i32(*to);
                framed(ids::c::RETRIEVE_TRADE_ITEM, w.into_inner())
            }
            ClientMessage::ChangeTrade { allow } => {
                let mut w = PacketWriter::new();
                w.bool(*allow);
                framed(ids::c::CHANGE_TRADE, w.into_inner())
            }
            ClientMessage::TradeRequest => framed(ids::c::TRADE_REQUEST, Vec::new()),
            ClientMessage::TradeReply { accept } => {
                let mut w = PacketWriter::new();
                w.bool(*accept);
                framed(ids::c::TRADE_REPLY, w.into_inner())
            }
            ClientMessage::TradeGold { amount } => {
                let mut w = PacketWriter::new();
                w.u32(*amount);
                framed(ids::c::TRADE_GOLD, w.into_inner())
            }
            ClientMessage::TradeConfirm { locked } => {
                let mut w = PacketWriter::new();
                w.bool(*locked);
                framed(ids::c::TRADE_CONFIRM, w.into_inner())
            }
            ClientMessage::TradeCancel => framed(ids::c::TRADE_CANCEL, Vec::new()),
            ClientMessage::BuyItem { item_index, count, panel_type } => {
                let mut w = PacketWriter::new();
                w.u64(*item_index);
                w.u16(*count);
                w.u8(*panel_type);
                framed(ids::c::BUY_ITEM, w.into_inner())
            }
            ClientMessage::SellItem { unique_id, count } => {
                let mut w = PacketWriter::new();
                w.u64(*unique_id);
                w.u16(*count);
                framed(ids::c::SELL_ITEM, w.into_inner())
            }
            ClientMessage::RepairItem { unique_id } => {
                let mut w = PacketWriter::new();
                w.u64(*unique_id);
                framed(ids::c::REPAIR_ITEM, w.into_inner())
            }
            ClientMessage::SRepairItem { unique_id } => {
                let mut w = PacketWriter::new();
                w.u64(*unique_id);
                framed(ids::c::S_REPAIR_ITEM, w.into_inner())
            }
            ClientMessage::BuyItemBack { unique_id, count } => {
                let mut w = PacketWriter::new();
                w.u64(*unique_id);
                w.u16(*count);
                framed(ids::c::BUY_ITEM_BACK, w.into_inner())
            }
            ClientMessage::MoveItem { grid, from, to } => {
                let mut w = PacketWriter::new();
                w.u8(*grid);
                w.i32(*from);
                w.i32(*to);
                framed(ids::c::MOVE_ITEM, w.into_inner())
            }
            ClientMessage::MergeItem { grid_from, grid_to, id_from, id_to } => {
                let mut w = PacketWriter::new();
                w.u8(*grid_from);
                w.u8(*grid_to);
                w.u64(*id_from);
                w.u64(*id_to);
                framed(ids::c::MERGE_ITEM, w.into_inner())
            }
            ClientMessage::SplitItem { grid, unique_id, count } => {
                let mut w = PacketWriter::new();
                w.u8(*grid);
                w.u64(*unique_id);
                w.u16(*count);
                framed(ids::c::SPLIT_ITEM, w.into_inner())
            }
            ClientMessage::SortInventory => framed(ids::c::SORT_INVENTORY, Vec::new()),
            ClientMessage::RefreshInventory => framed(ids::c::REFRESH_INVENTORY, Vec::new()),
            ClientMessage::ChangeAMode { mode } => {
                let mut w = PacketWriter::new();
                w.u8(*mode);
                framed(ids::c::CHANGE_A_MODE, w.into_inner())
            }
            ClientMessage::ChangePMode { mode } => {
                let mut w = PacketWriter::new();
                w.u8(*mode);
                framed(ids::c::CHANGE_P_MODE, w.into_inner())
            }
            ClientMessage::TownRevive => framed(ids::c::TOWN_REVIVE, Vec::new()),
            ClientMessage::StoreItem { from, to } => {
                let mut w = PacketWriter::new();
                w.i32(*from);
                w.i32(*to);
                framed(ids::c::STORE_ITEM, w.into_inner())
            }
            ClientMessage::TakeBackItem { from, to } => {
                let mut w = PacketWriter::new();
                w.i32(*from);
                w.i32(*to);
                framed(ids::c::TAKE_BACK_ITEM, w.into_inner())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_packets_roundtrip() {
        let mut buffer = Vec::new();
        buffer.extend(ClientMessage::Login {
            account: "测试账号".to_string(),
            password: "pass123".to_string(),
            nonce: "nonce-1".to_string(),
        }.encode());
        buffer.extend(ClientMessage::Walk { direction: 2 }.encode());

        let frames = take_frames(&mut buffer).unwrap();
        assert_eq!(frames.len(), 2);
        match decode_client(frames[0].0, &frames[0].1).unwrap().unwrap() {
            ClientMessage::Login { account, password, nonce } => {
                assert_eq!(account, "测试账号");
                assert_eq!(password, "pass123");
                assert_eq!(nonce, "nonce-1");
            }
            other => panic!("登录包解析错误：{other:?}"),
        }
        assert!(matches!(
            decode_client(frames[1].0, &frames[1].1).unwrap().unwrap(),
            ClientMessage::Walk { direction: 2 }
        ));
    }

    #[test]
    fn combat_packets_roundtrip() {
        let mut buffer = Vec::new();
        buffer.extend(ClientMessage::Attack { direction: 2, spell: 0 }.encode());
        buffer.extend(ClientMessage::CallNpc {
            object_id: 42,
            key: "@main".to_string(),
        }.encode());
        buffer.extend(ServerMessage::ObjectMonster(ObjectMonsterPacket {
            object_id: 9,
            name: "沃玛战士".to_string(),
            image: 12,
            x: 100,
            y: 200,
            direction: 3,
            hp: 80,
            max_hp: 120,
            ..Default::default()
        }).encode());
        buffer.extend(ServerMessage::ObjectNpc(ObjectNpcPacket {
            object_id: 10,
            name: "比奇老兵".to_string(),
            image: 15,
            x: 288,
            y: 616,
            ..Default::default()
        }).encode());
        buffer.extend(ServerMessage::ObjectAttack {
            object_id: 9, x: 100, y: 200, direction: 2, spell: 0, level: 1, kind: 0,
        }.encode());
        buffer.extend(ServerMessage::DamageIndicator { damage: 17, kind: 0, object_id: 9 }.encode());
        buffer.extend(ServerMessage::NpcResponse { lines: vec!["你好".into(), "再见".into()] }.encode());

        let frames = take_frames(&mut buffer).unwrap();
        assert_eq!(frames.len(), 7);
        match decode_client(frames[0].0, &frames[0].1).unwrap().unwrap() {
            ClientMessage::Attack { direction, spell } => assert_eq!((direction, spell), (2, 0)),
            other => panic!("攻击包解析错误：{other:?}"),
        }
        match decode_server(frames[2].0, &frames[2].1).unwrap().unwrap() {
            ServerMessage::ObjectMonster(m) => {
                assert_eq!(m.name, "沃玛战士");
                assert_eq!((m.x, m.y), (100, 200));
                assert_eq!((m.hp, m.max_hp), (80, 120));
            }
            other => panic!("怪物包解析错误：{other:?}"),
        }
        match decode_server(frames[3].0, &frames[3].1).unwrap().unwrap() {
            ServerMessage::ObjectNpc(n) => assert_eq!(n.name, "比奇老兵"),
            other => panic!("NPC 包解析错误：{other:?}"),
        }
        assert!(matches!(
            decode_server(frames[6].0, &frames[6].1).unwrap().unwrap(),
            ServerMessage::NpcResponse { lines } if lines.len() == 2
        ));
    }

    #[test]
    fn range_attack_packets_roundtrip() {
        let request = ClientMessage::RangeAttack {
            direction: 2, x: 100, y: 200, target_id: 77, target_x: 105, target_y: 200,
        };
        let response = ServerMessage::ObjectRangeAttack {
            object_id: 5, x: 100, y: 200, direction: 2,
            target_id: 77, target_x: 105, target_y: 200, spell: 0,
        };
        let mut buffer = request.encode();
        buffer.extend(response.encode());
        let frames = take_frames(&mut buffer).unwrap();
        assert_eq!(frames.len(), 2);
        match decode_client(frames[0].0, &frames[0].1).unwrap().unwrap() {
            ClientMessage::RangeAttack { direction, x, y, target_id, target_x, target_y } => {
                assert_eq!((direction, x, y, target_id, target_x, target_y), (2, 100, 200, 77, 105, 200));
            }
            other => panic!("远程攻击请求解析错误：{other:?}"),
        }
        match decode_server(frames[1].0, &frames[1].1).unwrap().unwrap() {
            ServerMessage::ObjectRangeAttack { object_id, x, y, target_id, target_x, target_y, .. } => {
                assert_eq!((object_id, x, y, target_id, target_x, target_y), (5, 100, 200, 77, 105, 200));
            }
            other => panic!("远程攻击动画解析错误：{other:?}"),
        }
    }

    #[test]
    fn play_sound_packet_roundtrip() {
        let frame = ServerMessage::PlaySound { sound: 10156 }.encode();
        let frames = take_frames(&mut frame.clone()).unwrap();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].0, ids::s::PLAY_SOUND);
        match decode_server(frames[0].0, &frames[0].1).unwrap().unwrap() {
            ServerMessage::PlaySound { sound } => assert_eq!(sound, 10156),
            other => panic!("PlaySound 包解析错误：{other:?}"),
        }
    }

    #[test]
    fn game_data_packets_roundtrip() {
        // 请求包
        let req = ClientMessage::RequestGameData { map_file: "0".into() }.encode();
        let frames = take_frames(&mut req.clone()).unwrap();
        assert_eq!(frames[0].0, ids::c::REQUEST_GAME_DATA);
        match decode_client(frames[0].0, &frames[0].1).unwrap().unwrap() {
            ClientMessage::RequestGameData { map_file } => assert_eq!(map_file, "0"),
            other => panic!("请求数据包解析错误：{other:?}"),
        }

        // 三类下发批次
        let monster = MonsterDataView {
            id: 101, name: "稻草人".into(), image: 101, ai: 11, effect: 0,
            level: 7, view: 9, exp: 120, max_hp: 260, attack_speed: 2500, move_speed: 1800,
            min_ac: 1, max_ac: 3, min_mac: 0, max_mac: 1, min_dc: 2, max_dc: 5,
        };
        let monster_frame = ServerMessage::GameData(GameData {
            kind: game_data_kind::MONSTERS, chunk: 0, chunks: 1,
            monsters: vec![monster], items: vec![], spawns: vec![],
        }).encode();
        let frames = take_frames(&mut monster_frame.clone()).unwrap();
        assert_eq!(frames[0].0, ids::s::GAME_DATA);
        match decode_server(frames[0].0, &frames[0].1).unwrap().unwrap() {
            ServerMessage::GameData(data) => {
                assert_eq!(data.kind, game_data_kind::MONSTERS);
                assert_eq!(data.monsters.len(), 1);
                assert_eq!(data.monsters[0].name, "稻草人");
                assert_eq!(data.monsters[0].max_hp, 260);
            }
            other => panic!("怪物数据包解析错误：{other:?}"),
        }

        let item = ItemDataView {
            id: 1, name: "木剑".into(), kind: 1, grade: 0, image: 10, shape: 1,
            effect: 0, stack_size: 1, durability: 5, price: 100,
            required_type: 0, required_gender: 0, required_class: 0, required_level: 1,
            min_ac: 0, max_ac: 0, min_mac: 0, max_mac: 0,
            min_dc: 2, max_dc: 5, min_mc: 0, max_mc: 0, min_sc: 0, max_sc: 0,
        };
        let item_frame = ServerMessage::GameData(GameData {
            kind: game_data_kind::ITEMS, chunk: 0, chunks: 2,
            monsters: vec![], items: vec![item], spawns: vec![],
        }).encode();
        let frames = take_frames(&mut item_frame.clone()).unwrap();
        match decode_server(frames[0].0, &frames[0].1).unwrap().unwrap() {
            ServerMessage::GameData(data) => {
                assert_eq!(data.kind, game_data_kind::ITEMS);
                assert_eq!(data.chunks, 2);
                assert_eq!(data.items[0].name, "木剑");
                assert_eq!(data.items[0].max_dc, 5);
            }
            other => panic!("物品数据包解析错误：{other:?}"),
        }

        let spawn = SpawnPointView {
            map_file: "0".into(), x: 100, y: 200, monster_id: 101, count: 5,
            spread: 8, interval: 5, random_delay: 2, direction: 4, index: 1,
            respawn_ticks: 3, route: "BichonWall/Guard-NorthEast".into(),
        };
        let spawn_frame = ServerMessage::GameData(GameData {
            kind: game_data_kind::SPAWNS, chunk: 0, chunks: 1,
            monsters: vec![], items: vec![], spawns: vec![spawn],
        }).encode();
        let frames = take_frames(&mut spawn_frame.clone()).unwrap();
        match decode_server(frames[0].0, &frames[0].1).unwrap().unwrap() {
            ServerMessage::GameData(data) => {
                assert_eq!(data.kind, game_data_kind::SPAWNS);
                assert_eq!(data.spawns[0].x, 100);
                assert_eq!(data.spawns[0].monster_id, 101);
                assert_eq!(data.spawns[0].interval, 5);
                assert_eq!(data.spawns[0].random_delay, 2);
                assert_eq!(data.spawns[0].count, 5);
                assert_eq!(data.spawns[0].respawn_ticks, 3);
                assert_eq!(data.spawns[0].route, "BichonWall/Guard-NorthEast");
            }
            other => panic!("刷怪点数据包解析错误：{other:?}"),
        }
    }

    #[test]
    fn trade_packets_roundtrip() {
        // 客户端 -> 服务端
        let mut cbuf = Vec::new();
        cbuf.extend(ClientMessage::DepositTradeItem { from: 1, to: 2 }.encode());
        cbuf.extend(ClientMessage::RetrieveTradeItem { from: 2, to: 5 }.encode());
        cbuf.extend(ClientMessage::ChangeTrade { allow: false }.encode());
        cbuf.extend(ClientMessage::TradeRequest.encode());
        cbuf.extend(ClientMessage::TradeReply { accept: true }.encode());
        cbuf.extend(ClientMessage::TradeGold { amount: 1234 }.encode());
        cbuf.extend(ClientMessage::TradeConfirm { locked: true }.encode());
        cbuf.extend(ClientMessage::TradeCancel.encode());
        let frames = take_frames(&mut cbuf).unwrap();
        assert_eq!(frames.len(), 8);
        let ids_seen: Vec<i16> = frames.iter().map(|f| f.0).collect();
        assert_eq!(ids_seen, vec![
            ids::c::DEPOSIT_TRADE_ITEM, ids::c::RETRIEVE_TRADE_ITEM, ids::c::CHANGE_TRADE,
            ids::c::TRADE_REQUEST, ids::c::TRADE_REPLY, ids::c::TRADE_GOLD,
            ids::c::TRADE_CONFIRM, ids::c::TRADE_CANCEL,
        ]);
        // 包号与 C# ClientPacketIds 一致
        assert_eq!(ids_seen, vec![30, 31, 46, 96, 97, 98, 99, 100]);
        let decoded: Vec<ClientMessage> = frames.iter()
            .map(|(id, body)| decode_client(*id, body).unwrap().unwrap()).collect();
        assert!(matches!(decoded[0], ClientMessage::DepositTradeItem { from: 1, to: 2 }));
        assert!(matches!(decoded[1], ClientMessage::RetrieveTradeItem { from: 2, to: 5 }));
        assert!(matches!(decoded[2], ClientMessage::ChangeTrade { allow: false }));
        assert!(matches!(decoded[3], ClientMessage::TradeRequest));
        assert!(matches!(decoded[4], ClientMessage::TradeReply { accept: true }));
        assert!(matches!(decoded[5], ClientMessage::TradeGold { amount: 1234 }));
        assert!(matches!(decoded[6], ClientMessage::TradeConfirm { locked: true }));
        assert!(matches!(decoded[7], ClientMessage::TradeCancel));

        // 服务端 -> 客户端
        let item = UserItemView {
            unique_id: 7001, item_index: 221, name: "木剑".into(), image: 10,
            count: 1, current_dura: 4, max_dura: 5, grade: 0, shape: 1, effect: 0,
            ..Default::default()
        };
        let mut sbuf = Vec::new();
        sbuf.extend(ServerMessage::DepositTradeItem { from: 1, to: 2, success: true }.encode());
        sbuf.extend(ServerMessage::RetrieveTradeItem { from: 2, to: 5, success: false }.encode());
        sbuf.extend(ServerMessage::LoseGold { gold: 500 }.encode());
        sbuf.extend(ServerMessage::TradeRequest { name: "甲".into() }.encode());
        sbuf.extend(ServerMessage::TradeAccept { name: "乙".into() }.encode());
        sbuf.extend(ServerMessage::TradeGold { amount: 300 }.encode());
        sbuf.extend(ServerMessage::TradeItem {
            trade_items: vec![Some(item.clone()), None, None, None, None],
        }.encode());
        sbuf.extend(ServerMessage::TradeConfirm.encode());
        sbuf.extend(ServerMessage::TradeCancel { unlock: true }.encode());
        let frames = take_frames(&mut sbuf).unwrap();
        assert_eq!(frames.len(), 9);
        let ids_seen: Vec<i16> = frames.iter().map(|f| f.0).collect();
        assert_eq!(ids_seen, vec![50, 51, 68, 192, 193, 194, 195, 196, 197]);
        let decoded: Vec<ServerMessage> = frames.iter()
            .map(|(id, body)| decode_server(*id, body).unwrap().unwrap()).collect();
        assert!(matches!(decoded[0], ServerMessage::DepositTradeItem { from: 1, to: 2, success: true }));
        assert!(matches!(decoded[1], ServerMessage::RetrieveTradeItem { from: 2, to: 5, success: false }));
        assert!(matches!(decoded[2], ServerMessage::LoseGold { gold: 500 }));
        assert!(matches!(&decoded[3], ServerMessage::TradeRequest { name } if name == "甲"));
        assert!(matches!(&decoded[4], ServerMessage::TradeAccept { name } if name == "乙"));
        assert!(matches!(decoded[5], ServerMessage::TradeGold { amount: 300 }));
        match &decoded[6] {
            ServerMessage::TradeItem { trade_items } => {
                assert_eq!(trade_items.len(), 5);
                let got = trade_items[0].as_ref().expect("首格应有物品");
                assert_eq!(got.unique_id, 7001);
                assert_eq!(got.name, "木剑");
                assert_eq!(got.current_dura, 4);
                assert!(trade_items[1].is_none());
            }
            other => panic!("TradeItem 解析错误：{other:?}"),
        }
        assert!(matches!(decoded[7], ServerMessage::TradeConfirm));
        assert!(matches!(decoded[8], ServerMessage::TradeCancel { unlock: true }));
    }

    #[test]
    fn item_and_magic_packets_roundtrip() {
        let mut buffer = Vec::new();
        buffer.extend(ClientMessage::PickUp { object_id: 77 }.encode());
        buffer.extend(ClientMessage::UseItem { unique_id: 9001 }.encode());
        buffer.extend(ClientMessage::DropItem { unique_id: 9001, count: 3 }.encode());
        buffer.extend(ClientMessage::EquipItem { grid: 0, unique_id: 9001, to: 0 }.encode());
        buffer.extend(ClientMessage::RemoveItem { grid: 0, unique_id: 9001, to: 3 }.encode());
        buffer.extend(ClientMessage::MagicKey { spell: 31, key: 5, old_key: 2 }.encode());
        buffer.extend(ClientMessage::Magic {
            object_id: 5, spell: 31, direction: 2, target_id: 8,
            x: 300, y: 620, spell_target_lock: true,
        }.encode());
        buffer.extend(ServerMessage::GainedItem(UserItemView {
            unique_id: 9001, item_index: 658, name: "金创药(小)".into(),
            image: 12, count: 3, current_dura: 20, max_dura: 20, grade: 2,
            shape: 0, effect: 0, ..Default::default()
        }).encode());
        buffer.extend(ServerMessage::EquippedItem {
            slot: 1,
            item: UserItemView {
                unique_id: 9002, item_index: 45, name: "天龙不死圣铠".into(),
                image: 595, count: 1, current_dura: 30, max_dura: 30, grade: 5,
                shape: 10, effect: 2, ..Default::default()
            },
        }.encode());
        buffer.extend(ServerMessage::PlayerUpdate {
            object_id: 5, weapon: 13, weapon_effect: 0, armour: 10, wing_effect: 2,
        }.encode());
        buffer.extend(ServerMessage::ObjectItem(ObjectItemPacket {
            object_id: 77, name: "青铜剑".into(), name_colour: -1,
            x: 300, y: 620, image: 54, grade: 2, from_monster: true,
        }).encode());
        buffer.extend(ServerMessage::NewMagic(ClientMagicView {
            spell: 31, name: "火球术".into(), level: 1, experience: 0,
            icon: 81, base_cost: 5, level_cost: 2, range: 9,
            key: 1, need1: 100, need2: 200, need3: 300, level1: 1, level2: 2, level3: 3,
        }).encode());
        buffer.extend(ServerMessage::Magic {
            spell: 31, target_id: 8, x: 300, y: 620, cast: true, level: 3,
            secondary_target_ids: vec![9, 10],
        }.encode());
        buffer.extend(ServerMessage::MagicDelay { object_id: 5, spell: 31, delay: 1800 }.encode());
        buffer.extend(ServerMessage::ObjectMagic {
            object_id: 5, x: 300, y: 620, direction: 2, spell: 31, target_id: 8,
            target_x: 301, target_y: 621, cast: true, level: 2, self_broadcast: true,
            secondary_target_ids: vec![11],
        }.encode());
        buffer.extend(ServerMessage::DeleteItem { unique_id: 9001, count: 3 }.encode());

        let frames = take_frames(&mut buffer).unwrap();
        assert_eq!(frames.len(), 16);
        assert!(matches!(
            decode_client(frames[0].0, &frames[0].1).unwrap().unwrap(),
            ClientMessage::PickUp { object_id: 77 }
        ));
        assert!(matches!(
            decode_client(frames[5].0, &frames[5].1).unwrap().unwrap(),
            ClientMessage::MagicKey { spell: 31, key: 5, old_key: 2 }
        ));
        assert!(matches!(
            decode_client(frames[6].0, &frames[6].1).unwrap().unwrap(),
            ClientMessage::Magic {
                object_id: 5, spell: 31, direction: 2, target_id: 8,
                x: 300, y: 620, spell_target_lock: true,
            }
        ));
        match decode_server(frames[7].0, &frames[7].1).unwrap().unwrap() {
            ServerMessage::GainedItem(item) => {
                assert_eq!(item.unique_id, 9001);
                assert_eq!(item.name, "金创药(小)");
                assert_eq!(item.count, 3);
                assert_eq!((item.shape, item.effect), (0, 0));
            }
            other => panic!("GainedItem 解析错误：{other:?}"),
        }
        match decode_server(frames[8].0, &frames[8].1).unwrap().unwrap() {
            ServerMessage::EquippedItem { slot, item } => {
                assert_eq!(slot, 1);
                assert_eq!(item.name, "天龙不死圣铠");
                assert_eq!((item.shape, item.effect), (10, 2), "装备外观列应随物品下发");
            }
            other => panic!("EquippedItem 解析错误：{other:?}"),
        }
        match decode_server(frames[9].0, &frames[9].1).unwrap().unwrap() {
            ServerMessage::PlayerUpdate { object_id, weapon, weapon_effect, armour, wing_effect } => {
                assert_eq!((object_id, weapon, weapon_effect, armour, wing_effect),
                    (5, 13, 0, 10, 2));
            }
            other => panic!("PlayerUpdate 解析错误：{other:?}"),
        }
        match decode_server(frames[10].0, &frames[10].1).unwrap().unwrap() {
            ServerMessage::ObjectItem(item) => {
                assert_eq!(item.object_id, 77);
                assert_eq!((item.x, item.y), (300, 620));
                assert!(item.from_monster);
            }
            other => panic!("ObjectItem 解析错误：{other:?}"),
        }
        match decode_server(frames[11].0, &frames[11].1).unwrap().unwrap() {
            ServerMessage::NewMagic(magic) => {
                assert_eq!(magic.spell, 31);
                assert_eq!(magic.name, "火球术");
                assert_eq!((magic.key, magic.need1, magic.need3, magic.level3),
                    (1, 100, 300, 3), "技能绑定键与升级需求应随包收发");
            }
            other => panic!("NewMagic 解析错误：{other:?}"),
        }
        assert!(matches!(
            decode_server(frames[12].0, &frames[12].1).unwrap().unwrap(),
            ServerMessage::Magic {
                spell: 31, target_id: 8, x: 300, y: 620, cast: true, level: 3, ref secondary_target_ids,
            } if secondary_target_ids == &vec![9, 10]
        ));
        assert!(matches!(
            decode_server(frames[13].0, &frames[13].1).unwrap().unwrap(),
            ServerMessage::MagicDelay { object_id: 5, spell: 31, delay: 1800 }
        ));
        assert!(matches!(
            decode_server(frames[14].0, &frames[14].1).unwrap().unwrap(),
            ServerMessage::ObjectMagic {
                object_id: 5, x: 300, y: 620, direction: 2, spell: 31, target_id: 8,
                target_x: 301, target_y: 621, cast: true, level: 2, self_broadcast: true,
                ref secondary_target_ids,
            } if secondary_target_ids == &vec![11]
        ));
        assert!(matches!(
            decode_server(frames[15].0, &frames[15].1).unwrap().unwrap(),
            ServerMessage::DeleteItem { unique_id: 9001, count: 3 }
        ));
    }

    #[test]
    fn object_player_carries_paperdoll_appearance() {
        let mut buffer = ServerMessage::ObjectPlayer(ObjectPlayerPacket {
            object_id: 12, name: "另一个玩家".into(), class_id: 2, gender: 1, level: 22,
            x: 100, y: 200, direction: 3, hair: 2, weapon: 5, weapon_effect: 1,
            armour: 7, wing_effect: 3,
        }).encode();
        let frames = take_frames(&mut buffer).unwrap();
        assert_eq!(frames.len(), 1);
        match decode_server(frames[0].0, &frames[0].1).unwrap().unwrap() {
            ServerMessage::ObjectPlayer(p) => {
                assert_eq!((p.class_id, p.gender, p.level), (2, 1, 22));
                assert_eq!((p.hair, p.weapon, p.weapon_effect, p.armour, p.wing_effect),
                    (2, 5, 1, 7, 3), "外观字段应随 ObjectPlayer 一起收发");
            }
            other => panic!("ObjectPlayer 解析错误：{other:?}"),
        }
    }

    #[test]
    fn special_effect_packets_roundtrip() {
        let mut buffer = Vec::new();
        buffer.extend(ServerMessage::CharacterStats(CharacterStatsView {
            max_hp: 180, max_mp: 140, min_dc: 5, max_dc: 12,
            min_mc: 6, max_mc: 11, min_sc: 2, max_sc: 4,
            min_ac: 3, max_ac: 7, luck: 2, crit: 8, lifesteal: 5, gold: 900,
            min_mac: 1, max_mac: 6, attack_speed: 4, accuracy: 9, agility: 12,
            crit_damage: 10, magic_resist: 2, poison_resist: 3,
            health_recovery: 4, spell_recovery: 5, poison_recovery: 6,
            holy: 7, freezing: 8, poison_attack: 9,
            bag_weight: 120, wear_weight: 45, hand_weight: 18,
            cur_bag_weight: 20, cur_wear_weight: 12, cur_hand_weight: 10,
            max_experience: 2500, exp: 1200, bag_slots: 86, free_slots: 80,
        }).encode());
        buffer.extend(ServerMessage::GainGold { amount: 120, total: 1020 }.encode());
        buffer.extend(ServerMessage::ObjectGold {
            object_id: 88, amount: 120, x: 300, y: 620,
        }.encode());
        buffer.extend(ServerMessage::ObjectEffect {
            object_id: 77, effect: 11, effect_type: 0, delay_time: 0, time: 0,
        }.encode());

        let frames = take_frames(&mut buffer).unwrap();
        assert_eq!(frames.len(), 4);
        match decode_server(frames[0].0, &frames[0].1).unwrap().unwrap() {
            ServerMessage::CharacterStats(stats) => {
                assert_eq!(stats.max_hp, 180);
                assert_eq!(stats.luck, 2);
                assert_eq!(stats.gold, 900);
                assert_eq!((stats.min_mac, stats.max_mac, stats.attack_speed), (1, 6, 4));
                assert_eq!((stats.accuracy, stats.agility, stats.crit_damage), (9, 12, 10));
                assert_eq!((stats.magic_resist, stats.poison_attack, stats.holy), (2, 9, 7));
                assert_eq!((stats.bag_weight, stats.cur_bag_weight, stats.hand_weight), (120, 20, 18));
                assert_eq!((stats.max_experience, stats.exp, stats.bag_slots, stats.free_slots),
                    (2500, 1200, 86, 80));
            }
            other => panic!("角色属性包解析错误：{other:?}"),
        }
        assert!(matches!(
            decode_server(frames[1].0, &frames[1].1).unwrap().unwrap(),
            ServerMessage::GainGold { amount: 120, total: 1020 }
        ));
        match decode_server(frames[2].0, &frames[2].1).unwrap().unwrap() {
            ServerMessage::ObjectGold { object_id, amount, .. } => {
                assert_eq!((object_id, amount), (88, 120));
            }
            other => panic!("金币包解析错误：{other:?}"),
        }
        assert!(matches!(
            decode_server(frames[3].0, &frames[3].1).unwrap().unwrap(),
            ServerMessage::ObjectEffect { object_id: 77, effect: 11, effect_type: 0, delay_time: 0, time: 0 }
        ));
    }

    #[test]
    fn server_packets_roundtrip() {
        let packet = ServerMessage::UserInformation(UserInfoPacket {
            object_id: 7,
            real_id: 1,
            name: "测试侠".to_string(),
            class_id: 0,
            gender: 1,
            level: 12,
            x: 288,
            y: 616,
            direction: 3,
            hair: 2,
            hp: 120,
            mp: 80,
            experience: 100,
            max_experience: 200,
            gold: 0,
            credit: 0,
        });
        let bytes = packet.encode();
        let frames = take_frames(&mut bytes.clone()).unwrap();
        assert_eq!(frames.len(), 1);
        match decode_server(frames[0].0, &frames[0].1).unwrap().unwrap() {
            ServerMessage::UserInformation(info) => {
                assert_eq!(info.name, "测试侠");
                assert_eq!((info.x, info.y), (288, 616));
                assert_eq!(info.level, 12);
            }
            other => panic!("角色包解析错误：{other:?}"),
        }
    }

    fn client_roundtrip(message: ClientMessage) -> ClientMessage {
        let bytes = message.encode();
        let frames = take_frames(&mut bytes.clone()).unwrap();
        decode_client(frames[0].0, &frames[0].1).unwrap().unwrap()
    }

    fn server_roundtrip(message: ServerMessage) -> ServerMessage {
        let bytes = message.encode();
        let frames = take_frames(&mut bytes.clone()).unwrap();
        decode_server(frames[0].0, &frames[0].1).unwrap().unwrap()
    }

    #[test]
    fn social_client_packets_roundtrip() {
        let cases = vec![
            ClientMessage::SwitchGroup { allow: false },
            ClientMessage::AddMember { name: "队友甲".into() },
            ClientMessage::DelMember { name: "队友乙".into() },
            ClientMessage::GroupInvite { accept: true },
            ClientMessage::MarriageRequest { name: "心上人".into() },
            ClientMessage::MarriageReply { accept: false },
            ClientMessage::ChangeMarriage,
            ClientMessage::DivorceRequest,
            ClientMessage::AddMentor { name: "师父".into() },
            ClientMessage::AllowMentor,
            ClientMessage::CancelMentor,
            ClientMessage::AddFriend { name: "好友A".into(), blocked: false },
            ClientMessage::AddFriend { name: "黑名单B".into(), blocked: true },
            ClientMessage::RemoveFriend { index: 7 },
            ClientMessage::RefreshFriends,
            ClientMessage::AddMemo { index: 3, memo: "一起打宝".into() },
            ClientMessage::RequestMapInfo { map_index: 3 },
            ClientMessage::SearchMap { text: "比奇".into() },
            ClientMessage::RequestGuildInfo { kind: 0 },
            ClientMessage::GuildNameReturn { name: "天下会".into() },
            ClientMessage::EditGuildNotice { notice: vec!["一行".into(), "二行".into()] },
            ClientMessage::DivorceReply { accept: true },
            ClientMessage::MentorReply { accept: false },
            ClientMessage::TeleportToNpc { object_id: 77 },
            ClientMessage::TeleportTo { x: 288, y: 616 },
            ClientMessage::SendMail { name: "好友A".into(), message: "你好".into(),
                                      gold: 100, items_idx: vec![1, 0, 0, 0, 0], stamped: true },
            ClientMessage::ReadMail { mail_id: 9 },
            ClientMessage::CollectParcel { mail_id: 9 },
            ClientMessage::DeleteMail { mail_id: 8 },
            ClientMessage::LockMail { mail_id: 7, lock: true },
            ClientMessage::MailCost { gold: 0, items_idx: vec![0; 5], stamped: false },
        ];
        for case in cases {
            let expected = format!("{case:?}");
            assert_eq!(format!("{:?}", client_roundtrip(case)), expected);
        }
    }

    #[test]
    fn social_server_packets_roundtrip() {
        let friends = vec![
            FriendView { index: 1, name: "好友A".into(), memo: "备注".into(),
                         blocked: false, online: true },
            FriendView { index: 2, name: "黑名单B".into(), memo: String::new(),
                         blocked: true, online: false },
        ];
        let cases = vec![
            ServerMessage::SwitchGroup { allow: true },
            ServerMessage::DeleteGroup,
            ServerMessage::DeleteMember { name: "队友乙".into() },
            ServerMessage::GroupInvite { name: "队长".into() },
            ServerMessage::AddMember { name: "队友甲".into() },
            ServerMessage::FriendUpdate { friends },
            ServerMessage::LoverUpdate { name: "伴侣".into(), date: 1_700_000_000,
                                         map_name: "比奇省".into(), married_days: 12 },
            ServerMessage::MentorUpdate { name: "师父".into(), level: 40,
                                         online: true, mentee_exp: 123456 },
            ServerMessage::SearchMapResult { map_index: 3, npc_index: 42 },
            ServerMessage::GuildNameRequest,
            ServerMessage::GuildNoticeChange { notice: vec!["公告一".into(), "公告二".into()] },
            ServerMessage::MarriageRequest { name: "求婚者".into() },
            ServerMessage::DivorceRequest { name: "伴侣".into() },
            ServerMessage::MentorRequest { name: "徒弟".into(), level: 22 },
            ServerMessage::MailSendRequest,
            ServerMessage::MailSent { result: 0 },
            ServerMessage::ParcelCollected { result: 1 },
            ServerMessage::MailCost { cost: 1000 },
        ];
        for case in cases {
            let expected = format!("{case:?}");
            assert_eq!(format!("{:?}", server_roundtrip(case)), expected);
        }
    }

    #[test]
    fn bigmap_and_guild_data_packets_roundtrip() {
        let info = MapRecordView {
            title: "比奇省".into(), width: 600, height: 400, big_map: 1,
            movements: vec![MapMovementView { destination: 3, title: "去盟重".into(),
                                              x: 100, y: 200, icon: 5 }],
            npcs: vec![MapNpcView {
                index: 9, file_name: "00Npc".into(), name: "比奇_铁匠".into(),
                map_index: 0, x: 333, y: 270, image: 3, rate: 100,
                show_on_big_map: true, big_map_icon: 2, object_id: 77,
                icon: 4, can_teleport_to: false,
            }],
        };
        let message = ServerMessage::NewMapInfo { map_index: 0, info };
        let expected = format!("{message:?}");
        assert_eq!(format!("{:?}", server_roundtrip(message)), expected);

        let setup = WorldMapSetupView {
            enabled: true,
            icons: vec![WorldMapIconView { image_index: 1, title: "比奇".into(), map_index: 0 }],
        };
        let message = ServerMessage::WorldMapSetupInfo { setup, teleport_to_npc_cost: 1000 };
        let expected = format!("{message:?}");
        assert_eq!(format!("{:?}", server_roundtrip(message)), expected);

        let ranks = vec![GuildRankView {
            name: "会长".into(), options: 255, index: 0,
            members: vec![GuildMemberView { name: "会长甲".into(), id: 1,
                                             last_login: 0, has_voted: false, online: true }],
        }];
        let message = ServerMessage::GuildMemberChange {
            name: String::new(), rank_index: 0, status: 255, ranks,
        };
        let expected = format!("{message:?}");
        assert_eq!(format!("{:?}", server_roundtrip(message)), expected);

        let status = GuildStatusView {
            guild_name: "天下会".into(), guild_rank_name: "会长".into(), level: 2,
            experience: 100, max_experience: 1000, gold: 5000, spare_points: 1,
            member_count: 1, max_members: 50, voting: false, item_count: 0,
            buff_count: 0, my_options: 255, my_rank_id: 0,
        };
        let message = ServerMessage::GuildStatus(status);
        let expected = format!("{message:?}");
        assert_eq!(format!("{:?}", server_roundtrip(message)), expected);
    }

    #[test]
    fn mail_view_packet_roundtrip() {
        let mail = MailView {
            mail_id: 42,
            sender_name: "好友A".into(),
            message: "送你一把武器".into(),
            opened: false,
            locked: false,
            can_reply: true,
            collected: false,
            date_sent: 1_700_000_000,
            gold: 500,
            items: vec![UserItemView {
                unique_id: 3, item_index: 5, name: "木剑".into(), image: 1,
                count: 1, current_dura: 100, max_dura: 100, grade: 1,
                shape: 2, effect: 0, ..Default::default()
            }],
        };
        let message = ServerMessage::ReceiveMail { mails: vec![mail] };
        let expected = format!("{message:?}");
        assert_eq!(format!("{:?}", server_roundtrip(message)), expected);
    }

    #[test]
    fn map_changed_roundtrip() {
        let packet = ServerMessage::MapChanged {
            info: MapInfoPacket {
                map_index: 3,
                file_name: "3".into(),
                title: "盟重省".into(),
                mini_map: 3,
                big_map: 3,
                light: 2,
                lightning: true,
                fire: false,
                dark_light: 1,
                music: 5,
                weather: 32,
            },
            x: 330,
            y: 330,
            direction: 4,
        };
        let bytes = packet.encode();
        let frames = take_frames(&mut bytes.clone()).unwrap();
        match decode_server(frames[0].0, &frames[0].1).unwrap().unwrap() {
            ServerMessage::MapChanged { info, x, y, direction } => {
                assert_eq!(info.file_name, "3");
                assert_eq!(info.title, "盟重省");
                assert!(info.lightning);
                assert_eq!((x, y, direction), (330, 330, 4));
            }
            other => panic!("换图包解析错误：{other:?}"),
        }
    }

    #[test]
    fn shop_magic_level_roundtrip() {
        let item = UserItemView {
            unique_id: 9,
            item_index: 658,
            name: "金创药(小)".into(),
            image: 10,
            count: 3,
            current_dura: 0,
            max_dura: 0,
            grade: 1,
            shape: 2,
            effect: 3,
            ..Default::default()
        };
        let mut sbuf = Vec::new();
        sbuf.extend(ServerMessage::NpcGoods {
            items: vec![item],
            rate: 1.25,
            panel_type: 0,
            hide_added_stats: false,
        }.encode());
        sbuf.extend(ServerMessage::NpcSell.encode());
        sbuf.extend(ServerMessage::NpcRepair { rate: 1.5 }.encode());
        sbuf.extend(ServerMessage::NpcSRepair { rate: 2.0 }.encode());
        sbuf.extend(ServerMessage::SellItem { unique_id: 7, count: 2, success: true }.encode());
        sbuf.extend(ServerMessage::RepairItem { unique_id: 8 }.encode());
        sbuf.extend(ServerMessage::ItemRepaired { unique_id: 8, max_dura: 100, current_dura: 100 }.encode());
        sbuf.extend(ServerMessage::MagicLeveled { object_id: 5, spell: 12, level: 2, experience: 30 }.encode());
        sbuf.extend(ServerMessage::LevelChanged { level: 3, experience: 10, max_experience: 200 }.encode());
        sbuf.extend(ServerMessage::ObjectLeveled { object_id: 5 }.encode());
        sbuf.extend(ServerMessage::DuraChanged { unique_id: 8, current_dura: 80 }.encode());
        sbuf.extend(ServerMessage::GainedGold { gold: 120 }.encode());
        let frames = take_frames(&mut sbuf).unwrap();
        assert_eq!(frames.len(), 12);
        let ids: Vec<i16> = frames.iter().map(|f| f.0).collect();
        assert_eq!(ids, vec![102, 103, 104, 105, 111, 113, 114, 119, 87, 89, 76, 67]);
        let decoded: Vec<ServerMessage> = frames.iter()
            .map(|(id, body)| decode_server(*id, body).unwrap().unwrap()).collect();
        match &decoded[0] {
            ServerMessage::NpcGoods { items, rate, panel_type, hide_added_stats } => {
                assert_eq!(items.len(), 1);
                assert_eq!(items[0].name, "金创药(小)");
                assert_eq!(items[0].count, 3);
                assert!((*rate - 1.25).abs() < 1e-6);
                assert_eq!(*panel_type, 0);
                assert!(!*hide_added_stats);
            }
            other => panic!("NpcGoods 解析错误：{other:?}"),
        }
        assert!(matches!(decoded[1], ServerMessage::NpcSell));
        assert!(matches!(decoded[2], ServerMessage::NpcRepair { rate } if (rate - 1.5).abs() < 1e-6));
        assert!(matches!(decoded[3], ServerMessage::NpcSRepair { rate } if (rate - 2.0).abs() < 1e-6));
        assert!(matches!(decoded[4], ServerMessage::SellItem { unique_id: 7, count: 2, success: true }));
        assert!(matches!(decoded[5], ServerMessage::RepairItem { unique_id: 8 }));
        assert!(matches!(decoded[6], ServerMessage::ItemRepaired { unique_id: 8, max_dura: 100, current_dura: 100 }));
        assert!(matches!(decoded[7], ServerMessage::MagicLeveled { object_id: 5, spell: 12, level: 2, experience: 30 }));
        assert!(matches!(decoded[8], ServerMessage::LevelChanged { level: 3, experience: 10, max_experience: 200 }));
        assert!(matches!(decoded[9], ServerMessage::ObjectLeveled { object_id: 5 }));
        assert!(matches!(decoded[10], ServerMessage::DuraChanged { unique_id: 8, current_dura: 80 }));
        assert!(matches!(decoded[11], ServerMessage::GainedGold { gold: 120 }));

        let mut cbuf = Vec::new();
        cbuf.extend(ClientMessage::BuyItem { item_index: 3, count: 5, panel_type: 0 }.encode());
        cbuf.extend(ClientMessage::SellItem { unique_id: 7, count: 2 }.encode());
        cbuf.extend(ClientMessage::RepairItem { unique_id: 8 }.encode());
        cbuf.extend(ClientMessage::SRepairItem { unique_id: 9 }.encode());
        cbuf.extend(ClientMessage::BuyItemBack { unique_id: 10, count: 1 }.encode());
        let cframes = take_frames(&mut cbuf).unwrap();
        assert_eq!(cframes.iter().map(|f| f.0).collect::<Vec<_>>(), vec![51, 52, 54, 56, 55]);
        let cdec: Vec<ClientMessage> = cframes.iter()
            .map(|(id, body)| decode_client(*id, body).unwrap().unwrap()).collect();
        assert!(matches!(cdec[0], ClientMessage::BuyItem { item_index: 3, count: 5, panel_type: 0 }));
        assert!(matches!(cdec[1], ClientMessage::SellItem { unique_id: 7, count: 2 }));
        assert!(matches!(cdec[2], ClientMessage::RepairItem { unique_id: 8 }));
        assert!(matches!(cdec[3], ClientMessage::SRepairItem { unique_id: 9 }));
        assert!(matches!(cdec[4], ClientMessage::BuyItemBack { unique_id: 10, count: 1 }));
    }

    #[test]
    fn equip_remove_refresh_packets_match_csharp_layout() {
        // C# Shared/ClientPackets.cs:533,554 / ServerPackets.cs:1307,1364,4100
        // C# Enums.cs: ClientPacketIds 18/19, ServerPacketIds 38/40/148
        let uid = 0x0102_0304_0506_0708u64;
        let mut cbuf = Vec::new();
        cbuf.extend(ClientMessage::EquipItem { grid: 1, unique_id: uid, to: 2 }.encode());
        cbuf.extend(ClientMessage::RemoveItem { grid: 1, unique_id: uid, to: 7 }.encode());
        let frames = take_frames(&mut cbuf).unwrap();
        assert_eq!(frames.iter().map(|f| f.0).collect::<Vec<_>>(), vec![18, 19]);
        let mut expected_client = vec![1];
        expected_client.extend_from_slice(&uid.to_le_bytes());
        expected_client.extend_from_slice(&2i32.to_le_bytes());
        assert_eq!(frames[0].1, expected_client);
        let mut expected_remove = vec![1];
        expected_remove.extend_from_slice(&uid.to_le_bytes());
        expected_remove.extend_from_slice(&7i32.to_le_bytes());
        assert_eq!(frames[1].1, expected_remove);
        assert!(matches!(
            decode_client(18, &frames[0].1).unwrap(),
            Some(ClientMessage::EquipItem { grid: 1, unique_id, to: 2 }) if unique_id == uid
        ));
        assert!(matches!(
            decode_client(19, &frames[1].1).unwrap(),
            Some(ClientMessage::RemoveItem { grid: 1, unique_id, to: 7 }) if unique_id == uid
        ));

        let mut sbuf = Vec::new();
        sbuf.extend(ServerMessage::EquipItem { grid: 1, unique_id: 55, to: 0, success: true }.encode());
        sbuf.extend(ServerMessage::RemoveItem { grid: 1, unique_id: 55, to: 6, success: false }.encode());
        let sframes = take_frames(&mut sbuf).unwrap();
        assert_eq!(sframes.iter().map(|f| f.0).collect::<Vec<_>>(), vec![38, 40]);
        let mut expected_equip = vec![1];
        expected_equip.extend_from_slice(&55u64.to_le_bytes());
        expected_equip.extend_from_slice(&0i32.to_le_bytes());
        expected_equip.push(1);
        assert_eq!(sframes[0].1, expected_equip);
        let mut expected_sremove = vec![1];
        expected_sremove.extend_from_slice(&55u64.to_le_bytes());
        expected_sremove.extend_from_slice(&6i32.to_le_bytes());
        expected_sremove.push(0);
        assert_eq!(sframes[1].1, expected_sremove);
        assert!(matches!(
            decode_server(38, &sframes[0].1).unwrap(),
            Some(ServerMessage::EquipItem { grid: 1, unique_id: 55, to: 0, success: true })
        ));
        assert!(matches!(
            decode_server(40, &sframes[1].1).unwrap(),
            Some(ServerMessage::RemoveItem { grid: 1, unique_id: 55, to: 6, success: false })
        ));

        // C# UserItem.Save：SoulBoundId(i32) + Bools(u8: 0x01 Identified | 0x02 Cursed)
        // 与 Refine 之后的 WeddingRing(i32) 逐字节核对。
        let item = UserItemView {
            unique_id: 77,
            item_index: 1256,
            count: 1,
            current_dura: 50,
            max_dura: 50,
            soul_bound_id: 7,
            identified: true,
            cursed: true,
            wedding_ring: 9,
            ..Default::default()
        };
        let mut raw = Vec::new();
        raw.extend_from_slice(&77u64.to_le_bytes());
        raw.extend_from_slice(&1256i32.to_le_bytes());
        raw.extend_from_slice(&50u16.to_le_bytes());
        raw.extend_from_slice(&50u16.to_le_bytes());
        raw.extend_from_slice(&1u16.to_le_bytes());
        raw.extend_from_slice(&7i32.to_le_bytes());
        raw.push(0x03);
        raw.extend_from_slice(&2i32.to_le_bytes()); // Slots.Length
        raw.push(1); raw.push(1); // Slots[0] == null, Slots[1] == null
        raw.extend_from_slice(&0u16.to_le_bytes()); // GemCount
        raw.extend_from_slice(&0i32.to_le_bytes()); // Stats.Count
        raw.push(0); // Awake.Type
        raw.extend_from_slice(&0i32.to_le_bytes()); // Awake.Count
        raw.push(0); // RefinedValue
        raw.push(0); // RefineAdded
        raw.extend_from_slice(&0i32.to_le_bytes()); // RefineSuccessChance
        raw.extend_from_slice(&9i32.to_le_bytes()); // WeddingRing
        for _ in 0..5 { raw.push(0); } // ExpireInfo / RentalInformation / IsShopItem / SealedInfo / GMMade
        assert_eq!(encode_csharp_user_item(&item, 2), raw, "编码应与 C# UserItem.Save 一致");
        let mut reader = PacketReader::new(&raw);
        let parsed = decode_csharp_user_item(&mut reader).unwrap();
        assert_eq!(parsed.soul_bound_id, item.soul_bound_id);
        assert_eq!(parsed.identified, item.identified);
        assert_eq!(parsed.cursed, item.cursed);
        assert_eq!(parsed.wedding_ring, item.wedding_ring);
        assert_eq!(encode_csharp_user_item(&parsed, 2), raw);
        let refresh = ServerMessage::RefreshItem { item: parsed.clone(), slots_len: 2 };
        let frame = refresh.encode();
        assert_eq!(&frame[2..4], &(ids::s::REFRESH_ITEM as u16).to_le_bytes());
        assert_eq!(&frame[4..], raw.as_slice());
        assert_eq!(format!("{:?}", decode_server(ids::s::REFRESH_ITEM, &frame[4..]).unwrap()),
            format!("{:?}", Some(ServerMessage::RefreshItem { item: parsed, slots_len: 0 })));
    }

    #[test]
    fn inventory_grid_packets_match_csharp_layout() {
        // C# Shared/Enums.cs: ClientPacketIds 14/17/21/155, ServerPacketIds 37/39/44/45/282
        let mut cbuf = Vec::new();
        cbuf.extend(ClientMessage::MoveItem { grid: ids::grid_type::INVENTORY, from: 6, to: 7 }.encode());
        cbuf.extend(ClientMessage::MergeItem {
            grid_from: ids::grid_type::INVENTORY,
            grid_to: ids::grid_type::INVENTORY,
            id_from: 11,
            id_to: 12,
        }.encode());
        cbuf.extend(ClientMessage::SplitItem { grid: ids::grid_type::INVENTORY, unique_id: 13, count: 5 }.encode());
        cbuf.extend(ClientMessage::SortInventory.encode());
        let frames = take_frames(&mut cbuf).unwrap();
        assert_eq!(frames.iter().map(|f| f.0).collect::<Vec<_>>(), vec![14, 17, 21, 155]);
        assert_eq!(frames[0].1, vec![1, 6, 0, 0, 0, 7, 0, 0, 0]);
        assert_eq!(frames[1].1, vec![1, 1, 11, 0, 0, 0, 0, 0, 0, 0, 12, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(frames[2].1, vec![1, 13, 0, 0, 0, 0, 0, 0, 0, 5, 0]);
        assert!(frames[3].1.is_empty());
        let cdec: Vec<ClientMessage> = frames.iter()
            .map(|(id, body)| decode_client(*id, body).unwrap().unwrap()).collect();
        assert!(matches!(cdec[0], ClientMessage::MoveItem { grid: 1, from: 6, to: 7 }));
        assert!(matches!(cdec[1], ClientMessage::MergeItem { grid_from: 1, grid_to: 1, id_from: 11, id_to: 12 }));
        assert!(matches!(cdec[2], ClientMessage::SplitItem { grid: 1, unique_id: 13, count: 5 }));
        assert!(matches!(cdec[3], ClientMessage::SortInventory));

        let split_item = UserItemView {
            unique_id: 99,
            item_index: 317,
            count: 3,
            current_dura: 20,
            max_dura: 20,
            ..Default::default()
        };
        // 按 C# UserItem.Save 逐字段核对字节布局（Shared/Data/ItemData.cs:480）
        let mut expected = Vec::new();
        expected.extend_from_slice(&99u64.to_le_bytes());
        expected.extend_from_slice(&317i32.to_le_bytes());
        expected.extend_from_slice(&20u16.to_le_bytes());
        expected.extend_from_slice(&20u16.to_le_bytes());
        expected.extend_from_slice(&3u16.to_le_bytes());
        expected.extend_from_slice(&(-1i32).to_le_bytes());
        expected.push(0); // Bools
        expected.extend_from_slice(&0i32.to_le_bytes()); // Slots.Length
        expected.extend_from_slice(&0u16.to_le_bytes()); // GemCount
        expected.extend_from_slice(&0i32.to_le_bytes()); // Stats.Count
        expected.push(0); // Awake.Type
        expected.extend_from_slice(&0i32.to_le_bytes()); // Awake.listAwake.Count
        expected.push(0); // RefinedValue
        expected.push(0); // RefineAdded
        expected.extend_from_slice(&0i32.to_le_bytes()); // RefineSuccessChance
        expected.extend_from_slice(&(-1i32).to_le_bytes()); // WeddingRing
        expected.extend_from_slice(&[0, 0, 0, 0, 0]); // Expire/Rental/IsShopItem/Sealed/GMMade
        assert_eq!(encode_csharp_user_item(&split_item, 0), expected);

        let mut sbuf = Vec::new();
        sbuf.extend(ServerMessage::MoveItem { grid: 1, from: 6, to: 7, success: true }.encode());
        sbuf.extend(ServerMessage::MergeItem {
            grid_from: 1, grid_to: 1, id_from: 11, id_to: 12, success: false,
        }.encode());
        sbuf.extend(ServerMessage::SplitItem { item: Some(split_item.clone()), grid: 1 }.encode());
        sbuf.extend(ServerMessage::SplitItem1 { grid: 1, unique_id: 13, count: 5, success: true }.encode());
        sbuf.extend(ServerMessage::InventoryRefresh { items: vec![None, Some(split_item)] }.encode());
        let sframes = take_frames(&mut sbuf).unwrap();
        assert_eq!(sframes.iter().map(|f| f.0).collect::<Vec<_>>(), vec![37, 39, 44, 45, 282]);
        let sdec: Vec<ServerMessage> = sframes.iter()
            .map(|(id, body)| decode_server(*id, body).unwrap().unwrap()).collect();
        assert!(matches!(sdec[0], ServerMessage::MoveItem { grid: 1, from: 6, to: 7, success: true }));
        assert!(matches!(sdec[1], ServerMessage::MergeItem { success: false, .. }));
        match &sdec[2] {
            ServerMessage::SplitItem { item: Some(item), grid: 1 } => {
                assert_eq!(item.unique_id, 99);
                assert_eq!(item.item_index, 317);
                assert_eq!(item.count, 3);
            }
            other => panic!("S.SplitItem 解析错误：{other:?}"),
        }
        assert!(matches!(sdec[3], ServerMessage::SplitItem1 { grid: 1, unique_id: 13, count: 5, success: true }));
        match &sdec[4] {
            ServerMessage::InventoryRefresh { items } => {
                assert_eq!(items.len(), 2);
                assert!(items[0].is_none());
                assert_eq!(items[1].as_ref().unwrap().unique_id, 99);
            }
            other => panic!("S.InventoryRefresh 解析错误：{other:?}"),
        }
    }

    #[test]
    fn pk_and_revive_packets_match_csharp_layout() {
        // C# Shared/Enums.cs: ClientPacketIds 44/45/68, ServerPacketIds 62/63/80/82/83/136/137
        let mut cbuf = Vec::new();
        cbuf.extend(ClientMessage::ChangeAMode { mode: 5 }.encode());
        cbuf.extend(ClientMessage::ChangePMode { mode: 0 }.encode());
        cbuf.extend(ClientMessage::TownRevive.encode());
        let cframes = take_frames(&mut cbuf).unwrap();
        assert_eq!(cframes.iter().map(|f| f.0).collect::<Vec<_>>(), vec![44, 45, 68]);
        assert_eq!(cframes[0].1, vec![5]);
        assert_eq!(cframes[1].1, vec![0]);
        assert!(cframes[2].1.is_empty());
        let cdec: Vec<ClientMessage> = cframes.iter()
            .map(|(id, body)| decode_client(*id, body).unwrap().unwrap()).collect();
        assert!(matches!(cdec[0], ClientMessage::ChangeAMode { mode: 5 }));
        assert!(matches!(cdec[1], ClientMessage::ChangePMode { mode: 0 }));
        assert!(matches!(cdec[2], ClientMessage::TownRevive));

        let mut sbuf = Vec::new();
        sbuf.extend(ServerMessage::ChangeAMode { mode: 0 }.encode());
        sbuf.extend(ServerMessage::ChangePMode { mode: 3 }.encode());
        sbuf.extend(ServerMessage::Death { x: 848, y: 677, direction: 2 }.encode());
        sbuf.extend(ServerMessage::ColourChanged { name_colour: 0xFFFF_0000 }.encode());
        sbuf.extend(ServerMessage::ObjectColourChanged { object_id: 77, name_colour: 0xFF8B_4513 }.encode());
        sbuf.extend(ServerMessage::Revived.encode());
        sbuf.extend(ServerMessage::ObjectRevived { object_id: 77, effect: true }.encode());
        let sframes = take_frames(&mut sbuf).unwrap();
        assert_eq!(sframes.iter().map(|f| f.0).collect::<Vec<_>>(), vec![62, 63, 80, 82, 83, 136, 137]);
        assert_eq!(sframes[2].1, 848i32.to_le_bytes().iter().chain(677i32.to_le_bytes().iter())
            .copied().chain(std::iter::once(2u8)).collect::<Vec<_>>());
        assert_eq!(sframes[3].1, 0xFFFF_0000u32.to_le_bytes());
        assert_eq!(sframes[4].1.len(), 8);
        assert!(sframes[5].1.is_empty());
        assert_eq!(sframes[6].1, vec![77, 0, 0, 0, 1]);
        let sdec: Vec<ServerMessage> = sframes.iter()
            .map(|(id, body)| decode_server(*id, body).unwrap().unwrap()).collect();
        assert!(matches!(sdec[0], ServerMessage::ChangeAMode { mode: 0 }));
        assert!(matches!(sdec[1], ServerMessage::ChangePMode { mode: 3 }));
        assert!(matches!(sdec[2], ServerMessage::Death { x: 848, y: 677, direction: 2 }));
        assert!(matches!(sdec[3], ServerMessage::ColourChanged { name_colour: 0xFFFF_0000 }));
        assert!(matches!(sdec[4], ServerMessage::ObjectColourChanged { object_id: 77, name_colour: 0xFF8B_4513 }));
        assert!(matches!(sdec[5], ServerMessage::Revived));
        assert!(matches!(sdec[6], ServerMessage::ObjectRevived { object_id: 77, effect: true }));
    }

    #[test]
    fn use_item_and_remove_magic_packets_match_csharp_layout() {
        // C# Shared/ServerPackets.cs:1662 (UseItem) / 3391 (RemoveMagic)
        // C# Shared/Enums.cs: ServerPacketIds 52 / 118
        let uid = 0x1122_3344_5566_7788u64;
        let mut buf = Vec::new();
        buf.extend(ServerMessage::UseItem { unique_id: uid, success: true, grid: 1 }.encode());
        buf.extend(ServerMessage::UseItem { unique_id: uid, success: false, grid: 1 }.encode());
        buf.extend(ServerMessage::RemoveMagic { place_id: 3 }.encode());
        let frames = take_frames(&mut buf).unwrap();
        assert_eq!(frames.iter().map(|f| f.0).collect::<Vec<_>>(), vec![52, 52, 118]);
        let mut expected_ok = uid.to_le_bytes().to_vec();
        expected_ok.push(1);
        expected_ok.push(1);
        assert_eq!(frames[0].1, expected_ok);
        let mut expected_fail = uid.to_le_bytes().to_vec();
        expected_fail.push(0);
        expected_fail.push(1);
        assert_eq!(frames[1].1, expected_fail);
        assert_eq!(frames[2].1, 3i32.to_le_bytes());
        assert!(matches!(
            decode_server(52, &frames[0].1).unwrap(),
            Some(ServerMessage::UseItem { unique_id, success: true, grid: 1 }) if unique_id == uid
        ));
        assert!(matches!(
            decode_server(52, &frames[1].1).unwrap(),
            Some(ServerMessage::UseItem { unique_id, success: false, grid: 1 }) if unique_id == uid
        ));
        assert!(matches!(
            decode_server(118, &frames[2].1).unwrap(),
            Some(ServerMessage::RemoveMagic { place_id: 3 })
        ));
    }

    #[test]
    fn buff_and_effect_packets_match_csharp_byte_layout() {
        // 逐字节对齐 C# `Shared/ServerPackets.cs:3583-3626,4113-4180,5660-5710`
        // 与 `Shared/Data/ClientData.cs:616-632`（ClientBuff.Save）+ `Shared/Data/Stat.cs:42-50`（Stats.Save）。
        let mut buf = Vec::new();
        // AddBuff：Stats 按 Stat 升序（输入乱序也要归一），Value==0 的条目不落盘。
        buf.extend(ServerMessage::AddBuff(ClientBuffView {
            buff_type: 21,
            visible: true,
            object_id: 1001,
            expire_time: 60_000,
            infinite: false,
            paused: false,
            stats: vec![(7, 15), (0, 4), (1, 9), (6, 0)],
            values: vec![3, -2],
        }).encode());
        buf.extend(ServerMessage::RemoveBuff { buff_type: 21, object_id: 1001 }.encode());
        buf.extend(ServerMessage::PauseBuff { buff_type: 22, object_id: 1001, paused: true }.encode());
        buf.extend(ServerMessage::ObjectProjectile { spell: 28, source: 10, destination: 11 }.encode());
        buf.extend(ServerMessage::ObjectSpell {
            object_id: 5, x: 289, y: 617, spell: 39, direction: 4, param: true,
        }.encode());
        buf.extend(ServerMessage::SetConcentration { object_id: 7, enabled: true, interrupted: false }.encode());
        buf.extend(ServerMessage::SetElemental {
            object_id: 7, enabled: true, casted: false, value: 9, element_type: 2, exp_last: 100,
        }.encode());

        let frames = take_frames(&mut buf).unwrap();
        assert_eq!(
            frames.iter().map(|f| f.0).collect::<Vec<_>>(),
            vec![144, 145, 146, 125, 149, 216, 217]
        );

        // AddBuff body：Type(u8) Visible(bool) ObjectID(u32) ExpireTime(i64) Infinite(bool) Paused(bool)
        // Stats(count i32 + (u8,i32)*) Values(count i32 + i32*)
        let mut expected = vec![21u8, 1];
        expected.extend_from_slice(&1001u32.to_le_bytes());
        expected.extend_from_slice(&60_000i64.to_le_bytes());
        expected.push(0);
        expected.push(0);
        expected.extend_from_slice(&3i32.to_le_bytes());
        for (k, v) in [(0u8, 4i32), (1, 9), (7, 15)] {
            expected.push(k);
            expected.extend_from_slice(&v.to_le_bytes());
        }
        expected.extend_from_slice(&2i32.to_le_bytes());
        expected.extend_from_slice(&3i32.to_le_bytes());
        expected.extend_from_slice(&(-2i32).to_le_bytes());
        assert_eq!(frames[0].1, expected, "AddBuff 字节布局应与 C# ClientBuff.Save 一致");
        assert_eq!(frames[1].1, vec![21u8, 0xE9, 0x03, 0, 0]);
        assert_eq!(frames[2].1, vec![22u8, 0xE9, 0x03, 0, 0, 1]);

        match decode_server(frames[0].0, &frames[0].1).unwrap().unwrap() {
            ServerMessage::AddBuff(b) => {
                assert_eq!((b.buff_type, b.visible, b.object_id, b.expire_time), (21, true, 1001, 60_000));
                assert_eq!((b.infinite, b.paused), (false, false));
                assert_eq!(b.stats, vec![(0, 4), (1, 9), (7, 15)]);
                assert_eq!(b.values, vec![3, -2]);
            }
            other => panic!("AddBuff 解析错误：{other:?}"),
        }
        assert!(matches!(
            decode_server(frames[3].0, &frames[3].1).unwrap(),
            Some(ServerMessage::ObjectProjectile { spell: 28, source: 10, destination: 11 })
        ));
        assert!(matches!(
            decode_server(frames[4].0, &frames[4].1).unwrap(),
            Some(ServerMessage::ObjectSpell { object_id: 5, x: 289, y: 617, spell: 39, direction: 4, param: true })
        ));
        assert!(matches!(
            decode_server(frames[5].0, &frames[5].1).unwrap(),
            Some(ServerMessage::SetConcentration { object_id: 7, enabled: true, interrupted: false })
        ));
        assert!(matches!(
            decode_server(frames[6].0, &frames[6].1).unwrap(),
            Some(ServerMessage::SetElemental {
                object_id: 7, enabled: true, casted: false, value: 9, element_type: 2, exp_last: 100,
            })
        ));

        // 包号不再与 C# 冲突：124=ObjectEffect、125=ObjectProjectile、127 不属服务端使用、
        // Rust 扩展包全部在 C# 最大值 286 之后。
        assert_eq!(ids::s::OBJECT_EFFECT, 124);
        assert_eq!(ids::s::OBJECT_PROJECTILE, 125);
        assert_eq!(ids::s::ADD_BUFF, 144);
        assert_eq!(ids::s::REMOVE_BUFF, 145);
        assert_eq!(ids::s::PAUSE_BUFF, 146);
        assert_eq!(ids::s::OBJECT_SPELL, 149);
        assert_eq!(ids::s::SET_CONCENTRATION, 216);
        assert_eq!(ids::s::SET_ELEMENTAL, 217);
        for id in [ids::s::CHARACTER_STATS, ids::s::GAIN_GOLD, ids::s::OBJECT_GOLD,
                   ids::s::EQUIPPED_ITEM, ids::s::GAME_DATA] {
            assert!(id >= 287, "Rust 扩展包 {id} 应在 C# 最大值 286 之后");
        }
    }

    #[test]
    fn reincarnation_and_hidden_packets_match_csharp_layout() {
        // 包号：108/109 客户端，147/207/208 服务端。
        assert_eq!(ids::c::ACCEPT_REINCARNATION, 108);
        assert_eq!(ids::c::CANCEL_REINCARNATION, 109);
        assert_eq!(ids::s::OBJECT_HIDDEN, 147);
        assert_eq!(ids::s::CANCEL_REINCARNATION, 207);
        assert_eq!(ids::s::REQUEST_REINCARNATION, 208);

        // S.ObjectHidden body：ObjectID(u32) + Hidden(bool=1 字节)。
        let hidden = ServerMessage::ObjectHidden { object_id: 0x0102_0304, hidden: true };
        let mut buf = hidden.encode();
        let frames = take_frames(&mut buf).unwrap();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].0, ids::s::OBJECT_HIDDEN);
        assert_eq!(frames[0].1, vec![0x04, 0x03, 0x02, 0x01, 0x01]);
        assert!(matches!(
            decode_server(frames[0].0, &frames[0].1).unwrap(),
            Some(ServerMessage::ObjectHidden { object_id: 0x0102_0304, hidden: true })
        ));

        // 空负载包 encode/decode 回环。
        for (msg, id) in [
            (ServerMessage::CancelReincarnation, ids::s::CANCEL_REINCARNATION),
            (ServerMessage::RequestReincarnation, ids::s::REQUEST_REINCARNATION),
        ] {
            let mut buf = msg.encode();
            let frames = take_frames(&mut buf).unwrap();
            assert_eq!(frames.len(), 1);
            assert_eq!(frames[0].0, id);
            assert!(frames[0].1.is_empty());
            let decoded = decode_server(id, &frames[0].1).unwrap().unwrap();
            assert_eq!(std::mem::discriminant(&decoded), std::mem::discriminant(&msg));
        }
        for (msg, id) in [
            (ClientMessage::AcceptReincarnation, ids::c::ACCEPT_REINCARNATION),
            (ClientMessage::CancelReincarnation, ids::c::CANCEL_REINCARNATION),
        ] {
            let mut buf = msg.encode();
            let frames = take_frames(&mut buf).unwrap();
            assert_eq!(frames.len(), 1);
            assert_eq!(frames[0].0, id);
            assert!(frames[0].1.is_empty());
            let decoded = decode_client(id, &frames[0].1).unwrap().unwrap();
            assert_eq!(std::mem::discriminant(&decoded), std::mem::discriminant(&msg));
        }
    }

    #[test]
    fn poison_state_packets_match_csharp_layout() {
        // 包号：C# `ServerPacketIds.Poisoned = 96`、`ObjectPoisoned = 97`。
        assert_eq!(ids::s::POISONED, 96);
        assert_eq!(ids::s::OBJECT_POISONED, 97);

        // S.Poisoned：Poison(ushort) 2 字节小端。
        let msg = ServerMessage::Poisoned { poison: 0x0102 };
        let mut buf = msg.encode();
        let frames = take_frames(&mut buf).unwrap();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].0, ids::s::POISONED);
        assert_eq!(frames[0].1, vec![0x02, 0x01]);
        assert!(matches!(
            decode_server(frames[0].0, &frames[0].1).unwrap(),
            Some(ServerMessage::Poisoned { poison: 0x0102 })
        ));

        // S.ObjectPoisoned：ObjectID(u32) + Poison(ushort) 共 6 字节。
        let msg = ServerMessage::ObjectPoisoned { object_id: 0x0102_0304, poison: 0x0A0B };
        let mut buf = msg.encode();
        let frames = take_frames(&mut buf).unwrap();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].0, ids::s::OBJECT_POISONED);
        assert_eq!(frames[0].1, vec![0x04, 0x03, 0x02, 0x01, 0x0B, 0x0A]);
        assert!(matches!(
            decode_server(frames[0].0, &frames[0].1).unwrap(),
            Some(ServerMessage::ObjectPoisoned { object_id: 0x0102_0304, poison: 0x0A0B })
        ));
    }

    #[test]
    fn npc_input_packets_match_csharp_layout() {
        assert_eq!(ids::s::NPC_REQUEST_INPUT, 249);
        assert_eq!(ids::c::NPC_CONFIRM_INPUT, 132);

        let msg = ServerMessage::NpcRequestInput { npc_id: 0x0102_0304, page_name: "@@BWWEP".into() };
        let mut buf = msg.encode();
        let frames = take_frames(&mut buf).unwrap();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].0, ids::s::NPC_REQUEST_INPUT);
        let mut expected = vec![0x04, 0x03, 0x02, 0x01, 7];
        expected.extend_from_slice(b"@@BWWEP");
        assert_eq!(frames[0].1, expected);
        assert!(matches!(
            decode_server(frames[0].0, &frames[0].1).unwrap(),
            Some(ServerMessage::NpcRequestInput { npc_id: 0x0102_0304, page_name })
                if page_name == "@@BWWEP"
        ));

        let msg = ClientMessage::NpcConfirmInput {
            npc_id: 0x0102_0304, page_name: "@@summon_one".into(), value: "张三".into(),
        };
        let mut buf = msg.encode();
        let frames = take_frames(&mut buf).unwrap();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].0, ids::c::NPC_CONFIRM_INPUT);
        let mut expected = vec![0x04, 0x03, 0x02, 0x01, 12];
        expected.extend_from_slice(b"@@summon_one");
        expected.push(6);
        expected.extend_from_slice("张三".as_bytes());
        assert_eq!(frames[0].1, expected);
        assert!(matches!(
            decode_client(frames[0].0, &frames[0].1).unwrap(),
            Some(ClientMessage::NpcConfirmInput { npc_id: 0x0102_0304, page_name, value })
                if page_name == "@@summon_one" && value == "张三"
        ));
    }

    #[test]
    fn npc_pearl_goods_and_pearl_count_match_csharp_layout() {
        assert_eq!(ids::s::NPC_PEARL_GOODS, 243);
        assert_eq!(ids::s::UPDATE_INTELLIGENT_CREATURE_LIST, 240);

        let item = UserItemView {
            unique_id: 7, item_index: 1256, name: "神奇的盒子(大)".into(), image: 100,
            count: 1, current_dura: 10, max_dura: 10, grade: 0, shape: 0, effect: 0,
            ..Default::default()
        };
        let msg = ServerMessage::NpcPearlGoods {
            items: vec![item.clone()],
            rate: 1.5,
            panel_type: ids::panel_type::BUY,
        };
        let mut buf = msg.encode();
        let frames = take_frames(&mut buf).unwrap();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].0, ids::s::NPC_PEARL_GOODS);
        assert_eq!(&frames[0].1[..4], &1i32.to_le_bytes());
        // 无 HideAddedStats 尾字节：i32 count + UserItem + f32 rate + u8 type 正好结束。
        assert_eq!(frames[0].1.len(), 4 + item.encode().len() + 4 + 1);
        let mut expected_tail = 1.5f32.to_le_bytes().to_vec();
        expected_tail.push(ids::panel_type::BUY);
        assert_eq!(&frames[0].1[frames[0].1.len() - 5..], expected_tail.as_slice());
        match decode_server(frames[0].0, &frames[0].1).unwrap() {
            Some(ServerMessage::NpcPearlGoods { items, rate, panel_type: pt }) => {
                assert_eq!(items.len(), 1);
                assert_eq!(items[0].name, "神奇的盒子(大)");
                assert_eq!(rate, 1.5);
                assert_eq!(pt, ids::panel_type::BUY);
            }
            other => panic!("NPCPearlGoods 解析错误：{other:?}"),
        }

        let msg = ServerMessage::UpdateIntelligentCreatureList { pearl_count: 42 };
        let mut buf = msg.encode();
        let frames = take_frames(&mut buf).unwrap();
        assert_eq!(frames[0].0, ids::s::UPDATE_INTELLIGENT_CREATURE_LIST);
        // CreatureList.Count(4) + CreatureSummoned(1) + SummonedCreatureType(1) + PearlCount(4)
        assert_eq!(frames[0].1, vec![0, 0, 0, 0, 0, 0, 42, 0, 0, 0]);
        assert!(matches!(
            decode_server(frames[0].0, &frames[0].1).unwrap(),
            Some(ServerMessage::UpdateIntelligentCreatureList { pearl_count: 42 })
        ));
    }

    #[test]
    fn npc_info_list_packet_roundtrips() {
        assert_eq!(ids::s::NPC_INFO_LIST, 292);
        let msg = ServerMessage::NpcInfoList { npcs: vec![NpcDataView {
            id: 5, name: "商人_史密斯".into(), image: 12,
            map_index: 0, map_file: "0".into(), x: 288, y: 616,
        }] };
        let mut buf = msg.encode();
        let frames = take_frames(&mut buf).unwrap();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].0, ids::s::NPC_INFO_LIST);
        match decode_server(frames[0].0, &frames[0].1).unwrap() {
            Some(ServerMessage::NpcInfoList { npcs }) => {
                assert_eq!(npcs.len(), 1);
                assert_eq!(npcs[0].id, 5);
                assert_eq!(npcs[0].name, "商人_史密斯");
                assert_eq!((npcs[0].map_index, npcs[0].x, npcs[0].y), (0, 288, 616));
            }
            other => panic!("期望 NpcInfoList，收到 {other:?}"),
        }
    }

    #[test]
    fn storage_packets_match_csharp_layout() {
        assert_eq!(ids::c::STORE_ITEM, 15);
        assert_eq!(ids::c::TAKE_BACK_ITEM, 16);
        assert_eq!(ids::s::TAKE_BACK_ITEM, 42);
        assert_eq!(ids::s::STORE_ITEM, 43);
        assert_eq!(ids::s::NPC_STORAGE, 110);
        assert_eq!(ids::s::USER_STORAGE, 130);

        let mut buf = ClientMessage::StoreItem { from: 3, to: 7 }.encode();
        let frames = take_frames(&mut buf).unwrap();
        assert_eq!(frames[0].0, ids::c::STORE_ITEM);
        assert_eq!(frames[0].1, vec![3, 0, 0, 0, 7, 0, 0, 0]);
        assert!(matches!(
            decode_client(frames[0].0, &frames[0].1).unwrap(),
            Some(ClientMessage::StoreItem { from: 3, to: 7 })
        ));

        let mut buf = ClientMessage::TakeBackItem { from: 7, to: 3 }.encode();
        let frames = take_frames(&mut buf).unwrap();
        assert_eq!(frames[0].0, ids::c::TAKE_BACK_ITEM);
        assert_eq!(frames[0].1, vec![7, 0, 0, 0, 3, 0, 0, 0]);
        assert!(matches!(
            decode_client(frames[0].0, &frames[0].1).unwrap(),
            Some(ClientMessage::TakeBackItem { from: 7, to: 3 })
        ));

        // S.NPCStorage 是空负载包。
        let mut buf = ServerMessage::NpcStorage.encode();
        let frames = take_frames(&mut buf).unwrap();
        assert_eq!(frames[0], (ids::s::NPC_STORAGE, Vec::new()));
        assert!(matches!(
            decode_server(frames[0].0, &frames[0].1).unwrap(),
            Some(ServerMessage::NpcStorage)
        ));

        let item = UserItemView {
            unique_id: 99, item_index: 1256, current_dura: 12, max_dura: 20,
            count: 3, soul_bound_id: -1, identified: true, cursed: false, wedding_ring: -1,
            ..Default::default()
        };
        let mut buf = ServerMessage::UserStorage { items: vec![None, Some(item.clone())] }.encode();
        let frames = take_frames(&mut buf).unwrap();
        assert_eq!(frames[0].0, ids::s::USER_STORAGE);
        assert_eq!(frames[0].1[0], 1); // Storage != null
        assert_eq!(&frames[0].1[1..5], &2i32.to_le_bytes());
        assert_eq!(frames[0].1[5], 0); // Storage[0] == null
        assert_eq!(frames[0].1[6], 1); // Storage[1] != null
        assert_eq!(&frames[0].1[7..], encode_csharp_user_item(&item, 0).as_slice());
        match decode_server(frames[0].0, &frames[0].1).unwrap() {
            Some(ServerMessage::UserStorage { items }) => {
                assert_eq!(items.len(), 2);
                assert!(items[0].is_none());
                assert_eq!(items[1].as_ref().unwrap().unique_id, 99);
                assert_eq!(items[1].as_ref().unwrap().item_index, 1256);
            }
            other => panic!("期望 UserStorage，收到 {other:?}"),
        }

        let mut buf = ServerMessage::StoreItem { from: 3, to: 7, success: true }.encode();
        let frames = take_frames(&mut buf).unwrap();
        assert_eq!(frames[0].0, ids::s::STORE_ITEM);
        assert_eq!(frames[0].1, vec![3, 0, 0, 0, 7, 0, 0, 0, 1]);
        assert!(matches!(
            decode_server(frames[0].0, &frames[0].1).unwrap(),
            Some(ServerMessage::StoreItem { from: 3, to: 7, success: true })
        ));

        let mut buf = ServerMessage::TakeBackItem { from: 7, to: 3, success: false }.encode();
        let frames = take_frames(&mut buf).unwrap();
        assert_eq!(frames[0].0, ids::s::TAKE_BACK_ITEM);
        assert_eq!(frames[0].1, vec![7, 0, 0, 0, 3, 0, 0, 0, 0]);
        assert!(matches!(
            decode_server(frames[0].0, &frames[0].1).unwrap(),
            Some(ServerMessage::TakeBackItem { from: 7, to: 3, success: false })
        ));
    }

    #[test]
    fn weapon_skill_packets_roundtrip() {
        // 客户端 `C.SpellToggle`（包号 69）：`Spell` + `CanUse`。
        assert_eq!(ids::c::SPELL_TOGGLE, 69);
        match client_roundtrip(ClientMessage::SpellToggle { spell: 8, state: 1 }) {
            ClientMessage::SpellToggle { spell, state } => assert_eq!((spell, state), (8, 1)),
            other => panic!("SpellToggle 解析错误：{other:?}"),
        }
        // 服务端 `S.SpellToggle`(138) 与冲刺/后撤/陷阱包号。
        assert_eq!(ids::s::SPELL_TOGGLE, 138);
        assert_eq!(ids::s::USER_DASH, 150);
        assert_eq!(ids::s::OBJECT_DASH, 151);
        assert_eq!(ids::s::USER_DASH_FAIL, 152);
        assert_eq!(ids::s::OBJECT_DASH_FAIL, 153);
        assert_eq!(ids::s::USER_BACK_STEP, 209);
        assert_eq!(ids::s::OBJECT_BACK_STEP, 210);
        assert_eq!(ids::s::USER_DASH_ATTACK, 211);
        assert_eq!(ids::s::OBJECT_DASH_ATTACK, 212);
        assert_eq!(ids::s::REMOVE_DELAYED_EXPLOSION, 218);
        assert_eq!(ids::s::SET_BINDING_SHOT, 222);

        let cases = vec![
            (
                ServerMessage::SpellToggle { object_id: 11, spell: 6, can_use: true },
                "SpellToggle { object_id: 11, spell: 6, can_use: true }",
            ),
            (
                ServerMessage::UserDash { x: 288, y: 616, direction: 4 },
                "UserDash { x: 288, y: 616, direction: 4 }",
            ),
            (
                ServerMessage::ObjectDash { object_id: 22, x: 289, y: 616, direction: 2 },
                "ObjectDash { object_id: 22, x: 289, y: 616, direction: 2 }",
            ),
            (
                ServerMessage::UserDashFail { x: 288, y: 616, direction: 4 },
                "UserDashFail { x: 288, y: 616, direction: 4 }",
            ),
            (
                ServerMessage::ObjectDashFail { object_id: 22, x: 288, y: 616, direction: 4 },
                "ObjectDashFail { object_id: 22, x: 288, y: 616, direction: 4 }",
            ),
            (
                ServerMessage::UserBackStep { x: 287, y: 615, direction: 6 },
                "UserBackStep { x: 287, y: 615, direction: 6 }",
            ),
            (
                ServerMessage::ObjectBackStep { object_id: 22, x: 287, y: 615, direction: 6, distance: 2 },
                "ObjectBackStep { object_id: 22, x: 287, y: 615, direction: 6, distance: 2 }",
            ),
            (
                ServerMessage::UserDashAttack { x: 290, y: 616, direction: 2 },
                "UserDashAttack { x: 290, y: 616, direction: 2 }",
            ),
            (
                ServerMessage::ObjectDashAttack { object_id: 22, x: 290, y: 616, direction: 2, distance: 3 },
                "ObjectDashAttack { object_id: 22, x: 290, y: 616, direction: 2, distance: 3 }",
            ),
            (
                ServerMessage::RemoveDelayedExplosion { object_id: 33 },
                "RemoveDelayedExplosion { object_id: 33 }",
            ),
            (
                ServerMessage::SetBindingShot { object_id: 44, enabled: true, value: 60_000 },
                "SetBindingShot { object_id: 44, enabled: true, value: 60000 }",
            ),
        ];
        for (message, expected) in cases {
            assert_eq!(format!("{:?}", server_roundtrip(message)), expected);
        }
    }

    #[test]
    fn oversized_frame_reports_error_instead_of_silently_truncating() {
        // 正文 65535 字节 + 消息头 4 字节 > u16::MAX，必然超过单帧上限。
        let huge = "x".repeat(u16::MAX as usize);
        let server = ServerMessage::NpcResponse { lines: vec![huge.clone()] };
        assert!(server.try_encode().is_err());
        // 旧接口保持兼容：返回空 Vec，但 framed() 会把失败原因写到 stderr。
        assert!(server.encode().is_empty());

        let client = ClientMessage::Chat { message: huge };
        assert!(client.try_encode().is_err());
        assert!(client.encode().is_empty());

        // 恰好接近上限的普通消息不应被误判失败。
        let ok = ServerMessage::NpcResponse { lines: vec!["x".repeat(1024)] };
        let bytes = ok.try_encode().unwrap();
        assert!(bytes.len() >= 4);
    }
}
