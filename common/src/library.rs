//! Crystal 客户端 `.Lib` 图库读取。
//!
//! 文件格式（与 C# `Client/MirGraphics/MLibrary.cs` 一致）：
//! - `int32 version`（>= 2，v3 时多一个 `int32 frameSeek`）
//! - `int32 count`
//! - `count` 个 `int32` 帧偏移；0 表示空帧
//! - 每个偏移处是 `MImage` 头：
//!   `i16 width, i16 height, i16 x, i16 y, i16 shadowX, i16 shadowY,
//!    u8 shadow, i32 length`
//!   `shadow & 0x80 != 0` 时跳过 `length` 字节后还有一个 12 字节 mask 头。
//! - 图像数据是 gzip 压缩的 32 位 BGRA（D3D A8R8G8B8）像素。
//! - v3 在 `frameSeek` 处还有一张动作帧表（怪物/NPC 库）：`i32 frameCount`，随后每项
//!   `u8 action + Frame`（8 个 `i32` + `bool reverse` + `bool blend`）。

use flate2::read::GzDecoder;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// `.Lib` v3 内嵌的帧表项（对应 C# `Frame`）：某动作从第几帧开始、每个方向几帧、帧间隔多少毫秒。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LibFrame {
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

impl LibFrame {
    /// 只填起始帧/帧数/跳过数/间隔的常量构造函数（无特效层）。
    pub const fn simple(start: i32, count: i32, skip: i32, interval: i32) -> Self {
        Self {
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

    /// 每个方向占用的帧数（C# `Frame.OffSet`）。
    pub fn offset(&self) -> i32 {
        self.count + self.skip
    }

    /// 特效层每个方向占用的帧数（C# `Frame.EffectOffSet`）。
    pub fn effect_offset(&self) -> i32 {
        self.effect_count + self.effect_skip
    }
}

/// 图库中的单帧图像（已解码为 RGBA）。
#[derive(Clone, Debug, Default)]
pub struct LibImage {
    pub width: u16,
    pub height: u16,
    /// 相对绘制锚点的偏移（UseOffSet）。
    pub x: i16,
    pub y: i16,
    /// RGBA8888 像素，长度 = width * height * 4。
    pub pixels: Vec<u8>,
}

impl LibImage {
    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0 || self.pixels.is_empty()
    }
}

/// 一个 `.Lib` 文件。按需读取帧，不会一次把整库载入内存。
pub struct MLibrary {
    #[allow(dead_code)]
    path: PathBuf,
    reader: BufReader<File>,
    offsets: Vec<i32>,
    /// 每帧宽高缓存：`(u16::MAX, u16::MAX)` 表示尚未读取，`(0, 0)` 表示空帧/无效帧。
    /// 地图渲染每帧都要查可视格内几十上百个图块的尺寸，缓存后不再重复磁盘寻道。
    sizes: Vec<(u16, u16)>,
    /// v3 动作帧表（怪物/NPC 动画用；普通 UI 库为空）。
    frames: Vec<(u8, LibFrame)>,
}

impl MLibrary {
    /// 打开图库。`base` 是资源根目录，`name` 是不带扩展名的库名。
    pub fn open(base: &Path, name: &str) -> std::io::Result<Self> {
        let path = base.join(format!("{name}.Lib"));
        Self::open_path(path)
    }

    pub fn open_path(path: PathBuf) -> std::io::Result<Self> {
        // 地图库在发布目录里是渐进下载留下的 `X.Lib.partial`（内容完整、只是后缀不同），
        // 正式 `.Lib` 不存在时回退到 `.partial`，与 C# 客户端兼容。
        let path = if path.exists() {
            path
        } else {
            let partial = PathBuf::from(format!("{}.partial", path.display()));
            if partial.exists() { partial } else { path }
        };
        let mut reader = BufReader::new(File::open(&path)?);
        let version = read_i32(&mut reader).ok_or_else(|| truncated("Lib 版本"))?;
        if version < 2 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("不支持的 Lib 版本 {version}"),
            ));
        }
        let count = read_i32(&mut reader).ok_or_else(|| truncated("Lib 帧数"))?;
        // 地图大库帧数很多（Tiles.Lib 15.5 万帧），上限放宽到 50 万。
        if count < 0 || count > 500_000 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("异常的帧数量 {count}"),
            ));
        }
        let mut frame_seek = None;
        if version >= 3 {
            frame_seek = Some(read_i32(&mut reader).ok_or_else(|| truncated("Lib frameSeek"))?);
        }
        let mut offsets = Vec::with_capacity(count as usize);
        for _ in 0..count {
            offsets.push(read_i32(&mut reader).ok_or_else(|| truncated("Lib 帧偏移表"))?);
        }
        // 帧表坏了不影响图片读取，读不出就当作没有帧表。
        let frames = frame_seek
            .and_then(|seek| read_frame_table(&mut reader, seek))
            .unwrap_or_default();
        let sizes = vec![(u16::MAX, u16::MAX); count as usize];
        Ok(Self { path, reader, offsets, sizes, frames })
    }

    pub fn name(&self) -> String {
        self.path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    pub fn len(&self) -> usize {
        self.offsets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.offsets.is_empty()
    }

    /// 读取并解码指定帧；越界/空帧返回 `None`。
    pub fn frame(&mut self, index: usize) -> Option<LibImage> {
        let offset = *self.offsets.get(index)?;
        if offset <= 0 {
            return None;
        }
        self.reader.seek(SeekFrom::Start(offset as u64)).ok()?;
        let width = read_i16(&mut self.reader)? as i16;
        let height = read_i16(&mut self.reader)? as i16;
        let x = read_i16(&mut self.reader)? as i16;
        let y = read_i16(&mut self.reader)? as i16;
        let _shadow_x = read_i16(&mut self.reader)? as i16;
        let _shadow_y = read_i16(&mut self.reader)? as i16;
        let shadow = read_u8(&mut self.reader)?;
        let length = read_i32(&mut self.reader)? as usize;
        if width <= 0 || height <= 0 || length == 0 || length > 200_000_000 {
            return None;
        }
        let mut compressed = vec![0u8; length];
        self.reader.read_exact(&mut compressed).ok()?;
        let mut bgra = Vec::with_capacity(width as usize * height as usize * 4);
        GzDecoder::new(&compressed[..]).read_to_end(&mut bgra).ok()?;
        if bgra.len() < width as usize * height as usize * 4 {
            return None;
        }
        // D3D A8R8G8B8 在内存里是 B,G,R,A；转成 SDL 使用的 RGBA8888。
        let mut pixels = Vec::with_capacity(bgra.len());
        for chunk in bgra.chunks_exact(4) {
            pixels.extend_from_slice(&[chunk[2], chunk[1], chunk[0], chunk[3]]);
        }
        // v2/v3 的 mask 层在跳过的 length 之后，UI 动画用不到，这里不读取。
        let _ = shadow;
        Some(LibImage {
            width: width as u16,
            height: height as u16,
            x,
            y,
            pixels,
        })
    }

    /// 一次取连续多帧（动画）。
    pub fn frames(&mut self, start: usize, count: usize) -> Vec<Option<LibImage>> {
        (0..count).map(|i| self.frame(start + i)).collect()
    }

    /// 只读帧的宽高，不解压图像数据；结果按帧缓存。
    pub fn frame_size(&mut self, index: usize) -> Option<(u16, u16)> {
        let offset = *self.offsets.get(index)?;
        if offset <= 0 {
            return None;
        }
        if let Some(&(w, h)) = self.sizes.get(index) {
            if w != u16::MAX {
                return if w == 0 { None } else { Some((w, h)) };
            }
        }
        self.reader.seek(SeekFrom::Start(offset as u64)).ok()?;
        let width = read_i16(&mut self.reader)?;
        let height = read_i16(&mut self.reader)?;
        let value = if width <= 0 || height <= 0 {
            (0, 0)
        } else {
            (width as u16, height as u16)
        };
        if let Some(slot) = self.sizes.get_mut(index) {
            *slot = value;
        }
        if value.0 == 0 { None } else { Some(value) }
    }

    /// 只读帧的锚点偏移，不解码图像数据。
    pub fn frame_offset(&mut self, index: usize) -> Option<(i16, i16)> {
        let offset = *self.offsets.get(index)?;
        if offset <= 0 {
            return None;
        }
        self.reader.seek(SeekFrom::Start(offset as u64 + 4)).ok()?;
        Some((read_i16(&mut self.reader)?, read_i16(&mut self.reader)?))
    }

    /// 动作帧表里的全部动作。
    pub fn frame_defs(&self) -> &[(u8, LibFrame)] {
        &self.frames
    }

    /// 取某动作（`MirAction` 数值）的帧定义；库里没有该动作返回 `None`。
    pub fn frame_def(&self, action: u8) -> Option<LibFrame> {
        self.frames.iter().find(|(a, _)| *a == action).map(|(_, f)| *f)
    }
}

/// 读取 `frameSeek` 处的动作帧表；任一环节失败返回 `None`。
fn read_frame_table<R: Read + Seek>(reader: &mut R, seek: i32) -> Option<Vec<(u8, LibFrame)>> {
    if seek <= 0 {
        return None;
    }
    reader.seek(SeekFrom::Start(seek as u64)).ok()?;
    let frame_count = read_i32(reader)?;
    if frame_count <= 0 || frame_count > 512 {
        return None;
    }
    let mut frames = Vec::with_capacity(frame_count as usize);
    for _ in 0..frame_count {
        let action = read_u8(reader)?;
        let mut ints = [0i32; 8];
        for slot in &mut ints {
            *slot = read_i32(reader)?;
        }
        let reverse = read_u8(reader)? != 0;
        let blend = read_u8(reader)? != 0;
        frames.push((action, LibFrame {
            start: ints[0],
            count: ints[1],
            skip: ints[2],
            interval: ints[3],
            effect_start: ints[4],
            effect_count: ints[5],
            effect_skip: ints[6],
            effect_interval: ints[7],
            reverse,
            blend,
        }));
    }
    Some(frames)
}

fn truncated(what: &str) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::UnexpectedEof,
        format!("{what} 读取不完整"),
    )
}

fn read_i32<R: Read>(r: &mut R) -> Option<i32> {
    let mut buf = [0u8; 4];
    r.read_exact(&mut buf).ok()?;
    Some(i32::from_le_bytes(buf))
}

fn read_i16<R: Read>(r: &mut R) -> Option<i16> {
    let mut buf = [0u8; 2];
    r.read_exact(&mut buf).ok()?;
    Some(i16::from_le_bytes(buf))
}

fn read_u8<R: Read>(r: &mut R) -> Option<u8> {
    let mut buf = [0u8; 1];
    r.read_exact(&mut buf).ok()?;
    Some(buf[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_chrsel_library() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../Crystal/Build/Client/Release");
        if !root.exists() {
            return;
        }
        let mut lib = match MLibrary::open(&root.join("Data"), "ChrSel") {
            Ok(lib) => lib,
            Err(_) => return,
        };
        assert!(lib.len() > 1000);
        let frame = lib.frame(0).expect(" ChrSel 第 0 帧");
        assert_eq!(frame.width, 1024);
        assert_eq!(frame.height, 768);
        assert_eq!(frame.pixels.len(), 1024 * 768 * 4);
        assert!(lib.frame(19).is_some());
    }

    #[test]
    fn opens_partial_map_library_and_reads_tile_size() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../Crystal/Build/Client/Release");
        let map_dir = root.join("Data/Map/WemadeMir2");
        if !map_dir.join("Tiles.Lib.partial").exists() {
            return;
        }
        // 地图库只有 `.Lib.partial`，需能回退打开并读出 v3 的 15.5 万帧偏移表。
        let mut tiles = MLibrary::open(&map_dir, "Tiles").expect("打开 Tiles.Lib.partial");
        assert!(tiles.len() > 150_000);
        assert_eq!(tiles.frame_size(61), Some((96, 64)));
        let frame = tiles.frame(61).expect("Tiles 第 61 帧");
        assert_eq!((frame.width, frame.height), (96, 64));
        assert_eq!(frame.pixels.len(), 96 * 64 * 4);
    }

    #[test]
    fn reads_v3_frame_tables_from_npc_and_monster_libraries() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../Crystal/Build/ClientData/Data");
        if !root.join("Monster/001.Lib").exists() {
            return;
        }
        let npc = MLibrary::open(&root.join("NPC"), "00").expect("打开 NPC/00.Lib");
        let standing = npc.frame_def(0).expect("NPC Standing 帧定义");
        assert_eq!((standing.start, standing.count, standing.skip, standing.interval), (0, 4, 0, 450));
        assert_eq!(standing.offset(), 4);

        let mut monster = MLibrary::open(&root.join("Monster"), "001").expect("打开 Monster/001.Lib");
        let stand = monster.frame_def(0).expect("Monster/001 Standing");
        assert_eq!((stand.start, stand.count, stand.interval), (0, 4, 500));
        let attack = monster.frame_def(9).expect("Monster/001 Attack1");
        assert_eq!((attack.start, attack.count, attack.interval), (32, 6, 100));
        assert!(monster.frame(32).is_some(), "帧表里的起始帧应能正常解码");
        // UI 库没有内嵌帧表
        let mut items = MLibrary::open(&root, "DNItems").expect("打开 DNItems.Lib");
        assert!(items.frame_defs().is_empty());
        assert!(items.frame(112).is_some(), "金币帧 112 应存在");
    }
}
