pub mod bybit;
pub mod mock;

use std::fmt;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum OrderSide {
    Buy,
    Sell,
}

impl fmt::Display for OrderSide {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OrderSide::Buy => write!(f, "buy"),
            OrderSide::Sell => write!(f, "sell"),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OrderType {
    Limit,
    Market,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum OrderStatus {
    New,
    Open,
    PartiallyFilled,
    Filled,
    Canceled,
    Rejected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrderRequest {
    pub symbol: String,
    pub side: OrderSide,
    pub qty: f64,
    pub price: Option<f64>,
    pub order_type: OrderType,
    pub post_only: bool,
    pub client_order_id: String,
    pub reduce_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplaceRequest {
    pub symbol: String,
    pub order_id: Option<String>,
    pub client_order_id: Option<String>,
    pub new_price: Option<f64>,
    pub new_qty: Option<f64>,
    pub side: OrderSide,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrderResponse {
    pub order_id: String,
    pub client_order_id: Option<String>,
    pub status: OrderStatus,
    pub price: Option<f64>,
    pub qty: f64,
    pub side: OrderSide,
    pub symbol: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Fill {
    pub trade_id: String,
    pub order_id: String,
    pub client_order_id: Option<String>,
    pub symbol: String,
    pub side: OrderSide,
    pub price: f64,
    pub qty: f64,
    pub maker: bool,
    pub ts: i64,
}

#[async_trait]
pub trait Exchange: Send + Sync {
    async fn place_order(&self, req: OrderRequest) -> anyhow::Result<OrderResponse>;
    async fn cancel_order(
        &self,
        symbol: &str,
        order_id: Option<&str>,
        client_order_id: Option<&str>,
    ) -> anyhow::Result<()>;
    async fn replace_order(&self, req: ReplaceRequest) -> anyhow::Result<OrderResponse>;
    async fn get_open_orders(&self, symbol: &str) -> anyhow::Result<Vec<OrderResponse>>;
    async fn get_recent_fills(&self, symbol: &str, since_ts: Option<i64>)
        -> anyhow::Result<Vec<Fill>>;
    async fn cancel_all(&self, symbol: &str) -> anyhow::Result<()>;
}
