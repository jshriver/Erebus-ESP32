//! Chooses the net that `embed-net` builds put into the binary:
//! `EREBUS_NET=/path/to/quantised.bin cargo build --release`, default `nets/net.nnue`.
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=EREBUS_NET");
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let path = match std::env::var("EREBUS_NET") {
        Ok(p) if !p.is_empty() => {
            let p = PathBuf::from(p);
            if p.is_absolute() { p } else { root.join(p) }
        }
        _ => root.join("nets/net.nnue"),
    };
    println!("cargo:rerun-if-changed={}", path.display());
    println!("cargo:rustc-env=EREBUS_NET_PATH={}", path.display());
}
