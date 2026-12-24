//! ember's logo on its window. Windows shows a window without an icon as a blank page in the
//! taskbar, and Rune sets none, so ember puts the one from its own exe there.

/// Ties the window to the installed Start menu entry, so a pinned ember and a running one are
/// one button in the taskbar. Before the first window.
#[cfg(windows)]
pub fn name_process(id: &str) {
    use windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
    let id: Vec<u16> = id.encode_utf16().chain([0]).collect();
    // SAFETY: the string ends with a zero and lives until the call returns.
    // A refusal only costs the shared button.
    let _ = unsafe { SetCurrentProcessExplicitAppUserModelID(id.as_ptr()) };
}

#[cfg(windows)]
pub fn dress(window: &rune::WindowHandle) {
    use rune::raw_window_handle::RawWindowHandle;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_SHARED, LoadImageW, SM_CXICON, SM_CXSMICON,
        SendMessageW, WM_SETICON,
    };
    /// The number `build.rs` gives the icon in the exe.
    const LOGO: usize = 1;
    let set = |handle: rune::raw_window_handle::WindowHandle<'_>| {
        let RawWindowHandle::Win32(win) = handle.as_raw() else { return };
        for (kind, metric) in [(ICON_BIG, SM_CXICON), (ICON_SMALL, SM_CXSMICON)] {
            // SAFETY: the icon number stands in for a name, as `MAKEINTRESOURCE` does; a shared
            // icon is never freed; the window is alive while Rune lends its handle.
            unsafe {
                let size = GetSystemMetrics(metric);
                let exe = GetModuleHandleW(std::ptr::null());
                let icon = LoadImageW(exe, LOGO as *const u16, IMAGE_ICON, size, size, LR_SHARED);
                if !icon.is_null() {
                    SendMessageW(win.hwnd.get() as _, WM_SETICON, kind as usize, icon as isize);
                }
            }
        }
    };
    // the window can only be closed already, and then needs no icon
    let _ = window.with_raw_handle(set);
}
