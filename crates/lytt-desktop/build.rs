//! Compiles the app icon and version details into the Windows executable.
//! Cross-compiling from Linux needs `llvm-rc` on PATH.

fn main() {
    println!("cargo:rerun-if-changed=assets/lytt.rc");
    println!("cargo:rerun-if-changed=assets/lytt.ico");
    println!("cargo:rerun-if-changed=assets/lytt-dark.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile(
            "assets/lytt.rc",
            embed_resource::ParamsIncludeDirs(["assets"]),
        )
        .manifest_optional()
        .expect("could not compile assets/lytt.rc (is llvm-rc on PATH?)");
    }
}
