//! egui desktop shell for GuiEdit.
//!
//! Performance choices that matter for 2k-node GameScene dumps:
//! * `.Lib` frames are memory-mapped and decoded on background workers;
//! * the first frame paints immediately (placeholders appear until textures land);
//! * decoded textures are shared by (library, frame) and evicted by an LRU byte budget;
//! * the control tree is flattened once and virtualised with `show_rows`;
//! * painting is viewport-clipped and never composes a full-scene bitmap per frame.

use crate::builder;
use crate::edit::{self, Field};
use crate::library::{self, Frame, LibFile, LibStore};
use crate::model::{load_document, save_document_atomic, NodeId, UiDocument, UiNode};
use crate::names;
use crate::publish;
use crate::render::{self, Counters};
use crate::sync;
use eframe::egui::{
    self, Align, Align2, Color32, ColorImage, CursorIcon, FontId, Id, Key, Layout, PointerButton,
    Pos2, Rect, RichText, Sense, Stroke, TextureHandle, TextureOptions, Ui,
};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const ZOOMS: [f32; 5] = [0.5, 0.75, 1.0, 1.5, 2.0];
const ZOOM_LABELS: [&str; 5] = ["50%", "75%", "100%", "150%", "200%"];
const THUMB_PAGE: i32 = 120;
const THUMB_SIZE: u32 = 72;
const PREVIEW_W: u32 = 120;
const PREVIEW_H: u32 = 84;
const TEXTURE_BUDGET: usize = 384 * 1024 * 1024;
const ROW_HEIGHT: f32 = 22.0;
const BG_DEEP: Color32 = Color32::from_rgb(24, 26, 31);
const BG_PANEL: Color32 = Color32::from_rgb(34, 37, 44);
const BG_CANVAS: Color32 = Color32::from_rgb(32, 32, 34);
const ACCENT: Color32 = Color32::from_rgb(79, 140, 255);
const TEXT: Color32 = Color32::from_rgb(228, 232, 240);
const TEXT_MUTED: Color32 = Color32::from_rgb(148, 158, 175);
const WARNING: Color32 = Color32::from_rgb(255, 184, 64);
const DANGER: Color32 = Color32::from_rgb(248, 113, 113);

fn pretty_path(path: PathBuf) -> PathBuf {
    let s = path.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) => PathBuf::from(rest),
        None => path,
    }
}

fn base_name_of(file: &str) -> String {
    let name = Path::new(file)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem = Path::new(&name)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    match stem.find('@') {
        Some(at) if at > 0 => stem[..at].to_owned(),
        _ => stem,
    }
}

fn scene_order(file: &str) -> u8 {
    match base_name_of(file).to_lowercase().as_str() {
        "loginscene" => 0,
        "selectscene" => 1,
        "gamescene" => 2,
        _ => 10,
    }
}

fn is_hidden_scene_file(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.ends_with(".orig.json")
        || lower.ends_with(".applied.json")
        || lower.ends_with(".edited.bak.json")
}

fn scan_scene_files(dump_dir: &Path) -> Vec<String> {
    let Ok(read) = fs::read_dir(dump_dir) else {
        return Vec::new();
    };
    let mut files: Vec<String> = read
        .flatten()
        .filter(|e| e.path().is_file())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            (name.to_lowercase().ends_with(".json") && !is_hidden_scene_file(&name)).then_some(name)
        })
        .collect();
    files.sort_by(|a, b| {
        (
            scene_order(a),
            base_name_of(a).to_lowercase(),
            a.to_lowercase(),
        )
            .cmp(&(
                scene_order(b),
                base_name_of(b).to_lowercase(),
                b.to_lowercase(),
            ))
    });
    files
}

fn preferred_scene_name(dump_dir: &Path, base: &str) -> Option<String> {
    let lower_base = format!("{}@", base.to_lowercase());
    let mut newest: Option<(std::time::SystemTime, String)> = None;
    if let Ok(read) = fs::read_dir(dump_dir) {
        for entry in read.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let lower = name.to_lowercase();
            if !lower.starts_with(&lower_base)
                || !lower.ends_with(".json")
                || is_hidden_scene_file(&name)
            {
                continue;
            }
            let time = entry.metadata().ok().and_then(|m| m.modified().ok());
            if let Some(time) = time {
                if newest.as_ref().is_none_or(|(t, _)| time > *t) {
                    newest = Some((time, name));
                }
            }
        }
    }
    if let Some((_, name)) = newest {
        return Some(name);
    }
    let legacy = format!("{base}.json");
    if dump_dir.join(&legacy).is_file() {
        return Some(legacy);
    }
    scan_scene_files(dump_dir).into_iter().next()
}

fn missing_scene_names(dump_dir: &Path) -> Vec<&'static str> {
    if !dump_dir.is_dir() {
        return Vec::new();
    }
    let mut missing = Vec::new();
    for (scene, label) in [
        ("LoginScene", "登录界面"),
        ("SelectScene", "选人界面"),
        ("GameScene", "主界面"),
    ] {
        let prefix = format!("{}@", scene.to_lowercase());
        let found = fs::read_dir(dump_dir)
            .map(|read| {
                read.flatten().any(|e| {
                    let name = e.file_name().to_string_lossy().into_owned();
                    name.to_lowercase().starts_with(&prefix)
                        && name.to_lowercase().ends_with(".json")
                        && !is_hidden_scene_file(&name)
                })
            })
            .unwrap_or(false);
        if !found {
            missing.push(label);
        }
    }
    missing
}

fn guess_client_root() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(
                dir.join("..")
                    .join("..")
                    .join("..")
                    .join("Crystal")
                    .join("Build")
                    .join("Client")
                    .join("Debug"),
            );
            candidates.push(
                dir.join("..")
                    .join("..")
                    .join("Crystal")
                    .join("Build")
                    .join("Client")
                    .join("Debug"),
            );
            candidates.push(
                dir.join("..")
                    .join("Crystal")
                    .join("Build")
                    .join("Client")
                    .join("Debug"),
            );
            candidates.push(
                dir.join("..")
                    .join("..")
                    .join("..")
                    .join("Crystal")
                    .join("Build")
                    .join("ClientData"),
            );
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(
            cwd.join("..")
                .join("Crystal")
                .join("Build")
                .join("Client")
                .join("Debug"),
        );
        candidates.push(
            cwd.join("..")
                .join("Crystal")
                .join("Build")
                .join("ClientData"),
        );
    }
    for cand in candidates {
        if cand.join("Data").is_dir() {
            return fs::canonicalize(&cand).ok().map(pretty_path).or(Some(cand));
        }
    }
    None
}

// ───────────────────────────── background loader ─────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LoadMode {
    Full,
    Thumb,
    Preview,
}

struct LoadJob {
    generation: u64,
    tag: u64,
    mode: LoadMode,
    lib: Arc<LibFile>,
    index: i32,
}

struct LoadDone {
    generation: u64,
    tag: u64,
    mode: LoadMode,
    lib_key: String,
    index: i32,
    image: Option<ColorImage>,
}

fn fit_image(frame: &Frame, max_w: u32, max_h: u32, allow_upscale: bool) -> ColorImage {
    let fw = frame.width.max(1);
    let fh = frame.height.max(1);
    let mut scale = (max_w as f32 / fw as f32).min(max_h as f32 / fh as f32);
    if !allow_upscale {
        scale = scale.min(1.0);
    }
    let dw = ((fw as f32 * scale).round() as u32).max(1).min(max_w);
    let dh = ((fh as f32 * scale).round() as u32).max(1).min(max_h);
    let (canvas_w, canvas_h) = if allow_upscale {
        (max_w, max_h)
    } else {
        (dw, dh)
    };
    let off_x = (canvas_w - dw) / 2;
    let off_y = (canvas_h - dh) / 2;
    let mut pixels = vec![0u8; (canvas_w * canvas_h * 4) as usize];
    for px in pixels.chunks_exact_mut(4) {
        px.copy_from_slice(&[50, 50, 54, 255]);
    }
    for dy in 0..dh {
        let sy = ((dy as f32 + 0.5) * fh as f32 / dh as f32) as u32;
        let sy = sy.min(fh - 1);
        for dx in 0..dw {
            let sx = ((dx as f32 + 0.5) * fw as f32 / dw as f32) as u32;
            let sx = sx.min(fw - 1);
            let sidx = ((sy * fw + sx) * 4) as usize;
            let didx = (((dy + off_y) * canvas_w + dx + off_x) * 4) as usize;
            if sidx + 4 <= frame.pixels.len() && didx + 4 <= pixels.len() {
                pixels[didx..didx + 4].copy_from_slice(&frame.pixels[sidx..sidx + 4]);
            }
        }
    }
    ColorImage::from_rgba_unmultiplied([canvas_w as usize, canvas_h as usize], &pixels)
}

fn process_job(job: LoadJob) -> LoadDone {
    let lib_key = job.lib.key().to_owned();
    let image = job.lib.decode(job.index).map(|frame| match job.mode {
        LoadMode::Full => ColorImage::from_rgba_unmultiplied(
            [frame.width as usize, frame.height as usize],
            &frame.pixels,
        ),
        LoadMode::Thumb => fit_image(&frame, THUMB_SIZE, THUMB_SIZE, true),
        LoadMode::Preview => fit_image(&frame, PREVIEW_W, PREVIEW_H, false),
    });
    LoadDone {
        generation: job.generation,
        tag: job.tag,
        mode: job.mode,
        lib_key,
        index: job.index,
        image,
    }
}

struct DecodeLoader {
    tx_job: Option<Sender<LoadJob>>,
    rx_done: Receiver<LoadDone>,
    threads: Vec<JoinHandle<()>>,
}

impl DecodeLoader {
    fn new() -> Self {
        let workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .clamp(2, 8);
        let (tx_job, rx_job) = mpsc::channel::<LoadJob>();
        let (tx_done, rx_done) = mpsc::channel::<LoadDone>();
        let shared = Arc::new(Mutex::new(rx_job));
        let mut threads = Vec::with_capacity(workers);
        for idx in 0..workers {
            let shared = Arc::clone(&shared);
            let tx_done = tx_done.clone();
            threads.push(
                std::thread::Builder::new()
                    .name(format!("guiedit-decode-{idx}"))
                    .spawn(move || loop {
                        let job = {
                            let Ok(rx) = shared.lock() else {
                                break;
                            };
                            rx.recv()
                        };
                        let Ok(job) = job else {
                            break;
                        };
                        let done = process_job(job);
                        if tx_done.send(done).is_err() {
                            break;
                        }
                    })
                    .expect("spawn decode worker"),
            );
        }
        Self {
            tx_job: Some(tx_job),
            rx_done,
            threads,
        }
    }

    fn send(&self, job: LoadJob) {
        if let Some(tx) = &self.tx_job {
            let _ = tx.send(job);
        }
    }
}

impl Drop for DecodeLoader {
    fn drop(&mut self) {
        self.tx_job.take();
        for handle in self.threads.drain(..) {
            let _ = handle.join();
        }
    }
}

// ───────────────────────────── texture cache ─────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct TexKey {
    lib: String,
    index: i32,
}

struct TexEntry {
    handle: TextureHandle,
    last_used: u64,
    bytes: usize,
}

struct TextureCache {
    entries: HashMap<TexKey, TexEntry>,
    requested: HashSet<TexKey>,
    total_bytes: usize,
    now: u64,
    next_name: u64,
}

impl TextureCache {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
            requested: HashSet::new(),
            total_bytes: 0,
            now: 0,
            next_name: 0,
        }
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.requested.clear();
        self.total_bytes = 0;
    }

    fn insert(&mut self, key: TexKey, handle: TextureHandle, bytes: usize) {
        if let Some(old) = self.entries.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
        }
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        self.entries.insert(
            key,
            TexEntry {
                handle,
                last_used: self.now,
                bytes,
            },
        );
    }

    /// Drop least-recently used textures until the byte budget is met.  Textures
    /// painted this frame are protected so a single large scene stays complete.
    fn evict(&mut self, budget: usize) {
        if self.total_bytes <= budget && self.entries.len() <= 2048 {
            return;
        }
        let mut candidates: Vec<(u64, TexKey, usize)> = self
            .entries
            .iter()
            .filter(|(_, e)| e.last_used != self.now)
            .map(|(k, e)| (e.last_used, k.clone(), e.bytes))
            .collect();
        candidates.sort_by_key(|(tick, _, _)| *tick);
        for (_, key, bytes) in candidates {
            if self.total_bytes <= budget && self.entries.len() <= 2048 {
                break;
            }
            if self.entries.remove(&key).is_some() {
                self.total_bytes = self.total_bytes.saturating_sub(bytes);
            }
        }
    }
}

// ───────────────────────────── app state ─────────────────────────────

#[derive(Clone)]
struct UndoEntry {
    id: NodeId,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    index: i32,
    visible: bool,
    library: String,
    library_file: String,
}

#[derive(Clone)]
struct TreeRow {
    id: NodeId,
    depth: usize,
    label: String,
    tooltip: String,
    is_hidden: bool,
    has_children: bool,
    collapsed: bool,
}

#[derive(Default)]
struct PropBuffers {
    x: String,
    y: String,
    width: String,
    height: String,
    index: String,
}

enum PropAction {
    None,
    Apply(Field, i32),
    Visible(bool),
    OpenPicker,
}

#[derive(Clone)]
enum PendingAction {
    LoadRoot(String),
    LoadScene(PathBuf),
    ExportLayout,
    CloseApp,
}

#[derive(Clone)]
enum Modal {
    Discard {
        pending: PendingAction,
        text: String,
    },
    ConfirmPublish {
        then_generate: bool,
    },
    Message {
        title: String,
        text: String,
    },
}

struct PickerState {
    open: bool,
    libs: Vec<String>,
    selected_idx: usize,
    index: i32,
    count: i32,
    page: i32,
    lib: Option<Arc<LibFile>>,
    error: Option<String>,
    page_gen: u64,
    thumbs: HashMap<i32, TextureHandle>,
    preview_index: Option<i32>,
    preview_tex: Option<TextureHandle>,
}

impl Default for PickerState {
    fn default() -> Self {
        Self {
            open: false,
            libs: Vec::new(),
            selected_idx: 0,
            index: 0,
            count: 0,
            page: 0,
            lib: None,
            error: None,
            page_gen: 0,
            thumbs: HashMap::new(),
            preview_index: None,
            preview_tex: None,
        }
    }
}

struct DragState {
    id: NodeId,
    start_scene: (f32, f32),
    origin_x: i32,
    origin_y: i32,
    moved: bool,
}

struct GenerateDone {
    ok: bool,
    published: Option<PathBuf>,
    text: String,
}

struct GuiApp {
    client_box: String,
    client_root: String,
    libs: Option<Arc<LibStore>>,
    doc: Option<UiDocument>,
    scene_files: Vec<String>,
    scene_idx: usize,
    preferred_base: String,
    scene_file: String,
    dirty: bool,
    undo: Vec<UndoEntry>,
    selected: NodeId,
    panel_idx: usize,
    isolate: bool,
    show_hidden: bool,
    show_frames: bool,
    show_grid: bool,
    zoom_idx: usize,
    collapsed: HashSet<NodeId>,
    tree_rows: Vec<TreeRow>,
    tree_rows_dirty: bool,
    tree_scroll_selected: bool,
    prop_node: Option<NodeId>,
    prop_bufs: PropBuffers,
    prop_error: Option<String>,
    hover: Option<NodeId>,
    drag: Option<DragState>,
    failed: HashSet<TexKey>,
    textures: TextureCache,
    loader: DecodeLoader,
    load_generation: u64,
    picker: PickerState,
    modal: Option<Modal>,
    status_message: Option<String>,
    missing_scenes: Vec<&'static str>,
    stats: Counters,
    generate_rx: Option<Receiver<GenerateDone>>,
    operation_running: bool,
    current_title: String,
    checker_tex: Option<TextureHandle>,
    auto_fit_pending: bool,
}

impl GuiApp {
    fn new(cc: &eframe::CreationContext<'_>, args: &[String]) -> Self {
        Self::new_with_context(&cc.egui_ctx, args)
    }

    fn new_with_context(ctx: &egui::Context, args: &[String]) -> Self {
        setup_style(ctx);
        let (queued_root, queued_scene, queued_panel, queued_scene_path) = parse_gui_args(args);
        let mut app = Self {
            client_box: String::new(),
            client_root: String::new(),
            libs: None,
            doc: None,
            scene_files: Vec::new(),
            scene_idx: 0,
            preferred_base: "LoginScene".into(),
            scene_file: String::new(),
            dirty: false,
            undo: Vec::new(),
            selected: Vec::new(),
            panel_idx: 0,
            isolate: false,
            show_hidden: true,
            show_frames: false,
            show_grid: false,
            zoom_idx: 2,
            collapsed: HashSet::new(),
            tree_rows: Vec::new(),
            tree_rows_dirty: true,
            tree_scroll_selected: false,
            prop_node: None,
            prop_bufs: PropBuffers::default(),
            prop_error: None,
            hover: None,
            drag: None,
            failed: HashSet::new(),
            textures: TextureCache::new(),
            loader: DecodeLoader::new(),
            load_generation: 0,
            picker: PickerState::default(),
            modal: None,
            status_message: None,
            missing_scenes: Vec::new(),
            stats: Counters::default(),
            generate_rx: None,
            operation_running: false,
            current_title: String::new(),
            checker_tex: None,
            auto_fit_pending: false,
        };
        let root = queued_root
            .or_else(|| {
                queued_scene_path
                    .as_ref()
                    .and_then(|p| infer_root_from_scene(p))
            })
            .or_else(guess_client_root);
        if let Some(root) = root {
            app.client_box = root.to_string_lossy().into_owned();
            app.do_load_root(&root.to_string_lossy(), ctx);
            if let Some(name) = queued_scene {
                if let Some(file) = app
                    .scene_files
                    .iter()
                    .find(|f| f.eq_ignore_ascii_case(&name))
                    .cloned()
                {
                    let path = Path::new(&app.client_root).join("UiDump").join(file);
                    app.do_load_scene(&path, ctx);
                }
            } else if let Some(path) = queued_scene_path {
                app.do_load_scene(&path, ctx);
            }
            if let Some(panel) = queued_panel {
                app.apply_panel_name(&panel);
            }
        } else {
            app.status_message =
                Some("未载入 — 请选择客户端目录（里面应有 Data 与 UiDump 文件夹）".into());
        }
        app
    }
}

fn parse_gui_args(
    args: &[String],
) -> (
    Option<PathBuf>,
    Option<String>,
    Option<String>,
    Option<PathBuf>,
) {
    let mut root = None;
    let mut scene = None;
    let mut panel = None;
    let mut scene_path = None;
    if let Some(first) = args.first() {
        let p = Path::new(first);
        if p.is_dir() {
            root = Some(p.to_path_buf());
            if let Some(name) = args.get(1) {
                let cand = p.join("UiDump").join(name);
                if cand.is_file() {
                    scene_path = Some(cand);
                } else {
                    let direct = p
                        .join("UiDump")
                        .join(if name.to_lowercase().ends_with(".json") {
                            name.clone()
                        } else {
                            format!("{name}.json")
                        });
                    if direct.is_file() {
                        scene_path = Some(direct);
                    } else {
                        scene = Some(name.clone());
                    }
                }
            }
            panel = args.get(2).cloned();
        } else if p.is_file() && first.to_lowercase().ends_with(".json") {
            scene_path = Some(p.to_path_buf());
            if let Some(second) = args.get(1) {
                let p2 = Path::new(second);
                if p2.is_dir() {
                    root = Some(p2.to_path_buf());
                    panel = args.get(2).cloned();
                } else {
                    panel = Some(second.clone());
                }
            }
        }
    }
    (root, scene, panel, scene_path)
}

fn infer_root_from_scene(scene: &Path) -> Option<PathBuf> {
    let mut dir = scene.parent()?;
    for _ in 0..8 {
        if dir.join("Data").is_dir() && dir.join("UiDump").is_dir() {
            return Some(dir.to_path_buf());
        }
        dir = dir.parent()?;
    }
    None
}

fn setup_style(ctx: &egui::Context) {
    // Prefer Microsoft YaHei (nicer UI text); fall back to SimHei and the
    // system paths used by common::ui::install_chinese_font.
    for path in [
        "C:/Windows/Fonts/msyh.ttc",
        "C:/Windows/Fonts/simhei.ttf",
        "C:/Windows/Fonts/simsun.ttc",
        "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
    ] {
        let Ok(bytes) = fs::read(path) else {
            continue;
        };
        let mut fonts = egui::FontDefinitions::default();
        fonts
            .font_data
            .insert("cjk".to_owned(), egui::FontData::from_owned(bytes).into());
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            fonts
                .families
                .entry(family)
                .or_default()
                .insert(0, "cjk".to_owned());
        }
        ctx.set_fonts(fonts);
        break;
    }
    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(5.0, 4.0);
    style.spacing.button_padding = egui::vec2(7.0, 3.0);
    style.spacing.interact_size = egui::vec2(22.0, 22.0);
    style.spacing.window_margin = egui::Margin::same(10);
    style
        .text_styles
        .insert(egui::TextStyle::Body, FontId::proportional(12.5));
    style
        .text_styles
        .insert(egui::TextStyle::Button, FontId::proportional(12.5));
    style
        .text_styles
        .insert(egui::TextStyle::Small, FontId::proportional(11.0));
    style
        .text_styles
        .insert(egui::TextStyle::Monospace, FontId::monospace(12.0));
    ctx.set_style(style);
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG_PANEL;
    visuals.window_fill = BG_PANEL;
    visuals.faint_bg_color = Color32::from_rgb(42, 46, 55);
    visuals.extreme_bg_color = BG_DEEP;
    visuals.override_text_color = Some(TEXT);
    visuals.selection.bg_fill = Color32::from_rgb(42, 70, 124);
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.widgets.inactive.bg_fill = Color32::from_rgb(52, 57, 68);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(63, 75, 99);
    visuals.widgets.active.bg_fill = Color32::from_rgb(67, 100, 158);
    visuals.window_corner_radius = egui::CornerRadius::same(6);
    ctx.set_visuals(visuals);
}

pub fn run(args: Vec<String>) -> Result<(), String> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("GuiEdit — Crystal 界面编辑器")
            .with_inner_size([1440.0, 920.0])
            .with_min_inner_size([1080.0, 720.0]),
        persist_window: false,
        ..Default::default()
    };
    eframe::run_native(
        "GuiEdit",
        options,
        Box::new(move |cc| Ok(Box::new(GuiApp::new(cc, &args)))),
    )
    .map_err(|e| format!("启动窗口失败：{e}"))
}

impl GuiApp {
    fn panel_count(&self) -> usize {
        self.doc
            .as_ref()
            .map(|d| d.scene.children.len())
            .unwrap_or(0)
    }

    fn close_picker(&mut self) {
        self.picker.open = false;
        self.picker.page_gen = self.picker.page_gen.wrapping_add(1);
        self.picker.thumbs.clear();
        self.picker.preview_tex = None;
        self.picker.preview_index = None;
        self.picker.lib = None;
    }

    fn do_load_root(&mut self, root_text: &str, ctx: &egui::Context) {
        let given = PathBuf::from(root_text.trim());
        if !given.is_dir() {
            self.status_message = Some(format!("客户端目录不存在：{}", root_text.trim()));
            return;
        }
        let root_path = fs::canonicalize(&given).map(pretty_path).unwrap_or(given);
        let root_text = root_path.to_string_lossy().into_owned();
        let root_changed = !self.client_root.eq_ignore_ascii_case(&root_text);
        if root_changed || self.libs.is_none() {
            self.load_generation = self.load_generation.wrapping_add(1);
            self.textures.clear();
            self.failed.clear();
            self.close_picker();
            self.libs = Some(Arc::new(LibStore::new(&root_path)));
            self.checker_tex = None;
        }
        self.client_root = root_text.clone();
        self.client_box = root_text;
        self.doc = None;
        self.scene_file.clear();
        self.scene_idx = 0;
        self.dirty = false;
        self.undo.clear();
        self.selected.clear();
        self.panel_idx = 0;
        self.isolate = false;
        self.collapsed.clear();
        self.tree_rows.clear();
        self.tree_rows_dirty = true;
        self.prop_node = None;
        self.prop_bufs = PropBuffers::default();
        self.prop_error = None;
        self.drag = None;
        self.hover = None;
        self.stats = Counters::default();
        self.generate_rx = None;
        self.operation_running = false;

        let dump_dir = root_path.join("UiDump");
        self.missing_scenes = missing_scene_names(&dump_dir);
        if !dump_dir.is_dir() {
            self.scene_files.clear();
            self.missing_scenes.clear();
            self.status_message = Some(
                "没有 UiDump 目录——请先点「导出布局」（一次生成登录 / 选人 / 主界面三个场景）"
                    .into(),
            );
            return;
        }
        self.scene_files = scan_scene_files(&dump_dir);
        if self.scene_files.is_empty() {
            self.status_message =
                Some("UiDump 目录下没有可载入的布局 JSON——请先点「导出布局」".into());
            return;
        }
        let base = if self.preferred_base.is_empty() {
            "LoginScene"
        } else {
            self.preferred_base.as_str()
        };
        let pick = preferred_scene_name(&dump_dir, base)
            .or_else(|| self.scene_files.first().cloned())
            .unwrap_or_default();
        self.scene_idx = self
            .scene_files
            .iter()
            .position(|f| f.eq_ignore_ascii_case(&pick))
            .unwrap_or(0);
        let file = self.scene_files[self.scene_idx].clone();
        self.do_load_scene(&dump_dir.join(file), ctx);
    }

    fn apply_panel_name(&mut self, name: &str) {
        let Some(doc) = &self.doc else {
            return;
        };
        let Some(index) = doc
            .scene
            .children
            .iter()
            .position(|c| c.name.eq_ignore_ascii_case(name))
        else {
            return;
        };
        self.panel_idx = index + 1;
        self.selected = vec![index];
        self.isolate = false;
        self.collapsed.clear();
        self.tree_rows_dirty = true;
        self.tree_scroll_selected = true;
        self.refresh_prop_buffers();
        self.recompute_stats();
    }

    fn do_load_scene(&mut self, file: &Path, ctx: &egui::Context) {
        let doc = match load_document(file) {
            Ok(doc) => doc,
            Err(err) => {
                self.status_message = Some(format!("载入失败：{err}"));
                return;
            }
        };
        self.doc = Some(doc);
        self.scene_file = file.to_string_lossy().into_owned();
        let name = file
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.preferred_base = base_name_of(&name);
        if let Some(idx) = self
            .scene_files
            .iter()
            .position(|f| f.eq_ignore_ascii_case(&name))
        {
            self.scene_idx = idx;
        }
        self.dirty = false;
        self.undo.clear();
        self.selected.clear();
        self.panel_idx = 0;
        self.isolate = false;
        self.collapsed.clear();
        self.tree_rows_dirty = true;
        self.tree_rows.clear();
        self.tree_scroll_selected = true;
        self.prop_node = None;
        self.prop_error = None;
        self.hover = None;
        self.drag = None;
        self.status_message = None;
        // The creation context may not yet know the real window size.  Fit
        // once on the first real UI frame instead of guessing here.
        self.auto_fit_pending = true;
        let _ = ctx;
        self.refresh_prop_buffers();
        self.recompute_stats();
    }

    fn auto_fit_zoom(&mut self, ctx: &egui::Context) {
        let Some(doc) = &self.doc else {
            return;
        };
        let sw = doc.scene.width.max(1) as f32;
        let sh = doc.scene.height.max(1) as f32;
        let screen = ctx.input(|i| i.screen_rect());
        let available_w = (screen.width() - 280.0 - 380.0 - 70.0).max(120.0);
        let available_h = (screen.height() - 150.0).max(120.0);
        let fit = (available_w / sw).min(available_h / sh);
        if fit >= 1.0 {
            return;
        }
        let mut pick = 0;
        for (i, zoom) in ZOOMS.iter().enumerate() {
            if *zoom <= fit + 0.001 {
                pick = i;
            }
        }
        self.zoom_idx = pick;
    }

    fn push_undo(&mut self, id: &[usize]) {
        let Some(node) = self.doc.as_ref().and_then(|d| d.node(id)) else {
            return;
        };
        self.undo.push(UndoEntry {
            id: id.to_vec(),
            x: node.x,
            y: node.y,
            width: node.width,
            height: node.height,
            index: node.index,
            visible: node.visible,
            library: node.library.clone(),
            library_file: node.library_file.clone(),
        });
    }

    fn undo(&mut self) {
        let Some(entry) = self.undo.pop() else {
            return;
        };
        let Some(doc) = &mut self.doc else {
            return;
        };
        doc.set_relative(&entry.id, entry.x, entry.y);
        if let Some(node) = doc.node_mut(&entry.id) {
            node.width = entry.width;
            node.height = entry.height;
            node.index = entry.index;
            node.visible = entry.visible;
            node.library = entry.library;
            node.library_file = entry.library_file;
        }
        doc.update_anchors();
        self.selected = entry.id;
        self.dirty = true;
        self.tree_rows_dirty = true;
        self.tree_scroll_selected = true;
        self.status_message = None;
        self.refresh_prop_buffers();
        self.recompute_stats();
    }

    fn save_current(&mut self) -> bool {
        let (Some(doc), scene_file) = (self.doc.as_mut(), self.scene_file.clone()) else {
            return false;
        };
        if scene_file.is_empty() {
            return false;
        }
        let scene_path = PathBuf::from(&scene_file);
        let baseline = publish::baseline_path(&scene_path);
        if !baseline.is_file() {
            if let Err(err) = fs::copy(&scene_path, &baseline) {
                self.status_message = Some(format!("保存失败：创建基线备份失败（{err}）"));
                return false;
            }
        }
        doc.update_anchors();
        match save_document_atomic(doc, &scene_path) {
            Ok(()) => {
                self.dirty = false;
                let base_name = baseline
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                self.status_message = Some(format!(
                    "已保存 {scene_file}（重启客户端生效；基线备份：{base_name}）"
                ));
                true
            }
            Err(err) => {
                self.status_message = Some(format!("保存失败：{err}"));
                false
            }
        }
    }

    fn request_action(&mut self, ctx: &egui::Context, action: PendingAction) {
        if self.modal.is_some() {
            return;
        }
        if self.dirty {
            let text = match action {
                PendingAction::ExportLayout => "当前布局有未保存的改动，重新导出会覆盖 UiDump 里的 json。\n（客户端会先把被覆盖的编辑版备份成 *.edited.bak.json）\n继续吗？（建议先点「保存」）",
                _ => "当前布局有未保存的改动，要保存吗？",
            };
            self.modal = Some(Modal::Discard {
                pending: action,
                text: text.to_owned(),
            });
        } else {
            self.execute_action(ctx, action);
        }
    }

    fn execute_action(&mut self, ctx: &egui::Context, action: PendingAction) {
        match action {
            PendingAction::LoadRoot(root) => self.do_load_root(&root, ctx),
            PendingAction::LoadScene(path) => self.do_load_scene(&path, ctx),
            PendingAction::ExportLayout => self.do_export_layout(ctx),
            PendingAction::CloseApp => {
                self.dirty = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn do_export_layout(&mut self, ctx: &egui::Context) {
        let root = self.client_box.trim().to_owned();
        if root.is_empty() || !Path::new(&root).is_dir() {
            self.status_message = Some("先选一个客户端目录。".into());
            return;
        }
        let root_path = PathBuf::from(&root);
        let mut exe = root_path.join("Client.exe");
        if !exe.is_file() {
            exe = root_path.join("ProjectXClient.exe");
        }
        if !exe.is_file() {
            self.status_message = Some("这个目录下没有 Client.exe / ProjectXClient.exe，无法自动导出。手动跑一次：Client.exe --dump-ui-all".into());
            return;
        }
        self.status_message = Some("正在调用客户端导出界面布局…".into());
        let mut child = match Command::new(&exe)
            .arg("--dump-ui-all")
            .current_dir(&root_path)
            .spawn()
        {
            Ok(child) => child,
            Err(err) => {
                self.status_message = Some(format!("调用客户端失败：{err}"));
                return;
            }
        };
        let started = Instant::now();
        let mut finished = false;
        loop {
            match child.try_wait() {
                Ok(Some(_)) => {
                    finished = true;
                    break;
                }
                Ok(None) => {
                    if started.elapsed() > Duration::from_secs(120) {
                        let _ = child.kill();
                        let _ = child.wait();
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(80));
                }
                Err(_) => break,
            }
        }
        if !finished {
            self.status_message =
                Some("客户端 120 秒没有退出，已强制结束。请检查客户端能否正常启动。".into());
        }
        let dump_dir = root_path.join("UiDump");
        if let Ok(read) = fs::read_dir(&dump_dir) {
            for entry in read.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !name.to_lowercase().ends_with(".orig.json") {
                    continue;
                }
                let stem = &name[..name.len() - ".orig.json".len()];
                let json = dump_dir.join(format!("{stem}.json"));
                let stale = match (fs::metadata(&json), fs::metadata(entry.path())) {
                    (Ok(j), Ok(b)) => match (j.modified(), b.modified()) {
                        (Ok(jm), Ok(bm)) => jm > bm,
                        _ => false,
                    },
                    _ => true,
                };
                if stale {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
        self.do_load_root(&root, ctx);
    }

    fn do_publish(&mut self) {
        let scene_file = PathBuf::from(&self.scene_file);
        let client_root = PathBuf::from(&self.client_root);
        match publish::publish(&scene_file, &client_root) {
            Ok(_) => {
                self.status_message = Some(format!(
                    "已发布到 {}（重启客户端生效）",
                    client_root.join("Data").join("UI").display()
                ));
            }
            Err(err) => {
                self.status_message = Some(format!("发布失败：{err}"));
                self.modal = Some(Modal::Message {
                    title: "发布失败".into(),
                    text: err,
                });
            }
        }
    }

    fn do_sync(&mut self) {
        let Some(doc) = &self.doc else {
            return;
        };
        let scene_file = PathBuf::from(&self.scene_file);
        let result = sync::sync(&scene_file, doc);
        let mut text = format!(
            "找到其它分辨率布局 {} 个，更新 {} 个，共 {} 个控件\n\n",
            result.targets, result.files_updated, result.nodes_changed
        );
        for note in &result.notes {
            text.push_str(&format!("· {note}\n"));
        }
        self.status_message = Some(if result.has_changes() {
            format!(
                "已同步到其它分辨率：{} 个文件 / {} 个控件",
                result.files_updated, result.nodes_changed
            )
        } else {
            "没有需要同步的改动".into()
        });
        self.modal = Some(Modal::Message {
            title: "同步到其它分辨率".into(),
            text,
        });
    }

    fn start_generate(&mut self) {
        if self.operation_running {
            return;
        }
        let scene = self.scene_file.clone();
        let client = self.client_root.clone();
        let (tx, rx) = mpsc::channel();
        self.operation_running = true;
        self.status_message = Some("正在生成客户端（发布布局 + 检查是否需要编译）…".into());
        self.generate_rx = Some(rx);
        std::thread::spawn(move || {
            let done = match publish::publish(Path::new(&scene), Path::new(&client)) {
                Ok(published) => {
                    let build = builder::build(Path::new(&client), false);
                    let status = if build.attempted {
                        if build.succeeded {
                            "成功 — 已重新编译"
                        } else {
                            "失败"
                        }
                    } else {
                        "跳过"
                    };
                    let mut text = format!(
                        "布局已发布到：\n  {}\n\n{status}：{}",
                        published.display(),
                        build.message
                    );
                    if build.attempted && !build.succeeded && !build.output.is_empty() {
                        text.push_str("\n\n--- 编译输出（尾部）---\n");
                        let chars: Vec<char> = build.output.chars().collect();
                        let tail: String =
                            chars[chars.len().saturating_sub(2000)..].iter().collect();
                        text.push_str(tail.trim());
                    }
                    let ok = !build.attempted || build.succeeded;
                    if ok {
                        text.push_str(
                            "\n\n直接启动客户端即可看到效果（覆盖层在场景首绘时读一次）。",
                        );
                    }
                    GenerateDone {
                        ok,
                        published: Some(published),
                        text,
                    }
                }
                Err(err) => GenerateDone {
                    ok: false,
                    published: None,
                    text: format!("发布失败：{err}"),
                },
            };
            let _ = tx.send(done);
        });
    }

    fn poll_generate(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.generate_rx else {
            return;
        };
        match rx.try_recv() {
            Ok(done) => {
                self.generate_rx = None;
                self.operation_running = false;
                self.status_message = Some(if done.ok {
                    format!(
                        "已生成客户端：{}（布局已发布{}{}）",
                        Path::new(&self.client_root)
                            .file_name()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                        if done.ok { "；" } else { "" },
                        if done.text.contains("已重新编译") {
                            "并已编译"
                        } else if done.text.contains("源码没有变化") {
                            "，源码无变化无需编译"
                        } else {
                            "，未编译"
                        }
                    )
                } else {
                    "生成失败".into()
                });
                if done.published.is_some() || done.ok {
                    self.recompute_stats();
                }
                let title = if done.ok {
                    "生成客户端"
                } else {
                    "生成失败"
                };
                self.modal = Some(Modal::Message {
                    title: title.into(),
                    text: done.text,
                });
                ctx.request_repaint();
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.generate_rx = None;
                self.operation_running = false;
                self.status_message = Some("生成客户端线程已退出".into());
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }

    fn poll_loader(&mut self, ctx: &egui::Context) {
        let mut full_changed = false;
        let mut picker_changed = false;
        while let Ok(done) = self.loader.rx_done.try_recv() {
            if done.generation != self.load_generation
                || !self.picker.open && done.mode != LoadMode::Full
            {
                continue;
            }
            match done.mode {
                LoadMode::Full => {
                    let key = TexKey {
                        lib: done.lib_key,
                        index: done.index,
                    };
                    self.textures.requested.remove(&key);
                    if let Some(image) = done.image {
                        let bytes = image.size[0] * image.size[1] * 4;
                        let name_no = self.textures.next_name;
                        self.textures.next_name += 1;
                        let handle = ctx.load_texture(
                            format!("guiedit_img_{name_no}"),
                            image,
                            TextureOptions::NEAREST,
                        );
                        self.textures.insert(key.clone(), handle, bytes);
                        self.failed.remove(&key);
                    } else {
                        self.failed.insert(key);
                    }
                    full_changed = true;
                }
                LoadMode::Thumb => {
                    if done.tag == self.picker.page_gen {
                        if let Some(image) = done.image {
                            let name_no = self.textures.next_name;
                            self.textures.next_name += 1;
                            let handle = ctx.load_texture(
                                format!("guiedit_thumb_{name_no}"),
                                image,
                                TextureOptions::NEAREST,
                            );
                            self.picker.thumbs.insert(done.index, handle);
                            picker_changed = true;
                        }
                    }
                }
                LoadMode::Preview => {
                    if done.tag == self.picker.page_gen
                        && self.picker.preview_index == Some(done.index)
                    {
                        self.picker.preview_tex = done.image.map(|image| {
                            let name_no = self.textures.next_name;
                            self.textures.next_name += 1;
                            ctx.load_texture(
                                format!("guiedit_preview_{name_no}"),
                                image,
                                TextureOptions::NEAREST,
                            )
                        });
                        picker_changed = true;
                    }
                }
            }
        }
        if full_changed {
            self.recompute_stats();
        }
        if picker_changed {
            ctx.request_repaint();
        }
    }

    fn refresh_prop_buffers(&mut self) {
        let values = self
            .doc
            .as_ref()
            .and_then(|d| d.node(&self.selected))
            .map(|n| {
                (
                    n.x.to_string(),
                    n.y.to_string(),
                    n.width.to_string(),
                    n.height.to_string(),
                    n.index.to_string(),
                )
            });
        match values {
            Some((x, y, width, height, index)) => {
                self.prop_node = Some(self.selected.clone());
                self.prop_bufs = PropBuffers {
                    x,
                    y,
                    width,
                    height,
                    index,
                };
                self.prop_error = None;
            }
            None => {
                self.prop_node = None;
                self.prop_bufs = PropBuffers::default();
                self.prop_error = None;
            }
        }
    }

    fn ensure_prop_buffers(&mut self) {
        if self.prop_node.as_ref() != Some(&self.selected) {
            self.refresh_prop_buffers();
        }
    }

    fn select_node(&mut self, id: NodeId, from_canvas: bool) {
        if self.doc.as_ref().and_then(|d| d.node(&id)).is_none() {
            return;
        }
        self.selected = id.clone();
        let mut changed = false;
        for len in 0..id.len() {
            let prefix = id[..len].to_vec();
            if self.collapsed.remove(&prefix) {
                changed = true;
            }
        }
        if changed {
            self.tree_rows_dirty = true;
        }
        if from_canvas {
            self.tree_scroll_selected = true;
        }
        self.hover = None;
        self.prop_error = None;
        self.refresh_prop_buffers();
        self.recompute_stats();
    }

    fn apply_property(&mut self, id: &[usize], field: Field, value: i32) {
        self.push_undo(id);
        let changed = self
            .doc
            .as_mut()
            .is_some_and(|doc| edit::apply(doc, id, field, value));
        if !changed {
            self.undo.pop();
            self.refresh_prop_buffers();
            return;
        }
        if let Some(doc) = &mut self.doc {
            doc.update_anchors();
        }
        self.dirty = true;
        self.status_message = None;
        self.refresh_prop_buffers();
        self.recompute_stats();
    }

    fn apply_visible(&mut self, id: &[usize], visible: bool) {
        let Some(node) = self.doc.as_ref().and_then(|d| d.node(id)) else {
            return;
        };
        if node.visible == visible {
            return;
        }
        self.push_undo(id);
        if let Some(doc) = &mut self.doc {
            if let Some(node) = doc.node_mut(id) {
                node.visible = visible;
            }
        }
        self.dirty = true;
        self.tree_rows_dirty = true;
        self.recompute_stats();
        self.status_message = Some(if visible {
            "可见性改为「显示」——Ctrl+S 保存后重启客户端生效".into()
        } else if self.show_hidden {
            "可见性改为「隐藏」——Ctrl+S 保存后重启客户端生效（画布仍会画出来：取消「隐藏控件」可预览真实效果）".into()
        } else {
            "可见性改为「隐藏」——Ctrl+S 保存后重启客户端生效".into()
        });
    }

    fn render_root_id(&self) -> NodeId {
        if self.isolate
            && self
                .doc
                .as_ref()
                .and_then(|d| d.node(&self.selected))
                .is_some()
        {
            return self.selected.clone();
        }
        if self.panel_idx > 0 && self.panel_idx <= self.panel_count() {
            return vec![self.panel_idx - 1];
        }
        Vec::new()
    }

    fn recompute_stats(&mut self) {
        let Some(doc) = &self.doc else {
            self.stats = Counters::default();
            return;
        };
        let root = self.render_root_id();
        let mut counters = Counters {
            nodes: doc.count_nodes(&root),
            ..Counters::default()
        };
        collect_stats(
            doc,
            &root,
            self.show_hidden,
            self.libs.as_deref(),
            &self.failed,
            &mut counters,
        );
        self.stats = counters;
    }

    fn ensure_tree_rows(&mut self) {
        if !self.tree_rows_dirty {
            return;
        }
        let Some(doc) = &self.doc else {
            self.tree_rows.clear();
            self.tree_rows_dirty = false;
            return;
        };
        let root = if self.panel_idx > 0 && self.panel_idx <= self.panel_count() {
            vec![self.panel_idx - 1]
        } else {
            Vec::new()
        };
        let mut rows = Vec::new();
        flatten_tree(doc, &root, 0, &self.collapsed, &mut rows);
        self.tree_rows = rows;
        self.tree_rows_dirty = false;
    }
}

fn collect_stats(
    doc: &UiDocument,
    id: &[usize],
    show_hidden: bool,
    store: Option<&LibStore>,
    failed: &HashSet<TexKey>,
    out: &mut Counters,
) {
    let Some(node) = doc.node(id) else {
        return;
    };
    if !node.visible && !show_hidden {
        return;
    }
    if node.index >= 0 && (!node.library.is_empty() || !node.library_file.is_empty()) {
        out.images += 1;
        match store.and_then(|s| s.get(&node.library_file, &node.library)) {
            None => out.missing += 1,
            Some(lib) => {
                if lib.size(node.index).is_none() {
                    out.missing += 1;
                } else {
                    let key = TexKey {
                        lib: lib.key().to_owned(),
                        index: node.index,
                    };
                    if failed.contains(&key) {
                        out.missing += 1;
                    }
                }
            }
        }
    }
    if !node.text.is_empty() && !node.font.is_empty() {
        out.texts += 1;
    }
    for i in 0..node.children.len() {
        let mut child = id.to_vec();
        child.push(i);
        collect_stats(doc, &child, show_hidden, store, failed, out);
    }
}

fn flatten_tree(
    doc: &UiDocument,
    id: &[usize],
    depth: usize,
    collapsed: &HashSet<NodeId>,
    rows: &mut Vec<TreeRow>,
) {
    let Some(node) = doc.node(id) else {
        return;
    };
    let control = names::control_name(node);
    let type_name = names::type_name(&node.kind);
    let label = if control == type_name {
        control
    } else {
        format!("{control}   [{type_name}]")
    };
    let is_collapsed = collapsed.contains(id);
    rows.push(TreeRow {
        id: id.to_vec(),
        depth,
        label,
        tooltip: names::describe(node),
        is_hidden: !node.visible,
        has_children: !node.children.is_empty(),
        collapsed: is_collapsed,
    });
    if !is_collapsed {
        for i in 0..node.children.len() {
            let mut child = id.to_vec();
            child.push(i);
            flatten_tree(doc, &child, depth + 1, collapsed, rows);
        }
    }
}

impl GuiApp {
    fn stats_text(&self) -> String {
        let Some(doc) = &self.doc else {
            return "未载入".into();
        };
        let mut text = format!(
            "场景 {} · 分辨率 {}×{} · 控件 {} · 图片 {} · 缺图 {} · 文本 {}",
            names::type_name(&doc.scene.kind),
            doc.client.screen_width,
            doc.client.screen_height,
            self.stats.nodes,
            self.stats.images,
            self.stats.missing,
            self.stats.texts
        );
        if doc.client.resolution != 1024 {
            text.push_str(" · ⚠ 非 1024 分辨率，坐标可能与当前客户端不一致");
        }
        text
    }

    fn can_pick_selected(&self) -> bool {
        self.doc
            .as_ref()
            .and_then(|d| d.node(&self.selected))
            .is_some_and(|n| n.index >= 0 || !n.library.is_empty() || !n.library_file.is_empty())
    }

    fn open_picker(&mut self) {
        let Some(node) = self.doc.as_ref().and_then(|d| d.node(&self.selected)) else {
            return;
        };
        if node.index < 0 && node.library.is_empty() && node.library_file.is_empty() {
            self.status_message = Some("这个控件不是图片控件（没有图库/帧号），不能换图。".into());
            return;
        }
        let Some(libs) = &self.libs else {
            return;
        };
        let lib_files = library::enumerate_libraries(libs.client_root());
        let want_file = node.library_file.to_lowercase();
        let want_name = node.library.to_lowercase();
        let mut select = if want_file.is_empty() {
            None
        } else {
            lib_files.iter().position(|f| f.to_lowercase() == want_file)
        };
        if select.is_none() && !want_name.is_empty() {
            select = lib_files.iter().position(|f| {
                Path::new(f)
                    .file_stem()
                    .is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case(&want_name))
            });
        }
        let prev_index = node.index;
        let selected_idx = select.unwrap_or(0);
        self.close_picker();
        self.picker = PickerState {
            open: true,
            libs: lib_files,
            selected_idx,
            index: prev_index.max(0),
            ..Default::default()
        };
        if self.picker.libs.is_empty() {
            self.picker.error = Some("没有找到 .Lib".into());
            return;
        }
        self.picker_load_library(selected_idx, Some(prev_index));
    }

    fn picker_load_library(&mut self, idx: usize, preferred_index: Option<i32>) {
        let Some(relative) = self.picker.libs.get(idx).cloned() else {
            return;
        };
        self.picker.selected_idx = idx;
        self.picker.page = 0;
        self.picker.preview_index = None;
        self.picker.preview_tex = None;
        let stem = Path::new(&relative)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let lib = self.libs.as_ref().and_then(|s| s.get(&relative, &stem));
        self.picker.lib = lib.clone();
        match lib {
            Some(lib) if !lib.is_empty() => {
                self.picker.count = lib.len() as i32;
                let wanted = preferred_index.filter(|p| *p >= 0).unwrap_or(0);
                self.picker.index = wanted.min(self.picker.count - 1);
                self.picker.page = self.picker.index / THUMB_PAGE;
                self.picker.error = None;
                self.picker_refresh_page();
                self.picker_request_preview();
            }
            Some(_) => {
                self.picker.count = 0;
                self.picker.index = -1;
                self.picker.error = Some("空图库".into());
                self.picker.thumbs.clear();
                self.picker.page_gen = self.picker.page_gen.wrapping_add(1);
            }
            None => {
                self.picker.count = 0;
                self.picker.index = -1;
                self.picker.error = Some("打不开这个图库".into());
                self.picker.thumbs.clear();
                self.picker.page_gen = self.picker.page_gen.wrapping_add(1);
            }
        }
    }

    fn picker_refresh_page(&mut self) {
        let Some(lib) = self.picker.lib.clone() else {
            return;
        };
        self.picker.page_gen = self.picker.page_gen.wrapping_add(1);
        self.picker.thumbs.clear();
        let count = lib.len() as i32;
        if count <= 0 {
            return;
        }
        let pages = (count + THUMB_PAGE - 1) / THUMB_PAGE;
        self.picker.page = self.picker.page.clamp(0, pages - 1);
        let start = self.picker.page * THUMB_PAGE;
        let end = (start + THUMB_PAGE).min(count);
        let tag = self.picker.page_gen;
        for index in start..end {
            self.loader.send(LoadJob {
                generation: self.load_generation,
                tag,
                mode: LoadMode::Thumb,
                lib: Arc::clone(&lib),
                index,
            });
        }
    }

    fn picker_request_preview(&mut self) {
        let Some(lib) = self.picker.lib.clone() else {
            return;
        };
        let index = self.picker.index;
        if index < 0 || index >= self.picker.count {
            return;
        }
        if self.picker.preview_index == Some(index) && self.picker.preview_tex.is_some() {
            return;
        }
        self.picker.preview_index = Some(index);
        self.picker.preview_tex = None;
        self.loader.send(LoadJob {
            generation: self.load_generation,
            tag: self.picker.page_gen,
            mode: LoadMode::Preview,
            lib,
            index,
        });
    }

    fn picker_confirm(&mut self) {
        let id = self.selected.clone();
        if self.doc.as_ref().and_then(|d| d.node(&id)).is_none() {
            return;
        }
        let Some(lib) = self.picker.lib.clone() else {
            return;
        };
        let Some(relative) = self.picker.libs.get(self.picker.selected_idx).cloned() else {
            return;
        };
        let index = self.picker.index;
        if index < 0 || index >= lib.len() as i32 {
            return;
        }
        let lib_name = Path::new(&relative)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.push_undo(&id);
        if let Some(doc) = &mut self.doc {
            if let Some(node) = doc.node_mut(&id) {
                node.index = index;
                node.library_file = relative;
                node.library = lib_name;
                if node.width > 0 {
                    if let Some((w, h)) = lib.size(index) {
                        if w >= 2 && h >= 2 {
                            node.width = w;
                            node.height = h;
                        }
                    }
                }
            }
            doc.update_anchors();
        }
        self.dirty = true;
        self.status_message = None;
        self.refresh_prop_buffers();
        self.recompute_stats();
        self.close_picker();
    }
}

fn prop_readonly(ui: &mut Ui, name: &str, value: &str) {
    ui.label(name);
    ui.add(egui::Label::new(value).truncate())
        .on_hover_text(value);
    ui.end_row();
}

fn prop_numeric_row(
    ui: &mut Ui,
    name: &str,
    buf: &mut String,
    model: i32,
    field: Field,
    action: &mut PropAction,
    error: &mut Option<String>,
) {
    ui.label(name);
    let resp = ui.add(
        egui::TextEdit::singleline(buf)
            .desired_width(90.0)
            .font(FontId::proportional(12.5)),
    );
    if resp.has_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
        *buf = model.to_string();
        resp.surrender_focus();
    } else if resp.lost_focus() {
        match buf.trim().parse::<i32>() {
            Ok(value) => *action = PropAction::Apply(field, value),
            Err(_) => {
                *buf = model.to_string();
                *error = Some("请输入整数".into());
            }
        }
    }
    ui.end_row();
}

fn describe_anchor(node: &UiNode) -> String {
    let h = match node.anchor_h.as_str() {
        "end" => "贴右",
        "center" => "水平居中",
        _ => "贴左",
    };
    let v = match node.anchor_v.as_str() {
        "end" => "贴底",
        "center" => "垂直居中",
        _ => "贴顶",
    };
    format!("{h} / {v}（相对父容器，父节点是场景时即屏幕）")
}

impl GuiApp {
    fn show_toolbar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("toolbar")
            .frame(
                egui::Frame::side_top_panel(&ctx.style())
                    .inner_margin(egui::Margin::symmetric(8, 6)),
            )
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label("客户端目录：");
                    ui.add(egui::TextEdit::singleline(&mut self.client_box).desired_width(220.0));
                    if ui.button("浏览…").clicked() {
                        let mut dialog = rfd::FileDialog::new()
                            .set_title("选择客户端目录（里面要有 Data 和 UiDump）");
                        if Path::new(self.client_box.trim()).is_dir() {
                            dialog = dialog.set_directory(self.client_box.trim());
                        }
                        if let Some(folder) = dialog.pick_folder() {
                            let text = folder.to_string_lossy().into_owned();
                            self.client_box = text.clone();
                            self.request_action(ctx, PendingAction::LoadRoot(text));
                        }
                    }
                    if ui.button("载入").clicked() {
                        let root = self.client_box.trim().to_owned();
                        if root.is_empty() {
                            self.status_message = Some("客户端目录不存在：".into());
                        } else {
                            self.request_action(ctx, PendingAction::LoadRoot(root));
                        }
                    }
                    if ui.button("导出布局").clicked() {
                        let root = self.client_box.trim().to_owned();
                        if root.is_empty() || !Path::new(&root).is_dir() {
                            self.status_message = Some("先选一个客户端目录。".into());
                        } else {
                            self.request_action(ctx, PendingAction::ExportLayout);
                        }
                    }
                    ui.separator();
                    ui.label("场景：");
                    let current = self
                        .scene_files
                        .get(self.scene_idx)
                        .cloned()
                        .unwrap_or_else(|| "（无）".into());
                    let mut new_scene: Option<usize> = None;
                    ui.add_enabled_ui(!self.scene_files.is_empty(), |ui| {
                        egui::ComboBox::from_id_salt("scene_box")
                            .width(205.0)
                            .selected_text(current)
                            .show_ui(ui, |ui| {
                                for (i, file) in self.scene_files.iter().enumerate() {
                                    if ui.selectable_label(i == self.scene_idx, file).clicked() {
                                        new_scene = Some(i);
                                    }
                                }
                            });
                    });
                    if let Some(i) = new_scene {
                        if i != self.scene_idx {
                            let file = self.scene_files[i].clone();
                            let path = Path::new(&self.client_root).join("UiDump").join(file);
                            self.request_action(ctx, PendingAction::LoadScene(path));
                        }
                    }
                    ui.separator();
                    let has_doc = self.doc.is_some();
                    let can_undo = !self.undo.is_empty() && has_doc;
                    let can_pick = self.can_pick_selected();
                    if ui.button("保存").clicked() {
                        let _ = self.save_current();
                    }
                    if ui
                        .add_enabled(can_undo, egui::Button::new("撤销"))
                        .clicked()
                    {
                        self.undo();
                    }
                    if ui
                        .add_enabled(can_pick, egui::Button::new("换图…"))
                        .clicked()
                    {
                        self.open_picker();
                    }
                    if ui.add_enabled(has_doc, egui::Button::new("发布")).clicked() {
                        self.toolbar_publish();
                    }
                    if ui
                        .add_enabled(has_doc, egui::Button::new("同步…"))
                        .clicked()
                    {
                        self.toolbar_sync();
                    }
                    if ui
                        .add_enabled(
                            has_doc && !self.operation_running,
                            egui::Button::new("生成客户端"),
                        )
                        .clicked()
                    {
                        self.toolbar_generate();
                    }
                    ui.separator();
                    ui.label("缩放");
                    let mut zoom_idx = self.zoom_idx;
                    egui::ComboBox::from_id_salt("zoom_box")
                        .width(62.0)
                        .selected_text(ZOOM_LABELS[zoom_idx.min(ZOOM_LABELS.len() - 1)])
                        .show_ui(ui, |ui| {
                            for (i, label) in ZOOM_LABELS.iter().enumerate() {
                                ui.selectable_value(&mut zoom_idx, i, *label);
                            }
                        });
                    self.zoom_idx = zoom_idx.min(ZOOM_LABELS.len() - 1);
                    if ui.checkbox(&mut self.show_hidden, "隐藏控件").changed() {
                        self.recompute_stats();
                    }
                    ui.checkbox(&mut self.show_frames, "控件框");
                    ui.checkbox(&mut self.show_grid, "网格");
                });
            });
    }

    fn toolbar_publish(&mut self) {
        if self.dirty && !self.save_current() {
            return;
        }
        if self.doc.is_none() {
            return;
        }
        if !publish::looks_like_client_root(Path::new(&self.client_root)) {
            self.modal = Some(Modal::ConfirmPublish {
                then_generate: false,
            });
        } else {
            self.do_publish();
        }
    }

    fn toolbar_sync(&mut self) {
        if self.dirty && !self.save_current() {
            return;
        }
        if self.doc.is_some() {
            self.do_sync();
        }
    }

    fn toolbar_generate(&mut self) {
        if self.dirty && !self.save_current() {
            return;
        }
        if self.doc.is_none() {
            return;
        }
        if !publish::looks_like_client_root(Path::new(&self.client_root)) {
            self.modal = Some(Modal::ConfirmPublish {
                then_generate: true,
            });
        } else {
            self.start_generate();
        }
    }

    fn show_status_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("status_bar")
            .frame(
                egui::Frame::side_top_panel(&ctx.style())
                    .inner_margin(egui::Margin::symmetric(8, 4)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let left = self
                        .status_message
                        .clone()
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| self.stats_text());
                    ui.add(egui::Label::new(left).truncate())
                        .on_hover_text(self.stats_text());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if !self.missing_scenes.is_empty() {
                            ui.label(
                                RichText::new(format!(
                                    "⚠ 缺少{}布局，点「导出布局」",
                                    self.missing_scenes.join(" / ")
                                ))
                                .size(11.0)
                                .color(DANGER),
                            );
                        }
                        if self.isolate {
                            if let Some(node) =
                                self.doc.as_ref().and_then(|d| d.node(&self.selected))
                            {
                                ui.label(
                                    RichText::new(format!("只显示：{}", names::control_name(node)))
                                        .size(11.0)
                                        .color(WARNING),
                                );
                            }
                        }
                    });
                });
            });
    }

    fn show_tree_panel(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("tree_panel")
            .resizable(true)
            .default_width(280.0)
            .width_range(190.0..=520.0)
            .show(ctx, |ui| {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("控件树").strong());
                    if let Some(doc) = &self.doc {
                        let total = doc.count_nodes(&[]);
                        ui.label(
                            RichText::new(format!("{total} 项"))
                                .size(11.0)
                                .color(TEXT_MUTED),
                        );
                    }
                });
                ui.separator();
                self.ensure_tree_rows();
                if self.tree_rows.is_empty() {
                    ui.add_space(12.0);
                    ui.label(RichText::new("载入布局后在这里选择控件").color(TEXT_MUTED));
                    return;
                }
                let rows = std::mem::take(&mut self.tree_rows);
                let can_show_all = self.isolate;
                let mut click_row: Option<NodeId> = None;
                let mut toggle_row: Option<NodeId> = None;
                let mut context_action: Option<(NodeId, bool)> = None;
                let mut scrolled = false;
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show_rows(ui, ROW_HEIGHT, rows.len(), |ui, range| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for idx in range {
                            let row = &rows[idx];
                            let mut arrow_clicked = false;
                            let mut label_clicked = false;
                            let mut secondary = false;
                            ui.horizontal(|ui| {
                                ui.set_height(ROW_HEIGHT);
                                ui.add_space(row.depth as f32 * 14.0);
                                if row.has_children {
                                    let arrow = if row.collapsed { "▶" } else { "▼" };
                                    let resp = ui.add(
                                        egui::Button::new(RichText::new(arrow).size(9.0))
                                            .frame(false)
                                            .min_size(egui::vec2(14.0, 16.0)),
                                    );
                                    if resp.clicked() {
                                        arrow_clicked = true;
                                    }
                                } else {
                                    ui.add_space(14.0);
                                }
                                let color = if row.is_hidden {
                                    Color32::from_gray(108)
                                } else {
                                    TEXT
                                };
                                let selected = self.selected == row.id;
                                let resp = ui.selectable_label(
                                    selected,
                                    RichText::new(&row.label).size(12.0).color(color),
                                );
                                if resp.clicked() {
                                    label_clicked = true;
                                }
                                if resp.secondary_clicked() {
                                    secondary = true;
                                }
                                let resp = resp.on_hover_text(&row.tooltip);
                                if self.tree_scroll_selected && selected && !scrolled {
                                    resp.scroll_to_me(Some(Align::Center));
                                    scrolled = true;
                                }
                                resp.context_menu(|ui| {
                                    if ui.button("隐藏其他（只显示这个）").clicked() {
                                        context_action = Some((row.id.clone(), true));
                                        ui.close_menu();
                                    }
                                    if ui
                                        .add_enabled(can_show_all, egui::Button::new("显示全部"))
                                        .clicked()
                                    {
                                        context_action = Some((row.id.clone(), false));
                                        ui.close_menu();
                                    }
                                });
                            });
                            if arrow_clicked {
                                toggle_row = Some(row.id.clone());
                            }
                            if label_clicked || secondary {
                                click_row = Some(row.id.clone());
                            }
                        }
                    });
                self.tree_rows = rows;
                if scrolled {
                    self.tree_scroll_selected = false;
                }
                if let Some(id) = toggle_row {
                    if !self.collapsed.remove(&id) {
                        self.collapsed.insert(id);
                    }
                    self.tree_rows_dirty = true;
                }
                if let Some(id) = click_row {
                    self.tree_scroll_selected = false;
                    self.select_node(id, false);
                }
                if let Some((id, isolate)) = context_action {
                    self.select_node(id, false);
                    self.isolate = isolate;
                    self.recompute_stats();
                }
            });
    }

    fn show_props_panel(&mut self, ctx: &egui::Context) {
        egui::SidePanel::right("props_panel")
            .resizable(true)
            .default_width(370.0)
            .width_range(280.0..=620.0)
            .show(ctx, |ui| {
                let id = self.selected.clone();
                if self.doc.as_ref().and_then(|d| d.node(&id)).is_none() {
                    ui.add_space(16.0);
                    ui.label(
                        RichText::new("选择一个控件后，在这里修改坐标、宽高、帧号、可见性、图库。")
                            .color(TEXT_MUTED),
                    );
                    return;
                }
                self.ensure_prop_buffers();
                let mut bufs = std::mem::take(&mut self.prop_bufs);
                let mut error = self.prop_error.take();
                let mut action = PropAction::None;
                let mut open_picker = false;
                let can_pick = self.can_pick_selected();
                let scroll_height = (ui.available_height() - 64.0).max(120.0);
                {
                    let doc_opt = self.doc.as_ref();
                    let libs_opt = self.libs.as_deref();
                    if let (Some(doc), Some(node)) = (doc_opt, doc_opt.and_then(|d| d.node(&id))) {
                        egui::ScrollArea::vertical()
                            .max_height(scroll_height)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                egui::Grid::new("props_grid")
                                    .num_columns(2)
                                    .spacing([8.0, 5.0])
                                    .min_col_width(60.0)
                                    .max_col_width(240.0)
                                    .show(ui, |ui| {
                                        prop_readonly(ui, "路径", &node.path);
                                        if names::is_translated(node) {
                                            prop_readonly(ui, "原名", &node.name);
                                        }
                                        prop_readonly(
                                            ui,
                                            "类型",
                                            &format!(
                                                "{}（{}）",
                                                names::type_name(&node.kind),
                                                node.kind
                                            ),
                                        );
                                        ui.label("可见");
                                        let before = node.visible;
                                        let mut now = before;
                                        egui::ComboBox::from_id_salt("prop_visible")
                                            .selected_text(if now { "显示" } else { "隐藏" })
                                            .show_ui(ui, |ui| {
                                                ui.selectable_value(&mut now, true, "显示");
                                                ui.selectable_value(&mut now, false, "隐藏");
                                            });
                                        if now != before {
                                            action = PropAction::Visible(now);
                                        }
                                        ui.end_row();
                                        let parent_name = if id.len() <= 1 {
                                            "（场景根）".to_owned()
                                        } else {
                                            doc.parent(&id)
                                                .map(names::control_name)
                                                .unwrap_or_else(|| "（场景根）".into())
                                        };
                                        prop_readonly(ui, "父节点", &parent_name);
                                        prop_numeric_row(
                                            ui,
                                            "位置 X",
                                            &mut bufs.x,
                                            node.x,
                                            Field::X,
                                            &mut action,
                                            &mut error,
                                        );
                                        prop_numeric_row(
                                            ui,
                                            "位置 Y",
                                            &mut bufs.y,
                                            node.y,
                                            Field::Y,
                                            &mut action,
                                            &mut error,
                                        );
                                        prop_readonly(
                                            ui,
                                            "绝对坐标",
                                            &format!("{}, {}", node.abs_x, node.abs_y),
                                        );
                                        prop_numeric_row(
                                            ui,
                                            "宽",
                                            &mut bufs.width,
                                            node.width,
                                            Field::Width,
                                            &mut action,
                                            &mut error,
                                        );
                                        prop_numeric_row(
                                            ui,
                                            "高",
                                            &mut bufs.height,
                                            node.height,
                                            Field::Height,
                                            &mut action,
                                            &mut error,
                                        );

                                        ui.label("图库");
                                        let lib_text = if node.library.is_empty() {
                                            "（无，点击换图）".to_owned()
                                        } else {
                                            node.library.clone()
                                        };
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new(lib_text)
                                                        .color(Color32::from_rgb(130, 185, 255)),
                                                )
                                                .frame(false),
                                            )
                                            .on_hover_text("点击打开换图（图库 + 帧号一起改）")
                                            .clicked()
                                        {
                                            action = PropAction::OpenPicker;
                                        }
                                        ui.end_row();
                                        ui.label("图库文件");
                                        let file_text = if node.library_file.is_empty() {
                                            "（无，点击换图）".to_owned()
                                        } else {
                                            node.library_file.clone()
                                        };
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new(file_text)
                                                        .color(Color32::from_rgb(130, 185, 255)),
                                                )
                                                .frame(false),
                                            )
                                            .on_hover_text("点击打开换图")
                                            .clicked()
                                        {
                                            action = PropAction::OpenPicker;
                                        }
                                        ui.end_row();
                                        prop_numeric_row(
                                            ui,
                                            "帧号",
                                            &mut bufs.index,
                                            node.index,
                                            Field::Index,
                                            &mut action,
                                            &mut error,
                                        );
                                        prop_readonly(ui, "锚点", &describe_anchor(node));
                                        if node.hover_index >= 0 {
                                            prop_readonly(
                                                ui,
                                                "悬停帧",
                                                &node.hover_index.to_string(),
                                            );
                                        }
                                        if node.pressed_index >= 0 {
                                            prop_readonly(
                                                ui,
                                                "按下帧",
                                                &node.pressed_index.to_string(),
                                            );
                                        }
                                        if node.disabled_index >= 0 {
                                            prop_readonly(
                                                ui,
                                                "禁用帧",
                                                &node.disabled_index.to_string(),
                                            );
                                        }
                                        if node.animation_count > 0 {
                                            let state =
                                                if node.animated { "运行中" } else { "静止" };
                                            let loop_text =
                                                if node.r#loop { "循环" } else { "单次" };
                                            prop_readonly(
                                                ui,
                                                "动画",
                                                &format!(
                                                    "{} 帧 / {} ms / {loop_text}（{state}）",
                                                    node.animation_count, node.animation_delay
                                                ),
                                            );
                                        }
                                        if !node.text.is_empty() {
                                            prop_readonly(ui, "文本", &node.text);
                                        }
                                        if !node.font.is_empty() {
                                            prop_readonly(ui, "字体", &node.font);
                                        }
                                        if node.is_text_box {
                                            prop_readonly(
                                                ui,
                                                "输入框",
                                                "是（客户端用真实 WinForms TextBox 覆盖绘制）",
                                            );
                                        }
                                        if !node.fore_colour.is_empty() {
                                            prop_readonly(ui, "前景色", &node.fore_colour);
                                        }
                                        if !node.back_colour.is_empty() {
                                            prop_readonly(ui, "背景色", &node.back_colour);
                                        }
                                        if node.border {
                                            prop_readonly(ui, "边框", &node.border_colour);
                                        }
                                        if node.modal {
                                            prop_readonly(ui, "模态", "是");
                                        }
                                        if node.not_control {
                                            prop_readonly(
                                                ui,
                                                "不参与交互",
                                                "是（MirButton 自带的文字子标签等）",
                                            );
                                        }
                                        let lib = libs_opt
                                            .and_then(|s| s.get(&node.library_file, &node.library));
                                        if let Some(lib) = lib {
                                            prop_readonly(
                                                ui,
                                                "图库信息",
                                                &format!(
                                                    "{} 帧 · 版本 {}",
                                                    lib.len(),
                                                    lib.version()
                                                ),
                                            );
                                        } else if node.index >= 0 {
                                            let missing = if node.library_file.is_empty() {
                                                format!("{}.Lib", node.library)
                                            } else {
                                                node.library_file.clone()
                                            };
                                            prop_readonly(
                                                ui,
                                                "图库信息",
                                                &format!("找不到 {missing}"),
                                            );
                                        }
                                    });
                            });
                    }
                }
                self.prop_bufs = bufs;
                self.prop_error = error;
                if let Some(err) = &self.prop_error {
                    ui.colored_label(DANGER, err);
                }
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(can_pick, egui::Button::new("换图…"))
                        .clicked()
                    {
                        open_picker = true;
                    }
                    ui.label(
                        RichText::new("蓝/点击图库=换图；坐标/宽高/帧号回车生效")
                            .size(10.0)
                            .color(TEXT_MUTED),
                    );
                });
                if open_picker || matches!(action, PropAction::OpenPicker) {
                    self.open_picker();
                } else {
                    match action {
                        PropAction::Apply(field, value) => self.apply_property(&id, field, value),
                        PropAction::Visible(visible) => self.apply_visible(&id, visible),
                        PropAction::None | PropAction::OpenPicker => {}
                    }
                }
            });
    }

    fn ensure_checker_texture(&mut self, ctx: &egui::Context) -> egui::TextureId {
        if let Some(tex) = &self.checker_tex {
            return tex.id();
        }
        let mut pixels = vec![0u8; 64 * 64 * 4];
        for y in 0..64 {
            for x in 0..64 {
                let odd = ((x / 16) + (y / 16)) % 2 == 1;
                let c = if odd {
                    [70, 70, 75, 255]
                } else {
                    [58, 58, 62, 255]
                };
                let idx = (y * 64 + x) * 4;
                pixels[idx..idx + 4].copy_from_slice(&c);
            }
        }
        let image = ColorImage::from_rgba_unmultiplied([64, 64], &pixels);
        let tex = ctx.load_texture("guiedit_checker", image, TextureOptions::NEAREST_REPEAT);
        let id = tex.id();
        self.checker_tex = Some(tex);
        id
    }

    fn panel_label(&self, idx: usize) -> String {
        if idx == 0 {
            return "（整个场景）".into();
        }
        self.doc
            .as_ref()
            .and_then(|d| d.scene.children.get(idx - 1))
            .map(|c| format!("{}（{}）", names::control_name(c), c.name))
            .unwrap_or_else(|| "（整个场景）".into())
    }

    fn set_panel(&mut self, idx: usize) {
        let Some(doc) = &self.doc else {
            return;
        };
        if idx > doc.scene.children.len() {
            return;
        }
        self.panel_idx = idx;
        self.selected = if idx == 0 { Vec::new() } else { vec![idx - 1] };
        self.isolate = false;
        self.collapsed.clear();
        self.tree_rows_dirty = true;
        self.tree_scroll_selected = true;
        self.prop_error = None;
        self.hover = None;
        self.drag = None;
        self.refresh_prop_buffers();
        self.recompute_stats();
    }

    fn show_center_panel(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(BG_CANVAS).inner_margin(egui::Margin::same(0)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new("拖动=移动（Shift 吸附 8px）· 方向键=微调 · Ctrl+S 保存 · Ctrl+Z 撤销 · Ctrl+E 换图")
                            .size(11.0)
                            .color(TEXT_MUTED),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add_enabled(self.isolate, egui::Button::new("显示全部")).clicked() {
                            self.isolate = false;
                            self.recompute_stats();
                        }
                        if self.panel_count() > 8 {
                            let current = self.panel_label(self.panel_idx);
                            let mut new_panel = self.panel_idx;
                            egui::ComboBox::from_id_salt("panel_box")
                                .width(220.0)
                                .selected_text(current)
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(&mut new_panel, 0, "（整个场景）");
                                    if let Some(doc) = &self.doc {
                                        let labels: Vec<String> = doc
                                            .scene
                                            .children
                                            .iter()
                                            .map(|c| format!("{}（{}）", names::control_name(c), c.name))
                                            .collect();
                                        for (i, label) in labels.into_iter().enumerate() {
                                            ui.selectable_value(&mut new_panel, i + 1, label);
                                        }
                                    }
                                });
                            if new_panel != self.panel_idx {
                                self.set_panel(new_panel);
                            }
                            ui.label("面板：");
                        }
                    });
                });
                ui.separator();
                if self.doc.is_none() {
                    ui.centered_and_justified(|ui| {
                        ui.label(
                            RichText::new("先选择客户端目录，然后点「载入」或「导出布局」")
                                .size(15.0)
                                .color(TEXT_MUTED),
                        );
                    });
                    return;
                }
                self.show_canvas(ui, ctx);
            });
    }

    fn show_canvas(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let Some(mut doc) = self.doc.take() else {
            return;
        };
        let scene_w = doc.scene.width.max(1) as f32;
        let scene_h = doc.scene.height.max(1) as f32;
        let zoom = ZOOMS[self.zoom_idx.min(ZOOMS.len() - 1)];
        let checker_id = self.ensure_checker_texture(ctx);
        let render_root: NodeId = if self.isolate && doc.node(&self.selected).is_some() {
            self.selected.clone()
        } else if self.panel_idx > 0 && self.panel_idx <= doc.scene.children.len() {
            vec![self.panel_idx - 1]
        } else {
            Vec::new()
        };
        let selected_id = self.selected.clone();
        let show_hidden = self.show_hidden;
        let show_frames = self.show_frames;
        let show_grid = self.show_grid;
        let is_isolate = self.isolate;
        let store_owned = self.libs.clone();
        let generation = self.load_generation;
        let mut select_after: Option<NodeId> = None;
        let mut canvas_action: Option<bool> = None;
        let mut props_dirty = false;
        let mut stats_dirty = false;
        let content_size = egui::vec2(scene_w * zoom + 24.0, scene_h * zoom + 24.0);
        egui::ScrollArea::both()
            .id_salt("canvas_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let (content_rect, _) = ui.allocate_exact_size(content_size, Sense::hover());
                let canvas_rect = Rect::from_min_size(
                    content_rect.min + egui::vec2(12.0, 12.0),
                    egui::vec2(scene_w * zoom, scene_h * zoom),
                );
                let resp = ui.interact(
                    canvas_rect,
                    Id::new("guiedit_scene_canvas"),
                    Sense::click_and_drag(),
                );
                let clip = canvas_rect.intersect(ui.clip_rect());
                let painter = ui.painter_at(clip);
                let store = store_owned.as_deref();
                let view_scene = Rect::from_min_max(
                    egui::pos2(
                        ((clip.min.x - canvas_rect.min.x) / zoom).max(0.0),
                        ((clip.min.y - canvas_rect.min.y) / zoom).max(0.0),
                    ),
                    egui::pos2(
                        ((clip.max.x - canvas_rect.min.x) / zoom).min(scene_w),
                        ((clip.max.y - canvas_rect.min.y) / zoom).min(scene_h),
                    ),
                );
                pointer_scene_point(
                    &doc,
                    &render_root,
                    &resp,
                    ui,
                    canvas_rect,
                    zoom,
                    show_hidden,
                    &mut self.hover,
                );

                {
                    let mut pctx = PaintCtx {
                        doc: &doc,
                        store,
                        painter: &painter,
                        textures: &mut self.textures,
                        loader: &self.loader,
                        generation,
                        failed: &mut self.failed,
                        zoom,
                        origin: canvas_rect.min,
                        view_scene,
                        show_hidden,
                        show_frames,
                        counters: Counters::default(),
                    };
                    painter.image(
                        checker_id,
                        canvas_rect,
                        Rect::from_min_max(
                            egui::pos2(0.0, 0.0),
                            egui::pos2(scene_w / 64.0, scene_h / 64.0),
                        ),
                        Color32::WHITE,
                    );
                    if show_grid {
                        paint_grid(&painter, canvas_rect, zoom, scene_w, scene_h);
                    }
                    paint_node(&mut pctx, &render_root);
                    if let Some(node) = doc.node(&selected_id) {
                        if doc.node(&render_root).is_some() {
                            paint_selection(&painter, canvas_rect.min, zoom, node);
                        }
                    }
                    if let Some(hover_id) = &self.hover {
                        if hover_id != &selected_id {
                            if let Some(node) = doc.node(hover_id) {
                                let r = scene_rect(
                                    canvas_rect.min,
                                    zoom,
                                    node.abs_x,
                                    node.abs_y,
                                    node.width,
                                    node.height,
                                );
                                let r = r.intersect(canvas_rect);
                                if r.is_positive() {
                                    painter.rect_stroke(
                                        r,
                                        0.0,
                                        Stroke::new(
                                            1.3_f32,
                                            Color32::from_rgba_unmultiplied(255, 220, 0, 200),
                                        ),
                                        egui::StrokeKind::Inside,
                                    );
                                }
                            }
                        }
                    }
                }

                let pointer = resp.interact_pointer_pos().or_else(|| resp.hover_pos());
                let to_scene_i = |p: Pos2| -> (i32, i32) {
                    (
                        ((p.x - canvas_rect.min.x) / zoom).floor() as i32,
                        ((p.y - canvas_rect.min.y) / zoom).floor() as i32,
                    )
                };
                if resp.secondary_clicked() {
                    if let Some(p) = pointer {
                        if let Some(hit) =
                            render::hit_test(&doc, &render_root, to_scene_i(p), show_hidden)
                        {
                            select_after = Some(hit);
                        }
                    }
                }
                if resp.clicked() {
                    if let Some(p) = pointer {
                        let hit = render::hit_test(&doc, &render_root, to_scene_i(p), show_hidden);
                        if let Some(hit) = hit {
                            select_after = Some(hit);
                        }
                    }
                }
                if resp.drag_started() {
                    let press = ui.input(|i| i.pointer.press_origin()).or(pointer);
                    if let Some(p) = press {
                        let start = (
                            (p.x - canvas_rect.min.x) / zoom,
                            (p.y - canvas_rect.min.y) / zoom,
                        );
                        let hit = render::hit_test(
                            &doc,
                            &render_root,
                            (start.0.floor() as i32, start.1.floor() as i32),
                            show_hidden,
                        );
                        if let Some(hit) = hit {
                            if let Some(node) = doc.node(&hit) {
                                self.drag = Some(DragState {
                                    id: hit.clone(),
                                    start_scene: start,
                                    origin_x: node.x,
                                    origin_y: node.y,
                                    moved: false,
                                });
                                select_after = Some(hit);
                            }
                        }
                    }
                }
                let mut drag_finished = false;
                if let Some(drag) = &mut self.drag {
                    if resp.dragged_by(PointerButton::Primary) {
                        if let Some(p) = resp.interact_pointer_pos() {
                            let step = if ui.input(|i| i.modifiers.shift) {
                                8
                            } else {
                                1
                            };
                            let sx = (p.x - canvas_rect.min.x) / zoom;
                            let sy = (p.y - canvas_rect.min.y) / zoom;
                            let target_x = edit::snap(
                                drag.origin_x + (sx - drag.start_scene.0).round() as i32,
                                step,
                            );
                            let target_y = edit::snap(
                                drag.origin_y + (sy - drag.start_scene.1).round() as i32,
                                step,
                            );
                            if doc
                                .node(&drag.id)
                                .is_some_and(|n| n.x != target_x || n.y != target_y)
                            {
                                if !drag.moved {
                                    if let Some(node) = doc.node(&drag.id) {
                                        self.undo.push(UndoEntry {
                                            id: drag.id.clone(),
                                            x: node.x,
                                            y: node.y,
                                            width: node.width,
                                            height: node.height,
                                            index: node.index,
                                            visible: node.visible,
                                            library: node.library.clone(),
                                            library_file: node.library_file.clone(),
                                        });
                                    }
                                    drag.moved = true;
                                }
                                doc.set_relative(&drag.id, target_x, target_y);
                            }
                        }
                    }
                    let primary_down = ui.input(|i| i.pointer.primary_down());
                    if !primary_down || resp.drag_stopped() {
                        drag_finished = true;
                    }
                }
                if let Some(drag) = self.drag.take_if(|_| drag_finished) {
                    if let Some(hit) = Some(drag.id.clone()) {
                        select_after = Some(hit);
                    }
                    if drag.moved {
                        doc.update_anchors();
                        self.dirty = true;
                        self.status_message = None;
                        props_dirty = true;
                        stats_dirty = true;
                    }
                }
                if resp.hovered() && (self.drag.is_some() || self.hover.is_some()) {
                    ctx.set_cursor_icon(CursorIcon::Move);
                }
                resp.context_menu(|ui| {
                    if ui.button("隐藏其他（只显示这个）").clicked() {
                        canvas_action = Some(true);
                        ui.close_menu();
                    }
                    if ui
                        .add_enabled(is_isolate, egui::Button::new("显示全部"))
                        .clicked()
                    {
                        canvas_action = Some(false);
                        ui.close_menu();
                    }
                });
            });
        self.doc = Some(doc);
        if let Some(hit) = select_after {
            self.select_node(hit, true);
        }
        if let Some(isolate) = canvas_action {
            self.isolate = isolate;
            self.recompute_stats();
        }
        if props_dirty {
            self.refresh_prop_buffers();
        }
        if stats_dirty {
            self.recompute_stats();
        }
        self.textures.evict(TEXTURE_BUDGET);
    }
}

fn pointer_scene_point(
    doc: &UiDocument,
    root: &[usize],
    resp: &egui::Response,
    ui: &Ui,
    canvas_rect: Rect,
    zoom: f32,
    show_hidden: bool,
    hover: &mut Option<NodeId>,
) {
    if resp.dragged() {
        return;
    }
    let pointer = ui
        .input(|i| i.pointer.hover_pos())
        .or_else(|| resp.hover_pos());
    match pointer {
        Some(p) if canvas_rect.contains(p) => {
            let x = ((p.x - canvas_rect.min.x) / zoom).floor() as i32;
            let y = ((p.y - canvas_rect.min.y) / zoom).floor() as i32;
            *hover = render::hit_test(doc, root, (x, y), show_hidden);
        }
        _ => *hover = None,
    }
}

fn scene_rect(origin: Pos2, zoom: f32, x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect::from_min_size(
        origin + egui::vec2(x as f32 * zoom, y as f32 * zoom),
        egui::vec2(w as f32 * zoom, h as f32 * zoom),
    )
}

fn paint_grid(painter: &egui::Painter, canvas: Rect, zoom: f32, scene_w: f32, scene_h: f32) {
    let weak = Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(0, 0, 0, 38));
    let strong = Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(0, 0, 0, 70));
    let ox = canvas.min.x;
    let oy = canvas.min.y;
    let mut x = 0.0;
    while x <= scene_w {
        painter.line_segment(
            [
                egui::pos2(ox + x * zoom, canvas.min.y),
                egui::pos2(ox + x * zoom, canvas.max.y),
            ],
            weak,
        );
        x += 16.0;
    }
    let mut y = 0.0;
    while y <= scene_h {
        painter.line_segment(
            [
                egui::pos2(canvas.min.x, oy + y * zoom),
                egui::pos2(canvas.max.x, oy + y * zoom),
            ],
            weak,
        );
        y += 16.0;
    }
    painter.line_segment(
        [
            egui::pos2(ox + scene_w * 0.5 * zoom, canvas.min.y),
            egui::pos2(ox + scene_w * 0.5 * zoom, canvas.max.y),
        ],
        strong,
    );
    painter.line_segment(
        [
            egui::pos2(canvas.min.x, oy + scene_h * 0.5 * zoom),
            egui::pos2(canvas.max.x, oy + scene_h * 0.5 * zoom),
        ],
        strong,
    );
}

fn paint_selection(painter: &egui::Painter, origin: Pos2, zoom: f32, node: &UiNode) {
    let r = scene_rect(
        origin,
        zoom,
        node.abs_x,
        node.abs_y,
        node.width.max(1),
        node.height.max(1),
    );
    let cyan = Color32::from_rgb(0, 255, 255);
    let stroke = Stroke::new(1.25_f32, cyan);
    let dash = 6.0;
    let gap = 4.0;
    let mut x = r.min.x;
    while x < r.max.x {
        let end = (x + dash).min(r.max.x);
        painter.line_segment([egui::pos2(x, r.min.y), egui::pos2(end, r.min.y)], stroke);
        painter.line_segment([egui::pos2(x, r.max.y), egui::pos2(end, r.max.y)], stroke);
        x += dash + gap;
    }
    let mut y = r.min.y;
    while y < r.max.y {
        let end = (y + dash).min(r.max.y);
        painter.line_segment([egui::pos2(r.min.x, y), egui::pos2(r.min.x, end)], stroke);
        painter.line_segment([egui::pos2(r.max.x, y), egui::pos2(r.max.x, end)], stroke);
        y += dash + gap;
    }
    painter.rect_filled(
        Rect::from_center_size(r.left_top(), egui::vec2(5.0, 5.0)),
        0.0,
        cyan,
    );
    painter.rect_filled(
        Rect::from_center_size(r.right_bottom(), egui::vec2(5.0, 5.0)),
        0.0,
        cyan,
    );
}

fn argb_color(bytes: [u8; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(bytes[0], bytes[1], bytes[2], bytes[3])
}

struct PaintCtx<'a> {
    doc: &'a UiDocument,
    store: Option<&'a LibStore>,
    painter: &'a egui::Painter,
    textures: &'a mut TextureCache,
    loader: &'a DecodeLoader,
    generation: u64,
    failed: &'a mut HashSet<TexKey>,
    zoom: f32,
    origin: Pos2,
    view_scene: Rect,
    show_hidden: bool,
    show_frames: bool,
    counters: Counters,
}

impl PaintCtx<'_> {
    fn rect_s(&self, x: i32, y: i32, w: i32, h: i32) -> Rect {
        scene_rect(self.origin, self.zoom, x, y, w, h)
    }

    fn draw_back_colour(&self, node: &UiNode) {
        let c = render::parse_colour(&node.back_colour);
        if c[3] == 0 || node.width <= 0 || node.height <= 0 {
            return;
        }
        let alpha = (c[3] as f32 * node.opacity.clamp(0.0, 1.0)).round() as u8;
        if alpha == 0 {
            return;
        }
        self.painter.rect_filled(
            self.rect_s(node.abs_x, node.abs_y, node.width, node.height),
            0.0,
            Color32::from_rgba_unmultiplied(c[0], c[1], c[2], alpha),
        );
    }

    fn draw_missing(&self, node: &UiNode) {
        self.painter.rect_filled(
            self.rect_s(
                node.abs_x,
                node.abs_y,
                node.width.max(8),
                node.height.max(8),
            ),
            0.0,
            Color32::from_rgba_unmultiplied(255, 0, 0, 90),
        );
    }

    fn draw_image(&mut self, node: &UiNode) {
        if node.index < 0 || (node.library.is_empty() && node.library_file.is_empty()) {
            return;
        }
        self.counters.images += 1;
        let Some(lib) = self
            .store
            .and_then(|s| s.get(&node.library_file, &node.library))
        else {
            self.counters.missing += 1;
            self.draw_missing(node);
            return;
        };
        let Some((fw, fh)) = lib.size(node.index) else {
            self.counters.missing += 1;
            self.draw_missing(node);
            return;
        };
        let key = TexKey {
            lib: lib.key().to_owned(),
            index: node.index,
        };
        let opacity = node.opacity.clamp(0.0, 1.0);
        let tint = if opacity >= 0.999 {
            Color32::WHITE
        } else {
            Color32::from_white_alpha((opacity * 255.0).round() as u8)
        };
        let mut hit_id = None;
        if let Some(entry) = self.textures.entries.get_mut(&key) {
            entry.last_used = self.textures.now;
            hit_id = Some(entry.handle.id());
        }
        if let Some(texture_id) = hit_id {
            self.painter.image(
                texture_id,
                self.rect_s(node.abs_x, node.abs_y, fw, fh),
                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                tint,
            );
            return;
        }
        if self.failed.contains(&key) {
            self.counters.missing += 1;
            self.draw_missing(node);
            return;
        }
        if self.textures.requested.insert(key.clone()) {
            self.loader.send(LoadJob {
                generation: self.generation,
                tag: 0,
                mode: LoadMode::Full,
                lib: Arc::clone(&lib),
                index: node.index,
            });
        }
        // Lightweight loading placeholder until the background worker finishes.
        self.painter.rect_filled(
            self.rect_s(
                node.abs_x,
                node.abs_y,
                fw.max(node.width).max(1),
                fh.max(node.height).max(1),
            ),
            0.0,
            Color32::from_rgba_unmultiplied(120, 150, 200, 24),
        );
    }

    fn draw_text(&mut self, node: &UiNode) {
        if node.text.is_empty() || node.font.is_empty() {
            return;
        }
        self.counters.texts += 1;
        let mut c = render::parse_colour(&node.fore_colour);
        if c[3] == 0 {
            c = [255, 255, 255, 255];
        }
        let spec = crate::text::parse_font(&node.font);
        let flags = if node.draw_format != 0 {
            node.draw_format
        } else {
            0x10000
        };
        let rect = self.rect_s(
            node.abs_x,
            node.abs_y,
            node.width.max(1),
            node.height.max(1),
        );
        let wrap = if flags & 16 != 0 {
            rect.width()
        } else {
            f32::INFINITY
        };
        let galley = self.painter.layout(
            node.text.clone(),
            FontId::proportional((spec.px * self.zoom).max(6.0)),
            argb_color(c),
            wrap,
        );
        let size = galley.size();
        let mut pos = rect.min;
        if flags & 1 != 0 {
            pos.x += (rect.width() - size.x) * 0.5;
        } else if flags & 2 != 0 {
            pos.x += rect.width() - size.x;
        }
        if flags & 4 != 0 {
            pos.y += (rect.height() - size.y) * 0.5;
        } else if flags & 8 != 0 {
            pos.y += rect.height() - size.y;
        }
        if node.outline {
            let mut outline = render::parse_colour(&node.outline_colour);
            if outline[3] == 0 {
                outline = [0, 0, 0, 255];
            }
            let oc = argb_color(outline);
            for (dx, dy) in [(1.0, 0.0), (0.0, 1.0), (2.0, 1.0), (1.0, 2.0)] {
                self.painter.galley(
                    pos + egui::vec2(dx * self.zoom, dy * self.zoom),
                    galley.clone(),
                    oc,
                );
            }
        }
        self.painter.galley(pos, galley, argb_color(c));
    }

    fn draw_text_box(&self, node: &UiNode) {
        if !node.is_text_box || node.width <= 0 || node.height <= 0 {
            return;
        }
        let rect = self.rect_s(node.abs_x, node.abs_y, node.width, node.height);
        let back = render::parse_colour(&node.back_colour);
        if back[3] > 0 {
            self.painter.rect_filled(rect, 0.0, argb_color(back));
        }
        let mut border = if node.border {
            render::parse_colour(&node.border_colour)
        } else {
            [120, 120, 120, 255]
        };
        if border[3] == 0 {
            border = [0, 0, 0, 255];
        }
        self.painter.rect_stroke(
            rect.shrink(0.5),
            0.0,
            Stroke::new(1.0_f32, argb_color(border)),
            egui::StrokeKind::Inside,
        );
    }

    fn draw_border(&self, node: &UiNode) {
        if !node.border {
            return;
        }
        let mut c = render::parse_colour(&node.border_colour);
        if c[3] == 0 {
            c = [0, 0, 0, 255];
        }
        let rect = self.rect_s(
            node.abs_x,
            node.abs_y,
            node.width.max(1),
            node.height.max(1),
        );
        self.painter.rect_stroke(
            rect,
            0.0,
            Stroke::new(1.0_f32, argb_color(c)),
            egui::StrokeKind::Inside,
        );
    }

    fn draw_frame(&self, node: &UiNode) {
        if node.width <= 0 || node.height <= 0 {
            return;
        }
        let c = if node.not_control {
            Color32::from_rgba_unmultiplied(255, 180, 0, 90)
        } else {
            Color32::from_rgba_unmultiplied(0, 150, 255, 90)
        };
        let rect = self.rect_s(node.abs_x, node.abs_y, node.width, node.height);
        self.painter
            .rect_stroke(rect, 0.0, Stroke::new(1.0_f32, c), egui::StrokeKind::Inside);
    }
}

fn paint_node(pctx: &mut PaintCtx<'_>, id: &[usize]) {
    let Some(node) = pctx.doc.node(id) else {
        return;
    };
    if !node.visible && !pctx.show_hidden {
        return;
    }
    let own = Rect::from_min_size(
        egui::pos2(node.abs_x as f32, node.abs_y as f32),
        egui::vec2(node.width.max(1) as f32, node.height.max(1) as f32),
    );
    if own.intersects(pctx.view_scene) {
        pctx.draw_back_colour(node);
        pctx.draw_image(node);
        pctx.draw_text(node);
        pctx.draw_text_box(node);
        pctx.draw_border(node);
        if pctx.show_frames {
            pctx.draw_frame(node);
        }
    }
    for i in 0..node.children.len() {
        let mut child = id.to_vec();
        child.push(i);
        paint_node(pctx, &child);
    }
}

impl GuiApp {
    fn show_picker(&mut self, ctx: &egui::Context) {
        if !self.picker.open {
            return;
        }
        let node_name = self
            .doc
            .as_ref()
            .and_then(|d| d.node(&self.selected))
            .map(|n| n.name.clone())
            .unwrap_or_default();
        let title = format!("换图 — {node_name}");
        let mut open = true;
        let mut change_lib: Option<usize> = None;
        let mut new_index: Option<i32> = None;
        let mut clicked: Option<i32> = None;
        let mut hover: Option<i32> = None;
        let mut page_delta = 0;
        let mut confirm = false;
        let mut cancel = false;
        {
            let picker = &self.picker;
            egui::Window::new(title)
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_size([900.0, 620.0])
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.set_min_width(720.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label("图库：");
                        let current_label = picker
                            .libs
                            .get(picker.selected_idx)
                            .cloned()
                            .unwrap_or_else(|| "（无）".into());
                        egui::ComboBox::from_id_salt("picker_lib")
                            .width(340.0)
                            .selected_text(current_label)
                            .show_ui(ui, |ui| {
                                for (i, rel) in picker.libs.iter().enumerate() {
                                    if ui.selectable_label(i == picker.selected_idx, rel).clicked()
                                    {
                                        change_lib = Some(i);
                                    }
                                }
                            });
                        ui.label("帧号：");
                        let mut idx = picker.index;
                        let max = picker.count.saturating_sub(1).max(0);
                        ui.add_enabled(
                            picker.count > 0,
                            egui::DragValue::new(&mut idx).range(-1..=max).speed(1.0),
                        );
                        if picker.count > 0 && idx != picker.index {
                            new_index = Some(idx.clamp(-1, max));
                        }
                        let info = if let Some(err) = &picker.error {
                            format!("⚠ {err}")
                        } else if let Some(lib) = &picker.lib {
                            format!("{} 帧 · v{}", picker.count, lib.version())
                        } else {
                            String::new()
                        };
                        ui.label(
                            RichText::new(info)
                                .size(11.0)
                                .color(if picker.error.is_some() {
                                    DANGER
                                } else {
                                    TEXT_MUTED
                                }),
                        );
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let (rect, _) =
                            ui.allocate_exact_size(egui::vec2(104.0, 66.0), Sense::hover());
                        let p = ui.painter_at(rect);
                        p.rect_filled(rect, 4.0, Color32::from_rgb(50, 50, 54));
                        if let Some(tex) = &picker.preview_tex {
                            let ts = tex.size_vec2();
                            let scale = (96.0 / ts.x.max(1.0)).min(60.0 / ts.y.max(1.0)).min(1.0);
                            let img_rect = Rect::from_center_size(rect.center(), ts * scale);
                            p.image(
                                tex.id(),
                                img_rect,
                                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        }
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new("当前帧预览（悬停缩略图也会更新）")
                                    .size(11.0)
                                    .color(TEXT_MUTED),
                            );
                            if let (Some(lib), true) = (&picker.lib, picker.index >= 0) {
                                match lib.size(picker.index) {
                                    Some((w, h)) => {
                                        ui.label(format!("帧 #{} · {}×{}", picker.index, w, h));
                                    }
                                    None => {
                                        ui.label(RichText::new("帧不可用").color(DANGER));
                                    }
                                }
                            } else if picker.error.is_some() {
                                ui.label(RichText::new("无法载入图库").color(DANGER));
                            } else {
                                ui.label("—");
                            }
                        });
                    });
                    ui.separator();
                    if picker.count > 0 {
                        let start = picker.page * THUMB_PAGE;
                        let end = (start + THUMB_PAGE).min(picker.count);
                        egui::ScrollArea::vertical()
                            .id_salt("picker_grid")
                            .max_height(380.0)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    for i in start..end {
                                        let (rect, resp) = ui.allocate_exact_size(
                                            egui::vec2(80.0, 96.0),
                                            Sense::click(),
                                        );
                                        if !ui.is_rect_visible(rect) {
                                            continue;
                                        }
                                        let selected = picker.index == i;
                                        let p = ui.painter_at(rect);
                                        p.rect_filled(
                                            rect.shrink(1.0),
                                            4.0,
                                            if selected {
                                                Color32::from_rgb(38, 61, 100)
                                            } else {
                                                Color32::from_rgb(44, 47, 54)
                                            },
                                        );
                                        let thumb_rect = Rect::from_min_size(
                                            rect.min + egui::vec2(4.0, 4.0),
                                            egui::vec2(72.0, 72.0),
                                        );
                                        if let Some(tex) = picker.thumbs.get(&i) {
                                            p.image(
                                                tex.id(),
                                                thumb_rect,
                                                Rect::from_min_max(
                                                    egui::pos2(0.0, 0.0),
                                                    egui::pos2(1.0, 1.0),
                                                ),
                                                Color32::WHITE,
                                            );
                                        } else {
                                            p.rect_filled(
                                                thumb_rect,
                                                0.0,
                                                Color32::from_rgb(54, 56, 62),
                                            );
                                        }
                                        p.text(
                                            rect.center_bottom() - egui::vec2(0.0, 12.0),
                                            Align2::CENTER_CENTER,
                                            format!("#{i}"),
                                            FontId::proportional(11.0),
                                            if selected { Color32::WHITE } else { TEXT_MUTED },
                                        );
                                        let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                                        if resp.hovered() {
                                            hover = Some(i);
                                        }
                                        if resp.clicked() {
                                            clicked = Some(i);
                                        }
                                        if resp.double_clicked() {
                                            clicked = Some(i);
                                            confirm = true;
                                        }
                                    }
                                });
                            });
                    } else {
                        ui.vertical_centered(|ui| {
                            ui.add_space(70.0);
                            ui.label(
                                RichText::new(
                                    picker.error.clone().unwrap_or_else(|| "空图库".into()),
                                )
                                .size(15.0)
                                .color(TEXT_MUTED),
                            );
                            ui.add_space(70.0);
                        });
                    }
                    ui.separator();
                    let pages = ((picker.count + THUMB_PAGE - 1) / THUMB_PAGE).max(1);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(picker.page > 0, egui::Button::new("‹ 上一页"))
                            .clicked()
                        {
                            page_delta = -1;
                        }
                        if ui
                            .add_enabled(picker.page + 1 < pages, egui::Button::new("下一页 ›"))
                            .clicked()
                        {
                            page_delta = 1;
                        }
                        ui.label(format!(
                            "第 {} / {} 页 · 共 {} 帧",
                            picker.page + 1,
                            pages,
                            picker.count
                        ));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button("取消").clicked() {
                                cancel = true;
                            }
                            let can_confirm = picker.count > 0
                                && picker.lib.is_some()
                                && picker.index >= 0
                                && picker.index < picker.count;
                            if ui
                                .add_enabled(
                                    can_confirm,
                                    egui::Button::new(RichText::new("使用这一帧").strong()),
                                )
                                .clicked()
                            {
                                confirm = true;
                            }
                        });
                    });
                });
        }
        if !open || cancel {
            self.close_picker();
            return;
        }
        if let Some(i) = change_lib {
            self.picker_load_library(i, Some(self.picker.index));
            return;
        }
        if let Some(i) = clicked {
            self.picker.index = i;
            self.picker.preview_index = Some(i);
            self.picker.preview_tex = None;
            self.picker_request_preview();
        }
        if let Some(idx) = new_index {
            self.picker.index = idx;
            let page = (idx.max(0)) / THUMB_PAGE;
            if page != self.picker.page {
                self.picker.page = page;
                self.picker_refresh_page();
            }
            self.picker.preview_index = Some(idx);
            self.picker.preview_tex = None;
            self.picker_request_preview();
        }
        if page_delta != 0 {
            let pages = ((self.picker.count + THUMB_PAGE - 1) / THUMB_PAGE).max(1);
            let next = (self.picker.page + page_delta).clamp(0, pages - 1);
            if next != self.picker.page {
                self.picker.page = next;
                self.picker_refresh_page();
                self.picker_request_preview();
            }
        }
        if let Some(i) = hover {
            if self.picker.preview_index != Some(i) {
                self.picker.preview_index = Some(i);
                self.picker.preview_tex = None;
                self.picker_request_preview();
            }
        }
        if confirm {
            self.picker_confirm();
        }
    }

    fn show_modals(&mut self, ctx: &egui::Context) {
        let Some(modal) = self.modal.clone() else {
            return;
        };
        match modal {
            Modal::Message { title, text } => {
                let mut close = false;
                egui::Window::new(title)
                    .collapsible(false)
                    .resizable(false)
                    .default_width(440.0)
                    .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                    .show(ctx, |ui| {
                        ui.label(text);
                        ui.add_space(10.0);
                        ui.vertical_centered(|ui| {
                            if ui.button("确定").clicked() {
                                close = true;
                            }
                        });
                    });
                if close {
                    self.modal = None;
                }
            }
            Modal::Discard { pending, text } => {
                let mut choice = 0u8;
                egui::Window::new("未保存的改动")
                    .collapsible(false)
                    .resizable(false)
                    .default_width(430.0)
                    .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                    .show(ctx, |ui| {
                        ui.label(text);
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if ui.button("保存").clicked() {
                                choice = 1;
                            }
                            if ui.button("不保存").clicked() {
                                choice = 2;
                            }
                            if ui.button("取消").clicked() {
                                choice = 3;
                            }
                        });
                    });
                match choice {
                    1 => {
                        if self.save_current() {
                            self.modal = None;
                            self.execute_action(ctx, pending);
                        } else {
                            let text = self.status_message.clone().unwrap_or_default();
                            self.modal = Some(Modal::Message {
                                title: "保存失败".into(),
                                text,
                            });
                        }
                    }
                    2 => {
                        self.dirty = false;
                        self.modal = None;
                        self.execute_action(ctx, pending);
                    }
                    3 => self.modal = None,
                    _ => {}
                }
            }
            Modal::ConfirmPublish { then_generate } => {
                let mut go = false;
                let mut cancel = false;
                let text = format!(
                    "这个目录里找不到 Client.exe / Client.dll：\n  {}\n\n客户端只会读「自己所在目录」下的 Data\\UI，发布到这里可能不会被读到。\n仍要发布吗？",
                    self.client_root
                );
                egui::Window::new("发布目录可能不对")
                    .collapsible(false)
                    .resizable(false)
                    .default_width(460.0)
                    .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                    .show(ctx, |ui| {
                        ui.label(text);
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if ui.button("仍要发布").clicked() {
                                go = true;
                            }
                            if ui.button("取消").clicked() {
                                cancel = true;
                            }
                        });
                    });
                if go {
                    self.modal = None;
                    if then_generate {
                        self.start_generate();
                    } else {
                        self.do_publish();
                    }
                } else if cancel {
                    self.modal = None;
                }
            }
        }
    }

    fn handle_close_request(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().close_requested()) && self.dirty {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if self.modal.is_none() {
                self.modal = Some(Modal::Discard {
                    pending: PendingAction::CloseApp,
                    text: "当前布局有未保存的改动，要保存吗？".into(),
                });
            }
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if self.modal.is_some() || self.picker.open {
            return;
        }
        let (save, undo, pick, left, right, up, down, shift) = ctx.input(|i| {
            (
                i.modifiers.command && i.key_pressed(Key::S),
                i.modifiers.command && i.key_pressed(Key::Z),
                i.modifiers.command && i.key_pressed(Key::E),
                i.key_pressed(Key::ArrowLeft),
                i.key_pressed(Key::ArrowRight),
                i.key_pressed(Key::ArrowUp),
                i.key_pressed(Key::ArrowDown),
                i.modifiers.shift,
            )
        });
        if save && !ctx.wants_keyboard_input() {
            let _ = self.save_current();
            return;
        }
        if undo && !ctx.wants_keyboard_input() {
            self.undo();
            return;
        }
        if pick && !ctx.wants_keyboard_input() {
            self.open_picker();
            return;
        }
        if ctx.wants_keyboard_input() || !(left || right || up || down) {
            return;
        }
        let id = self.selected.clone();
        if self.doc.as_ref().and_then(|d| d.node(&id)).is_none() {
            return;
        }
        let Some(node) = self.doc.as_ref().and_then(|d| d.node(&id)) else {
            return;
        };
        let step = if shift { 8 } else { 1 };
        let dx = if left {
            -step
        } else if right {
            step
        } else {
            0
        };
        let dy = if up {
            -step
        } else if down {
            step
        } else {
            0
        };
        let (nx, ny) = (node.x + dx, node.y + dy);
        self.push_undo(&id);
        if let Some(doc) = &mut self.doc {
            doc.set_relative(&id, nx, ny);
            doc.update_anchors();
        }
        self.dirty = true;
        self.status_message = None;
        self.refresh_prop_buffers();
        self.recompute_stats();
    }

    fn update_title(&mut self, ctx: &egui::Context) {
        let name = if self.scene_file.is_empty() {
            "（未载入）".to_owned()
        } else {
            Path::new(&self.scene_file)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        let title = format!(
            "GuiEdit — Crystal 界面编辑器{}  ·  {name}",
            if self.dirty { "  *" } else { "" }
        );
        if title != self.current_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.current_title = title;
        }
    }
}

impl eframe::App for GuiApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.update_ui(ctx);
    }
}

impl GuiApp {
    fn update_ui(&mut self, ctx: &egui::Context) {
        self.textures.now = self.textures.now.wrapping_add(1);
        if self.auto_fit_pending {
            let screen = ctx.input(|i| i.screen_rect());
            if screen.width() >= 320.0 && screen.width() < 10000.0 && screen.height() >= 240.0 {
                self.auto_fit_zoom(ctx);
                self.auto_fit_pending = false;
            }
        }
        self.poll_loader(ctx);
        self.poll_generate(ctx);
        self.handle_close_request(ctx);
        self.handle_shortcuts(ctx);
        self.show_toolbar(ctx);
        self.show_tree_panel(ctx);
        self.show_props_panel(ctx);
        self.show_status_bar(ctx);
        self.show_center_panel(ctx);
        self.show_picker(ctx);
        self.show_modals(ctx);
        self.update_title(ctx);
        if !self.textures.requested.is_empty() || self.picker.open || self.operation_running {
            ctx.request_repaint_after(Duration::from_millis(if self.picker.open {
                24
            } else {
                16
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headless_ctx() -> egui::Context {
        let ctx = egui::Context::default();
        ctx.set_pixels_per_point(1.0);
        ctx
    }

    fn run_frame(ctx: &egui::Context, app: &mut GuiApp) {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1440.0, 920.0))),
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| app.update_ui(ctx));
    }

    #[test]
    fn gui_update_loop_survives_real_login_scene_and_picker() {
        let base =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../Crystal/Build/Client/Debug");
        let scene = base.join("UiDump/LoginScene@1024x768.json");
        if !scene.is_file() || !base.join("Data/ChrSel.Lib").is_file() {
            return;
        }
        let ctx = headless_ctx();
        let mut app = GuiApp::new_with_context(&ctx, &[base.to_string_lossy().into_owned()]);
        assert!(app.doc.is_some());
        assert_eq!(app.doc.as_ref().unwrap().scene.children.len(), 2);
        for _ in 0..4 {
            run_frame(&ctx, &mut app);
        }
        assert_eq!(app.stats.nodes, 20);
        assert_eq!(app.stats.images, 11);
        assert_eq!(app.stats.missing, 0);
        assert!(!app.tree_rows.is_empty());
        for _ in 0..300 {
            std::thread::sleep(Duration::from_millis(10));
            run_frame(&ctx, &mut app);
            if app.textures.requested.is_empty() && app.textures.entries.len() >= 11 {
                break;
            }
        }
        // The real PNG projection is covered by render.rs; here the egui
        // update loop must have ingested the asynchronously decoded textures.
        assert!(
            app.textures.entries.len() >= 11,
            "textures={} requested={:?} failed={:?} keys={:?}",
            app.textures.entries.len(),
            app.textures.requested,
            app.failed,
            app.textures.entries.keys().collect::<Vec<_>>()
        );
        assert!(app.textures.requested.is_empty());
        assert!(app.failed.is_empty());

        let login = app.doc.as_ref().unwrap().find_by_name("_login").unwrap();
        app.select_node(login, false);
        assert_eq!(app.prop_bufs.x, "349");
        assert_eq!(app.prop_bufs.y, "274");
        assert_eq!(app.prop_bufs.index, "1084");

        app.open_picker();
        assert!(app.picker.open);
        assert!(app.picker.count > 1000);
        for _ in 0..100 {
            std::thread::sleep(Duration::from_millis(10));
            run_frame(&ctx, &mut app);
            if !app.picker.thumbs.is_empty() {
                break;
            }
        }
        run_frame(&ctx, &mut app);
        assert!(!app.picker.thumbs.is_empty());
        // Confirming applies the frame/library and refreshes buffers + stats.
        app.picker.index = 30;
        app.picker_confirm();
        assert!(!app.picker.open);
        let node = app.doc.as_ref().unwrap().node(&app.selected).unwrap();
        assert_eq!(node.index, 30);
        assert!(node.library_file.to_lowercase().ends_with("prguse.lib"));
        assert!(node.width >= 2 && node.height >= 2);
    }
}
