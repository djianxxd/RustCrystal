//! 从 32 字节 Ed25519 私钥种子文件推导 Base64 公钥，供补丁验签配置使用。
//!
//! 用法：`cargo run -p rustcrystal-tools --bin patcher-pubkey -- <私钥文件>`

fn main() {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("用法：patcher-pubkey <Ed25519 私钥种子文件（Base64 或 64 位十六进制）>");
        std::process::exit(2);
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) => {
            eprintln!("读取 {path} 失败：{e}");
            std::process::exit(1);
        }
    };
    match rustcrystal_tools::patcher::plist::derive_public_key(&text) {
        Ok(public_key) => println!("{public_key}"),
        Err(e) => {
            eprintln!("推导公钥失败：{e}");
            std::process::exit(1);
        }
    }
}
