//! On-demand build step for the "生成客户端" action.
//! Port of `GuiEdit\ClientBuilder.cs`: MSBuild first, vswhere second, dotnet last.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use walkdir::WalkDir;

const SOLUTION_FILE: &str = "Legend of Mir.sln";
const BUILD_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Clone, Debug, Default)]
pub struct BuildResult {
    pub attempted: bool,
    pub succeeded: bool,
    pub message: String,
    pub output: String,
}

pub fn find_repo_root(client_root: &Path) -> Option<PathBuf> {
    if client_root.as_os_str().is_empty() {
        return None;
    }
    let mut current = fs::canonicalize(client_root).unwrap_or_else(|_| client_root.to_path_buf());
    for _ in 0..8 {
        if current.join(SOLUTION_FILE).is_file() {
            return Some(current);
        }
        if !current.pop() {
            break;
        }
    }
    None
}

/// Rebuild only when a `.cs` / `.csproj` under `Client` or `Shared` is newer
/// than `Client.dll`.  Files under an `obj` folder are ignored like the C# code.
pub fn needs_build(client_root: &Path, repo_root: &Path) -> bool {
    if client_root.as_os_str().is_empty() || repo_root.as_os_str().is_empty() {
        return false;
    }
    let dll = client_root.join("Client.dll");
    let Ok(meta) = fs::metadata(&dll) else {
        return true;
    };
    let Ok(built) = meta.modified() else {
        return false;
    };
    for folder in [repo_root.join("Client"), repo_root.join("Shared")] {
        if !folder.is_dir() {
            continue;
        }
        for entry in WalkDir::new(&folder).into_iter().flatten() {
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();
            if path
                .components()
                .any(|c| c.as_os_str().eq_ignore_ascii_case("obj"))
            {
                continue;
            }
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            if !ext.eq_ignore_ascii_case("cs") && !ext.eq_ignore_ascii_case("csproj") {
                continue;
            }
            if let Some(modified) = entry.metadata().ok().and_then(|m| m.modified().ok()) {
                if modified > built {
                    return true;
                }
            }
        }
    }
    false
}

pub fn find_msbuild() -> String {
    let program_files = std::env::var_os("ProgramFiles")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
    let vs_root = program_files.join("Microsoft Visual Studio");
    if let Ok(versions) = fs::read_dir(&vs_root) {
        let mut version_dirs: Vec<PathBuf> = versions
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        version_dirs.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
        for version in version_dirs {
            if let Ok(editions) = fs::read_dir(&version) {
                let mut edition_dirs: Vec<PathBuf> = editions.flatten().map(|e| e.path()).collect();
                edition_dirs.sort();
                for edition in edition_dirs {
                    let msbuild = edition
                        .join("MSBuild")
                        .join("Current")
                        .join("Bin")
                        .join("MSBuild.exe");
                    if msbuild.is_file() {
                        return msbuild.to_string_lossy().into_owned();
                    }
                }
            }
        }
    }
    let pf86 = std::env::var_os("ProgramFiles(x86)")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)"));
    let vswhere = pf86
        .join("Microsoft Visual Studio")
        .join("Installer")
        .join("vswhere.exe");
    if vswhere.is_file() {
        if let Ok(output) = Command::new(&vswhere)
            .args([
                "-latest",
                "-products",
                "*",
                "-requires",
                "Microsoft.Component.MSBuild",
                "-find",
                r"MSBuild\**\Bin\MSBuild.exe",
            ])
            .output()
        {
            let text = String::from_utf8_lossy(&output.stdout);
            if let Some(first) = text.lines().map(str::trim).find(|l| !l.is_empty()) {
                let path = PathBuf::from(first);
                if path.is_file() {
                    return path.to_string_lossy().into_owned();
                }
            }
        }
    }
    "dotnet".to_owned()
}

pub fn build(client_root: &Path, force: bool) -> BuildResult {
    let mut result = BuildResult::default();
    let Some(repo_root) = find_repo_root(client_root) else {
        result.message = format!("这个客户端目录不是构建树（上面没有 {SOLUTION_FILE}），跳过编译");
        return result;
    };
    if !force && !needs_build(client_root, &repo_root) {
        result.message = "源码没有变化，客户端已是最新，跳过编译".into();
        return result;
    }
    let msbuild = find_msbuild();
    let project = repo_root.join("Client").join("Client.csproj");
    if !project.is_file() {
        result.message = format!("找不到 {}", project.display());
        return result;
    }
    result.attempted = true;
    let is_dotnet = Path::new(&msbuild)
        .file_stem()
        .is_some_and(|s| s.eq_ignore_ascii_case("dotnet"));
    let mut command = Command::new(&msbuild);
    if is_dotnet {
        command
            .arg("build")
            .arg(&project)
            .args(["-c", "Debug", "-v:m", "-nologo"]);
    } else {
        command
            .arg(&project)
            .args(["/p:Configuration=Debug", "/v:m", "/nologo"]);
    }
    command
        .current_dir(&repo_root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(err) => {
            result.message = format!("编译异常：{err}");
            return result;
        }
    };
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let out_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut pipe) = stdout_pipe {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });
    let err_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut pipe) = stderr_pipe {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if started.elapsed() > BUILD_TIMEOUT {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => break None,
        }
    };
    let mut output = String::new();
    if let Ok(bytes) = out_reader.join() {
        output.push_str(&String::from_utf8_lossy(&bytes));
    }
    if let Ok(bytes) = err_reader.join() {
        output.push_str(&String::from_utf8_lossy(&bytes));
    }
    result.output = output;
    let Some(status) = status else {
        result.message = "编译超时（5 分钟），已强制结束".into();
        return result;
    };
    result.succeeded = status.success();
    if result.succeeded {
        let tool = if Path::new(&msbuild).is_file() {
            "MSBuild"
        } else {
            "dotnet"
        };
        result.message = format!("客户端已重新编译（{tool}）");
    } else {
        let code = status.code().unwrap_or(-1);
        let tail = tail_chars(&result.output, 600);
        result.message = format!("编译失败（exit {code}）：\n{tail}");
    }
    result
}

fn tail_chars(text: &str, limit: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= limit {
        text.to_owned()
    } else {
        chars[chars.len() - limit..].iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_repo_root_and_detects_source_changes() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        let client = repo.join("Client").join("bin");
        fs::create_dir_all(&client).unwrap();
        fs::write(repo.join(SOLUTION_FILE), b"solution").unwrap();
        fs::write(client.join("Client.dll"), b"dll").unwrap();
        fs::create_dir_all(repo.join("Client").join("obj")).unwrap();
        fs::write(repo.join("Client").join("obj").join("ignored.cs"), b"x").unwrap();
        assert_eq!(
            find_repo_root(&client),
            Some(fs::canonicalize(&repo).unwrap())
        );
        assert!(!needs_build(&client, &repo));

        // Ensure the source mtime is strictly newer even on coarse filesystems.
        std::thread::sleep(Duration::from_millis(20));
        fs::write(repo.join("Client").join("Main.cs"), b"class C {}").unwrap();
        assert!(needs_build(&client, &repo));
    }

    #[test]
    fn web_project_is_not_a_build_tree() {
        let dir = tempfile::tempdir().unwrap();
        let result = build(dir.path(), false);
        assert!(!result.attempted);
        assert!(result.message.contains("不是构建树"));
    }
}
