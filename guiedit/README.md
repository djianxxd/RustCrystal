# Rust GuiEdit — Crystal 界面编辑器的原生 Rust 重写

`rustcrystal-guiedit` 对应 `F:\code\Mir2\Crystal\GuiEdit` 的 C# WinForms 版本，直接读写同一套
`UiDump\*.json` / `Data\UI\*.json` 布局文件，使用同一套 `.Lib` v2/v3 图库格式。客户端仍按
`tool` 中的 `GuiEdit edited` 标记与 `<Scene>@<WxH>.orig.json` 基线做增量套用，因此编辑器产出的布局
与 Crystal 客户端兼容。

发布版主程序是 `guiedit.exe`（Windows GUI 子系统，双击无黑框），另带控制台版
`guiedit-cli.exe` 供脚本/CI 同步调用；两者都不需要 .NET 运行时，也不依赖 WinForms/GDI。

![Rust GuiEdit 界面（真实 LoginScene 布局，选中标题图片）](docs/ui-screenshot.png)

## 功能

- **载入与预览**：选择客户端目录，自动发现 `UiDump`，按「登录 → 选人 → 主界面」排序场景，
  默认优先打开最新的 `<场景>@<WxH>.json`；缺场景时状态栏提示「点导出布局」。
- **真实画面**：按 `absX/absY`、图库帧号、文字、字体、对齐/换行标记、文字框、边框、颜色、
  不透明度与控件框绘制；缩略图/完整帧都按需解码，缺图用半透明红色标出。
- **控件树**：中文名 + `[中文类型]`，悬停显示原名/类型/完整路径；隐藏节点变灰；
  加载 2146 节点的 `GameScene` 时使用虚拟化行与增量扁平化，不一次性创建几千个控件。
- **编辑**：画布拖动（Shift 8px 吸附）、方向键微调（Shift 8px）、属性表直接输入
  X/Y/宽/高/帧号（宽高下限 0、帧号下限 -1）、可见性下拉、换图（真实尺寸回填宽高）、撤销。
  所有编辑都会保留 `abs - parent.abs - x/y` 的图库 offset，父节点移动时后代绝对坐标跟随。
- **按面板 / 隔离**：顶层节点超过 8 个时显示面板下拉；右键控件树或画布可「隐藏其他（只显示这个）」
  与「显示全部」；隔离时计数只统计实际绘制的子树。
- **换图对话框**：扫描最多 800 个 `.Lib`，每页 120 帧异步解码缩略图，支持帧号跳转、
  悬停/选中预览、上一页/下一页与双击确认；大图库不会把整库解码进内存。
- **保存 / 发布 / 同步 / 生成**：
  - 保存：首次保存前生成 `<场景>@<WxH>.orig.json` 基线；临时文件 + `sync_all` + 原子替换；
  - 发布：复制布局与基线到 `<客户端>\Data\UI`；
  - 同步：把当前布局相对基线的增量幂等同步到同场景其它分辨率，跳过 `.orig/.applied` 与自身；
  - 生成客户端：保存 → 发布 → 按需调用 MSBuild/vswhere/dotnet（后台线程执行，不阻塞画布）；
  - 导出布局：调用 `<客户端>\Client.exe --dump-ui-all`，并按 C# 版规则清理已覆盖的旧基线。
- **CLI**：`--shot`、`--selftest`、`--sync`、`--generate` 与 C# 版参数兼容，可无界面批量使用。

## 性能设计（启动与交互）

主路径针对「打开大场景尽快出画面、拖动不掉帧」做了以下取舍：

1. **JSON 先行、贴图异步**：启动只解析布局 JSON 并立即绘制界面；`.Lib` 帧在后台工作线程
   （`min(CPU, 8)` 个）解码，结果回来后贴入，首帧无需等待 600 张图全部解压。
2. **mmap 零拷贝随机读取**：`.Lib` 通过 `memmap2` 映射，帧偏移/尺寸直接读映射切片，
   无逐帧 seek、无每线程文件句柄；v2/v3 索引上限与 C# 一致（400 万帧）。
3. **共享纹理缓存 + 字节预算 LRU**：同一 `(图库绝对路径, 帧号)` 只解码/上传一次；
   缓存上限 384 MiB，超出后只淘汰本帧未使用的旧纹理，当前画面不会被淘汰抖动。
   换图缩略图走独立后台任务并直接缩放到 72×72，不进入完整纹理缓存。
4. **虚拟化控件树**：只构建可见行（`show_rows`），树结构变化才重算扁平列表。
5. **视口裁剪**：画布只绘制与可视区域相交的节点，不每帧合成整张 1024×768 位图；
   棋盘格是一个 64×64 重复纹理，网格只是在需要时画线。
6. **发布构建**：workspace 的 `release` 配置启用 `opt-level=3`、thin LTO、
   `codegen-units=1`、strip；eframe 关闭 `accesskit` 与窗口状态持久化，只保留 glow + 默认字体，
   减少启动初始化与二进制体积。
7. **图库索引按需构建**：只有打开换图对话框才扫描 `.Lib` 文件；载入客户端目录/场景不触碰图库索引。

本机 Release 对比（`Build\Client\Debug` 的 1024×768 `LoginScene`，从启动进程到窗口标题含场景名，
预热后各测 3 次取中位数）：Rust `guiedit.exe` **473ms**，C# Release `GuiEdit.exe` **914ms**。
Rust 版达到窗口就绪时贴图仍在后台解码，因此这是「界面可用」口径，不包含全场景图片解码完成时间。

## 构建与运行

```powershell
cd F:\code\Mir2\rustcrystal

# 桌面版（开发）
cargo run -p rustcrystal-guiedit -- F:\code\Mir2\Crystal\Build\Client\Debug

# 发布版单文件
cargo build --release -p rustcrystal-guiedit
.\target\release\guiedit.exe F:\code\Mir2\Crystal\Build\Client\Debug

# 脚本/CI 请用控制台版（会等待结束并直接输出日志）
.\target\release\guiedit-cli.exe --selftest --scene <布局.json> --log selftest.log
```

也可以传场景名/面板名：`guiedit.exe <客户端目录> GameScene@1920x1080.json MainDialog`，
或直接传布局 JSON 路径（会沿父目录查找含 `Data` 与 `UiDump` 的客户端根）。

### 快捷键

| 操作 | 快捷键 |
| --- | --- |
| 保存 | `Ctrl+S` |
| 撤销 | `Ctrl+Z` |
| 换图 | `Ctrl+E` |
| 微调选中控件 | 方向键（`Shift` 为 8px） |
| 拖动吸附 | 拖动时按住 `Shift`（8px） |

属性表数值框回车或失焦提交，`Esc` 还原；非法输入保留原值并显示「请输入整数」。

## 无界面命令

```powershell
# 输出预览 PNG
guiedit-cli.exe --shot --client <客户端目录> --scene <UiDump\LoginScene@1024x768.json> --out preview.png [--frames] [--visible]

# 编辑逻辑自检（最后一行应为 SELFTEST PASS）
guiedit-cli.exe --selftest --scene <UiDump\LoginScene@1024x768.json> --log selftest.log

# 多分辨率增量同步
guiedit-cli.exe --sync --scene <UiDump\GameScene@1024x768.json> --log sync.log

# 发布 + 按需编译 C# 客户端
guiedit-cli.exe --generate --scene <UiDump\GameScene@1024x768.json> --client <客户端目录> [--force] --log gen.log
```

`guiedit.exe` 也接受相同参数并写出同样的 PNG/日志，但作为 GUI 子系统程序，
PowerShell 的 `Measure-Command`/管道不会等待它结束；需要等待退出码时请用 `guiedit-cli.exe`
或 `Start-Process -Wait`。CLI 对 stdout 写入失败已做容错，不会因管道关闭而崩溃。

`--shot` 的计数语义与 C# 版一致：`ImageCount` 统计所有带图库/帧号的节点，缺图单独统计，
`TextCount` 只统计文本和字体都非空的节点。真实 `LoginScene@1024x768.json` 的结果为
`控件图片 11 张，缺图 0 张，文本 1 处`。

## 与 C# 版的已知差异

- 桌面画布的文字使用 egui 字体图集即时排版，`--shot` 使用 `ab_glyph` 软件光栅化；
  与 GDI `TextRenderer` 相比字形边缘和 1–2px 基线可能略有差异（原版 C# 版同样注明字体是近似）。
- 属性表使用可直接输入的单行文本框（仍只有坐标/宽高/帧号/可见性/图库可改），
  比 DataGridView 双击编辑更直接；宽高与帧号的夹取规则、撤销栈字段与 C# 版一致。
- 换图缩略图在后台线程解码，打开大图库的第一页时先显示占位格再逐帧贴入。
- 「生成客户端」的编译步骤在后台线程执行并通过信息窗口返回结果；MSBuild/vswhere/dotnet
  查找顺序、源码时间戳判断与 C# 版 `ClientBuilder` 一致。
- 本工具针对 Crystal 的 `UiDump`/`Data\UI` 布局体系；RustCrystal 自己的 SDL 客户端不使用
  这套 JSON 覆盖层，因此这里不修改 RustCrystal 客户端渲染代码。

## 测试

```powershell
cargo test -p rustcrystal-guiedit
```

覆盖：JSON 默认值/存盘读回、offset 与父节点跟随、属性夹取、锚点检测、名称表与拆词、
`UiRenderer` 计数与命中测试、`.Lib` v2 帧解码、发布复制、分辨率同步幂等、构建源码变更检测。
真实数据测试会载入 `LoginScene@1024x768.json`，验证软件渲染计数为
`控件 20 / 图片 11 / 缺图 0 / 文本 1`；另有 headless egui 测试跑完整桌面更新循环、
等待后台纹理加载并打开换图对话框选中 Prguse 第 30 帧确认回写。
真实数据手工验证：

- `--selftest` 对 `LoginScene@1024x768.json` 输出 `SELFTEST PASS`；
- `--shot` 输出 1024×768 PNG，`控件图片 11 张，缺图 0 张，文本 1 处`。
