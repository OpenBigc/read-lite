//! macOS Accessibility API (`AXUIElement`) selection & context capture.
//!
//! Uses `ApplicationServices` / `CoreFoundation` to query the focused UI element:
//! - `kAXRoleAttribute` (skip `AXSecureTextField` passwords)
//! - `kAXSelectedTextAttribute` (selected text)
//! - `kAXValueAttribute` + `kAXSelectedTextRangeAttribute` (extract surrounding paragraph)
//! - `kAXBoundsForRangeParameterizedAttribute` (screen coordinates for popup placement)
//!
//! Compiled only on `target_os = "macos"`.

use crate::selection::{
    CaptureMethod, SelectionCapture, SelectionRect, normalize_context, normalize_selection,
};

const MAX_CONTEXT_CHARS: usize = 1800;

/// Extract surrounding paragraph from a full text buffer and a UTF-16 character range.
pub fn extract_paragraph_around_range(
    full_text: &str,
    utf16_start: usize,
    utf16_len: usize,
    selection: &str,
) -> Option<String> {
    let utf16: Vec<u16> = full_text.encode_utf16().collect();
    if utf16.is_empty() || utf16_start >= utf16.len() {
        return None;
    }
    let end = (utf16_start + utf16_len).min(utf16.len());

    // Scan backward to previous newline
    let mut para_start = utf16_start;
    while para_start > 0 && utf16[para_start - 1] != b'\n' as u16 {
        para_start -= 1;
    }
    // Scan forward to next newline
    let mut para_end = end;
    while para_end < utf16.len() && utf16[para_end] != b'\n' as u16 {
        para_end += 1;
    }

    let para = String::from_utf16_lossy(&utf16[para_start..para_end]);
    normalize_context(&para, selection, MAX_CONTEXT_CHARS)
}

#[cfg(target_os = "macos")]
pub fn capture_ax_selection() -> Option<SelectionCapture> {
    // Minimal zero-dependency FFI bindings to ApplicationServices Accessibility API.
    use std::ffi::{CStr, c_void};
    use std::ptr;

    type CFTypeRef = *const c_void;
    type CFStringRef = *const c_void;
    type AXUIElementRef = *const c_void;
    type AXValueRef = *const c_void;
    type AXError = i32;

    const K_AX_ERROR_SUCCESS: AXError = 0;
    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    const K_AX_VALUE_CF_RANGE_TYPE: u32 = 4;
    const K_AX_VALUE_CG_RECT_TYPE: u32 = 3;

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct CFRange {
        location: isize,
        length: isize,
    }

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct CGPoint {
        x: f64,
        y: f64,
    }

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct CGSize {
        width: f64,
        height: f64,
    }

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct CGRect {
        origin: CGPoint,
        size: CGSize,
    }

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn AXIsProcessTrusted() -> bool;
        fn AXUIElementCreateSystemWide() -> AXUIElementRef;
        fn AXUIElementCopyAttributeValue(
            element: AXUIElementRef,
            attribute: CFStringRef,
            value: *mut CFTypeRef,
        ) -> AXError;
        fn AXUIElementCopyParameterizedAttributeValue(
            element: AXUIElementRef,
            attribute: CFStringRef,
            parameter: CFTypeRef,
            result: *mut CFTypeRef,
        ) -> AXError;
        fn AXValueGetValue(value: AXValueRef, the_type: u32, value_ptr: *mut c_void) -> bool;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: CFTypeRef);
        fn CFStringCreateWithBytes(
            alloc: CFTypeRef,
            bytes: *const u8,
            num_bytes: isize,
            encoding: u32,
            is_external: bool,
        ) -> CFStringRef;
        fn CFStringGetLength(the_string: CFStringRef) -> isize;
        fn CFStringGetMaximumSizeForEncoding(length: isize, encoding: u32) -> isize;
        fn CFStringGetCString(
            the_string: CFStringRef,
            buffer: *mut i8,
            buffer_size: isize,
            encoding: u32,
        ) -> bool;
    }

    unsafe fn make_cfstr(s: &str) -> CFStringRef {
        CFStringCreateWithBytes(
            ptr::null(),
            s.as_ptr(),
            s.len() as isize,
            K_CF_STRING_ENCODING_UTF8,
            false,
        )
    }

    unsafe fn cfstr_to_string(cf: CFStringRef) -> Option<String> {
        if cf.is_null() {
            return None;
        }
        let len = CFStringGetLength(cf);
        let max = CFStringGetMaximumSizeForEncoding(len, K_CF_STRING_ENCODING_UTF8) + 1;
        if max <= 1 {
            return Some(String::new());
        }
        let mut buf = vec![0i8; max as usize];
        if CFStringGetCString(cf, buf.as_mut_ptr(), max, K_CF_STRING_ENCODING_UTF8) {
            Some(CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned())
        } else {
            None
        }
    }

    unsafe fn copy_attr(el: AXUIElementRef, name: &str) -> Option<CFTypeRef> {
        let key = make_cfstr(name);
        let mut out: CFTypeRef = ptr::null();
        let err = AXUIElementCopyAttributeValue(el, key, &mut out);
        CFRelease(key);
        if err == K_AX_ERROR_SUCCESS && !out.is_null() {
            Some(out)
        } else {
            None
        }
    }

    unsafe {
        if !AXIsProcessTrusted() {
            return None;
        }
        let system = AXUIElementCreateSystemWide();
        if system.is_null() {
            return None;
        }
        let focused = match copy_attr(system, "AXFocusedUIElement") {
            Some(f) => f,
            None => {
                CFRelease(system);
                return None;
            }
        };
        CFRelease(system);

        // Privacy check: skip password fields (`AXSecureTextField`).
        if let Some(role_ref) = copy_attr(focused, "AXRole") {
            let role = cfstr_to_string(role_ref).unwrap_or_default();
            CFRelease(role_ref);
            if role == "AXSecureTextField" {
                CFRelease(focused);
                return None;
            }
        }

        // 1. Selected text
        let sel_ref = match copy_attr(focused, "AXSelectedText") {
            Some(r) => r,
            None => {
                CFRelease(focused);
                return None;
            }
        };
        let raw_sel = cfstr_to_string(sel_ref).unwrap_or_default();
        CFRelease(sel_ref);
        let text = normalize_selection(&raw_sel);
        if text.is_empty() {
            CFRelease(focused);
            return None;
        }

        // 2. Selected range -> context paragraph & bounding rect
        let mut context: Option<String> = None;
        let mut rect: Option<SelectionRect> = None;

        if let Some(range_ref) = copy_attr(focused, "AXSelectedTextRange") {
            let mut cf_range = CFRange::default();
            if AXValueGetValue(
                range_ref,
                K_AX_VALUE_CF_RANGE_TYPE,
                &mut cf_range as *mut _ as *mut c_void,
            ) && cf_range.location >= 0
                && cf_range.length > 0
            {
                if let Some(val_ref) = copy_attr(focused, "AXValue") {
                    if let Some(full) = cfstr_to_string(val_ref) {
                        context = extract_paragraph_around_range(
                            &full,
                            cf_range.location as usize,
                            cf_range.length as usize,
                            &text,
                        );
                    }
                    CFRelease(val_ref);
                }

                // Bounding rect for range
                let key = make_cfstr("AXBoundsForRange");
                let mut bounds_ref: CFTypeRef = ptr::null();
                if AXUIElementCopyParameterizedAttributeValue(
                    focused,
                    key,
                    range_ref,
                    &mut bounds_ref,
                ) == K_AX_ERROR_SUCCESS
                    && !bounds_ref.is_null()
                {
                    let mut cg_rect = CGRect::default();
                    if AXValueGetValue(
                        bounds_ref,
                        K_AX_VALUE_CG_RECT_TYPE,
                        &mut cg_rect as *mut _ as *mut c_void,
                    ) {
                        rect = Some(SelectionRect {
                            x: cg_rect.origin.x,
                            y: cg_rect.origin.y,
                            width: cg_rect.size.width,
                            height: cg_rect.size.height,
                        });
                    }
                    CFRelease(bounds_ref);
                }
                CFRelease(key);
            }
            CFRelease(range_ref);
        }

        CFRelease(focused);

        Some(SelectionCapture {
            text,
            context,
            rect,
            source_app: None,
            method: CaptureMethod::UiAutomation,
        })
    }
}

#[cfg(target_os = "macos")]
pub fn capture_clipboard_fallback() -> Option<SelectionCapture> {
    None
}
