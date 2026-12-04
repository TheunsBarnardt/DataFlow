//! Clipboard helpers for the studio.
//!
//! Desktop uses the OS clipboard (`arboard`) because `navigator.clipboard` is
//! unreliable in WebView2. Web uses the browser Clipboard API.

#[cfg(feature = "desktop")]
pub fn copy_text(text: &str) -> bool {
    match arboard::Clipboard::new().and_then(|mut cb| cb.set_text(text.to_string())) {
        Ok(()) => true,
        Err(err) => {
            tracing::warn!(error = %err, "clipboard copy failed");
            false
        }
    }
}

#[cfg(feature = "web")]
pub fn copy_text(text: &str) -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        if web_sys::window().is_none() {
            return false;
        }
        // Fire-and-forget; UI already shows a "copied" affordance on the gesture path.
        let quoted = serde_json::to_string(text).unwrap_or_else(|_| "\"\"".into());
        let js = format!("navigator.clipboard && navigator.clipboard.writeText({quoted})");
        match js_sys::eval(&js) {
            Ok(_) => true,
            Err(err) => {
                tracing::warn!(?err, "clipboard copy failed (web)");
                false
            }
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = text;
        false
    }
}
