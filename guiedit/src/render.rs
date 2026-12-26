//! Software compositor used by `--shot` and status counters.
//!
//! It mirrors `GuiEdit\UiRenderer.cs`: draw back colour, image, text, text box,
//! border, optional frame, then children.  Positions and sizes come straight
//! from the dump; no layout inference is performed.

use crate::library::{Frame, LibStore};
use crate::model::{NodeId, UiDocument, UiNode};
use crate::text::{self, FontBank, FontSpec, TextRect};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone)]
pub struct RenderOptions<'a> {
    pub store: Option<&'a LibStore>,
    pub show_hidden: bool,
    pub show_frames: bool,
    pub show_grid: bool,
    pub selected: Option<&'a [usize]>,
    pub only_root: Option<&'a [usize]>,
    pub isolate: Option<&'a [usize]>,
}

impl Default for RenderOptions<'_> {
    fn default() -> Self {
        Self {
            store: None,
            show_hidden: true,
            show_frames: false,
            show_grid: false,
            selected: None,
            only_root: None,
            isolate: None,
        }
    }
}

impl<'a> RenderOptions<'a> {
    /// Isolate wins over the panel filter; otherwise the whole scene is drawn.
    pub fn render_root<'b>(&self, scene: &'b [usize]) -> &'b [usize]
    where
        'a: 'b,
    {
        if let Some(id) = self.isolate {
            id
        } else if let Some(id) = self.only_root {
            id
        } else {
            scene
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    pub images: usize,
    pub missing: usize,
    pub texts: usize,
    pub nodes: usize,
}

#[derive(Clone, Debug)]
pub struct Rendered {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<u8>,
    pub counters: Counters,
}

/// Render a document into a straight-alpha RGBA canvas with the C# shot
/// background colour (60, 60, 64).
pub fn render_document(doc: &UiDocument, options: &RenderOptions<'_>) -> Rendered {
    let width = doc.scene.width.max(1);
    let height = doc.scene.height.max(1);
    let mut pixels = vec![0u8; width as usize * height as usize * 4];
    for px in pixels.as_chunks_mut::<4>().0 {
        px.copy_from_slice(&[60, 60, 64, 255]);
    }
    let mut state = RenderState {
        doc,
        options,
        canvas: &mut pixels,
        canvas_w: width,
        canvas_h: height,
        counters: Counters::default(),
        fonts: FontBank::new(options.store.map(|s| s.client_root())),
        frame_cache: HashMap::new(),
    };
    let scene_id: &[usize] = &[];
    let root = options.render_root(scene_id);
    state.render_node(root);
    let counters = Counters {
        nodes: state.count_nodes(root),
        ..state.counters
    };
    Rendered {
        width,
        height,
        pixels,
        counters,
    }
}

/// Render only a subtree starting at `root` (used by the canvas).
pub fn render_subtree(doc: &UiDocument, root: &[usize], options: &RenderOptions<'_>) -> Rendered {
    let width = doc.scene.width.max(1);
    let height = doc.scene.height.max(1);
    let mut pixels = vec![0u8; width as usize * height as usize * 4];
    for px in pixels.as_chunks_mut::<4>().0 {
        px.copy_from_slice(&[60, 60, 64, 255]);
    }
    let mut state = RenderState {
        doc,
        options,
        canvas: &mut pixels,
        canvas_w: width,
        canvas_h: height,
        counters: Counters::default(),
        fonts: FontBank::new(options.store.map(|s| s.client_root())),
        frame_cache: HashMap::new(),
    };
    state.render_node(root);
    let counters = Counters {
        nodes: state.count_nodes(root),
        ..state.counters
    };
    Rendered {
        width,
        height,
        pixels,
        counters,
    }
}

struct RenderState<'a, 'b> {
    doc: &'a UiDocument,
    options: &'a RenderOptions<'b>,
    canvas: &'a mut [u8],
    canvas_w: i32,
    canvas_h: i32,
    counters: Counters,
    fonts: FontBank,
    frame_cache: HashMap<(String, i32), Option<Arc<Frame>>>,
}

impl RenderState<'_, '_> {
    fn count_nodes(&self, id: &[usize]) -> usize {
        self.doc.count_nodes(id)
    }

    fn render_node(&mut self, id: &[usize]) {
        let Some(node) = self.doc.node(id) else {
            return;
        };
        if !node.visible && !self.options.show_hidden {
            return;
        }
        self.draw_back_colour(node);
        self.draw_image(node);
        self.draw_text(node);
        self.draw_text_box(node);
        self.draw_border(node);
        if self.options.show_frames {
            self.draw_frame(node);
        }
        for child_idx in 0..node.children.len() {
            let mut child_id = id.to_vec();
            child_id.push(child_idx);
            self.render_node(&child_id);
        }
        if self.options.selected == Some(id) {
            draw_selection(self.canvas, self.canvas_w, self.canvas_h, node);
        }
    }

    fn draw_back_colour(&mut self, node: &UiNode) {
        let colour = parse_colour(&node.back_colour);
        if colour[3] == 0 || node.width <= 0 || node.height <= 0 {
            return;
        }
        let colour = apply_opacity(colour, node.opacity);
        fill_rect(
            self.canvas,
            self.canvas_w,
            self.canvas_h,
            node.abs_x,
            node.abs_y,
            node.width,
            node.height,
            colour,
        );
    }

    fn draw_image(&mut self, node: &UiNode) {
        if node.index < 0 || (node.library.is_empty() && node.library_file.is_empty()) {
            return;
        }
        self.counters.images += 1;
        let frame = self.frame_for(node);
        let Some(frame) = frame else {
            self.counters.missing += 1;
            let w = node.width.max(8);
            let h = node.height.max(8);
            fill_rect(
                self.canvas,
                self.canvas_w,
                self.canvas_h,
                node.abs_x,
                node.abs_y,
                w,
                h,
                [255, 0, 0, 90],
            );
            return;
        };
        let alpha = node.opacity.clamp(0.0, 1.0);
        blend_frame(
            self.canvas,
            self.canvas_w,
            self.canvas_h,
            &frame,
            node.abs_x,
            node.abs_y,
            alpha,
        );
    }

    fn frame_for(&mut self, node: &UiNode) -> Option<Arc<Frame>> {
        let store = self.options.store?;
        let lib = store.get(&node.library_file, &node.library)?;
        let key = (lib.key().to_owned(), node.index);
        if let Some(hit) = self.frame_cache.get(&key) {
            return hit.clone();
        }
        let decoded = lib.decode(node.index).map(Arc::new);
        self.frame_cache.insert(key, decoded.clone());
        decoded
    }

    fn draw_text(&mut self, node: &UiNode) {
        if node.text.is_empty() || node.font.is_empty() {
            return;
        }
        self.counters.texts += 1;
        let mut colour = parse_colour(&node.fore_colour);
        if colour[3] == 0 {
            colour = [255, 255, 255, 255];
        }
        let spec = text::parse_font(&node.font);
        let flags = if node.draw_format != 0 {
            node.draw_format
        } else {
            0x10000
        };
        let rect = TextRect {
            x: node.abs_x,
            y: node.abs_y,
            w: node.width.max(1),
            h: node.height.max(1),
        };
        if node.outline {
            let mut outline = parse_colour(&node.outline_colour);
            if outline[3] == 0 {
                outline = [0, 0, 0, 255];
            }
            for (dx, dy) in [(1, 0), (0, 1), (2, 1), (1, 2)] {
                let r = TextRect {
                    x: rect.x + dx,
                    y: rect.y + dy,
                    ..rect
                };
                text::draw_text(
                    self.canvas,
                    self.canvas_w,
                    self.canvas_h,
                    r,
                    &node.text,
                    &spec,
                    flags,
                    outline,
                    &mut self.fonts,
                );
            }
        }
        text::draw_text(
            self.canvas,
            self.canvas_w,
            self.canvas_h,
            rect,
            &node.text,
            &spec,
            flags,
            colour,
            &mut self.fonts,
        );
    }

    fn draw_text_box(&mut self, node: &UiNode) {
        if !node.is_text_box || node.width <= 0 || node.height <= 0 {
            return;
        }
        let back = parse_colour(&node.back_colour);
        fill_rect(
            self.canvas,
            self.canvas_w,
            self.canvas_h,
            node.abs_x,
            node.abs_y,
            node.width,
            node.height,
            back,
        );
        let border = if node.border {
            parse_colour(&node.border_colour)
        } else {
            [120, 120, 120, 255]
        };
        draw_rect_outline(
            self.canvas,
            self.canvas_w,
            self.canvas_h,
            node.abs_x,
            node.abs_y,
            (node.width - 1).max(0),
            (node.height - 1).max(0),
            border,
        );
    }

    fn draw_border(&mut self, node: &UiNode) {
        if !node.border {
            return;
        }
        let mut colour = parse_colour(&node.border_colour);
        if colour[3] == 0 {
            colour = [0, 0, 0, 255];
        }
        draw_rect_outline(
            self.canvas,
            self.canvas_w,
            self.canvas_h,
            node.abs_x,
            node.abs_y,
            (node.width - 1).max(0),
            (node.height - 1).max(0),
            colour,
        );
    }

    fn draw_frame(&mut self, node: &UiNode) {
        if node.width <= 0 || node.height <= 0 {
            return;
        }
        let colour = if node.not_control {
            [255, 180, 0, 90]
        } else {
            [0, 150, 255, 90]
        };
        draw_rect_outline(
            self.canvas,
            self.canvas_w,
            self.canvas_h,
            node.abs_x,
            node.abs_y,
            node.width - 1,
            node.height - 1,
            colour,
        );
    }
}

/// Parse `#AARRGGBB` (or bare hex) like `UiRenderer.ParseColour`.
pub fn parse_colour(value: &str) -> [u8; 4] {
    if value.is_empty() {
        return [0, 0, 0, 0];
    }
    let hex = value.strip_prefix('#').unwrap_or(value);
    match u32::from_str_radix(hex, 16) {
        Ok(argb) => [
            ((argb >> 16) & 0xff) as u8,
            ((argb >> 8) & 0xff) as u8,
            (argb & 0xff) as u8,
            ((argb >> 24) & 0xff) as u8,
        ],
        Err(_) => [0, 0, 0, 0],
    }
}

fn apply_opacity(mut colour: [u8; 4], opacity: f32) -> [u8; 4] {
    if opacity < 0.999 {
        colour[3] = (colour[3] as f32 * opacity.clamp(0.0, 1.0)).round() as u8;
    }
    colour
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn fill_rect(
    canvas: &mut [u8],
    canvas_w: i32,
    canvas_h: i32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    colour: [u8; 4],
) {
    if w <= 0 || h <= 0 || colour[3] == 0 {
        return;
    }
    let x0 = x.max(0);
    let y0 = y.max(0);
    let x1 = (x + w).min(canvas_w);
    let y1 = (y + h).min(canvas_h);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    if colour[3] == 255 {
        for py in y0..y1 {
            let row = ((py as usize) * canvas_w as usize) * 4;
            for px in x0..x1 {
                let idx = row + px as usize * 4;
                canvas[idx..idx + 4].copy_from_slice(&colour);
            }
        }
        return;
    }
    for py in y0..y1 {
        for px in x0..x1 {
            let idx = ((py * canvas_w + px) * 4) as usize;
            blend_rgba(&mut canvas[idx..idx + 4], colour, colour[3] as f32 / 255.0);
        }
    }
}

#[inline]
fn blend_rgba(dst: &mut [u8], src: [u8; 4], alpha: f32) {
    let a = (src[3] as f32 / 255.0 * alpha).clamp(0.0, 1.0);
    if a <= 0.0 {
        return;
    }
    let inv = 1.0 - a;
    for c in 0..3 {
        dst[c] = (src[c] as f32 * a + dst[c] as f32 * inv).round() as u8;
    }
    dst[3] = (255.0 * a + dst[3] as f32 * inv).round() as u8;
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_rect_outline(
    canvas: &mut [u8],
    canvas_w: i32,
    canvas_h: i32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    colour: [u8; 4],
) {
    if colour[3] == 0 {
        return;
    }
    fill_rect(canvas, canvas_w, canvas_h, x, y, w.max(1), 1, colour);
    fill_rect(canvas, canvas_w, canvas_h, x, y + h, w.max(1), 1, colour);
    fill_rect(canvas, canvas_w, canvas_h, x, y, 1, h.max(1), colour);
    fill_rect(canvas, canvas_w, canvas_h, x + w, y, 1, h.max(1), colour);
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn blend_frame(
    canvas: &mut [u8],
    canvas_w: i32,
    canvas_h: i32,
    frame: &Frame,
    x: i32,
    y: i32,
    opacity: f32,
) {
    let fw = frame.width as i32;
    let fh = frame.height as i32;
    let x0 = x.max(0);
    let y0 = y.max(0);
    let x1 = (x + fw).min(canvas_w);
    let y1 = (y + fh).min(canvas_h);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let opacity = opacity.clamp(0.0, 1.0);
    for py in y0..y1 {
        let fy = (py - y) as usize;
        for px in x0..x1 {
            let fx = (px - x) as usize;
            let sidx = (fy * frame.width as usize + fx) * 4;
            let src = [
                frame.pixels[sidx],
                frame.pixels[sidx + 1],
                frame.pixels[sidx + 2],
                frame.pixels[sidx + 3],
            ];
            if src[3] == 0 {
                continue;
            }
            let didx = ((py * canvas_w + px) * 4) as usize;
            let coverage = opacity * (src[3] as f32 / 255.0);
            blend_rgba(
                &mut canvas[didx..didx + 4],
                [src[0], src[1], src[2], 255],
                coverage,
            );
        }
    }
}

fn draw_selection(canvas: &mut [u8], cw: i32, ch: i32, node: &UiNode) {
    let x = node.abs_x;
    let y = node.abs_y;
    let w = node.width.max(1);
    let h = node.height.max(1);
    let cyan = [0, 255, 255, 255];
    // Dashed outline, 4 on / 4 off.
    let mut t = 0;
    while t < w {
        let seg = t.min(w - t).min(4);
        fill_rect(canvas, cw, ch, x + t, y, seg, 1, cyan);
        fill_rect(canvas, cw, ch, x + t, y + h, seg, 1, cyan);
        t += 8;
    }
    let mut t = 0;
    while t < h {
        let seg = t.min(h - t).min(4);
        fill_rect(canvas, cw, ch, x, y + t, 1, seg, cyan);
        fill_rect(canvas, cw, ch, x + w, y + t, 1, seg, cyan);
        t += 8;
    }
    fill_rect(canvas, cw, ch, x - 2, y - 2, 5, 5, cyan);
    fill_rect(canvas, cw, ch, x + w - 3, y + h - 3, 5, 5, cyan);
}

/// Hit-test against the drawn subtree; deepest child at the point wins, hidden
/// nodes are skipped when `include_hidden` is false.
pub fn hit_test(
    doc: &UiDocument,
    root: &[usize],
    point: (i32, i32),
    include_hidden: bool,
) -> Option<NodeId> {
    let node = doc.node(root)?;
    if !node.visible && !include_hidden {
        return None;
    }
    for (i, _) in node.children.iter().enumerate().rev() {
        let mut child = root.to_vec();
        child.push(i);
        if let Some(hit) = hit_test(doc, &child, point, include_hidden) {
            return Some(hit);
        }
    }
    if node.width <= 0 || node.height <= 0 {
        return None;
    }
    let inside = point.0 >= node.abs_x
        && point.1 >= node.abs_y
        && point.0 < node.abs_x + node.width
        && point.1 < node.abs_y + node.height;
    inside.then(|| root.to_vec())
}

/// GUI status helper: walk a subtree and count image nodes plus structural
/// totals without decoding anything.  The GUI adds real missing counts for
/// libraries/frames that could not be opened.
pub fn structural_counters(doc: &UiDocument, root: &[usize]) -> Counters {
    let mut counters = Counters::default();
    count_structural(doc, root, &mut counters);
    counters
}

fn count_structural(doc: &UiDocument, id: &[usize], counters: &mut Counters) {
    let Some(node) = doc.node(id) else {
        return;
    };
    counters.nodes += 1;
    if node.index >= 0 && (!node.library.is_empty() || !node.library_file.is_empty()) {
        counters.images += 1;
    }
    if !node.text.is_empty() && !node.font.is_empty() {
        counters.texts += 1;
    }
    for i in 0..node.children.len() {
        let mut child = id.to_vec();
        child.push(i);
        count_structural(doc, &child, counters);
    }
}

#[allow(dead_code)]
fn _font_spec_used(_: &FontSpec) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_argb_hex_like_csharp() {
        assert_eq!(parse_colour("#FFFF00FF"), [255, 0, 255, 255]);
        assert_eq!(parse_colour("#80FF0000"), [255, 0, 0, 128]);
        assert_eq!(parse_colour(""), [0, 0, 0, 0]);
        assert_eq!(parse_colour("not-a-colour"), [0, 0, 0, 0]);
    }

    #[test]
    fn hit_test_prefers_deepest_child_and_bounds_are_half_open() {
        let mut doc = UiDocument::new(UiNode {
            width: 100,
            height: 100,
            visible: true,
            children: vec![UiNode {
                x: 10,
                y: 10,
                width: 20,
                height: 20,
                abs_x: 10,
                abs_y: 10,
                visible: true,
                ..Default::default()
            }],
            ..Default::default()
        });
        doc.prepare();
        assert_eq!(hit_test(&doc, &[], (15, 15), true), Some(vec![0]));
        assert_eq!(hit_test(&doc, &[], (10, 30), true), Some(vec![]));
        assert_eq!(hit_test(&doc, &[], (100, 99), true), None);
        doc.scene.children[0].visible = false;
        assert_eq!(hit_test(&doc, &[], (15, 15), false), Some(vec![]));
        assert_eq!(hit_test(&doc, &[], (15, 15), true), Some(vec![0]));
    }

    #[test]
    fn render_counts_and_draws_without_libraries() {
        let doc = UiDocument::new(UiNode {
            width: 32,
            height: 24,
            visible: true,
            children: vec![UiNode {
                abs_x: 2,
                abs_y: 3,
                width: 8,
                height: 8,
                visible: true,
                index: 0,
                library: "Prguse".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        let rendered = render_document(&doc, &RenderOptions::default());
        assert_eq!(rendered.pixels.len(), 32 * 24 * 4);
        assert_eq!(rendered.counters.images, 1);
        assert_eq!(rendered.counters.missing, 1);
        assert_eq!(rendered.counters.nodes, 2);
        // Background pixel untouched, missing image painted translucent red.
        assert_eq!(&rendered.pixels[..4], &[60, 60, 64, 255]);
        let idx = ((3 * 32) + 2) * 4;
        assert!(rendered.pixels[idx] > rendered.pixels[idx + 1]);
    }

    #[test]
    fn real_login_dump_renders_with_zero_missing_images() {
        let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../Crystal/Build/Client/Debug");
        let scene = base.join("UiDump/LoginScene@1024x768.json");
        if !scene.is_file() || !base.join("Data/ChrSel.Lib").is_file() {
            return;
        }
        let doc = crate::load_document(&scene).expect("load real LoginScene dump");
        let store = LibStore::new(&base);
        let options = RenderOptions {
            store: Some(&store),
            show_hidden: true,
            show_frames: false,
            show_grid: false,
            selected: None,
            only_root: None,
            isolate: None,
        };
        let rendered = render_document(&doc, &options);
        assert_eq!((rendered.width, rendered.height), (1024, 768));
        assert_eq!(
            rendered.counters,
            Counters {
                images: 11,
                missing: 0,
                texts: 1,
                nodes: 20
            }
        );
        assert!(rendered.pixels.len() == 1024 * 768 * 4);
    }
}
