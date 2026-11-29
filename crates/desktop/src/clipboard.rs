//! System clipboard helpers for the desktop studio.
//!
//! `navigator.clipboard` is unreliable in WebView2 (permissions / user-gesture),
//! so we write through the OS clipboard API instead.

pub fn copy_text(text: &str) -> bool {
    match arboard::Clipboard::new().and_then(|mut cb| cb.set_text(text.to_string())) {
        Ok(()) => true,
        Err(err) => {
            tracing::warn!(error = %err, "clipboard copy failed");
            false
        }
    }
}
