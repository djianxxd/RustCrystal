use rustcrystal_microgateway::config::{
    exe_dir, resolve_config_path, GatewayConfig, GATEWAY_VERSION,
};
use rustcrystal_microgateway::logging::RequestLogger;
use rustcrystal_microgateway::package::{self, StdoutProgress};
use rustcrystal_microgateway::runtime::GatewayRuntime;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    let code = run();
    if code != 0 {
        std::process::exit(code);
    }
}

fn run() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if should_run_gui(&args) {
        return run_gui(&args);
    }
    run_console(&args)
}

fn has_switch(args: &[String], name: &str) -> bool {
    args.iter().any(|token| {
        let token = token.trim();
        token.eq_ignore_ascii_case(name)
            || (token.len() > name.len()
                && token
                    .get(..name.len())
                    .is_some_and(|head| head.eq_ignore_ascii_case(name))
                && token.as_bytes().get(name.len()) == Some(&b'='))
    })
}

fn should_run_gui(args: &[String]) -> bool {
    if [
        "--console",
        "--headless",
        "--build-index",
        "--help",
        "-h",
        "/?",
    ]
    .iter()
    .any(|name| has_switch(args, name))
    {
        return false;
    }
    if has_switch(args, "--gui") {
        return true;
    }
    let service_arguments = [
        "--url",
        "--root",
        "--code",
        "--origin",
        "--max-concurrent",
        "--delay",
        "--max-batch-frames",
        "--packages-root",
        "--index-out",
        "--index-only",
        "--index-zip",
    ];
    !service_arguments.iter().any(|name| has_switch(args, name))
}

fn run_gui(args: &[String]) -> i32 {
    #[cfg(feature = "gui")]
    {
        let base_dir = exe_dir();
        let config_path = resolve_config_path(args, &base_dir);
        match rustcrystal_microgateway::gui::run(config_path, base_dir) {
            Ok(()) => 0,
            Err(error) => {
                eprintln!("MicroGateway GUI 启动失败：{error}");
                2
            }
        }
    }
    #[cfg(not(feature = "gui"))]
    {
        let _ = args;
        eprintln!("此构建未启用 gui feature；请使用 --console / --headless / --build-index 运行。");
        2
    }
}

fn run_console(args: &[String]) -> i32 {
    let base_dir = exe_dir();
    let config_path = resolve_config_path(args, &base_dir);
    let config = GatewayConfig::load_with_base(&config_path, args, &base_dir);

    if config.show_help {
        print_usage();
        return 0;
    }

    if config.build_index {
        let logger = RequestLogger::new(Some(base_dir.join("Logs")), true, None);
        for warning in &config.warnings {
            logger.warn(warning.clone());
        }
        return package::run(&config, &logger, &StdoutProgress);
    }

    ensure_default_config(&config.config_file_path);
    let logger = RequestLogger::new(Some(base_dir.join("Logs")), true, None);
    for warning in &config.warnings {
        logger.warn(warning.clone());
    }
    print_banner(&config, &logger);
    let runtime = GatewayRuntime::new(base_dir.join("Logs"), true, None);
    if let Err(error) = runtime.start(&config) {
        logger.error(format!("网关启动失败：{error}"));
        return 2;
    }

    wait_for_shutdown();
    let total = runtime.total_requests();
    runtime.stop();
    logger.info(format!("网关已退出，共处理 {total} 个请求"));
    0
}

fn ensure_default_config(config_path: &Path) {
    if config_path.exists() {
        return;
    }
    if let Some(parent) = config_path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = fs::create_dir_all(parent);
        }
    }
    match fs::write(config_path, GatewayConfig::default_ini()) {
        Ok(()) => println!("已生成默认配置文件：{}", config_path.display()),
        Err(error) => println!("生成默认配置文件失败：{error}"),
    }
}

fn wait_for_shutdown() {
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        loop {
            std::thread::park();
        }
    };
    runtime.block_on(async {
        let _ = tokio::signal::ctrl_c().await;
    });
}

fn print_banner(config: &GatewayConfig, logger: &RequestLogger) {
    let normalize = |value: &str| {
        let mut text = value.trim().to_string();
        if !text.is_empty() && !text.ends_with('/') {
            text.push('/');
        }
        text
    };
    println!("============================================================");
    println!(
        " MicroGateway {GATEWAY_VERSION} —— 微端资源分发网关（Rust：HTTP + .Lib 切片 + 包索引 + 桌面界面）"
    );
    println!(" 运行形态 : 控制台（--console / 服务参数）");
    println!(" 配置文件 : {}", config.config_file_path.display());
    println!(" 监听地址 : {}", normalize(&config.listen_url));
    println!(" 资源根   : {}", config.resource_root_full_path.display());
    println!(" 资源包   : {}", config.packages_root_full_path.display());
    println!(
        " 鉴权     : {}",
        if config.access_code_enabled() {
            "开启（Code / X-Access-Code / ?code=）"
        } else {
            "关闭（AccessCode 为空）"
        }
    );
    println!(" 并发上限 : {}", config.max_concurrent);
    println!(
        " 人工延迟 : {}",
        if config.artificial_delay_ms > 0 {
            format!(
                "{} ms（每个响应，仅用于高 RTT 测试）",
                config.artificial_delay_ms
            )
        } else {
            "0（关闭）".to_string()
        }
    );
    println!(" 批量帧上限 : {} 帧/请求", config.max_batch_frames);
    println!(
        " 允许跨域 : {}",
        if config.allow_origin.trim().is_empty() {
            "(不下发 CORS 头)"
        } else {
            config.allow_origin.trim()
        }
    );
    println!(
        " 日志目录 : {}",
        logger
            .log_directory()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "(仅控制台)".to_string())
    );
    println!(" 路由     : /api/file/<相对路径>、/api/libheader/...、/api/libimage/...、/api/libimages/...（POST）、/api/health、/");
    println!("============================================================");
    println!();
    if !config.resource_root_notice.trim().is_empty() {
        logger.warn(config.resource_root_notice.clone());
    }
}

fn print_usage() {
    println!("MicroGateway {GATEWAY_VERSION} —— 微端资源分发网关（Rust 重写版）");
    println!();
    println!("用法：microgateway [选项]");
    println!();
    println!("运行形态：");
    println!("  不带参数                启动 egui 图形界面（未禁用 gui feature 时）");
    println!("  --gui                  强制图形界面（可配合 --config 指定 ini）");
    println!("  --console / --headless 强制控制台模式（服务化部署用）");
    println!("  带服务参数（--url 等）  自动按控制台模式运行");
    println!();
    println!("  --url <前缀>            监听地址，默认 http://0.0.0.0:7777/");
    println!("  --root <目录>           资源根目录，默认 ..\\ClientData（相对 exe 目录）");
    println!("  --code <访问码>         访问码，留空 = 不鉴权");
    println!("  --origin <来源>         允许的跨域来源，默认 *");
    println!("  --max-concurrent <n>    并发上限，默认 16");
    println!(
        "  --delay <ms>            人工网络延迟：每个响应额外等待的毫秒数，默认 0（仅测试用）"
    );
    println!("  --max-batch-frames <n>  批量帧接口一次最多接受的帧号数，默认 128");
    println!("  --packages-root <目录>  资源包目录（相对资源根），默认 Packages");
    println!("  --config <路径>         指定配置文件，默认 exe 同目录 MicroGateway.ini");
    println!("  --help                  显示本帮助");
    println!();
    println!("索引生成（不启动网关，写完即退出）：");
    println!("  --build-index           扫描 Data / Map / Sound，生成包清单与包索引");
    println!("  --index-out <目录>      索引输出目录，默认 <资源根>\\Packages");
    println!("  --index-only <包名,…>   只处理这些包（逗号分隔，用于局部验证）");
    println!("  --index-zip             同时打 <包名>.zip 与 <包名>.zip.sha256");
    println!();
    println!("示例：microgateway --console --url http://127.0.0.1:7777/ --root F:\\code\\Mir2\\Crystal\\Build\\ClientData");
    println!("示例：microgateway --build-index --root F:\\code\\Mir2\\Crystal\\Build\\ClientData");
    println!("示例：microgateway --build-index --index-zip --index-only data-magicon");
    println!();
    println!("路由：");
    println!("  GET /                                        网关说明页");
    println!("  GET /api/health                              健康检查，返回 ok");
    println!("  GET /api/file/<相对路径>                     资源下载（支持 Range 断点续传）");
    println!("  GET /api/libheader/<相对路径>                .Lib 头部（int64 长度 + int32 头长 + 头字节 + int64 指纹）");
    println!("  GET /api/libimage/<相对路径>/<帧号>          .Lib 单帧（int32 偏移 + int32 块长 + 块字节）");
    println!("  POST /api/libimages/<相对路径>               .Lib 批量帧（请求体 JSON 帧号数组；响应 = int32 条目数 + 每帧 [帧号,偏移,块长,块]）");
    println!();
    println!("其它：");
    println!("  Logs/                    每日日志文件目录（相对 exe 目录）");
    println!("  MicroGateway.ini         缺失时首次启动自动生成默认配置");
}

#[allow(dead_code)]
fn _default_log_dir(base_dir: &Path) -> PathBuf {
    base_dir.join("Logs")
}
