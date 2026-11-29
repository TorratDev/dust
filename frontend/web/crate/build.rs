fn main() {
    // Another crate in the same build (such as dust-agent) can enable dust-core features this
    // crate doesn't: `log` makes the constructors take loggers.
    println!("cargo::rustc-check-cfg=cfg(core_log)");
    if std::env::var_os("DEP_DUST_CORE_LOG").is_some() {
        println!("cargo::rustc-cfg=core_log");
    }
}
