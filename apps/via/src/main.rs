use std::process::ExitCode;

use via::config::Config;
use via::oidc::Provider;
use via::store::Store;

#[tokio::main]
async fn main() -> ExitCode {
    match serve().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("via: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn serve() -> Result<(), String> {
    let config = Config::from_env()?;
    let store = Store::open(&config.data_dir).map_err(|error| {
        format!(
            "cannot open the database in {}: {error}",
            config.data_dir.display()
        )
    })?;
    let provider = Provider::new(&config)?;
    let listener = tokio::net::TcpListener::bind(config.listen)
        .await
        .map_err(|error| format!("cannot listen on {}: {error}", config.listen))?;
    eprintln!(
        "via: serving {} on {}, signing in with {}",
        config.public_url, config.listen, config.issuer
    );
    axum::serve(listener, via::web::router(config, store, provider))
        .with_graceful_shutdown(stop())
        .await
        .map_err(|error| error.to_string())
}

/// Resolves when the service is asked to stop, so that requests being
/// answered are finished first.
async fn stop() {
    use tokio::signal::unix::{SignalKind, signal};

    let mut terminate = signal(SignalKind::terminate()).ok();
    let terminated = async {
        match terminate.as_mut() {
            Some(signal) => signal.recv().await,
            None => std::future::pending().await,
        }
    };
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = terminated => {}
    }
}
