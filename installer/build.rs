//! Embeds UAC requireAdministrator manifest + the shared 2026 Binoculars icon into `FindIt-Setup.exe`.

use std::env;
use std::fs;
use std::path::PathBuf;

// Reuse the exact same pure-Rust binoculars icon renderer from crates/app/build.rs.
include!("../crates/app/src/icon_gen_shared.rs");

fn main() {
    println!("cargo:rerun-if-changed=../target/release/FindIt.exe");
    println!("cargo:rerun-if-changed=../target/release/findit_service.exe");
    println!("cargo:rerun-if-changed=../LICENSE");
    println!("cargo:rerun-if-changed=../crates/app/src/icon_gen_shared.rs");

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let res_path = out_dir.join("findit_setup_icon.res");
    fs::write(&res_path, &build_binoculars_res()).expect("write installer icon .res");

    println!("cargo:rustc-link-arg-bins={}", res_path.display());
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTUAC:level='requireAdministrator' uiAccess='false'");
}
