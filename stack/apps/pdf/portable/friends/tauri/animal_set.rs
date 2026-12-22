//! Build scripts' part of the animal set on phones: `OUT_DIR/animals.rs`, the manifest and every SVG by their paths
//! in the set, which `src/phone/animals.rs` writes beside Friends' files at run time (an Android app's resources are no
//! files the core can read). Shared by this plugin's build.rs and the JNI library's
//! (`core-rs/crates/szfriends-android`), which compile the same `phone/` files.

use std::path::{Path, PathBuf};

/// Writes `OUT_DIR/animals.rs` from the set at `set`; empty off phones.
pub fn write(set: &Path) {
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let target = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let mut files = vec!["manifest.json".to_owned()];
    if target == "android" || target == "ios" {
        println!("cargo:rerun-if-changed={}", set.display());
        let mut svgs: Vec<String> = std::fs::read_dir(set.join("svg"))
            .expect("the animal set")
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|name| name.ends_with(".svg"))
            .map(|name| format!("svg/{name}"))
            .collect();
        svgs.sort();
        files.extend(svgs);
    } else {
        files.clear();
    }
    let entries: String = files
        .iter()
        .map(|name| format!("    ({name:?}, include_bytes!({:?})),\n", set.join(name).display().to_string()))
        .collect();
    let source = format!("pub static FILES: &[(&str, &[u8])] = &[\n{entries}];\n");
    std::fs::write(out.join("animals.rs"), source).expect("animals.rs");
}
