//! Console-subsystem twin of `guiedit.exe` for shells and CI.
//! It exposes the same CLI flags, waits for completion, and keeps stdout/stderr
//! attached; the GUI binary stays a clean Windows GUI-subsystem app.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = rustcrystal_guiedit::cli::try_run(&args) {
        std::process::exit(code);
    }
    #[cfg(feature = "gui")]
    {
        if let Err(err) = rustcrystal_guiedit::app::run(args) {
            rustcrystal_guiedit::cli::err_line(format!("GuiEdit 出错了：{err}"));
            std::process::exit(1);
        }
    }
    #[cfg(not(feature = "gui"))]
    {
        rustcrystal_guiedit::cli::err_line("此构建未启用 GUI；请使用 --help 查看无界面模式。");
        std::process::exit(2);
    }
}
