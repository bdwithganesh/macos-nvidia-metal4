//! Kernel-safe (`no_std`, allocation-free) C ABI subset of the NVIDIA driver
//! crates, for linking into a macOS kext.
//!
//! Exports:
//!
//! | Header | Implemented | Deferred | Count symbol |
//! |---|---:|---:|---|
//! | `nv_gsp_fw.h` | 3 | 0 | 3 |
//! | `nv_gsp_mem.h` | 30 | 0 | 30 |
//! | `nv_gsp_va.h` | 13 | 14 | 13 |
//! | `nv_gsp_fifo.h` | 25 | 6 | 25 |
//!
//! `docs/PORT-nv-ffi-kext.md` is the per-function table: which crate item each
//! export calls, why each deferred function is deferred, and what the tests
//! compare. The three `*_function_count` exports report the number of symbols
//! this build provides, not the header declaration count (the user-space
//! `nv-ffi` crates report the declaration counts instead).
//!
//! # No allocator
//!
//! Nothing here allocates. The dependencies are built with
//! `default-features = false` (so no `std`), and no exported function reaches
//! an `alloc`-using path:
//!
//! * pure policy/geometry functions are called directly;
//! * functions whose answer is a list write into the caller's array
//!   (`heap_dump`, `placement_order`, `plan_save`, `tail_segment`,
//!   `build_host`, `build_segments`);
//! * opaque handles are static instances, never `Box`es (`static_cell`).
//!   `NV_GSP_MEM_HEAP_CAP` is fixed at 512 by the header, and the driver has
//!   one VRAM heap, one eviction clock, one owner-use table, one GR ring, one
//!   CE ring and one CPU stamp queue.
//!
//! The kext build script (`shims/kext/build-macos.sh`) is unchanged: the
//! archive is still `target/release/libnv_ffi_kext.a`, and the added `rlib`
//! crate type exists only so `cargo test -p nv-ffi-kext` can build a host test
//! harness from this source.
//!
//! # `no_std` and the test harness
//!
//! The library is `#![no_std]` everywhere except `cfg(test)`. The test
//! harness links `std`, which supplies the panic machinery, so the kext
//! `#[panic_handler]` is compiled out under `cfg(test)` (a second
//! `panic_impl` lang item is a hard error).

#![cfg_attr(not(test), no_std)]
// The exports are `extern "C"` and take caller-owned raw pointers by design
// (`nv_common.h` rules 4-5). Each function null-checks what it dereferences and
// documents its contract; making them `unsafe fn` would not change the C ABI
// but would force every host test to wrap the call in `unsafe`.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

pub mod abi;

mod fifo;
mod fw;
mod mem;
mod static_cell;
mod va;

pub use fifo::*;
pub use fw::*;
pub use mem::*;
pub use va::*;

#[cfg(not(test))]
use core::panic::PanicInfo;

/// Refusing allocator.
///
/// `nvgsp-mem`, `nvgsp-va` and `nvgsp-fifo` declare `extern crate alloc` in
/// their `no_std` builds (`docs/PORT-nostd.md`), so rustc requires a
/// `#[global_allocator]` in any artifact that links them. The kext has no
/// allocator, and no exported function in this crate reaches an allocating
/// path; this allocator exists only to satisfy that lang item. Every request
/// returns NULL, which makes an accidental allocation fail loudly (the
/// default alloc-error handler panics, and the kext panic handler below
/// aborts with a message) instead of silently using kernel memory.
///
/// A future kext that does allocate must replace this with an `IOMalloc`-backed
/// allocator; it must not keep this one.
#[cfg(not(test))]
struct RefusingAllocator;

// SAFETY: every method refuses the request; dealloc/realloc are never reached
// with a pointer this allocator returned (it returns none).
#[cfg(not(test))]
unsafe impl core::alloc::GlobalAlloc for RefusingAllocator {
    unsafe fn alloc(&self, _layout: core::alloc::Layout) -> *mut u8 {
        core::ptr::null_mut()
    }

    unsafe fn alloc_zeroed(&self, _layout: core::alloc::Layout) -> *mut u8 {
        core::ptr::null_mut()
    }

    unsafe fn realloc(
        &self,
        _ptr: *mut u8,
        _layout: core::alloc::Layout,
        _new_size: usize,
    ) -> *mut u8 {
        core::ptr::null_mut()
    }

    unsafe fn dealloc(&self, _ptr: *mut u8, _layout: core::alloc::Layout) {}
}

#[cfg(not(test))]
#[global_allocator]
static KEXT_ALLOCATOR: RefusingAllocator = RefusingAllocator;

// Kernel panic, exported by libkmod. Declared so a Rust panic aborts the
// machine with a message instead of silently spinning.
#[cfg(not(test))]
unsafe extern "C" {
    #[link_name = "panic"]
    fn kernel_panic(fmt: *const u8) -> !;
}

#[cfg(not(test))]
#[panic_handler]
fn on_panic(_info: &PanicInfo<'_>) -> ! {
    // SAFETY: NUL-terminated static string; kernel panic is the documented abort.
    unsafe { kernel_panic(b"nv-ffi-kext: rust panic\0".as_ptr()) }
}

// compiler_builtins still leaves a `_rust_eh_personality` reference in the
// staticlib even though the profile is `panic = "abort"`. The kernel has no
// unwinder and this crate never unwinds, so a no-op definition is enough to
// make the kext collection self-contained. It must never be reached; the
// panic handler above is the only panic path.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn rust_eh_personality() {}

// The same staticlib carry-over brings one `__Unwind_Resume` reference. There
// is no unwinder in the kernel, and `panic = "abort"` means no Rust frame is
// ever unwound; a no-op keeps the kernel collection link self-contained. A
// real unwind would be a bug, not a recoverable condition.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn _Unwind_Resume() {}
