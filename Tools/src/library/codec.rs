//! Crystal `.Lib` 图库编解码（v0 / v1 / v2 / v3）。
//!
//! - v0：无版本号，DXT1 图像，头部 `i32 count` + `count` 个偏移。
//! - v1：头部 `i32 1`, `i32 count` + `count` 个偏移，DXT1 图像 + 可选 mask 层。
//! - v2：头部 `i32 2`, `i32 count` + `count` 个偏移，GZip(BGRA) 图像 + 可选 mask 层。
//! - v3：头部 `i32 3`, `i32 count`, `i32 frameSeek` + `count` 个偏移，
//!       图像数据后还有动作帧表。
//!
//! 保存时统一输出 v3，并采用「写 .tmp → 备份旧档 → 原子替换」流程，避免半截文件。

use super::dxt;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use image::RgbaImage;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub const LIB_VERSION: u32 = 3;
const MAX_FRAME_BYTES: usize = 256 * 1024 * 1024;

/// v3 动作帧表项。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameDef {
    pub action: u8,
    pub start: i32,
    pub count: i32,
    pub skip: i32,
    pub interval: i32,
    pub effect_start: i32,
    pub effect_count: i32,
    pub effect_skip: i32,
    pub effect_interval: i32,
    pub reverse: bool,
    pub blend: bool,
}

impl FrameDef {
    pub fn offset(&self) -> i32 {
        self.count + self.skip
    }
    pub fn effect_offset(&self) -> i32 {
        self.effect_count + self.effect_skip
    }
    pub fn new(start: i32, count: i32, skip: i32, interval: i32) -> Self {
        Self {
            action: 0,
            start,
            count,
            skip,
            interval,
            effect_start: 0,
            effect_count: 0,
            effect_skip: 0,
            effect_interval: 0,
            reverse: false,
            blend: false,
        }
    }
}

/// 一层图像数据（主图层或遮罩层）。
#[derive(Clone, Debug, Default)]
pub struct Layer {
    pub width: i16,
    pub height: i16,
    pub x: i16,
    pub y: i16,
    pub shadow_x: i16,
    pub shadow_y: i16,
    pub shadow: u8,
    pub data: Vec<u8>,
    /// 解码后的 RGBA 图像缓存；None 表示尚未解码。
    pub decoded: Option<RgbaImage>,
}

impl Layer {
    pub fn is_empty(&self) -> bool {
        self.width <= 0 || self.height <= 0 || self.data.len() <= 8
    }
}

/// 一帧图像（主图层 + 可选遮罩层）。
#[derive(Clone, Debug, Default)]
pub struct LibFrame {
    pub image: Layer,
    pub mask: Option<Layer>,
    pub dirty: bool,
}

/// 打开的一个图库文件。
#[derive(Clone, Debug)]
pub struct LibFile {
    pub path: PathBuf,
    /// 原始版本：0 / 1 / 2 / 3（转换来的 WTL/WeMade 视为 3）。
    pub version: u32,
    pub frames: Vec<LibFrame>,
    pub frame_defs: Vec<FrameDef>,
    pub modified: bool,
}

/// C# `FrameSet.DefaultMonsterFrameSet` 对应动作值（MirAction）。
pub const ACTION_STANDING: u8 = 0;
pub const ACTION_WALKING: u8 = 2;
pub const ACTION_HARVEST: u8 = 6;
pub const ACTION_ATTACK1: u8 = 9;
pub const ACTION_STRUCK: u8 = 3;
pub const ACTION_DIE: u8 = 8;
pub const ACTION_DEAD: u8 = 10;
pub const ACTION_REVIVE: u8 = 12;

pub const MIR_ACTION_NAMES: &[(u8, &str)] = &[
    (0, "Standing 站立"),
    (1, "Run 跑动"),
    (2, "Walking 行走"),
    (3, "Struck 受击"),
    (4, "Pushed 击退"),
    (5, "Turn 转身"),
    (6, "Harvest 采集"),
    (7, "Attack2 攻击2"),
    (8, "Die 倒下"),
    (9, "Attack1 攻击1"),
    (10, "Dead 尸体"),
    (11, "Sitting 坐下"),
    (12, "Revive 复活"),
    (13, "Magic 魔法"),
    (14, "Spell 施法"),
    (15, "HorseWalk 骑马"),
    (16, "HorseRun 马跑"),
    (17, "HorseAttack 马战"),
    (18, "HorseStruck 马受击"),
    (19, "HorseDie 马倒下"),
    (20, "HorseDead 马尸"),
    (21, "Fishing 钓鱼"),
    (22, "UseItem 使用物品"),
    (23, "Emote 表情"),
    (24, "Mount 上马"),
    (25, "Unmount 下马"),
    (26, "Attack3 攻击3"),
    (27, "Attack4 攻击4"),
    (28, "Walk 游走"),
    (29, "Dash 冲刺"),
    (30, "Special 特殊"),
];

pub fn action_name(action: u8) -> String {
    MIR_ACTION_NAMES
        .iter()
        .find(|(a, _)| *a == action)
        .map(|(_, n)| (*n).to_owned())
        .unwrap_or_else(|| format!("动作 {action}"))
}

pub fn default_monster_frames() -> Vec<FrameDef> {
    let mut defs = vec![
        FrameDef::new(0, 4, 0, 500),
        FrameDef::new(32, 6, 0, 100),
        FrameDef::new(80, 6, 0, 100),
        FrameDef::new(128, 2, 0, 200),
        FrameDef::new(144, 10, 0, 100),
        FrameDef::new(153, 1, 9, 1000),
        FrameDef::new(144, 10, 0, 100),
    ];
    for (def, action) in defs.iter_mut().zip([
        ACTION_STANDING,
        ACTION_WALKING,
        ACTION_ATTACK1,
        ACTION_STRUCK,
        ACTION_DIE,
        ACTION_DEAD,
        ACTION_REVIVE,
    ]) {
        def.action = action;
    }
    defs[6].reverse = true;
    defs
}

pub fn default_npc_frames() -> Vec<FrameDef> {
    let mut standing = FrameDef::new(0, 4, 0, 450);
    standing.action = ACTION_STANDING;
    let mut harvest = FrameDef::new(12, 10, 0, 200);
    harvest.action = ACTION_HARVEST;
    vec![standing, harvest]
}

impl LibFile {
    /// 新建空图库（v3）。
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            version: LIB_VERSION,
            frames: Vec::new(),
            frame_defs: Vec::new(),
            modified: false,
        }
    }

    /// 打开任意支持的图库格式（`.Lib` v0/v1/v2/v3、`.WTL`、`.Wil`/`.Wzl`/`.Miz`）。
    pub fn open_any(path: &Path) -> Result<Self, String> {
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        match ext.as_str() {
            "wtl" => {
                let mut lib = super::wtl::load_wtl(path)?;
                lib.path = path.with_extension("Lib");
                Ok(lib)
            }
            "wil" | "wzl" | "miz" => {
                let mut lib = super::wemade::load_wemade(path)?;
                lib.path = path.with_extension("Lib");
                Ok(lib)
            }
            _ => Self::open_lib(path),
        }
    }

    /// 打开 `.Lib` 文件（v0/v1/v2/v3），仅解析索引与帧头，图像按需解码。
    pub fn open_lib(path: &Path) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("无法读取 {}：{e}", path.display()))?;
        if bytes.len() < 4 {
            return Err("文件过短，不是有效的图库".into());
        }
        let mut r = BinReader::new(&bytes);
        let first = r.i32()?;
        let (version, count, frame_seek) = match first {
            0 => (0u32, r.i32()?, None),
            1 => (1u32, r.i32()?, None),
            2 => (2u32, r.i32()?, None),
            3 => (3u32, r.i32()?, Some(r.i32()?)),
            v => {
                return Err(format!(
                    "不支持的图库版本 {v}（预期 0/1/2/3；WTL/WeMade 请使用转换功能）"
                ))
            }
        };
        if !(0..=500_000).contains(&count) {
            return Err(format!("异常的帧数量 {count}"));
        }
        let count = count as usize;
        let mut offsets = Vec::with_capacity(count);
        for _ in 0..count {
            offsets.push(r.i32()?);
        }
        let mut frames = Vec::with_capacity(count);
        for offset in offsets {
            if offset <= 0 {
                frames.push(LibFrame::default());
                continue;
            }
            if offset as usize >= bytes.len() {
                return Err(format!("帧偏移 {offset} 超出文件大小 {}", bytes.len()));
            }
            let mut fr = BinReader::new_at(&bytes, offset as usize);
            let mut image = Layer {
                width: fr.i16()?,
                height: fr.i16()?,
                x: fr.i16()?,
                y: fr.i16()?,
                shadow_x: if version >= 1 { fr.i16()? } else { 0 },
                shadow_y: if version >= 1 { fr.i16()? } else { 0 },
                shadow: if version >= 1 { fr.u8()? } else { 0 },
                ..Default::default()
            };
            let length = fr.i32()?;
            if length < 0 || length as usize > MAX_FRAME_BYTES {
                return Err(format!("异常的帧数据长度 {length}"));
            }
            image.data = fr.bytes(length as usize)?.to_vec();
            let mask = if version >= 1 && (image.shadow & 0x80) != 0 {
                let mut mask = Layer {
                    width: fr.i16()?,
                    height: fr.i16()?,
                    x: fr.i16()?,
                    y: fr.i16()?,
                    ..Default::default()
                };
                let mlen = fr.i32()?;
                if mlen < 0 || mlen as usize > MAX_FRAME_BYTES {
                    return Err(format!("异常的遮罩数据长度 {mlen}"));
                }
                mask.data = fr.bytes(mlen as usize)?.to_vec();
                Some(mask)
            } else {
                None
            };
            // v1 的 mask 层位于_length 之后，上面的读取位置已经紧接 FBytes，
            // 与 C# BinaryReader 行为一致。
            frames.push(LibFrame {
                image,
                mask,
                dirty: false,
            });
        }
        let mut frame_defs = Vec::new();
        if let Some(seek) = frame_seek {
            if seek > 0 && (seek as usize) < bytes.len() {
                let mut fr = BinReader::new_at(&bytes, seek as usize);
                if let Ok(fc) = fr.i32() {
                    if (0..=512).contains(&fc) {
                        for _ in 0..fc {
                            if let Ok(def) = read_frame_def(&mut fr) {
                                frame_defs.push(def);
                            } else {
                                break;
                            }
                        }
                    }
                }
            }
        }
        Ok(Self {
            path: path.to_path_buf(),
            version,
            frames,
            frame_defs,
            modified: false,
        })
    }

    /// 取某帧渲染用 RGBA 图像（含遮罩叠加），按需解码并缓存。
    pub fn frame_rgba(&mut self, index: usize, include_mask: bool) -> Option<RgbaImage> {
        let frame = self.frames.get_mut(index)?;
        let version = self.version;
        decode_layer(&mut frame.image, version)?;
        let mut base = frame.image.decoded.clone()?;
        if include_mask {
            if let Some(mask) = frame.mask.as_mut() {
                decode_layer(mask, version);
                if let Some(mask_img) = &mask.decoded {
                    alpha_over(&mut base, mask_img, mask.x, mask.y);
                }
            }
        }
        Some(base)
    }

    /// 生成 64x64 居中缩略图（与 C# GetPreview 一致）。
    pub fn preview(&mut self, index: usize) -> Option<RgbaImage> {
        let rgba = self.frame_rgba(index, true)?;
        let mut thumb = RgbaImage::new(64, 64);
        let w = (rgba.width() as i32).min(64);
        let h = (rgba.height() as i32).min(64);
        if w <= 0 || h <= 0 {
            return Some(thumb);
        }
        let scaled = image::imageops::resize(
            &rgba,
            w as u32,
            h as u32,
            image::imageops::FilterType::Nearest,
        );
        let ox = (64 - w) / 2;
        let oy = (64 - h) / 2;
        image::imageops::overlay(&mut thumb, &scaled, ox as i64, oy as i64);
        Some(thumb)
    }

    /// 替换指定帧（编码为 v3 的 GZip(BGRA) 格式）。
    pub fn replace_frame(
        &mut self,
        index: usize,
        rgba: RgbaImage,
        x: i16,
        y: i16,
        remove_black: bool,
        mask: Option<(RgbaImage, i16, i16)>,
    ) -> Result<(), String> {
        let frame = self.frames.get_mut(index).ok_or("帧索引越界")?;
        let data = encode_rgba(&rgba, remove_black)?;
        frame.image = Layer {
            width: rgba.width() as i16,
            height: rgba.height() as i16,
            x,
            y,
            shadow_x: frame.image.shadow_x,
            shadow_y: frame.image.shadow_y,
            shadow: frame.image.shadow & 0x7F,
            data: data.clone(),
            decoded: Some(rgba),
        };
        frame.dirty = true;
        if let Some((mrgba, mx, my)) = mask {
            let mdata = encode_rgba(&mrgba, remove_black)?;
            frame.image.shadow |= 0x80;
            frame.mask = Some(Layer {
                width: mrgba.width() as i16,
                height: mrgba.height() as i16,
                x: mx,
                y: my,
                shadow_x: 0,
                shadow_y: 0,
                shadow: 0,
                data: mdata,
                decoded: Some(mrgba),
            });
        } else {
            frame.image.shadow &= 0x7F;
            frame.mask = None;
        }
        let _ = data;
        self.modified = true;
        Ok(())
    }

    /// 追加一帧到末尾。
    pub fn add_frame(
        &mut self,
        rgba: RgbaImage,
        x: i16,
        y: i16,
        remove_black: bool,
        mask: Option<(RgbaImage, i16, i16)>,
    ) -> Result<usize, String> {
        let idx = self.frames.len();
        self.frames.push(LibFrame::default());
        self.replace_frame(idx, rgba, x, y, remove_black, mask)?;
        Ok(idx)
    }

    /// 在指定位置插入一帧。
    pub fn insert_frame(
        &mut self,
        index: usize,
        rgba: RgbaImage,
        x: i16,
        y: i16,
        remove_black: bool,
        mask: Option<(RgbaImage, i16, i16)>,
    ) -> Result<(), String> {
        let index = index.min(self.frames.len());
        self.frames.insert(index, LibFrame::default());
        self.replace_frame(index, rgba, x, y, remove_black, mask)?;
        Ok(())
    }

    /// 删除一帧；若只剩最后一帧则清空整个库（与 C# 一致）。
    pub fn remove_frame(&mut self, index: usize) {
        if index >= self.frames.len() {
            return;
        }
        if self.frames.len() <= 1 {
            self.frames.clear();
        } else {
            self.frames.remove(index);
        }
        self.modified = true;
    }

    /// 修改帧偏移。
    pub fn set_offset(&mut self, index: usize, x: i16, y: i16) {
        if let Some(frame) = self.frames.get_mut(index) {
            frame.image.x = x;
            frame.image.y = y;
            if let Some(mask) = frame.mask.as_mut() {
                mask.x = x;
                mask.y = y;
            }
            frame.dirty = true;
            self.modified = true;
        }
    }

    /// 批量偏移（delta 累加）。
    pub fn shift_offset(&mut self, index: usize, dx: i16, dy: i16) {
        if let Some(frame) = self.frames.get_mut(index) {
            frame.image.x = frame.image.x.saturating_add(dx);
            frame.image.y = frame.image.y.saturating_add(dy);
            frame.dirty = true;
            self.modified = true;
        }
    }

    /// 移除空白帧（data <= 8 字节；safe 模式还要求 X/Y 为 0）。
    pub fn remove_blanks(&mut self, safe: bool) -> usize {
        let mut removed = 0;
        for i in (0..self.frames.len()).rev() {
            let frame = &self.frames[i];
            let blank = frame.image.data.len() <= (if self.version >= 2 { 24 } else { 8 });
            if blank && (!safe || (frame.image.x == 0 && frame.image.y == 0)) {
                self.frames.remove(i);
                removed += 1;
            }
        }
        if removed > 0 {
            self.modified = true;
        }
        removed
    }

    /// 统计空白帧数量（不解码图像）。
    pub fn count_blanks(&self) -> usize {
        let limit = if self.version >= 2 { 24 } else { 8 };
        self.frames
            .iter()
            .filter(|f| f.image.data.len() <= limit)
            .count()
    }

    /// 导出单帧为 RGBA 图像（含遮罩）。
    pub fn export_frame(&mut self, index: usize) -> Option<RgbaImage> {
        self.frame_rgba(index, true)
    }

    /// 序列化为 v3 `.Lib` 字节。
    pub fn to_v3_bytes(&mut self) -> Result<Vec<u8>, String> {
        let count = self.frames.len();
        let header_len = 12usize + count * 4;
        let mut body = Vec::new();
        let mut offsets = Vec::with_capacity(count);
        for frame in self.frames.iter_mut() {
            offsets.push((header_len + body.len()) as i32);
            write_frame(&mut body, frame)?;
        }
        let frame_seek = (header_len + body.len()) as i32;
        let mut out = Vec::with_capacity(frame_seek as usize + 4 + self.frame_defs.len() * 38);
        out.extend_from_slice(&LIB_VERSION.to_le_bytes());
        out.extend_from_slice(&(count as i32).to_le_bytes());
        out.extend_from_slice(&frame_seek.to_le_bytes());
        for off in offsets {
            out.extend_from_slice(&off.to_le_bytes());
        }
        out.extend_from_slice(&body);
        out.extend_from_slice(&(self.frame_defs.len() as i32).to_le_bytes());
        for def in &self.frame_defs {
            out.push(def.action);
            out.extend_from_slice(&def.start.to_le_bytes());
            out.extend_from_slice(&def.count.to_le_bytes());
            out.extend_from_slice(&def.skip.to_le_bytes());
            out.extend_from_slice(&def.interval.to_le_bytes());
            out.extend_from_slice(&def.effect_start.to_le_bytes());
            out.extend_from_slice(&def.effect_count.to_le_bytes());
            out.extend_from_slice(&def.effect_skip.to_le_bytes());
            out.extend_from_slice(&def.effect_interval.to_le_bytes());
            out.push(u8::from(def.reverse));
            out.push(u8::from(def.blend));
        }
        Ok(out)
    }

    /// 原子保存到指定路径（写 .tmp → 备份旧文件 → 替换）。
    pub fn save_to(&mut self, path: &Path) -> Result<(), String> {
        let bytes = self.to_v3_bytes()?;
        atomic_write(path, &bytes)?;
        self.path = path.to_path_buf();
        self.version = LIB_VERSION;
        self.modified = false;
        Ok(())
    }

    /// 保存到当前路径。
    pub fn save(&mut self) -> Result<(), String> {
        let path = self.path.clone();
        self.save_to(&path)
    }
}

/// 原子写文件：先写 `<path>.tmp` 并同步，再把旧文件改名为 `.bak`，顶上后删除备份。
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("无法创建目录 {}：{e}", parent.display()))?;
        }
    }
    let tmp = PathBuf::from(format!("{}.tmp", path.display()));
    let bak = PathBuf::from(format!("{}.bak", path.display()));
    {
        let mut f = std::fs::File::create(&tmp)
            .map_err(|e| format!("无法创建临时文件 {}：{e}", tmp.display()))?;
        f.write_all(bytes)
            .map_err(|e| format!("写入临时文件失败：{e}"))?;
        f.sync_all().map_err(|e| format!("刷新临时文件失败：{e}"))?;
    }
    let had_old = path.exists();
    if had_old {
        let _ = std::fs::remove_file(&bak);
        std::fs::rename(path, &bak)
            .map_err(|e| format!("无法备份旧文件 {}：{e}", path.display()))?;
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        if had_old {
            let _ = std::fs::rename(&bak, path);
        }
        return Err(format!("替换文件失败 {}：{e}", path.display()));
    }
    if had_old {
        let _ = std::fs::remove_file(&bak);
    }
    Ok(())
}

fn read_frame_def(r: &mut BinReader<'_>) -> Result<FrameDef, String> {
    let action = r.u8()?;
    let start = r.i32()?;
    let count = r.i32()?;
    let skip = r.i32()?;
    let interval = r.i32()?;
    let effect_start = r.i32()?;
    let effect_count = r.i32()?;
    let effect_skip = r.i32()?;
    let effect_interval = r.i32()?;
    let reverse = r.u8()? != 0;
    let blend = r.u8()? != 0;
    Ok(FrameDef {
        action,
        start,
        count,
        skip,
        interval,
        effect_start,
        effect_count,
        effect_skip,
        effect_interval,
        reverse,
        blend,
    })
}

/// 解码单层数据为 RGBA 并缓存。
pub fn decode_layer(layer: &mut Layer, version: u32) -> Option<&RgbaImage> {
    if layer.decoded.is_some() {
        return layer.decoded.as_ref();
    }
    if layer.is_empty() {
        return None;
    }
    let w = layer.width as usize;
    let h = layer.height as usize;
    let bgra = match version {
        0 | 1 => {
            let w4 = w + (4 - w % 4) % 4;
            let h4 = h + (4 - h % 4) % 4;
            dxt::decompress(&layer.data, w4, h4, 1).ok()?
        }
        _ => {
            let mut out = Vec::with_capacity(w * h * 4);
            GzDecoder::new(&layer.data[..]).read_to_end(&mut out).ok()?;
            if out.len() < w * h * 4 {
                return None;
            }
            out.truncate(w * h * 4);
            out
        }
    };
    let rgba = dxt::bgra_to_rgba(&bgra);
    let img = RgbaImage::from_raw(w as u32, h as u32, rgba)?;
    layer.decoded = Some(img);
    layer.decoded.as_ref()
}

/// 把 RGBA 图像编码成 v3 的 GZip(BGRA) 数据。
pub fn encode_rgba(rgba: &RgbaImage, remove_black: bool) -> Result<Vec<u8>, String> {
    let mut bgra = dxt::rgba_to_bgra(rgba.as_raw());
    if remove_black {
        for px in bgra.as_chunks_mut::<4>().0 {
            if px[0] == 0 && px[1] == 0 && px[2] == 0 {
                px[3] = 0;
            }
        }
    }
    let mut enc = GzEncoder::new(Vec::new(), Compression::default());
    enc.write_all(&bgra)
        .map_err(|e| format!("GZip 压缩失败：{e}"))?;
    enc.finish().map_err(|e| format!("GZip 完成失败：{e}"))
}

fn write_frame(out: &mut Vec<u8>, frame: &LibFrame) -> Result<(), String> {
    // 若帧被修改过但缺少解码缓存，数据保持原样；否则确保存在 v3 数据。
    if frame.dirty && frame.image.decoded.is_none() {
        return Err("帧已标记为修改但缺少图像数据".into());
    }
    let img = &frame.image;
    out.extend_from_slice(&img.width.to_le_bytes());
    out.extend_from_slice(&img.height.to_le_bytes());
    out.extend_from_slice(&img.x.to_le_bytes());
    out.extend_from_slice(&img.y.to_le_bytes());
    out.extend_from_slice(&img.shadow_x.to_le_bytes());
    out.extend_from_slice(&img.shadow_y.to_le_bytes());
    let mask_flag = if frame.mask.is_some() {
        img.shadow | 0x80
    } else {
        img.shadow & 0x7F
    };
    out.push(mask_flag);
    out.extend_from_slice(&(img.data.len() as i32).to_le_bytes());
    out.extend_from_slice(&img.data);
    if let Some(mask) = &frame.mask {
        out.extend_from_slice(&mask.width.to_le_bytes());
        out.extend_from_slice(&mask.height.to_le_bytes());
        out.extend_from_slice(&mask.x.to_le_bytes());
        out.extend_from_slice(&mask.y.to_le_bytes());
        out.extend_from_slice(&(mask.data.len() as i32).to_le_bytes());
        out.extend_from_slice(&mask.data);
    }
    Ok(())
}

/// Alpha 混合：把上层 `over` 按 (x, y) 叠加到 `base`。
fn alpha_over(base: &mut RgbaImage, over: &RgbaImage, x: i16, y: i16) {
    let ox = x as i64;
    let oy = y as i64;
    for (px, py, pixel) in over.enumerate_pixels() {
        let dx = px as i64 + ox;
        let dy = py as i64 + oy;
        if dx < 0 || dy < 0 || dx >= base.width() as i64 || dy >= base.height() as i64 {
            continue;
        }
        let dst = base.get_pixel_mut(dx as u32, dy as u32);
        let a = pixel[3] as f32 / 255.0;
        if a <= 0.0 {
            continue;
        }
        for c in 0..3 {
            dst[c] = (pixel[c] as f32 * a + dst[c] as f32 * (1.0 - a)) as u8;
        }
        dst[3] = ((a + dst[3] as f32 / 255.0 * (1.0 - a)) * 255.0) as u8;
    }
}

/// 简单的游标读取器。
pub(crate) struct BinReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> BinReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }
    pub fn new_at(data: &'a [u8], pos: usize) -> Self {
        Self { data, pos }
    }
    pub fn pos(&self) -> usize {
        self.pos
    }
    pub fn set_pos(&mut self, pos: usize) {
        self.pos = pos;
    }
    #[allow(dead_code)]
    pub fn len(&self) -> usize {
        self.data.len()
    }
    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }
    #[allow(dead_code)]
    pub fn i8(&mut self) -> Result<i8, String> {
        Ok(self.u8()? as i8)
    }
    pub fn u8(&mut self) -> Result<u8, String> {
        let b = *self.data.get(self.pos).ok_or("读取越界：u8")?;
        self.pos += 1;
        Ok(b)
    }
    pub fn i16(&mut self) -> Result<i16, String> {
        let b = self.bytes(2)?;
        Ok(i16::from_le_bytes([b[0], b[1]]))
    }
    pub fn u16(&mut self) -> Result<u16, String> {
        let b = self.bytes(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    pub fn i32(&mut self) -> Result<i32, String> {
        let b = self.bytes(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.pos.checked_add(n).ok_or("读取越界：长度溢出")?;
        let slice = self
            .data
            .get(self.pos..end)
            .ok_or_else(|| format!("读取越界：需要 {n} 字节，位置 {}", self.pos))?;
        self.pos = end;
        Ok(slice)
    }
    pub fn skip(&mut self, n: usize) -> Result<(), String> {
        let end = self.pos.checked_add(n).ok_or("跳过越界")?;
        if end > self.data.len() {
            return Err("跳过越界".into());
        }
        self.pos = end;
        Ok(())
    }
}

/// 从 C# `BinaryReader.ReadString` 读取 7 位变长长度前缀的 UTF-8 字符串。
#[allow(dead_code)]
pub(crate) fn read_cs_string(r: &mut BinReader<'_>) -> Result<String, String> {
    let mut len: usize = 0;
    let mut shift = 0u32;
    for _ in 0..5 {
        let b = r.u8()?;
        len |= ((b & 0x7F) as usize) << shift;
        if b & 0x80 == 0 {
            break;
        }
        shift += 7;
    }
    let bytes = r.bytes(len)?;
    String::from_utf8(bytes.to_vec()).map_err(|e| format!("无效的字符串：{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_v3_save_and_open() {
        let mut lib = LibFile::new(PathBuf::from("dummy.Lib"));
        let img = RgbaImage::from_pixel(8, 8, image::Rgba([200, 100, 50, 255]));
        lib.add_frame(img, 3, -2, true, None).unwrap();
        lib.frame_defs = default_monster_frames();
        let bytes = lib.to_v3_bytes().unwrap();
        let tmp = std::env::temp_dir().join("rustcrystal_tools_roundtrip.Lib");
        atomic_write(&tmp, &bytes).unwrap();
        let mut opened = LibFile::open_lib(&tmp).unwrap();
        assert_eq!(opened.frames.len(), 1);
        assert_eq!(
            (opened.frames[0].image.width, opened.frames[0].image.height),
            (8, 8)
        );
        assert_eq!(
            (opened.frames[0].image.x, opened.frames[0].image.y),
            (3, -2)
        );
        assert_eq!(opened.frame_defs.len(), 7);
        let decoded = opened.frame_rgba(0, true).unwrap();
        assert_eq!(decoded.get_pixel(0, 0).0, [200, 100, 50, 255]);
        let _ = std::fs::remove_file(&tmp);
    }
}
