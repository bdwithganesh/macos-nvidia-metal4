# Clippy ratchet.
#
# `-D warnings` against this tree is red: 485 pre-existing diagnostics were
# measured on 2026-11-28 (docs/HARDENING.md). Deleting the lint gate or
# disabling lints would make the repo look clean without fixing anything.
# Instead this script freezes the current diagnostics by (file, level+message)
# count and fails when a count grows. It is a ratchet, not a replacement for
# the target:
#
#   pwsh scripts/clippy-ratchet.ps1 -Strict
#
# is the literal `cargo clippy --workspace --all-targets -- -D warnings` gate
# and must become the default once the baseline is empty.
#
# The baseline key deliberately drops line/column so ordinary edits that move
# code do not require a baseline update, while a new diagnostic with the same
# message in the same file still fails (count increases). Duplicate
# diagnostics from multiple test targets are de-duplicated by
# (file,line,col,level,message).
#
# Short `--message-format` omits clippy's lint name, so the fingerprint is the
# diagnostic message with `: help:/note:/suggestion:` tails removed. Deny-by-
# default clippy lints arrive as errors; the one in this tree
# (`not_unsafe_ptr_arg_deref` on C exports) is recognised by its message
# prefix and is baselined like a warning. Every other error is a compile error
# and fails the step.
#
# Usage:
#   pwsh scripts/clippy-ratchet.ps1                  # ratchet
#   pwsh scripts/clippy-ratchet.ps1 -Strict          # -D warnings
#   pwsh scripts/clippy-ratchet.ps1 -Update          # regenerate baseline
#   pwsh scripts/clippy-ratchet.ps1 -Stats           # ratchet + top diagnostics

[CmdletBinding()]
param(
    [string]$Root,
    [string]$Baseline,
    [switch]$Strict,
    [switch]$Update,
    [switch]$Stats
)

if (-not $Root) { $Root = Split-Path -Parent $PSScriptRoot }
if (-not $Baseline) { $Baseline = Join-Path $PSScriptRoot 'clippy-baseline.txt' }
$ErrorActionPreference = 'Continue'
$ProgressPreference = 'SilentlyContinue'
$env:CARGO_TERM_COLOR = 'never'
$env:CLICOLOR = '0'
$rootFull = (Resolve-Path -LiteralPath $Root).Path
$log = $null

Push-Location $rootFull
try {
    $log = [System.IO.Path]::GetTempFileName()
    $cargoArgs = @('clippy', '--workspace', '--all-targets', '--message-format=short')
    if ($Strict) {
        $cargoArgs += @('--', '-D', 'warnings', '-D', 'clippy::disallowed_methods')
    } else {
        # `disallowed_methods` is allow-by-default; -W activates the
        # std::process::exit rule from clippy.toml without denying every
        # pre-existing diagnostic.
        $cargoArgs += @('--', '-W', 'clippy::disallowed_methods')
    }

    Write-Host ("clippy: cargo " + ($cargoArgs -join ' '))
    # Windows PowerShell 5.1 mangles native stderr through `2>&1 | Tee-Object`
    # (wraps/truncates long diagnostics), which corrupts the fingerprint. Let
    # cmd.exe do the redirection so the log contains raw cargo lines.
    $quotedLog = '"' + $log + '"'
    $cmdline = 'cargo ' + ($cargoArgs -join ' ') + ' > ' + $quotedLog + ' 2>&1'
    & cmd.exe /d /c $cmdline | Out-Null
    $code = $LASTEXITCODE

    $lines = @(Get-Content -LiteralPath $log -ErrorAction SilentlyContinue)
    $seen = [System.Collections.Generic.HashSet[string]]::new()
    $counts = [System.Collections.Generic.Dictionary[string, int]]::new([System.StringComparer]::Ordinal)
    $samples = @{}
    $hardErrors = [System.Collections.Generic.List[string]]::new()

    foreach ($line in $lines) {
        if ($line -match '^(?<file>.+?\.(?:rs|toml)):(?<line>\d+):(?<col>\d+): (?<level>warning|error): (?<msg>.*)$') {
            $file = $Matches['file'] -replace '\\', '/'
            $lineNo = [int]$Matches['line']
            $colNo = [int]$Matches['col']
            $level = $Matches['level']
            $msg = $Matches['msg']
            $idx = $file.IndexOf('crates/')
            if ($idx -lt 0) { $idx = $file.IndexOf('xtask/') }
            if ($idx -ge 0) { $file = $file.Substring($idx) }

            # nv-fuzz-check is the dev-only robustness harness; its test files
            # are written by another lane and churn constantly. Warnings there
            # are not shipped code. Compile errors are still hard failures.
            if ($level -eq 'warning' -and $file -like 'crates/nv-fuzz-check/*') { continue }

            $baseMsg = ($msg -replace ': (help|note|suggestion):.*$', '').Trim()
            $baseMsg = ($baseMsg -replace '\s+', ' ')
            if ($baseMsg.Length -gt 160) { $baseMsg = $baseMsg.Substring(0, 160) }

            # Deny-by-default clippy lint(s). Short output has no lint name;
            # the message prefix is the discriminator. Keep this list explicit:
            # a new deny-level diagnostic must be reviewed, not silently frozen.
            $knownDeny = $baseMsg -match '^this public function might dereference a raw pointer'
            if ($level -eq 'error' -and -not $knownDeny) {
                $hardErrors.Add($line)
                continue
            }

            $id = '{0}|{1}|{2}|{3}|{4}' -f $file, $lineNo, $colNo, $level, $msg
            if (-not $seen.Add($id)) { continue }

            $tag = if ($level -eq 'error') { 'E' } else { 'W' }
            $key = '{0}|{1}:{2}' -f $file, $tag, $baseMsg
            if ($counts.ContainsKey($key)) {
                $counts[$key] += 1
            } else {
                $counts[$key] = 1
                $samples[$key] = $line.Trim()
            }
        } elseif ($line -match '^\s*error(\[|:)') {
            if ($line -notmatch 'could not compile|aborting due to|Some errors have detailed explanations') {
                $hardErrors.Add($line)
            }
        }
    }

    if ($Strict) {
        if ($code -ne 0) {
            Write-Host ''
            Write-Host "strict clippy (-D warnings): FAIL (exit $code)"
            $lines | Select-Object -Last 40 | ForEach-Object { Write-Host "  $_" }
            exit 1
        }
        Write-Host 'strict clippy (-D warnings): OK'
        exit 0
    }

    if ($hardErrors.Count -gt 0 -or ($code -ne 0 -and $counts.Count -eq 0)) {
        Write-Host ''
        Write-Host "clippy ratchet cannot compare: the workspace did not compile (exit $code)."
        if ($hardErrors.Count -gt 0) {
            Write-Host 'first hard errors:'
            $hardErrors | Select-Object -First 20 | ForEach-Object { Write-Host "  $_" }
        } else {
            $lines | Select-Object -Last 30 | ForEach-Object { Write-Host "  $_" }
        }
        exit 1
    }

    if ($Update) {
        $header = @(
            '# Clippy baseline -- generated by scripts/clippy-ratchet.ps1 -Update.',
            '# Format: count|file|W:message (warning) or E:message (known deny-level clippy).',
            '# Key drops line/column so edits do not churn it; a new diagnostic with',
            '# the same message in the same file increases the count. This is frozen',
            '# debt, not a target state: burn it down until -Strict passes.',
            ''
        )
        $body = foreach ($key in ($counts.Keys | Sort-Object)) {
            $parts = $key -split '\|', 2
            '{0}|{1}|{2}' -f $counts[$key], $parts[0], $parts[1]
        }
        [System.IO.File]::WriteAllText($Baseline, (($header + $body) -join "`n") + "`n")
        Write-Host "wrote $($counts.Count) keys / $(($counts.Values | Measure-Object -Sum).Sum) diagnostics to $Baseline"
    }

    if (-not (Test-Path -LiteralPath $Baseline)) {
        Write-Host "clippy baseline missing: $Baseline"
        Write-Host 'Run: pwsh scripts/clippy-ratchet.ps1 -Update'
        exit 1
    }

    $base = [System.Collections.Generic.Dictionary[string, int]]::new([System.StringComparer]::Ordinal)
    foreach ($raw in [System.IO.File]::ReadAllLines($Baseline)) {
        $line = $raw.Trim()
        if ($line.Length -eq 0 -or $line.StartsWith('#')) { continue }
        if ($line -notmatch '^(?<n>\d+)\|(?<file>[^|]+)\|(?<key>.+)$') {
            Write-Host "invalid clippy baseline entry: $raw"
            exit 2
        }
        $key = '{0}|{1}' -f $Matches['file'], $Matches['key']
        $base[$key] = [int]$Matches['n']
    }

    $new = [System.Collections.Generic.List[string]]::new()
    $stale = [System.Collections.Generic.List[string]]::new()
    foreach ($key in $counts.Keys) {
        $allowed = if ($base.ContainsKey($key)) { $base[$key] } else { 0 }
        if ($counts[$key] -gt $allowed) { $new.Add($key) }
    }
    foreach ($key in $base.Keys) {
        $current = if ($counts.ContainsKey($key)) { $counts[$key] } else { 0 }
        if ($base[$key] -gt $current) { $stale.Add($key) }
    }

    $total = ($counts.Values | Measure-Object -Sum).Sum
    Write-Host ''
    Write-Host ("clippy ratchet: {0} diagnostics in {1} keys; baseline {2} keys / {3} diagnostics" -f `
        $total, $counts.Count, $base.Count, (($base.Values | Measure-Object -Sum).Sum))

    if ($Stats) {
        $top = $counts.Keys | ForEach-Object {
            $parts = $_ -split '\|', 2
            [pscustomobject]@{ Count = $counts[$_]; Diagnostic = $parts[1]; File = $parts[0] }
        } | Sort-Object Count -Descending | Select-Object -First 15
        $top | Format-Table -AutoSize | Out-String -Width 240 | Write-Host
    }

    if ($stale.Count -gt 0) {
        Write-Warning ("{0} baseline key(s) improved; prune with -Update:" -f $stale.Count)
    }
    if ($new.Count -gt 0) {
        Write-Host ''
        Write-Host ("FAIL: {0} clippy key(s) exceed the baseline:" -f $new.Count)
        foreach ($key in ($new | Sort-Object)) {
            $allowed = if ($base.ContainsKey($key)) { $base[$key] } else { 0 }
            Write-Host ("  {0}  ({1} -> {2})" -f $key, $allowed, $counts[$key])
            if ($samples.ContainsKey($key)) { Write-Host ("    " + $samples[$key]) }
        }
        Write-Host ''
        Write-Host 'Fix the new diagnostic, or (owning lane only) refresh the baseline'
        Write-Host 'with -Update after reviewing every changed line. Do not add -A lints.'
        exit 1
    }

    Write-Host 'clippy ratchet: OK (no new diagnostics)'
    exit 0
}
finally {
    Pop-Location
    if ($log -and (Test-Path -LiteralPath $log)) {
        Remove-Item -LiteralPath $log -Force -ErrorAction SilentlyContinue
    }
}
