use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use windows::core::Interface;
use windows::Win32::Foundation::{BOOL, CloseHandle, HANDLE, HGLOBAL, HWND, POINT};
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CLSCTX_INPROC_SERVER, CoCreateInstance,
    CoInitializeEx, CoUninitialize, SAFEARRAY,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber, OpenClipboard,
    SetClipboardData,
};
use windows::Win32::System::Memory::{
    GLOBAL_ALLOC_FLAGS, GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock,
};
use windows::Win32::System::Ole::{
    SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetLBound, SafeArrayGetUBound,
    SafeArrayUnaccessData,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTextPattern,
    IUIAutomationTextPattern2, IUIAutomationTextRange, IUIAutomationValuePattern,
    TextUnit_Line, TextUnit_Paragraph, UIA_IsPasswordPropertyId, UIA_TextPattern2Id,
    UIA_TextPatternId, UIA_ValuePatternId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY,
    VK_CONTROL, VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId,
};

use crate::selection::{
    CaptureMethod, SelectionCapture, SelectionRect, is_sensitive_app, normalize_context,
    normalize_selection,
};

const MAX_CONTEXT_CHARS: usize = 1800;
const CF_UNICODETEXT: u32 = 13;

/// RAII guard for COM initialization on the calling thread.
struct ComGuard {
    should_uninit: bool,
}

impl ComGuard {
    fn init() -> Self {
        unsafe {
            // Try STA first; if thread is already MTA, accept RPC_E_CHANGED_MODE without uninit.
            let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            if hr.is_ok() {
                return Self {
                    should_uninit: true,
                };
            }
            let hr2 = CoInitializeEx(None, COINIT_MULTITHREADED);
            Self {
                should_uninit: hr2.is_ok(),
            }
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

/// Get the executable file name of the foreground window (e.g. `chrome.exe`).
pub fn foreground_process_name() -> Option<(HWND, u32, String)> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return None;
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let name = process_name_from_pid(pid)?;
        Some((hwnd, pid, name))
    }
}

fn process_name_from_pid(pid: u32) -> Option<String> {
    unsafe {
        let handle: HANDLE =
            OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, BOOL(0), pid).ok()?;
        let mut buf = vec![0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok || len == 0 {
            return None;
        }
        let full = OsString::from_wide(&buf[..len as usize])
            .to_string_lossy()
            .into_owned();
        let exe = full
            .rsplit('\\')
            .next()
            .unwrap_or(&full)
            .to_string();
        Some(exe)
    }
}

/// Returns current mouse cursor screen coordinates as a 1x1 rect fallback.
pub fn cursor_rect() -> Option<SelectionRect> {
    unsafe {
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_ok() {
            Some(SelectionRect {
                x: pt.x as f64,
                y: pt.y as f64,
                width: 1.0,
                height: 20.0,
            })
        } else {
            None
        }
    }
}

/// Check whether a UIA element is a password input field.
unsafe fn is_password_element(element: &IUIAutomationElement) -> bool {
    if let Ok(is_pw) = unsafe { element.CurrentIsPassword() } {
        if is_pw.as_bool() {
            return true;
        }
    }
    if let Ok(variant) = unsafe { element.GetCurrentPropertyValue(UIA_IsPasswordPropertyId) } {
        if let Ok(val) = bool::try_from(&variant) {
            if val {
                return true;
            }
        }
    }
    false
}

/// Extract the first bounding rectangle from an `IUIAutomationTextRange`.
unsafe fn range_bounding_rect(range: &IUIAutomationTextRange) -> Option<SelectionRect> {
    let sa: *mut SAFEARRAY = unsafe { range.GetBoundingRectangles().ok()? };
    if sa.is_null() {
        return None;
    }

    let result = (|| -> Option<SelectionRect> {
        let lbound = unsafe { SafeArrayGetLBound(sa, 1).ok()? };
        let ubound = unsafe { SafeArrayGetUBound(sa, 1).ok()? };
        let count = (ubound - lbound + 1) as usize;
        // Bounding rects are stored as flat [left, top, width, height, ...] f64 quadruples.
        if count < 4 {
            return None;
        }
        let mut data_ptr: *mut std::ffi::c_void = ptr::null_mut();
        unsafe { SafeArrayAccessData(sa, &mut data_ptr).ok()? };
        let slice = unsafe { std::slice::from_raw_parts(data_ptr as *const f64, count) };
        let rect = SelectionRect {
            x: slice[0],
            y: slice[1],
            width: slice[2],
            height: slice[3],
        };
        let _ = unsafe { SafeArrayUnaccessData(sa) };
        if rect.width > 0.0 || rect.height > 0.0 {
            Some(rect)
        } else {
            None
        }
    })();

    let _ = unsafe { SafeArrayDestroy(sa) };
    result
}

/// Try to extract selected text, surrounding paragraph context, and screen rect from an `IUIAutomationTextRange`.
unsafe fn extract_from_text_range(
    range: &IUIAutomationTextRange,
) -> Option<(String, Option<String>, Option<SelectionRect>)> {
    let raw_sel = match unsafe { range.GetText(4096) } {
        Ok(bstr) => bstr.to_string(),
        Err(_) => return None,
    };
    let selection = normalize_selection(&raw_sel);
    if selection.is_empty() {
        return None;
    }

    let rect = unsafe { range_bounding_rect(range) };

    // Expand a cloned range to enclosing paragraph to get surrounding context.
    let mut context: Option<String> = None;
    if let Ok(cloned) = unsafe { range.Clone() } {
        if unsafe { cloned.ExpandToEnclosingUnit(TextUnit_Paragraph) }.is_ok() {
            if let Ok(para_bstr) = unsafe { cloned.GetText(MAX_CONTEXT_CHARS as i32 * 2) } {
                let para_str = para_bstr.to_string();
                context = normalize_context(&para_str, &selection, MAX_CONTEXT_CHARS);
            }
        }
        // Fallback: if Paragraph expansion failed or returned nothing useful, try Line.
        if context.is_none() {
            if let Ok(cloned_l) = unsafe { range.Clone() } {
                if unsafe { cloned_l.ExpandToEnclosingUnit(TextUnit_Line) }.is_ok() {
                    if let Ok(line_bstr) = unsafe { cloned_l.GetText(MAX_CONTEXT_CHARS as i32) } {
                        let line_str = line_bstr.to_string();
                        context = normalize_context(&line_str, &selection, MAX_CONTEXT_CHARS);
                    }
                }
            }
        }
    }

    Some((selection, context, rect))
}

/// Try getting selection from a single UIA element via TextPattern2 or TextPattern.
unsafe fn try_element_text_pattern(
    element: &IUIAutomationElement,
) -> Option<(String, Option<String>, Option<SelectionRect>)> {
    // 1. Try TextPattern2 first (modern Chromium / Edge / WPF / Electron / Office)
    if let Ok(pat_obj) = unsafe { element.GetCurrentPattern(UIA_TextPattern2Id) } {
        if let Ok(tp2) = pat_obj.cast::<IUIAutomationTextPattern2>() {
            if let Ok(ranges) = unsafe { tp2.GetSelection() } {
                if let Ok(len) = unsafe { ranges.Length() } {
                    for i in 0..len {
                        if let Ok(range) = unsafe { ranges.GetElement(i) } {
                            if let Some(res) = unsafe { extract_from_text_range(&range) } {
                                return Some(res);
                            }
                        }
                    }
                }
            }
        }
    }

    // 2. Fallback to TextPattern
    if let Ok(pat_obj) = unsafe { element.GetCurrentPattern(UIA_TextPatternId) } {
        if let Ok(tp) = pat_obj.cast::<IUIAutomationTextPattern>() {
            if let Ok(ranges) = unsafe { tp.GetSelection() } {
                if let Ok(len) = unsafe { ranges.Length() } {
                    for i in 0..len {
                        if let Ok(range) = unsafe { ranges.GetElement(i) } {
                            if let Some(res) = unsafe { extract_from_text_range(&range) } {
                                return Some(res);
                            }
                        }
                    }
                }
            }
        }
    }

    None
}

/// Capture selected text and surrounding paragraph via Windows UI Automation.
/// Checks focused element first, then element under mouse cursor, walking up a few ancestors.
pub fn capture_uia_selection() -> Option<SelectionCapture> {
    let _com = ComGuard::init();

    let source_app = foreground_process_name().map(|(_, _, name)| name);
    if let Some(ref app) = source_app {
        if is_sensitive_app(app) {
            return None;
        }
    }

    unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let walker = automation.ControlViewWalker().ok();

        // Candidate elements: focused element first, then element at current cursor position.
        let mut candidates: Vec<IUIAutomationElement> = Vec::with_capacity(2);
        if let Ok(focused) = automation.GetFocusedElement() {
            if is_password_element(&focused) {
                // Hard privacy stop: never read from password fields.
                return None;
            }
            candidates.push(focused);
        }

        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_ok() {
            if let Ok(from_pt) = automation.ElementFromPoint(pt) {
                if !is_password_element(&from_pt) {
                    candidates.push(from_pt);
                }
            }
        }

        for start_el in candidates {
            let mut current = Some(start_el);
            // Walk up to 6 ancestors because browsers / PDF viewers often expose TextPattern
            // on the Document / Edit ancestor rather than the leaf text node.
            for _depth in 0..6 {
                let Some(el) = current.take() else {
                    break;
                };
                if is_password_element(&el) {
                    return None;
                }

                if let Some((text, context, rect)) = try_element_text_pattern(&el) {
                    return Some(SelectionCapture {
                        text,
                        context,
                        rect: rect.or_else(cursor_rect),
                        source_app,
                        method: CaptureMethod::UiAutomation,
                    });
                }

                if let Some(ref w) = walker {
                    current = w.GetParentElement(&el).ok();
                }
            }
        }
    }

    None
}

/// Check if the currently focused element is a password field or belongs to a sensitive app.
pub fn is_foreground_sensitive() -> bool {
    if let Some((_, _, name)) = foreground_process_name() {
        if is_sensitive_app(&name) {
            return true;
        }
    }
    let _com = ComGuard::init();
    unsafe {
        if let Ok(automation) =
            CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
        {
            if let Ok(focused) = automation.GetFocusedElement() {
                if is_password_element(&focused) {
                    return true;
                }
            }
        }
    }
    false
}

/// Read CF_UNICODETEXT from the Windows clipboard without altering ownership.
fn read_clipboard_text() -> Option<String> {
    unsafe {
        if OpenClipboard(HWND(ptr::null_mut())).is_err() {
            return None;
        }
        let result = (|| -> Option<String> {
            let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
            let hglobal = HGLOBAL(handle.0);
            let ptr = GlobalLock(hglobal) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let mut len = 0usize;
            while *ptr.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            let text = String::from_utf16_lossy(slice);
            let _ = GlobalUnlock(hglobal);
            Some(text)
        })();
        let _ = CloseClipboard();
        result
    }
}

/// Write UTF-16 text back to the Windows clipboard.
fn write_clipboard_text(text: &str) -> bool {
    unsafe {
        if OpenClipboard(HWND(ptr::null_mut())).is_err() {
            return false;
        }
        let ok = (|| -> bool {
            if EmptyClipboard().is_err() {
                return false;
            }
            let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
            let byte_len = wide.len() * std::mem::size_of::<u16>();
            let Ok(hmem) = GlobalAlloc(GLOBAL_ALLOC_FLAGS(GMEM_MOVEABLE.0), byte_len) else {
                return false;
            };
            let dst = GlobalLock(hmem) as *mut u16;
            if dst.is_null() {
                return false;
            }
            ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
            let _ = GlobalUnlock(hmem);
            SetClipboardData(CF_UNICODETEXT, HANDLE(hmem.0)).is_ok()
        })();
        let _ = CloseClipboard();
        ok
    }
}

/// Send synthetic Ctrl+C (after releasing any held Shift/Alt modifiers so the shortcut lands cleanly).
fn send_ctrl_c() {
    let key_input = |vk: VIRTUAL_KEY, key_up: bool| -> INPUT {
        let mut flags = windows::Win32::UI::Input::KeyboardAndMouse::KEYBD_EVENT_FLAGS(0);
        if key_up {
            flags |= KEYEVENTF_KEYUP;
        }
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    };

    const VK_C: VIRTUAL_KEY = VIRTUAL_KEY(0x43);
    let inputs = [
        key_input(VK_SHIFT, true),
        key_input(VK_MENU, true),
        key_input(VK_CONTROL, false),
        key_input(VK_C, false),
        key_input(VK_C, true),
        key_input(VK_CONTROL, true),
    ];

    unsafe {
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

static CLIPBOARD_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

/// Fallback capture via Ctrl+C while preserving the user's previous clipboard text.
/// Used for applications that do not expose UI Automation TextPattern (e.g., certain PDF viewers,
/// Electron apps without a11y enabled, custom-drawn chat windows).
/// Also attempts to read ValuePattern text if available so context may still be recovered.
pub fn capture_clipboard_fallback() -> Option<SelectionCapture> {
    if is_foreground_sensitive() {
        return None;
    }
    if CLIPBOARD_IN_FLIGHT.swap(true, Ordering::SeqCst) {
        return None;
    }

    let _reset = scopeguard_reset(&CLIPBOARD_IN_FLIGHT);
    let source_app = foreground_process_name().map(|(_, _, name)| name);
    let prev_seq = unsafe { GetClipboardSequenceNumber() };
    let prev_text = read_clipboard_text();

    send_ctrl_c();

    // Poll clipboard sequence number up to 220ms for the target app to populate selection.
    let deadline = Instant::now() + Duration::from_millis(220);
    let mut changed = false;
    while Instant::now() < deadline {
        thread::sleep(Duration::from_millis(18));
        let now_seq = unsafe { GetClipboardSequenceNumber() };
        if now_seq != prev_seq {
            changed = true;
            break;
        }
    }

    if !changed {
        return None;
    }

    let copied = read_clipboard_text();

    // Restore previous clipboard text so we don't clobber the user's clipboard.
    if let Some(prev) = prev_text {
        // Small delay so target app finishes any clipboard observer handling.
        thread::sleep(Duration::from_millis(10));
        let _ = write_clipboard_text(&prev);
    }

    let selection = normalize_selection(&copied?);
    if selection.is_empty() {
        return None;
    }

    // Best-effort context recovery via ValuePattern on focused element (e.g. text boxes / inputs).
    let context = try_focused_value_context(&selection);
    let method = if context.is_some() {
        CaptureMethod::ValueControl
    } else {
        CaptureMethod::ClipboardFallback
    };

    Some(SelectionCapture {
        text: selection,
        context,
        rect: cursor_rect(),
        source_app,
        method,
    })
}

fn try_focused_value_context(selection: &str) -> Option<String> {
    let _com = ComGuard::init();
    unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let focused = automation.GetFocusedElement().ok()?;
        if is_password_element(&focused) {
            return None;
        }
        let pat = focused.GetCurrentPattern(UIA_ValuePatternId).ok()?;
        let vp: IUIAutomationValuePattern = pat.cast().ok()?;
        let val = vp.CurrentValue().ok()?.to_string();
        if val.contains(selection) {
            normalize_context(&val, selection, MAX_CONTEXT_CHARS)
        } else {
            None
        }
    }
}

struct AtomicReset<'a>(&'a AtomicBool);
impl Drop for AtomicReset<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}
fn scopeguard_reset(flag: &AtomicBool) -> AtomicReset<'_> {
    AtomicReset(flag)
}
