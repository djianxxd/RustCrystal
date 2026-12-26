//! Lazy read-only `.Lib` (v2/v3) access with zero-copy memory mapping.
//!
//! Unlike the C# editor's `FileStream`, every frame read here is a slice into a
//! shared mapping: no seek, no per-thread file handle, and safe parallel decode.
//! Frames are only decompressed when something actually needs pixels.

use flate2::read::GzDecoder;
use memmap2::{Mmap, MmapOptions};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use walkdir::WalkDir;

const MAX_FRAME_COUNT: i32 = 4_000_000;
const MAX_COMPRESSED: usize = 64 * 1024 * 1024;
const MAX_PIXELS: usize = 512 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct FrameInfo {
    pub width: i32,
    pub height: i32,
    pub offset_x: i16,
    pub offset_y: i16,
    pub data_offset: usize,
    pub length: usize,
}

#[derive(Clone, Debug)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub offset_x: i16,
    pub offset_y: i16,
    /// Straight-alpha RGBA8888, ready for egui or the software compositor.
    pub pixels: Vec<u8>,
}

pub struct LibFile {
    path: PathBuf,
    key: String,
    mmap: Mmap,
    version: i32,
    count: usize,
    offsets_start: usize,
}

impl std::fmt::Debug for LibFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LibFile")
            .field("path", &self.path)
            .field("version", &self.version)
            .field("count", &self.count)
            .finish()
    }
}

impl LibFile {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, String> {
        let path = path.as_ref();
        let file =
            File::open(path).map_err(|e| format!("打开图库失败（{}）：{e}", path.display()))?;
        // SAFETY: the mapping is read-only and the file is kept alive by the OS
        // mapping.  Crystal data files are not truncated while the editor runs.
        let mmap = unsafe { MmapOptions::new().map(&file) }
            .map_err(|e| format!("映射图库失败（{}）：{e}", path.display()))?;
        let version = read_i32(&mmap, 0).ok_or_else(|| "Lib 头不完整".to_owned())?;
        if version < 2 {
            return Err(format!("不支持的 Lib 版本 {version}"));
        }
        let count = read_i32(&mmap, 4).ok_or_else(|| "Lib 帧数缺失".to_owned())?;
        if !(0..=MAX_FRAME_COUNT).contains(&count) {
            return Err(format!("帧数异常：{count}"));
        }
        let offsets_start = if version >= 3 { 12usize } else { 8usize };
        let index_end = offsets_start
            .checked_add(count as usize * 4)
            .ok_or_else(|| "Lib 索引溢出".to_owned())?;
        if index_end > mmap.len() {
            return Err("Lib 偏移表不完整".to_owned());
        }
        let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let key = canonical.to_string_lossy().to_lowercase();
        Ok(Self {
            path: pretty_path(canonical),
            key,
            mmap,
            version,
            count: count as usize,
            offsets_start,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Normalized identity used as part of texture-cache keys.
    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn version(&self) -> i32 {
        self.version
    }

    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    #[inline]
    fn frame_offset(&self, index: i32) -> Option<usize> {
        if index < 0 || index as usize >= self.count {
            return None;
        }
        let offset = read_i32(&self.mmap, self.offsets_start + index as usize * 4)?;
        if offset <= 0 {
            return None;
        }
        let offset = offset as usize;
        (offset < self.mmap.len()).then_some(offset)
    }

    pub fn frame_info(&self, index: i32) -> Option<FrameInfo> {
        let off = self.frame_offset(index)?;
        let header = self.mmap.get(off..off + 17)?;
        let width = i16::from_le_bytes([header[0], header[1]]) as i32;
        let height = i16::from_le_bytes([header[2], header[3]]) as i32;
        let offset_x = i16::from_le_bytes([header[4], header[5]]);
        let offset_y = i16::from_le_bytes([header[6], header[7]]);
        let _shadow_x = i16::from_le_bytes([header[8], header[9]]);
        let _shadow_y = i16::from_le_bytes([header[10], header[11]]);
        let _shadow = header[12];
        let length = i32::from_le_bytes([header[13], header[14], header[15], header[16]]);
        if width < 2 || height < 2 || length <= 0 || length as usize > MAX_COMPRESSED {
            return None;
        }
        let data_offset = off.checked_add(17)?;
        let end = data_offset.checked_add(length as usize)?;
        if end > self.mmap.len() {
            return None;
        }
        Some(FrameInfo {
            width,
            height,
            offset_x,
            offset_y,
            data_offset,
            length: length as usize,
        })
    }

    /// Header-only frame size (no decompression).
    pub fn size(&self, index: i32) -> Option<(i32, i32)> {
        self.frame_info(index).map(|i| (i.width, i.height))
    }

    /// Decompress one frame.  Returns `None` for empty, out-of-range, or
    /// malformed frames; callers count these as missing images.
    pub fn decode(&self, index: i32) -> Option<Frame> {
        let info = self.frame_info(index)?;
        let width = info.width as usize;
        let height = info.height as usize;
        let expected = width.checked_mul(height)?.checked_mul(4)?;
        if expected > MAX_PIXELS {
            return None;
        }
        let compressed = self
            .mmap
            .get(info.data_offset..info.data_offset + info.length)?;
        let mut pixels = Vec::with_capacity(expected);
        GzDecoder::new(compressed).read_to_end(&mut pixels).ok()?;
        if pixels.len() < expected {
            return None;
        }
        pixels.truncate(expected);
        // D3D A8R8G8B8 / GDI 32bppArgb is B,G,R,A in memory; convert to RGBA.
        for px in pixels.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        Some(Frame {
            width: width as u32,
            height: height as u32,
            offset_x: info.offset_x,
            offset_y: info.offset_y,
            pixels,
        })
    }
}

#[inline]
fn read_i32(bytes: &[u8], offset: usize) -> Option<i32> {
    let b = bytes.get(offset..offset + 4)?;
    Some(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn pretty_path(path: PathBuf) -> PathBuf {
    // Strip the Windows verbatim `\\?\` prefix so tooltips stay readable.
    let text = path.to_string_lossy();
    if let Some(stripped) = text.strip_prefix(r"\\?\") {
        PathBuf::from(stripped)
    } else {
        path
    }
}

/// Resolves and caches `.Lib` handles for one client directory.
pub struct LibStore {
    client_root: PathBuf,
    cache: Mutex<HashMap<String, Option<Arc<LibFile>>>>,
}

impl LibStore {
    pub fn new(client_root: impl AsRef<Path>) -> Self {
        let root = std::fs::canonicalize(client_root.as_ref())
            .unwrap_or_else(|_| client_root.as_ref().to_path_buf());
        Self {
            client_root: pretty_path(root),
            cache: Mutex::new(HashMap::new()),
        }
    }

    pub fn client_root(&self) -> &Path {
        &self.client_root
    }

    /// Same lookup order as C# `LibStore.Resolve`: explicit relative file
    /// first, then `Data\<name>.Lib` and `Data\<name>`.
    pub fn resolve(&self, library_file: &str, library_name: &str) -> Option<PathBuf> {
        if self.client_root.as_os_str().is_empty() {
            return None;
        }
        if !library_file.is_empty() {
            let candidate = self.client_root.join(library_file);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        if !library_name.is_empty() {
            let lib = self
                .client_root
                .join("Data")
                .join(format!("{library_name}.Lib"));
            if lib.is_file() {
                return Some(lib);
            }
            let bare = self.client_root.join("Data").join(library_name);
            if bare.is_file() {
                return Some(bare);
            }
        }
        None
    }

    /// Return a shared, cached library handle (or `None`; misses are cached too).
    pub fn get(&self, library_file: &str, library_name: &str) -> Option<Arc<LibFile>> {
        let key = format!("{library_file}|{library_name}").to_lowercase();
        if let Ok(cache) = self.cache.lock() {
            if let Some(hit) = cache.get(&key) {
                return hit.clone();
            }
        }
        let lib = self
            .resolve(library_file, library_name)
            .and_then(|path| LibFile::open(path).ok())
            .map(Arc::new);
        if let Ok(mut cache) = self.cache.lock() {
            // Keep the first cached value if another thread won the race.
            return cache.entry(key).or_insert(lib).clone();
        }
        lib
    }
}

/// Enumerate up to 800 libraries for the frame picker.  Top-level `Data\*.Lib`
/// files come first, then nested libraries, then any other `.Lib` at the root.
/// Paths are relative to `client_root` and use the platform separator.
pub fn enumerate_libraries(client_root: &Path) -> Vec<String> {
    const LIMIT: usize = 800;
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    let push = |path: &Path, seen: &mut HashSet<String>, out: &mut Vec<String>| -> bool {
        let rel = path.strip_prefix(client_root).unwrap_or(path);
        let rel_str = rel.to_string_lossy().into_owned();
        let key = rel_str.to_lowercase();
        if seen.insert(key) {
            out.push(rel_str);
        }
        out.len() >= LIMIT
    };
    let data = client_root.join("Data");
    if data.is_dir() {
        if let Ok(read) = std::fs::read_dir(&data) {
            let mut top: Vec<PathBuf> = read
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && is_lib_path(p))
                .collect();
            top.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
            for path in top {
                if push(&path, &mut seen, &mut out) {
                    return out;
                }
            }
        }
        for entry in WalkDir::new(&data).min_depth(1).into_iter().flatten() {
            if entry.file_type().is_file() && is_lib_path(entry.path()) {
                if push(entry.path(), &mut seen, &mut out) {
                    return out;
                }
            }
        }
    }
    for entry in WalkDir::new(client_root).min_depth(1).into_iter().flatten() {
        if entry.file_type().is_file() && is_lib_path(entry.path()) {
            if push(entry.path(), &mut seen, &mut out) {
                break;
            }
        }
    }
    out
}

fn is_lib_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("Lib"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;

    fn synthetic_lib(path: &Path) {
        // Two frames: frame 0 is a 2x2 BGRA red image, frame 1 is empty.
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        let bgra = [
            0u8, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255,
        ];
        gz.write_all(&bgra).unwrap();
        let data = gz.finish().unwrap();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&2i32.to_le_bytes());
        bytes.extend_from_slice(&2i32.to_le_bytes());
        let table = 8i32 + 8;
        bytes.extend_from_slice(&table.to_le_bytes());
        bytes.extend_from_slice(&0i32.to_le_bytes());
        bytes.extend_from_slice(&2i16.to_le_bytes());
        bytes.extend_from_slice(&2i16.to_le_bytes());
        bytes.extend_from_slice(&1i16.to_le_bytes());
        bytes.extend_from_slice(&2i16.to_le_bytes());
        bytes.extend_from_slice(&0i16.to_le_bytes());
        bytes.extend_from_slice(&0i16.to_le_bytes());
        bytes.push(0);
        bytes.extend_from_slice(&(data.len() as i32).to_le_bytes());
        bytes.extend_from_slice(&data);
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn decodes_synthetic_v2_frame_to_rgba() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Test.Lib");
        synthetic_lib(&path);
        let lib = LibFile::open(&path).unwrap();
        assert_eq!(lib.version(), 2);
        assert_eq!(lib.len(), 2);
        assert_eq!(lib.size(0), Some((2, 2)));
        assert_eq!(lib.size(1), None);
        let frame = lib.decode(0).unwrap();
        assert_eq!((frame.width, frame.height), (2, 2));
        assert_eq!(&frame.pixels[..4], &[255, 0, 0, 255]);
        assert_eq!(frame.offset_x, 1);
        assert_eq!(frame.offset_y, 2);
        assert!(lib.decode(1).is_none());
        assert!(lib.decode(99).is_none());
    }

    #[test]
    fn store_resolves_explicit_file_and_name() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("Data");
        std::fs::create_dir(&data).unwrap();
        synthetic_lib(&data.join("Prguse.Lib"));
        let store = LibStore::new(dir.path());
        assert!(store.get("Data\\Prguse.Lib", "Prguse").is_some());
        assert!(store.get("", "Prguse").is_some());
        assert!(store.get("Data\\Missing.Lib", "Missing").is_none());
        // misses are cached as None as well
        assert!(store.get("Data\\Missing.Lib", "Missing").is_none());
    }
}
