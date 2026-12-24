//! Erlang resolves the `enif_*` symbols when it loads the library, which the
//! macOS linker refuses to leave undefined unless told to.

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg=-undefined");
        println!("cargo:rustc-link-arg=dynamic_lookup");
    }
}
