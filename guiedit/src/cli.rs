//! Headless modes: `--shot`, `--selftest`, `--sync`, `--generate`.

use crate::builder;
use crate::edit::{apply, Field};
use crate::library::LibStore;
use crate::model::{load_document, save_document_atomic, UiDocument, UiNode};
use crate::names;
use crate::publish;
use crate::render::{render_document, RenderOptions};
use crate::sync;
use std::fs;
use std::path::{Path, PathBuf};

pub const HELP: &str = "GuiEdit — Crystal 界面编辑器（Rust 原生实现）

用法：
  guiedit.exe [客户端目录] [场景文件名] [面板名]
  guiedit.exe --shot --client <客户端目录> --scene <布局.json> --out <图片.png> [--frames] [--visible]
  guiedit.exe --selftest --scene <布局.json> [--log <输出.txt>]
  guiedit.exe --sync --scene <布局.json> [--log <输出.txt>]
  guiedit.exe --generate --scene <布局.json> --client <客户端目录> [--force] [--log <输出.txt>]

快捷键：拖动=移动（Shift 吸附 8px）· 方向键=微调（Shift 8px）· Ctrl+S 保存 · Ctrl+Z 撤销 · Ctrl+E 换图
";

/// GUI-subsystem binaries may have no attached console, or PowerShell may
/// close the pipe before a GUI-subsystem process finishes.  Headless modes
/// must never panic on a failed stdout write: the PNG/log file is the real
/// deliverable and the exit code stays reliable.
pub fn out(text: &str) {
    use std::io::Write;
    let mut stdout = std::io::stdout().lock();
    let _ = stdout.write_all(text.as_bytes());
    let _ = stdout.flush();
}

pub fn out_line(text: impl AsRef<str>) {
    use std::io::Write;
    let mut stdout = std::io::stdout().lock();
    let _ = writeln!(stdout, "{}", text.as_ref());
    let _ = stdout.flush();
}

pub fn err_line(text: impl AsRef<str>) {
    use std::io::Write;
    let mut stderr = std::io::stderr().lock();
    let _ = writeln!(stderr, "{}", text.as_ref());
}

pub fn option(args: &[String], name: &str) -> Option<String> {
    args.windows(2)
        .find(|w| w[0].eq_ignore_ascii_case(name))
        .map(|w| w[1].clone())
}

pub fn has_flag(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a.eq_ignore_ascii_case(name))
}

fn write_lines(path: &Path, lines: &[String]) -> bool {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = fs::create_dir_all(parent);
        }
    }
    let mut text = lines.join("\n");
    text.push('\n');
    fs::write(path, text).is_ok()
}

fn default_log(name: &str) -> PathBuf {
    std::env::temp_dir().join(name)
}

/// Run a headless command if the first argument asks for one.  Returns the
/// process exit code, or `None` to start the desktop UI.
pub fn try_run(args: &[String]) -> Option<i32> {
    let first = args.first().map(String::as_str).unwrap_or("");
    match first.to_ascii_lowercase().as_str() {
        "--help" | "-h" | "/?" => {
            out(HELP);
            Some(0)
        }
        "--version" | "-v" => {
            out_line(format!("guiedit {}", env!("CARGO_PKG_VERSION")));
            Some(0)
        }
        "--shot" => Some(run_shot(args)),
        "--selftest" => Some(run_selftest(args)),
        "--sync" => Some(run_sync(args)),
        "--generate" => Some(run_generate(args)),
        _ => None,
    }
}

fn run_shot(args: &[String]) -> i32 {
    let (Some(client), Some(scene), Some(output)) = (
        option(args, "--client"),
        option(args, "--scene"),
        option(args, "--out"),
    ) else {
        err_line(
            "用法：guiedit.exe --shot --client <客户端目录> --scene <布局.json> --out <图片.png> [--frames] [--visible]"
        );
        return 2;
    };
    let doc = match load_document(&scene) {
        Ok(doc) => doc,
        Err(err) => {
            err_line(&err);
            return 1;
        }
    };
    let store = LibStore::new(&client);
    let options = RenderOptions {
        store: Some(&store),
        show_hidden: !has_flag(args, "--visible"),
        show_frames: has_flag(args, "--frames"),
        show_grid: false,
        selected: None,
        only_root: None,
        isolate: None,
    };
    let rendered = render_document(&doc, &options);
    let out_path = Path::new(&output);
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = fs::create_dir_all(parent);
        }
    }
    let Ok(img) = image::RgbaImage::from_raw(
        rendered.width as u32,
        rendered.height as u32,
        rendered.pixels,
    )
    .ok_or_else(|| "渲染尺寸无效".to_owned()) else {
        err_line("渲染尺寸无效");
        return 1;
    };
    if let Err(err) = img.save_with_format(out_path, image::ImageFormat::Png) {
        err_line(format!("保存 PNG 失败：{err}"));
        return 1;
    }
    out_line(format!("已输出 {output}"));
    out_line(format!(
        "控件图片 {} 张，缺图 {} 张，文本 {} 处",
        rendered.counters.images, rendered.counters.missing, rendered.counters.texts
    ));
    0
}

struct SelfTestLog {
    lines: Vec<String>,
    failures: usize,
}

impl SelfTestLog {
    fn new() -> Self {
        Self {
            lines: Vec::new(),
            failures: 0,
        }
    }
    fn line(&mut self, text: impl Into<String>) {
        self.lines.push(text.into());
    }
    fn check(&mut self, name: &str, actual: impl AsRef<str>, expected: &str) {
        let actual = actual.as_ref();
        let ok = actual == expected;
        self.line(format!(
            "  {} {} = {}{}",
            if ok { "ok  " } else { "FAIL" },
            name,
            actual,
            if ok {
                String::new()
            } else {
                format!("（期望 {expected}）")
            }
        ));
        if !ok {
            self.failures += 1;
        }
    }
}

fn find_login_child(doc: &UiDocument) -> Option<(Vec<usize>, Vec<usize>)> {
    let login = doc.find_by_name("_login")?;
    let child = if doc.node(&login)?.children.is_empty() {
        return None;
    } else {
        let mut id = login.clone();
        id.push(0);
        id
    };
    Some((login, child))
}

fn run_selftest(args: &[String]) -> i32 {
    let log_path = option(args, "--log")
        .map(PathBuf::from)
        .unwrap_or_else(|| default_log("GuiEdit_SelfTest.log"));
    let mut log = SelfTestLog::new();
    let pass = match option(args, "--scene").filter(|s| Path::new(s).is_file()) {
        None => {
            log.line("用法：guiedit.exe --selftest --scene <布局.json> [--log <输出.txt>]");
            false
        }
        Some(scene) => run_selftest_inner(&scene, &mut log),
    };
    log.line(if log.failures == 0 && pass {
        "SELFTEST PASS".to_owned()
    } else {
        format!("SELFTEST FAIL ({})", log.failures)
    });
    let _ = write_lines(&log_path, &log.lines);
    for line in &log.lines {
        out_line(line);
    }
    if log.failures == 0 && pass {
        0
    } else {
        1
    }
}

fn run_selftest_inner(scene: &str, log: &mut SelfTestLog) -> bool {
    let mut doc = match load_document(scene) {
        Ok(doc) => doc,
        Err(err) => {
            log.line(format!("自检异常：{err}"));
            return false;
        }
    };
    let Some((login_id, child_id)) = find_login_child(&doc) else {
        log.line("找不到 _login 节点或它没有子控件，布局文件不对");
        return false;
    };
    let login = doc.node(&login_id).unwrap().clone();
    let child = doc.node(&child_id).unwrap().clone();
    let (origin_x, origin_y) = (login.x, login.y);
    let (login_abs_x, login_abs_y) = (login.abs_x, login.abs_y);
    let (child_abs_x, child_abs_y) = (child.abs_x, child.abs_y);
    log.line(format!(
        "初始：_login 相对 ({origin_x},{origin_y}) 绝对 ({login_abs_x},{login_abs_y})"
    ));

    doc.set_relative(&login_id, origin_x + 10, origin_y + 5);
    {
        let l = doc.node(&login_id).unwrap();
        log.check(
            "父节点移动后 _login 绝对坐标",
            format!("{},{}", l.abs_x, l.abs_y),
            &format!("{},{}", login_abs_x + 10, login_abs_y + 5),
        );
    }
    {
        let c = doc.node(&child_id).unwrap();
        log.check(
            "子节点绝对坐标跟随",
            format!("{},{}", c.abs_x, c.abs_y),
            &format!("{},{}", child_abs_x + 10, child_abs_y + 5),
        );
    }

    let temp = std::env::temp_dir().join(format!("GuiEdit_SelfTest_{}.json", std::process::id()));
    if let Err(err) = save_document_atomic(&mut doc, &temp) {
        log.line(format!("自检异常：{err}"));
        return false;
    }
    let mut reloaded = match load_document(&temp) {
        Ok(doc) => doc,
        Err(err) => {
            log.line(format!("自检异常：{err}"));
            let _ = fs::remove_file(&temp);
            return false;
        }
    };
    let Some((r_login_id, r_child_id)) = find_login_child(&reloaded) else {
        log.line("读回失败：找不到 _login");
        let _ = fs::remove_file(&temp);
        return false;
    };
    {
        let r_login = reloaded.node(&r_login_id).unwrap().clone();
        let r_child = reloaded.node(&r_child_id).unwrap().clone();
        log.check(
            "存盘后 _login 相对坐标",
            format!("{},{}", r_login.x, r_login.y),
            &format!("{},{}", origin_x + 10, origin_y + 5),
        );
        log.check(
            "存盘后 _login 绝对坐标",
            format!("{},{}", r_login.abs_x, r_login.abs_y),
            &format!("{},{}", login_abs_x + 10, login_abs_y + 5),
        );
        log.check(
            "存盘后帧号",
            r_login.index.to_string(),
            &login.index.to_string(),
        );
        log.check("存盘后图库文件", &r_login.library_file, &login.library_file);
        log.check(
            "存盘后子节点绝对坐标",
            r_child.abs_x.to_string(),
            &(child_abs_x + 10).to_string(),
        );
    }

    reloaded.set_relative(&r_login_id, origin_x, origin_y);
    {
        let l = reloaded.node(&r_login_id).unwrap();
        let c = reloaded.node(&r_child_id).unwrap();
        log.check(
            "还原后 _login 相对坐标",
            format!("{},{}", l.x, l.y),
            &format!("{origin_x},{origin_y}"),
        );
        log.check(
            "还原后子节点绝对坐标",
            format!("{},{}", c.abs_x, c.abs_y),
            &format!("{child_abs_x},{child_abs_y}"),
        );
    }

    let mut changed = apply(&mut reloaded, &r_login_id, Field::Width, 320);
    log.check("改宽", if changed { "已改" } else { "未改" }, "已改");
    log.check(
        "宽生效",
        reloaded.node(&r_login_id).unwrap().width.to_string(),
        "320",
    );
    changed = apply(&mut reloaded, &r_login_id, Field::Height, -5);
    log.check(
        "改高（负数）",
        if changed { "已改" } else { "未改" },
        "已改",
    );
    log.check(
        "高负数夹到 0",
        reloaded.node(&r_login_id).unwrap().height.to_string(),
        "0",
    );
    changed = apply(&mut reloaded, &r_login_id, Field::Index, 42);
    log.check("改帧号", if changed { "已改" } else { "未改" }, "已改");
    log.check(
        "帧号生效",
        reloaded.node(&r_login_id).unwrap().index.to_string(),
        "42",
    );
    changed = apply(&mut reloaded, &r_login_id, Field::Index, 42);
    log.check(
        "同值不算改动",
        if changed { "已改" } else { "未改" },
        "未改",
    );
    changed = apply(&mut reloaded, &r_login_id, Field::X, origin_x + 7);
    log.check("改位置 X", if changed { "已改" } else { "未改" }, "已改");
    log.check(
        "改位置 X 后绝对坐标",
        reloaded.node(&r_login_id).unwrap().abs_x.to_string(),
        &(login_abs_x + 7).to_string(),
    );
    log.check(
        "改位置 X 后子节点跟随",
        reloaded.node(&r_child_id).unwrap().abs_x.to_string(),
        &(child_abs_x + 7).to_string(),
    );
    changed = apply(&mut reloaded, &r_child_id, Field::Index, -9);
    log.check("帧号最小 -1", if changed { "已改" } else { "未改" }, "已改");
    log.check(
        "帧号夹到 -1",
        reloaded.node(&r_child_id).unwrap().index.to_string(),
        "-1",
    );

    if let Err(err) = save_document_atomic(&mut reloaded, &temp) {
        log.line(format!("自检异常：{err}"));
        let _ = fs::remove_file(&temp);
        return false;
    }
    let mut after_edit = match load_document(&temp) {
        Ok(doc) => doc,
        Err(err) => {
            log.line(format!("自检异常：{err}"));
            let _ = fs::remove_file(&temp);
            return false;
        }
    };
    let Some((e_login_id, _)) = find_login_child(&after_edit) else {
        log.line("读回失败：找不到 _login");
        let _ = fs::remove_file(&temp);
        return false;
    };
    {
        let n = after_edit.node(&e_login_id).unwrap();
        log.check("存盘读回宽", n.width.to_string(), "320");
        log.check("存盘读回高", n.height.to_string(), "0");
        log.check("存盘读回帧号", n.index.to_string(), "42");
        log.check("存盘读回图库文件", &n.library_file, &login.library_file);
    }
    after_edit.node_mut(&e_login_id).unwrap().visible = false;
    if let Err(err) = save_document_atomic(&mut after_edit, &temp) {
        log.line(format!("自检异常：{err}"));
        let _ = fs::remove_file(&temp);
        return false;
    }
    match load_document(&temp) {
        Ok(after_visible) => {
            let hidden = after_visible
                .find_by_name("_login")
                .and_then(|id| after_visible.node(&id))
                .map(|n| n.visible);
            log.check(
                "存盘读回可见性",
                hidden
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "null".into()),
                "false",
            );
        }
        Err(err) => {
            log.line(format!("自检异常：{err}"));
            let _ = fs::remove_file(&temp);
            return false;
        }
    }
    let _ = fs::remove_file(&temp);

    log.check("类型翻译", names::type_name("MirButton"), "按钮");
    log.check("类型兜底", names::type_name("FooZzzControl"), "FooZzz控件");
    log.check("常用名", display_name("OKButton", "MirButton"), "确定按钮");
    log.check("名字拆词", display_name("NameLabel", "MirLabel"), "名称");
    log.check("自动序号", display_name("MirLabel_2", "MirLabel"), "标签 2");
    log.check(
        "认不出来保留英文",
        display_name("Xyzzy", "MirControl"),
        "Xyzzy",
    );
    true
}

fn display_name(name: &str, kind: &str) -> String {
    names::control_name(&UiNode {
        name: name.to_owned(),
        kind: kind.to_owned(),
        ..Default::default()
    })
}

fn run_sync(args: &[String]) -> i32 {
    let log_path = option(args, "--log")
        .map(PathBuf::from)
        .unwrap_or_else(|| default_log("GuiEdit_Sync.log"));
    let mut lines = Vec::new();
    let Some(scene) = option(args, "--scene").filter(|s| Path::new(s).is_file()) else {
        lines.push("用法：guiedit.exe --sync --scene <布局.json> [--log <输出.txt>]".to_owned());
        let _ = write_lines(&log_path, &lines);
        for line in &lines {
            err_line(line);
        }
        return 1;
    };
    let ok = match load_document(&scene) {
        Ok(doc) => {
            let result = sync::sync(Path::new(&scene), &doc);
            lines.push(format!(
                "目标 {} 个，更新 {} 个文件，{} 个控件",
                result.targets, result.files_updated, result.nodes_changed
            ));
            for note in &result.notes {
                lines.push(format!("  {note}"));
            }
            lines.push(
                if result.has_changes() {
                    "SYNC DONE"
                } else {
                    "SYNC NOCHANGE"
                }
                .to_owned(),
            );
            true
        }
        Err(err) => {
            lines.push(format!("异常：{err}"));
            false
        }
    };
    let _ = write_lines(&log_path, &lines);
    for line in &lines {
        out_line(line);
    }
    if ok {
        0
    } else {
        1
    }
}

fn run_generate(args: &[String]) -> i32 {
    let log_path = option(args, "--log")
        .map(PathBuf::from)
        .unwrap_or_else(|| default_log("GuiEdit_Generate.log"));
    let force = has_flag(args, "--force");
    let mut lines = Vec::new();
    let mut ok = false;
    let valid = option(args, "--scene")
        .filter(|s| Path::new(s).is_file())
        .zip(option(args, "--client").filter(|c| Path::new(c).is_dir()));
    if let Some((scene, client)) = valid {
        match publish::publish(Path::new(&scene), Path::new(&client)) {
            Ok(published) => {
                lines.push(format!("发布： {}", published.display()));
                let build = builder::build(Path::new(&client), force);
                let status = if build.attempted {
                    if build.succeeded {
                        "成功"
                    } else {
                        "失败"
                    }
                } else {
                    "跳过"
                };
                lines.push(format!("编译： {status} — {}", build.message));
                if build.attempted && !build.succeeded && !build.output.is_empty() {
                    lines.push(String::new());
                    lines.push("--- 编译输出（尾部）---".to_owned());
                    lines.push(build.output.trim().to_owned());
                }
                ok = !build.attempted || build.succeeded;
            }
            Err(err) => lines.push(format!("异常：{err}")),
        }
    } else {
        lines.push("用法：guiedit.exe --generate --scene <布局.json> --client <客户端目录> [--force] [--log <输出.txt>]".to_owned());
    }
    lines.push(if ok { "GENERATE DONE" } else { "GENERATE FAIL" }.to_owned());
    let _ = write_lines(&log_path, &lines);
    for line in &lines {
        out_line(line);
    }
    if ok {
        0
    } else {
        1
    }
}
