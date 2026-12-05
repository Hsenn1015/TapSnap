fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        for input in [
            "TapSnap.rc",
            "../TapSnap.Windows/TapSnap.ico",
            "../TapSnap.Windows/app.manifest",
        ] {
            println!("cargo:rerun-if-changed={input}");
        }
        embed_resource::compile("TapSnap.rc", embed_resource::NONE)
            .manifest_required()
            .unwrap();
    }
}
