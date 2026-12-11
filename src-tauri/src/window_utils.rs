//! Platform-specific non-activating floating popup window helpers.
//!
//! Ensures the translation card pops up near the text selection WITHOUT stealing
//! keyboard focus from the user's active browser, PDF reader, chat app, or IDE.

use tauri::{PhysicalPosition, PhysicalSize, WebviewWindow};

use crate::selection::SelectionRect;

/// Apply OS-level non-activating window flags on creation/show so the popup stays
/// topmost, hidden from the taskbar, and never steals focus on Windows.
pub fn configure_popup_window(window: &WebviewWindow) {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GetWindowLongPtrW, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
            SWP_NOSIZE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, WS_EX_NOACTIVATE,
            WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
        };

        if let Ok(hwnd_raw) = window.hwnd() {
            unsafe {
                let hwnd = HWND(hwnd_raw.0);
                let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                let new_ex = ex
                    | (WS_EX_NOACTIVATE.0 as isize)
                    | (WS_EX_TOOLWINDOW.0 as isize)
                    | (WS_EX_TOPMOST.0 as isize);
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_ex);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = window;
    }
}

/// Position and show the popup window near `rect` without activating/focusing it,
/// clamping to the current monitor work area. Returns the placed physical rect `(x, y, w, h)`.
pub fn show_popup_near(
    window: &WebviewWindow,
    rect: Option<&SelectionRect>,
    width: u32,
    height: u32,
) -> Option<(i32, i32, i32, i32)> {
    let (mut x, mut y) = if let Some(r) = rect {
        // Place below the selection with a 10px gap.
        let target_x = r.x as i32;
        let target_y = (r.y + r.height.max(18.0)) as i32 + 10;
        (target_x, target_y)
    } else {
        (200, 200)
    };

    // Clamp to the monitor containing the selection point (or primary monitor).
    let monitor = window
        .available_monitors()
        .ok()
        .and_then(|monitors| {
            monitors
                .into_iter()
                .find(|m| {
                    let pos = m.position();
                    let size = m.size();
                    x >= pos.x
                        && x < pos.x + size.width as i32
                        && y >= pos.y
                        && y < pos.y + size.height as i32
                })
        })
        .or_else(|| window.primary_monitor().ok().flatten());

    if let Some(m) = monitor {
        let mpos = m.position();
        let msize = m.size();
        let margin = 12i32;
        let max_x = mpos.x + msize.width as i32 - width as i32 - margin;
        let max_y = mpos.y + msize.height as i32 - height as i32 - margin;

        // If placing below overflows the bottom edge, flip above the selection.
        if y > max_y {
            if let Some(r) = rect {
                let above_y = r.y as i32 - height as i32 - 10;
                if above_y >= mpos.y + margin {
                    y = above_y;
                }
            }
        }

        x = x.clamp(mpos.x + margin, max_x.max(mpos.x + margin));
        y = y.clamp(mpos.y + margin, max_y.max(mpos.y + margin));
    }

    let _ = window.set_size(PhysicalSize::new(width, height));
    let _ = window.set_position(PhysicalPosition::new(x, y));

    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{
            HWND_TOPMOST, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowPos,
            ShowWindow,
        };

        configure_popup_window(window);
        if let Ok(hwnd_raw) = window.hwnd() {
            unsafe {
                let hwnd = HWND(hwnd_raw.0);
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    x,
                    y,
                    width as i32,
                    height as i32,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
        } else {
            let _ = window.show();
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = window.show();
    }

    Some((x, y, width as i32, height as i32))
}
