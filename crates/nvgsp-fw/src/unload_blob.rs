//! The 570.144 AD10x Booter Unload image, supplied by the user at build time.
//!
//! No NVIDIA firmware ships with this crate. `build.rs` embeds the file named
//! by `NVGSP_BOOTER_UNLOAD` (your own `linux-firmware` copy,
//! sha256 `975b85a14ded8e430d30f000c3c1afdd55c15dee04f35ff9dfd876acd7e67186`);
//! without it [`UNLOAD_AD10X`] is empty and parsing it fails closed.

include!(concat!(env!("OUT_DIR"), "/unload_blob.rs"));

/// `true` when a Booter Unload image was supplied at build time.
#[must_use]
pub fn unload_blob_available() -> bool {
    !UNLOAD_AD10X.is_empty()
}
