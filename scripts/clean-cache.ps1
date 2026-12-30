<#
.SYNOPSIS
  Safely cleans bloated/transient Cargo build caches while strictly preserving
  shipping artifacts (dist\), portable lld-link (.cargo-target\tools\), dev caches
  (unless -IncludeDebug), and read-only/user directories.

.PARAMETER DryRun
  Report exact paths and sizes that would be deleted without removing anything.

.PARAMETER IncludeDebug
  Also clean .cargo-target\debug and .cargo-target\snap (preserved by default so
  everyday incremental builds stay warm).

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File .\scripts\clean-cache.ps1 -DryRun
  powershell -ExecutionPolicy Bypass -File .\scripts\clean-cache.ps1
  powershell -ExecutionPolicy Bypass -File .\scripts\clean-cache.ps1 -IncludeDebug
#>
param(
    [switch]$DryRun,
    [switch]$IncludeDebug
)
$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
$targetDir = if ($env:CARGO_TARGET_DIR) {
    $env:CARGO_TARGET_DIR
} else {
    Join-Path $root ".cargo-target"
}

function Get-PathSizeBytes {
    param([string]$Path)
    if (-not (Test-Path -LiteralPath $Path)) {
        return [int64]0
    }
    $item = Get-Item -LiteralPath $Path -Force -ErrorAction SilentlyContinue
    if (-not $item) {
        return [int64]0
    }
    if (-not $item.PSIsContainer) {
        return [int64]$item.Length
    }
    $sum = [int64]0
    $files = Get-ChildItem -LiteralPath $Path -Recurse -File -Force -ErrorAction SilentlyContinue
    foreach ($f in $files) {
        $sum += [int64]$f.Length
    }
    return $sum
}

function Format-Size {
    param([int64]$Bytes)
    if ($Bytes -ge 1GB) {
        return "{0:N2} GB" -f ($Bytes / 1GB)
    }
    if ($Bytes -ge 1MB) {
        return "{0:N2} MB" -f ($Bytes / 1MB)
    }
    if ($Bytes -ge 1KB) {
        return "{0:N1} KB" -f ($Bytes / 1KB)
    }
    return "$Bytes B"
}

# Build explicit candidate list (never touches dist\, .cargo-target\tools\, or data\).
$candidates = New-Object System.Collections.Generic.List[object]

$defaultTargetSubdirs = @(
    "dist",
    "release",
    "snapshot-failures",
    "tmp",
    "bugfix_snaps"
)
foreach ($sub in $defaultTargetSubdirs) {
    $p = Join-Path $targetDir $sub
    if (Test-Path -LiteralPath $p) {
        $candidates.Add([pscustomobject]@{ Path = $p; Label = ".cargo-target\$sub" })
    }
}

if ($IncludeDebug) {
    foreach ($sub in @("debug", "snap")) {
        $p = Join-Path $targetDir $sub
        if (Test-Path -LiteralPath $p) {
            $candidates.Add([pscustomobject]@{ Path = $p; Label = ".cargo-target\$sub (-IncludeDebug)" })
        }
    }
}

# Stray backup executables left by hot-swap/dev launches
if (Test-Path -LiteralPath $targetDir) {
    $staleExePatterns = @("connect-*.prev*.exe", "connect-*.running-prev.exe")
    $searchDirs = @($targetDir)
    if (-not $IncludeDebug) {
        foreach ($sub in @("debug", "snap")) {
            $subPath = Join-Path $targetDir $sub
            if (Test-Path -LiteralPath $subPath) {
                $searchDirs += $subPath
            }
        }
    }
    foreach ($dir in $searchDirs) {
        foreach ($pat in $staleExePatterns) {
            $matches = Get-ChildItem -LiteralPath $dir -Filter $pat -File -ErrorAction SilentlyContinue
            foreach ($m in $matches) {
                $rel = $m.FullName.Substring($root.Length).TrimStart('\')
                $candidates.Add([pscustomobject]@{ Path = $m.FullName; Label = $rel })
            }
        }
    }
}

$beforeTargetBytes = Get-PathSizeBytes -Path $targetDir
$beforeTotalBytes = $beforeTargetBytes

$modeLabel = if ($DryRun) { "DRY-RUN (no files will be deleted)" } else { "CLEANUP" }
Write-Host "=== Connect-R Cache Cleanup [$modeLabel] ==="
Write-Host "Target cache dir:  $targetDir"
Write-Host "Include debug/snap: $([bool]$IncludeDebug)"
Write-Host "Preserved:         dist\, .cargo-target\tools\, data\"
if (-not $IncludeDebug) {
    Write-Host "                   .cargo-target\debug\, .cargo-target\snap\"
}
Write-Host ""

if ($candidates.Count -eq 0) {
    Write-Host "Nothing to clean. Current cache size: $(Format-Size $beforeTotalBytes)."
    exit 0
}

$reclaimableBytes = [int64]0
$freedBytes = [int64]0
$failedCount = 0

foreach ($item in $candidates) {
    $bytes = Get-PathSizeBytes -Path $item.Path
    $reclaimableBytes += $bytes
    if ($DryRun) {
        Write-Host ("  [would delete] {0,-42} {1,10}" -f $item.Label, (Format-Size $bytes))
    } else {
        try {
            Remove-Item -LiteralPath $item.Path -Recurse -Force -ErrorAction Stop
            $freedBytes += $bytes
            Write-Host ("  [deleted]      {0,-42} {1,10}" -f $item.Label, (Format-Size $bytes))
        } catch {
            $failedCount++
            Write-Warning ("Failed to delete {0}: {1}" -f $item.Label, $_.Exception.Message)
        }
    }
}

$afterTotalBytes = if ($DryRun) {
    [Math]::Max([int64]0, $beforeTotalBytes - $reclaimableBytes)
} else {
    Get-PathSizeBytes -Path $targetDir
}

Write-Host ""
Write-Host "=== Summary ==="
Write-Host ("Before size:       {0} ({1:N2} GB)" -f (Format-Size $beforeTotalBytes), ($beforeTotalBytes / 1GB))
if ($DryRun) {
    Write-Host ("Projected after:   {0} ({1:N2} GB)" -f (Format-Size $afterTotalBytes), ($afterTotalBytes / 1GB))
    Write-Host ("Reclaimable:       {0} ({1:N2} GB)" -f (Format-Size $reclaimableBytes), ($reclaimableBytes / 1GB))
} else {
    $actualFreed = [Math]::Max([int64]0, $beforeTotalBytes - $afterTotalBytes)
    Write-Host ("After size:        {0} ({1:N2} GB)" -f (Format-Size $afterTotalBytes), ($afterTotalBytes / 1GB))
    Write-Host ("Total freed:       {0} ({1:N2} GB)" -f (Format-Size $actualFreed), ($actualFreed / 1GB))
    if ($failedCount -gt 0) {
        Write-Warning "$failedCount item(s) could not be deleted (possibly in use)."
    }
}
