//! 工具集通用 UI / 文件辅助函数。

use eframe::egui;
use image::{DynamicImage, RgbaImage};
use std::path::PathBuf;

/// 格式化字节数（B / KB / MB / GB）。
pub fn format_bytes(bytes: u64) -> String {
    const K: f64 = 1024.0;
    let b = bytes as f64;
    if b >= K * K * K {
        format!("{:.2} GB", b / (K * K * K))
    } else if b >= K * K {
        format!("{:.2} MB", b / (K * K))
    } else if b >= K {
        format!("{:.1} KB", b / K)
    } else {
        format!("{bytes} B")
    }
}

/// 格式化传输速度。
pub fn format_speed(bytes_per_sec: u64) -> String {
    format!("{}/s", format_bytes(bytes_per_sec))
}

/// 原生文件选择对话框（多选）。
pub fn pick_files(title: &str, extensions: &[&str]) -> Option<Vec<PathBuf>> {
    let mut dialog = rfd::FileDialog::new().set_title(title);
    if !extensions.is_empty() {
        dialog = dialog.add_filter("支持的文件", extensions);
    }
    dialog.pick_files()
}

/// 原生单文件选择对话框。
pub fn pick_file(title: &str, extensions: &[&str]) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new().set_title(title);
    if !extensions.is_empty() {
        dialog = dialog.add_filter("支持的文件", extensions);
    }
    dialog.pick_file()
}

/// 原生保存文件对话框。
pub fn save_file(title: &str, default_name: &str, extensions: &[&str]) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new()
        .set_title(title)
        .set_file_name(default_name);
    if !extensions.is_empty() {
        dialog = dialog.add_filter("支持的文件", extensions);
    }
    dialog.save_file()
}

/// 原生文件夹选择对话框。
pub fn pick_folder(title: &str) -> Option<PathBuf> {
    rfd::FileDialog::new().set_title(title).pick_folder()
}

/// 从磁盘读取一张图片并转换为 RGBA8。
pub fn load_rgba_image(path: &std::path::Path) -> Result<RgbaImage, String> {
    image::open(path)
        .map(|img| img.to_rgba8())
        .map_err(|e| format!("无法读取图片 {}: {e}", path.display()))
}

/// 将 RGBA8 图片保存为 PNG / BMP / JPEG。
pub fn save_rgba_image(path: &std::path::Path, rgba: &RgbaImage) -> Result<(), String> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("png")
        .to_ascii_lowercase();
    let dynamic = DynamicImage::ImageRgba8(rgba.clone());
    let result = match ext.as_str() {
        "bmp" => dynamic.save(path),
        "jpg" | "jpeg" => dynamic.to_rgb8().save(path),
        _ => dynamic.save(path),
    };
    result.map_err(|e| format!("保存图片失败 {}: {e}", path.display()))
}

/// 最近邻缩放（保持像素风格，适合图库预览）。
pub fn resize_nearest(rgba: &RgbaImage, w: u32, h: u32) -> RgbaImage {
    if w == 0 || h == 0 {
        return RgbaImage::new(1, 1);
    }
    image::imageops::resize(rgba, w, h, image::imageops::FilterType::Nearest)
}

/// 双线性缩放（适合大图平滑预览）。
pub fn resize_bilinear(rgba: &RgbaImage, w: u32, h: u32) -> RgbaImage {
    if w == 0 || h == 0 {
        return RgbaImage::new(1, 1);
    }
    image::imageops::resize(rgba, w, h, image::imageops::FilterType::Triangle)
}

/// 把 RGBA 像素转成 egui 纹理并缓存到上下文。
pub fn rgba_to_texture(ctx: &egui::Context, name: &str, rgba: &RgbaImage) -> egui::TextureHandle {
    let size = [rgba.width() as usize, rgba.height() as usize];
    let color_image = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
    ctx.load_texture(name, color_image, egui::TextureOptions::NEAREST)
}

/// 在指定区域绘制棋盘格背景（透明图片的底纹）。
pub fn checkerboard(ui: &mut egui::Ui, rect: egui::Rect, cell: f32) {
    let painter = ui.painter();
    let mut x = rect.left();
    let mut row = 0;
    while x < rect.right() {
        let mut y = rect.top();
        while y < rect.bottom() {
            let even = ((x / cell).floor() as i32 + row) % 2 == 0;
            let color = if even {
                crate::theme::color::BG_CARD
            } else {
                crate::theme::color::BG_ELEVATED
            };
            let w = cell.min(rect.right() - x);
            let h = cell.min(rect.bottom() - y);
            painter.rect_filled(
                egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h)),
                0.0,
                color,
            );
            y += cell;
        }
        x += cell;
        row += 1;
    }
}

/// 简易文件日志（保存在工具所在目录的 logs 文件夹下，出错不影响主流程）。
pub fn append_log(category: &str, message: &str) {
    let Ok(dir) = std::env::current_dir() else {
        return;
    };
    let dir = dir.join("logs");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = dir.join(format!("{category}.log"));
    let now = chrono_lite_now();
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut f| {
            use std::io::Write;
            writeln!(f, "[{now}] {message}")
        });
}

/// 不依赖 chrono 的本地时间字符串。
pub fn chrono_lite_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // 用 UTC 偏移换算本地时间（仅用于日志显示）
    let local = secs as i64 + 8 * 3600;
    let days = local.div_euclid(86400);
    let rem = local.rem_euclid(86400);
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;
    // Civil-from-days (Howard Hinnant)
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02} {hour:02}:{min:02}:{sec:02}")
}
