fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([960.0, 640.0])
            .with_title("自动补丁管理工具 · Rust"),
        ..Default::default()
    };
    eframe::run_native(
        "自动补丁管理工具 · Rust",
        options,
        Box::new(|cc| Ok(Box::new(rustcrystal_tools::patcher::PatcherApp::new(cc)))),
    )
}
