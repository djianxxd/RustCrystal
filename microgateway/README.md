# MicroGateway（Rust 重写版）

Crystal 微端资源分发网关的独立 Rust 实现，对应原版
`F:\code\Mir2\Crystal\MicroGateway`（C# WinForms + HttpListener）。它只负责资源分发、
`.Lib` 按需切片与资源包索引，不依赖游戏服务端、不读写游戏数据库；原版客户端可通过
`http://127.0.0.1:7777/` 直接连接。

## 功能

- `GET /` 说明页、`GET /api/health` 探活、`OPTIONS` CORS 预检。
- `GET|HEAD /api/file/<相对路径>`：静态下载、单区间 `Range`（206/416）、JSON 预压缩
  `.gz` 协商（`Accept-Encoding: gzip`、`q=0`、过期 `.gz` 回退）。
- `GET|HEAD /api/libheader/<库路径>`：整库字节数 + 原始头部 + 8 字节
  `.NET LastWriteTimeUtc.Ticks` 指纹。
- `GET|HEAD /api/libimage/<库路径>/<帧号>`：单帧原始块（含 17 字节图块头与可选 12 字节
  遮罩头）；越界、空帧、非法库回到 404。
- `POST /api/libimages/<库路径>`：JSON 帧号数组批量取帧；非法/越界/空帧跳过，保留有效项
  的请求顺序；`MaxBatchFrames` 超限整体 400；请求体上限 64 KB。
- `.Lib` 读取兼容 v2/v3（含 `shadow & 0x80` 遮罩块），按「文件长度 + 修改时间」缓存头部，
  文件被替换后自动失效。
- 路径穿越三道防护：原始 URL 解码检查、段级字符校验、资源根归属 + 符号链接规范化校验。
- 访问码：`Code`、`X-Access-Code` 或 `?code=`，恒定时间比较；访问日志中的
  `code` / `token` 查询值自动脱敏。
- 并发上限（排队最多 30 秒，超时 503；待处理队列硬上限为并发 × 4）、可选人工延迟。
- 每日 UTF-8 日志文件 `Logs/MicroGateway-yyyyMMdd.log`，结构化访问日志与系统日志。
- `--build-index`：完整移植资源包分包、增量 SHA-256 缓存、清单/分片清单、`.gz` 旁文件、
  可选 zip 与 `.zip.sha256`；包名、分类、成员顺序、摘要算法与原版对照一致。
- 高密度 egui 桌面界面（默认 820×480，最小 680×400）：单行状态栏、单行紧凑工具栏、默认收起的
  可折叠设置区（网络/资源包两页，多列紧凑输入框与小型数值控件）和日志区；配置编辑/保存/重新加载、
  启动/停止/重启、状态统计、复制访问地址、目录菜单、后台重建索引进度条、
  实时日志（暂停滚动、清空、另存 TSV）。

## 构建

```powershell
cd F:\code\Mir2\rustcrystal
cargo build -p rustcrystal-microgateway
cargo test  -p rustcrystal-microgateway -- --test-threads=1
```

产物：`target\debug\microgateway.exe`（Release 为 `target\release\microgateway.exe`）。

只要无界面版本：

```powershell
cargo build -p rustcrystal-microgateway --no-default-features
```

默认启用 `gui` feature（egui/eframe、rfd 与中文界面字体）；关闭后所有 CLI/索引/HTTP 功能仍然可用。

## 运行

```powershell
# 图形界面（使用 exe 同目录的 MicroGateway.ini；缺失时自动生成默认配置）
.\target\debug\microgateway.exe

# 图形界面并指定配置
.\target\debug\microgateway.exe --gui --config D:\gw\MicroGateway.ini

# 控制台模式（服务化部署）
.\target\debug\microgateway.exe --console --root F:\code\Mir2\Crystal\Build\ClientData

# 命令行覆盖配置
.\target\debug\microgateway.exe --console `
  --url http://127.0.0.1:7777/ `
  --root F:\code\Mir2\Crystal\Build\ClientData `
  --code mysecret

# 只生成资源包索引
.\target\debug\microgateway.exe --build-index --root F:\code\Mir2\Crystal\Build\ClientData

# 强制全量哈希并打 zip，只处理部分包
.\target\debug\microgateway.exe --build-index --index-zip `
  --index-only data-customeffects,data-magicc --root F:\code\Mir2\Crystal\Build\ClientData
```

无参数或 `--gui` 启动界面；`--console` / `--headless` / `--build-index` / `--help` 或任一服务参数
自动按控制台运行。`--key value` 与 `--key=value` 都支持，命令行覆盖 `MicroGateway.ini`。

| 参数 | 说明 |
|---|---|
| `--url <前缀>` | 监听地址，默认 `http://0.0.0.0:7777/`；支持 `http://+:7777/` 与路径前缀 `/gw/` |
| `--root <目录>` | 资源根，默认 `..\ClientData`（相对 exe 目录；必要时向上查找同名目录） |
| `--code <访问码>` | 访问码；留空不鉴权 |
| `--origin <来源>` | CORS `Access-Control-Allow-Origin`，默认 `*`；留空不下发 |
| `--max-concurrent <n>` | 并发上限，默认 16 |
| `--delay <ms>` | 每个响应前的人工延迟 0–60000，默认 0 |
| `--max-batch-frames <n>` | 批量帧上限 1–4096，默认 128 |
| `--packages-root <目录>` | 资源包目录，相对资源根解析，默认 `Packages` |
| `--config <路径>` | INI 路径，默认 exe 同目录 `MicroGateway.ini` |
| `--build-index` | 只建索引后退出 |
| `--index-out <目录>` | 索引输出目录，默认 `<资源包目录>`；相对路径按 exe 目录解析 |
| `--index-only <包名,…>` | 只处理指定包（逗号/分号/竖线分隔） |
| `--index-zip` | 生成 `<包名>.zip` 与 `<包名>.zip.sha256` |
| `--help` | 帮助 |

### 与原版的部署差异

- 原版基于 Windows `HttpListener`，非管理员绑定通配前缀失败时会回退到 `127.0.0.1` / `localhost`。
  Rust 版直接用 Tokio/Axum 绑定 TCP 端口，`0.0.0.0` / `+` / `*` 不需要 URL ACL 或管理员授权；
  端口占用或地址非法时启动失败并明确报错（不再自动回退）。
- Rust 版只提供明文 HTTP；需要 HTTPS 时在前方使用反向代理（Nginx/Caddy 等）。原版
  `https://` 前缀不会被接受。
- 图形界面使用 egui 而不是 WinForms，因此没有 Windows 系统托盘；界面采用高密度紧凑布局，
  设置区默认收起、按需展开，其余配置编辑、启停、状态、日志与重建索引能力对应原版桌面程序。
- 原版 GUI 的索引重建弹窗在 Rust 版中为界面内进度条 + 日志；配置未保存时提供
  「保存并重建 / 用已保存配置重建 / 取消」。

## 协议与与原版的兼容性

| 方法 | 路径 | 行为 |
|---|---|---|
| GET/HEAD | `/` | 200 纯文本说明页 |
| GET/HEAD | `/api/health` | 200 `ok`，不要求访问码 |
| GET/HEAD | `/api/file/<相对路径>` | 文件下载（明文 `application/octet-stream`）；`Range` 生效 |
| GET/HEAD | `/api/file/<相对路径>.json` + `Accept-Encoding: gzip` | 若 `.json.gz` 不早于源文件则回 `application/json` + `Content-Encoding: gzip` + `Vary` |
| GET/HEAD | `/api/libheader/<库路径>` | 200 二进制：`i64 fileLength + i32 headerLength + header + i64 fingerprint` |
| GET/HEAD | `/api/libimage/<库路径>/<帧号>` | 200 二进制：`i32 position + i32 blockLength + block` |
| POST | `/api/libimages/<库路径>` | 请求体 JSON 整数数组；响应 `i32 count + count × [i32 frameIndex,i32 position,i32 blockLength,block]` |
| OPTIONS | 任意 | 204，无正文 |
| 其它 | 任意 | 405；`/api/*`（除 health）未鉴权先 401；未知路径 404 |
| 任意 | 含解码后 `..` 段 | 400 `bad request: parent traversal denied` |

- `.Lib` 路径先按字面解析；失败后把**目录段**中的 `_` 拆回 `/`，兼容 Lom 客户端的
  `Data_Map_WemadeMir2/Objects.Lib`；文件名里的 `_` 不拆。
- 批量帧响应中有效项按请求顺序返回；非法帧号（负值、越界、偏移为 0、块越界、空帧）跳过，
  全部非法返回 `count=0` 的 200。请求体语法错误、超限、64 KB 超限返回 400。
- 批处理 body 接受前导 `+`、尾随逗号等原版手写解析器的行为；非数组、未闭合、小数、字符串、
  尾随内容均 400。
- `Range` 支持 `bytes=a-b`、`bytes=a-`、`bytes=-n`；多区间、语法错误或越界返回 416 与
  `Content-Range: bytes */total`。`HEAD` 只返回头部，不发送正文。
- 访问码优先级：`Code` → `X-Access-Code` → `?code=`；`/api/health` 与 `/` 不需要访问码，
  但其它 `/api/*`（包括未知路径）先鉴权。`OPTIONS` 在鉴权/方法判断之前返回 204。
- 路径段逐段做 `WebUtility.UrlDecode` 等价解码（`+` → 空格，`%XX` 解码），拒绝 `.` / `..`
  以及 `\0 : / \ " < > | * ?`。最终路径做资源根归属和符号链接规范化校验。

## 资源包索引

沿用原版产物与字段（实际对照原版 `1.2.0` C# 可执行文件验证过：包列表、索引条目、摘要与
`.hash-cache.json` 全部一致）：

- `bootstrap-package-index.json`（+ `.gz`）：`GeneratedAtUtc` / `ResourceVersion` /
  `SizeMode` / `Packages[]`（`Name` / `Sha256` / `Size` / `AssetCount` / `TotalBytes` /
  `ManifestPath`）。
- `bootstrap-packages.json`（+ `.gz`）：`GeneratedAtUtc` / `ResourceVersion` / `PackCount` /
  `TotalAssets` / `TotalBytes` / `Packs[]`（`Name` / `Kind` / `Description` / `AssetCount` /
  `TotalBytes` / `ManifestPath` / `InstallRootHint` / `Assets` / 可选 `AssetHashes`）。
- `manifests/<包名>.json`（+ `.gz`）：`ShardedManifest=1` 时每包一个分片。
- `[<包名>.zip]` 与 `[<包名>.zip.sha256]`：仅 `--index-zip`（或 `BuildZip=1`）；zip 内层布局
  `Packages/<包名>/<资源相对路径>`，sha256 文件 64 位小写、无 BOM、无换行。
- `.hash-cache.json`：`Version` / `Root` / `Entries{路径:{Size,MTimeUtcTicks,Sha256}}`；
  大小 + `.NET UTC ticks` 都一致才复用。缓存损坏、版本不符、资源根不同自动退回全量哈希。
- 无 zip 时索引 `Sha256` 为 `"相对路径\n大小\n"` 拼接后的 SHA-256，`SizeMode=assets`；
  全部有 zip 时 `SizeMode=zip`，`Sha256`/`Size` 为 zip 实际摘要和字节数。
- 包分组：`core-startup`、`data-<库名>`、`lib-<库名>`（`Data/Map/**/*.Lib`）、
  `obj-<子目录>`（按 `MaxPackageMB` 分片）、`maps-<去尾数字分组>`、`sound[N]`、`misc-<顶层目录>`。
- JSON 使用 UTF-8（无 BOM）与两空格缩进；中文直接以 UTF-8 输出，不转义成 `\uXXXX`，
  与 C# 版字节长度可能不同，但结构、字段与语义一致，客户端可直接读取。
- zip 由 Rust `zip` crate 生成，压缩字节与 .NET `ZipFile` 不完全相同，因此 zip 的 SHA-256
  可能不同；内部路径、源文件内容与 sidecar 校验关系一致。

## 配置文件与日志

`microgateway/MicroGateway.ini` 是默认模板；首次运行缺失时按下列内容生成：

```ini
[Gateway]
ListenUrl=http://0.0.0.0:7777/
ResourceRoot=..\ClientData
AllowOrigin=*
AccessCode=
MaxConcurrent=16
ArtificialDelayMs=0
MaxBatchFrames=128

[Packages]
PackagesRoot=Packages
IgnoreDirs=
MaxPackageMB=512
BuildZip=0
HashAssets=1
IncrementalHash=1
ShardedManifest=1
```

- 配置文件路径默认是 **exe 所在目录** 的 `MicroGateway.ini`；`ResourceRoot` 相对 exe 目录，
  `PackagesRoot` 相对资源根，`--index-out` 相对 exe 目录。
- GUI 保存采用原地改值，保留注释、顺序与未知键；所有配置重新经过同一套 `GatewayConfig`
  解析，不存在 GUI 专用第二套语义。
- `Logs/MicroGateway-yyyyMMdd.log`：系统日志与访问日志（本地时间）。
  访问行格式：`客户端IP 方法 原始路径 -> 状态码 字节数 (耗时ms)`；`code`/`token` 查询值写为 `***`。
- GUI 日志显示最多 5000 条、每帧最多取 500 条待处理记录；可暂停滚动、清空显示、另存 TSV。
  日志文件不受清空显示影响。

## 测试

```powershell
# 单元 + GUI 辅助函数 + HTTP 集成测试
cargo test -p rustcrystal-microgateway -- --test-threads=1

# 无 GUI 构建测试
cargo test -p rustcrystal-microgateway --no-default-features -- --test-threads=1
```

集成测试使用真实 TCP 端口覆盖：鉴权与 CORS、HEAD/OPTIONS、Range/416、gzip 协商与过期回退、
路径穿越与编码绕过、`.Lib` v2/v3/遮罩块、单帧与批量协议、批量错误分支、路径前缀、人工延迟、
并发上限与 503 背压。索引测试覆盖字段/摘要、增量缓存、损坏缓存回退、局部重建、zip 与错误退出码。
