//! Publish an edited layout (plus its baseline) to `<client>\Data\UI`.

use std::fs;
use std::path::{Path, PathBuf};

pub fn looks_like_client_root(client_root: &Path) -> bool {
    client_root.join("Client.exe").is_file() || client_root.join("Client.dll").is_file()
}

/// Copy `<scene>.json` and its optional `<scene>.orig.json` baseline.
/// Returns the published scene path.
pub fn publish(scene_file: &Path, client_root: &Path) -> Result<PathBuf, String> {
    if !scene_file.is_file() {
        return Err(format!("布局文件不存在：{}", scene_file.display()));
    }
    if !client_root.is_dir() {
        return Err(format!("客户端目录不存在：{}", client_root.display()));
    }
    let folder = client_root.join("Data").join("UI");
    fs::create_dir_all(&folder).map_err(|e| format!("创建发布目录失败：{e}"))?;
    let file_name = scene_file
        .file_name()
        .ok_or_else(|| "场景文件名无效".to_owned())?;
    let target = folder.join(file_name);
    fs::copy(scene_file, &target).map_err(|e| format!("发布布局失败：{e}"))?;
    if let Some(baseline_name) = baseline_name(scene_file) {
        let baseline = scene_file
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(&baseline_name);
        if baseline.is_file() {
            fs::copy(&baseline, folder.join(&baseline_name))
                .map_err(|e| format!("发布基线失败：{e}"))?;
        }
    }
    Ok(target)
}

/// `<stem>.orig.json`, matching `Path.GetFileNameWithoutExtension(file) + ".orig.json"`.
pub fn baseline_name(scene_file: &Path) -> Option<String> {
    scene_file
        .file_stem()
        .map(|s| format!("{}.orig.json", s.to_string_lossy()))
}

pub fn baseline_path(scene_file: &Path) -> PathBuf {
    let parent = scene_file.parent().unwrap_or_else(|| Path::new("."));
    parent.join(baseline_name(scene_file).unwrap_or_else(|| "scene.orig.json".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_scene_and_baseline_into_data_ui() {
        let dir = tempfile::tempdir().unwrap();
        let src_dir = dir.path().join("src");
        let client = dir.path().join("client");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(client.join("Data")).unwrap();
        fs::write(client.join("Client.exe"), b"exe").unwrap();
        let scene = src_dir.join("LoginScene@1024x768.json");
        let baseline = src_dir.join("LoginScene@1024x768.orig.json");
        fs::write(&scene, b"{\"edited\":true}").unwrap();
        fs::write(&baseline, b"{\"original\":true}").unwrap();
        assert!(looks_like_client_root(&client));
        let target = publish(&scene, &client).unwrap();
        assert_eq!(
            target,
            client
                .join("Data")
                .join("UI")
                .join("LoginScene@1024x768.json")
        );
        assert_eq!(fs::read(&target).unwrap(), b"{\"edited\":true}");
        let published_base = client
            .join("Data")
            .join("UI")
            .join("LoginScene@1024x768.orig.json");
        assert_eq!(fs::read(published_base).unwrap(), b"{\"original\":true}");
    }

    #[test]
    fn missing_baseline_is_optional() {
        let dir = tempfile::tempdir().unwrap();
        let scene = dir.path().join("Scene.json");
        fs::write(&scene, b"{}").unwrap();
        let target = publish(&scene, dir.path()).unwrap();
        assert!(target.is_file());
        assert!(!dir
            .path()
            .join("Data")
            .join("UI")
            .join("Scene.orig.json")
            .exists());
    }
}
