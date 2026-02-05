use bybit_hft_execution::app;
use bybit_hft_execution::config::Config;
use bybit_hft_execution::logging::init_logging;
use uuid::Uuid;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let config = Config::from_env_and_cli()?;
    let run_id = Uuid::new_v4().to_string();
    let _guards = init_logging(&run_id, &config.log_dir)?;

    tracing::info!(
        event = "RUN_START",
        run_id = %run_id,
        mode = %config.mode,
        instrument = %config.instrument,
        symbol = %config.symbol,
        run_seconds = config.run_seconds,
        report = config.report
    );

    app::run(config, run_id.clone()).await?;

    tracing::info!(event = "RUN_COMPLETE", run_id = %run_id);
    Ok(())
}
