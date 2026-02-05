use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use tokio::sync::Mutex;

use crate::exchange::{Exchange, Fill, OrderRequest, OrderResponse, OrderSide, OrderStatus, OrderType, ReplaceRequest};

#[derive(Debug, Clone)]
pub struct OrderState {
    pub order_id: Option<String>,
    pub client_order_id: String,
    pub symbol: String,
    pub side: OrderSide,
    pub price: Option<f64>,
    pub qty: f64,
    pub filled_qty: f64,
    pub status: OrderStatus,
    pub post_only: bool,
    pub created_ts: i64,
    pub updated_ts: i64,
}

#[derive(Default)]
struct OmsState {
    orders: HashMap<String, OrderState>,
    order_id_index: HashMap<String, String>,
}

#[derive(Clone)]
pub struct ClientOrderIdGen {
    prefix: String,
    counter: Arc<AtomicU64>,
}

impl ClientOrderIdGen {
    pub fn new(run_id: &str) -> Self {
        Self {
            prefix: format!("cli-{}", run_id),
            counter: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn next_id(&self) -> String {
        let id = self.counter.fetch_add(1, Ordering::Relaxed) + 1;
        format!("{}-{}", self.prefix, id)
    }
}

#[derive(Clone)]
pub struct ExecutionEngine {
    exchange: Arc<dyn Exchange>,
    symbol: String,
    run_id: String,
    state: Arc<Mutex<OmsState>>,
    id_gen: ClientOrderIdGen,
}

impl ExecutionEngine {
    pub fn new(exchange: Arc<dyn Exchange>, symbol: String, run_id: String) -> Self {
        let id_gen = ClientOrderIdGen::new(&run_id);
        Self {
            exchange,
            symbol,
            run_id,
            state: Arc::new(Mutex::new(OmsState::default())),
            id_gen,
        }
    }

    pub fn next_client_order_id(&self) -> String {
        self.id_gen.next_id()
    }

    pub async fn place_limit(
        &self,
        side: OrderSide,
        price: f64,
        qty: f64,
        post_only: bool,
    ) -> anyhow::Result<OrderResponse> {
        let client_order_id = self.next_client_order_id();
        let req = OrderRequest {
            symbol: self.symbol.clone(),
            side,
            qty,
            price: Some(price),
            order_type: OrderType::Limit,
            post_only,
            client_order_id: client_order_id.clone(),
            reduce_only: false,
        };
        let response = self.exchange.place_order(req).await?;
        self.upsert_order(response.clone(), post_only, qty).await;

        tracing::info!(
            event = "ORDER_EVENT",
            run_id = %self.run_id,
            action = "PLACE",
            client_order_id = %client_order_id,
            order_id = %response.order_id,
            side = %response.side,
            price = response.price,
            qty = response.qty,
            post_only = post_only,
            status = ?response.status
        );

        Ok(response)
    }

    pub async fn cancel_order(
        &self,
        client_order_id: Option<&str>,
        order_id: Option<&str>,
    ) -> anyhow::Result<()> {
        self.exchange
            .cancel_order(&self.symbol, order_id, client_order_id)
            .await?;
        let mut state = self.state.lock().await;
        if let Some(client_id) = client_order_id {
            if let Some(order) = state.orders.get_mut(client_id) {
                order.status = OrderStatus::Canceled;
                order.updated_ts = now_ms();
            }
        }

        tracing::info!(
            event = "ORDER_EVENT",
            run_id = %self.run_id,
            action = "CANCEL",
            client_order_id = client_order_id,
            order_id = order_id
        );

        Ok(())
    }

    pub async fn replace_order(
        &self,
        client_order_id: &str,
        new_price: Option<f64>,
        new_qty: Option<f64>,
    ) -> anyhow::Result<OrderResponse> {
        let side = {
            let state = self.state.lock().await;
            state
                .orders
                .get(client_order_id)
                .map(|order| order.side)
                .unwrap_or(OrderSide::Buy)
        };
        let req = ReplaceRequest {
            symbol: self.symbol.clone(),
            order_id: None,
            client_order_id: Some(client_order_id.to_string()),
            new_price,
            new_qty,
            side,
        };
        let response = self.exchange.replace_order(req).await?;
        self.upsert_order(response.clone(), false, response.qty).await;

        tracing::info!(
            event = "ORDER_EVENT",
            run_id = %self.run_id,
            action = "REPLACE",
            client_order_id = %client_order_id,
            order_id = %response.order_id,
            price = response.price,
            qty = response.qty,
            status = ?response.status
        );

        Ok(response)
    }

    pub async fn handle_fill(&self, fill: Fill, mid_at_fill: Option<f64>) -> anyhow::Result<()> {
        let mut state = self.state.lock().await;
        let client_id = fill
            .client_order_id
            .clone()
            .or_else(|| state.order_id_index.get(&fill.order_id).cloned());

        if let Some(client_id) = client_id {
            if let Some(order) = state.orders.get_mut(&client_id) {
                order.filled_qty += fill.qty;
                order.updated_ts = fill.ts;
                if order.filled_qty + 1e-9 >= order.qty {
                    order.status = OrderStatus::Filled;
                } else {
                    order.status = OrderStatus::PartiallyFilled;
                }
            }
        }

        tracing::info!(
            event = "FILL_EVENT",
            run_id = %self.run_id,
            order_id = %fill.order_id,
            client_order_id = fill.client_order_id.as_deref(),
            side = %fill.side,
            price = fill.price,
            qty = fill.qty,
            maker = fill.maker,
            mid_at_fill = mid_at_fill,
            ts = fill.ts
        );

        Ok(())
    }

    pub async fn poll_fills(&self, since_ts: Option<i64>) -> anyhow::Result<Vec<Fill>> {
        let fills = self.exchange.get_recent_fills(&self.symbol, since_ts).await?;
        for fill in fills.iter() {
            self.handle_fill(fill.clone(), None).await?;
        }
        Ok(fills)
    }

    pub async fn get_open_order(&self) -> Option<OrderState> {
        let state = self.state.lock().await;
        state
            .orders
            .values()
            .filter(|order| matches!(order.status, OrderStatus::New | OrderStatus::Open | OrderStatus::PartiallyFilled))
            .max_by_key(|order| order.updated_ts)
            .cloned()
    }

    pub async fn cancel_all(&self) -> anyhow::Result<()> {
        self.exchange.cancel_all(&self.symbol).await?;
        tracing::info!(
            event = "ORDER_EVENT",
            run_id = %self.run_id,
            action = "CANCEL_ALL"
        );
        Ok(())
    }

    async fn upsert_order(&self, response: OrderResponse, post_only: bool, qty: f64) {
        let mut state = self.state.lock().await;
        let now = now_ms();
        let client_order_id = response
            .client_order_id
            .clone()
            .unwrap_or_else(|| response.order_id.clone());
        let order = OrderState {
            order_id: Some(response.order_id.clone()),
            client_order_id: client_order_id.clone(),
            symbol: response.symbol.clone(),
            side: response.side,
            price: response.price,
            qty,
            filled_qty: 0.0,
            status: response.status,
            post_only,
            created_ts: now,
            updated_ts: now,
        };
        state
            .order_id_index
            .insert(response.order_id.clone(), client_order_id.clone());
        state.orders.insert(client_order_id, order);
    }
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
