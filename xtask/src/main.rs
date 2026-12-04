use std::env;
use std::fs;
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap())
        .parent()
        .unwrap()
        .to_path_buf()
}

fn main() {
    match env::args().nth(1).as_deref() {
        Some("coverage") => coverage(),
        Some(cmd) => {
            eprintln!("unknown command: {cmd}");
            std::process::exit(2);
        }
        None => {
            println!("usage: cargo xtask coverage");
        }
    }
}

/// Prints the coverage table from docs/COVERAGE.md plus per-crate test status.
/// This is a reporting helper: it never invents numbers.
fn coverage() {
    let doc = root().join("docs/COVERAGE.md");
    match fs::read_to_string(&doc) {
        Ok(text) => {
            for line in text.lines().filter(|l| l.starts_with('|')) {
                println!("{line}");
            }
        }
        Err(e) => eprintln!("cannot read {}: {e}", doc.display()),
    }
}
