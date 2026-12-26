//! On-demand `.Lib` reader compatible with Crystal's v2/v3 library layout and
//! the MicroGateway header/image/batch wire formats.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

const IMAGE_HEADER_BYTES: i64 = 17;
const MASK_HEADER_BYTES: i64 = 12;
/// 100 ns ticks between 0001-01-01 and 1970-01-01 (the .NET epoch offset).
const DOTNET_EPOCH_TICKS: i64 = 621_355_968_000_000_000;

pub fn system_time_to_dotnet_ticks(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => DOTNET_EPOCH_TICKS
            .saturating_add(
                duration.as_secs().min(i64::MAX as u64 / 10_000_000) as i64 * 10_000_000,
            )
            .saturating_add((duration.subsec_nanos() / 100) as i64),
        Err(error) => {
            let duration = error.duration();
            DOTNET_EPOCH_TICKS
                .saturating_sub(
                    duration.as_secs().min(i64::MAX as u64 / 10_000_000) as i64 * 10_000_000,
                )
                .saturating_sub((duration.subsec_nanos() / 100) as i64)
        }
    }
}

#[derive(Debug, Clone)]
struct CachedLibrary {
    file_length: i64,
    modified_ticks: i64,
    #[allow(dead_code)]
    version: i32,
    count: i32,
    header_bytes: Vec<u8>,
    index_list: Vec<i32>,
}

#[derive(Debug, Default)]
pub struct LibraryReader {
    cache: Mutex<HashMap<String, Arc<CachedLibrary>>>,
}

impl LibraryReader {
    pub fn new() -> Self {
        Self::default()
    }

    /// Response body for `GET /api/libheader/<path>`.
    pub fn header_payload(&self, path: &Path) -> Option<Vec<u8>> {
        let library = self.try_get_or_load(path)?;
        let header_length = i32::try_from(library.header_bytes.len()).ok()?;
        let mut payload = Vec::with_capacity(12 + library.header_bytes.len() + 8);
        payload.extend_from_slice(&library.file_length.to_le_bytes());
        payload.extend_from_slice(&header_length.to_le_bytes());
        payload.extend_from_slice(&library.header_bytes);
        // Appended in phase 7.6: LastWriteTimeUtc.Ticks fingerprint.
        payload.extend_from_slice(&library.modified_ticks.to_le_bytes());
        Some(payload)
    }

    /// Response body for `GET /api/libimage/<path>/<frame>`.
    pub fn image_payload(&self, path: &Path, index: i32) -> Option<Vec<u8>> {
        let library = self.try_get_or_load(path)?;
        if index < 0 || index >= library.count {
            return None;
        }
        let position = *library.index_list.get(index as usize)?;
        if position <= 0 {
            return None;
        }
        let mut stream = File::open(path).ok()?;
        let block = read_image_block(&mut stream, position)?;
        let mut payload = Vec::with_capacity(8 + block.len());
        payload.extend_from_slice(&position.to_le_bytes());
        payload.extend_from_slice(&(block.len() as i32).to_le_bytes());
        payload.extend_from_slice(&block);
        Some(payload)
    }

    /// Response body for `POST /api/libimages/<path>`. Invalid/out-of-range
    /// frames are skipped; the written entries keep request order.
    pub fn images_batch_payload(&self, path: &Path, indices: &[i32]) -> Option<Vec<u8>> {
        let library = self.try_get_or_load(path)?;
        if indices.is_empty() {
            return Some(vec![0, 0, 0, 0]);
        }
        let mut stream = File::open(path).ok()?;
        let mut payload = Vec::with_capacity(indices.len().saturating_mul(8192).max(4));
        payload.extend_from_slice(&0i32.to_le_bytes());
        let mut written: i32 = 0;
        for &index in indices {
            if index < 0 || index >= library.count {
                continue;
            }
            let Some(&position) = library.index_list.get(index as usize) else {
                continue;
            };
            if position <= 0 {
                continue;
            }
            let Some(block) = read_image_block(&mut stream, position) else {
                continue;
            };
            payload.extend_from_slice(&index.to_le_bytes());
            payload.extend_from_slice(&position.to_le_bytes());
            payload.extend_from_slice(&(block.len() as i32).to_le_bytes());
            payload.extend_from_slice(&block);
            written = written.saturating_add(1);
        }
        payload[..4].copy_from_slice(&written.to_le_bytes());
        Some(payload)
    }

    pub fn clear_cache(&self) {
        if let Ok(mut cache) = self.cache.lock() {
            cache.clear();
        }
    }

    fn try_get_or_load(&self, path: &Path) -> Option<Arc<CachedLibrary>> {
        if path.as_os_str().is_empty() {
            return None;
        }
        let metadata = fs::metadata(path).ok()?;
        if !metadata.is_file() {
            return None;
        }
        let file_length = i64::try_from(metadata.len()).ok()?;
        let modified_ticks = system_time_to_dotnet_ticks(metadata.modified().ok()?);
        let key = path.to_string_lossy().to_lowercase();
        if let Ok(cache) = self.cache.lock() {
            if let Some(cached) = cache.get(&key) {
                if cached.file_length == file_length && cached.modified_ticks == modified_ticks {
                    return Some(cached.clone());
                }
            }
        }
        let loaded = Arc::new(load_library(path, file_length, modified_ticks)?);
        if let Ok(mut cache) = self.cache.lock() {
            cache.insert(key, loaded.clone());
        }
        Some(loaded)
    }
}

fn load_library(path: &Path, file_length: i64, modified_ticks: i64) -> Option<CachedLibrary> {
    let mut stream = File::open(path).ok()?;
    let mut prefix = [0u8; 8];
    stream.read_exact(&mut prefix).ok()?;
    let version = i32::from_le_bytes(prefix[0..4].try_into().ok()?);
    if version < 2 {
        return None;
    }
    let count = i32::from_le_bytes(prefix[4..8].try_into().ok()?);
    if !(0..=(i32::MAX - 16) / 4).contains(&count) {
        return None;
    }
    let mut header_length = 8i64 + count as i64 * 4;
    if version >= 3 {
        header_length += 4;
    }
    if header_length <= 0 || header_length > file_length {
        return None;
    }
    stream.seek(SeekFrom::Start(0)).ok()?;
    let mut header_bytes = vec![0u8; usize::try_from(header_length).ok()?];
    stream.read_exact(&mut header_bytes).ok()?;
    let index_start = if version >= 3 { 12 } else { 8 };
    let mut index_list = Vec::with_capacity(count as usize);
    for chunk in header_bytes[index_start..].as_chunks::<4>().0 {
        index_list.push(i32::from_le_bytes(*chunk));
    }
    if index_list.len() != count as usize {
        return None;
    }
    Some(CachedLibrary {
        file_length,
        modified_ticks,
        version,
        count,
        header_bytes,
        index_list,
    })
}

fn read_image_block(stream: &mut File, position: i32) -> Option<Vec<u8>> {
    if position <= 0 {
        return None;
    }
    let stream_length = stream.metadata().ok()?.len();
    let position = position as i64;
    if position >= stream_length as i64 {
        return None;
    }
    if position + IMAGE_HEADER_BYTES > stream_length as i64 {
        return None;
    }
    stream.seek(SeekFrom::Start(position as u64)).ok()?;
    let mut header = [0u8; 17];
    stream.read_exact(&mut header).ok()?;
    let shadow = header[12];
    let image_length = i32::from_le_bytes(header[13..17].try_into().ok()?);
    if image_length < 0 {
        return None;
    }
    let mut block_length = IMAGE_HEADER_BYTES + image_length as i64;
    if block_length > i32::MAX as i64 || position + block_length > stream_length as i64 {
        return None;
    }
    if shadow & 0x80 != 0 {
        let mask_header_position = position + block_length;
        if mask_header_position + MASK_HEADER_BYTES > stream_length as i64 {
            return None;
        }
        stream
            .seek(SeekFrom::Start(mask_header_position as u64))
            .ok()?;
        let mut mask_header = [0u8; 12];
        stream.read_exact(&mut mask_header).ok()?;
        let mask_length = i32::from_le_bytes(mask_header[8..12].try_into().ok()?);
        if mask_length < 0 {
            return None;
        }
        block_length += MASK_HEADER_BYTES + mask_length as i64;
    }
    if block_length <= 0 || block_length > i32::MAX as i64 {
        return None;
    }
    if position + block_length > stream_length as i64 {
        return None;
    }
    stream.seek(SeekFrom::Start(position as u64)).ok()?;
    let mut image = vec![0u8; usize::try_from(block_length).ok()?];
    stream.read_exact(&mut image).ok()?;
    Some(image)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn i16le(value: i16) -> [u8; 2] {
        value.to_le_bytes()
    }

    fn image_header(shadow: u8, data_len: i32) -> Vec<u8> {
        let mut bytes = Vec::new();
        for value in [10i16, 20, 1, 2, 3, 4] {
            bytes.extend_from_slice(&i16le(value));
        }
        bytes.push(shadow);
        bytes.extend_from_slice(&data_len.to_le_bytes());
        bytes
    }

    #[test]
    fn reads_v2_header_and_frames() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.Lib");
        let data0 = b"hello";
        let data1 = b"world!!";
        let offset0 = 8 + 2 * 4;
        let offset1 = offset0 + 17 + data0.len();
        let mut file = Vec::new();
        file.extend_from_slice(&2i32.to_le_bytes());
        file.extend_from_slice(&2i32.to_le_bytes());
        file.extend_from_slice(&(offset0 as i32).to_le_bytes());
        file.extend_from_slice(&(offset1 as i32).to_le_bytes());
        file.extend_from_slice(&image_header(0, data0.len() as i32));
        file.extend_from_slice(data0);
        file.extend_from_slice(&image_header(0, data1.len() as i32));
        file.extend_from_slice(data1);
        fs::write(&path, &file).unwrap();
        let reader = LibraryReader::new();

        let header = reader.header_payload(&path).unwrap();
        assert_eq!(header.len(), 12 + 16 + 8);
        assert_eq!(
            i64::from_le_bytes(header[0..8].try_into().unwrap()),
            file.len() as i64
        );
        assert_eq!(i32::from_le_bytes(header[8..12].try_into().unwrap()), 16);
        assert_eq!(&header[12..28], &file[..16]);
        let mtime = fs::metadata(&path).unwrap().modified().unwrap();
        assert_eq!(
            i64::from_le_bytes(header[28..36].try_into().unwrap()),
            system_time_to_dotnet_ticks(mtime)
        );

        let image = reader.image_payload(&path, 0).unwrap();
        assert_eq!(
            i32::from_le_bytes(image[0..4].try_into().unwrap()) as usize,
            offset0
        );
        assert_eq!(
            i32::from_le_bytes(image[4..8].try_into().unwrap()) as usize,
            17 + data0.len()
        );
        assert_eq!(&image[8..], &file[offset0..offset1]);

        let batch = reader
            .images_batch_payload(&path, &[1, -1, 99, 0, 1])
            .unwrap();
        assert_eq!(i32::from_le_bytes(batch[0..4].try_into().unwrap()), 3);
        let mut cursor = 4usize;
        let mut seen = Vec::new();
        for _ in 0..3 {
            let index = i32::from_le_bytes(batch[cursor..cursor + 4].try_into().unwrap());
            let length =
                i32::from_le_bytes(batch[cursor + 8..cursor + 12].try_into().unwrap()) as usize;
            seen.push(index);
            cursor += 12 + length;
        }
        assert_eq!(seen, vec![1, 0, 1]);
        assert_eq!(cursor, batch.len());
        assert_eq!(
            reader.images_batch_payload(&path, &[]).unwrap(),
            vec![0, 0, 0, 0]
        );
        assert!(reader.image_payload(&path, 2).is_none());
        assert_eq!(
            reader.images_batch_payload(&path, &[-1, 2]).unwrap(),
            vec![0, 0, 0, 0]
        );
    }

    #[test]
    fn reads_v3_library_with_mask_block() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mask.Lib");
        let image = vec![0xAB; 5];
        let mask = vec![0xCD; 3];
        let header_len = 12 + 4;
        let offset0 = header_len;
        let mut file = Vec::new();
        file.extend_from_slice(&3i32.to_le_bytes());
        file.extend_from_slice(&1i32.to_le_bytes());
        file.extend_from_slice(&12345i32.to_le_bytes());
        file.extend_from_slice(&(offset0 as i32).to_le_bytes());
        file.extend_from_slice(&image_header(0x81, image.len() as i32));
        file.extend_from_slice(&image);
        for value in [30i16, 40, 5, 6] {
            file.extend_from_slice(&i16le(value));
        }
        file.extend_from_slice(&(mask.len() as i32).to_le_bytes());
        file.extend_from_slice(&mask);
        fs::write(&path, &file).unwrap();
        let reader = LibraryReader::new();
        let payload = reader.image_payload(&path, 0).unwrap();
        assert_eq!(
            i32::from_le_bytes(payload[0..4].try_into().unwrap()) as usize,
            offset0
        );
        let block_len = 17 + image.len() + 12 + mask.len();
        assert_eq!(
            i32::from_le_bytes(payload[4..8].try_into().unwrap()) as usize,
            block_len
        );
        assert_eq!(&payload[8..], &file[offset0..offset0 + block_len]);
        let header = reader.header_payload(&path).unwrap();
        assert_eq!(i32::from_le_bytes(header[8..12].try_into().unwrap()), 16);
        assert_eq!(header.len(), 12 + 16 + 8);
    }

    #[test]
    fn invalid_libraries_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let reader = LibraryReader::new();
        let short = dir.path().join("short.Lib");
        fs::write(&short, [1, 2, 3]).unwrap();
        assert!(reader.header_payload(&short).is_none());
        let v1 = dir.path().join("v1.Lib");
        fs::write(&v1, [1i32.to_le_bytes(), 0i32.to_le_bytes()].concat()).unwrap();
        assert!(reader.header_payload(&v1).is_none());
        let huge_count = dir.path().join("huge.Lib");
        fs::write(
            &huge_count,
            [2i32.to_le_bytes(), i32::MAX.to_le_bytes()].concat(),
        )
        .unwrap();
        assert!(reader.header_payload(&huge_count).is_none());
    }
}
