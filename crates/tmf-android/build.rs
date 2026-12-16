//! Empty crate everywhere but Android (see Cargo.toml): the client's main.rs starts with
//! `#![cfg(not(tmf_android_stub))]`.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rustc-check-cfg=cfg(tmf_android_stub)");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("android") {
        println!("cargo::rustc-cfg=tmf_android_stub");
    }
}
