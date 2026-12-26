//! Legend of Mir 工具集启动器：以统一现代化界面集中打开三个工具。

use eframe::egui;
use rustcrystal_tools::theme::{self, color};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

struct ToolCard {
    name: &'static str,
    exe: &'static str,
    subtitle: &'static str,
    description: &'static str,
    features: &'static [&'static str],
    icon: &'static str,
}

const TOOLS: &[ToolCard] = &[
    ToolCard {
        name: "资源库编辑器",
        exe: "library-editor",
        subtitle: "LibraryEditor · Rust 重写版",
        description: "编辑、转换与导出 Crystal 图库（.Lib v0–v3 / .WTL / .Wil / .Wzl / .Miz）",
        features: &[
            "缩略图网格、帧表与动画预览",
            "导入 / 插入 / 替换 / 删除图像与偏移编辑",
            "阴影层、参考库、空白帧清理与原子保存",
        ],
        icon: "▣",
    },
    ToolCard {
        name: "资源库浏览器",
        exe: "library-viewer",
        subtitle: "LibraryViewer · Rust 重写版",
        description: "批量遍历编号图库并按目录规则选取代表帧，一键导出 PNG",
        features: &[
            "自动识别文件名前缀与正反面帧规则",
            "棋盘 / 纯色背景、居中与缩放预览",
            "批量导出与文件夹快速切换",
        ],
        icon: "◈",
    },
    ToolCard {
        name: "自动补丁管理工具",
        exe: "patcher-admin",
        subtitle: "AutoPatcherAdminV2 · Rust 重写版",
        description: "比较本地与远端 PList，通过暂存区原子发布客户端补丁",
        features: &[
            "FTP / HTTP(WebDAV) / SFTP 三种传输协议",
            "比较预览、压缩、上传校验与旧文件清理",
            "仅更新 PList、下载远端数据与路径穿越防护",
        ],
        icon: "▲",
    },
];

struct HubApp {
    notice: Option<(String, egui::Color32)>,
    last_launch: Option<(String, Instant)>,
}

impl HubApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::setup(&cc.egui_ctx, "Crystal 工具集");
        Self {
            notice: None,
            last_launch: None,
        }
    }

    fn exe_path(exe: &str) -> PathBuf {
        let current = std::env::current_exe().unwrap_or_else(|_| PathBuf::from(exe));
        let dir = current
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."));
        let file_name = if cfg!(windows) {
            format!("{exe}.exe")
        } else {
            exe.to_string()
        };
        dir.join(file_name)
    }

    fn launch(&mut self, tool: &ToolCard) {
        let path = Self::exe_path(tool.exe);
        if !path.exists() {
            self.notice = Some((
                format!(
                    "未找到可执行文件：{}（请先执行 cargo build --workspace）",
                    path.display()
                ),
                color::WARNING,
            ));
            return;
        }
        match Command::new(&path).spawn() {
            Ok(_) => {
                self.notice = Some((format!("已启动：{}", tool.name), color::SUCCESS));
                self.last_launch = Some((tool.name.to_string(), Instant::now()));
            }
            Err(e) => {
                self.notice = Some((format!("启动 {} 失败：{e}", tool.name), color::DANGER));
            }
        }
    }
}

impl eframe::App for HubApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.notice.is_some() {
            ctx.request_repaint_after(Duration::from_secs(2));
        }
        egui::CentralPanel::default()
            .frame(theme::canvas_frame())
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.vertical(|ui| {
                        theme::app_header(
                            ui,
                            "✦",
                            "Crystal 工具集",
                            "Legend of Mir 2/3 资源与补丁工具 · Rust 重写版",
                            "3 个工具",
                        );

                        if let Some((text, tone)) = &self.notice {
                            theme::notice(ui, text, *tone);
                            ui.add_space(10.0);
                        }

                        for tool in TOOLS {
                            theme::card(ui, |ui| {
                                ui.horizontal_top(|ui| {
                                    // 左侧图标块
                                    theme::pill(ui, tool.icon, color::ACCENT_DIM, color::CYAN);
                                    ui.add_space(10.0);
                                    ui.vertical(|ui| {
                                        ui.set_min_width(320.0);
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                egui::RichText::new(tool.name)
                                                    .size(16.0)
                                                    .strong()
                                                    .color(color::TEXT),
                                            );
                                            ui.add_space(8.0);
                                            theme::pill(
                                                ui,
                                                tool.subtitle,
                                                color::BG_CARD,
                                                color::TEXT_MUTED,
                                            );
                                        });
                                        ui.add_space(4.0);
                                        ui.label(
                                            egui::RichText::new(tool.description)
                                                .size(12.5)
                                                .color(color::TEXT_MUTED),
                                        );
                                        ui.add_space(6.0);
                                        for feature in tool.features {
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    egui::RichText::new("•")
                                                        .size(12.0)
                                                        .color(color::CYAN),
                                                );
                                                ui.label(
                                                    egui::RichText::new(*feature)
                                                        .size(12.0)
                                                        .color(color::TEXT_DIM),
                                                );
                                            });
                                        }
                                    });
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if theme::primary_button(ui, "启动工具") {
                                                self.launch(tool);
                                            }
                                        },
                                    );
                                });
                            });
                            ui.add_space(10.0);
                        }

                        ui.add_space(4.0);
                        let status = match &self.last_launch {
                            Some((name, at)) => {
                                format!("最近启动：{name}（{} 前）", format_ago(at.elapsed()))
                            }
                            None => "选择一个工具即可在新窗口中打开。".to_string(),
                        };
                        theme::status_bar(ui, &status, color::CYAN);
                    });
                });
            });
    }
}

fn format_ago(d: Duration) -> String {
    let secs = d.as_secs();
    if secs < 60 {
        format!("{secs} 秒")
    } else {
        format!("{} 分 {} 秒", secs / 60, secs % 60)
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1060.0, 780.0])
            .with_min_inner_size([820.0, 600.0])
            .with_title("Crystal 工具集 · Rust"),
        ..Default::default()
    };
    eframe::run_native(
        "Crystal 工具集 · Rust",
        options,
        Box::new(|cc| Ok(Box::new(HubApp::new(cc)))),
    )
}
