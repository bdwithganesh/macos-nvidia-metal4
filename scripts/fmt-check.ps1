# Per-crate rustfmt check.
#
# `cargo fmt --all -- --check` is the obvious command, but it cannot express
# "two dev-only tools are currently unformatted": rustfmt's `ignore` key is
# unstable and is ignored by the pinned stable toolchain. This wrapper checks
# every workspace crate individually and skips only the explicit list in
# scripts/fmt-skip.txt. A new crate is checked automatically.
#
# Usage: pwsh scripts/fmt-check.ps1 [-Root <repo>] [-SkipList <file>]

[CmdletBinding()]
param(
    [string]$Root,
    [string]$SkipList
)

# Parameter defaults cannot use $PSScriptRoot reliably on Windows PowerShell
# 5.1 (it is empty while the default is evaluated). Resolve inside the body.
if (-not $Root) { $Root = Split-Path -Parent $PSScriptRoot }
if (-not $SkipList) { $SkipList = Join-Path $PSScriptRoot 'fmt-skip.txt' }

$ErrorActionPreference = 'Continue'
$rootFull = (Resolve-Path -LiteralPath $Root).Path
$skip = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
if (Test-Path -LiteralPath $SkipList) {
    foreach ($raw in [System.IO.File]::ReadAllLines($SkipList)) {
        $line = ($raw -replace '#.*$', '').Trim()
        if ($line.Length -gt 0) { $skip.Add($line) | Out-Null }
    }
}

$crates = @(
    Get-ChildItem -LiteralPath (Join-Path $rootFull 'crates') -Directory |
        Where-Object { Test-Path -LiteralPath (Join-Path $_.FullName 'Cargo.toml') } |
        Sort-Object Name |
        ForEach-Object { $_.Name }
)
if (Test-Path -LiteralPath (Join-Path $rootFull 'xtask/Cargo.toml')) { $crates += 'xtask' }

$failed = [System.Collections.Generic.List[string]]::new()
$checked = 0
foreach ($crate in $crates) {
    if ($skip.Contains($crate)) {
        Write-Host "fmt SKIP (debt): $crate"
        continue
    }
    Write-Host "fmt check: $crate"
    Push-Location $rootFull
    try { & cargo fmt -p $crate -- --check } finally { Pop-Location }
    if ($LASTEXITCODE -ne 0) {
        $failed.Add($crate) | Out-Null
    } else {
        $checked++
    }
}

Write-Host ''
if ($failed.Count -gt 0) {
    Write-Host ("fmt --check FAILED: {0}" -f ($failed -join ', ')) -ForegroundColor Red
    exit 1
}
Write-Host ("fmt --check OK ({0} crate(s) checked; {1} skipped)" -f $checked, $skip.Count) -ForegroundColor Green
exit 0
