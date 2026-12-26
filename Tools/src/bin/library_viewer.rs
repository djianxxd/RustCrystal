use eframe::egui;
use std::path::PathBuf;

fn main() -> eframe::Result<()> {
    let folder = std::env::args().nth(1).map(PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1300.0, 820.0])
            .with_min_inner_size([980.0, 620.0])
            .with_title("Legend of Mir 资源库查看器 · Rust"),
        ..Default::default()
    };
    eframe::run_native(
        "Legend of Mir 资源库查看器 · Rust",
        options,
        Box::new(move |cc| {
            Ok(Box::new(
                rustcrystal_tools::library::ViewerApp::new_with_folder(cc, folder),
            ))
        }),
    )
}
