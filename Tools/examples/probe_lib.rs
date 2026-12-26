//! 图库读取与 v3 往返验证工具。
//!
//! 用法：
//!   cargo run -p rustcrystal-tools --example probe_lib -- <图库路径>...
//!   cargo run -p rustcrystal-tools --example probe_lib -- <图库路径> --roundtrip <输出.Lib>
//!   cargo run -p rustcrystal-tools --example probe_lib -- <图库路径> --compare <另一图库.Lib>

use rustcrystal_tools::library::LibFile;
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut roundtrip: Option<PathBuf> = None;
    let mut compare: Option<PathBuf> = None;
    let mut inputs = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--roundtrip" {
            roundtrip = iter.next().map(PathBuf::from);
        } else if arg == "--compare" {
            compare = iter.next().map(PathBuf::from);
        } else {
            inputs.push(PathBuf::from(arg));
        }
    }
    if inputs.is_empty() {
        eprintln!(
            "用法：probe_lib <图库路径>... [--roundtrip <输出.Lib>] [--compare <另一图库.Lib>]"
        );
        std::process::exit(2);
    }

    let mut failed = false;
    for path in &inputs {
        println!("=== {}", path.display());
        match LibFile::open_any(path) {
            Ok(mut lib) => {
                println!(
                    "版本: v{}  帧数: {}  动作帧表: {}  总大小: {} 字节",
                    lib.version,
                    lib.frames.len(),
                    lib.frame_defs.len(),
                    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
                );
                let sample_count = lib.frames.len().min(5);
                for i in 0..sample_count {
                    match lib.frame_rgba(i, true) {
                        Some(img) => {
                            let opaque = img.pixels().filter(|p| p[3] > 0).count();
                            let f = &lib.frames[i];
                            println!(
                                "  帧 {i}: {}x{} offset=({}, {}) 非透明像素={opaque}",
                                img.width(),
                                img.height(),
                                f.image.x,
                                f.image.y
                            );
                        }
                        None => println!("  帧 {i}: 解码失败"),
                    }
                }
                if let Some(other) = &compare {
                    println!("  逐像素对比 → {}", other.display());
                    match LibFile::open_any(other) {
                        Ok(mut rhs) => {
                            if rhs.frames.len() != lib.frames.len() {
                                eprintln!(
                                    "  帧数不一致：{} vs {}",
                                    lib.frames.len(),
                                    rhs.frames.len()
                                );
                                failed = true;
                            } else {
                                let mut mismatches = 0usize;
                                for i in 0..lib.frames.len() {
                                    let a = lib.frame_rgba(i, true);
                                    let b = rhs.frame_rgba(i, true);
                                    match (a, b) {
                                        (Some(a), Some(b))
                                            if a.dimensions() == b.dimensions()
                                                && a.as_raw() == b.as_raw()
                                                && lib.frames[i].image.x
                                                    == rhs.frames[i].image.x
                                                && lib.frames[i].image.y
                                                    == rhs.frames[i].image.y => {}
                                        _ => {
                                            if mismatches < 5 {
                                                eprintln!("  帧 {i} 不一致");
                                            }
                                            mismatches += 1;
                                        }
                                    }
                                }
                                if mismatches == 0 {
                                    println!("  逐像素对比: OK（{} 帧全部一致）", lib.frames.len());
                                } else {
                                    eprintln!("  逐像素对比: {mismatches} 帧不一致");
                                    failed = true;
                                }
                            }
                        }
                        Err(e) => {
                            eprintln!("  打开对比图库失败: {e}");
                            failed = true;
                        }
                    }
                }
                if let Some(out) = &roundtrip {
                    println!("  保存 v3 往返副本 → {}", out.display());
                    match lib.save_to(out) {
                        Ok(()) => {
                            let reopened = LibFile::open_lib(out);
                            match reopened {
                                Ok(check) => println!(
                                    "  往返校验: OK（v{}，{} 帧，{} 动作帧表）",
                                    check.version,
                                    check.frames.len(),
                                    check.frame_defs.len()
                                ),
                                Err(e) => {
                                    eprintln!("  往返校验失败: {e}");
                                    failed = true;
                                }
                            }
                        }
                        Err(e) => {
                            eprintln!("  保存失败: {e}");
                            failed = true;
                        }
                    }
                }
            }
            Err(e) => {
                eprintln!("打开失败: {e}");
                failed = true;
            }
        }
    }
    if failed {
        std::process::exit(1);
    }
}
