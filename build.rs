// Embeds every .png/.wav in assets/ with include_bytes!, so missing files never break the build.
use std::{env, fs, path::Path};
fn main() {
    println!("cargo:rerun-if-changed=assets");
    let mut out = String::from("static ASSETS: &[(&str, &[u8])] = &[\n");
    if let Ok(dir) = fs::read_dir("assets") {
        for p in dir.flatten().map(|e| e.path()) {
            if matches!(p.extension().and_then(|e| e.to_str()), Some("png" | "wav")) {
                let full = fs::canonicalize(&p).unwrap();
                let name = p.file_name().unwrap().to_string_lossy();
                out += &format!("({:?}, include_bytes!({:?})),\n", name, full);
            }
        }
    }
    out += "];\n";
    fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join("assets.rs"), out).unwrap();
}
