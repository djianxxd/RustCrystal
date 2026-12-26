//! Chinese display names for dump field names and control types.
//! Port of `GuiEdit\UiNames.cs`; tables are generated from the C# source.

use crate::model::UiNode;
use crate::names_data::{EXACT_NAMES, TYPE_NAMES, WORDS};

fn lookup<'a>(table: &[(&'a str, &'a str)], key: &str, ignore_case: bool) -> Option<&'a str> {
    table.iter().find_map(|(k, v)| {
        if if ignore_case {
            k.eq_ignore_ascii_case(key)
        } else {
            *k == key
        } {
            Some(*v)
        } else {
            None
        }
    })
}

pub fn type_name(kind: &str) -> String {
    if kind.is_empty() {
        return "控件".to_owned();
    }
    if let Some(v) = lookup(TYPE_NAMES, kind, true) {
        return v.to_owned();
    }
    translate_words(&remove_mir_prefix(kind))
}

pub fn control_name(node: &UiNode) -> String {
    let name = node.name.trim();
    if name.is_empty() {
        return type_name(&node.kind);
    }
    if let Some(v) = lookup(EXACT_NAMES, name, true) {
        return v.to_owned();
    }
    translate_words(&remove_mir_prefix(name))
}

pub fn is_translated(node: &UiNode) -> bool {
    !node.name.is_empty() && control_name(node) != node.name
}

pub fn describe(node: &UiNode) -> String {
    format!(
        "原名：{}\n类型：{}\n路径：{}",
        if node.name.is_empty() {
            "（无）"
        } else {
            &node.name
        },
        node.kind,
        node.path
    )
}

/// Split CamelCase / underscores / digit runs and translate every known word;
/// unknown words stay verbatim.  Returns the original if nothing was known.
fn translate_words(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let tokens = split_words(text);
    if tokens.is_empty() {
        return text.to_owned();
    }
    let mut result = String::new();
    let mut translated_any = false;
    for token in tokens {
        if token.chars().all(|c| c.is_ascii_digit()) {
            if !result.is_empty() {
                result.push(' ');
            }
            result.push_str(&token);
            continue;
        }
        if let Some(piece) = lookup(WORDS, &token, true) {
            translated_any = true;
            result.push_str(piece);
        } else {
            result.push_str(&token);
        }
    }
    if translated_any {
        result
    } else {
        text.to_owned()
    }
}

/// Equivalent of `[A-Z]+(?=[A-Z][a-z])|[A-Z]?[a-z]+|[A-Z]+|\d+`.
pub(crate) fn split_words(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_ascii_digit() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            out.push(chars[start..i].iter().collect());
        } else if c.is_ascii_uppercase() {
            let start = i;
            if i + 1 < chars.len() && chars[i + 1].is_ascii_lowercase() {
                i += 2;
                while i < chars.len() && chars[i].is_ascii_lowercase() {
                    i += 1;
                }
            } else {
                let mut end = i;
                while end < chars.len() && chars[end].is_ascii_uppercase() {
                    end += 1;
                }
                // `[A-Z]+(?=[A-Z][a-z])`: leave the last capital for the
                // following `[A-Z]?[a-z]+` token (HTMLButton -> HTML + Button).
                if end < chars.len() && chars[end].is_ascii_lowercase() && end - i >= 2 {
                    i = end - 1;
                } else {
                    i = end;
                }
            }
            out.push(chars[start..i].iter().collect());
        } else if c.is_ascii_lowercase() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_lowercase() {
                i += 1;
            }
            out.push(chars[start..i].iter().collect());
        } else {
            // Non-ASCII text outside the C# regex's alphabet is ignored;
            // the caller gets no tokens and falls back to the original.
            i += 1;
        }
    }
    out
}

fn remove_mir_prefix(name: &str) -> String {
    if name.len() > 3
        && name[..3].eq_ignore_ascii_case("Mir")
        && name.as_bytes()[3].is_ascii_uppercase()
    {
        name[3..].to_owned()
    } else {
        name.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(name: &str, kind: &str) -> UiNode {
        UiNode {
            name: name.into(),
            kind: kind.into(),
            ..Default::default()
        }
    }

    #[test]
    fn matches_csharp_selftest_expectations() {
        assert_eq!(type_name("MirButton"), "按钮");
        assert_eq!(type_name("FooZzzControl"), "FooZzz控件");
        assert_eq!(control_name(&node("OKButton", "MirButton")), "确定按钮");
        assert_eq!(control_name(&node("NameLabel", "MirLabel")), "名称");
        assert_eq!(control_name(&node("MirLabel_2", "MirLabel")), "标签 2");
        assert_eq!(control_name(&node("Xyzzy", "MirControl")), "Xyzzy");
        assert_eq!(control_name(&node("_login", "LoginDialog")), "登录框");
        assert_eq!(type_name("MicroOverlayControl"), "微端浮层");
    }
}
