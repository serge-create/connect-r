<#
.SYNOPSIS
  Builds connect-r release binary, runs pre-flight checks, and packages dist\
  (connect-r.exe, optional portable .zip, optional Inno Setup installer, and SHA256SUMS.txt).

.PARAMETER Renderer
  Comma-separated Cargo features for Slint renderers (default: renderer-software,renderer-femtovg).

.PARAMETER Profile
  Cargo build profile: release or dist (default: dist).

.PARAMETER SkipChecks
  Skip pre-flight cargo test and cargo clippy.

.PARAMETER NoLld
  Disable auto-detection of lld-link and use default MSVC link.exe.

.PARAMETER StaticCrt
  Link the Windows CRT statically (-C target-feature=+crt-static) for the release binary so
  connect-r.exe has zero VCRUNTIME140.dll / UCRT runtime redistribution dependency.
  Applied only to the release cargo build (never invalidates dev/test cache).

.PARAMETER Zip
  Create dist\connect-r-<version>-win64-portable.zip containing connect-r.exe and root docs.

.PARAMETER Installer
  Build dist\connect-r-<version>-win64-setup.exe via Inno Setup 6 (ISCC.exe) using packaging\connect-r.iss.

.PARAMETER PackageOnly
  Package an existing dist\connect-r.exe into .zip / installer and regenerate dist\SHA256SUMS.txt
  without rebuilding connect-r.exe.
#>
param(
    [string]$Renderer = "renderer-software,renderer-femtovg",
    [ValidateSet("release", "dist")]
    [string]$Profile = "dist",
    [switch]$SkipChecks,
    [switch]$NoLld,
    [switch]$StaticCrt,
    [switch]$Zip,
    [switch]$Installer,
    [switch]$PackageOnly
)
$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
if (-not $env:CARGO_TARGET_DIR) {
    $env:CARGO_TARGET_DIR = Join-Path $root ".cargo-target"
}
$dist = Join-Path $root "dist"
$manifestPath = Join-Path $root "Cargo.toml"

function Get-WorkspaceVersion {
    param([string]$CargoTomlPath)
    $inWorkspacePkg = $false
    foreach ($line in (Get-Content -Path $CargoTomlPath)) {
        $trimmed = $line.Trim()
        if ($trimmed -match '^\[(.+)\]$') {
            $inWorkspacePkg = ($Matches[1] -eq 'workspace.package')
            continue
        }
        if ($inWorkspacePkg -and $trimmed -match '^version\s*=\s*"([^"]+)"') {
            return $Matches[1]
        }
    }
    return "0.1.0"
}

function Find-InnoSetupCompiler {
    $cmd = Get-Command "ISCC.exe" -ErrorAction SilentlyContinue
    if ($cmd -and $cmd.Source) {
        return $cmd.Source
    }
    $candidates = @(
        "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
        "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
        "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
    )
    foreach ($path in $candidates) {
        if (-not [string]::IsNullOrWhiteSpace($path) -and (Test-Path -LiteralPath $path)) {
            return $path
        }
    }
    return $null
}

$version = Get-WorkspaceVersion -CargoTomlPath $manifestPath
$exeDst = Join-Path $dist "connect-r.exe"
$sumsPath = Join-Path $dist "SHA256SUMS.txt"

$linkerEnvName = "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER"
$hadPrevLinker = Test-Path "Env:$linkerEnvName"
$prevLinker = if ($hadPrevLinker) { [Environment]::GetEnvironmentVariable($linkerEnvName, "Process") } else { $null }

$hadPrevRustflags = Test-Path "Env:RUSTFLAGS"
$prevRustflags = if ($hadPrevRustflags) { [Environment]::GetEnvironmentVariable("RUSTFLAGS", "Process") } else { $null }

$activeLinker = "(skipped -PackageOnly)"
$buildSeconds = 0.0

try {
    if ($PackageOnly) {
        if (-not (Test-Path -LiteralPath $exeDst)) {
            throw "-PackageOnly requested, but $exeDst does not exist. Run a release build first."
        }
        Write-Host "Packaging existing binary (-PackageOnly): $exeDst (version $version)"
    } else {
        if ($NoLld) {
            Remove-Item "Env:$linkerEnvName" -ErrorAction SilentlyContinue
            Write-Host "Linker: default MSVC link.exe (-NoLld)"
        } else {
            $enableLldScript = Join-Path $PSScriptRoot "enable-lld.ps1"
            if (Test-Path $enableLldScript) {
                . $enableLldScript
            } else {
                Write-Host "Linker: default MSVC link.exe (enable-lld.ps1 not found)"
            }
        }
        $activeLinker = [Environment]::GetEnvironmentVariable($linkerEnvName, "Process")
        if ([string]::IsNullOrWhiteSpace($activeLinker)) {
            $activeLinker = "MSVC link.exe (default)"
        }

        if (-not $SkipChecks) {
            Write-Host "Running pre-flight checks (cargo test + cargo clippy)..."
            cargo test --workspace --manifest-path $manifestPath
            if ($LASTEXITCODE -ne 0) { throw "cargo test failed with exit code $LASTEXITCODE" }

            cargo clippy --workspace --all-targets --manifest-path $manifestPath -- -D warnings
            if ($LASTEXITCODE -ne 0) { throw "cargo clippy failed with exit code $LASTEXITCODE" }
        }

        if ($StaticCrt) {
            $crtFlag = "-C target-feature=+crt-static"
            if ([string]::IsNullOrWhiteSpace($prevRustflags)) {
                $env:RUSTFLAGS = $crtFlag
            } elseif ($prevRustflags -notmatch '\+crt-static') {
                $env:RUSTFLAGS = "$prevRustflags $crtFlag"
            }
            Write-Host "CRT mode: static ($env:RUSTFLAGS)"
        }

        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        $normalizedFeatures = ($Renderer -split ',' | ForEach-Object { $_.Trim() } | Where-Object { $_ } | Sort-Object) -join ','
        $isDefaultRenderer = ($normalizedFeatures -eq "renderer-femtovg,renderer-software")
        if ($isDefaultRenderer) {
            Write-Host "Building connect-r (--profile $Profile, default features: $Renderer)..."
            cargo build --profile $Profile --manifest-path $manifestPath -p connect-r
        } else {
            Write-Host "Building connect-r (--profile $Profile, --no-default-features, --features $Renderer)..."
            cargo build --profile $Profile --manifest-path $manifestPath -p connect-r --no-default-features --features $Renderer
        }
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed with exit code $LASTEXITCODE" }
        $sw.Stop()
        $buildSeconds = [math]::Round($sw.Elapsed.TotalSeconds, 1)

        if (Test-Path $dist) { Remove-Item -Recurse -Force $dist }
        New-Item -ItemType Directory -Force -Path $dist | Out-Null

        $exeSrc = Join-Path $env:CARGO_TARGET_DIR "$Profile\connect-r.exe"
        Copy-Item $exeSrc $exeDst -Force
    }

    $zipPath = $null
    if ($Zip) {
        $zipName = "connect-r-$version-win64-portable.zip"
        $zipPath = Join-Path $dist $zipName
        if (Test-Path -LiteralPath $zipPath) {
            Remove-Item -LiteralPath $zipPath -Force
        }
        $zipInputs = New-Object System.Collections.Generic.List[string]
        $zipInputs.Add($exeDst)
        foreach ($doc in @("LICENSE", "THIRD_PARTY_NOTICES.md", "README.md", "SECURITY.md", "CHANGELOG.md")) {
            $docPath = Join-Path $root $doc
            if (Test-Path -LiteralPath $docPath) {
                $zipInputs.Add($docPath)
            }
        }
        Write-Host "Creating portable ZIP: $zipPath"
        Compress-Archive -Path $zipInputs.ToArray() -DestinationPath $zipPath -CompressionLevel Optimal -Force
    }

    $installerPath = $null
    if ($Installer) {
        $iscc = Find-InnoSetupCompiler
        if (-not $iscc) {
            throw "Inno Setup 6 (ISCC.exe) not found. Install Inno Setup 6 or add ISCC.exe to PATH to build with -Installer."
        }
        $issPath = Join-Path $root "packaging\connect-r.iss"
        if (-not (Test-Path -LiteralPath $issPath)) {
            throw "Inno Setup script not found: $issPath"
        }
        Write-Host "Building Inno Setup installer via $iscc..."
        & $iscc "/DMyAppVersion=$version" "/DMySourceDir=$dist" "/DMyOutputDir=$dist" $issPath
        if ($LASTEXITCODE -ne 0) { throw "ISCC.exe failed with exit code $LASTEXITCODE" }
        $installerPath = Join-Path $dist "connect-r-$version-win64-setup.exe"
    }

    # Regenerate SHA256SUMS.txt for all shipping artifacts in dist\
    $artifacts = Get-ChildItem -LiteralPath $dist -File |
        Where-Object { $_.Name -ne "SHA256SUMS.txt" } |
        Sort-Object Name
    $sumLines = New-Object System.Collections.Generic.List[string]
    foreach ($art in $artifacts) {
        $h = (Get-FileHash -Algorithm SHA256 -Path $art.FullName).Hash.ToLowerInvariant()
        $sumLines.Add("$h  $($art.Name)")
    }
    $sumLines | Set-Content -Path $sumsPath -Encoding ASCII

    $exeHash = (Get-FileHash -Algorithm SHA256 -Path $exeDst).Hash.ToLowerInvariant()
    $exeSizeMb = [math]::Round((Get-Item $exeDst).Length / 1MB, 2)
    $distBytes = (Get-ChildItem -Recurse -File $dist | Measure-Object -Property Length -Sum).Sum
    $distSizeMb = [math]::Round($distBytes / 1MB, 2)

    Write-Host ""
    Write-Host "=== Build Summary ==="
    Write-Host "Version:        $version"
    Write-Host "Profile:        $(if ($PackageOnly) { '(PackageOnly)' } else { $Profile })"
    Write-Host "Renderer:       $Renderer"
    Write-Host "Static CRT:     $([bool]$StaticCrt)"
    Write-Host "Linker:         $activeLinker"
    Write-Host "Build time:     $buildSeconds s"
    Write-Host "Exe size:       $exeSizeMb MB"
    if ($zipPath -and (Test-Path -LiteralPath $zipPath)) {
        $zipMb = [math]::Round((Get-Item $zipPath).Length / 1MB, 2)
        Write-Host "Portable ZIP:   $zipPath ($zipMb MB)"
    }
    if ($installerPath -and (Test-Path -LiteralPath $installerPath)) {
        $instMb = [math]::Round((Get-Item $installerPath).Length / 1MB, 2)
        Write-Host "Installer:      $installerPath ($instMb MB)"
    }
    Write-Host "Dist size:      $distSizeMb MB"
    Write-Host "SHA256 (exe):   $exeHash"
    Write-Host "Output:         $exeDst"
    Write-Host "Checksums:      $sumsPath"
} finally {
    if ($hadPrevLinker) {
        Set-Item -Path "Env:$linkerEnvName" -Value $prevLinker
    } else {
        Remove-Item "Env:$linkerEnvName" -ErrorAction SilentlyContinue
    }
    if ($hadPrevRustflags) {
        Set-Item -Path "Env:RUSTFLAGS" -Value $prevRustflags
    } else {
        Remove-Item "Env:RUSTFLAGS" -ErrorAction SilentlyContinue
    }
}
