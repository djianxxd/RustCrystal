//! Minimal INI reader/editor compatible with the original `IniDocument.cs` and
//! `IniFileEditor` in MicroGateway.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::Path;

#[derive(Debug, Clone, Default)]
pub struct IniDocument {
    values: HashMap<String, String>,
}

impl IniDocument {
    pub fn load(path: &Path) -> Self {
        let mut document = Self::default();
        let Ok(text) = fs::read_to_string(path) else {
            return document;
        };
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let mut section = String::new();

        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
                continue;
            }
            if let Some(rest) = line.strip_prefix('[') {
                if let Some(close) = rest.find(']') {
                    if close > 0 {
                        section = rest[..close].trim().to_string();
                    }
                }
                continue;
            }
            let Some(separator) = line.find('=') else {
                continue;
            };
            if separator == 0 {
                continue;
            }
            let key = line[..separator].trim();
            if key.is_empty() {
                continue;
            }
            let mut value = line[separator + 1..].trim();
            if value.len() > 1 && value.starts_with('"') && value.ends_with('"') {
                value = &value[1..value.len() - 1];
            }
            document.values.insert(
                format!("{}\0{}", section.to_lowercase(), key.to_lowercase()),
                value.to_string(),
            );
        }
        document
    }

    pub fn get_string(&self, section: &str, key: &str, default: &str) -> String {
        let section_key = format!("{}\0{}", section.to_lowercase(), key.to_lowercase());
        if let Some(value) = self.values.get(&section_key) {
            return value.clone();
        }
        let top_key = format!("\0{}", key.to_lowercase());
        self.values
            .get(&top_key)
            .cloned()
            .unwrap_or_else(|| default.to_string())
    }

    pub fn get_i32(&self, section: &str, key: &str, default: i32) -> i32 {
        self.get_string(section, key, "")
            .trim()
            .parse::<i32>()
            .unwrap_or(default)
    }

    pub fn get_i64(&self, section: &str, key: &str, default: i64) -> i64 {
        self.get_string(section, key, "")
            .trim()
            .parse::<i64>()
            .unwrap_or(default)
    }

    pub fn get_bool(&self, section: &str, key: &str, default: bool) -> bool {
        let value = self.get_string(section, key, "");
        let trimmed = value.trim();
        match trimmed.to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => true,
            "0" | "false" | "no" | "off" => false,
            _ => default,
        }
    }
}

#[derive(Debug, Clone)]
pub struct IniEntry {
    pub section: String,
    pub key: String,
    pub value: String,
}

impl IniEntry {
    pub fn new(section: &str, key: &str, value: impl Into<String>) -> Self {
        Self {
            section: section.to_string(),
            key: key.to_string(),
            value: value.into(),
        }
    }
}

/// In-place INI update: existing keys are rewritten, missing keys are inserted
/// at the end of their section, and missing sections are appended. Comments,
/// blank lines, unknown keys and section order are preserved.
pub fn update_ini_file(path: &Path, entries: &[IniEntry]) -> io::Result<()> {
    if entries.is_empty() {
        return Ok(());
    }
    let mut lines: Vec<String> = match fs::read_to_string(path) {
        Ok(text) => text
            .trim_start_matches('\u{feff}')
            .lines()
            .map(ToString::to_string)
            .collect(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error),
    };

    let mut sections = find_sections(&lines);
    let mut missing: Vec<&IniEntry> = Vec::new();

    for entry in entries {
        let Some(range) = sections.get(&entry.section.to_lowercase()).cloned() else {
            missing.push(entry);
            continue;
        };
        if let Some(index) = find_key_line(&lines, &range, &entry.key) {
            lines[index] = format!("{}={}", entry.key, entry.value);
        } else {
            missing.push(entry);
        }
    }

    for entry in &missing {
        let section_key = entry.section.to_lowercase();
        if let Some(range) = sections.get_mut(&section_key) {
            let insert_at = range.last_line_index + 1;
            lines.insert(insert_at, format!("{}={}", entry.key, entry.value));
            range.last_line_index += 1;
        }
    }

    let mut missing_sections: Vec<&str> = Vec::new();
    for entry in &missing {
        if sections.contains_key(&entry.section.to_lowercase()) {
            continue;
        }
        if !missing_sections
            .iter()
            .any(|name| name.eq_ignore_ascii_case(&entry.section))
        {
            missing_sections.push(&entry.section);
        }
    }

    for section in missing_sections {
        if lines.last().is_some_and(|line| !line.trim().is_empty()) {
            lines.push(String::new());
        }
        lines.push(format!("[{section}]"));
        for entry in entries
            .iter()
            .filter(|entry| entry.section.eq_ignore_ascii_case(section))
        {
            lines.push(format!("{}={}", entry.key, entry.value));
        }
    }

    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let mut text = lines.join(if cfg!(windows) { "\r\n" } else { "\n" });
    if !text.is_empty() {
        text.push_str(if cfg!(windows) { "\r\n" } else { "\n" });
    }
    fs::write(path, text)
}

#[derive(Debug, Clone, Copy)]
struct SectionRange {
    header_index: usize,
    last_line_index: usize,
}

fn find_sections(lines: &[String]) -> HashMap<String, SectionRange> {
    let mut sections = HashMap::new();
    let mut current: Option<String> = None;

    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with(';') || trimmed.starts_with('#') {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('[') {
            if let Some(close) = rest.find(']') {
                if close > 0 {
                    let name = rest[..close].trim().to_lowercase();
                    let range = SectionRange {
                        header_index: index,
                        last_line_index: index,
                    };
                    sections.insert(name.clone(), range);
                    current = Some(name);
                }
            }
            continue;
        }
        if let Some(name) = &current {
            let range = sections.get_mut(name).expect("current section exists");
            range.last_line_index = index;
        }
    }
    sections
}

fn find_key_line(lines: &[String], range: &SectionRange, key: &str) -> Option<usize> {
    for index in (range.header_index + 1)..=range.last_line_index {
        let Some(line) = lines.get(index) else {
            continue;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with(';') || trimmed.starts_with('#') {
            continue;
        }
        let Some(separator) = trimmed.find('=') else {
            continue;
        };
        if separator == 0 {
            continue;
        }
        if trimmed[..separator].trim().eq_ignore_ascii_case(key) {
            return Some(index);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sections_quotes_comments_and_bom() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.ini");
        fs::write(
            &path,
            "\u{feff}; c\r\n[Gateway]\r\nListenUrl = \"http://127.0.0.1:9/\"\r\nMax=17\r\n[Packages]\r\nOn=yes\r\n",
        )
        .unwrap();
        let ini = IniDocument::load(&path);
        assert_eq!(
            ini.get_string("gateway", "listenurl", ""),
            "http://127.0.0.1:9/"
        );
        assert_eq!(ini.get_i64("Gateway", "max", 0), 17);
        assert!(ini.get_bool("Packages", "on", false));
    }

    #[test]
    fn editor_preserves_comments_and_updates_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.ini");
        fs::write(
            &path,
            "; top\n[Gateway]\n; c\nListenUrl=old\n\n[Packages]\nBuildZip=0\n",
        )
        .unwrap();
        update_ini_file(
            &path,
            &[
                IniEntry::new("Gateway", "ListenUrl", "new"),
                IniEntry::new("Gateway", "MaxConcurrent", "32"),
                IniEntry::new("Packages", "HashAssets", "1"),
                IniEntry::new("Extra", "A", "b"),
            ],
        )
        .unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("; top"));
        assert!(text.contains("; c"));
        assert!(text.contains("ListenUrl=new"));
        assert!(text.contains("MaxConcurrent=32"));
        assert!(text.contains("HashAssets=1"));
        assert!(text.contains("[Extra]\nA=b") || text.contains("[Extra]\r\nA=b"));
        let ini = IniDocument::load(&path);
        assert_eq!(ini.get_i32("Gateway", "MaxConcurrent", 0), 32);
    }
}
