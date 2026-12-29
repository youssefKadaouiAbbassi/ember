//! What the setup window draws.

use super::group::{muted, panel, setting};
use super::look;
use crate::gui::setup::{Phase, Setup, press_install};
use rune::{Align, Color, El, Icon, TextStyle, col, el, icon, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Progress, Switch};

/// The two shapes of `assets/logo.svg`, each in one colour.
pub static FLAME: Icon = Icon {
    name: "ember-flame",
    view: 64.0,
    body: r#"<g transform="translate(32 32) scale(1.2) translate(-32 -30)"><path d="M33 9C34 19 46 23 46 37A14 14 0 0 1 18 37C18 30 21.5 25.5 25 22C25.5 27 27.5 29.5 30.5 30.5C28.5 23 30 14.5 33 9Z" fill="currentColor"/></g>"#,
};
static DROP: Icon = Icon {
    name: "ember-drop",
    view: 64.0,
    body: r#"<g transform="translate(32 32) scale(1.2) translate(-32 -30)"><path d="M32 32C33.2 36 37 38 37 42.5A5 5 0 0 1 27 42.5C27 39 30 37 32 32Z" fill="currentColor"/></g>"#,
};

fn logo() -> El {
    let coal = Color::srgb(0x0018_181b);
    let shape = |shape: &'static Icon, ink| {
        el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).child(icon(shape, 64.0).color(ink))
    };
    el().size(64.0, 64.0)
        .radius(14.0)
        .fill(coal)
        .a11y_hidden()
        .child(shape(&FLAME, Color::srgb(0x00f0_803c)))
        .child(shape(&DROP, coal))
}

pub fn root(s: &Setup, k: &Kit) -> El {
    let name = text(concat!("ember ", env!("CARGO_PKG_VERSION")))
        .font(TextStyle::new(20.0, 600.0).lh(26.0))
        .color(k.c.text_base);
    let about = if s.replaces {
        "Replaces the ember that is installed. Your models and settings stay."
    } else {
        "Installs for your user only. No administrator needed."
    };
    let head = col()
        .items_center()
        .gap(4.0)
        .child(logo().mb(8.0))
        .child(name)
        .child(muted(about, k).wrap().align(Align::Center));
    let label = match (&s.phase, s.replaces) {
        (Phase::Failed(_), _) => "Try again",
        (_, true) => "Update",
        (_, false) => "Install",
    };
    let install = Button::new(label)
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::ExtraLarge)
        .on_press(press_install)
        .build(k)
        .w_full()
        .h(look::HERO_BUTTON)
        .key("install");
    let desktop = Switch::new(s.desktop)
        .key("desktop")
        .label("Desktop shortcut")
        .hide_label()
        .on_toggle(Setup::toggle_desktop)
        .build(k);
    let body = match &s.phase {
        Phase::Installing => {
            vec![muted("Installing. ember opens when it is done.", k), Progress::new(None).build(k).label("Installing")]
        }
        Phase::Ready => vec![panel(k).w_full().child(setting("Desktop shortcut", None, desktop, k)), install],
        Phase::Failed(why) => {
            let why = text(format!("ember could not be installed: {why}"));
            vec![why.font(k.ty.ui.lh(20.0)).color(k.c.danger.fg).wrap().max_lines(5).key("failed"), install]
        }
    };
    // the window has nothing but this page, so any empty spot of it moves the window
    let page = col()
        .w_full()
        .h_full()
        .fill(k.c.page)
        .window_drag()
        .padding(32.0)
        .gap(24.0)
        .center()
        .child(head)
        .children(body);
    rune_kit::root(page, Vec::new())
}
