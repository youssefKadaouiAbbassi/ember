//! Puts the logo, the version and the manifest into `ember.exe`. The manifest keeps a double-click
//! from opening a console window.

use rune_update::win_install::resources::{Resources, embed};
use std::path::Path;

fn main() -> Result<(), String> {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return Ok(());
    }
    let (logo, manifest) = (Path::new("assets/logo.ico"), Path::new("assets/ember.manifest"));
    embed(&Resources::new(logo, manifest, "ember.exe", env!("CARGO_PKG_VERSION")).names("ember", "ember", "ember"))
}
