//! Embeds the app icon in the Windows executable, as resource 1.

fn main() {
    println!("cargo::rerun-if-changed=../../brand/icon/kagi.ico");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && let Err(error) = embed_icon()
    {
        panic!("could not embed the app icon: {error}");
    }
}

#[cfg(windows)]
fn embed_icon() -> Result<(), Box<dyn std::error::Error>> {
    use std::{env, path::Path};
    /*
     * Written with an absolute path: rc.exe and windres resolve a relative
     * one from different folders.
     */
    let icon = Path::new(&env::var("CARGO_MANIFEST_DIR")?).join("../../brand/icon/kagi.ico");
    let rc = Path::new(&env::var("OUT_DIR")?).join("kagi.rc");
    let icon = icon.display().to_string().replace('\\', "\\\\");
    std::fs::write(&rc, format!("1 ICON \"{icon}\"\n"))?;
    embed_resource::compile(&rc, embed_resource::NONE).manifest_optional()?;
    Ok(())
}
