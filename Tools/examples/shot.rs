//! 临时调试：渲染一次并把 egui 帧缓冲保存为 PNG。
//! 用法: shot <editor|viewer|patcher> <宽> <高> <输出.png> [数据路径]

use eframe::egui;
use std::path::PathBuf;

struct ShotApp {
    inner: Box<dyn eframe::App>,
    frames: u32,
    requested: bool,
    out: PathBuf,
}

impl eframe::App for ShotApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.inner.update(ctx, frame);
        self.frames += 1;
        if self.frames == 8 && !self.requested {
            self.requested = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }
        let mut shot = None;
        ctx.input(|i| {
            for e in &i.events {
                if let egui::Event::Screenshot { image, .. } = e {
                    shot = Some(image.clone());
                }
            }
        });
        if let Some(img) = shot {
            let size = [img.size[0], img.size[1]];
            let raw: Vec<u8> = img.pixels.iter().flat_map(|p| p.to_array()).collect();
            if let Some(buf) = image::RgbaImage::from_raw(size[0] as u32, size[1] as u32, raw) {
                let _ = buf.save(&self.out);
                eprintln!("saved {} ({}x{})", self.out.display(), size[0], size[1]);
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else {
            ctx.request_repaint();
        }
    }
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let kind = args.get(1).cloned().unwrap_or_else(|| "editor".into());
    let w: f32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1380.0);
    let h: f32 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(860.0);
    let out = PathBuf::from(args.get(4).cloned().unwrap_or_else(|| "shot.png".into()));
    let data = args.get(5).map(PathBuf::from);
    let zoom: f32 = args.get(6).and_then(|s| s.parse().ok()).unwrap_or(1.0);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([w, h])
            .with_title("shot"),
        ..Default::default()
    };
    eframe::run_native(
        "shot",
        options,
        Box::new(move |cc| {
            if zoom != 1.0 {
                cc.egui_ctx.set_zoom_factor(zoom);
            }
            let app: Box<dyn eframe::App> = match kind.as_str() {
                "viewer" => Box::new(rustcrystal_tools::library::ViewerApp::new_with_folder(
                    cc, data,
                )),
                "patcher" => Box::new(rustcrystal_tools::patcher::PatcherApp::new(cc)),
                _ => Box::new(rustcrystal_tools::library::EditorApp::new(cc, data)),
            };
            Ok(Box::new(ShotApp {
                inner: app,
                frames: 0,
                requested: false,
                out,
            }))
        }),
    )
}
