param(
    [string]$CrystalRoot = "",
    [string]$ServerRoot = ""
)

$ErrorActionPreference = "Stop"

$scriptsDir = $PSScriptRoot
$workspace = Split-Path -Parent $scriptsDir

if ([string]::IsNullOrWhiteSpace($CrystalRoot)) {
    $CrystalRoot = Join-Path (Split-Path -Parent $workspace) "Crystal\Build\Client\Release"
}

Write-Host "Building release binaries..."
Set-Location $workspace
# PowerShell 5.1 会把 native 命令的 stderr（cargo 的 Compiling 进度）当作 ErrorRecord，
# 在 Stop 模式下会误中断；构建期间临时降级，仍用 $LASTEXITCODE 判定真正的失败。
$previousPreference = $ErrorActionPreference
$ErrorActionPreference = "Continue"
& cargo build --release -p rustcrystal-server -p rustcrystal-client -p rustcrystal-microgateway -p rustcrystal-guiedit 2>&1 | ForEach-Object { Write-Host $_ }
$buildExit = $LASTEXITCODE
$ErrorActionPreference = $previousPreference
if ($buildExit -ne 0) {
    throw "cargo build failed with exit code $buildExit"
}

$dist = Join-Path $workspace "dist"
$clientDir = Join-Path $dist "client"
$serverDir = Join-Path $dist "server"
$gatewayDir = Join-Path $dist "microgateway"
$guiDir = Join-Path $dist "guiedit"
$folders = @(
    $clientDir,
    (Join-Path $clientDir "Data"),
    (Join-Path $clientDir "Fonts"),
    (Join-Path $clientDir "Map"),
    (Join-Path $clientDir "Sound"),
    $serverDir,
    $gatewayDir,
    $guiDir,
    (Join-Path $serverDir "Configs"),
    (Join-Path $serverDir "Envir"),
    (Join-Path $serverDir "Maps")
)
foreach ($folder in $folders) {
    New-Item -ItemType Directory -Force -Path $folder | Out-Null
}

Copy-Item (Join-Path $workspace "target\release\rustcrystal-client.exe") (Join-Path $clientDir "rustcrystal-client.exe") -Force
Copy-Item (Join-Path $workspace "target\release\rustcrystal-server.exe") (Join-Path $serverDir "rustcrystal-server.exe") -Force
Copy-Item (Join-Path $workspace "target\release\microgateway.exe") (Join-Path $gatewayDir "microgateway.exe") -Force
Copy-Item (Join-Path $workspace "target\release\guiedit.exe") (Join-Path $guiDir "guiedit.exe") -Force
Copy-Item (Join-Path $workspace "target\release\guiedit-cli.exe") (Join-Path $guiDir "guiedit-cli.exe") -Force
Copy-Item (Join-Path $workspace "guiedit\README.md") (Join-Path $guiDir "README.md") -Force
Copy-Item (Join-Path $workspace "microgateway\MicroGateway.ini") (Join-Path $gatewayDir "MicroGateway.ini") -Force
Copy-Item (Join-Path $workspace "microgateway\README.md") (Join-Path $gatewayDir "README.md") -Force
Copy-Item (Join-Path $workspace "client\native\SDL3.dll") (Join-Path $clientDir "SDL3.dll") -Force
# 客户端配置模板：与 C# `Client/Settings.cs` 同名的 Mir2Config.ini（AccountID/Password/按键与画面开关）。
$clientIni = Join-Path $CrystalRoot "Mir2Config.ini"
if (Test-Path $clientIni) {
    Copy-Item $clientIni (Join-Path $clientDir "Mir2Config.ini") -Force
}

$srcData = Join-Path $CrystalRoot "Data"
$buildDir = Split-Path -Parent (Split-Path -Parent $CrystalRoot)
$fullDataCandidates = @(
    (Join-Path $buildDir "ClientData\Data"),
    (Join-Path (Split-Path -Parent $CrystalRoot) "Debug\Data"),
    $srcData
)
$fullDataDir = $fullDataCandidates | Where-Object { Test-Path (Join-Path $_ "Map\WemadeMir2\Tiles.Lib") } | Select-Object -First 1
if (-not $fullDataDir) {
    throw "Missing complete client data directory (ClientData\Data with Map\WemadeMir2\Tiles.Lib); use -CrystalRoot pointing to a full client data directory."
}

# UI 图库（Title/Prguse/Items/MagIcon/MMap/UI_32bit 等）优先从完整数据目录复制，
# 因为 Release\Data 是微端稀疏目录，可能缺少 UI_32bit.Lib 等文件。
$libs = @(
    "ChrSel.Lib", "Title.Lib", "Prguse.Lib", "Prguse2.Lib",
    "Items.Lib", "StateItem.Lib", "MagIcon.Lib", "MagIcon2.Lib",
    "MMap.Lib", "UI_32bit.Lib", "Help.Lib",
    "Magic.Lib", "Magic2.Lib", "Magic3.Lib"
)
foreach ($lib in $libs) {
    $src = Join-Path $fullDataDir $lib
    if (-not (Test-Path $src)) {
        $src = Join-Path $srcData $lib
    }
    if (-not (Test-Path $src)) {
        throw "Missing original library: $lib (searched $fullDataDir and $srcData)"
    }
    Copy-Item $src (Join-Path $clientDir "Data") -Force
}
Write-Host "UI libraries copied from: $fullDataDir"

# 实体图库（NPC / 怪物 / 尸体 / 地面物品与金币，以及特殊怪物的 Gate/Siege/Pet/Dragon）。
$entityLibs = @("DNItems.Lib", "Dragon.Lib")
foreach ($lib in $entityLibs) {
    $src = Join-Path $fullDataDir $lib
    if (Test-Path $src) {
        Copy-Item $src (Join-Path $clientDir "Data") -Force
    } elseif ($lib -eq "DNItems.Lib") {
        throw "Missing original library: $src"
    }
}
foreach ($folder in @("Monster", "NPC", "Flag", "Gate", "Siege", "Pet")) {
    $srcDir = Join-Path $fullDataDir $folder
    if (-not (Test-Path $srcDir)) { continue }
    $dstDir = Join-Path $clientDir "Data\$folder"
    New-Item -ItemType Directory -Force -Path $dstDir | Out-Null
    Copy-Item (Join-Path $srcDir "*.Lib") $dstDir -Force
}
Write-Host "Entity libraries copied from: $fullDataDir"

# 玩家纸娃娃图库（身体 / 发型 / 武器 / 武器发光 / 翅膀）。
# CArmour/CHair/CWeapon/CWeaponEffect/CHumEffect 为必需；刺客与弓手的专属图库（AArmour/ARArmour/
# AHair/ARHair/AWeapon/ARWeapon）有稀疏缺号，按目录整体复制，缺失目录时跳过由客户端回退到普通图库。
$paperdollRequired = @("CArmour", "CHair", "CWeapon", "CWeaponEffect", "CHumEffect")
$paperdollOptional = @("AArmour", "ARArmour", "AHair", "ARHair", "AWeapon", "ARWeapon")
foreach ($folder in ($paperdollRequired + $paperdollOptional)) {
    $srcDir = Join-Path $fullDataDir $folder
    if (-not (Test-Path $srcDir)) {
        if ($paperdollRequired -contains $folder) {
            throw "Missing paperdoll library directory: $srcDir"
        }
        continue
    }
    $dstDir = Join-Path $clientDir "Data\$folder"
    New-Item -ItemType Directory -Force -Path $dstDir | Out-Null
    Copy-Item (Join-Path $srcDir "*.Lib") $dstDir -Force
}
Write-Host "Paperdoll libraries copied from: $fullDataDir"

# 地图图块库（Tiles / Smtiles / Objects*）：优先取仓库内完整的 ClientData 数据目录。
# Release/Data 下的 `.Lib.partial` 是微端稀疏文件（大量帧仍是空洞），只可渲染已下载的部分，
# 不能作为完整发布源；完整文件在 ClientData 或 Debug 数据目录中。
$mapLibCandidates = @(
    (Join-Path $buildDir "ClientData\Data\Map\WemadeMir2"),
    (Join-Path (Split-Path -Parent $CrystalRoot) "Debug\Data\Map\WemadeMir2"),
    (Join-Path $srcData "Map\WemadeMir2")
)
$mapLibSource = $mapLibCandidates | Where-Object { Test-Path (Join-Path $_ "Tiles.Lib") } | Select-Object -First 1
if (-not $mapLibSource) {
    throw "Missing complete map libraries (Tiles.Lib / Objects*.Lib); use -CrystalRoot pointing to a full client data directory."
}
$dstMapLib = Join-Path $clientDir "Data\Map\WemadeMir2"
New-Item -ItemType Directory -Force -Path $dstMapLib | Out-Null
Copy-Item (Join-Path $mapLibSource "*") $dstMapLib -Recurse -Force
Write-Host "Map libraries copied from: $mapLibSource"

$srcMap = Join-Path $CrystalRoot "Map"
if (Test-Path $srcMap) {
    Copy-Item (Join-Path $srcMap "*.map") (Join-Path $clientDir "Map") -Force
}

$srcSound = Join-Path $CrystalRoot "Sound"
if (Test-Path $srcSound) {
    Copy-Item (Join-Path $srcSound "*") (Join-Path $clientDir "Sound") -Recurse -Force
}

$srcServerData = Join-Path $workspace "server\data"
if (Test-Path $srcServerData) {
    $dstServerData = Join-Path $serverDir "data"
    New-Item -ItemType Directory -Force -Path $dstServerData | Out-Null
    Copy-Item (Join-Path $srcServerData "*") $dstServerData -Recurse -Force
}

# 服务端独立发布：复制原版 Configs、GameData.db、MapInfo.txt 与 Envir/NPCs 脚本文档，
# 否则 dist/server 启动时找不到 NPC 脚本，对话只能退化成固定问候。地图文件很大，
# 只带客户端发布目录里可用的几张 .map，完整地图仍可用 --root 指向原版服务端目录。
if ([string]::IsNullOrWhiteSpace($ServerRoot)) {
    $ServerRoot = Join-Path $buildDir "Server\Release"
}
$dstServerConfigs = Join-Path $serverDir "Configs"
$dstServerEnvir = Join-Path $serverDir "Envir"
$dstServerMaps = Join-Path $serverDir "Maps"
if (Test-Path (Join-Path $ServerRoot "Envir\GameData.db")) {
    if (Test-Path (Join-Path $ServerRoot "Configs")) {
        Copy-Item (Join-Path $ServerRoot "Configs\*") $dstServerConfigs -Recurse -Force
    }
    foreach ($file in @("GameData.db", "MapInfo.txt")) {
        $src = Join-Path $ServerRoot "Envir\$file"
        if (Test-Path $src) { Copy-Item $src $dstServerEnvir -Force }
    }
    $srcNpcScripts = Join-Path $ServerRoot "Envir\NPCs"
    if (Test-Path $srcNpcScripts) {
        Copy-Item $srcNpcScripts $dstServerEnvir -Recurse -Force
    }
    # 巡逻路线（ROUTE[...] 引用）与刷怪波次配置（TICKS 基准间隔）：缺失时路线怪不动、
    # 波次按默认 20 分钟推进，因此随发布目录一起带上。
    $srcRoutes = Join-Path $ServerRoot "Envir\Routes"
    if (Test-Path $srcRoutes) {
        $dstRoutes = Join-Path $dstServerEnvir "Routes"
        New-Item -ItemType Directory -Force -Path $dstRoutes | Out-Null
        Copy-Item (Join-Path $srcRoutes "*") $dstRoutes -Recurse -Force
    }
    $srcSpawnTick = Join-Path $ServerRoot "Envir\SpawnTick.txt"
    if (Test-Path $srcSpawnTick) {
        Copy-Item $srcSpawnTick $dstServerEnvir -Force
    }
    if (Test-Path (Join-Path $clientDir "Map")) {
        Copy-Item (Join-Path $clientDir "Map\*.map") $dstServerMaps -Force
    }
    Write-Host "Server data and NPC scripts copied from: $ServerRoot"
} else {
    Write-Host "Warning: $ServerRoot has no GameData.db; dist/server keeps only executables. Use --root to point at a full server directory."
}

$font = Join-Path $env:WINDIR "Fonts\simhei.ttf"
if (Test-Path $font) {
    Copy-Item $font (Join-Path $clientDir "Fonts\simhei.ttf") -Force
} else {
    Write-Host "Warning: simhei.ttf not found; client will fall back to C:/Windows/Fonts/simhei.ttf"
}

Write-Host ""
Write-Host "Client package: $clientDir"
Write-Host "Server package: $serverDir"
Write-Host "MicroGateway package: $gatewayDir (use --root to point at ClientData, or edit ResourceRoot in MicroGateway.ini)"
Write-Host "GuiEdit package: $guiDir (native Rust rewrite; pass a Crystal client directory or layout JSON)"
