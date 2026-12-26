//! Editing rules shared by the property panel, drag handling and self-test.

use crate::model::{NodeId, UiDocument};

/// Fields the client overlay really applies and the property panel can edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    X,
    Y,
    Width,
    Height,
    Index,
}

/// Apply a property-panel input.  Width/height clamp to >= 0 and the frame
/// index clamps to >= -1, matching `UiEdit.Apply` in the C# editor.
pub fn apply(doc: &mut UiDocument, id: &[usize], field: Field, value: i32) -> bool {
    let Some(node) = doc.node(id) else {
        return false;
    };
    match field {
        Field::X => {
            if node.x == value {
                return false;
            }
            let y = node.y;
            doc.set_relative(id, value, y);
            true
        }
        Field::Y => {
            if node.y == value {
                return false;
            }
            let x = node.x;
            doc.set_relative(id, x, value);
            true
        }
        Field::Width => {
            let value = value.max(0);
            let Some(node) = doc.node_mut(id) else {
                return false;
            };
            if node.width == value {
                return false;
            }
            node.width = value;
            true
        }
        Field::Height => {
            let value = value.max(0);
            let Some(node) = doc.node_mut(id) else {
                return false;
            };
            if node.height == value {
                return false;
            }
            node.height = value;
            true
        }
        Field::Index => {
            let value = value.max(-1);
            let Some(node) = doc.node_mut(id) else {
                return false;
            };
            if node.index == value {
                return false;
            }
            node.index = value;
            true
        }
    }
}

/// Snap a coordinate on drag.  C# uses `Math.Round` (ties-to-even).
pub fn snap(value: i32, step: i32) -> i32 {
    if step <= 1 {
        return value;
    }
    ((value as f64 / step as f64).round_ties_even() as i32) * step
}

pub fn id_with_child(id: &[usize], child: usize) -> NodeId {
    let mut out = Vec::with_capacity(id.len() + 1);
    out.extend_from_slice(id);
    out.push(child);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::UiNode;

    fn doc() -> UiDocument {
        let mut d = UiDocument::new(UiNode {
            width: 800,
            height: 600,
            children: vec![UiNode {
                x: 10,
                y: 20,
                width: 100,
                height: 40,
                abs_x: 110,
                abs_y: 120,
                index: 3,
                visible: true,
                ..Default::default()
            }],
            ..Default::default()
        });
        d.prepare();
        d
    }

    #[test]
    fn width_and_height_clamp_to_zero() {
        let mut d = doc();
        let id = vec![0usize];
        assert!(apply(&mut d, &id, Field::Height, -5));
        assert_eq!(d.node(&id).unwrap().height, 0);
        assert!(!apply(&mut d, &id, Field::Height, -7));
    }

    #[test]
    fn index_clamps_to_minus_one_and_same_value_is_noop() {
        let mut d = doc();
        let id = vec![0usize];
        assert!(apply(&mut d, &id, Field::Index, 42));
        assert!(!apply(&mut d, &id, Field::Index, 42));
        assert!(apply(&mut d, &id, Field::Index, -9));
        assert_eq!(d.node(&id).unwrap().index, -1);
    }

    #[test]
    fn x_edit_keeps_offset_and_moves_children() {
        let mut d = doc();
        let id = vec![0usize];
        assert_eq!(d.node(&id).unwrap().offset_x, 100);
        assert!(apply(&mut d, &id, Field::X, 17));
        assert_eq!(d.node(&id).unwrap().abs_x, 117);
        assert_eq!(d.node(&id).unwrap().offset_x, 100);
    }

    #[test]
    fn snap_matches_banker_rounding() {
        assert_eq!(snap(4, 8), 0);
        assert_eq!(snap(12, 8), 16);
        assert_eq!(snap(-4, 8), 0);
        assert_eq!(snap(7, 1), 7);
    }
}
