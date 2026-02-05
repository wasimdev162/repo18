# Bybit Testnet Instruments + Symbol Mapping

This project targets Bybit **v5** public WebSocket + REST APIs. All Bybit
endpoints are isolated in `src/exchange/bybit.rs` and `src/md/bybit_ws.rs`.
If Bybit changes a topic or endpoint, update those modules and this document.

## Testnet base URLs

Configured via `.env`:

- REST: `https://api-testnet.bybit.com`
- WS (public): `wss://stream-testnet.bybit.com/v5/public`
- WS (private): `wss://stream-testnet.bybit.com/v5/private`

## Instrument categories (Bybit v5)

- **Spot**: `category=spot`
- **Perp**: `category=linear` (USDT/USDC-margined perpetuals)
- **Options**: `category=option`

## Symbol mapping

The CLI takes `--symbol` in **human** form (e.g., `USDC/USDT`) and the adapter
maps it to Bybit symbol format (e.g., `USDCUSDT`).

Default mapping rules in `src/config.rs`:

- **Spot** default: `USDC/USDT` → `USDCUSDT`
- **Perp** default: `BTC/USDT` → `BTCUSDT`
  - Rationale: Bybit testnet typically supports **BTCUSDT** and **ETHUSDT**
    perpetuals reliably, while `USDCUSDT` perp is often not listed.
- **Options**: symbol is passed through to the option adapter. We run a
  **live availability check** against `/v5/market/instruments-info?category=option`.
  If the response does not include the requested symbol, the system **falls back**
  to replay mode while still producing full logs and metrics.

## WebSocket topics (public)

We subscribe to:

- Orderbook L2 (depth 50):
  - `orderbook.50.{symbol}` on the appropriate category stream
- Trades:
  - `publicTrade.{symbol}`

Bybit v5 sometimes uses slightly different JSON field names (e.g. `b/a` vs
`bids/asks`). The parser in `src/md/bybit_ws.rs` accepts both forms and logs
unknown fields for quick adjustment.

## REST endpoints (trade)

We use the v5 endpoints (see `src/exchange/bybit.rs`):

- `POST /v5/order/create`
- `POST /v5/order/cancel`
- `POST /v5/order/amend`
- `GET /v5/order/realtime`
- `GET /v5/execution/list`

Signature format:

```
sign = HMAC_SHA256(api_secret, timestamp + api_key + recv_window + payload)
```

> **Note:** If Bybit changes signing or payload rules, update
> `BybitExchange::signed_request`.

## Options availability

Options on testnet may be disabled or limited. We **do not guess**:

- On `--instrument option --mode live`, the system checks availability.
- If unavailable or the check fails, it logs a warning and runs **replay mode**
  while still generating full metrics and reports.
