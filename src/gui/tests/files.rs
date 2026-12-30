//! The real core against a temporary ember folder.

use super::*;

#[test]
fn add_keeps_a_path_with_spaces_and_accents() {
    let home = TempHome::new("add");
    let file = home.model("Zoé dir", "My Model.gguf");
    assert_eq!(RealCore.add(&file).unwrap(), "My Model");
    let snap = RealCore.snapshot().unwrap();
    assert_eq!(snap.models.len(), 1);
    assert!(snap.models[0].file.ends_with("My Model.gguf") && snap.models[0].file.contains("Zoé dir"));
    assert!(!snap.models[0].missing && snap.models[0].measured_tps.is_none() && snap.running.is_none());
}

#[test]
fn snapshot_marks_a_deleted_file_missing_and_remove_still_works() {
    let home = TempHome::new("missing");
    let file = home.model("models", "Gone.gguf");
    RealCore.add(&file).unwrap();
    std::fs::remove_file(&file).unwrap();
    assert!(RealCore.snapshot().unwrap().models[0].missing);
    RealCore.remove("Gone", false).unwrap();
    assert_eq!(RealCore.snapshot().unwrap().models, []);
    assert!(RealCore.remove("Gone", false).is_err());
}

#[test]
fn companions_found_next_to_the_model_can_be_turned_off_and_on_again() {
    let home = TempHome::new("companions");
    let file = home.model("models", "Muse-Glimmer-Q4.gguf");
    home.model("models", "mmproj-Muse-Glimmer-F16.gguf");
    home.model("models", "dflash-Muse-Glimmer-Q4_0.gguf");
    RealCore.add(&file).unwrap();
    let first = RealCore.snapshot().unwrap().models.remove(0);
    assert_eq!(first.images.as_deref(), Some("mmproj-Muse-Glimmer-F16.gguf"));
    assert_eq!(first.drafter.as_deref(), Some("dflash-Muse-Glimmer-Q4_0.gguf"));

    RealCore.choose("Muse-Glimmer-Q4", Own::Images(Some(false))).unwrap();
    RealCore.choose("Muse-Glimmer-Q4", Own::Drafter(Some(false))).unwrap();
    let off = RealCore.snapshot().unwrap().models.remove(0);
    assert_eq!((off.images, off.drafter), (None, None));
    assert_eq!(off.found_drafter.as_deref(), Some("dflash-Muse-Glimmer-Q4_0.gguf"));

    assert_eq!((off.ctx, off.auto_ctx, off.max_ctx), (None, None, Some(8192)));
    RealCore.choose("Muse-Glimmer-Q4", Own::Context(Some(4096))).unwrap();
    assert_eq!(RealCore.snapshot().unwrap().models[0].ctx, Some(4096));

    RealCore.choose("Muse-Glimmer-Q4", Own::Images(Some(true))).unwrap();
    RealCore.choose("Muse-Glimmer-Q4", Own::Drafter(None)).unwrap();
    let on = RealCore.snapshot().unwrap().models.remove(0);
    assert_eq!(on.images.as_deref(), Some("mmproj-Muse-Glimmer-F16.gguf"));
    assert_eq!(on.drafter.as_deref(), Some("dflash-Muse-Glimmer-Q4_0.gguf"));
}

#[test]
fn a_file_that_is_not_a_model_is_refused_with_a_reason() {
    let home = TempHome::new("refuse");
    let projector = home.model("models", "mmproj-Thing-F16.gguf");
    assert!(RealCore.add(&projector).unwrap_err().to_string().contains("image projector"));
    let junk = home.0.join("notes.gguf");
    std::fs::write(&junk, b"not a model").unwrap();
    assert!(RealCore.add(&junk).is_err());
    assert_eq!(RealCore.snapshot().unwrap().models, []);
}
