//! Layout document model (`UiDump\*.json`) and tree helpers.
//!
//! JSON field names mirror `Client\MirScenes\UiDump.cs`: camelCase with
//! `outline` / `outlineColour`.  The edit-time offsets (`OffsetX/OffsetY`) are
//! derived from the dump instead of being stored, exactly like the C# editor.

use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::Path;

pub const EDITED_MARKER: &str = "GuiEdit edited";
pub const EDITED_TOOL: &str = "Crystal UiDump (GuiEdit edited)";

/// Child-index path from the scene root.  The root itself is the empty vector.
pub type NodeId = Vec<usize>;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct UiDocument {
    pub schema: i32,
    pub tool: String,
    pub generated_at: String,
    pub client: UiClientInfo,
    pub scene: UiNode,
}

impl Default for UiDocument {
    fn default() -> Self {
        Self {
            schema: 0,
            tool: String::new(),
            generated_at: String::new(),
            client: UiClientInfo::default(),
            scene: UiNode::default(),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct UiClientInfo {
    pub resolution: i32,
    pub screen_width: i32,
    pub screen_height: i32,
    pub product_version: String,
    pub test_config: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct UiNode {
    pub path: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,

    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub abs_x: i32,
    pub abs_y: i32,

    pub visible: bool,
    pub opacity: f32,
    pub sort: bool,
    pub not_control: bool,
    pub modal: bool,

    pub library: String,
    pub library_file: String,
    pub index: i32,

    pub hover_index: i32,
    pub pressed_index: i32,
    pub disabled_index: i32,

    pub animated: bool,
    pub animation_count: i32,
    pub animation_delay: i64,
    pub r#loop: bool,
    pub offset: i32,

    pub text: String,
    pub font: String,
    pub outline: bool,
    pub outline_colour: String,
    pub draw_format: i32,
    pub is_text_box: bool,

    pub fore_colour: String,
    pub back_colour: String,
    pub border: bool,
    pub border_colour: String,

    pub anchor_h: String,
    pub anchor_v: String,

    pub children: Vec<UiNode>,

    /// Edit-time delta between the dump absolute position and the relative
    /// position: `abs - parent_abs - x`.  Never serialized.
    #[serde(skip)]
    pub offset_x: i32,
    #[serde(skip)]
    pub offset_y: i32,
}

impl Default for UiNode {
    fn default() -> Self {
        Self {
            path: String::new(),
            name: String::new(),
            kind: String::new(),
            x: 0,
            y: 0,
            width: 0,
            height: 0,
            abs_x: 0,
            abs_y: 0,
            visible: false,
            opacity: 1.0,
            sort: false,
            not_control: false,
            modal: false,
            library: String::new(),
            library_file: String::new(),
            index: -1,
            hover_index: 0,
            pressed_index: 0,
            disabled_index: 0,
            animated: false,
            animation_count: 0,
            animation_delay: 0,
            r#loop: false,
            offset: 0,
            text: String::new(),
            font: String::new(),
            outline: false,
            outline_colour: String::new(),
            draw_format: 0,
            is_text_box: false,
            fore_colour: String::new(),
            back_colour: String::new(),
            border: false,
            border_colour: String::new(),
            anchor_h: String::new(),
            anchor_v: String::new(),
            children: Vec::new(),
            offset_x: 0,
            offset_y: 0,
        }
    }
}

impl UiDocument {
    pub fn new(scene: UiNode) -> Self {
        Self {
            schema: 1,
            tool: String::new(),
            generated_at: String::new(),
            client: UiClientInfo::default(),
            scene,
        }
    }

    pub fn node(&self, id: &[usize]) -> Option<&UiNode> {
        let Some((first, rest)) = id.split_first() else {
            return Some(&self.scene);
        };
        let mut node = self.scene.children.get(*first)?;
        for &i in rest {
            node = node.children.get(i)?;
        }
        Some(node)
    }

    pub fn node_mut(&mut self, id: &[usize]) -> Option<&mut UiNode> {
        let Some((first, rest)) = id.split_first() else {
            return Some(&mut self.scene);
        };
        let mut node = self.scene.children.get_mut(*first)?;
        for &i in rest {
            node = node.children.get_mut(i)?;
        }
        Some(node)
    }

    pub fn parent(&self, id: &[usize]) -> Option<&UiNode> {
        if id.is_empty() {
            return None;
        }
        self.node(&id[..id.len() - 1]).or(Some(&self.scene))
    }

    fn parent_abs(&self, id: &[usize]) -> (i32, i32) {
        match self.parent(id) {
            Some(parent) => (parent.abs_x, parent.abs_y),
            None => (0, 0),
        }
    }

    /// Record the library offset for every node, like `UiEdit.Prepare`.
    pub fn prepare(&mut self) {
        self.prepare_at(&[], (0, 0));
    }

    fn prepare_at(&mut self, id: &[usize], parent_abs: (i32, i32)) {
        let (abs_x, abs_y, child_count) = {
            let Some(node) = self.node_mut(id) else {
                return;
            };
            node.offset_x = node.abs_x - parent_abs.0 - node.x;
            node.offset_y = node.abs_y - parent_abs.1 - node.y;
            (node.abs_x, node.abs_y, node.children.len())
        };
        for i in 0..child_count {
            let mut child = id.to_vec();
            child.push(i);
            self.prepare_at(&child, (abs_x, abs_y));
        }
    }

    /// Recalculate this node's absolute position from its relative position,
    /// then do the same for every descendant.
    pub fn recalc_abs(&mut self, id: &[usize]) {
        let parent_abs = self.parent_abs(id);
        self.recalc_at(id, parent_abs);
    }

    fn recalc_at(&mut self, id: &[usize], parent_abs: (i32, i32)) {
        let (abs_x, abs_y, child_count) = {
            let Some(node) = self.node_mut(id) else {
                return;
            };
            node.abs_x = parent_abs.0 + node.x + node.offset_x;
            node.abs_y = parent_abs.1 + node.y + node.offset_y;
            (node.abs_x, node.abs_y, node.children.len())
        };
        for i in 0..child_count {
            let mut child = id.to_vec();
            child.push(i);
            self.recalc_at(&child, (abs_x, abs_y));
        }
    }

    pub fn set_relative(&mut self, id: &[usize], x: i32, y: i32) {
        if let Some(node) = self.node_mut(id) {
            node.x = x;
            node.y = y;
        }
        self.recalc_abs(id);
    }

    /// Move the node to an absolute position while preserving its library offset
    /// and making all descendants follow.
    pub fn move_to(&mut self, id: &[usize], abs_x: i32, abs_y: i32) {
        let (parent_x, parent_y) = self.parent_abs(id);
        let child_count = {
            let Some(node) = self.node_mut(id) else {
                return;
            };
            node.x = abs_x - parent_x - node.offset_x;
            node.y = abs_y - parent_y - node.offset_y;
            node.abs_x = abs_x;
            node.abs_y = abs_y;
            node.children.len()
        };
        for i in 0..child_count {
            let mut child = id.to_vec();
            child.push(i);
            self.recalc_at(&child, (abs_x, abs_y));
        }
    }

    /// Recompute `anchorH` / `anchorV` for every child from its parent's box.
    pub fn update_anchors(&mut self) {
        let mut updates = Vec::new();
        collect_anchor_updates(&self.scene, &mut Vec::new(), &mut updates);
        for (id, h, v) in updates {
            if let Some(node) = self.node_mut(&id) {
                node.anchor_h = h;
                node.anchor_v = v;
            }
        }
    }

    pub fn find_by_name(&self, name: &str) -> Option<NodeId> {
        find_by_name(&self.scene, &mut Vec::new(), name)
    }

    pub fn find_by_path(&self, path: &str) -> Option<NodeId> {
        find_by_path(&self.scene, &mut Vec::new(), path)
    }

    /// Depth-first pre-order traversal of (id, node).
    pub fn walk(&self) -> Vec<(NodeId, &UiNode)> {
        let mut out = Vec::new();
        walk_nodes(&self.scene, &mut Vec::new(), &mut out);
        out
    }

    pub fn count_nodes(&self, id: &[usize]) -> usize {
        let Some(node) = self.node(id) else {
            return 0;
        };
        1 + node
            .children
            .iter()
            .enumerate()
            .map(|(i, _)| {
                let mut child = id.to_vec();
                child.push(i);
                self.count_nodes(&child)
            })
            .sum::<usize>()
    }
}

fn walk_nodes<'a>(node: &'a UiNode, id: &mut NodeId, out: &mut Vec<(NodeId, &'a UiNode)>) {
    out.push((id.clone(), node));
    for (i, child) in node.children.iter().enumerate() {
        id.push(i);
        walk_nodes(child, id, out);
        id.pop();
    }
}

fn collect_anchor_updates(node: &UiNode, id: &mut NodeId, out: &mut Vec<(NodeId, String, String)>) {
    for (i, child) in node.children.iter().enumerate() {
        id.push(i);
        let h = detect_anchor(child.x, child.width, node.width).to_owned();
        let v = detect_anchor(child.y, child.height, node.height).to_owned();
        out.push((id.clone(), h, v));
        collect_anchor_updates(child, id, out);
        id.pop();
    }
}

fn detect_anchor(offset: i32, size: i32, parent_size: i32) -> &'static str {
    const EDGE_TOLERANCE: i32 = 24;
    const CENTER_TOLERANCE: i32 = 6;
    if size <= 0 || parent_size <= 0 {
        return "start";
    }
    let end_gap = parent_size - offset - size;
    if end_gap <= EDGE_TOLERANCE && offset > EDGE_TOLERANCE {
        return "end";
    }
    if offset <= EDGE_TOLERANCE {
        return "start";
    }
    let centered = (parent_size - size) / 2;
    if (offset - centered).abs() <= CENTER_TOLERANCE {
        return "center";
    }
    "start"
}

fn find_by_name(node: &UiNode, id: &mut NodeId, name: &str) -> Option<NodeId> {
    if node.name == name {
        return Some(id.clone());
    }
    for (i, child) in node.children.iter().enumerate() {
        id.push(i);
        let found = find_by_name(child, id, name);
        id.pop();
        if found.is_some() {
            return found;
        }
    }
    None
}

fn find_by_path(node: &UiNode, id: &mut NodeId, path: &str) -> Option<NodeId> {
    if node.path == path {
        return Some(id.clone());
    }
    for (i, child) in node.children.iter().enumerate() {
        id.push(i);
        let found = find_by_path(child, id, path);
        id.pop();
        if found.is_some() {
            return found;
        }
    }
    None
}

/// Load a layout dump and bind edit-time offsets.
pub fn load_document(path: impl AsRef<Path>) -> Result<UiDocument, String> {
    let path = path.as_ref();
    let raw =
        fs::read_to_string(path).map_err(|e| format!("读取布局失败（{}）：{e}", path.display()))?;
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let mut doc: UiDocument = serde_json::from_str(raw)
        .map_err(|e| format!("不是有效的界面导出文件（{}）：{e}", path.display()))?;
    doc.prepare();
    Ok(doc)
}

/// Serialize, stamp the edited marker, and replace the target atomically.
pub fn save_document_atomic(doc: &mut UiDocument, path: impl AsRef<Path>) -> Result<(), String> {
    let path = path.as_ref();
    doc.generated_at = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    doc.tool = EDITED_TOOL.to_owned();
    let json = serde_json::to_string_pretty(doc).map_err(|e| format!("序列化布局失败：{e}"))?;
    write_atomic(path, json.as_bytes())
        .map_err(|e| format!("写入布局失败（{}）：{e}", path.display()))
}

fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension(format!(
        "{}.tmp",
        path.extension().and_then(|s| s.to_str()).unwrap_or("json")
    ));
    {
        let mut file = fs::File::create(&tmp)?;
        use std::io::Write;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn sample() -> UiDocument {
        let mut child = UiNode {
            x: 10,
            y: 20,
            width: 50,
            height: 40,
            abs_x: 110,
            abs_y: 220,
            ..Default::default()
        };
        child.offset_x = 0;
        let mut root = UiNode {
            width: 800,
            height: 600,
            visible: true,
            ..Default::default()
        };
        // library offset: abs - parent_abs - x = 10, 20
        root.children.push(child);
        let mut doc = UiDocument::new(root);
        doc.prepare();
        doc
    }

    #[test]
    fn defaults_match_csharp_model() {
        let node = UiNode::default();
        assert_eq!(node.index, -1);
        assert_eq!(node.opacity, 1.0);
        assert_eq!(node.library, "");
    }

    #[test]
    fn prepare_and_move_preserve_library_offset() {
        let mut doc = sample();
        let child = vec![0usize];
        assert_eq!(doc.node(&child).unwrap().offset_x, 100);
        assert_eq!(doc.node(&child).unwrap().offset_y, 200);
        doc.set_relative(&child, 15, 25);
        assert_eq!(doc.node(&child).unwrap().abs_x, 115);
        assert_eq!(doc.node(&child).unwrap().abs_y, 225);
        doc.move_to(&child, 300, 400);
        let n = doc.node(&child).unwrap();
        assert_eq!((n.x, n.y, n.abs_x, n.abs_y), (200, 200, 300, 400));
    }

    #[test]
    fn parent_move_moves_descendants() {
        let mut doc = sample();
        let child = vec![0usize];
        doc.set_relative(&[], 5, 7);
        assert_eq!(
            (doc.node(&[]).unwrap().abs_x, doc.node(&[]).unwrap().abs_y),
            (5, 7)
        );
        assert_eq!(
            (
                doc.node(&child).unwrap().abs_x,
                doc.node(&child).unwrap().abs_y
            ),
            (115, 227)
        );
    }

    #[test]
    fn save_roundtrip_sets_marker_and_keeps_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Scene@1024x768.json");
        let mut doc = sample();
        doc.scene.children[0].library = "Prguse".into();
        doc.scene.children[0].library_file = "Data\\Prguse.Lib".into();
        doc.scene.children[0].index = 1084;
        save_document_atomic(&mut doc, &path).unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        assert!(raw.contains(EDITED_MARKER));
        assert!(raw.contains("\"index\": 1084"));
        let loaded = load_document(&path).unwrap();
        assert_eq!(loaded.scene.children[0].library, "Prguse");
        assert_eq!(loaded.scene.children[0].index, 1084);
        assert_eq!(loaded.scene.children[0].offset_x, 100);
        assert_eq!(loaded.tool, EDITED_TOOL);
    }

    #[test]
    fn anchors_follow_csharp_rules() {
        let mut doc = UiDocument::new(UiNode {
            width: 100,
            height: 100,
            children: vec![
                UiNode {
                    x: 0,
                    y: 20,
                    width: 10,
                    height: 10,
                    ..Default::default()
                },
                UiNode {
                    x: 90,
                    y: 20,
                    width: 10,
                    height: 10,
                    ..Default::default()
                },
                UiNode {
                    x: 45,
                    y: 45,
                    width: 10,
                    height: 10,
                    ..Default::default()
                },
            ],
            ..Default::default()
        });
        doc.update_anchors();
        assert_eq!(doc.scene.children[0].anchor_h, "start");
        assert_eq!(doc.scene.children[1].anchor_h, "end");
        assert_eq!(doc.scene.children[2].anchor_h, "center");
        assert_eq!(doc.scene.children[2].anchor_v, "center");
    }
}
