use std::time::Duration;

use crate::config::Config;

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

    if config.run_seconds > 0 {
        tokio::time::sleep(Duration::from_secs(config.run_seconds)).await;
    }

    Ok(())
}
