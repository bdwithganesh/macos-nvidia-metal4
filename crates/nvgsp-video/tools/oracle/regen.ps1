# Regenerates tests/data/oracle.golden from the shipped C sources.
#
#   pwsh -File crates/nvgsp-video/tools/oracle/regen.ps1
#   pwsh -File crates/nvgsp-video/tools/oracle/regen.ps1 -Src D:\src -Vectors D:\tests
param(
    [string]$Src = "C:\hw\src\drivers\nvidia-metal-drivers-macos",
    [string]$Vectors = "C:\hw\src\tests"
)

$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$crate = (Resolve-Path (Join-Path $here "..\..")).Path
$work = Join-Path $env:TEMP "nvgsp-video-oracle"
$vec = Join-Path $work "vectors"

New-Item -ItemType Directory -Force -Path $work, $vec | Out-Null
Copy-Item (Join-Path $Src "nvdec\*") $work -Force
Copy-Item (Join-Path $Src "nvenc\*") $work -Force
Copy-Item (Join-Path $here "oracle.c") $work -Force

$h264 = Join-Path $Vectors "nvdec_h264\vectors"
$hevc = Join-Path $Vectors "nvdec_hevc\vectors"
Copy-Item (Join-Path $h264 "base_ip.h264"), (Join-Path $h264 "main_b.h264"),
          (Join-Path $h264 "high_cqm.h264"), (Join-Path $h264 "mbaff_tff.h264") $vec -Force
Copy-Item (Join-Path $hevc "hevc_ip.h265"), (Join-Path $hevc "hevc_b.h265"),
          (Join-Path $hevc "main_b_scaling.h265") $vec -Force

Push-Location $work
try {
    clang -std=c99 -O1 -w -o oracle.exe oracle.c h264_parse.c hevc_parse.c `
          nvdec_h264.c nvdec_hevc.c nvenc_h264.c
    if ($LASTEXITCODE -ne 0) { throw "oracle build failed" }
    $lines = & .\oracle.exe vectors
    if ($LASTEXITCODE -ne 0) { throw "oracle run failed" }
    $target = Join-Path $crate "tests\data\oracle.golden"
    [IO.File]::WriteAllText($target, (($lines -join "`n") + "`n"), [Text.Encoding]::ASCII)
    Write-Host "wrote $target ($($lines.Count) lines)"

    clang -target x86_64-apple-darwin -ffreestanding -std=c99 -fsyntax-only `
          -I . (Join-Path $here "lp64_layout.c")
    if ($LASTEXITCODE -ne 0) { throw "LP64 layout assertions failed" }
    Write-Host "LP64 layout assertions pass"
} finally {
    Pop-Location
}
