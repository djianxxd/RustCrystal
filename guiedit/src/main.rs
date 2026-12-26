#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = rustcrystal_guiedit::cli::try_run(&args) {
        std::process::exit(code);
    }

    #[cfg(feature = "gui")]
    {
        if let Err(err) = rustcrystal_guiedit::app::run(args) {
            // The desktop app runs as a GUI subsystem binary in release, so
            // keep a diagnostic file next to the executable as the C# editor did.
            let log_path = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.join("GuiEdit_Error.log")))
                .unwrap_or_else(|| std::path::PathBuf::from("GuiEdit_Error.log"));
            let line = format!(
                "[{}] {err}\n",
                chrono::Local::now().format("%Y-%m-%d %H:%M:%S")
            );
            use std::io::Write;
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(log_path)
            {
                let _ = file.write_all(line.as_bytes());
            }
            rfd::MessageDialog::new()
                .set_title("GuiEdit")
                .set_description(format!(
                    "GuiEdit 出错了，详细信息已写入 GuiEdit_Error.log：\n{err}"
                ))
                .set_level(rfd::MessageLevel::Error)
                .show();
            std::process::exit(1);
        }
    }
    #[cfg(not(feature = "gui"))]
    {
        eprintln!("此构建未启用 GUI；请使用 --help 查看无界面模式。");
        std::process::exit(2);
    }
}
