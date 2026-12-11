//! Standalone CLI probe to verify system-level selection & paragraph context capture
//! across Chrome, PDF readers, social apps, IDEs, and editors on Windows/macOS.
//!
//! Usage:
//!   cargo run --bin probe_selection           # Listen for mouse drag / double-click
//!   cargo run --bin probe_selection -- --once # Wait 3s then capture active selection (+fallback)

use std::sync::Arc;
use std::time::Duration;

use read_lite_lib::selection;
use read_lite_lib::selection::input_hook::{self, HookConfig, InputEvent};

fn print_capture(tag: &str, cap: &selection::SelectionCapture) {
    println!("==========================================");
    println!("[{tag}] method={:?} app={:?}", cap.method, cap.source_app);
    println!("  text    : {:?}", cap.text);
    println!("  context : {:?}", cap.context);
    println!("  rect    : {:?}", cap.rect);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--once" || a == "--now") {
        let now = args.iter().any(|a| a == "--now");
        if !now {
            println!("Switch to Chrome / PDF / IDE and select text within 3 seconds...");
            std::thread::sleep(Duration::from_secs(3));
        }
        match selection::capture_selection_native() {
            Some(cap) => print_capture("UIA/AX", &cap),
            None => {
                println!(
                    "[UIA/AX] No selection via native Accessibility API; trying clipboard fallback..."
                );
                match selection::capture_selection_with_fallback() {
                    Some(cap) => print_capture("FALLBACK", &cap),
                    None => println!("[FALLBACK] Nothing captured."),
                }
            }
        }
        return;
    }

    println!("read-lite selection probe started.");
    println!("Double-click or drag-select text in any app (Chrome, PDF, VS Code, WeChat/Lark).");
    println!("Press Ctrl+C in this terminal to exit.\n");

    let config = Arc::new(HookConfig::default());
    input_hook::spawn_input_listener(config, |ev| {
        if let InputEvent::SelectionGesture { x, y } = ev {
            match selection::capture_selection_native() {
                Some(cap) => print_capture(&format!("AUTO @({x},{y})"), &cap),
                None => println!("[AUTO @({x},{y})] (no UIA text selection)"),
            }
        }
    });

    // Keep main thread alive.
    loop {
        std::thread::sleep(Duration::from_secs(60));
    }
}
