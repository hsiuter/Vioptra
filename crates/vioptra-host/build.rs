fn main() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../android/build");
    for (var, file) in [("VIOPTRA_SERVER", "vioptra-server.jar"), ("VIOPTRA_APP", "vioptra.apk")] {
        let f = dir.join(file);
        println!("cargo:rerun-if-changed={}", f.display());
        assert!(f.exists(), "{file} missing: run `sh android/build.sh` first");
        println!("cargo:rustc-env={var}={}", f.display());
    }
}
