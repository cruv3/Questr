use questr::config::Config;
use questr::logs;
use questr::{AppState, db, router};
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::prelude::*;
use tracing_subscriber::{EnvFilter, fmt};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let config = Config::from_env()?;

    // The console as before, plus Questr's own log file for the Logs page.
    logs::init(&config.data_dir);
    let console =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,sqlx=warn,tower_http=warn".into());
    tracing_subscriber::registry()
        .with(fmt::layer().with_filter(console))
        .with(logs::LogLayer.with_filter(filter_fn(logs::wanted)))
        .init();
    // WebSocket libraries log full frames (including sign-in inputs) at
    // trace level through the log facade. Keep native tracing configurable.
    log::set_max_level(log::LevelFilter::Debug);
    // A panic in a background task would otherwise only reach the console.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tracing::error!(target: "questr::panic", "{info}");
        default_hook(info);
    }));
    tracing::info!(data_dir = %config.data_dir.display(), "starting Questr {}", env!("CARGO_PKG_VERSION"));

    let pool = db::open(&config.database_path()).await?;
    let addr = format!("0.0.0.0:{}", config.port);
    let state = AppState::new(pool, config).await?;

    let listener = tokio::net::TcpListener::bind(&addr).await?;
    state.start().await?;
    tracing::info!(%addr, "listening");
    let events = state.events.clone();
    axum::serve(listener, router(state))
        .with_graceful_shutdown(async move {
            shutdown_signal().await;
            // Open event streams would keep the server waiting forever.
            events.close();
        })
        .await?;
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("shutting down");
}
