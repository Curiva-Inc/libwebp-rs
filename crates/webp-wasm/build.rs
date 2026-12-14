// Gives the wasm module a 5 MiB stack, the size upstream's webp_js build asks Emscripten for (-sSTACK_SIZE=5MB,
// see CMakeLists.txt: the Emscripten default became 64 KiB in 3.1.27, https://crbug.com/webp/614).
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        println!("cargo:rustc-link-arg-cdylib=-zstack-size=5242880");
    }
}
