//! Compresses the translations (1.1 MB of text → 0.3 MB in the exe); `i18n.rs` unpacks the chosen language.

use std::io::Write;

fn main() {
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/lang");
    for e in std::fs::read_dir("assets/lang").unwrap().flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "txt") {
            println!("cargo:rerun-if-changed={}", p.display());
            let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
            z.write_all(&std::fs::read(&p).unwrap()).unwrap();
            std::fs::write(out.join(p.file_name().unwrap()).with_extension("z"), z.finish().unwrap()).unwrap();
        }
    }
}
