//! The tray icon that stands for the window while a model is kept running with the window
//! closed. It exists only then.

use super::state::AppState;
use super::{act, show};
use rune::{AppHandle, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec};
use std::sync::Mutex;

const LOGO: &[u8] = include_bytes!("../../assets/logo-64.png");

pub struct TraySlot(Mutex<Option<Tray>>);

impl TraySlot {
    pub const fn new() -> TraySlot {
        TraySlot(Mutex::new(None))
    }

    /// Shows the icon for `model`. Fails where the desktop has no tray.
    pub fn put(&self, app: AppHandle<AppState>, model: &str) -> Result<(), String> {
        let icon = TrayIcon::from_png(LOGO).map_err(|why| why.to_string())?;
        let spec = TraySpec::new(super::INSTANCE, "ember", icon)
            .tooltip(format!("ember: {model} is running"))
            .menu(vec![TrayItem::action("show", "Show ember"), TrayItem::action("quit", "Stop the model and quit")]);
        let tray = Tray::new(spec, move |event| match event {
            TrayEvent::Activate { token: _ } => show(&app),
            TrayEvent::Menu(id) => match id.as_str() {
                "show" => show(&app),
                "quit" => app.update(|s, tx| {
                    let next = s.tray_stop();
                    act(s, next, tx);
                }),
                _ => {}
            },
            // the enum is open upstream; the other events (menu opened, theme, drops) need nothing
            _ => {}
        })
        .map_err(|why| why.to_string())?;
        *self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(tray);
        Ok(())
    }

    pub fn clear(&self) {
        drop(self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take());
    }
}
