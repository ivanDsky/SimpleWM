//! Embeds the Windows icon and manifest (common controls v6, per-monitor DPI
//! awareness). Cross-checking for Windows on another OS usually has no
//! resource compiler; that build simply goes without the resources.

fn main() {
    println!("cargo:rerun-if-changed=packaging/windows");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let result = embed_resource::compile("packaging/windows/simplewm.rc", embed_resource::NONE);
    if cfg!(windows) {
        result.manifest_required().expect("embed packaging/windows/simplewm.rc");
    }
}
