use anyhow::Result;
use tracing_subscriber::EnvFilter;

fn init_tracing() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env().add_directive("info".parse()?))
        .init();
    Ok(())
}

fn run_console() -> Result<()> {
    init_tracing()?;
    let rt = tokio::runtime::Runtime::new()?;
    rt.block_on(botflow_app::run_server())
}

#[cfg(windows)]
mod win_service {
    use super::*;
    use std::ffi::OsString;
    use std::sync::mpsc;
    use std::time::Duration;
    use windows_service::{
        define_windows_service,
        service::{
            ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus,
            ServiceType,
        },
        service_control_handler::{self, ServiceControlHandlerResult},
        service_dispatcher,
    };

    const SERVICE_NAME: &str = "BotFlowServer";

    define_windows_service!(ffi_service_main, service_main);

    pub fn dispatch() -> windows_service::Result<()> {
        service_dispatcher::start(SERVICE_NAME, ffi_service_main)
    }

    fn service_main(_args: Vec<OsString>) {
        if let Err(e) = run_service() {
            eprintln!("Otto1890 Flow Server service failed: {e:#}");
        }
    }

    fn run_service() -> Result<()> {
        init_tracing()?;

        let (shutdown_tx, shutdown_rx) = mpsc::channel::<()>();

        let status_handle = service_control_handler::register(SERVICE_NAME, move |event| {
            match event {
                ServiceControl::Stop | ServiceControl::Shutdown => {
                    let _ = shutdown_tx.send(());
                    ServiceControlHandlerResult::NoError
                }
                ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
                _ => ServiceControlHandlerResult::NotImplemented,
            }
        })?;

        status_handle.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: ServiceState::Running,
            controls_accepted: ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN,
            exit_code: ServiceExitCode::Win32(0),
            checkpoint: 0,
            wait_hint: Duration::default(),
            process_id: None,
        })?;

        let rt = tokio::runtime::Runtime::new()?;
        let server = rt.spawn(async { botflow_app::run_server().await });

        let _ = shutdown_rx.recv();
        server.abort();
        let _ = rt.block_on(server);

        status_handle.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: ServiceState::Stopped,
            controls_accepted: ServiceControlAccept::empty(),
            exit_code: ServiceExitCode::Win32(0),
            checkpoint: 0,
            wait_hint: Duration::default(),
            process_id: None,
        })?;

        Ok(())
    }

    /// Win32 ERROR_FAILED_SERVICE_CONTROLLER_CONNECT — not started by SCM.
    pub fn is_console_launch(err: &windows_service::Error) -> bool {
        match err {
            windows_service::Error::Winapi(e) => e.raw_os_error() == Some(1063),
            _ => false,
        }
    }
}

#[cfg(windows)]
fn main() -> Result<()> {
    // Prefer console when explicitly requested (Start Menu shortcut / debugging).
    if std::env::args().any(|a| a == "--console") {
        return run_console();
    }

    match win_service::dispatch() {
        Ok(()) => Ok(()),
        Err(ref e) if win_service::is_console_launch(e) => run_console(),
        Err(e) => Err(e.into()),
    }
}

#[cfg(not(windows))]
fn main() -> Result<()> {
    run_console()
}
