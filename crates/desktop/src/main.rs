#![cfg_attr(
    all(feature = "desktop", not(debug_assertions)),
    windows_subsystem = "windows"
)]

use anyhow::Result;

mod api;
mod app;
mod chart_assets;
mod clipboard;
mod components;
mod credentials_rules;
mod roles;
mod format_code;
mod codemirror_assets;
mod platform_sleep;
mod styles;
mod theme;

#[cfg(feature = "desktop")]
mod desktop_main {
    use super::*;
    use std::io::{self, Write};
    use tracing_subscriber::{fmt::MakeWriter, EnvFilter};

    /// Windows + piped stdio (`dx serve`): a closed stderr turns `eprintln!` into
    /// `failed printing to stderr: The pipe is being closed. (os error 232)`.
    fn is_broken_pipe(err: &io::Error) -> bool {
        matches!(
            err.kind(),
            io::ErrorKind::BrokenPipe | io::ErrorKind::UnexpectedEof
        ) || matches!(err.raw_os_error(), Some(232 | 109))
    }

    fn safe_stderr_write(bytes: &[u8]) {
        let mut out = io::stderr().lock();
        if let Err(e) = out.write_all(bytes) {
            if !is_broken_pipe(&e) {
                let _ = writeln!(io::stdout().lock(), "stderr write failed: {e}");
            }
        }
    }

    fn install_safe_panic_hook() {
        std::panic::set_hook(Box::new(|info| {
            let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = info.payload().downcast_ref::<String>() {
                s.clone()
            } else {
                "Box<dyn Any>".into()
            };
            if payload.contains("failed printing to stderr")
                || payload.contains("The pipe is being closed")
                || payload.contains("os error 232")
                || payload.contains("Broken pipe")
            {
                return;
            }
            let loc = info
                .location()
                .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
                .unwrap_or_else(|| "<unknown>".into());
            safe_stderr_write(format!("panic at {loc}: {payload}\n").as_bytes());
        }));
    }

    #[derive(Clone, Debug)]
    struct ResilientStdio;

    struct ResilientWriter {
        inner: io::Stderr,
    }

    impl Write for ResilientWriter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            match self.inner.write(buf) {
                Err(e) if is_broken_pipe(&e) => Ok(buf.len()),
                other => other,
            }
        }

        fn flush(&mut self) -> io::Result<()> {
            match self.inner.flush() {
                Err(e) if is_broken_pipe(&e) => Ok(()),
                other => other,
            }
        }
    }

    impl<'a> MakeWriter<'a> for ResilientStdio {
        type Writer = ResilientWriter;

        fn make_writer(&'a self) -> Self::Writer {
            ResilientWriter {
                inner: io::stderr(),
            }
        }
    }

    pub fn run() -> Result<()> {
        install_safe_panic_hook();

        let _ = tracing_subscriber::fmt()
            .with_env_filter(
                EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| EnvFilter::new("info,botflow_desktop=info")),
            )
            .with_writer(ResilientStdio)
            .try_init();

        if std::env::var_os("HOST").is_none() {
            unsafe { std::env::set_var("HOST", "127.0.0.1") };
        }
        if std::env::var_os("PORT").is_none() {
            unsafe { std::env::set_var("PORT", "8788") };
        }
        // Desktop studio always shows the login screen (ignore inherited BOTFLOW_AUTH_DISABLED=1).
        unsafe { std::env::set_var("BOTFLOW_AUTH_DISABLED", "0") };
        if std::env::var_os("HTTP_ALLOW_PRIVATE").is_none() {
            unsafe { std::env::set_var("HTTP_ALLOW_PRIVATE", "true") };
        }

        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;

        api::set_runtime_handle(rt.handle().clone());

        let (addr, _handle) = rt.block_on(async {
            let (addr, handle) = botflow_app::spawn_server().await?;
            Ok::<_, anyhow::Error>((addr, handle))
        })?;

        let url = format!("http://{addr}");
        api::set_base_url(&url);
        tracing::info!(%url, "Otto1890 Flow engine ready — launching Dioxus studio");

        for _ in 0..50 {
            if std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(100))
                .is_ok()
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }

        std::mem::forget(rt);

        const CONTEXT_MENU_SCRIPT: &str = r#"
<script>
(function () {
  function allowsSpellSuggestions(el) {
    if (!el || el.nodeType !== 1 || !el.closest) return false;
    var host = el.closest("textarea, input, [contenteditable=true]");
    if (!host) return false;
    if (host.spellcheck === false) return false;
    var tag = (host.tagName || "").toLowerCase();
    if (tag === "textarea") return true;
    if (tag === "input") {
      var type = (host.getAttribute("type") || "text").toLowerCase();
      return type === "text" || type === "search" || type === "email" ||
             type === "url" || type === "tel" || type === "password" || type === "";
    }
    return !!host.isContentEditable;
  }
  document.addEventListener("contextmenu", function (e) {
    if (!allowsSpellSuggestions(e.target)) e.preventDefault();
  }, false);
})();
</script>
"#;

        let mut desktop_cfg = dioxus::desktop::Config::new().with_window(
            dioxus::desktop::WindowBuilder::new()
                .with_title("Otto1890 Flow")
                .with_inner_size(dioxus::desktop::LogicalSize::new(1440.0, 900.0))
                .with_min_inner_size(dioxus::desktop::LogicalSize::new(1100.0, 700.0))
                .with_position(dioxus::desktop::LogicalPosition::new(80.0, 80.0)),
        );
        if let Ok(icon) = dioxus::desktop::icon_from_memory::<dioxus::desktop::tao::window::Icon>(
            include_bytes!("../assets/icon.png"),
        ) {
            desktop_cfg = desktop_cfg.with_icon(icon);
        }
        let desktop_cfg = desktop_cfg
            .with_on_window(|window, _vdom| {
                let Some(monitor) = window.primary_monitor() else {
                    return;
                };
                let mon_pos = monitor.position();
                let mon_size = monitor.size();
                let win_size = window.outer_size();
                let x = mon_pos.x
                    + ((mon_size.width as i32 - win_size.width as i32) / 2).max(0);
                let y = mon_pos.y
                    + ((mon_size.height as i32 - win_size.height as i32) / 2).max(0);
                window.set_outer_position(dioxus::desktop::tao::dpi::PhysicalPosition::new(x, y));
            })
            .with_disable_context_menu(false)
            .with_custom_head(CONTEXT_MENU_SCRIPT.to_string())
            .with_disable_drag_drop_handler(true);
        let desktop_cfg = crate::codemirror_assets::with_config(desktop_cfg);

        dioxus::LaunchBuilder::desktop()
            .with_cfg(desktop_cfg)
            .launch(app::App);

        Ok(())
    }
}

#[cfg(feature = "web")]
mod web_main {
    use super::*;

    fn resolve_api_base() -> String {
        // Compile-time override: BOTFLOW_API_URL=http://127.0.0.1:8788 dx serve --web ...
        if let Some(url) = option_env!("BOTFLOW_API_URL") {
            if !url.trim().is_empty() {
                return url.trim_end_matches('/').to_string();
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            if let Some(window) = web_sys::window() {
                if let Ok(Some(storage)) = window.local_storage() {
                    if let Ok(Some(url)) = storage.get_item("botflow.apiBase") {
                        if !url.trim().is_empty() {
                            return url.trim_end_matches('/').to_string();
                        }
                    }
                }
                if let Some(document) = window.document() {
                    if let Ok(Some(meta)) = document.query_selector("meta[name='botflow-api']") {
                        if let Some(url) = meta.get_attribute("content") {
                            if !url.trim().is_empty() {
                                return url.trim_end_matches('/').to_string();
                            }
                        }
                    }
                }
            }
        }
        "http://127.0.0.1:8788".into()
    }

    /// `tracing_subscriber` default writer targets stderr; on `wasm32-unknown-unknown`
    /// that path is unimplemented and panics with `RuntimeError: unreachable`.
    #[cfg(target_arch = "wasm32")]
    fn init_tracing() {
        use std::io::Write;
        use tracing_subscriber::fmt::MakeWriter;

        #[derive(Clone, Debug)]
        struct ConsoleWriter;

        impl Write for ConsoleWriter {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                let text = String::from_utf8_lossy(buf);
                let trimmed = text.trim_end();
                if !trimmed.is_empty() {
                    web_sys::console::log_1(&trimmed.into());
                }
                Ok(buf.len())
            }

            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        impl<'a> MakeWriter<'a> for ConsoleWriter {
            type Writer = ConsoleWriter;

            fn make_writer(&'a self) -> Self::Writer {
                ConsoleWriter
            }
        }

        std::panic::set_hook(Box::new(|info| {
            web_sys::console::error_1(&info.to_string().into());
        }));

        let _ = tracing_subscriber::fmt()
            .with_ansi(false)
            .without_time()
            .with_writer(ConsoleWriter)
            .try_init();
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn init_tracing() {
        let _ = tracing_subscriber::fmt().try_init();
    }

    pub fn run() -> Result<()> {
        init_tracing();
        let url = resolve_api_base();
        api::set_base_url(&url);
        tracing::info!(%url, "Otto1890 Flow web studio → engine");

        // Dioxus CLI's "Your app is being rebuilt" toast often sticks on Windows
        // and blocks every click (flows look "stuck loading"). Strip it on boot.
        #[cfg(target_arch = "wasm32")]
        {
            let _ = js_sys::Function::new_no_args(include_str!(
                "../assets/strip-dx-rebuild-toast.js"
            ))
            .call0(&wasm_bindgen::JsValue::NULL);
        }

        dioxus::LaunchBuilder::web().launch(app::App);
        Ok(())
    }
}

fn main() -> Result<()> {
    #[cfg(feature = "desktop")]
    {
        return desktop_main::run();
    }
    #[cfg(all(feature = "web", not(feature = "desktop")))]
    {
        return web_main::run();
    }
    #[cfg(all(not(feature = "desktop"), not(feature = "web")))]
    {
        compile_error!("Enable feature `desktop` or `web`");
    }
}
