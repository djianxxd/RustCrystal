//! SDL3 图形资源：把 Crystal 的 `.Lib` 帧转成 SDL 纹理，并用 simhei 字体绘制中文文本。

use ab_glyph::{point, Font, FontVec, PxScale, ScaleFont};
use rustcrystal_common::library::{LibFrame, LibImage, MLibrary};
use sdl3::pixels::{Color, PixelFormat};
use sdl3::render::{BlendMode, Texture, TextureAccess, TextureCreator};
use sdl3::video::WindowContext;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

/// SDL3 纹理（开启 unsafe_textures，用 Rc 共享缓存中的同一张纹理）。
pub type Tex = Rc<Texture>;

/// 文本纹理缓存上限：动态文本（坐标/血量/伤害数字/输入框等）会不断产生新串，
/// 必须按数量与显存字节数做 LRU 淘汰，不能像静态图库帧那样永久缓存。
const MAX_TEXT_TEXTURES: usize = 512;
const MAX_TEXT_TEXTURE_BYTES: usize = 32 * 1024 * 1024;
/// 地图纹理缓存上限：超出后只淘汰最旧的一部分，保留其余纹理避免整批重新解码。
const MAX_MAP_TEXTURES: usize = 4096;
const KEEP_MAP_TEXTURES_AFTER_EVICT: usize = MAX_MAP_TEXTURES * 3 / 4;

/// 地面物品（金币/掉落物）图库：`Data/DNItems.Lib`（C# `Libraries.FloorItems`）。
pub const FLOOR_ITEMS_LIB: &str = "DNItems";

/// 地图图库槽位 → `Data/Map/WemadeMir2` 下的库名（同 C# `Libraries.MapLibs` 映射）。
pub fn map_lib_name(slot: i16) -> Option<String> {
    match slot {
        0 => Some("Tiles".to_string()),
        1 => Some("Smtiles".to_string()),
        2 => Some("Objects".to_string()),
        3..=28 => Some(format!("Objects{}", slot - 1)),
        90 => Some("Objects_32bit".to_string()),
        _ => None,
    }
}

/// NPC 外观号 → 图库路径（同 C# `NPCObject.LoadLibrary`：`<1000` 取 `NPC`，`1000..1100` 取 `Flag`）。
pub fn npc_lib_name(image: u16) -> Option<String> {
    if image < 1000 {
        Some(format!("NPC/{image:02}"))
    } else if (1000..1100).contains(&image) {
        Some(format!("Flag/{:02}", image - 1000))
    } else {
        None
    }
}

/// 怪物外观号（C# `Monster` 枚举值）→ 图库路径（同 C# `MonsterObject.Load` 的分支）。
pub fn monster_lib_name(image: u16) -> Option<String> {
    match image {
        // EvilMir / DragonStatue 共用 Dragon.Lib
        900 | 902 => Some("Dragon".to_string()),
        // EvilMirBody 没有本体图库
        901 => None,
        // HellBomb1..3 借用 HellLord 的外观库
        903..=905 => Some("Monster/247".to_string()),
        // 攻城器械：Libraries.Siege[image - 940]
        940..=944 => Some(format!("Siege/{:02}", image - 940)),
        // 城门/城墙：Libraries.Gates[image - 950]
        950..=964 => Some(format!("Gate/{:02}", image - 950)),
        // 宠物：Libraries.Pets[image - 10000]
        10000..=10014 => Some(format!("Pet/{:02}", image - 10000)),
        // 普通怪物：Libraries.Monsters[image] → Monster/000..509.Lib
        0..=509 => Some(format!("Monster/{image:03}")),
        _ => None,
    }
}

/// 地面金币外观帧：按金额分档（同 C# `ItemObject.Load(S.ObjectGold)`）。
pub fn gold_item_frame(amount: u32) -> usize {
    if amount < 100 {
        112
    } else if amount < 200 {
        113
    } else if amount < 500 {
        114
    } else if amount < 1000 {
        115
    } else {
        116
    }
}

// ---------------------------------------------------------------------------
// 玩家纸娃娃图库（C# `PlayerObject.SetLibraries` / `Libraries.CArmours` 等）
// ---------------------------------------------------------------------------

/// C# `MirClass`：0 战士、1 法师、2 道士、3 刺客、4 弓手。
#[allow(dead_code)] // 三个基础职业在命名规则里共用 CArmour/CHair 分支，保留常量便于对照 C# 枚举
pub const CLASS_WARRIOR: u8 = 0;
#[allow(dead_code)]
pub const CLASS_WIZARD: u8 = 1;
#[allow(dead_code)]
pub const CLASS_TAOIST: u8 = 2;
pub const CLASS_ASSASSIN: u8 = 3;
pub const CLASS_ARCHER: u8 = 4;

/// 是否持有职业专属武器（C# `HasClassWeapon`：刺客 100..199、弓手 200..299）。
pub fn has_class_weapon(class_id: u8, weapon: i16) -> bool {
    match class_id {
        CLASS_ASSASSIN => (100..200).contains(&weapon),
        CLASS_ARCHER => (200..300).contains(&weapon),
        _ => false,
    }
}

/// 身体（衣服）图库：`alt` 时刺客取 `AArmour`、弓手取 `ARArmour`，否则 `CArmour`；
/// 越界回退 `00`（C# `Armour < CArmours.Length ? CArmours[Armour] : CArmours[0]`）。
pub fn player_body_lib(class_id: u8, armour: i16, alt: bool) -> Option<String> {
    let dir = match (class_id, alt) {
        (CLASS_ASSASSIN, true) => "AArmour",
        (CLASS_ARCHER, true) => "ARArmour",
        _ => "CArmour",
    };
    // CArmour 共 00..58；AArmour/ARArmour 同编号段但目录里只有部分文件，
    // 缺文件时图库打开失败、该层跳过（由调用方兜底）。
    let index = if (0..59).contains(&(armour as i32)) { armour as i32 } else { 0 };
    Some(format!("{dir}/{index:02}"))
}

/// 头发图库：`CHair` / `AHair` / `ARHair`（共 9 个：00..08）；超出范围没有头发（C# 返回 null）。
pub fn player_hair_lib(class_id: u8, hair: u8, alt: bool) -> Option<String> {
    if hair > 8 {
        return None;
    }
    let dir = match (class_id, alt) {
        (CLASS_ASSASSIN, true) => "AHair",
        (CLASS_ARCHER, true) => "ARHair",
        _ => "CHair",
    };
    Some(format!("{dir}/{hair:02}"))
}

/// 武器图库对 `(WeaponLibrary1, WeaponLibrary2)`：
/// - 刺客职业武器（100..199）：`("AWeapon/{i:02} R", "AWeapon/{i:02} L")`（同 C# `AWeaponsR/AWeaponsL` 交叉取用）
/// - 弓手职业武器（200..299）：`(None, "ARWeapon/{i:02}")`，`alt` 时取 `"ARWeapon/{i:02} S"`
/// - 其他：`("CWeapon/{weapon:02}", None)`；空手或越界为空。
pub fn player_weapon_libs(class_id: u8, weapon: i16, alt: bool) -> (Option<String>, Option<String>) {
    if weapon < 0 {
        return (None, None);
    }
    match class_id {
        CLASS_ASSASSIN if (100..200).contains(&weapon) => {
            let i = weapon - 100;
            if i < 19 {
                (Some(format!("AWeapon/{i:02} R")), Some(format!("AWeapon/{i:02} L")))
            } else {
                (None, None)
            }
        }
        CLASS_ARCHER if (200..300).contains(&weapon) => {
            let i = weapon - 200;
            if i < 27 {
                let name = if alt {
                    format!("ARWeapon/{i:02} S")
                } else {
                    format!("ARWeapon/{i:02}")
                };
                (None, Some(name))
            } else {
                (None, None)
            }
        }
        _ => {
            if weapon < 79 {
                (Some(format!("CWeapon/{weapon:02}")), None)
            } else {
                (None, None)
            }
        }
    }
}

/// 武器发光图库（C# `CWeaponEffect[WeaponEffect]`，磁盘上 01..66）；无特效返回 `None`。
pub fn player_weapon_effect_lib(effect: i16) -> Option<String> {
    if (1..=66).contains(&effect) {
        Some(format!("CWeaponEffect/{effect:02}"))
    } else {
        None
    }
}

/// 衣服特效（翅膀）图库：`1..99` → `CHumEffect[wing - 1]`（共 6 个 00..05）。
pub fn player_wing_lib(wing_effect: u8) -> Option<String> {
    if wing_effect == 0 || wing_effect >= 100 {
        return None;
    }
    let index = wing_effect as i32 - 1;
    if index < 6 {
        Some(format!("CHumEffect/{index:02}"))
    } else {
        None
    }
}

/// 玩家各层帧号偏移 `(衣服/头发, 武器, 翅膀)`：男性为 0；女性图库前半男帧后半女帧，
/// 刺客/弓手 `altAnim` 时换成职业图库里各自段（C# `SetLibraries` 的 `#region Offsets`）。
pub fn player_layer_offsets(class_id: u8, gender: u8, alt: bool) -> (i32, i32, i32) {
    if gender != 1 {
        return (0, 0, 0);
    }
    match class_id {
        CLASS_ARCHER => (
            if alt { 352 } else { 808 },
            if alt { 352 } else { 416 },
            if alt { 352 } else { 840 },
        ),
        CLASS_ASSASSIN => (
            if alt { 512 } else { 808 },
            if alt { 512 } else { 416 },
            if alt { 544 } else { 840 },
        ),
        _ => (808, 416, 840),
    }
}

pub struct Resources {
    dir: PathBuf,
    libs: HashMap<String, MLibrary>,
    map_libs: HashMap<i16, Option<MLibrary>>,
    textures: HashMap<String, Option<Tex>>,
    /// 文本/地图纹理的最近使用序号（单调递增，用于 LRU 淘汰）。
    tex_tick: u64,
    tex_last_used: HashMap<String, u64>,
    /// 文本纹理 key → 上传字节数（RGBA32），用于按数量/字节预算淘汰。
    text_tex_bytes: HashMap<String, usize>,
    text_tex_total: usize,
    /// 当前缓存中的地图纹理 key（含缺失帧的 None 占位），用于按数量预算部分淘汰。
    map_tex_keys: HashSet<String>,
    /// `lib:index` → 非透明像素包围盒（C# `MImage.GetTrueSize`）。
    true_sizes: HashMap<String, (u16, u16)>,
    font: Option<Arc<FontVec>>,
    creator: Option<TextureCreator<WindowContext>>,
}

impl Resources {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            libs: HashMap::new(),
            map_libs: HashMap::new(),
            textures: HashMap::new(),
            tex_tick: 0,
            tex_last_used: HashMap::new(),
            text_tex_bytes: HashMap::new(),
            text_tex_total: 0,
            map_tex_keys: HashSet::new(),
            true_sizes: HashMap::new(),
            font: None,
            creator: None,
        }
    }

    fn mark_tex_used(&mut self, key: &str) {
        self.tex_tick = self.tex_tick.wrapping_add(1);
        self.tex_last_used.insert(key.to_string(), self.tex_tick);
    }

    /// 超出数量或字节预算时，按最后使用时间淘汰最旧的文本纹理。
    fn evict_text_textures(&mut self) {
        while self.text_tex_bytes.len() > MAX_TEXT_TEXTURES
            || self.text_tex_total > MAX_TEXT_TEXTURE_BYTES
        {
            let Some(oldest) = self
                .text_tex_bytes
                .keys()
                .min_by_key(|key| self.tex_last_used.get(*key).copied().unwrap_or(0))
                .cloned()
            else {
                break;
            };
            if let Some(bytes) = self.text_tex_bytes.remove(&oldest) {
                self.text_tex_total = self.text_tex_total.saturating_sub(bytes);
            }
            self.textures.remove(&oldest);
            self.tex_last_used.remove(&oldest);
        }
    }

    /// 地图纹理超出预算时只淘汰最旧的四分之一，而不是把全部地图纹理清空。
    fn evict_map_textures(&mut self) {
        if self.map_tex_keys.len() <= MAX_MAP_TEXTURES {
            return;
        }
        let mut candidates: Vec<(u64, String)> = self
            .map_tex_keys
            .iter()
            .map(|key| (self.tex_last_used.get(key).copied().unwrap_or(0), key.clone()))
            .collect();
        candidates.sort_unstable_by_key(|(tick, _)| *tick);
        let remove_count = self
            .map_tex_keys
            .len()
            .saturating_sub(KEEP_MAP_TEXTURES_AFTER_EVICT);
        for (_, key) in candidates.into_iter().take(remove_count) {
            self.map_tex_keys.remove(&key);
            self.textures.remove(&key);
            self.tex_last_used.remove(&key);
        }
    }

    /// 写入地图纹理缓存项（成功纹理或缺失占位）并标记最近使用、执行部分淘汰。
    fn store_map_texture(&mut self, key: String, value: Option<Tex>) {
        self.map_tex_keys.insert(key.clone());
        self.textures.insert(key.clone(), value);
        self.mark_tex_used(&key);
        self.evict_map_textures();
    }

    pub fn set_creator(&mut self, creator: TextureCreator<WindowContext>) {
        self.creator = Some(creator);
    }

    pub fn data_dir(&self) -> PathBuf {
        self.dir.join("Data")
    }

    pub fn load_font(&mut self) -> Result<(), String> {
        let path = self.dir.join("Fonts").join("simhei.ttf");
        let fallback = PathBuf::from("C:/Windows/Fonts/simhei.ttf");
        let path = if path.exists() { path } else { fallback };
        let bytes = std::fs::read(&path).map_err(|e| format!("读取字体 {} 失败：{e}", path.display()))?;
        self.font = Some(Arc::new(FontVec::try_from_vec(bytes).map_err(|e| format!("解析字体失败：{e}"))?));
        Ok(())
    }

    /// 打开并缓存图库。`name` 可带子目录（如 `"NPC/00"`、`"Monster/247"`），
    /// 对应 `Data/NPC/00.Lib`、`Data/Monster/247.Lib`。
    fn ensure_lib(&mut self, name: &str) -> bool {
        if self.libs.contains_key(name) {
            return true;
        }
        let opened = match name.split_once('/') {
            Some((dir, file)) => MLibrary::open(&self.data_dir().join(dir), file).ok(),
            None => MLibrary::open(&self.data_dir(), name).ok(),
        };
        match opened {
            Some(lib) => {
                self.libs.insert(name.to_string(), lib);
                true
            }
            None => false,
        }
    }

    /// 取图库内嵌动作帧表里的某动作定义（怪物/NPC 动画）；没有则返回 `None`。
    pub fn frame_def(&mut self, lib: &str, action: u8) -> Option<LibFrame> {
        if !self.ensure_lib(lib) {
            return None;
        }
        self.libs.get(lib)?.frame_def(action)
    }

    /// 库内是否带内嵌动作帧表（怪物/NPC 库带，UI 库不带）。
    pub fn has_frame_table(&mut self, lib: &str) -> bool {
        if !self.ensure_lib(lib) {
            return false;
        }
        self.libs
            .get(lib)
            .map(|l| !l.frame_defs().is_empty())
            .unwrap_or(false)
    }

    /// 帧的非透明包围盒尺寸（C# `MImage.GetTrueSize`）；会顺带加载纹理。
    pub fn true_size(&mut self, lib: &str, index: usize) -> (i32, i32) {
        let key = format!("{lib}:{index}");
        if !self.true_sizes.contains_key(&key) {
            let _ = self.image(lib, index);
        }
        self.true_sizes
            .get(&key)
            .map(|&(w, h)| (w as i32, h as i32))
            .unwrap_or((0, 0))
    }

    /// 取图库帧纹理；结果缓存，缺失返回 None。
    pub fn image(&mut self, lib: &str, index: usize) -> Option<Tex> {
        let key = format!("{lib}:{index}");
        if let Some(cached) = self.textures.get(&key) {
            return cached.clone();
        }
        if !self.ensure_lib(lib) {
            self.textures.insert(key, None);
            return None;
        }
        let image = self.libs.get_mut(lib)?.frame(index)?;
        self.true_sizes.insert(key.clone(), alpha_bbox(&image));
        let texture = self.make_texture(&image).map(Rc::new);
        self.textures.insert(key, texture.clone());
        texture
    }

    /// 取叠加发光帧：纹理以 Add 混合模式缓存，用于法师光效等 DrawBlend 图层。
    pub fn image_add(&mut self, lib: &str, index: usize) -> Option<Tex> {
        let key = format!("{lib}:{index}:add");
        if let Some(cached) = self.textures.get(&key) {
            return cached.clone();
        }
        if !self.ensure_lib(lib) {
            self.textures.insert(key, None);
            return None;
        }
        let image = self.libs.get_mut(lib)?.frame(index)?;
        let texture = self.make_texture_with(&image, true).map(Rc::new);
        self.textures.insert(key, texture.clone());
        texture
    }

    /// 取一帧并临时设置纹理 alpha（对应 C# MirControl.Opacity 渐显）；调用后须
    /// `reset_image_alpha` 恢复，避免污染被缓存共享的纹理。
    pub fn image_with_alpha(&mut self, lib: &str, index: usize, alpha: u8, additive: bool) -> Option<Tex> {
        let key = if additive {
            format!("{lib}:{index}:add")
        } else {
            format!("{lib}:{index}")
        };
        if !self.textures.contains_key(&key) {
            let _ = if additive { self.image_add(lib, index) } else { self.image(lib, index) };
        }
        let texture = self.textures.get_mut(&key)?.as_mut()?;
        if let Some(texture) = Rc::get_mut(texture) {
            texture.set_alpha_mod(alpha);
        }
        self.textures.get(&key)?.clone()
    }

    pub fn reset_image_alpha(&mut self, lib: &str, index: usize, additive: bool) {
        let key = if additive {
            format!("{lib}:{index}:add")
        } else {
            format!("{lib}:{index}")
        };
        if let Some(Some(texture)) = self.textures.get_mut(&key) {
            if let Some(texture) = Rc::get_mut(texture) {
                texture.set_alpha_mod(255);
            }
        }
    }

    fn ensure_map_lib(&mut self, slot: i16) -> bool {
        if let Some(entry) = self.map_libs.get(&slot) {
            return entry.is_some();
        }
        let opened = map_lib_name(slot).and_then(|name| {
            let dir = self.data_dir().join("Map").join("WemadeMir2");
            MLibrary::open(&dir, &name).ok()
        });
        let ok = opened.is_some();
        self.map_libs.insert(slot, opened);
        ok
    }

    /// 取地图图库帧纹理（`slot` 为 C# MapLibs 槽位，`index` 为帧号）；缓存，缺失返回 None。
    pub fn map_image(&mut self, slot: i16, index: usize) -> Option<Tex> {
        self.map_image_tex(slot, index, false)
    }

    /// 取地图图库的叠加帧（对应 C# `MLibrary.DrawBlend`，以 Add 混合绘制半透明动画层）。
    pub fn map_image_add(&mut self, slot: i16, index: usize) -> Option<Tex> {
        self.map_image_tex(slot, index, true)
    }

    fn map_image_tex(&mut self, slot: i16, index: usize, additive: bool) -> Option<Tex> {
        let key = if additive {
            format!("map:{slot}:{index}:add")
        } else {
            format!("map:{slot}:{index}")
        };
        if let Some(cached) = self.textures.get(&key) {
            let value = cached.clone();
            self.mark_tex_used(&key);
            return value;
        }
        if !self.ensure_map_lib(slot) {
            self.store_map_texture(key, None);
            return None;
        }
        let frame = self.map_libs.get_mut(&slot).and_then(|l| l.as_mut()).and_then(|l| l.frame(index));
        let Some(image) = frame else {
            self.store_map_texture(key, None);
            return None;
        };
        let texture = self.make_texture_with(&image, additive).map(Rc::new);
        // 地图漫游会不断出现新瓦片，超过上限时按 LRU 淘汰最旧的一部分，
        // 保留其余纹理，避免整批清空后在后续帧反复重新解码同一批图块。
        self.store_map_texture(key, texture.clone());
        texture
    }

    /// 地图图库帧的宽高（不解码像素）。
    pub fn map_size(&mut self, slot: i16, index: usize) -> (i32, i32) {
        if !self.ensure_map_lib(slot) {
            return (0, 0);
        }
        match self.map_libs.get_mut(&slot).and_then(|l| l.as_mut()).and_then(|l| l.frame_size(index)) {
            Some((w, h)) => (w as i32, h as i32),
            None => (0, 0),
        }
    }

    /// 地图图库帧的锚点偏移（对应 C# `MLibrary.GetOffSet`）。
    pub fn map_offset(&mut self, slot: i16, index: usize) -> (i32, i32) {
        if !self.ensure_map_lib(slot) {
            return (0, 0);
        }
        match self.map_libs.get_mut(&slot).and_then(|l| l.as_mut()).and_then(|l| l.frame_offset(index)) {
            Some((x, y)) => (x as i32, y as i32),
            None => (0, 0),
        }
    }

    fn make_texture(&self, image: &LibImage) -> Option<Texture> {
        self.make_texture_with(image, false)
    }

    fn make_texture_with(&self, image: &LibImage, additive: bool) -> Option<Texture> {
        let creator = self.creator.as_ref()?;
        if image.is_empty() {
            return None;
        }
        // 字节序为 R,G,B,A，必须用 RGBA32（字节序格式）；RGBA8888 是打包位序，
        // 在小端机上会把 alpha 当成红色，导致整屏红色滤镜。
        let mut texture = creator
            .create_texture(PixelFormat::RGBA32, TextureAccess::Static, image.width as u32, image.height as u32)
            .ok()?;
        texture.update(None, &image.pixels, image.width as usize * 4).ok()?;
        if additive {
            texture.set_blend_mode(BlendMode::Add);
        }
        Some(texture)
    }

    pub fn image_offset(&mut self, lib: &str, index: usize) -> (i16, i16) {
        if !self.ensure_lib(lib) {
            return (0, 0);
        }
        self.libs.get_mut(lib).and_then(|l| {
            // 头信息已在 frame() 中解析；这里只取偏移，避免重复解码大图。
            l.frame_offset(index)
        }).unwrap_or((0, 0))
    }

    /// 生成文本纹理（RGBA32 字节序），返回尺寸与纹理。
    /// 文本纹理按数量与字节预算做 LRU 缓存，动态文本不会无限累积占用显存。
    pub fn text(&mut self, text: &str, size: u16, color: Color) -> Option<(Tex, u32, u32)> {
        let key = format!("T::{text}::{size}::{:?}", color.rgba());
        if let Some(Some(handle)) = self.textures.get(&key) {
            let q = handle.query();
            let handle = Rc::clone(handle);
            let (w, h) = (q.width, q.height);
            self.mark_tex_used(&key);
            return Some((handle, w, h));
        }
        let font = self.font.clone()?;
        let (w, h, pixels) = raster_text(&font, text, size as f32, color);
        if w == 0 || h == 0 {
            self.textures.insert(key, None);
            return None;
        }
        let creator = self.creator.as_ref()?;
        let mut texture = creator
            .create_texture(PixelFormat::RGBA32, TextureAccess::Static, w, h)
            .ok()?;
        texture.update(None, &pixels, w as usize * 4).ok()?;
        let texture = Rc::new(texture);
        let bytes = w as usize * h as usize * 4;
        self.textures.insert(key.clone(), Some(Rc::clone(&texture)));
        self.text_tex_total = self.text_tex_total.saturating_add(bytes);
        if let Some(old_bytes) = self.text_tex_bytes.insert(key.clone(), bytes) {
            self.text_tex_total = self.text_tex_total.saturating_sub(old_bytes);
        }
        self.mark_tex_used(&key);
        self.evict_text_textures();
        Some((texture, w, h))
    }
}

/// 非透明像素包围盒宽高（C# `MImage.GetTrueSize`）；全透明时退回整帧尺寸。
fn alpha_bbox(image: &LibImage) -> (u16, u16) {
    let (w, h) = (image.width as usize, image.height as usize);
    if w == 0 || h == 0 || image.pixels.len() < w * h * 4 {
        return (image.width, image.height);
    }
    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = 0usize;
    let mut max_y = 0usize;
    for y in 0..h {
        let row = &image.pixels[y * w * 4..(y + 1) * w * 4];
        for x in 0..w {
            if row[x * 4 + 3] == 0 {
                continue;
            }
            min_x = min_x.min(x);
            max_x = max_x.max(x + 1);
            min_y = min_y.min(y);
            max_y = max_y.max(y + 1);
        }
    }
    if max_x <= min_x || max_y <= min_y {
        return (image.width, image.height);
    }
    ((max_x - min_x) as u16, (max_y - min_y) as u16)
}

/// 用 ab_glyph 把文本栅格化为 RGBA 像素（字节序 R,G,B,A，非预乘 alpha）。
fn raster_text(font: &FontVec, text: &str, size: f32, color: Color) -> (u32, u32, Vec<u8>) {
    let scale = PxScale::from(size);
    let scaled = font.as_scaled(scale);
    let line_height = scaled.height().ceil().max(1.0);
    let ascent = scaled.ascent();
    let pad = 2i32;

    // 先按行排版并累积每个字形的覆盖率，再统一生成 RGBA。
    // OutlinedGlyph::draw 给出的 (gx, gy) 相对字形包围盒，必须加上 px_bounds().min
    // 才能落在正确位置，否则所有字都会堆在行首造成重叠。
    let mut placed: Vec<(Vec<u8>, i32, i32, i32, i32)> = Vec::new();

    let mut line = 0i32;
    let mut pen_x = 0.0f32;
    let mut max_advance = 0.0f32;
    for ch in text.chars() {
        if ch == '\n' {
            max_advance = max_advance.max(pen_x);
            pen_x = 0.0;
            line += 1;
            continue;
        }
        let gid = font.glyph_id(ch);
        let advance = scaled.h_advance(gid);
        if ch == '\r' {
            continue;
        }
        let baseline = line as f32 * line_height + ascent;
        let glyph = gid.with_scale_and_position(scale, point(pen_x, baseline));
        pen_x += advance;
        if let Some(outlined) = font.outline_glyph(glyph) {
            let bounds = outlined.px_bounds();
            let gw = bounds.width().ceil() as i32;
            let gh = bounds.height().ceil() as i32;
            if gw <= 0 || gh <= 0 {
                continue;
            }
            let mut cov = vec![0u8; gw as usize * gh as usize];
            outlined.draw(|gx, gy, coverage| {
                let px = gx as i32;
                let py = gy as i32;
                if px < 0 || py < 0 || px >= gw || py >= gh {
                    return;
                }
                let idx = (py * gw + px) as usize;
                let value = (coverage.clamp(0.0, 1.0) * 255.0).round() as u8;
                if value > cov[idx] {
                    cov[idx] = value;
                }
            });
            let ox = bounds.min.x.floor() as i32;
            let oy = bounds.min.y.floor() as i32;
            placed.push((cov, ox, oy, gw, gh));
        }
    }
    max_advance = max_advance.max(pen_x);

    let width = max_advance.ceil() as i32 + pad * 2;
    let height = (line + 1) * line_height as i32 + pad * 2;
    if width <= 0 || height <= 0 {
        return (0, 0, Vec::new());
    }
    let mut alpha = vec![0u8; width as usize * height as usize];
    for (cov, ox, oy, gw, gh) in placed {
        let dx = ox + pad;
        let dy = oy + pad;
        for gy in 0..gh {
            let py = dy + gy;
            if py < 0 || py >= height {
                continue;
            }
            for gx in 0..gw {
                let px = dx + gx;
                if px < 0 || px >= width {
                    continue;
                }
                let value = cov[(gy * gw + gx) as usize];
                if value == 0 {
                    continue;
                }
                let idx = (py * width + px) as usize;
                if value > alpha[idx] {
                    alpha[idx] = value;
                }
            }
        }
    }

    let mut pixels = vec![0u8; width as usize * height as usize * 4];
    for (i, cov) in alpha.iter().enumerate() {
        if *cov == 0 {
            continue;
        }
        let a = (*cov as u16 * color.a as u16 / 255) as u8;
        let idx = i * 4;
        pixels[idx] = color.r;
        pixels[idx + 1] = color.g;
        pixels[idx + 2] = color.b;
        pixels[idx + 3] = a;
    }
    (width as u32, height as u32, pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_font() -> Option<Arc<FontVec>> {
        let path = PathBuf::from("C:/Windows/Fonts/simhei.ttf");
        let bytes = std::fs::read(path).ok()?;
        FontVec::try_from_vec(bytes).ok().map(Arc::new)
    }

    #[test]
    fn text_raster_spreads_glyphs_and_supports_newlines() {
        let Some(font) = test_font() else { return };
        let color = Color::RGB(255, 255, 255);
        let (w, h, pixels) = raster_text(&font, "RustCrystal", 16.0, color);
        assert!(w > 40 && h > 10, "unexpected text size {w}x{h}");
        // 每个字形都应落在各自的前进位置上，而不是全部堆在行首。
        let mut occupied_cols = 0;
        for x in 0..w {
            if (0..h).any(|y| pixels[((y * w + x) * 4 + 3) as usize] > 0) {
                occupied_cols += 1;
            }
        }
        let (_, single_h, _) = raster_text(&font, "AB", 16.0, color);
        let (_, multi_h, _) = raster_text(&font, "A\nB", 16.0, color);
        assert!(multi_h > single_h, "newline should add a line: {multi_h} vs {single_h}");
        assert!(occupied_cols * 3 > w, "glyphs collapsed into a narrow column: {occupied_cols}/{w}");
        // 直通 alpha 颜色：不透明处 RGB 应保持原色。
        let idx = pixels.as_chunks::<4>().0.iter().position(|p| p[3] == 255).expect("opaque pixel");
        assert_eq!(&pixels[idx * 4..idx * 4 + 3], &[255, 255, 255]);
    }

    #[test]
    fn map_library_slots_follow_crystal_layout() {
        assert_eq!(map_lib_name(0).as_deref(), Some("Tiles"));
        assert_eq!(map_lib_name(1).as_deref(), Some("Smtiles"));
        assert_eq!(map_lib_name(2).as_deref(), Some("Objects"));
        assert_eq!(map_lib_name(3).as_deref(), Some("Objects2"));
        assert_eq!(map_lib_name(28).as_deref(), Some("Objects27"));
        assert_eq!(map_lib_name(90).as_deref(), Some("Objects_32bit"));
        assert_eq!(map_lib_name(22).as_deref(), Some("Objects21"));
        assert!(map_lib_name(100).is_none());
        assert!(map_lib_name(251).is_none());
    }

    #[test]
    fn npc_and_monster_library_names_follow_crystal_layout() {
        assert_eq!(npc_lib_name(0).as_deref(), Some("NPC/00"));
        assert_eq!(npc_lib_name(185).as_deref(), Some("NPC/185"));
        assert_eq!(npc_lib_name(1000).as_deref(), Some("Flag/00"));
        assert_eq!(npc_lib_name(1099).as_deref(), Some("Flag/99"));
        assert_eq!(npc_lib_name(1100), None);
        assert_eq!(npc_lib_name(2000), None);

        assert_eq!(monster_lib_name(0).as_deref(), Some("Monster/000"));
        assert_eq!(monster_lib_name(9).as_deref(), Some("Monster/009"));
        assert_eq!(monster_lib_name(247).as_deref(), Some("Monster/247"));
        assert_eq!(monster_lib_name(463).as_deref(), Some("Monster/463"));
        assert_eq!(monster_lib_name(900).as_deref(), Some("Dragon"));
        assert_eq!(monster_lib_name(901), None);
        assert_eq!(monster_lib_name(902).as_deref(), Some("Dragon"));
        assert_eq!(monster_lib_name(903).as_deref(), Some("Monster/247"));
        assert_eq!(monster_lib_name(905).as_deref(), Some("Monster/247"));
        assert_eq!(monster_lib_name(940).as_deref(), Some("Siege/00"));
        assert_eq!(monster_lib_name(944).as_deref(), Some("Siege/04"));
        assert_eq!(monster_lib_name(950).as_deref(), Some("Gate/00"));
        assert_eq!(monster_lib_name(964).as_deref(), Some("Gate/14"));
        assert_eq!(monster_lib_name(10000).as_deref(), Some("Pet/00"));
        assert_eq!(monster_lib_name(10014).as_deref(), Some("Pet/14"));
        assert_eq!(monster_lib_name(2000), None);
    }

    #[test]
    fn gold_frames_follow_amount_thresholds() {
        assert_eq!(gold_item_frame(0), 112);
        assert_eq!(gold_item_frame(99), 112);
        assert_eq!(gold_item_frame(100), 113);
        assert_eq!(gold_item_frame(199), 113);
        assert_eq!(gold_item_frame(200), 114);
        assert_eq!(gold_item_frame(499), 114);
        assert_eq!(gold_item_frame(500), 115);
        assert_eq!(gold_item_frame(999), 115);
        assert_eq!(gold_item_frame(1000), 116);
        assert_eq!(gold_item_frame(50_000), 116);
    }

    #[test]
    fn alpha_bbox_crops_transparent_border() {
        // 4x4 帧里只有 (1,2) 一个不透明像素 → 包围盒 1x1。
        let mut image = LibImage { width: 4, height: 4, pixels: vec![0; 64], ..Default::default() };
        image.pixels[(2 * 4 + 1) * 4 + 3] = 255;
        assert_eq!(alpha_bbox(&image), (1, 1));
        // 全透明退回整帧尺寸。
        let empty = LibImage { width: 4, height: 4, pixels: vec![0; 64], ..Default::default() };
        assert_eq!(alpha_bbox(&empty), (4, 4));
    }

    #[test]
    fn opens_entity_libraries_from_client_data() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../Crystal/Build/ClientData");
        if !root.join("Data/NPC/00.Lib").exists() {
            return;
        }
        // 资源目录是 `<dir>/Data/...`，这里直接用其父目录（ClientData）验证库路径解析。
        let mut res = Resources::new(root);
        if res.creator.is_none() {
            // 没有 SDL 纹理工厂时只验证帧表读取。
            let def = res.frame_def("NPC/00", 0).expect("NPC/00 Standing");
            assert_eq!((def.start, def.count, def.interval), (0, 4, 450));
            let def = res.frame_def("Monster/003", 21).expect("Hen Die");
            assert_eq!((def.start, def.count, def.interval), (144, 10, 100));
            assert!(res.frame_def("DNItems", 0).is_none());
        }
    }

    #[test]
    fn magic_libraries_cover_spell_cast_frames() {
        // 施法特效表里的关键起始帧 + 帧数都必须落在真实 Magic/Magic2/Magic3 图库帧范围内。
        let data = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../Crystal/Build/ClientData/Data");
        if !data.join("Magic.Lib").exists() {
            return;
        }
        let cases: [(&str, usize, usize); 9] = [
            ("Magic", 0, 10),     // FireBall
            ("Magic", 200, 10),   // Healing
            ("Magic", 3480, 10),  // CounterAttack 方向 0
            ("Magic2", 20, 3),    // ThunderBolt
            ("Magic2", 2140, 6),  // Haste
            ("Magic2", 2620, 20), // CrescentSlash
            ("Magic3", 680, 25),  // MoonMist
            ("Magic3", 2710, 8),  // OneWithNature
            ("Magic3", 2300, 8),  // PoisonShot
        ];
        let mut libs: HashMap<&str, MLibrary> = HashMap::new();
        for (name, base, count) in cases {
            let lib = libs.entry(name).or_insert_with(|| MLibrary::open(&data, name).expect(name));
            for i in base..base + count {
                let (w, h) = lib.frame_size(i).unwrap_or_else(|| panic!("{name} 缺少帧 {i}"));
                assert!(w > 0 && h > 0, "{name} 帧 {i} 为空 ({w}x{h})");
            }
        }
    }

    #[test]
    fn paperdoll_library_names_and_offsets_follow_player_object() {
        // 衣服：战士/法师/道士恒定 CArmour；刺客/弓手 altAnim 时 AArmour/ARArmour。
        assert_eq!(player_body_lib(CLASS_WARRIOR, 10, false).as_deref(), Some("CArmour/10"));
        assert_eq!(player_body_lib(CLASS_WARRIOR, 10, true).as_deref(), Some("CArmour/10"));
        assert_eq!(player_body_lib(CLASS_ASSASSIN, 3, true).as_deref(), Some("AArmour/03"));
        assert_eq!(player_body_lib(CLASS_ASSASSIN, 3, false).as_deref(), Some("CArmour/03"));
        assert_eq!(player_body_lib(CLASS_ARCHER, 2, true).as_deref(), Some("ARArmour/02"));
        assert_eq!(player_body_lib(CLASS_ARCHER, 99, true).as_deref(), Some("ARArmour/00"), "越界回退 00");

        // 头发：CHair/AHair/ARHair，9 个（00..08），超出为 None。
        assert_eq!(player_hair_lib(CLASS_WARRIOR, 0, false).as_deref(), Some("CHair/00"));
        assert_eq!(player_hair_lib(CLASS_WARRIOR, 8, false).as_deref(), Some("CHair/08"));
        assert_eq!(player_hair_lib(CLASS_WARRIOR, 9, false), None);
        assert_eq!(player_hair_lib(CLASS_ASSASSIN, 4, true).as_deref(), Some("AHair/04"));
        assert_eq!(player_hair_lib(CLASS_ARCHER, 5, true).as_deref(), Some("ARHair/05"));

        // 武器：普通 CWeapon；刺客职业武器交叉取 AWeapon R/L；弓手职业武器取 ARWeapon（alt 为 S）。
        assert!(has_class_weapon(CLASS_ASSASSIN, 105));
        assert!(!has_class_weapon(CLASS_ASSASSIN, 5));
        assert!(has_class_weapon(CLASS_ARCHER, 205));
        assert!(!has_class_weapon(CLASS_WARRIOR, 205));
        assert_eq!(player_weapon_libs(CLASS_WARRIOR, 13, false),
            (Some("CWeapon/13".into()), None));
        assert_eq!(player_weapon_libs(CLASS_WARRIOR, -1, false), (None, None));
        assert_eq!(player_weapon_libs(CLASS_WARRIOR, 79, false), (None, None));
        assert_eq!(player_weapon_libs(CLASS_ASSASSIN, 104, true),
            (Some("AWeapon/04 R".into()), Some("AWeapon/04 L".into())));
        assert_eq!(player_weapon_libs(CLASS_ASSASSIN, 104, false),
            (Some("AWeapon/04 R".into()), Some("AWeapon/04 L".into())));
        assert_eq!(player_weapon_libs(CLASS_ASSASSIN, 7, false),
            (Some("CWeapon/07".into()), None), "刺客拿普通武器用 CWeapon");
        assert_eq!(player_weapon_libs(CLASS_ARCHER, 203, true),
            (None, Some("ARWeapon/03 S".into())));
        assert_eq!(player_weapon_libs(CLASS_ARCHER, 203, false),
            (None, Some("ARWeapon/03".into())));
        assert_eq!(player_weapon_effect_lib(0), None);
        assert_eq!(player_weapon_effect_lib(3).as_deref(), Some("CWeaponEffect/03"));
        assert_eq!(player_weapon_effect_lib(66).as_deref(), Some("CWeaponEffect/66"));
        assert_eq!(player_weapon_effect_lib(67), None);
        assert_eq!(player_wing_lib(0), None);
        assert_eq!(player_wing_lib(2).as_deref(), Some("CHumEffect/01"));
        assert_eq!(player_wing_lib(100), None);

        // 帧号偏移：男性 0；女性 808/416/840；刺客 alt 512/544；弓手 alt 352。
        assert_eq!(player_layer_offsets(CLASS_WARRIOR, 0, false), (0, 0, 0));
        assert_eq!(player_layer_offsets(CLASS_WARRIOR, 1, false), (808, 416, 840));
        assert_eq!(player_layer_offsets(CLASS_ASSASSIN, 1, true), (512, 512, 544));
        assert_eq!(player_layer_offsets(CLASS_ASSASSIN, 1, false), (808, 416, 840));
        assert_eq!(player_layer_offsets(CLASS_ARCHER, 1, true), (352, 352, 352));
        assert_eq!(player_layer_offsets(CLASS_ARCHER, 0, true), (0, 0, 0));
    }

    #[test]
    fn text_texture_cache_evicts_oldest_over_budget() {
        let mut res = Resources::new(PathBuf::new());
        let key_of = |index: usize| format!("T::text-{index}::12::[255, 255, 255, 255]");
        for index in 0..(MAX_TEXT_TEXTURES + 5) {
            let key = key_of(index);
            res.textures.insert(key.clone(), None);
            res.text_tex_bytes.insert(key.clone(), 64);
            res.text_tex_total += 64;
            res.mark_tex_used(&key);
        }
        // 让最早的一条变成最近使用：LRU 应保留它，转而淘汰接下来的最旧条目。
        let hot = key_of(0);
        res.mark_tex_used(&hot);
        res.evict_text_textures();
        assert_eq!(res.text_tex_bytes.len(), MAX_TEXT_TEXTURES);
        assert!(res.text_tex_total <= MAX_TEXT_TEXTURE_BYTES);
        assert!(res.text_tex_bytes.contains_key(&hot), "最近使用的文本纹理应保留");
        assert!(!res.textures.contains_key(&key_of(1)), "最旧的文本纹理应被淘汰");
        assert!(!res.text_tex_bytes.contains_key(&key_of(1)));
        let newest = key_of(MAX_TEXT_TEXTURES + 4);
        assert!(res.textures.contains_key(&newest));

        // 单条超过字节预算时也应能淘汰，不能因为只剩一条而死循环。
        let mut small = Resources::new(PathBuf::new());
        let huge = "T::huge::16::[255, 255, 255, 255]".to_string();
        small.textures.insert(huge.clone(), None);
        small.text_tex_bytes.insert(huge.clone(), MAX_TEXT_TEXTURE_BYTES + 1);
        small.text_tex_total = MAX_TEXT_TEXTURE_BYTES + 1;
        small.evict_text_textures();
        assert!(small.text_tex_bytes.is_empty());
        assert!(!small.textures.contains_key(&huge));
    }

    #[test]
    fn map_texture_cache_evicts_only_oldest_quarter() {
        let mut res = Resources::new(PathBuf::new());
        res.textures.insert("Tiles:0".to_string(), None);
        for index in 0..=MAX_MAP_TEXTURES {
            res.store_map_texture(format!("map:0:{index}"), None);
        }
        assert_eq!(res.map_tex_keys.len(), KEEP_MAP_TEXTURES_AFTER_EVICT);
        assert_eq!(
            res.textures.keys().filter(|k| k.starts_with("map:")).count(),
            KEEP_MAP_TEXTURES_AFTER_EVICT
        );
        assert!(!res.textures.contains_key("map:0:0"), "最旧的地图纹理应被淘汰");
        assert!(res.textures.contains_key(&format!("map:0:{MAX_MAP_TEXTURES}")));
        assert!(res.textures.contains_key("Tiles:0"), "非地图缓存不应受影响");
    }
}
