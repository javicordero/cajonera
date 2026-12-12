fn main() {
    // Rune's debug layout can exceed the 1 MiB default Windows main stack.
    // Reserve address space only; stack pages are committed on demand.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let flag = if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
            "/STACK:16777216"
        } else {
            "-Wl,--stack,16777216"
        };
        println!("cargo:rustc-link-arg-bin=cajonera={flag}");
    }
}
