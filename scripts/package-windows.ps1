<#
.SYNOPSIS
    构建 TransPaper Windows 发布包（安装程序、便携压缩包、Chrome 扩展压缩包与 SHA256SUMS.txt）。

.PARAMETER SkipBuild
    跳过 cargo build，直接使用已有的 target\dist 二进制文件。

.PARAMETER OnlyInstaller
    仅生成 Inno Setup 安装程序（跳过便携 zip 和扩展 zip）。

.PARAMETER Profile
    Cargo 构建配置，默认 dist。
#>
param(
    [switch]$SkipBuild,
    [switch]$OnlyInstaller,
    [string]$Profile = "dist"
)

$ErrorActionPreference = "Stop"

$RepoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $RepoRoot

try {
    # 从根目录 Cargo.toml 读取版本号
    $CargoToml = Get-Content -Raw -Encoding UTF8 (Join-Path $RepoRoot "Cargo.toml")
    if ($CargoToml -notmatch '(?ms)\[workspace\.package\].*?^\s*version\s*=\s*"([^"]+)"') {
        throw "无法从 Cargo.toml 解析 workspace.package.version"
    }
    $Version = $Matches[1]
    Write-Host "==> TransPaper v$Version Windows 打包" -ForegroundColor Cyan

    # 1. 构建二进制文件
    if (-not $SkipBuild) {
        Write-Host "==> 编译 transpaper-desktop 与 transpaper-cli (profile: $Profile)..." -ForegroundColor Cyan
        cargo build --profile $Profile -p transpaper-desktop -p transpaper-cli
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build 失败（退出码 $LASTEXITCODE）"
        }
    }

    $BinDir = Join-Path $RepoRoot "target\$Profile"
    $DesktopExe = Join-Path $BinDir "transpaper.exe"
    $CliExe = Join-Path $BinDir "transpaper-cli.exe"
    foreach ($f in @($DesktopExe, $CliExe)) {
        if (-not (Test-Path $f)) {
            throw "找不到编译产物：$f"
        }
    }

    # 2. 查找 Inno Setup 编译器 ISCC.exe
    $Iscc = $null
    $Cmd = Get-Command "ISCC.exe" -ErrorAction SilentlyContinue
    if ($Cmd) {
        $Iscc = $Cmd.Source
    } else {
        $Candidates = @(
            "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
            "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
            "C:\Program Files\Inno Setup 6\ISCC.exe"
        )
        foreach ($c in $Candidates) {
            if (Test-Path $c) {
                $Iscc = $c
                break
            }
        }
    }
    if (-not $Iscc) {
        throw "未找到 Inno Setup 6 (ISCC.exe)。请先安装：winget install JRSoftware.InnoSetup"
    }

    $OutDir = Join-Path $RepoRoot "target\release-artifacts"
    New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

    # 3. 编译安装程序
    Write-Host "==> 编译 Inno Setup 安装程序..." -ForegroundColor Cyan
    $IssPath = Join-Path $RepoRoot "installer\transpaper.iss"
    & $Iscc "/DAppVersion=$Version" "/DBinDir=$BinDir" "/DOutputDir=$OutDir" $IssPath
    if ($LASTEXITCODE -ne 0) {
        throw "ISCC 编译失败（退出码 $LASTEXITCODE）"
    }

    $SetupExe = Join-Path $OutDir "transpaper-v$Version-windows-x86_64-setup.exe"
    $Artifacts = @($SetupExe)

    if (-not $OnlyInstaller) {
        # 4. 打包便携版 zip
        $PortableZip = Join-Path $OutDir "transpaper-v$Version-windows-x86_64.zip"
        $StageDir = Join-Path $OutDir "_stage_portable"
        if (Test-Path $StageDir) { Remove-Item -Recurse -Force $StageDir }
        if (Test-Path $PortableZip) { Remove-Item -Force $PortableZip }
        New-Item -ItemType Directory -Force -Path $StageDir | Out-Null

        Copy-Item $DesktopExe $StageDir
        Copy-Item $CliExe $StageDir
        Copy-Item (Join-Path $RepoRoot "README.md") $StageDir
        Copy-Item (Join-Path $RepoRoot "LICENSE") $StageDir
        Copy-Item -Recurse (Join-Path $RepoRoot "extension") (Join-Path $StageDir "extension")

        Write-Host "==> 打包便携版压缩包..." -ForegroundColor Cyan
        Compress-Archive -Path (Join-Path $StageDir "*") -DestinationPath $PortableZip -CompressionLevel Optimal
        Remove-Item -Recurse -Force $StageDir
        $Artifacts += $PortableZip

        # 5. 打包 Chrome 扩展 zip
        $ExtZip = Join-Path $OutDir "transpaper-extension-v$Version.zip"
        if (Test-Path $ExtZip) { Remove-Item -Force $ExtZip }
        Write-Host "==> 打包 Chrome 扩展压缩包..." -ForegroundColor Cyan
        Compress-Archive -Path (Join-Path $RepoRoot "extension\*") -DestinationPath $ExtZip -CompressionLevel Optimal
        $Artifacts += $ExtZip
    }

    # 6. 生成 SHA256SUMS.txt
    Write-Host "==> 生成 SHA256SUMS.txt..." -ForegroundColor Cyan
    $SumLines = foreach ($a in $Artifacts) {
        $Hash = (Get-FileHash -Algorithm SHA256 $a).Hash.ToLowerInvariant()
        $Name = Split-Path -Leaf $a
        "$Hash  $Name"
    }
    $SumsPath = Join-Path $OutDir "SHA256SUMS.txt"
    [System.IO.File]::WriteAllLines($SumsPath, $SumLines, (New-Object System.Text.UTF8Encoding($false)))

    Write-Host "`n==> 打包完成：$OutDir" -ForegroundColor Green
    Get-ChildItem $OutDir | Format-Table Name, Length, LastWriteTime -AutoSize
}
finally {
    Pop-Location
}
