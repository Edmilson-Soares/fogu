//! Puts the files that `fogu build` links into one compressed file, which `src/driver/prebuilt.rs` reads.
//! usage: std-pack <out> <target>/<name>=<file>…
//!
//! Each entry has three lengths (name, content, compressed content; 64 bits, little endian), the name
//! and the compressed content.

mod archive;

use std::{env, fs, process::exit};

fn main() {
    if let Err(e) = run() {
        eprintln!("std-pack: {e}");
        exit(1);
    }
}

fn run() -> Result<(), String> {
    let mut args = env::args().skip(1);
    let out = args.next().ok_or("usage: std-pack <out> <target>/<name>=<file>…")?;
    let mut pack = Vec::new();
    for arg in args {
        let (name, path) = arg.split_once('=').ok_or(format!("`{arg}` has no `=`"))?;
        let mut content = fs::read(path).map_err(|e| format!("{path}: {e}"))?;
        // WebAssembly stays as it is, since `link` takes no library of Rust there, and Mach-O (archive.rs)
        let wasm = name.starts_with("wasm32-");
        let quiet = if wasm { None } else { archive::keep_exports(&mut content).map_err(|e| format!("{path}: {e}"))? };
        if quiet.is_none() && !wasm && name.contains("/libfogu_std") && !name.contains("-apple-") {
            return Err(format!("{path}: no object has the functions `fogu_*`, and its other names would be seen by the programs"));
        }
        let compressed = compress(&content)?;
        for length in [name.len(), content.len(), compressed.len()] {
            pack.extend((length as u64).to_le_bytes());
        }
        pack.extend(name.as_bytes());
        pack.extend(&compressed);
        println!("{name}: {} KiB, {} KiB compressed, {} other symbol(s)", content.len() / 1024, compressed.len() / 1024, quiet.unwrap_or(0));
    }
    // without changes, the compiler is not built again
    if fs::read(&out).is_ok_and(|old| old == pack) {
        return Ok(());
    }
    fs::write(&out, pack).map_err(|e| format!("{out}: {e}"))
}

fn compress(content: &[u8]) -> Result<Vec<u8>, String> {
    unsafe {
        let mut out = vec![0u8; zstd_sys::ZSTD_compressBound(content.len())];
        let n = zstd_sys::ZSTD_compress(out.as_mut_ptr().cast(), out.len(), content.as_ptr().cast(), content.len(), 19);
        if zstd_sys::ZSTD_isError(n) != 0 {
            return Err("zstd could not compress".into());
        }
        out.truncate(n);
        Ok(out)
    }
}
