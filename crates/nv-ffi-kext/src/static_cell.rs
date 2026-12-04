//! Fixed storage for the opaque handles the C ABI returns.
//!
//! A kext has no `Box`, so `nv_gsp_mem_heap_create` and friends cannot hand
//! out heap-allocated objects. Every handle in this build is the address of
//! one of the statics below. The C header makes that the intended shape for
//! the memory state (`nv_gsp_mem.h`: "This ABI fixes CAP at
//! NV_GSP_MEM_HEAP_CAP; the wrapper instantiates that one value"), and the
//! driver has exactly one VRAM heap, one use clock, one owner-use table, one
//! GR ring, one CE ring and one CPU stamp queue.
//!
//! # Contract
//!
//! * `create` (re)initialises the instance and makes it live. A second
//!   `create` on the same instance resets it.
//! * `destroy` clears the live flag. Calls on a dead handle return
//!   `NV_ERR_STATE`; the address stays reserved, so a stale pointer can never
//!   alias a different object.
//! * The kext serialises calls under the same lock it used for the C++
//!   `memAllocLocked` / `submitRing` paths. The `&mut T` borrow returned to a
//!   caller never outlives that one call (`with`/`with_mut` take a closure),
//!   so no two `&mut` exist at the same time.

use core::cell::UnsafeCell;
use core::mem::{MaybeUninit, size_of};
use core::sync::atomic::{AtomicBool, Ordering};

/// One static-instance handle slot.
pub(crate) struct StaticCell<T> {
    value: UnsafeCell<MaybeUninit<T>>,
    live: AtomicBool,
}

// SAFETY: see the module contract. Access is serialised by the caller's lock,
// and the `&mut` borrow is confined to the `with_mut` closure.
unsafe impl<T> Sync for StaticCell<T> {}

impl<T> StaticCell<T> {
    pub(crate) const fn new() -> Self {
        Self {
            value: UnsafeCell::new(MaybeUninit::uninit()),
            live: AtomicBool::new(false),
        }
    }

    /// (Re)initialise with `value` and mark the slot live.
    ///
    /// The caller must not hold a borrow from a previous `with*` call.
    pub(crate) fn create(&self, value: T) {
        // SAFETY: no borrow is live (module contract), and `write` initialises
        // the whole slot.
        unsafe {
            (*self.value.get()).write(value);
        }
        self.live.store(true, Ordering::Release);
    }

    /// (Re)initialise with all-zero bytes and mark the slot live.
    ///
    /// Only for `T` whose empty state is the all-zero bit pattern; the
    /// constructors below document the invariant and the tests compare the
    /// zeroed state with the crate's `new()`.
    pub(crate) fn create_zeroed(&self) {
        // SAFETY: no borrow is live; every field of the target types is an
        // integer, an array of integers or a struct of integers, so zero is a
        // valid value.
        unsafe {
            core::ptr::write_bytes(
                (*self.value.get()).as_mut_ptr().cast::<u8>(),
                0,
                size_of::<T>(),
            );
        }
        self.live.store(true, Ordering::Release);
    }

    /// Borrow the value for one call, or `None` when the handle is dead.
    pub(crate) fn with<R>(&self, f: impl FnOnce(&T) -> R) -> Option<R> {
        if !self.live.load(Ordering::Acquire) {
            return None;
        }
        // SAFETY: live, and the borrow does not escape `f`.
        Some(f(unsafe { (*self.value.get()).assume_init_ref() }))
    }

    /// Mutably borrow the value for one call, or `None` when the handle is dead.
    pub(crate) fn with_mut<R>(&self, f: impl FnOnce(&mut T) -> R) -> Option<R> {
        if !self.live.load(Ordering::Acquire) {
            return None;
        }
        // SAFETY: live, and the borrow does not escape `f`.
        Some(f(unsafe { (*self.value.get()).assume_init_mut() }))
    }

    /// Mark the slot dead. Idempotent.
    pub(crate) fn destroy(&self) {
        self.live.store(false, Ordering::Release);
    }

    /// Address used as the C handle.
    pub(crate) fn handle(&self) -> *mut core::ffi::c_void {
        self as *const Self as *mut core::ffi::c_void
    }

    /// `true` when `handle` is this slot's address.
    pub(crate) fn is_handle(&self, handle: *const core::ffi::c_void) -> bool {
        !handle.is_null() && core::ptr::eq(self.handle().cast_const(), handle)
    }
}
