<#
.SYNOPSIS
  Auto-detects lld-link (or copies rustc's bundled rust-lld.exe into .cargo-target\tools\lld-link.exe)
  and configures CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER without touching RUSTFLAGS.

.EXAMPLE
  . .\scripts\enable-lld.ps1
  . .\scripts\enable-lld.ps1 -PersistUserEnv
  . .\scripts\enable-lld.ps1 -Reset
#>
param(
    [switch]$PersistUserEnv,
    [switch]$Reset,
    [switch]$Force,
    [switch]$Quiet
)
$ErrorActionPreference = "Stop"

$envVarName = "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER"

if ($Reset) {
    Remove-Item "Env:$envVarName" -ErrorAction SilentlyContinue
    if ($PersistUserEnv) {
        [Environment]::SetEnvironmentVariable($envVarName, $null, "User")
        if (-not $Quiet) {
            Write-Host "Linker: cleared $envVarName (session + User env); using default MSVC link.exe."
        }
    } elseif (-not $Quiet) {
        Write-Host "Linker: cleared $envVarName (session); using default MSVC link.exe."
    }
    return
}

$root = Split-Path -Parent $PSScriptRoot
$targetDir = if ($env:CARGO_TARGET_DIR) {
    $env:CARGO_TARGET_DIR
} else {
    Join-Path $root ".cargo-target"
}

$selectedLinker = $null
$sourceLabel = $null

# 0. Respect existing explicit override unless -Force was requested.
$existingEnv = [Environment]::GetEnvironmentVariable($envVarName, "Process")
if (-not $Force -and -not [string]::IsNullOrWhiteSpace($existingEnv)) {
    if ((Test-Path $existingEnv) -or (Get-Command $existingEnv -ErrorAction SilentlyContinue)) {
        $selectedLinker = $existingEnv
        $sourceLabel = "existing env"
    }
}

# 1. Repo-local tools\lld-link.exe (if present).
if (-not $selectedLinker) {
    $repoLld = Join-Path $root "tools\lld-link.exe"
    if (Test-Path $repoLld) {
        $selectedLinker = $repoLld
        $sourceLabel = "repo tools\lld-link.exe"
    }
}

# 2. lld-link.exe on PATH (e.g., LLVM install or GitHub Actions windows-latest).
if (-not $selectedLinker) {
    $pathLld = Get-Command "lld-link.exe" -ErrorAction SilentlyContinue
    if ($pathLld -and $pathLld.Source) {
        $selectedLinker = $pathLld.Source
        $sourceLabel = "PATH"
    }
}

# 3. Portable fallback: copy rustc's bundled rust-lld.exe -> <target-dir>\tools\lld-link.exe
#    (ASCII path avoids Cyrillic %USERPROFILE% issues; filename lld-link.exe makes rust-lld
#    behave as MSVC-compatible lld-link with zero RUSTFLAGS required).
if (-not $selectedLinker) {
    $rustcCmd = Get-Command "rustc" -ErrorAction SilentlyContinue
    if ($rustcCmd) {
        $sysroot = (& $rustcCmd.Source --print sysroot 2>$null)
        if ($LASTEXITCODE -eq 0 -and -not [string]::IsNullOrWhiteSpace($sysroot)) {
            $rustLld = Join-Path $sysroot.Trim() "lib\rustlib\x86_64-pc-windows-msvc\bin\rust-lld.exe"
            if (Test-Path $rustLld) {
                $toolsDir = Join-Path $targetDir "tools"
                New-Item -ItemType Directory -Force -Path $toolsDir | Out-Null
                $cachedLld = Join-Path $toolsDir "lld-link.exe"
                $srcInfo = Get-Item $rustLld
                $needsCopy = $true
                if (Test-Path $cachedLld) {
                    $dstInfo = Get-Item $cachedLld
                    if ($dstInfo.Length -eq $srcInfo.Length -and $dstInfo.LastWriteTimeUtc -eq $srcInfo.LastWriteTimeUtc) {
                        $needsCopy = $false
                    }
                }
                if ($needsCopy) {
                    Copy-Item -Force -Path $rustLld -Destination $cachedLld
                    (Get-Item $cachedLld).LastWriteTimeUtc = $srcInfo.LastWriteTimeUtc
                }
                $selectedLinker = $cachedLld
                $sourceLabel = "bundled rust-lld (cached in .cargo-target\tools\lld-link.exe)"
            }
        }
    }
}

# 4. Graceful fallback to default MSVC link.exe.
if ($selectedLinker) {
    Set-Item -Path "Env:$envVarName" -Value $selectedLinker
    if ($PersistUserEnv) {
        [Environment]::SetEnvironmentVariable($envVarName, $selectedLinker, "User")
    }
    if (-not $Quiet) {
        $scopeNote = if ($PersistUserEnv) { " [persisted to User env]" } else { "" }
        Write-Host "Linker: $selectedLinker ($sourceLabel)$scopeNote"
    }
} else {
    if (-not $Quiet) {
        Write-Host "Linker: lld-link not found; falling back to default MSVC link.exe."
    }
}
