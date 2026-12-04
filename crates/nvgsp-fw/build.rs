//! Selects the AD10x Booter Unload image at build time.
//!
//! NVIDIA firmware is never part of this repository. Set
//! `NVGSP_BOOTER_UNLOAD` to your own copy of
//! `linux-firmware/nvidia/ad103/gsp/booter_unload-570.144.bin` to embed it;
//! otherwise `UNLOAD_AD10X` is empty and every consumer fails closed.

use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=NVGSP_BOOTER_UNLOAD");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR")).join("unload_blob.rs");
    let body = match env::var("NVGSP_BOOTER_UNLOAD") {
        Ok(path) if !path.is_empty() => {
            let path = fs::canonicalize(&path)
                .unwrap_or_else(|e| panic!("NVGSP_BOOTER_UNLOAD={path}: {e}"));
            println!("cargo:rerun-if-changed={}", path.display());
            format!(
                "pub static UNLOAD_AD10X: &[u8] = include_bytes!({:?});\n",
                path.display().to_string()
            )
        }
        _ => "pub static UNLOAD_AD10X: &[u8] = &[];\n".to_string(),
    };
    fs::write(out, body).expect("write unload_blob.rs");
}
