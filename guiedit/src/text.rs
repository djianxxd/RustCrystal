//! Small software text renderer for `--shot` PNGs (no GDI/DirectWrite needed).
//! The desktop canvas uses egui's font atlas instead; both parse the same
//! `"family|size|style|unit"` font spec written by the client dump.

use ab_glyph::{point, Font, FontArc, PxScale, ScaleFont};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct FontSpec {
    pub family: String,
    pub size: f32,
    pub bold: bool,
    pub unit: String,
    pub px: f32,
}

/// C# `UiRenderer.CreateFont`: missing family falls back to 宋体, missing size
/// to 9, missing unit to Point.
pub fn parse_font(spec: &str) -> FontSpec {
    let parts: Vec<&str> = spec.split('|').collect();
    let family = parts
        .first()
        .copied()
        .filter(|s| !s.is_empty())
        .unwrap_or("宋体")
        .to_owned();
    let size = parts
        .get(1)
        .and_then(|s| s.trim().parse::<f32>().ok())
        .unwrap_or(9.0)
        .max(1.0);
    let style = parts.get(2).copied().unwrap_or("").to_lowercase();
    let unit = parts
        .get(3)
        .copied()
        .unwrap_or("Point")
        .trim()
        .to_lowercase();
    let bold = style.contains("bold") || style.contains("heavy");
    let px = match unit.as_str() {
        "pixel" | "px" => size,
        "inch" => size * 96.0,
        "millimeter" | "mm" => size * 96.0 / 25.4,
        "document" => size * 96.0 / 300.0,
        "display" => size * 96.0 / 75.0,
        "world" | "point" | "" => size * 96.0 / 72.0,
        _ => size * 96.0 / 72.0,
    };
    FontSpec {
        family,
        size,
        bold,
        unit,
        px,
    }
}

/// Font bytes are loaded once per (family, weight) and shared by all glyphs.
pub struct FontBank {
    client_root: Option<PathBuf>,
    faces: HashMap<String, Option<Arc<FontArc>>>,
}

impl FontBank {
    pub fn new(client_root: Option<&Path>) -> Self {
        Self {
            client_root: client_root.map(Path::to_path_buf),
            faces: HashMap::new(),
        }
    }

    pub fn face(&mut self, spec: &FontSpec) -> Option<Arc<FontArc>> {
        let key = format!(
            "{}|{}",
            spec.family.to_lowercase(),
            if spec.bold { "b" } else { "r" }
        );
        if let Some(hit) = self.faces.get(&key) {
            return hit.clone();
        }
        let loaded = self.load_face(&spec.family, spec.bold);
        self.faces.insert(key, loaded.clone());
        loaded
    }

    fn load_face(&self, family: &str, bold: bool) -> Option<Arc<FontArc>> {
        let lower = family.to_lowercase();
        let names: Vec<&str> = if lower.contains("yahei") || lower.contains("微软雅黑") {
            if bold {
                vec!["msyhbd.ttc", "msyh.ttc", "simhei.ttf"]
            } else {
                vec!["msyh.ttc", "msyhbd.ttc", "simhei.ttf"]
            }
        } else if lower.contains("simsun") || lower.contains("宋体") || lower.contains("song") {
            vec!["simsun.ttc", "simhei.ttf"]
        } else if lower.contains("simkai") || lower.contains("楷") {
            vec!["simkai.ttf", "simhei.ttf"]
        } else if lower.contains("fangsong") || lower.contains("仿宋") {
            vec!["simfang.ttf", "simhei.ttf"]
        } else if lower.contains("arial") {
            if bold {
                vec!["arialbd.ttf", "arial.ttf", "simhei.ttf"]
            } else {
                vec!["arial.ttf", "arialbd.ttf", "simhei.ttf"]
            }
        } else if lower.contains("consolas") {
            if bold {
                vec!["consolab.ttf", "consola.ttf", "simhei.ttf"]
            } else {
                vec!["consola.ttf", "consolab.ttf", "simhei.ttf"]
            }
        } else {
            vec!["simhei.ttf", "msyh.ttc"]
        };
        for name in names {
            for path in self.font_paths(name) {
                if let Ok(bytes) = std::fs::read(&path) {
                    if let Ok(font) = FontArc::try_from_vec(bytes) {
                        return Some(Arc::new(font));
                    }
                }
            }
        }
        None
    }

    fn font_paths(&self, name: &str) -> Vec<PathBuf> {
        let mut paths = Vec::new();
        if let Some(root) = &self.client_root {
            paths.push(root.join("Fonts").join(name));
        }
        if let Ok(windir) = std::env::var("WINDIR") {
            paths.push(PathBuf::from(windir).join("Fonts").join(name));
        }
        paths.push(PathBuf::from("C:/Windows/Fonts").join(name));
        paths.push(PathBuf::from("/usr/share/fonts/truetype/wqy").join(name));
        paths.push(PathBuf::from("/usr/share/fonts/opentype/noto").join(name));
        paths.push(PathBuf::from("/System/Library/Fonts").join(name));
        // Always include a few known CJK fallbacks, even before a family-specific hit.
        if self.client_root.is_some() {
            paths.push(PathBuf::from("C:/Windows/Fonts/simhei.ttf"));
        }
        paths
    }
}

#[derive(Clone, Debug)]
pub struct TextRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// Draw text into a straight-alpha RGBA canvas.  `flags` follows WinForms
/// `TextFormatFlags` bits (1=center, 2=right, 4=vcenter, 8=bottom, 16=wordbreak).
#[allow(clippy::too_many_arguments)]
pub fn draw_text(
    canvas: &mut [u8],
    canvas_w: i32,
    canvas_h: i32,
    rect: TextRect,
    text: &str,
    spec: &FontSpec,
    flags: i32,
    colour: [u8; 4],
    fonts: &mut FontBank,
) {
    if text.is_empty() || rect.w <= 0 || rect.h <= 0 || colour[3] == 0 {
        return;
    }
    let Some(face) = fonts.face(spec) else {
        return;
    };
    let scale = PxScale::from(spec.px);
    let scaled = face.as_scaled(scale);
    let ascent = scaled.ascent();
    let line_height = scaled.height().max(1.0);
    let line_gap = if scaled.line_gap() > 0.0 {
        scaled.line_gap()
    } else {
        0.0
    };
    let advance_of = |line: &str| -> f32 {
        line.chars()
            .map(|ch| scaled.h_advance(scaled.glyph_id(ch)))
            .sum()
    };
    let wrap = flags & 16 != 0 && flags & 32 == 0;
    let max_w = rect.w as f32;
    let mut lines: Vec<String> = Vec::new();
    for paragraph in text.split('\n') {
        let paragraph = paragraph.trim_end_matches('\r');
        if !wrap {
            lines.push(paragraph.to_owned());
            continue;
        }
        let mut current = String::new();
        let mut current_w = 0.0_f32;
        for ch in paragraph.chars() {
            let w = scaled.h_advance(scaled.glyph_id(ch));
            if !current.is_empty() && current_w + w > max_w {
                lines.push(std::mem::take(&mut current));
                current_w = 0.0;
            }
            current.push(ch);
            current_w += w;
        }
        lines.push(current);
    }
    if lines.is_empty() {
        return;
    }
    let text_w = lines.iter().map(|l| advance_of(l)).fold(0.0_f32, f32::max);
    let text_h =
        line_height * lines.len() as f32 + line_gap * (lines.len().saturating_sub(1)) as f32;

    let mut origin_x = rect.x as f32;
    if flags & 1 != 0 {
        origin_x += (rect.w as f32 - text_w) * 0.5;
    } else if flags & 2 != 0 {
        origin_x += rect.w as f32 - text_w;
    }
    let mut origin_y = rect.y as f32;
    if flags & 4 != 0 {
        origin_y += (rect.h as f32 - text_h) * 0.5;
    } else if flags & 8 != 0 {
        origin_y += rect.h as f32 - text_h;
    }

    for (line_idx, line) in lines.iter().enumerate() {
        let mut pen_x = origin_x;
        let baseline = origin_y + ascent + (line_height + line_gap) * line_idx as f32;
        let line_offset_x = if flags & 1 != 0 {
            (text_w - advance_of(line)) * 0.5
        } else if flags & 2 != 0 {
            text_w - advance_of(line)
        } else {
            0.0
        };
        pen_x += line_offset_x;
        for ch in line.chars() {
            let id = scaled.glyph_id(ch);
            let advance = scaled.h_advance(id);
            if !ch.is_whitespace() {
                let glyph = id.with_scale_and_position(scale, point(pen_x, baseline));
                if let Some(outlined) = face.outline_glyph(glyph) {
                    let bounds = outlined.px_bounds();
                    let gx = bounds.min.x.floor() as i32;
                    let gy = bounds.min.y.floor() as i32;
                    outlined.draw(|px, py, coverage| {
                        blend_pixel(
                            canvas,
                            canvas_w,
                            canvas_h,
                            gx + px as i32,
                            gy + py as i32,
                            colour,
                            (coverage * colour[3] as f32 / 255.0).clamp(0.0, 1.0),
                        );
                    });
                    if spec.bold {
                        // Cheap synthetic bold for fonts without a bold face.
                        let glyph_bold =
                            id.with_scale_and_position(scale, point(pen_x + 0.7, baseline));
                        if let Some(outlined) = face.outline_glyph(glyph_bold) {
                            let bounds = outlined.px_bounds();
                            let gx = bounds.min.x.floor() as i32;
                            let gy = bounds.min.y.floor() as i32;
                            outlined.draw(|px, py, coverage| {
                                blend_pixel(
                                    canvas,
                                    canvas_w,
                                    canvas_h,
                                    gx + px as i32,
                                    gy + py as i32,
                                    colour,
                                    (coverage * colour[3] as f32 / 255.0 * 0.7).clamp(0.0, 1.0),
                                );
                            });
                        }
                    }
                }
            }
            pen_x += advance;
        }
    }
}

#[inline]
pub(crate) fn blend_pixel(
    canvas: &mut [u8],
    width: i32,
    height: i32,
    x: i32,
    y: i32,
    colour: [u8; 4],
    coverage: f32,
) {
    if x < 0 || y < 0 || x >= width || y >= height {
        return;
    }
    let idx = ((y as usize) * (width as usize) + x as usize) * 4;
    if idx + 4 > canvas.len() {
        return;
    }
    let a = (colour[3] as f32 / 255.0 * coverage.clamp(0.0, 1.0)).clamp(0.0, 1.0);
    if a <= 0.0 {
        return;
    }
    let inv = 1.0 - a;
    for c in 0..3 {
        canvas[idx + c] = (colour[c] as f32 * a + canvas[idx + c] as f32 * inv).round() as u8;
    }
    canvas[idx + 3] = ((255.0 * a) + canvas[idx + 3] as f32 * inv).round() as u8;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn font_spec_parsing_matches_csharp_defaults() {
        let a = parse_font("微软雅黑|9|Regular|Point");
        assert_eq!(a.family, "微软雅黑");
        assert_eq!(a.size, 9.0);
        assert!(!a.bold);
        assert!((a.px - 12.0).abs() < 0.001);
        let b = parse_font("Arial|12|Bold|Pixel");
        assert!(b.bold);
        assert_eq!(b.px, 12.0);
        let c = parse_font("");
        assert_eq!(c.family, "宋体");
        assert_eq!(c.size, 9.0);
    }
}
