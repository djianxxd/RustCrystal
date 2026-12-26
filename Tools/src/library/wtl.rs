//! `.WTL` 图库读取与转换为 `.Lib` v3（对应 C# `WTLLibrary`）。

use super::codec::{BinReader, Layer, LibFile, LibFrame};
use super::dxt;
use flate2::read::{DeflateDecoder, ZlibDecoder};
use image::RgbaImage;
use std::io::Read;
use std::path::{Path, PathBuf};

pub fn load_wtl(path: &Path) -> Result<LibFile, String> {
    let stem = path.with_extension("");
    let wtl_path = PathBuf::from(format!("{}.wtl", stem.display()));
    let bytes =
        std::fs::read(&wtl_path).map_err(|e| format!("无法读取 {}：{e}", wtl_path.display()))?;
    if bytes.len() < 32 {
        return Err("WTL 文件过短".into());
    }
    let mut head = BinReader::new(&bytes);
    head.set_pos(2);
    let ver_bytes = head.bytes(20)?;
    let version = String::from_utf8_lossy(ver_bytes)
        .trim_end_matches('\0')
        .to_string();
    let is_new = version == "ILIB v2.0-WEMADE";
    head.set_pos(28);
    let count = head.i32()?;
    if !(0..=500_000).contains(&count) {
        return Err(format!("WTL 帧数量异常：{count}"));
    }
    let count = count as usize;
    let mut offsets = vec![0i32; count];
    if is_new {
        let start = bytes.len().saturating_sub(count * 4);
        let mut r = BinReader::new_at(&bytes, start);
        for off in &mut offsets {
            *off = r.i32()?;
        }
    } else {
        for off in &mut offsets {
            *off = head.i32()?;
        }
    }

    let mut lib = LibFile::new(path.with_extension("Lib"));
    lib.version = 3;
    lib.frames.reserve(count);
    for off in offsets {
        if off <= 0 || off as usize >= bytes.len() {
            lib.frames.push(LibFrame::default());
            continue;
        }
        let mut r = BinReader::new_at(&bytes, off as usize);
        let width = r.i16()?;
        let height = r.i16()?;
        let x = r.i16()?;
        let y = r.i16()?;
        let shadow_x = r.i16()?;
        let shadow_y = r.i16()?;
        let (image_type, mask_type, length, shadow, has_mask, data_offset) = if is_new {
            let _u1 = r.u8()?;
            let image_type = r.u8()?;
            let _mask_u1 = r.u8()?;
            let mask_type = r.u8()?;
            let mut length = r.i32()?;
            if length % 4 > 0 {
                length += 4 - (length % 4);
            }
            (
                image_type,
                mask_type,
                length as usize,
                0u8,
                mask_type > 0,
                r.pos(),
            )
        } else {
            let b = r.bytes(3)?;
            let length = (b[0] as usize) | ((b[1] as usize) << 8) | ((b[2] as usize) << 16);
            let shadow = r.u8()?;
            (1u8, 0u8, length, shadow, (shadow & 0x80) != 0, r.pos())
        };

        let mut image = Layer {
            width,
            height,
            x,
            y,
            shadow_x,
            shadow_y,
            shadow: shadow & 0x7F,
            ..Default::default()
        };
        let mut mask = None;

        if length > 0 && data_offset + length <= bytes.len() {
            let data = &bytes[data_offset..data_offset + length];
            if is_new {
                let padded_w = pad4(width as usize);
                let padded_h = pad4(height as usize);
                if let Some(bgra) = decode_v2_texture(data, padded_w, padded_h, image_type) {
                    image.data = super::codec::encode_rgba(
                        &RgbaImage::from_raw(
                            padded_w as u32,
                            padded_h as u32,
                            dxt::bgra_to_rgba(&bgra),
                        )
                        .unwrap_or_else(|| RgbaImage::new(1, 1)),
                        false,
                    )?;
                    image.decoded = RgbaImage::from_raw(
                        padded_w as u32,
                        padded_h as u32,
                        dxt::bgra_to_rgba(&bgra),
                    );
                }
            } else {
                if let Some(bgra) = decode_v1_texture(data, width, height) {
                    let w = pad4(width as usize);
                    let h = pad4(height as usize);
                    let rgba = dxt::bgra_to_rgba(&bgra);
                    if let Some(img) = RgbaImage::from_raw(w as u32, h as u32, rgba) {
                        image.data = super::codec::encode_rgba(&img, false)?;
                        image.decoded = Some(img);
                    }
                }
            }
        }

        if has_mask {
            r.set_pos(data_offset + length);
            let mut m = Layer {
                width,
                height,
                x,
                y,
                ..Default::default()
            };
            let (mask_len, mask_type) = if is_new {
                let mlen = r.i32().map(|v| v.max(0) as usize).unwrap_or(0);
                (mlen, mask_type)
            } else {
                m.width = r.i16().unwrap_or(width);
                m.height = r.i16().unwrap_or(height);
                m.x = r.i16().unwrap_or(x);
                m.y = r.i16().unwrap_or(y);
                let _sx = r.i16();
                let _sy = r.i16();
                let b = r.bytes(3).unwrap_or(&[0, 0, 0]);
                let mlen = (b[0] as usize) | ((b[1] as usize) << 8) | ((b[2] as usize) << 16);
                let _mshadow = r.u8();
                (mlen, 1u8)
            };
            if mask_len > 0 && r.pos() + mask_len <= bytes.len() {
                let mdata = &bytes[r.pos()..r.pos() + mask_len];
                let mw = pad4(m.width as usize);
                let mh = pad4(m.height as usize);
                let bgra = if is_new {
                    decode_v2_texture(mdata, mw, mh, mask_type)
                } else {
                    decode_v1_texture(mdata, m.width, m.height)
                };
                if let Some(bgra) = bgra {
                    if let Some(img) =
                        RgbaImage::from_raw(mw as u32, mh as u32, dxt::bgra_to_rgba(&bgra))
                    {
                        m.data = super::codec::encode_rgba(&img, false)?;
                        m.decoded = Some(img);
                        mask = Some(m);
                    }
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

fn pad4(v: usize) -> usize {
    v + (4 - v % 4) % 4
}

fn inflate(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    if DeflateDecoder::new(data).read_to_end(&mut out).is_ok() && !out.is_empty() {
        return Some(out);
    }
    out.clear();
    ZlibDecoder::new(data)
        .read_to_end(&mut out)
        .ok()
        .map(|_| out)
}

/// WTL v2：Inflate + Squish DXT1/3/5 解压，按 2 的幂对齐后裁剪到 4 的倍数尺寸。
fn decode_v2_texture(data: &[u8], out_w: usize, out_h: usize, texture_type: u8) -> Option<Vec<u8>> {
    let inflated = inflate(data)?;
    let mut w = pad4(out_w);
    let mut a = 1;
    loop {
        a *= 2;
        if a >= w {
            w = a;
            break;
        }
    }
    let h = pad4(out_h);
    let raw = dxt::decompress(&inflated, w, h, texture_type).ok()?;
    let mut out = vec![0u8; out_w * out_h * 4];
    for y in 0..out_h {
        let src = y * w * 4;
        let dst = y * out_w * 4;
        out[dst..dst + out_w * 4].copy_from_slice(&raw[src..src + out_w * 4]);
    }
    Some(out)
}

/// WTL v1：按 C# `DecompressV1Texture` 的 RLE 块游程解码 DXT1。
fn decode_v1_texture(data: &[u8], width: i16, height: i16) -> Option<Vec<u8>> {
    let out_w = pad4(width as usize);
    let out_h = pad4(height as usize);
    let mut t_width = 2usize;
    while t_width < width as usize {
        t_width *= 2;
    }
    let cap = out_w * out_h * 4;
    let mut out = vec![0u8; cap];
    let mut offset = 0usize;
    let mut block_offset = 0usize;
    let mut current_x = 0usize;

    while block_offset < data.len() {
        if block_offset + 8 > data.len() {
            break;
        }
        let counts = &data[block_offset..block_offset + 8];
        block_offset += 8;
        for (i, &count) in counts.iter().enumerate() {
            if i % 2 == 0 {
                if current_x >= t_width {
                    current_x -= t_width;
                }
                for _ in 0..count {
                    if current_x < out_w {
                        offset += 1;
                    }
                    current_x += 4;
                    if current_x >= t_width {
                        current_x -= t_width;
                    }
                }
                continue;
            }
            for _ in 0..count {
                if block_offset + 8 > data.len() {
                    break;
                }
                let block = &data[block_offset..block_offset + 8];
                block_offset += 8;
                let mut pixels = [[0u8; 4]; 16];
                decompress_v1_block(block, &mut pixels);
                let blocks_per_row = out_w / 4;
                if blocks_per_row == 0 {
                    return None;
                }
                let block_x = offset % blocks_per_row;
                let block_y = offset / blocks_per_row;
                let x0 = block_x * 4;
                let y0 = block_y * 4;
                for py in 0..4 {
                    for px in 0..4 {
                        let dest = ((y0 + py) * out_w + (x0 + px)) * 4;
                        if dest + 4 > cap {
                            break;
                        }
                        out[dest..dest + 4].copy_from_slice(&pixels[py * 4 + px]);
                    }
                }
                offset += 1;
                if current_x >= out_w {
                    current_x -= out_w;
                }
                current_x += 4;
            }
        }
    }
    Some(out)
}

fn unpack565(block: &[u8], src: usize, dst: &mut [u8; 16], dst_off: usize) -> u16 {
    let value = block[src] as u16 | ((block[src + 1] as u16) << 8);
    let red = ((value >> 11) & 0x1F) as u8;
    let green = ((value >> 5) & 0x3F) as u8;
    let blue = (value & 0x1F) as u8;
    // C# 的 Unpack 输出 B,G,R,A 顺序
    dst[dst_off + 2] = (red << 3) | (red >> 2);
    dst[dst_off + 1] = (green << 2) | (green >> 4);
    dst[dst_off] = (blue << 3) | (blue >> 2);
    dst[dst_off + 3] = 255;
    value
}

fn decompress_v1_block(block: &[u8], out: &mut [[u8; 4]; 16]) {
    let mut codes = [0u8; 16];
    let a = unpack565(block, 0, &mut codes, 0);
    let b = unpack565(block, 2, &mut codes, 4);
    for i in 0..3 {
        let c = codes[i] as u16;
        let d = codes[4 + i] as u16;
        if a <= b {
            codes[8 + i] = ((c + d) / 2) as u8;
            codes[12 + i] = 0;
        } else {
            codes[8 + i] = ((2 * c + d) / 3) as u8;
            codes[12 + i] = ((c + 2 * d) / 3) as u8;
        }
    }
    codes[11] = 255;
    codes[15] = if a <= b { 0 } else { 255 };
    for i in 0..4 {
        if codes[i * 4] == 0
            && codes[i * 4 + 1] == 0
            && codes[i * 4 + 2] == 0
            && codes[i * 4 + 3] == 255
        {
            codes[i * 4] = 1;
            codes[i * 4 + 1] = 1;
            codes[i * 4 + 2] = 1;
        }
    }
    for i in 0..16 {
        let packed = block[4 + i / 4];
        let idx = ((packed >> ((i % 4) * 2)) & 0x3) as usize;
        out[i].copy_from_slice(&codes[idx * 4..idx * 4 + 4]);
    }
}
