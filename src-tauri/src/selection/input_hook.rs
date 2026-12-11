use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

/// Events emitted by the low-level input listener.
#[derive(Debug, Clone)]
pub enum InputEvent {
    /// User likely completed a text selection (drag release or double-click).
    SelectionGesture { x: i32, y: i32 },
    /// User clicked outside or pressed Escape — popup should dismiss.
    Dismiss { x: Option<i32>, y: Option<i32> },
}

/// Runtime configuration shared with the hook thread.
pub struct HookConfig {
    pub auto_select_enabled: AtomicBool,
    pub trigger_delay_ms: AtomicU64,
    /// Bounding box of the floating popup window (x, y, w, h) in physical pixels,
    /// used so clicking INSIDE our own popup does not trigger Dismiss or re-selection.
    pub popup_rect: Mutex<Option<(i32, i32, i32, i32)>>,
}

impl Default for HookConfig {
    fn default() -> Self {
        Self {
            auto_select_enabled: AtomicBool::new(true),
            trigger_delay_ms: AtomicU64::new(220),
            popup_rect: Mutex::new(None),
        }
    }
}

impl HookConfig {
    pub fn set_popup_rect(&self, rect: Option<(i32, i32, i32, i32)>) {
        if let Ok(mut guard) = self.popup_rect.lock() {
            *guard = rect;
        }
    }

    pub fn is_point_inside_popup(&self, x: i32, y: i32) -> bool {
        if let Ok(guard) = self.popup_rect.lock() {
            if let Some((px, py, pw, ph)) = *guard {
                return x >= px && x <= px + pw && y >= py && y <= py + ph;
            }
        }
        false
    }
}

#[cfg(target_os = "windows")]
mod win_impl {
    use super::*;
    use std::sync::mpsc::{self, Sender};
    use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, DispatchMessageW, GetMessageW, HHOOK, KBDLLHOOKSTRUCT, MSG,
        MSLLHOOKSTRUCT, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL,
        WH_MOUSE_LL, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_RBUTTONDOWN,
    };

    const VK_ESCAPE: u32 = 0x1B;
    const DRAG_THRESHOLD_PX: i32 = 6;
    const DOUBLE_CLICK_WINDOW_MS: u128 = 450;
    const DOUBLE_CLICK_MAX_DIST_PX: i32 = 8;

    #[derive(Debug, Clone, Copy)]
    enum RawHookMsg {
        LButtonDown { x: i32, y: i32, at: Instant },
        LButtonUp { x: i32, y: i32, at: Instant },
        RButtonDown { x: i32, y: i32 },
        EscapeDown,
    }

    static RAW_TX: OnceLock<Sender<RawHookMsg>> = OnceLock::new();

    unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code >= 0 {
            let msg = wparam.0 as u32;
            let info = unsafe { *(lparam.0 as *const MSLLHOOKSTRUCT) };
            let x = info.pt.x;
            let y = info.pt.y;
            if let Some(tx) = RAW_TX.get() {
                match msg {
                    WM_LBUTTONDOWN => {
                        let _ = tx.send(RawHookMsg::LButtonDown {
                            x,
                            y,
                            at: Instant::now(),
                        });
                    }
                    WM_LBUTTONUP => {
                        let _ = tx.send(RawHookMsg::LButtonUp {
                            x,
                            y,
                            at: Instant::now(),
                        });
                    }
                    WM_RBUTTONDOWN => {
                        let _ = tx.send(RawHookMsg::RButtonDown { x, y });
                    }
                    _ => {}
                }
            }
        }
        unsafe { CallNextHookEx(HHOOK::default(), code, wparam, lparam) }
    }

    unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code >= 0 && wparam.0 as u32 == WM_KEYDOWN {
            let info = unsafe { *(lparam.0 as *const KBDLLHOOKSTRUCT) };
            if info.vkCode == VK_ESCAPE {
                if let Some(tx) = RAW_TX.get() {
                    let _ = tx.send(RawHookMsg::EscapeDown);
                }
            }
        }
        unsafe { CallNextHookEx(HHOOK::default(), code, wparam, lparam) }
    }

    pub fn spawn_listener<F>(config: Arc<HookConfig>, on_event: F)
    where
        F: Fn(InputEvent) + Send + Sync + 'static,
    {
        let (tx, rx) = mpsc::channel::<RawHookMsg>();
        if RAW_TX.set(tx).is_err() {
            return;
        }

        let on_event = Arc::new(on_event);
        let config_worker = Arc::clone(&config);
        let on_event_worker = Arc::clone(&on_event);

        // Worker thread: processes raw mouse/keyboard events, runs drag/double-click detection
        // and debouncing without ever blocking the OS hook callback.
        thread::spawn(move || {
            let mut down_pos: Option<(i32, i32, Instant)> = None;
            let mut last_click: Option<(i32, i32, Instant)> = None;
            let generation = Arc::new(AtomicU64::new(0));

            while let Ok(msg) = rx.recv() {
                match msg {
                    RawHookMsg::EscapeDown => {
                        generation.fetch_add(1, Ordering::SeqCst);
                        on_event_worker(InputEvent::Dismiss { x: None, y: None });
                    }
                    RawHookMsg::RButtonDown { x, y } => {
                        if !config_worker.is_point_inside_popup(x, y) {
                            on_event_worker(InputEvent::Dismiss {
                                x: Some(x),
                                y: Some(y),
                            });
                        }
                    }
                    RawHookMsg::LButtonDown { x, y, at } => {
                        // Cancel any pending debounced trigger when a new click starts.
                        generation.fetch_add(1, Ordering::SeqCst);
                        if config_worker.is_point_inside_popup(x, y) {
                            down_pos = None;
                            continue;
                        }
                        // Clicking outside the popup dismisses it immediately.
                        on_event_worker(InputEvent::Dismiss {
                            x: Some(x),
                            y: Some(y),
                        });
                        down_pos = Some((x, y, at));
                    }
                    RawHookMsg::LButtonUp { x, y, at } => {
                        if config_worker.is_point_inside_popup(x, y) {
                            down_pos = None;
                            continue;
                        }
                        if !config_worker.auto_select_enabled.load(Ordering::Relaxed) {
                            down_pos = None;
                            continue;
                        }

                        let Some((dx0, dy0, down_at)) = down_pos.take() else {
                            continue;
                        };

                        let dist = (x - dx0).abs() + (y - dy0).abs();
                        let held_ms = at.saturating_duration_since(down_at).as_millis();

                        // 1. Drag selection: moved > threshold pixels while holding left button.
                        let is_drag = dist >= DRAG_THRESHOLD_PX && held_ms < 10_000;

                        // 2. Double-click selection: two quick clicks in roughly the same spot.
                        let is_double_click = if !is_drag {
                            if let Some((lx, ly, last_at)) = last_click {
                                let dt = at.saturating_duration_since(last_at).as_millis();
                                let d = (x - lx).abs() + (y - ly).abs();
                                dt <= DOUBLE_CLICK_WINDOW_MS && d <= DOUBLE_CLICK_MAX_DIST_PX
                            } else {
                                false
                            }
                        } else {
                            false
                        };

                        if is_double_click {
                            last_click = None;
                        } else if !is_drag {
                            last_click = Some((x, y, at));
                        } else {
                            last_click = None;
                        }

                        if is_drag || is_double_click {
                            let my_gen = generation.fetch_add(1, Ordering::SeqCst) + 1;
                            let delay = config_worker.trigger_delay_ms.load(Ordering::Relaxed);
                            let gen_ref = Arc::clone(&generation);
                            let cb = Arc::clone(&on_event_worker);
                            thread::spawn(move || {
                                thread::sleep(Duration::from_millis(delay.max(60)));
                                if gen_ref.load(Ordering::SeqCst) == my_gen {
                                    cb(InputEvent::SelectionGesture { x, y });
                                }
                            });
                        }
                    }
                }
            }
        });

        // Dedicated message-pump thread owning the low-level Win32 hooks.
        thread::spawn(move || unsafe {
            let mouse_hook = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), HINSTANCE::default(), 0);
            let kb_hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), HINSTANCE::default(), 0);

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            if let Ok(h) = mouse_hook {
                let _ = UnhookWindowsHookEx(h);
            }
            if let Ok(h) = kb_hook {
                let _ = UnhookWindowsHookEx(h);
            }
        });
    }
}

/// Start the OS-level mouse/keyboard selection gesture listener on a background thread.
pub fn spawn_input_listener<F>(config: Arc<HookConfig>, on_event: F)
where
    F: Fn(InputEvent) + Send + Sync + 'static,
{
    #[cfg(target_os = "windows")]
    win_impl::spawn_listener(config, on_event);

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (config, on_event);
    }
}
