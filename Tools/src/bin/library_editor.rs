use eframe::egui;
use std::path::PathBuf;

fn main() -> eframe::Result<()> {
    let open_file = std::env::args().nth(1).map(PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1380.0, 860.0])
            .with_min_inner_size([1024.0, 660.0])
            .with_title("Legend of Mir 资源库编辑器 · Rust"),
        ..Default::default()
    };
    eframe::run_native(
        "Legend of Mir 资源库编辑器 · Rust",
        options,
        Box::new(move |cc| {
            Ok(Box::new(rustcrystal_tools::library::EditorApp::new(
                cc, open_file,
            )))
        }),
    )
}
