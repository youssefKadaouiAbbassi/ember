//! The questions the window asks.

use crate::gui::act;
use crate::gui::state::{AppState, Dialog as Question};
use rune::{El, Tx, row};
use rune_kit::{Button, ButtonVariant, ControlSize, Dialog, Kit};

/// One question with its answers, the main one last (on the right).
fn ask(key: &str, title: String, description: String, answers: Vec<El>, k: &Kit, layer: &mut Vec<El>) {
    Dialog::new(key, title)
        .description(description)
        .width(460.0)
        .fit()
        .open(true)
        .on_close(AppState::dismiss_dialog)
        .child(row().w_full().padding(16.0).gap(8.0).justify_end().children(answers))
        .build(k, layer);
}

fn answer(label: &str, variant: ButtonVariant) -> Button {
    Button::new(label).variant(variant).control_size(ControlSize::Large)
}

fn cancel(label: &str, key: &str, k: &Kit) -> El {
    answer(label, ButtonVariant::Ghost).on_press(AppState::dismiss_dialog).build(k).key(key)
}

pub fn build(s: &AppState, k: &Kit, layer: &mut Vec<El>) {
    let Some(question) = &s.dialog else { return };
    match question {
        Question::Switch { from, to } => {
            let ok = answer("Stop and start", ButtonVariant::Submit)
                .on_press(AppState::confirm_switch)
                .build(k)
                .key("dialog:switch:ok");
            let answers = vec![cancel("Cancel", "dialog:switch:cancel", k), ok];
            let title = format!("Stop {from} and start {to}?");
            ask("dialog:switch", title, "Only one model runs at a time.".into(), answers, k, layer);
        }
        Question::CloseWhileRunning => close_running(s, k, layer),
        Question::CloseWhileDownloading => {
            let quit = answer("Quit", ButtonVariant::Submit)
                .on_press(|s: &mut AppState, tx: &mut Tx| {
                    let next = s.quit_download();
                    act(s, next, tx);
                })
                .build(k)
                .key("dialog:download:quit");
            let answers = vec![cancel("Stay", "dialog:download:stay", k), quit];
            let line = "What arrived is kept: the download resumes next time.".into();
            ask("dialog:download", "A download is running".into(), line, answers, k, layer);
        }
        Question::Remove { model } => {
            let delete = answer("Delete the files", ButtonVariant::Danger)
                .on_press(|s: &mut AppState| s.confirm_remove(true))
                .build(k)
                .key("dialog:remove:delete");
            let keep = answer("Keep the files", ButtonVariant::Submit)
                .on_press(|s: &mut AppState| s.confirm_remove(false))
                .build(k)
                .key("dialog:remove:keep");
            let answers = vec![cancel("Cancel", "dialog:remove:cancel", k), delete, keep];
            let line = "ember downloaded its files. They can stay on the disk or be deleted with it.".into();
            ask("dialog:remove", format!("Remove {model}?"), line, answers, k, layer);
        }
    }
}

fn close_running(s: &AppState, k: &Kit, layer: &mut Vec<El>) {
    let choice = |label: &str, variant, keep: bool, key: &str| {
        answer(label, variant)
            .on_press(move |s: &mut AppState, tx: &mut Tx| {
                let next = s.close_choice(keep);
                act(s, next, tx);
            })
            .build(k)
            .key(key)
    };
    let answers = vec![
        choice("Keep it running", ButtonVariant::Ghost, true, "dialog:close:keep"),
        choice("Stop the model and quit", ButtonVariant::Submit, false, "dialog:close:stop"),
    ];
    let mut line = "Stopping it frees the GPU memory. Kept running, ember stays in the tray.".to_string();
    if s.is_downloading() {
        line.push_str(" Quitting also stops the download, which resumes next time.");
    }
    ask("dialog:close", "A model is running".into(), line, answers, k, layer);
}
