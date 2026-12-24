//! The tray icon that stands for the window while a model is kept running with the window
//! closed. It exists only then.

use super::state::AppState;
use super::{act, show};
use rune::{AppHandle, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec};
use std::sync::Mutex;

const ICON: u32 = 32;
/// ember's colour, as the icon's red, green and blue.
const COLOUR: [u8; 3] = [0xe7, 0x66, 0x24];

pub struct TraySlot(Mutex<Option<Tray>>);

/// A filled circle with a soft edge.
fn icon() -> TrayIcon {
    // each pixel's opacity is how many of its 16 sample points lie in the circle
    let across = i32::try_from(ICON * 4).unwrap_or(0);
    let inside = |x: i32, y: i32| (2 * x + 1 - across).pow(2) + (2 * y + 1 - across).pow(2) <= across.pow(2);
    let mut pixels = Vec::with_capacity((ICON * ICON * 4) as usize);
    for y in (0..across).step_by(4) {
        for x in (0..across).step_by(4) {
            let hits = (0..16).filter(|i| inside(x + i % 4, y + i / 4)).count();
            let opacity = u8::try_from(hits * 255 / 16).unwrap_or(u8::MAX);
            pixels.extend_from_slice(&[COLOUR[0], COLOUR[1], COLOUR[2], opacity]);
        }
    }
    TrayIcon::rgba(ICON, ICON, pixels)
}

impl TraySlot {
    pub const fn new() -> TraySlot {
        TraySlot(Mutex::new(None))
    }

    /// Shows the icon for `model`. Fails where the desktop has no tray.
    pub fn put(&self, app: AppHandle<AppState>, model: &str) -> Result<(), String> {
        let spec = TraySpec::new(super::INSTANCE, "ember", icon())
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
