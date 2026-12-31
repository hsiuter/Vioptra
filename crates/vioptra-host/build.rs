fn main() {
    let jar = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../android/build/vioptra-server.jar");
    println!("cargo:rerun-if-changed={}", jar.display());
    assert!(jar.exists(), "phone program missing: run `sh android/build.sh` first");
    println!("cargo:rustc-env=VIOPTRA_SERVER={}", jar.display());
}
