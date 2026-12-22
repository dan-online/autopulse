//! automated scanning tool that integrates widely-used media management services with various media servers for seamless media organization
//!
//! ## Quick docs
//!
//! - **[Settings](autopulse_service::settings)**: Settings handler
//!   - **[Triggers](autopulse_service::settings::triggers)**: Create triggers that will be executed by a service when a certain event occurs
//!   - **[Targets](autopulse_service::settings::targets)**: Create targets that will be scanned by a service
//!   - **[Webhooks](autopulse_service::settings::webhooks)**: Send webhooks to services to notify them of an event
//! - **[Database](autopulse_database::conn::AnyConnection)**: Database handler
//!
//! ## About
#![doc = include_str!("../README.md")]

use anyhow::Context;
use autopulse_database::conn::{close_pool, get_conn, get_pool, AnyConnection};
use autopulse_server::get_server;
use autopulse_service::manager::PulseManager;
use autopulse_service::settings::{opts::Opts, Settings};
use autopulse_utils::tracing_appender::non_blocking::WorkerGuard;
use autopulse_utils::{setup_logs, Rotation};
use clap::Parser;
use std::process::ExitCode;
use tracing::{debug, error, info, warn};

/// Arguments for CLI
///
/// ```
/// $ autopulse --help
/// ```
#[derive(Parser, Debug)]
#[command(version, about, long_about = None)]
pub struct Args {
    /// Location of configuration file
    #[arg(short, long)]
    pub config: Option<String>,
}

fn on_shutdown() -> tokio::task::JoinHandle<anyhow::Result<()>> {
    tokio::spawn(async move {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{signal, SignalKind};

            let mut sigterm = signal(SignalKind::terminate())?;
            let mut sigint = signal(SignalKind::interrupt())?;

            tokio::select! {
                _ = sigterm.recv() => {
                    debug!("Received SIGTERM");
                }
                _ = sigint.recv() => {
                    debug!("Received SIGINT");
                }
            }
        }

        #[cfg(windows)]
        {
            use tokio::signal::ctrl_c;

            let ctrl_c = ctrl_c();

            tokio::select! {
                _ = ctrl_c => {
                    debug!("Received Ctrl+C");
                }
            }
        }

        info!("💤 shutting down...");

        Ok(())
    })
}

#[doc(hidden)]
#[tokio::main]
async fn run(settings: Settings, _guard: Option<WorkerGuard>) -> anyhow::Result<()> {
    let hostname = settings.app.hostname.clone();
    let port = settings.app.port;
    let database_url = settings.app.database_url.clone();

    let pool = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
        AnyConnection::pre_init(&database_url)?;
        let pool = get_pool(&database_url)?;
        get_conn(&pool)?
            .migrate()
            .context("failed to run migrations")?;
        Ok(pool)
    })
    .await??;

    let manager = PulseManager::new(settings, pool);

    if manager.settings.auth.is_default_credentials() {
        warn!("using default credentials (admin/password), change them in your config");
    }

    let handle_events_task = manager.start();
    let handle_webhooks_task = manager.start_webhooks();
    let handle_notify_task = manager.start_notify();

    let server = get_server(&hostname, &port, manager.clone()).await?;

    info!("🚀 listening on {}:{}", hostname, port);

    tokio::select! {
        res = on_shutdown() => {
            res??;
        }
        res = handle_events_task => {
            res?;
        }
        res = handle_webhooks_task => {
            res?;
        }
        res = handle_notify_task => {
            res?;
        }
        res = server => {
            res?;
        }
    }

    let pool = manager.pool.clone();
    tokio::task::spawn_blocking(move || close_pool(&pool)).await?;

    Ok(())
}

#[doc(hidden)]
fn setup() -> anyhow::Result<(Settings, Option<WorkerGuard>)> {
    let args = Args::parse();

    let loaded = Settings::get_settings(args.config).context("failed to load settings");

    match loaded {
        Ok(loaded) => {
            let log_file_rollover = Rotation::from(&loaded.settings.opts.log_file_rollover);
            let guard = setup_logs(
                &loaded.settings.app.log_level,
                &loaded.settings.opts.log_file,
                &log_file_rollover,
                loaded.settings.opts.log_file_max_files,
                loaded.settings.app.api_logging,
            )?;
            loaded.log_diagnostics();

            Ok((loaded.settings, guard))
        }
        Err(e) => {
            setup_logs(
                &autopulse_utils::LogLevel::Info,
                &None,
                &Rotation::NEVER,
                Opts::default().log_file_max_files,
                false,
            )?;

            Err(e)
        }
    }
}

#[doc(hidden)]
pub fn main() -> ExitCode {
    let result = setup().and_then(|(settings, guard)| {
        info!("💫 autopulse v{} starting up...", env!("CARGO_PKG_VERSION"));
        settings.log_summary();
        run(settings, guard)
    });

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            error!("{e:?}");
            ExitCode::FAILURE
        }
    }
}
