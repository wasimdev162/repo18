use std::path::PathBuf;
use std::time::Duration;

use async_trait::async_trait;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::md::orderbook::MarketDataEvent;

use super::MarketDataSource;

pub struct ReplayMarketDataSource {
    path: PathBuf,
    speed: f64,
}

impl ReplayMarketDataSource {
    pub fn new(path: PathBuf) -> Self {
        Self { path, speed: 1.0 }
    }

    pub fn with_speed(path: PathBuf, speed: f64) -> Self {
        Self {
            path,
            speed: speed.max(0.1),
        }
    }
}

#[async_trait]
impl MarketDataSource for ReplayMarketDataSource {
    async fn run(
        self: Box<Self>,
        tx: mpsc::Sender<MarketDataEvent>,
        shutdown: CancellationToken,
    ) -> anyhow::Result<()> {
        let file = tokio::fs::File::open(&self.path).await?;
        let reader = BufReader::new(file);
        let mut lines = reader.lines();
        let mut last_ts: Option<i64> = None;

        while let Some(line) = lines.next_line().await? {
            if shutdown.is_cancelled() {
                break;
            }
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let event: MarketDataEvent = serde_json::from_str(line)?;
            let ts = event.ts();

            if let Some(prev) = last_ts {
                let diff_ms = ((ts - prev) as f64 / self.speed) as i64;
                if diff_ms > 0 {
                    tokio::time::sleep(Duration::from_millis(diff_ms as u64)).await;
                }
            }
            last_ts = Some(ts);

            if tx.send(event).await.is_err() {
                break;
            }
        }

        Ok(())
    }
}
