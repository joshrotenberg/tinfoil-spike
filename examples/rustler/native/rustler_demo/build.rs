fn main() {
    println!("cargo:rerun-if-env-changed=TINFOIL_FIXTURE_LIBS");
    let dir = std::env::var("TINFOIL_FIXTURE_LIBS").expect("build using ./build.sh");
    println!("cargo:rustc-link-search=native={dir}");
    println!("cargo:rustc-link-lib=dylib=tinfoil_bridge");
    println!("cargo:rustc-link-arg=-Wl,-headerpad_max_install_names");
}
