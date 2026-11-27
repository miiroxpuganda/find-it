fn main() {
    println!("cargo:rerun-if-changed=../target/release/FindIt.exe");
    println!("cargo:rerun-if-changed=../target/release/findit_service.exe");
    println!("cargo:rerun-if-changed=../LICENSE");

    // Embed UAC requireAdministrator manifest directly via MSVC linker (no mt.exe merge conflict).
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTUAC:level='requireAdministrator' uiAccess='false'");
}
