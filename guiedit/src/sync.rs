//! Multi-resolution joint editing: copy the delta from one layout to the
//! other `Scene@WxH.json` files of the same scene, preserving their own
//! baseline-relative differences.  A direct port of `ResolutionSync.cs`.

use crate::model::{load_document, save_document_atomic, NodeId, UiDocument};
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

const EDITED_MARKER: &str = "GuiEdit edited";

#[derive(Clone, Debug, Default)]
pub struct SyncResult {
    pub files_updated: usize,
    pub nodes_changed: usize,
    pub targets: usize,
    pub notes: Vec<String>,
}

impl SyncResult {
    pub fn has_changes(&self) -> bool {
        self.files_updated > 0 || self.nodes_changed > 0
    }
}

#[derive(Clone, Debug, Default)]
struct NodeDelta {
    dx: i32,
    dy: i32,
    dw: i32,
    dh: i32,
    image_changed: bool,
    index: i32,
    library_file: String,
    library: String,
}

impl NodeDelta {
    fn is_zero(&self) -> bool {
        self.dx == 0 && self.dy == 0 && self.dw == 0 && self.dh == 0 && !self.image_changed
    }
}

/// Only the first node for a given non-empty path takes part, as in C#.
fn index_by_path(doc: &UiDocument) -> HashMap<String, NodeId> {
    let mut map = HashMap::new();
    for (id, node) in doc.walk() {
        if !node.path.is_empty() {
            map.entry(node.path.clone()).or_insert(id);
        }
    }
    map
}

fn compute_deltas(edited: &UiDocument, baseline: &UiDocument) -> HashMap<String, NodeDelta> {
    let edited_by_path = index_by_path(edited);
    let baseline_by_path = index_by_path(baseline);
    let mut result = HashMap::new();
    for (path, now_id) in &edited_by_path {
        let Some(before_id) = baseline_by_path.get(path) else {
            continue;
        };
        let (Some(now), Some(before)) = (edited.node(now_id), baseline.node(before_id)) else {
            continue;
        };
        let mut delta = NodeDelta {
            dx: now.x - before.x,
            dy: now.y - before.y,
            dw: now.width - before.width,
            dh: now.height - before.height,
            ..Default::default()
        };
        if now.index != before.index || !now.library_file.eq_ignore_ascii_case(&before.library_file)
        {
            delta.image_changed = true;
            delta.index = now.index;
            delta.library_file = now.library_file.clone();
            delta.library = now.library.clone();
        }
        if !delta.is_zero() {
            result.insert(path.clone(), delta);
        }
    }
    result
}

fn apply_deltas(
    target: &mut UiDocument,
    target_baseline: &UiDocument,
    source_deltas: &HashMap<String, NodeDelta>,
) -> usize {
    let target_by_path = index_by_path(target);
    let baseline_by_path = index_by_path(target_baseline);
    let mut keys: Vec<&String> = source_deltas.keys().collect();
    keys.sort();
    let mut changed = 0;
    for path in keys {
        let Some(id) = target_by_path.get(path) else {
            continue;
        };
        let Some(node) = target.node(id) else {
            continue;
        };
        let (cur_x, cur_y, cur_w, cur_h, cur_index, cur_file) = (
            node.x,
            node.y,
            node.width,
            node.height,
            node.index,
            node.library_file.clone(),
        );
        let mut current_dx = 0;
        let mut current_dy = 0;
        let mut current_dw = 0;
        let mut current_dh = 0;
        if let Some(base_id) = baseline_by_path.get(path) {
            if let Some(before) = target_baseline.node(base_id) {
                current_dx = cur_x - before.x;
                current_dy = cur_y - before.y;
                current_dw = cur_w - before.width;
                current_dh = cur_h - before.height;
            }
        }
        let delta = &source_deltas[path];
        let dx = delta.dx - current_dx;
        let dy = delta.dy - current_dy;
        let dw = delta.dw - current_dw;
        let dh = delta.dh - current_dh;
        let image_changed = delta.image_changed
            && (cur_index != delta.index || !cur_file.eq_ignore_ascii_case(&delta.library_file));
        if dx == 0 && dy == 0 && dw == 0 && dh == 0 && !image_changed {
            continue;
        }
        if dx != 0 || dy != 0 {
            target.set_relative(id, cur_x + dx, cur_y + dy);
        }
        if let Some(node) = target.node_mut(id) {
            if dw != 0 || dh != 0 {
                node.width = (cur_w + dw).max(1);
                node.height = (cur_h + dh).max(1);
            }
            if image_changed {
                node.index = delta.index;
                node.library_file = delta.library_file.clone();
                node.library = delta.library.clone();
            }
        }
        changed += 1;
    }
    changed
}

/// True when the first 512 bytes contain the edited marker (case-insensitive).
pub fn is_edited(file: &Path) -> bool {
    let Ok(mut f) = File::open(file) else {
        return false;
    };
    let mut buf = [0u8; 512];
    let Ok(n) = f.read(&mut buf) else {
        return false;
    };
    let head = String::from_utf8_lossy(&buf[..n]).to_lowercase();
    head.contains(&EDITED_MARKER.to_lowercase())
}

fn base_name_of(file_name: &str) -> String {
    let stem = Path::new(file_name)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    match stem.find('@') {
        Some(at) if at > 0 => stem[..at].to_owned(),
        _ => stem,
    }
}

fn target_baseline_for(file: &Path) -> PathBuf {
    let parent = file.parent().unwrap_or_else(|| Path::new("."));
    let stem = file
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    parent.join(format!("{stem}.orig.json"))
}

pub fn sync(scene_file: &Path, edited: &UiDocument) -> SyncResult {
    let mut result = SyncResult::default();
    if scene_file.as_os_str().is_empty() {
        result.notes.push("没有打开的场景".into());
        return result;
    }
    let dir = scene_file.parent().unwrap_or_else(|| Path::new("."));
    let Some(self_name) = scene_file
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
    else {
        result.notes.push("没有打开的场景".into());
        return result;
    };
    let base_name = base_name_of(&self_name);
    let self_baseline = target_baseline_for(scene_file);
    if !self_baseline.is_file() {
        result.notes.push(format!(
            "当前布局没有基线（{}），先保存一次再同步",
            self_baseline
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
        ));
        return result;
    }
    let baseline = match load_document(&self_baseline) {
        Ok(doc) => doc,
        Err(err) => {
            result.notes.push(format!("读取当前基线失败：{err}"));
            return result;
        }
    };
    let source_deltas = compute_deltas(edited, &baseline);
    if source_deltas.is_empty() {
        result
            .notes
            .push("当前布局和基线一致，没有改动可同步".into());
        return result;
    }

    let lower_base = format!("{}@", base_name.to_lowercase());
    let mut files: Vec<PathBuf> = Vec::new();
    match std::fs::read_dir(dir) {
        Ok(entries) => {
            for entry in entries.flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().to_lowercase();
                if !name.ends_with(".json") || !name.starts_with(&lower_base) {
                    continue;
                }
                if name.ends_with(".orig.json")
                    || name.ends_with(".applied.json")
                    || name == self_name.to_lowercase()
                {
                    continue;
                }
                files.push(path);
            }
        }
        Err(err) => {
            result.notes.push(format!("扫描布局文件失败：{err}"));
            return result;
        }
    }
    files.sort_by_key(|p| p.file_name().map(|s| s.to_string_lossy().to_lowercase()));

    for file in files {
        let Some(name) = file.file_name().map(|s| s.to_string_lossy().into_owned()) else {
            continue;
        };
        result.targets += 1;
        let target_baseline = target_baseline_for(&file);
        let target_edited = is_edited(&file);
        if !target_baseline.is_file() {
            if target_edited {
                result.notes.push(format!(
                    "{name}：已编辑但没有基线，跳过（无法判断它已经改了多少）"
                ));
                continue;
            }
            if let Err(err) = std::fs::copy(&file, &target_baseline) {
                result.notes.push(format!("{name}：创建基线失败（{err}）"));
                continue;
            }
        }
        let (mut target, target_base) =
            match (load_document(&file), load_document(&target_baseline)) {
                (Ok(a), Ok(b)) => (a, b),
                (Err(err), _) | (_, Err(err)) => {
                    result.notes.push(format!("{name}：读取失败（{err}）"));
                    continue;
                }
            };
        let changed = apply_deltas(&mut target, &target_base, &source_deltas);
        if changed == 0 {
            result.notes.push(format!("{name}：已经同步过，无需写入"));
            continue;
        }
        target.update_anchors();
        if let Err(err) = save_document_atomic(&mut target, &file) {
            result.notes.push(format!("{name}：写入失败（{err}）"));
            continue;
        }
        result.files_updated += 1;
        result.nodes_changed += changed;
        result.notes.push(format!("{name}：同步 {changed} 个控件"));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::UiNode;

    fn scene(panel_x: i32, panel_y: i32) -> UiDocument {
        let mut doc = UiDocument::new(UiNode {
            path: "/GameScene".into(),
            name: "GameScene".into(),
            width: 1920,
            height: 1080,
            children: vec![UiNode {
                path: "/GameScene/MainDialog".into(),
                name: "MainDialog".into(),
                x: panel_x,
                y: panel_y,
                width: 500,
                height: 120,
                abs_x: panel_x,
                abs_y: panel_y,
                visible: true,
                ..Default::default()
            }],
            ..Default::default()
        });
        doc.prepare();
        doc
    }

    #[test]
    fn sync_is_idempotent_and_moves_only_the_delta() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("GameScene@1024x768.json");
        let src_base = dir.path().join("GameScene@1024x768.orig.json");
        let dst = dir.path().join("GameScene@1920x1080.json");

        let mut base_src = scene(448, 930);
        save_document_atomic(&mut base_src, &src_base).unwrap();
        let mut edited_src = base_src.clone();
        edited_src.set_relative(&[0], 498, 920);
        save_document_atomic(&mut edited_src, &src).unwrap();

        let mut base_dst = scene(448, 930);
        save_document_atomic(&mut base_dst, &dst).unwrap();
        let raw_dst = std::fs::read_to_string(&dst)
            .unwrap()
            .replace("GuiEdit edited", "GuiEdit P0");
        std::fs::write(&dst, raw_dst).unwrap();
        // A raw target dump without a baseline: sync creates the baseline itself.
        let first = sync(&src, &edited_src);
        assert_eq!(first.targets, 1);
        assert_eq!(first.files_updated, 1);
        assert_eq!(first.nodes_changed, 1);

        let dst_doc = load_document(&dst).unwrap();
        let node = dst_doc.node(&[0]).unwrap();
        assert_eq!((node.x, node.y), (498, 920));

        let second = sync(&src, &edited_src);
        assert_eq!(second.files_updated, 0);
        assert_eq!(second.targets, 1);
        assert!(second.notes.iter().any(|n| n.contains("已经同步过")));
        let after = load_document(&dst).unwrap();
        assert_eq!(after.node(&[0]).unwrap().x, 498);
    }

    #[test]
    fn base_name_strips_resolution_suffix() {
        assert_eq!(base_name_of("GameScene@1024x768.json"), "GameScene");
        assert_eq!(base_name_of("LoginScene.json"), "LoginScene");
    }
}
