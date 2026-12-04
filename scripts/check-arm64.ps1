# Cross-check every crate for aarch64-apple-darwin (Apple Silicon).
# This proves the code is arch-neutral; it does NOT run the tests on arm64.
# nv-ffi-kext is excluded: a no_std staticlib with its own panic handler cannot be
# cargo-checked alongside std for this target; its kernel link is checked on
# x86_64 macOS instead (shims/kext/build-macos.sh).
$ErrorActionPreference = 'Stop'
$target = 'aarch64-apple-darwin'
rustup target add $target | Out-Null
Write-Host "== cargo check --workspace (excluding nv-ffi-kext) for $target"
cargo check --workspace --exclude nv-ffi-kext --target $target
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
Write-Host "== no-default-features check for the no_std crates"
foreach ($c in 'nvgsp-mem', 'nvgsp-va', 'nvgsp-fifo') {
    cargo check -p $c --no-default-features --target $target
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}
Write-Host "arm64 cross-check OK (tests were not executed; no Apple Silicon runner here)"
