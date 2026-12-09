//! The fingerprint of this crate's sources, which the stored resolver state is keyed
//! by: what a resolver binds is a function of them, so state written by another
//! build is a miss and no change has to remember to say so. The facts layer's own
//! fingerprint (the sources below this crate and the lock file) is read from it.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

fn mix(state: &mut u64, bytes: &[u8]) {
    for byte in bytes {
        *state ^= u64::from(*byte);
        *state = state.wrapping_mul(FNV_PRIME);
    }
}

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(read) = fs::read_dir(dir) else {
        return;
    };
    for entry in read.flatten() {
        let path = entry.path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs" || e == "txt") {
            out.push(path);
        }
    }
}

fn main() {
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("a manifest dir"));
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("an out dir"));
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src");
    let mut files = Vec::new();
    sources(&root.join("src"), &mut files);
    files.sort();
    let mut state = FNV_OFFSET;
    for path in &files {
        let name = path.strip_prefix(&root).unwrap_or(path);
        mix(
            &mut state,
            name.to_string_lossy().replace('\\', "/").as_bytes(),
        );
        mix(&mut state, &fs::read(path).unwrap_or_default());
    }
    fs::write(
        out.join("resolve_fingerprint.in"),
        format!("{state:#018x}_u64"),
    )
    .expect("write the resolve fingerprint");
}
