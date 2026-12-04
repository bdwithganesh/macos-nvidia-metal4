# Hardening CI entry point (Windows / PowerShell 5.1+).
#
# Runs every gate, keeps going after a failure, and prints one summary. The
# macOS counterpart is scripts/ci.sh; keep the two step lists in sync.
#
#   powershell -ExecutionPolicy Bypass -File scripts/ci.ps1
#   pwsh scripts/ci.ps1
#   pwsh scripts/ci.ps1 -Stats                  # extra audit/clippy tables
#   pwsh scripts/ci.ps1 -StrictClippy           # literal -D warnings gate
#   pwsh scripts/ci.ps1 -SkipTest               # fast pre-commit loop
#
# Notes:
#   - `cargo clippy -- -D warnings` is not green on this tree yet (485
#     diagnostics measured 2026-11-28). The default step is the no-new-debt
#     ratchet; -StrictClippy is the target gate. See docs/HARDENING.md.
#   - `scripts/fmt-check.ps1` checks every crate with `cargo fmt -p <crate>
#     -- --check` and skips only the dev-only tools in scripts/fmt-skip.txt.
#     rustfmt's own `ignore` key is unstable and is not used.
#   - The panic audit is the only step allowed to be "new debt": it fails on a
#     genuinely new production occurrence, never on an allowlist mismatch that
#     was not updated with the code.

[CmdletBinding()]
param(
    [switch]$SkipFmt,
    [switch]$SkipClippy,
    [switch]$SkipTest,
    [switch]$SkipNoDefault,
    [switch]$SkipAudit,
    [switch]$StrictClippy,
    [switch]$UpdateClippyBaseline,
    [switch]$Stats
)

$ErrorActionPreference = 'Continue'
$ProgressPreference = 'SilentlyContinue'
$env:CARGO_TERM_COLOR = 'never'
$env:CLICOLOR = '0'

$root = (Resolve-Path -LiteralPath (Split-Path -Parent $PSScriptRoot)).Path
$scriptDir = $PSScriptRoot
$failures = [System.Collections.Generic.List[string]]::new()

function Invoke-Step {
    param(
        [Parameter(Mandatory = $true)][string]$Name,
        [Parameter(Mandatory = $true)][scriptblock]$Body
    )
    Write-Host ''
    Write-Host "==> $Name" -ForegroundColor Cyan
    $code = 0
    try {
        & $Body
        $code = $LASTEXITCODE
        if ($null -eq $code) { $code = 0 }
    } catch {
        Write-Host ("exception: " + $_.Exception.Message) -ForegroundColor Red
        $code = 1
    }
    if ($code -ne 0) {
        Write-Host "FAIL: $Name (exit $code)" -ForegroundColor Red
        $failures.Add($Name) | Out-Null
    } else {
        Write-Host "PASS: $Name" -ForegroundColor Green
    }
}

Push-Location $root
try {
    Write-Host "repo:    $root"
    Write-Host "host:    $([System.Environment]::OSVersion.VersionString)"
    Write-Host "pwsh:    $($PSVersionTable.PSVersion)"
    & cargo --version
    & rustc --version
    if ($LASTEXITCODE -ne 0) {
        Write-Host 'cargo/rustc not available; nothing can run.' -ForegroundColor Red
        exit 1
    }

    if (-not $SkipFmt) {
        Invoke-Step 'fmt --check' {
            & (Join-Path $scriptDir 'fmt-check.ps1') -Root $root
        }
    }

    if (-not $SkipClippy) {
        Invoke-Step 'clippy (ratchet)' {
            $ratchet = Join-Path $scriptDir 'clippy-ratchet.ps1'
            $clippyArgs = @{ Root = $root; Baseline = (Join-Path $scriptDir 'clippy-baseline.txt') }
            if ($StrictClippy) { $clippyArgs['Strict'] = $true }
            if ($UpdateClippyBaseline) { $clippyArgs['Update'] = $true }
            if ($Stats) { $clippyArgs['Stats'] = $true }
            & $ratchet @clippyArgs
        }
    }

    if (-not $SkipTest) {
        Invoke-Step 'test --workspace' {
            cargo test --workspace
        }
    }

    if (-not $SkipNoDefault) {
        foreach ($crate in @('nvgsp-mem', 'nvgsp-va', 'nvgsp-fifo')) {
            Invoke-Step "check $crate --no-default-features" {
                cargo check -p $crate --no-default-features --lib
            }
        }
    }

    if (-not $SkipAudit) {
        Invoke-Step 'panic audit' {
            $audit = Join-Path $scriptDir 'audit-symbols.ps1'
            $auditArgs = @{ Root = $root; Allowlist = (Join-Path $scriptDir 'audit-allowlist.txt') }
            if ($Stats) { $auditArgs['Stats'] = $true }
            & $audit @auditArgs
        }
    }

    Write-Host ''
    if ($failures.Count -gt 0) {
        Write-Host ("CI FAILED: {0} step(s): {1}" -f $failures.Count, ($failures -join ', ')) -ForegroundColor Red
        exit 1
    }
    Write-Host 'CI PASSED: all selected steps' -ForegroundColor Green
    exit 0
}
finally {
    Pop-Location
}
