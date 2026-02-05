use std::time::Duration;

use async_trait::async_trait;
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use tokio::sync::mpsc;
use tokio_tungstenite::{connect_async, tungstenite::Message};
use tokio_util::sync::CancellationToken;

use crate::config::Instrument;
use crate::md::orderbook::{Level, MarketDataEvent, Side};

use super::MarketDataSource;

pub struct BybitWsSource {
    url: String,
    symbol: String,
}

impl BybitWsSource {
    pub fn new(base_url: &str, instrument: Instrument, symbol: &str) -> Self {
        let category = match instrument {
            Instrument::Spot => "spot",
            Instrument::Perp => "linear",
            Instrument::Option => "option",
        };
        let url = format!("{}/{}", base_url.trim_end_matches('/'), category);
        Self {
            url,
            symbol: symbol.to_string(),
        }
    }
}

#[async_trait]
impl MarketDataSource for BybitWsSource {
    async fn run(
        self: Box<Self>,
        tx: mpsc::Sender<MarketDataEvent>,
        shutdown: CancellationToken,
    ) -> anyhow::Result<()> {
        let mut backoff = Duration::from_secs(1);
        loop {
            if shutdown.is_cancelled() {
                break;
            }

            match connect_async(&self.url).await {
                Ok((ws_stream, _)) => {
                    tracing::info!(
                        event = "WS_CONNECTED",
                        url = %self.url,
                        symbol = %self.symbol
                    );
                    backoff = Duration::from_secs(1);
                    if let Err(err) =
                        handle_connection(ws_stream, &self.symbol, &tx, &shutdown).await
                    {
                        tracing::warn!(event = "WS_DISCONNECTED", error = %err);
                    }
                }
                Err(err) => {
                    tracing::warn!(event = "WS_CONNECT_ERROR", error = %err);
                }
            }

            if shutdown.is_cancelled() {
                break;
            }
            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(Duration::from_secs(30));
        }
        Ok(())
    }
}

async fn handle_connection(
    ws_stream: tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
    symbol: &str,
    tx: &mpsc::Sender<MarketDataEvent>,
    shutdown: &CancellationToken,
) -> anyhow::Result<()> {
    let (mut ws_write, mut ws_read) = ws_stream.split();

    let subscribe = serde_json::json!({
        "op": "subscribe",
        "args": [
            format!("orderbook.50.{}", symbol),
            format!("publicTrade.{}", symbol)
        ]
    });
    ws_write
        .send(Message::Text(subscribe.to_string()))
        .await?;

    let mut ping_interval = tokio::time::interval(Duration::from_secs(20));

    loop {
        tokio::select! {
            _ = shutdown.cancelled() => {
                let _ = ws_write.send(Message::Close(None)).await;
                break;
            }
            _ = ping_interval.tick() => {
                let ping = serde_json::json!({ "op": "ping" });
                let _ = ws_write.send(Message::Text(ping.to_string())).await;
            }
            msg = ws_read.next() => {
                match msg {
                    Some(Ok(Message::Text(text))) => {
                        if let Some(event) = parse_event(&text) {
                            if tx.send(event).await.is_err() {
                                break;
                            }
                        } else if let Some(events) = parse_trade_events(&text) {
                            for event in events {
                                if tx.send(event).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                    Some(Ok(Message::Ping(_))) => {
                        let _ = ws_write.send(Message::Pong(Vec::new())).await;
                    }
                    Some(Ok(Message::Pong(_))) => {}
                    Some(Ok(Message::Close(_))) => break,
                    Some(Ok(_)) => {}
                    Some(Err(err)) => return Err(anyhow::anyhow!(err)),
                    None => break,
                }
            }
        }
    }

    Ok(())
}

fn parse_event(text: &str) -> Option<MarketDataEvent> {
    let value: Value = serde_json::from_str(text).ok()?;
    if value.get("op").and_then(|op| op.as_str()) == Some("pong") {
        return None;
    }
    let topic = value.get("topic").and_then(|t| t.as_str())?;
    if !topic.starts_with("orderbook") {
        return None;
    }
    let data = value.get("data")?;
    let ts = value
        .get("ts")
        .and_then(parse_i64)
        .or_else(|| data.get("ts").and_then(parse_i64))
        .unwrap_or_else(now_ms);
    let bids = parse_levels(data.get("b").or_else(|| data.get("bids")))?;
    let asks = parse_levels(data.get("a").or_else(|| data.get("asks")))?;
    let update_type = value
        .get("type")
        .and_then(|t| t.as_str())
        .unwrap_or("delta");
    if update_type.eq_ignore_ascii_case("snapshot") {
        Some(MarketDataEvent::OrderBookSnapshot { ts, bids, asks })
    } else {
        Some(MarketDataEvent::OrderBookDelta { ts, bids, asks })
    }
}

fn parse_trade_events(text: &str) -> Option<Vec<MarketDataEvent>> {
    let value: Value = serde_json::from_str(text).ok()?;
    let topic = value.get("topic").and_then(|t| t.as_str())?;
    if !topic.contains("publicTrade") && !topic.contains("trade") {
        return None;
    }
    let data = value.get("data")?;
    let mut events = Vec::new();
    if let Some(arr) = data.as_array() {
        for item in arr {
            if let Some(event) = parse_trade(item) {
                events.push(event);
            }
        }
    } else if let Some(event) = parse_trade(data) {
        events.push(event);
    }
    Some(events)
}

fn parse_trade(value: &Value) -> Option<MarketDataEvent> {
    let ts = value
        .get("T")
        .and_then(parse_i64)
        .or_else(|| value.get("ts").and_then(parse_i64))
        .unwrap_or_else(now_ms);
    let price = value
        .get("p")
        .and_then(parse_f64)
        .or_else(|| value.get("price").and_then(parse_f64))?;
    let qty = value
        .get("v")
        .and_then(parse_f64)
        .or_else(|| value.get("size").and_then(parse_f64))
        .or_else(|| value.get("qty").and_then(parse_f64))?;
    let side_str = value
        .get("S")
        .and_then(|s| s.as_str())
        .or_else(|| value.get("side").and_then(|s| s.as_str()))
        .unwrap_or("Buy");
    let side = if side_str.eq_ignore_ascii_case("buy") {
        Side::Buy
    } else {
        Side::Sell
    };
    Some(MarketDataEvent::Trade { ts, price, qty, side })
}

fn parse_levels(value: Option<&Value>) -> Option<Vec<Level>> {
    let value = value?;
    let mut out = Vec::new();
    if let Some(arr) = value.as_array() {
        for item in arr {
            if let Some(level) = parse_level(item) {
                out.push(level);
            }
        }
    }
    Some(out)
}

fn parse_level(value: &Value) -> Option<Level> {
    if let Some(arr) = value.as_array() {
        if arr.len() < 2 {
            return None;
        }
        let price = parse_f64(&arr[0])?;
        let size = parse_f64(&arr[1])?;
        return Some(Level { price, size });
    }
    if let Some(obj) = value.as_object() {
        let price = obj
            .get("price")
            .and_then(parse_f64)
            .or_else(|| obj.get("p").and_then(parse_f64))?;
        let size = obj
            .get("size")
            .and_then(parse_f64)
            .or_else(|| obj.get("s").and_then(parse_f64))
            .or_else(|| obj.get("qty").and_then(parse_f64))?;
        return Some(Level { price, size });
    }
    None
}

fn parse_f64(value: &Value) -> Option<f64> {
    if let Some(f) = value.as_f64() {
        Some(f)
    } else if let Some(s) = value.as_str() {
        s.parse::<f64>().ok()
    } else {
        None
    }
}

fn parse_i64(value: &Value) -> Option<i64> {
    if let Some(i) = value.as_i64() {
        Some(i)
    } else if let Some(s) = value.as_str() {
        s.parse::<i64>().ok()
    } else {
        None
    }
}

fn now_ms() -> i64 {
    let now = chrono::Utc::now();
    now.timestamp_millis()
}
