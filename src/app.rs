use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::config::Config;
use crate::md::start_market_data;

pub async fn run(config: Config, run_id: String) -> anyhow::Result<()> {
    tracing::info!(
        event = "CONFIG_LOADED",
        run_id = %run_id,
        mode = %config.mode,
        instrument = %config.instrument,
        symbol = %config.symbol,
        symbol_exchange = %config.symbol_exchange,
        run_seconds = config.run_seconds,
        report = config.report
    );

    let shutdown = CancellationToken::new();
    let md_handle = start_market_data(&config, &run_id, shutdown.clone()).await?;

    let run_duration = Duration::from_secs(config.run_seconds);
    if run_duration.as_secs() > 0 {
        tokio::select! {
            _ = tokio::time::sleep(run_duration) => {},
            _ = tokio::signal::ctrl_c() => {
                tracing::info!(event = "SHUTDOWN_SIGNAL", run_id = %run_id);
            }
        }
    }

    shutdown.cancel();

    for task in md_handle.tasks {
        let _ = task.await;
    }

    Ok(())
}
