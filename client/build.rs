//! 让 sdl3-sys 找到本地 SDL3 导入库（Windows MSVC）。
//! 其他平台走系统 SDL3（pkg-config / vcpkg）。

fn main() {
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "windows" {
        let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
        let native = std::path::Path::new(&manifest).join("native");
        println!("cargo:rustc-link-search=native={}", native.display());
    }
}
