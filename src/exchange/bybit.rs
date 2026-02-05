use std::collections::HashMap;
use std::time::Duration;

use hmac::{Hmac, Mac};
use reqwest::Method;
use serde::Deserialize;
use sha2::Sha256;

use crate::config::{Config, Instrument};
use crate::exchange::{Exchange, Fill, OrderRequest, OrderResponse, OrderSide, OrderStatus, OrderType, ReplaceRequest};

type HmacSha256 = Hmac<Sha256>;

#[derive(Clone)]
pub struct BybitExchange {
    client: reqwest::Client,
    api_key: String,
    api_secret: String,
    base_url: String,
    instrument: Instrument,
    recv_window: String,
    max_retries: usize,
}

impl BybitExchange {
    pub fn new(config: &Config) -> Self {
        Self {
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(10))
                .build()
                .expect("reqwest client"),
            api_key: config.api_key.clone(),
            api_secret: config.api_secret.clone(),
            base_url: config.rest_url.clone(),
            instrument: config.instrument,
            recv_window: "5000".to_string(),
            max_retries: 3,
        }
    }

    fn category(&self) -> &'static str {
        match self.instrument {
            Instrument::Spot => "spot",
            Instrument::Perp => "linear",
            Instrument::Option => "option",
        }
    }

    async fn signed_request<T: for<'de> Deserialize<'de>>(
        &self,
        method: Method,
        path: &str,
        query: Option<HashMap<&str, String>>,
        body: Option<serde_json::Value>,
    ) -> anyhow::Result<T> {
        let mut attempt = 0;
        loop {
            attempt += 1;
            let ts = chrono::Utc::now().timestamp_millis().to_string();
            let recv_window = self.recv_window.clone();
            let query_string = match query {
                Some(ref q) if !q.is_empty() => {
                    serde_urlencoded::to_string(q).unwrap_or_default()
                }
                _ => String::new(),
            };
            let body_str = body
                .as_ref()
                .map(|val| val.to_string())
                .unwrap_or_default();
            let payload = if method == Method::GET {
                query_string.clone()
            } else {
                body_str.clone()
            };

            let signature = sign_payload(&self.api_secret, &ts, &self.api_key, &recv_window, &payload)?;

            let mut url = format!("{}{}", self.base_url, path);
            if method == Method::GET && !query_string.is_empty() {
                url.push('?');
                url.push_str(&query_string);
            }

            let mut request = self
                .client
                .request(method.clone(), url)
                .header("X-BAPI-API-KEY", &self.api_key)
                .header("X-BAPI-TIMESTAMP", &ts)
                .header("X-BAPI-RECV-WINDOW", &recv_window)
                .header("X-BAPI-SIGN", &signature);

            if method != Method::GET {
                request = request
                    .header("Content-Type", "application/json")
                    .body(body_str);
            }

            let response = request.send().await;
            match response {
                Ok(resp) => {
                    let status = resp.status();
                    let text = resp.text().await.unwrap_or_default();
                    if !status.is_success() {
                        if attempt >= self.max_retries {
                            return Err(anyhow::anyhow!(
                                "Bybit HTTP error {}: {}",
                                status.as_u16(),
                                text
                            ));
                        }
                        tokio::time::sleep(backoff_delay(attempt)).await;
                        continue;
                    }
                    let parsed: BybitResponse<T> = serde_json::from_str(&text)?;
                    if parsed.ret_code != 0 {
                        if attempt >= self.max_retries {
                            return Err(anyhow::anyhow!(
                                "Bybit error {}: {}",
                                parsed.ret_code,
                                parsed.ret_msg
                            ));
                        }
                        tokio::time::sleep(backoff_delay(attempt)).await;
                        continue;
                    }
                    return parsed.result.ok_or_else(|| anyhow::anyhow!("Bybit empty result"));
                }
                Err(err) => {
                    if attempt >= self.max_retries {
                        return Err(anyhow::anyhow!("Bybit request failed: {}", err));
                    }
                    tokio::time::sleep(backoff_delay(attempt)).await;
                }
            }
        }
    }
}

fn sign_payload(
    api_secret: &str,
    ts: &str,
    api_key: &str,
    recv_window: &str,
    payload: &str,
) -> anyhow::Result<String> {
    let mut mac = HmacSha256::new_from_slice(api_secret.as_bytes())?;
    let message = format!("{}{}{}{}", ts, api_key, recv_window, payload);
    mac.update(message.as_bytes());
    Ok(hex::encode(mac.finalize().into_bytes()))
}

fn backoff_delay(attempt: usize) -> Duration {
    let millis = 500u64.saturating_mul(2u64.saturating_pow((attempt - 1) as u32));
    Duration::from_millis(millis.min(5_000))
}

#[async_trait::async_trait]
impl Exchange for BybitExchange {
    async fn place_order(&self, req: OrderRequest) -> anyhow::Result<OrderResponse> {
        let symbol = req.symbol.clone();
        let client_order_id = req.client_order_id.clone();
        let body = serde_json::json!({
            "category": self.category(),
            "symbol": req.symbol,
            "side": match req.side { OrderSide::Buy => "Buy", OrderSide::Sell => "Sell" },
            "orderType": match req.order_type { OrderType::Limit => "Limit", OrderType::Market => "Market" },
            "qty": req.qty.to_string(),
            "price": req.price.map(|p| p.to_string()),
            "timeInForce": if req.post_only { "PostOnly" } else { "GTC" },
            "orderLinkId": req.client_order_id,
            "reduceOnly": req.reduce_only
        });
        let result: BybitOrderCreate = self
            .signed_request(Method::POST, "/v5/order/create", None, Some(body))
            .await?;
        Ok(OrderResponse {
            order_id: result.order_id,
            client_order_id: result.order_link_id.or(Some(client_order_id)),
            status: OrderStatus::New,
            price: req.price,
            qty: req.qty,
            side: req.side,
            symbol,
        })
    }

    async fn cancel_order(
        &self,
        symbol: &str,
        order_id: Option<&str>,
        client_order_id: Option<&str>,
    ) -> anyhow::Result<()> {
        let body = serde_json::json!({
            "category": self.category(),
            "symbol": symbol,
            "orderId": order_id,
            "orderLinkId": client_order_id
        });
        let _: BybitOrderCancel = self
            .signed_request(Method::POST, "/v5/order/cancel", None, Some(body))
            .await?;
        Ok(())
    }

    async fn replace_order(&self, req: ReplaceRequest) -> anyhow::Result<OrderResponse> {
        let body = serde_json::json!({
            "category": self.category(),
            "symbol": req.symbol,
            "orderId": req.order_id,
            "orderLinkId": req.client_order_id,
            "price": req.new_price.map(|p| p.to_string()),
            "qty": req.new_qty.map(|q| q.to_string()),
        });
        let result: BybitOrderCreate = self
            .signed_request(Method::POST, "/v5/order/amend", None, Some(body))
            .await?;
        Ok(OrderResponse {
            order_id: result.order_id,
            client_order_id: result.order_link_id,
            status: OrderStatus::Open,
            price: req.new_price,
            qty: req.new_qty.unwrap_or_default(),
            side: req.side,
            symbol: req.symbol,
        })
    }

    async fn get_open_orders(&self, symbol: &str) -> anyhow::Result<Vec<OrderResponse>> {
        let mut query = HashMap::new();
        query.insert("category", self.category().to_string());
        query.insert("symbol", symbol.to_string());

        let result: BybitListResult<BybitOrderInfo> = self
            .signed_request(Method::GET, "/v5/order/realtime", Some(query), None)
            .await?;

        Ok(result
            .list
            .into_iter()
            .filter_map(|info| map_order_info(info, symbol))
            .collect())
    }

    async fn get_recent_fills(
        &self,
        symbol: &str,
        _since_ts: Option<i64>,
    ) -> anyhow::Result<Vec<Fill>> {
        let mut query = HashMap::new();
        query.insert("category", self.category().to_string());
        query.insert("symbol", symbol.to_string());
        query.insert("limit", "50".to_string());

        let result: BybitListResult<BybitExecutionInfo> = self
            .signed_request(Method::GET, "/v5/execution/list", Some(query), None)
            .await?;

        Ok(result
            .list
            .into_iter()
            .filter_map(|info| map_execution_info(info, symbol))
            .collect())
    }

    async fn cancel_all(&self, symbol: &str) -> anyhow::Result<()> {
        let body = serde_json::json!({
            "category": self.category(),
            "symbol": symbol,
        });
        let _: BybitOrderCancel = self
            .signed_request(Method::POST, "/v5/order/cancel-all", None, Some(body))
            .await?;
        Ok(())
    }
}

#[derive(Debug, Deserialize)]
struct BybitResponse<T> {
    #[serde(rename = "retCode")]
    ret_code: i64,
    #[serde(rename = "retMsg")]
    ret_msg: String,
    result: Option<T>,
}

#[derive(Debug, Deserialize)]
struct BybitOrderCreate {
    #[serde(rename = "orderId")]
    order_id: String,
    #[serde(rename = "orderLinkId")]
    order_link_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct BybitOrderCancel {
    #[serde(rename = "orderId")]
    _order_id: Option<String>,
    #[serde(rename = "orderLinkId")]
    _order_link_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct BybitListResult<T> {
    list: Vec<T>,
}

#[derive(Debug, Deserialize)]
struct BybitOrderInfo {
    #[serde(rename = "orderId")]
    order_id: String,
    #[serde(rename = "orderLinkId")]
    order_link_id: Option<String>,
    price: Option<String>,
    qty: Option<String>,
    side: Option<String>,
    #[serde(rename = "orderStatus")]
    order_status: Option<String>,
}

#[derive(Debug, Deserialize)]
struct BybitExecutionInfo {
    #[serde(rename = "execId")]
    exec_id: String,
    #[serde(rename = "orderId")]
    order_id: String,
    #[serde(rename = "orderLinkId")]
    order_link_id: Option<String>,
    #[serde(rename = "execPrice")]
    exec_price: String,
    #[serde(rename = "execQty")]
    exec_qty: String,
    side: String,
    #[serde(rename = "isMaker")]
    is_maker: Option<bool>,
    #[serde(rename = "execTime")]
    exec_time: Option<String>,
    symbol: Option<String>,
}

fn map_order_info(info: BybitOrderInfo, symbol: &str) -> Option<OrderResponse> {
    let side = match info.side.as_deref()? {
        "Buy" => OrderSide::Buy,
        "Sell" => OrderSide::Sell,
        _ => return None,
    };
    let status = match info.order_status.as_deref().unwrap_or("New") {
        "New" => OrderStatus::New,
        "Created" | "PartiallyFilled" | "PartiallyFilledCanceled" => OrderStatus::PartiallyFilled,
        "Filled" => OrderStatus::Filled,
        "Cancelled" | "Canceled" => OrderStatus::Canceled,
        "Rejected" => OrderStatus::Rejected,
        _ => OrderStatus::Open,
    };
    let price = info.price.as_deref().and_then(|p| p.parse::<f64>().ok());
    let qty = info
        .qty
        .as_deref()
        .and_then(|q| q.parse::<f64>().ok())
        .unwrap_or(0.0);

    Some(OrderResponse {
        order_id: info.order_id,
        client_order_id: info.order_link_id,
        status,
        price,
        qty,
        side,
        symbol: symbol.to_string(),
    })
}

fn map_execution_info(info: BybitExecutionInfo, fallback_symbol: &str) -> Option<Fill> {
    let side = match info.side.as_str() {
        "Buy" => OrderSide::Buy,
        "Sell" => OrderSide::Sell,
        _ => return None,
    };
    let price = info.exec_price.parse::<f64>().ok()?;
    let qty = info.exec_qty.parse::<f64>().ok()?;
    let ts = info
        .exec_time
        .as_deref()
        .and_then(|t| t.parse::<i64>().ok())
        .unwrap_or_else(|| chrono::Utc::now().timestamp_millis());

    Some(Fill {
        trade_id: info.exec_id,
        order_id: info.order_id,
        client_order_id: info.order_link_id,
        symbol: info.symbol.unwrap_or_else(|| fallback_symbol.to_string()),
        side,
        price,
        qty,
        maker: info.is_maker.unwrap_or(false),
        ts,
    })
}
