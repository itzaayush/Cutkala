fn main() {
    println!("cargo:rerun-if-env-changed=CUTKALA_CONTROL_TOKEN");
    println!("cargo:rustc-env=FILMCRAFT_BUILT_VERSION={}", env!("CARGO_PKG_VERSION"));
}