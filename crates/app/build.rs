//! Embeds our crisp multi-resolution 2026 Binoculars Win32 `.res` icon directly
//! into `FindIt.exe` (zero external crates, zero `rc.exe` dependency).

use std::env;
use std::fs;
use std::path::PathBuf;

include!("src/icon_gen_shared.rs");

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/icon_gen_shared.rs");
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let res_path = out_dir.join("findit_icon.res");
    fs::write(&res_path, &build_binoculars_res()).expect("write findit_icon.res");
    println!("cargo:rustc-link-arg-bins={}", res_path.display());
}
