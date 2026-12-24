//! Embeds the Windows manifest that keeps a double-click from opening a console window.

use std::io::Write;

fn main() -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    writeln!(out, "cargo:rerun-if-changed=build.rs")?;
    writeln!(out, "cargo:rerun-if-changed=assets/ember.manifest")?;
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let dir = std::env::var("CARGO_MANIFEST_DIR").map_err(std::io::Error::other)?;
        writeln!(out, "cargo:rustc-link-arg-bins=/MANIFEST:EMBED")?;
        writeln!(out, "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{dir}/assets/ember.manifest")?;
    }
    Ok(())
}
