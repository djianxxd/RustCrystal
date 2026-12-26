//! DXT1 / DXT3 / DXT5 块解压（与 ManagedSquish 输出兼容）。
//!
//! 输出统一为 BGRA8888 像素（与 Crystal `.Lib` / GDI+ Format32bppArgb 内存布局一致）。

/// 解压 DXT 图像为 BGRA8888 像素。
///
/// `format` 为 WTL 的纹理类型：0/1 = DXT1，3 = DXT3，5 = DXT5。
pub fn decompress(src: &[u8], width: usize, height: usize, format: u8) -> Result<Vec<u8>, String> {
    let (block_size, mode) = match format {
        0 | 1 => (8u8, 1u8),
        3 => (16, 3),
        5 => (16, 5),
        _ => return Err(format!("不支持的 DXT 纹理类型 {format}")),
    };
    let blocks_x = width.div_ceil(4);
    let blocks_y = height.div_ceil(4);
    let needed = blocks_x * blocks_y * block_size as usize;
    if src.len() < needed {
        return Err(format!(
            "DXT 数据不足：需要 {needed} 字节，实际 {}",
            src.len()
        ));
    }
    let mut out = vec![0u8; width * height * 4];
    for by in 0..blocks_y {
        for bx in 0..blocks_x {
            let off = (by * blocks_x + bx) * block_size as usize;
            let block = &src[off..off + block_size as usize];
            let mut pixels = [[0u8; 4]; 16];
            decode_block(block, mode, &mut pixels);
            for py in 0..4 {
                for px in 0..4 {
                    let y = by * 4 + py;
                    let x = bx * 4 + px;
                    if y >= height || x >= width {
                        continue;
                    }
                    let dst = (y * width + x) * 4;
                    out[dst..dst + 4].copy_from_slice(&pixels[py * 4 + px]);
                }
            }
        }
    }
    Ok(out)
}

fn decode_block(block: &[u8], mode: u8, out: &mut [[u8; 4]; 16]) {
    let (color_block, alpha_block): (&[u8], Option<&[u8]>) = match mode {
        3 => (&block[8..16], Some(&block[0..8])),
        5 => (&block[8..16], Some(&block[0..8])),
        _ => (&block[0..8], None),
    };
    let alpha_block = alpha_block.unwrap_or(&[]);
    let c0 = u16::from_le_bytes([color_block[0], color_block[1]]);
    let c1 = u16::from_le_bytes([color_block[2], color_block[3]]);
    let indices = u32::from_le_bytes([
        color_block[4],
        color_block[5],
        color_block[6],
        color_block[7],
    ]);

    let rgb0 = rgb565(c0);
    let rgb1 = rgb565(c1);
    let mut palette = [[0u8; 4]; 4];
    palette[0] = bgra(rgb0[0], rgb0[1], rgb0[2], 255);
    palette[1] = bgra(rgb1[0], rgb1[1], rgb1[2], 255);
    if c0 > c1 || mode == 3 || mode == 5 {
        palette[2] = bgra(
            ((2 * rgb0[0] as u16 + rgb1[0] as u16) / 3) as u8,
            ((2 * rgb0[1] as u16 + rgb1[1] as u16) / 3) as u8,
            ((2 * rgb0[2] as u16 + rgb1[2] as u16) / 3) as u8,
            255,
        );
        palette[3] = bgra(
            ((rgb0[0] as u16 + 2 * rgb1[0] as u16) / 3) as u8,
            ((rgb0[1] as u16 + 2 * rgb1[1] as u16) / 3) as u8,
            ((rgb0[2] as u16 + 2 * rgb1[2] as u16) / 3) as u8,
            255,
        );
    } else {
        palette[2] = bgra(
            ((rgb0[0] as u16 + rgb1[0] as u16) / 2) as u8,
            ((rgb0[1] as u16 + rgb1[1] as u16) / 2) as u8,
            ((rgb0[2] as u16 + rgb1[2] as u16) / 2) as u8,
            255,
        );
        palette[3] = [0, 0, 0, 0];
    }

    let alphas = match mode {
        3 => {
            let mut a = [0u8; 16];
            for i in 0..8 {
                a[i * 2] = (alpha_block[i] & 0x0F) * 17;
                a[i * 2 + 1] = (alpha_block[i] >> 4) * 17;
            }
            a
        }
        5 => dxt5_alpha(alpha_block),
        _ => [255u8; 16],
    };

    for i in 0..16 {
        let idx = ((indices >> (i * 2)) & 0x3) as usize;
        out[i] = palette[idx];
        out[i][3] = if mode == 1 {
            palette[idx][3]
        } else {
            alphas[i]
        };
    }
}

fn dxt5_alpha(block: &[u8]) -> [u8; 16] {
    let a0 = block[0];
    let a1 = block[1];
    let mut bits: u64 = 0;
    for i in 0..6 {
        bits |= (block[2 + i] as u64) << (i * 8);
    }
    let mut table = [0u8; 8];
    table[0] = a0;
    table[1] = a1;
    if a0 > a1 {
        for i in 0..6 {
            table[i + 2] = (((6 - i) as u32 * a0 as u32 + (i + 1) as u32 * a1 as u32) / 7) as u8;
        }
    } else {
        for i in 0..4 {
            table[i + 2] = (((4 - i) as u32 * a0 as u32 + (i + 1) as u32 * a1 as u32) / 5) as u8;
        }
        table[6] = 0;
        table[7] = 255;
    }
    let mut out = [0u8; 16];
    for i in 0..16 {
        let idx = ((bits >> (i * 3)) & 0x7) as usize;
        out[i] = table[idx];
    }
    out
}

fn rgb565(v: u16) -> [u8; 3] {
    let r = (v >> 11) & 0x1F;
    let g = (v >> 5) & 0x3F;
    let b = v & 0x1F;
    [
        ((r << 3) | (r >> 2)) as u8,
        ((g << 2) | (g >> 4)) as u8,
        ((b << 3) | (b >> 2)) as u8,
    ]
}

fn bgra(r: u8, g: u8, b: u8, a: u8) -> [u8; 4] {
    [b, g, r, a]
}

/// 把 BGRA8888 像素转成 RGBA8888 像素（egui / image crate 使用）。
pub fn bgra_to_rgba(bgra: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; bgra.len()];
    for (dst, chunk) in out.as_chunks_mut::<4>().0.iter_mut().zip(bgra.chunks_exact(4)) {
        dst[0] = chunk[2];
        dst[1] = chunk[1];
        dst[2] = chunk[0];
        dst[3] = chunk[3];
    }
    out
}

/// 把 RGBA8888 像素转成 BGRA8888 像素（写入 `.Lib` 使用）。
pub fn rgba_to_bgra(rgba: &[u8]) -> Vec<u8> {
    bgra_to_rgba(rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decompress_dxt1_solid_block() {
        // c0 = 0xF800 (red), c1 = 0x001F (blue); c0 > c1 -> 4-color mode
        let mut block = [0u8; 8];
        block[0..2].copy_from_slice(&0xF800u16.to_le_bytes());
        block[2..4].copy_from_slice(&0x001Fu16.to_le_bytes());
        // all index 0
        let pixels: Vec<u8> = decompress(&block, 4, 4, 1).unwrap();
        assert_eq!(pixels.len(), 64);
        assert_eq!(&pixels[0..4], &[0, 0, 255, 255]);
    }
}
