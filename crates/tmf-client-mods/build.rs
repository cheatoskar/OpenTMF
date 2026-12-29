//! Program icon shown by Explorer and the taskbar.

fn main() {
    println!("cargo:rerun-if-changed=../tmf-client/opentmf.rc");
    println!("cargo:rerun-if-changed=../../assets/brand/opentmf.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("../tmf-client/opentmf.rc", embed_resource::NONE).manifest_optional().expect("icon resource");
    }
}
