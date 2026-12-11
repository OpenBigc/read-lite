pub mod selection;
pub mod settings;
pub mod window_utils;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, PhysicalSize, State, WindowEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

use selection::input_hook::{self, HookConfig, InputEvent};
use selection::{SelectionCapture, SelectionRect};
use settings::{AppSettings, AppSettingsWithSecret};

pub const EVENT_SELECTION_CAPTURED: &str = "selection-captured";
pub const EVENT_SETTINGS_UPDATED: &str = "settings-updated";

const DEFAULT_POPUP_WIDTH: u32 = 400;
const DEFAULT_POPUP_HEIGHT: u32 = 340;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectionEventPayload {
    pub request_id: u64,
    pub text: String,
    pub context: Option<String>,
    pub rect: Option<SelectionRect>,
    pub source_app: Option<String>,
    pub method: selection::CaptureMethod,
}

pub struct AppState {
    pub settings: Mutex<AppSettings>,
    pub hook_config: Arc<HookConfig>,
    pub generation: Arc<AtomicU64>,
}

#[tauri::command]
fn get_settings(app: AppHandle, state: State<'_, AppState>) -> AppSettingsWithSecret {
    let settings = state
        .settings
        .lock()
        .map(|s| s.clone())
        .unwrap_or_else(|_| settings::load_settings(&app));
    let api_key = settings::load_api_key();
    AppSettingsWithSecret { settings, api_key }
}

#[tauri::command]
fn save_settings_cmd(
    app: AppHandle,
    state: State<'_, AppState>,
    payload: AppSettingsWithSecret,
) -> Result<(), String> {
    let prev_shortcut = state
        .settings
        .lock()
        .map(|s| s.global_shortcut.clone())
        .unwrap_or_default();

    settings::save_settings(&app, &payload.settings)?;
    settings::save_api_key(&payload.api_key)?;

    state
        .hook_config
        .auto_select_enabled
        .store(payload.settings.auto_select_enabled, Ordering::Relaxed);
    state
        .hook_config
        .trigger_delay_ms
        .store(payload.settings.trigger_delay_ms, Ordering::Relaxed);

    if let Ok(mut guard) = state.settings.lock() {
        *guard = payload.settings.clone();
    }

    if prev_shortcut != payload.settings.global_shortcut {
        let _ = register_global_shortcut(&app, &payload.settings.global_shortcut);
    }

    let _ = app.emit(EVENT_SETTINGS_UPDATED, &payload);
    Ok(())
}

#[tauri::command]
fn hide_popup(app: AppHandle, state: State<'_, AppState>) {
    hide_popup_inner(&app, &state.hook_config);
}

#[tauri::command]
fn resize_popup(app: AppHandle, state: State<'_, AppState>, width: u32, height: u32) {
    let w = width.clamp(280, 560);
    let h = height.clamp(84, 640);
    if let Some(win) = app.get_webview_window("popup") {
        let _ = win.set_size(PhysicalSize::new(w, h));
        if let Ok(pos) = win.outer_position() {
            if let Ok(mut bounds) = state.hook_config.popup_rect.lock() {
                if bounds.is_some() {
                    *bounds = Some((pos.x, pos.y, w as i32, h as i32));
                }
            }
        }
    }
}

#[tauri::command]
fn open_settings_window(app: AppHandle) {
    show_settings_window(&app);
}

#[tauri::command]
fn capture_now(app: AppHandle, allow_fallback: bool) -> Option<SelectionCapture> {
    let excluded = app
        .try_state::<AppState>()
        .and_then(|s| s.settings.lock().ok().map(|cfg| cfg.excluded_apps.clone()))
        .unwrap_or_default();

    let cap = if allow_fallback {
        selection::capture_selection_with_fallback()
    } else {
        selection::capture_selection_native()
    }?;

    if is_user_excluded(&cap, &excluded) {
        return None;
    }
    Some(cap)
}

#[tauri::command]
fn trigger_capture_popup(app: AppHandle, allow_fallback: bool) -> bool {
    trigger_selection_flow(&app, allow_fallback, None)
}

fn is_user_excluded(cap: &SelectionCapture, excluded: &[String]) -> bool {
    let Some(ref proc_name) = cap.source_app else {
        return false;
    };
    let lower = proc_name.to_lowercase();
    excluded.iter().any(|e| {
        let trimmed = e.trim().to_lowercase();
        !trimmed.is_empty() && (lower == trimmed || lower == format!("{trimmed}.exe"))
    })
}

fn hide_popup_inner(app: &AppHandle, hook_config: &HookConfig) {
    hook_config.set_popup_rect(None);
    if let Some(win) = app.get_webview_window("popup") {
        let _ = win.hide();
    }
}

fn show_settings_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("settings") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
}

fn trigger_selection_flow(
    app: &AppHandle,
    allow_fallback: bool,
    cursor_hint: Option<(i32, i32)>,
) -> bool {
    let state = app.state::<AppState>();
    let excluded = state
        .settings
        .lock()
        .map(|s| s.excluded_apps.clone())
        .unwrap_or_default();

    let Some(mut cap) = (if allow_fallback {
        selection::capture_selection_with_fallback()
    } else {
        selection::capture_selection_native()
    }) else {
        return false;
    };

    if is_user_excluded(&cap, &excluded) {
        return false;
    }

    // If UIA did not supply a bounding rect, fall back to the cursor release position.
    if cap.rect.is_none() {
        if let Some((cx, cy)) = cursor_hint {
            cap.rect = Some(SelectionRect {
                x: cx as f64,
                y: cy as f64,
                width: 8.0,
                height: 20.0,
            });
        }
    }

    let request_id = state.generation.fetch_add(1, Ordering::SeqCst) + 1;

    if let Some(win) = app.get_webview_window("popup") {
        if let Some((px, py, pw, ph)) = window_utils::show_popup_near(
            &win,
            cap.rect.as_ref(),
            DEFAULT_POPUP_WIDTH,
            DEFAULT_POPUP_HEIGHT,
        ) {
            state.hook_config.set_popup_rect(Some((px, py, pw, ph)));
        }
    }

    let payload = SelectionEventPayload {
        request_id,
        text: cap.text,
        context: cap.context,
        rect: cap.rect,
        source_app: cap.source_app,
        method: cap.method,
    };
    let _ = app.emit_to("popup", EVENT_SELECTION_CAPTURED, payload);
    true
}

fn register_global_shortcut(app: &AppHandle, shortcut: &str) -> Result<(), String> {
    let manager = app.global_shortcut();
    let _ = manager.unregister_all();
    let trimmed = shortcut.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let handle = app.clone();
    manager
        .on_shortcut(trimmed, move |_app, _shortcut, event| {
            if event.state == ShortcutState::Pressed {
                let h = handle.clone();
                std::thread::spawn(move || {
                    // Brief delay so modifier keys finish releasing before clipboard fallback.
                    std::thread::sleep(Duration::from_millis(90));
                    let _ = trigger_selection_flow(&h, true, None);
                });
            }
        })
        .map_err(|e| format!("failed to register global shortcut '{trimmed}': {e}"))
}

fn setup_tray(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let open_settings = MenuItem::with_id(app, "settings", "设置 (Settings)", true, None::<&str>)?;
    let translate_now = MenuItem::with_id(
        app,
        "capture_now",
        "立即翻译当前选区",
        true,
        None::<&str>,
    )?;
    let toggle_auto = MenuItem::with_id(
        app,
        "toggle_auto",
        "切换自动划词",
        true,
        None::<&str>,
    )?;
    let quit = MenuItem::with_id(app, "quit", "退出 read-lite", true, None::<&str>)?;

    let menu = Menu::with_items(app, &[&open_settings, &translate_now, &toggle_auto, &quit])?;

    let mut builder = TrayIconBuilder::new()
        .menu(&menu)
        .tooltip("read-lite — 系统级 AI 划词词典")
        .on_menu_event(|app, event| match event.id().as_ref() {
            "settings" => show_settings_window(app),
            "capture_now" => {
                let h = app.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(120));
                    let _ = trigger_selection_flow(&h, true, None);
                });
            }
            "toggle_auto" => {
                let state = app.state::<AppState>();
                let next = !state
                    .hook_config
                    .auto_select_enabled
                    .load(Ordering::Relaxed);
                state
                    .hook_config
                    .auto_select_enabled
                    .store(next, Ordering::Relaxed);
                if let Ok(mut guard) = state.settings.lock() {
                    guard.auto_select_enabled = next;
                    let _ = settings::save_settings(app, &guard);
                }
            }
            "quit" => {
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_settings_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }

    let _tray = builder.build(app)?;
    Ok(())
}

fn spawn_input_listener(app: AppHandle) {
    let state = app.state::<AppState>();
    let hook_config = state.hook_config.clone();
    let generation = state.generation.clone();
    let hook_config_cb = hook_config.clone();

    input_hook::spawn_input_listener(hook_config, move |ev| match ev {
        InputEvent::Dismiss { .. } => {
            generation.fetch_add(1, Ordering::SeqCst);
            hide_popup_inner(&app, &hook_config_cb);
        }
        InputEvent::SelectionGesture { x, y } => {
            let app_clone = app.clone();
            // Run UIA capture on a short-lived thread so the hook worker stays responsive.
            std::thread::spawn(move || {
                let _ = trigger_selection_flow(&app_clone, false, Some((x, y)));
            });
        }
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_http::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .setup(|app| {
            let loaded = settings::load_settings(app.handle());
            let hook_config = Arc::new(HookConfig {
                auto_select_enabled: AtomicBool::new(loaded.auto_select_enabled),
                trigger_delay_ms: AtomicU64::new(loaded.trigger_delay_ms),
                popup_rect: Mutex::new(None),
            });
            let shortcut = loaded.global_shortcut.clone();

            app.manage(AppState {
                settings: Mutex::new(loaded),
                hook_config,
                generation: Arc::new(AtomicU64::new(0)),
            });

            if let Some(popup) = app.get_webview_window("popup") {
                window_utils::configure_popup_window(&popup);
            }

            // Hide settings window instead of destroying it when user clicks the close button.
            if let Some(settings_win) = app.get_webview_window("settings") {
                let win_clone = settings_win.clone();
                settings_win.on_window_event(move |event| {
                    if let WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        let _ = win_clone.hide();
                    }
                });
                // First run convenience: if API key is not configured yet, open settings automatically.
                if settings::load_api_key().is_empty() {
                    show_settings_window(app.handle());
                }
            }

            let _ = setup_tray(app.handle());
            let _ = register_global_shortcut(app.handle(), &shortcut);
            spawn_input_listener(app.handle().clone());

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_settings,
            save_settings_cmd,
            hide_popup,
            resize_popup,
            open_settings_window,
            capture_now,
            trigger_capture_popup,
        ])
        .run(tauri::generate_context!())
        .expect("error while running read-lite");
}
