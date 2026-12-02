//! Sets `cfg(librespot_engine)` when the optional librespot engine is compiled in:
//! only on Linux and only with `--features librespot`. Code can then use one cfg
//! instead of repeating `all(target_os = "linux", feature = "librespot")`.

fn main() {
    println!("cargo::rustc-check-cfg=cfg(librespot_engine)");
    let linux = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux");
    if linux && std::env::var_os("CARGO_FEATURE_LIBRESPOT").is_some() {
        println!("cargo::rustc-cfg=librespot_engine");
    }
}
