# Panic/unwrap audit for library code.
#
# Scans crates/*/src/**/*.rs and reports every `.unwrap()`, `.expect(`,
# `panic!(`, `todo!(` and `unimplemented!(` that is compiled into the library.
# Excluded:
#   - integration tests (crates/*/tests/**), never in src/ anyway;
#   - inline `#[cfg(test)]` items: scanning stops at the first such attribute,
#     which is how every crate in this tree gates its test module. If a file
#     ever puts production code after a `#[cfg(test)]` item, split the file
#     instead of weakening this rule;
#   - line comments and doc comments (`//`, `///`, `//!`). A trailing comment on
#     a code line is not stripped, so an audit hit can be a comment-only
#     occurrence; fix by moving the comment to its own line.
#
# The allowlist is a multiset: `path:line:kind` may appear more than once when a
# line contains the same construct twice. CI fails when the current count for a
# key is greater than the allowlisted count (a new occurrence), and warns when
# it is smaller (a stale entry that should be pruned). Line shifts therefore
# produce a real failure: update the allowlist in the same commit that moves
# the code, so the review sees the new location.
#
# Usage:
#   pwsh scripts/audit-symbols.ps1                 # gate, exit 1 on new hits
#   pwsh scripts/audit-symbols.ps1 -Stats          # gate + per-crate/cast table
#   pwsh scripts/audit-symbols.ps1 -Update         # regenerate the allowlist
#   pwsh scripts/audit-symbols.ps1 -Allowlist x    # alternate allowlist
#
# This script is deliberately dependency-free (no Python, no ripgrep).

[CmdletBinding()]
param(
    [string]$Root,
    [string]$Allowlist,
    [switch]$Update,
    [switch]$Stats
)

if (-not $Root) { $Root = Split-Path -Parent $PSScriptRoot }
if (-not $Allowlist) { $Allowlist = Join-Path $PSScriptRoot 'audit-allowlist.txt' }
$ErrorActionPreference = 'Stop'
$rootFull = (Resolve-Path -LiteralPath $Root).Path.TrimEnd('\', '/')
# nv-fuzz-check is a dev-only robustness harness (workspace description:
# "deterministic malformed-input robustness harness"). It is not linked into a
# driver, and `panic!` is how it reports a bad fixture or a failed invariant.
# Excluding it keeps the library gate about shipped code. Everything else under
# crates/*/src is in scope, including parsers that are only used by a kext.
$excludedCrates = @('nv-fuzz-check')
$kinds = @('unwrap', 'expect', 'panic', 'todo', 'unimplemented')
$kindPatterns = [ordered]@{
    unwrap        = '\.unwrap\(\)'
    expect        = '\.expect\('
    panic         = 'panic!\('
    todo          = 'todo!\('
    unimplemented = 'unimplemented!\('
}
$castPattern = '\bas\s+(?<ty>u8|u16|u32|u64|u128|i8|i16|i32|i64|i128|usize|isize)\b'

function New-Counter {
    return [System.Collections.Generic.Dictionary[string, int]]::new([System.StringComparer]::Ordinal)
}

function Add-Count {
    param($Counter, [string]$Key, [int]$N = 1)
    if ($Counter.ContainsKey($Key)) { $Counter[$Key] += $N } else { $Counter[$Key] = $N }
}

# One pass over production source. Returns symbol occurrences and cast counts.
function Get-AuditData {
    param([string]$RootFull)

    $hits = [System.Collections.Generic.List[object]]::new()
    $castTotals = New-Counter
    $castByCrate = @{}
    $crateRows = [System.Collections.Generic.List[object]]::new()
    $cratesDir = Join-Path $RootFull 'crates'

    foreach ($crateDir in Get-ChildItem -LiteralPath $cratesDir -Directory | Sort-Object Name) {
        $src = Join-Path $crateDir.FullName 'src'
        if (-not (Test-Path -LiteralPath $src)) { continue }
        if ($excludedCrates -contains $crateDir.Name) { continue }

        $crate = $crateDir.Name
        $castByCrate[$crate] = New-Counter
        $files = @(Get-ChildItem -LiteralPath $src -Recurse -Filter '*.rs' -File | Sort-Object FullName)
        $srcLines = 0
        $prodLines = 0

        foreach ($file in $files) {
            $rel = $file.FullName.Substring($RootFull.Length).TrimStart('\', '/') -replace '\\', '/'
            # Test-only source files that are declared with `mod tests;` from a
            # `#[cfg(test)]` block in the parent module (nv-ffi-kext uses this
            # layout). The attribute is in the parent, so the scanner would
            # otherwise treat the file as production code.
            if ($rel -match '(^|/)tests?\.rs$' -or $rel -match '/(tests?)/') { continue }
            $inTests = $false
            $lineNo = 0

            foreach ($line in [System.IO.File]::ReadAllLines($file.FullName)) {
                $lineNo++
                $srcLines++

                $trimmed = $line.TrimStart()
                $isComment = $trimmed.StartsWith('//!') -or $trimmed.StartsWith('///') -or $trimmed.StartsWith('//')
                if (-not $inTests -and -not $isComment -and $line -match '#\[cfg\(test\)\]') {
                    $inTests = $true
                    continue
                }
                if ($inTests) { continue }

                $prodLines++
                if ($isComment) { continue }

                foreach ($kind in $kinds) {
                    $matches = [regex]::Matches($line, $kindPatterns[$kind])
                    for ($i = 0; $i -lt $matches.Count; $i++) {
                        $hits.Add([pscustomobject]@{
                            Crate = $crate
                            File  = $rel
                            Line  = $lineNo
                            Kind  = $kind
                            Text  = $line.Trim()
                            Key   = ('{0}:{1}:{2}' -f $rel, $lineNo, $kind)
                        })
                    }
                }

                foreach ($m in [regex]::Matches($line, $castPattern)) {
                    $ty = $m.Groups['ty'].Value
                    $group = switch -Regex ($ty) {
                        '^(u8|u16|i8|i16)$' { 'narrow' }
                        '^(u32|i32)$' { 'to32' }
                        '^(usize|isize)$' { 'width' }
                        default { 'wide' }
                    }
                    Add-Count -Counter $castTotals -Key $group
                    Add-Count -Counter $castByCrate[$crate] -Key $group
                }
            }
        }

        $crateRows.Add([pscustomobject]@{
            Crate       = $crate
            Files       = $files.Count
            SrcLines    = $srcLines
            ProdLines   = $prodLines
            CastNarrow  = $castByCrate[$crate]['narrow']
            Cast32      = $castByCrate[$crate]['to32']
            CastWidth   = $castByCrate[$crate]['width']
            CastWide    = $castByCrate[$crate]['wide']
        })
    }

    return [pscustomobject]@{
        Hits      = $hits
        Casts     = $castTotals
        CastCrate = $castByCrate
        Crates    = $crateRows
    }
}

function Read-Allowlist {
    param([string]$Path)
    $allowed = New-Counter
    if (-not (Test-Path -LiteralPath $Path)) { return $allowed }
    foreach ($raw in [System.IO.File]::ReadAllLines($Path)) {
        $line = $raw.Trim()
        if ($line.Length -eq 0 -or $line.StartsWith('#')) { continue }
        if ($line -notmatch '^(?<path>crates/[^:]+\.rs):(?<line>\d+):(?<kind>unwrap|expect|panic|todo|unimplemented)$') {
            throw "invalid allowlist entry (want crates/<crate>/src/<file>.rs:<line>:<kind>): $raw"
        }
        Add-Count -Counter $allowed -Key $line
    }
    return $allowed
}

$data = Get-AuditData -RootFull $rootFull
$current = New-Counter
foreach ($hit in $data.Hits) { Add-Count -Counter $current -Key $hit.Key }

if ($Update) {
    $header = @(
        '# Panic/unwrap audit allowlist -- generated by scripts/audit-symbols.ps1 -Update.',
        '# Format: crates/<crate>/src/<file>.rs:<line>:<kind> (kind = unwrap|expect|panic|todo|unimplemented).',
        '# Duplicate lines are meaningful: a line with two occurrences needs two entries.',
        '# Every entry is existing debt. New entries require the owning crate lane to',
        '# replace the construct with an error return, or a review justification that',
        '# names the invariant and links the removing change. See docs/HARDENING.md.',
        ''
    )
    $entries = @($current.Keys | Sort-Object)
    $body = foreach ($key in $entries) {
        for ($i = 0; $i -lt $current[$key]; $i++) { $key }
    }
    [System.IO.File]::WriteAllText($Allowlist, (($header + $body) -join "`n") + "`n")
    Write-Host "wrote $($current.Count) keys / $(($current.Values | Measure-Object -Sum).Sum) occurrences to $Allowlist"
}

$allowed = Read-Allowlist -Path $Allowlist
$new = [System.Collections.Generic.List[string]]::new()
$stale = [System.Collections.Generic.List[string]]::new()
foreach ($key in $current.Keys) {
    $granted = if ($allowed.ContainsKey($key)) { $allowed[$key] } else { 0 }
    if ($current[$key] -gt $granted) { $new.Add($key) }
}
foreach ($key in $allowed.Keys) {
    $present = if ($current.ContainsKey($key)) { $current[$key] } else { 0 }
    if ($allowed[$key] -gt $present) { $stale.Add($key) }
}

$total = ($data.Hits | Measure-Object).Count
Write-Host ''
Write-Host ("panic audit: {0} production occurrences in {1} files; allowlist {2} keys / {3} occurrences" -f `
    $total, (($data.Hits | Select-Object -ExpandProperty File -Unique | Measure-Object).Count), `
    $allowed.Count, (($allowed.Values | Measure-Object -Sum).Sum))

if ($Stats) {
    Write-Host ''
    Write-Host 'per-crate production scan (casts are syntactic: `as` to an integer target; see docs/HARDENING.md)'
    $byCrate = $data.Hits | Group-Object Crate
    $table = foreach ($row in $data.Crates) {
        $g = $byCrate | Where-Object Name -eq $row.Crate
        $get = { param($k) if ($null -eq $g) { 0 } else { ($g.Group | Where-Object Kind -eq $k | Measure-Object).Count } }
        [pscustomobject]@{
            Crate    = $row.Crate
            Files    = $row.Files
            SrcLines = $row.SrcLines
            ProdLines= $row.ProdLines
            unwrap   = & $get 'unwrap'
            expect   = & $get 'expect'
            panic    = & $get 'panic'
            todo     = & $get 'todo'
            unimpl   = & $get 'unimplemented'
            Total    = if ($null -eq $g) { 0 } else { $g.Count }
        }
    }
    $table | Format-Table -AutoSize | Out-String -Width 240 | Write-Host
    Write-Host ''
    Write-Host 'integer `as` casts by target width (syntactic, report only)'
    $data.Crates |
        Select-Object Crate, CastNarrow, Cast32, CastWidth, CastWide |
        Format-Table -AutoSize | Out-String -Width 240 | Write-Host
    Write-Host ("cast totals: narrow(u8/u16/i8/i16)={0} to32(u32/i32)={1} width(usize/isize)={2} wide(u64/u128/i64/i128)={3}" -f `
        $data.Casts['narrow'], $data.Casts['to32'], $data.Casts['width'], $data.Casts['wide'])
}

if ($stale.Count -gt 0) {
    Write-Warning ("{0} allowlist entr(y/ies) no longer occur (stale; prune with -Update):" -f $stale.Count)
    foreach ($key in ($stale | Sort-Object)) { Write-Warning "  stale: $key" }
}

if ($new.Count -gt 0) {
    Write-Host ''
    Write-Host ("FAIL: {0} new occurrence(s) not in the allowlist:" -f $new.Count)
    foreach ($key in ($new | Sort-Object)) {
        $hit = $data.Hits | Where-Object Key -eq $key | Select-Object -First 1
        Write-Host ("  {0}  {1}" -f $key, $hit.Text)
    }
    Write-Host ''
    Write-Host 'Fix the construct (return an error / use a checked fallible API) or,'
    Write-Host 'only with the owning lane and a documented invariant, add it to'
    Write-Host 'scripts/audit-allowlist.txt. Do not delete the check or widen the scan.'
    exit 1
}

Write-Host 'panic audit: OK (no new occurrences)'
exit 0
