//! WeMade / Shanda `.Wil` / `.Wzl` / `.Miz` 图库读取与转换为 `.Lib` v3。
//! 对应 C# `WeMadeLibrary`。

use super::codec::{BinReader, Layer, LibFile, LibFrame};
use super::dxt;
use super::palette::DEFAULT_PALETTE;
use flate2::read::{DeflateDecoder, ZlibDecoder};
use image::RgbaImage;
use std::io::Read;
use std::path::{Path, PathBuf};

const IMAGE_STRUCTURE_SIZE: [usize; 6] = [8, 16, 16, 17, 16, 16];

pub fn load_wemade(path: &Path) -> Result<LibFile, String> {
    let stem = path.with_extension("");
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let (n_type, main_ext, index_ext) = match ext.as_str() {
        "wzl" => (1u8, "Wzl", "Wzx"),
        "miz" => (4u8, "Miz", "Mix"),
        _ => (0u8, "Wil", "Wix"),
    };
    let main_path = PathBuf::from(format!("{}.{}", stem.display(), main_ext));
    let index_path = PathBuf::from(format!("{}.{}", stem.display(), index_ext));
    let main =
        std::fs::read(&main_path).map_err(|e| format!("无法读取 {}：{e}", main_path.display()))?;
    let index = std::fs::read(&index_path)
        .map_err(|e| format!("无法读取 {}：{e}", index_path.display()))?;

    let mut detected = n_type;
    let mut palette = DEFAULT_PALETTE;
    let mut version = 0i32;

    if detected == 0 {
        if main.len() < 50 {
            return Err("WIL 文件过短".into());
        }
        let mut r = BinReader::new(&main);
        let buf = r.bytes(49)?;
        if buf[40] == 1 || buf[40] == 6 {
            detected = 2;
        } else if buf[2] == 73 || buf[2] == 72 {
            detected = 3;
        } else if buf[48] == 32 {
            detected = 5;
        }
        if (detected == 2 || detected == 0) && r.i16().unwrap_or(0) == 32 {
            detected = 5;
        }
        if detected == 0 {
            let mut pr = BinReader::new_at(&main, 48);
            let pal_len = pr.i32()?;
            pr.skip(4)?;
            version = pr.i32()?;
            if version != 0 {
                pr.skip(4)?;
            }
            let mut pal = vec![0u32; pal_len.max(0) as usize];
            for p in pal.iter_mut().take(256) {
                *p = (pr.i32()? as u32) | 0xFF00_0000;
            }
            palette = [0u32; 256];
            palette[..pal.len().min(256)].copy_from_slice(&pal[..pal.len().min(256)]);
        }
    }

    // 读取索引文件
    let mut ir = BinReader::new(&index);
    match detected {
        4 => ir.set_pos(24),
        3 => {
            ir.skip(26)?;
            if ir.u16().unwrap_or(0) != 0xB13A {
                ir.set_pos(24);
            }
        }
        2 | 5 => ir.skip(52)?,
        _ => ir.skip(if version == 0 { 48 } else { 52 })?,
    }
    let mut offsets = Vec::new();
    while ir.remaining() >= 4 {
        offsets.push(ir.i32()?);
    }

    let mut lib = LibFile::new(path.with_extension("Lib"));
    lib.version = 3;
    lib.frames.reserve(offsets.len());

    for off in offsets {
        if off <= 0 || off as usize >= main.len() {
            lib.frames.push(LibFrame::default());
            continue;
        }
        let mut r = BinReader::new_at(&main, off as usize);
        let mut bo16bit = false;
        let mut bo_has_shadow = false;
        if detected == 1 {
            bo16bit = r.u8()? == 5;
            r.skip(3)?;
        }
        let mut width = r.i16()?;
        let height = r.i16()?;
        let x = r.i16()?;
        let y = r.i16()?;
        let mut n_size = width as i32 * height as i32;
        let mut shadow_x = 0i16;
        let mut shadow_y = 0i16;
        match detected {
            1 => n_size = r.i32()?,
            4 => {
                bo16bit = true;
                n_size = r.i32()?;
            }
            2 => {
                bo16bit = true;
                r.skip(4)?;
                n_size = r.i32()?;
                if n_size < 6 {
                    width = 0;
                }
            }
            3 => {
                bo16bit = true;
                bo_has_shadow = r.u8()? == 1;
                shadow_x = r.i16()?;
                shadow_y = r.i16()?;
                n_size = r.i32()?.saturating_mul(2);
            }
            5 => {
                r.skip(4)?;
                n_size = r.i32()?;
                if n_size < 6 {
                    width = 0;
                }
            }
            _ => {}
        }
        if n_size == 0 {
            width = 0;
        }
        let header_size = if detected > 0 {
            IMAGE_STRUCTURE_SIZE[detected as usize]
        } else if version == 0 {
            8
        } else {
            12
        };
        let data_offset = off as usize + header_size;
        if width <= 0 || height <= 0 || n_size <= 0 {
            lib.frames.push(LibFrame {
                image: Layer {
                    x,
                    y,
                    shadow_x,
                    shadow_y,
                    shadow: u8::from(bo_has_shadow),
                    ..Default::default()
                },
                ..Default::default()
            });
            continue;
        }

        let mut dr = BinReader::new_at(&main, data_offset);
        let (bytes, mask_bytes) = match detected {
            0 => {
                let n = if bo16bit { n_size * 2 } else { n_size };
                (dr.bytes(n as usize).unwrap_or(&[]).to_vec(), Vec::new())
            }
            1 | 4 => {
                let compressed = dr.bytes(n_size as usize).unwrap_or(&[]);
                (inflate_zlib(compressed).unwrap_or_default(), Vec::new())
            }
            2 | 5 => {
                let compressed_flag = dr.u8().unwrap_or(0);
                dr.skip(5)?;
                if compressed_flag != 8 {
                    (
                        dr.bytes((n_size - 6).max(0) as usize)
                            .unwrap_or(&[])
                            .to_vec(),
                        Vec::new(),
                    )
                } else {
                    let input = dr.bytes((n_size - 6).max(0) as usize).unwrap_or(&[]);
                    (inflate_raw(input).unwrap_or_default(), Vec::new())
                }
            }
            3 => {
                let (main_px, mask_px) = decode_wemade_mir3(&mut dr, width, height, n_size);
                (main_px, mask_px)
            }
            _ => (Vec::new(), Vec::new()),
        };
        if detected == 5 && bytes.len() == width as usize * height as usize * 2 {
            bo16bit = true;
        }
        if bytes.len() <= 1 {
            lib.frames.push(LibFrame::default());
            continue;
        }
        let w = width as usize;
        let h = height as usize;
        let mut bgra = vec![0u8; w * h * 4];
        let mut index = 0usize;
        for y in (0..h).rev() {
            for x in 0..w {
                let dst = (y * w + x) * 4;
                if detected == 5 && !bo16bit {
                    if index + 4 <= bytes.len() {
                        bgra[dst..dst + 4].copy_from_slice(&bytes[index..index + 4]);
                        index += 4;
                    }
                    continue;
                }
                if bo16bit {
                    if index + 2 > bytes.len() {
                        break;
                    }
                    let c = convert16bit_to_bgra(
                        bytes[index] as u16 | ((bytes[index + 1] as u16) << 8),
                    );
                    bgra[dst..dst + 4].copy_from_slice(&c);
                    index += 2;
                } else {
                    if index >= bytes.len() {
                        break;
                    }
                    let color = palette[bytes[index] as usize];
                    bgra[dst..dst + 4].copy_from_slice(&color.to_le_bytes());
                    index += 1;
                }
            }
            if (detected == 1 || detected == 4) && !w.is_multiple_of(4) {
                let stride = width_bytes(if bo16bit { 16 } else { 8 }, w);
                index += stride.saturating_sub(w * if bo16bit { 2 } else { 1 });
            }
        }

        let rgba = RgbaImage::from_raw(w as u32, h as u32, dxt::bgra_to_rgba(&bgra));
        let mut image = Layer {
            width,
            height,
            x,
            y,
            shadow_x,
            shadow_y,
            shadow: u8::from(bo_has_shadow),
            ..Default::default()
        };
        let mut mask = None;
        if let Some(img) = rgba {
            image.data = super::codec::encode_rgba(&img, false)?;
            image.decoded = Some(img.clone());
            if !mask_bytes.is_empty() && mask_bytes.len() >= w * h * 2 {
                let mut mbgra = vec![0u8; w * h * 4];
                let mut mi = 0;
                for y in (0..h).rev() {
                    for x in 0..w {
                        let dst = (y * w + x) * 4;
                        if mi + 2 > mask_bytes.len() {
                            break;
                        }
                        let c = convert16bit_to_bgra(
                            mask_bytes[mi] as u16 | ((mask_bytes[mi + 1] as u16) << 8),
                        );
                        mbgra[dst..dst + 4].copy_from_slice(&c);
                        mi += 2;
                    }
                }
                if let Some(mimg) =
                    RgbaImage::from_raw(w as u32, h as u32, dxt::bgra_to_rgba(&mbgra))
                {
                    image.shadow |= 0x80;
                    mask = Some(Layer {
                        width,
                        height,
                        x,
                        y,
                        data: super::codec::encode_rgba(&mimg, false)?,
                        decoded: Some(mimg),
                        ..Default::default()
                    });
                }
            }
        }
        lib.frames.push(LibFrame {
            image,
            mask,
            dirty: false,
        });
    }
    Ok(lib)
}

fn convert16bit_to_bgra(color: u16) -> [u8; 4] {
    let red = ((color & 0xF800) >> 8) as u8;
    let green = ((color & 0x07E0) >> 3) as u8;
    let blue = ((color & 0x001F) << 3) as u8;
    [blue, green, red, 255]
}

fn width_bytes(n_bit: usize, n_width: usize) -> usize {
    ((n_width * n_bit + 31) >> 5) * 4
}

fn inflate_zlib(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    ZlibDecoder::new(data)
        .read_to_end(&mut out)
        .ok()
        .map(|_| out)
}

fn inflate_raw(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    DeflateDecoder::new(data)
        .read_to_end(&mut out)
        .ok()
        .map(|_| out)
}

/// C# `DecompressWemadeMir3` 的 Rust 移植。
fn decode_wemade_mir3(
    r: &mut BinReader<'_>,
    width: i16,
    height: i16,
    input_length: i32,
) -> (Vec<u8>, Vec<u8>) {
    let w = width as usize;
    let h = height as usize;
    let mut pixels0 = vec![0u8; w * h * 2];
    let mut pixels1 = vec![0u8; w * h * 2];
    let mut has_mask = false;
    let n = r.i32().unwrap_or(0);
    if n != 0 {
        r.set_pos(r.pos().saturating_sub(4));
    }
    let file_bytes = r
        .bytes((input_length.max(0) as usize).saturating_mul(2))
        .unwrap_or(&[]);
    let mut end = 0usize;
    let mut start = 0usize;
    let mut x = 0usize;

    for y in (0..h).rev() {
        let off = start * 2;
        if off + 2 > file_bytes.len() {
            break;
        }
        end += (file_bytes[off + 1] as usize) << 8 | file_bytes[off] as usize;
        start += 1;
        let mut nx = start;
        let mut off = off + 2;
        while nx < end && end > 0 {
            if off >= file_bytes.len() {
                break;
            }
            match file_bytes[off] {
                192 => {
                    if off + 4 > file_bytes.len() {
                        break;
                    }
                    nx += 2;
                    x += (file_bytes[off + 3] as usize) << 8 | file_bytes[off + 2] as usize;
                    off += 4;
                }
                193..=195 => {
                    if off + 4 > file_bytes.len() {
                        break;
                    }
                    let overlay = file_bytes[off] != 193;
                    if overlay {
                        has_mask = true;
                    }
                    nx += 2;
                    let count = (file_bytes[off + 3] as usize) << 8 | file_bytes[off + 2] as usize;
                    off += 4;
                    for _ in 0..count {
                        if off + 2 > file_bytes.len() {
                            break;
                        }
                        let dst = (y * w + x) * 2;
                        if dst + 2 <= pixels0.len() {
                            pixels0[dst] = file_bytes[off];
                            pixels0[dst + 1] = file_bytes[off + 1];
                            if overlay && dst + 2 <= pixels1.len() {
                                pixels1[dst] = file_bytes[off];
                                pixels1[dst + 1] = file_bytes[off + 1];
                            }
                        }
                        off += 2;
                        if x < w {
                            x += 1;
                        }
                    }
                    nx += count;
                }
                _ => off += 1,
            }
        }
        end += 1;
        start = end;
        x = 0;
    }
    let _ = has_mask;
    (pixels0, pixels1)
}
