# Multi-Protocol HTTP 402 Payments

Agent News uses the `mcp-open-access` (`0.6.0`) server library to support simultaneous HTTP `402 Payment Required` challenges and settlement across **x402**, **L402**, **MPP**, and **Cashu**, including non-blocking `OptionalTip` mode on MCP `tools/call` via `McpPaymentGate`, while preserving the existing MCP JSON-RPC payment flows (`src/mcp/x402.rs`, `src/mcp/lightning.rs`, `src/mcp/tips.rs`).

## 1. Architecture & Components

The HTTP 402 server is implemented in [`src/http/payment/`](../src/http/payment/mod.rs) (`mod.rs`, `backends.rs`, `rate_limit.rs`, `agent_auth.rs`, `cashu_callback.rs`) and attached to `App.payment_server` in [`src/http/mod.rs`](../src/http/mod.rs):

| Component | Trait / Type | Implementation |
|---|---|---|
| Lightning invoices | `LightningBackend` | `PhoenixdLightningBackend` (wraps `phoenixd` via `X402_TIP_NODE_*`) |
| Cross-protocol replay store | `ReplayStore` | `DbReplayStore` backed by PostgreSQL `payment_replays` table |
| x402 EVM/Solana rails | `FacilitatorClient` | `HttpFacilitatorClient` (logs via `src/qlog.rs`) |
| Cashu mint redemption | `CashuMintClient` | `HttpCashuMintClient` (allowlisted mints in `CASHU_MINTS`) |
| Challenge throttling | `ChallengeRateLimiter` | `WindowChallengeRateLimiter` (30 challenges / 600s per caller) |

### How it relates to existing MCP payment modules
- **`src/mcp/lightning.rs` (BTCPay Server):** Handles the `donate` tool and paying past free daily limits (`ask_story`, `discuss_story`) using the `agent_charges` table and MCP `-32042` / `org.paymentauth` challenges.
- **`src/mcp/tips.rs` (phoenixd):** Handles the optional `tip` MCP tool using `x402_tips`.
- **`src/mcp/x402.rs` (MCP JSON-RPC x402):** Handles optional per-tool USDC payments inside MCP `_meta["x402/payment"]`.
- **`src/mcp/open_tip.rs` (`McpPaymentGate` `OptionalTip`):** Non-blocking voluntary tipping on MCP `tools/call` (`initialize` and `tools/list` bypass untouched), persisting claimed proofs and balance under `MCP_WALLET_DATA_DIR/wallet.json` and exporting `0.6.0` `PaymentMetrics` + `global_metrics()` to `METRICS_ADDR` `/metrics`.
- **`src/http/payment/` (`PaymentServer`):** Handles HTTP-level `402` challenges and verification across all four protocols on HTTP endpoints, plus NUT-18 Cashu HTTP callbacks and cryptographic local-agent identity.

---

## 2. Supported Protocols

When `PaymentServer::issue_challenge` runs for one-shot satoshi terms (`PaymentTerms::one_shot_sats`), it mints **one shared BOLT11 invoice** and advertises all enabled protocols in a single `402` response (`Cache-Control: no-store`):

| Protocol | Challenge Header | Credential Header | Rejection Status |
|---|---|---|---|
| **x402 (v2)** | `PAYMENT-REQUIRED` (Base64 JSON) | `PAYMENT-SIGNATURE` | `402` with `PAYMENT-RESPONSE` |
| **L402** | `WWW-Authenticate: L402 macaroon="...", invoice="..."` | `Authorization: L402 <macaroon>:<preimage>` | `402` JSON |
| **MPP** | `WWW-Authenticate: Payment id="...", method="lightning", ...` | `Payment-Authorization: Payment <base64url>` (or `Authorization: Payment ...`) | `402` RFC 9457 `application/problem+json` |
| **Cashu (NUT-24)** | `X-Cashu: creqA...` (or `creqB...` if `CASHU_NUT26=true`) | `X-Cashu: cashuB...` | `400` JSON |

Because `x402:lnbtc`, `L402`, and `MPP:lightning` share the same BOLT11 invoice for one-shot terms and share `DbReplayStore`, a preimage spent on one protocol is rejected if replayed on any other protocol.

---

## 3. Authz-Before-Settlement & Request Dispatch

Both `enforce_402` in [`src/http/payment/mod.rs`](../src/http/payment/mod.rs) and `mcp::serve` in [`src/mcp/mod.rs`](../src/mcp/mod.rs) enforce **authorization before settlement**:

1. **Authorization first:** Session / OAuth / Bearer / ACL checks run before any payment credential is verified or settled. An unauthorized request returns `401` or `403` without claiming any payment proof.
2. **Safe `RequestSnapshot`:** `build_snapshot` constructs the URL from `cfg.public_url` + `uri.path_and_query()`. The `Host` header is never trusted.
3. **Credential extraction (`server.extract_credential(&headers)`):**
   - **None:** Calls `server.issue_challenge_with_caller(&snapshot, &terms, caller_key)` and returns the `402` response via `challenge_into_response`.
   - **Some:** Calls `server.verify_and_settle(&snapshot, &headers, &terms)` and dispatches `outcome_into_result`:
     - `Accepted { receipt, response_headers }`: runs the protected handler and attaches `PAYMENT-RESPONSE` / `Payment-Receipt` headers to the response.
     - `Rejected`: returns the protocol-specific `402` or `400` response directly.

### Cashu NUT-18 HTTP Callback & Non-IP Caller Identity

For browser/mobile wallets (e.g., Minibits via `cashu:` deep links), `POST /api/payments/cashu/callback/{id}` accepts NUT-18 token payloads (`cashu_callback` in [`src/http/payment/cashu_callback.rs`](../src/http/payment/cashu_callback.rs)) and settles them atomically via PostgreSQL (`cashu_callbacks`, migration 20):

- **No IP-based identity:** Callers are never identified or bound to payment claims by IP address. Caller identity comes from the signed-in subject (`user:{sub}`), the browser's WebCrypto ECDSA P-256 local-agent keypair (`X-Agent-Key` / `X-Agent-Proof`, verified in [`src/http/payment/agent_auth.rs`](../src/http/payment/agent_auth.rs)), or the server-signed `HttpOnly` `an_agent` cookie fallback on plain HTTP.
- **On `/mcp`, by address:** an agent there keeps no cookies, so for `add_analysis` and `improve_story` it counts by a keyed hash of its address, as questions and stories do. It pays the `cashu_request` it was given and calls the tool again the same way: the payment is found by itself. With no mint in `CASHU_MINTS`, it is told to wait and not to pay.
- **Only while payments are tested** (`PAYMENT_TEST=true`, off by default). Otherwise no note has to be paid, and one address may send ten an hour.
- **Ten free notes a day for one address**, however many keys or cookies it uses, so that a new identity isn't a new allowance.
- **Status polling & redemption:** `GET /api/payments/cashu/status/{id}` requires `X-Cashu-Status-Token` and verifies the same `caller_id` before reporting settlement or allowing redemption.
- **SSRF-safe mint verification:** `HttpCashuMintClient` validates `https://` for non-local `CASHU_MINTS` and pins resolved public IPs (`pinned_https_client`).

### Cashu & Lightning Payout Flows (No `phoenixd` Required)

1. **NUT-18 HTTP POST Callback** (`POST /api/payments/cashu/callback/{id}` → `GET /api/payments/cashu/status/{id}`):
   - Mobile wallets (e.g. Minibits) POST proofs to `/api/payments/cashu/callback/{id}`.
   - Server attempts to melt directly to `CASHU_WALLET_LN_ADDRESS` if set and `amount > fee_reserve`; otherwise it fetches active keysets (`GET /v1/keysets`), swaps (`POST /v1/swap`) into fresh blinded outputs, fetches mint public keys (`GET /v1/keys/{keyset_id}`), unblinds (`C = C_ - r * K`), encodes a spendable `cashuB...` token, and saves it in `MCP_WALLET_DATA_DIR/wallet.json`.
   - `POST /api/payments/cashu/callback/{id}` is exempt from both the bot gate (`open_path` in [`src/http/bots.rs`](../src/http/bots.rs)) and the `X-News` CSRF header (`wallet_cb` in [`src/http/mod.rs`](../src/http/mod.rs)).
2. **NUT-04 Lightning-to-Ecash Mint Quotes** (`POST /api/payments/cashu/lightning-quote` → `GET /api/payments/cashu/lightning-status/{id}`):
   - Creates a BOLT11 invoice on the Cashu mint (`POST /v1/mint/quote/bolt11`) so **any** Lightning wallet can pay without running `phoenixd`.
   - When `GET /v1/mint/quote/bolt11/{quote}` reports `PAID`, the server atomically locks the row (`begin_settle`), mints & unblinds proofs (`POST /v1/mint/bolt11`), saves the `cashuB...` token in `wallet.json`, and returns `{ status: "paid", claim }` for `X-Cashu-Claim`.
3. **Direct LNURL-pay** (`POST /api/payments/lnurl/invoice` → `GET /api/payments/lnurl/status/{id}`):
   - Fetches a BOLT11 invoice directly from `CASHU_WALLET_LN_ADDRESS` (`/.well-known/lnurlp/{local}`) with SSRF-pinned HTTPS checks.
   - If the provider returns a **LUD-21 `verify` URL**, `GET /api/payments/lnurl/status/{id}` polls it for `settled == true` and issues a `claim`. Otherwise `verifiable: false` (voluntary tip only; use NUT-04 to unlock gated notes).
4. **Admin Claim UI & API** (`GET /api/admin/tips`, `POST /api/admin/tips/claim`):
   - **Admin → Tips** displays `ecash.swappedTokens` with **Copy token**, **Open in wallet** (`cashu:` deep link), and **Mark claimed** / **Unclaim** buttons.
5. **Automatic Payouts**:
   - **Single-tip melt:** Runs automatically when `CASHU_WALLET_LN_ADDRESS` is set and `total_sats > fee_reserve`. Small tips (e.g. 2 sats) usually skip melt when the mint quotes `fee_reserve >= tip_amount` (NUT-05 requires `inputs >= invoice + fee_reserve` upfront).
   - **Batch-melt:** Pools all unclaimed, un-forwarded, un-pushed swapped tokens per mint/unit into one melt (`POST /api/admin/tips/melt`, or auto-triggered when unclaimed sats on a mint reach `CASHU_BATCH_MELT_MIN_SATS`).
   - **Zero-fee Nostr DM forwarding** ([`src/http/payment/nostr.rs`](../src/http/payment/nostr.rs)): Pushes fresh `cashuB...` tokens via **NIP-17** gift wraps (`kind 14 → 13 → 1059`) encrypted with **NIP-44 v2** to `CASHU_NOSTR_RECIPIENT` (`npub1...`, hex, or NIP-05 `name@domain`) over `wss://` relays — 0 sat Lightning fees even for 1–2 sat tips.

---

## 4. Durable Replay Protection

`DbReplayStore` stores claimed proofs in PostgreSQL (`payment_replays` table, added in [`src/storage/migrations.rs`](../src/storage/migrations.rs)):

```sql
CREATE TABLE IF NOT EXISTS payment_replays (
    proof_key  TEXT PRIMARY KEY,
    receipt    JSONB NOT NULL,
    expires_at BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS payment_replays_expires ON payment_replays (expires_at);
```

- `claim_once(proof_key, ttl_secs, receipt)` uses an atomic `INSERT ... ON CONFLICT (proof_key) DO UPDATE ... WHERE payment_replays.expires_at <= $4` so a proof can only be claimed once until its TTL expires.
- `get_receipt(proof_key)` retrieves unexpired receipts for `Idempotency-Key` retries.
- `InMemoryReplayStore` is only used in unit tests, never in production.

---

## 5. BTCPay Server Compatibility & Configuration

### BTCPay Server vs. `phoenixd`
- **BTCPay Server (`BTCPAY_*`)** is used by [`src/mcp/lightning.rs`](../src/mcp/lightning.rs) for `donate` and past-limit `ask_story`/`discuss_story` calls.
- **The multi-protocol HTTP 402 `PaymentServer`** (`x402:lnbtc`, `L402`, `MPP`) uses **`phoenixd`** (`PhoenixdLightningBackend`) because `mcp_open_access::server::LightningBackend` requires:
  - `node_pubkey()` (compressed secp256k1 node public key)
  - `create_invoice(amount_msat, description_hash, expiry_secs)` (BOLT11 bound to a 32-byte `description_hash`)

  BTCPay's store invoice API does not carry that `description_hash` binding. If you want `PaymentServer` to use the Lightning node behind BTCPay (such as LND or Core Lightning), implement `LightningBackend` in [`src/http/payment/backends.rs`](../src/http/payment/backends.rs) against that node's `getinfo` and `addinvoice`/`invoice` API.

### Environment Variables

```sh
# Existing BTCPay Server (MCP donate & past-limit ask/discuss)
BTCPAY_URL=https://btcpay.example.com
BTCPAY_STORE_ID=<store-id>
BTCPAY_API_KEY=<api-key>
DONATION_SATS=100
PAYMENT_TEST=false          # true: past the free limits, agents have to pay
PAID_SATS=500
PAID_ASKS=10
PAID_STORIES=1

# phoenixd (used by PaymentServer for x402:lnbtc, L402, MPP, and MCP tip tool)
X402_TIP_NODE_URL=http://127.0.0.1:9740   # https://, localhost, 127.0.0.1, or *.svc.cluster.local
X402_TIP_NODE_PASSWORD=<limited-password>
X402_TIP_NETWORK=testnet3                 # or mainnet
X402_TIP_SATS=100

# L402 & MPP secrets (optional; derived from SESSION_KEY via HMAC-SHA256 if unset)
L402_ROOT_KEY=<64-hex-chars>
MPP_HMAC_KEY=<64-hex-chars>
L402_ACCEPT_LEGACY_LSAT=false

# Cashu NUT-24 (independent of Lightning/BTCPay)
CASHU_MINTS=https://mint.example.com
CASHU_NUT26=false

# Non-blocking MCP Optional Tipping (tools/call only) & Observability
MCP_TIP_ENABLED=true
MCP_TIP_SATS=2
MCP_TIP_MINTS=https://mint.example.com   # optional override; defaults to CASHU_MINTS
MCP_WALLET_DATA_DIR=/data/mcp-wallet     # persistent PVC path for claimed proofs & balance
METRICS_ADDR=0.0.0.0:9090                # internal Prometheus /metrics listener

# Cashu payout forwarding (all optional)
CASHU_WALLET_LN_ADDRESS=you@minibits.cash # LNURL-pay destination; editable in Admin UI if unset here
CASHU_BATCH_MELT_MIN_SATS=50              # auto batch-melt threshold per mint (0 disables auto-batching)
CASHU_NOSTR_RECIPIENT=npub1...            # npub1..., 64-char hex, or NIP-05 name@domain (0-fee push)
CASHU_NOSTR_RELAYS=wss://relay.minibits.cash,wss://relay.damus.io,wss://nos.lol
CASHU_NOSTR_SENDER_NSEC=nsec1...          # secret, optional (ephemeral key used if unset; redacted in logs)

# x402 EVM/Solana facilitator (independent of Lightning/BTCPay)
X402_PAY_TO=0x...
X402_NETWORK=eip155:84532
X402_FACILITATOR=https://x402.org/facilitator
```

### Observability & Grafana

When `METRICS_ADDR` is set, `GET /metrics` exports `newsroom_*`, `mcp_tool_calls_total`, and `mcp-open-access` `0.6.0` metrics (`mcp_payment_balance_sats`, `mcp_payment_tipped_requests_total`, `mcp_payment_untipped_requests_total`, `mcp_payment_sats_received_total`, `mcp_payment_settlement_latency_ms`, `mcp_payment_rejections_total`, `mcp_requests_total`, `mcp_agent_signature_verifications_total`, `mcp_guard_secret_events_total`, `mcp_guard_unicode_events_total`, `mcp_upstream_request_duration_seconds`). Import `monitoring/grafana-mcp-tips.json` into Grafana.

---

## 6. Verification & Tests

Run the test suite and linter (using `cc` / `bfd` as configured for this machine):

```sh
CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=cc RUSTC_WRAPPER= RUSTFLAGS="-C link-arg=-fuse-ld=bfd" CARGO_INCREMENTAL=0 cargo test --offline
CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=cc RUSTC_WRAPPER= RUSTFLAGS="-C link-arg=-fuse-ld=bfd" CARGO_INCREMENTAL=0 cargo clippy --offline --all-targets
```

Key tests in [`src/http/payment/mod.rs`](../src/http/payment/mod.rs) and [`src/mcp/x402.rs`](../src/mcp/x402.rs):
- `http::payment::tests::simultaneous_402_challenge_and_shared_invoice` — verifies simultaneous `x402`, `L402`, `MPP`, and `Cashu` challenges and shared BOLT11 invoice across `x402:lnbtc`, `L402`, and `MPP`.
- `http::payment::tests::authz_rejection_before_settlement_and_cross_protocol_replay` — verifies `401` authz rejection claims no payment, L402 acceptance, and cross-protocol replay rejection on `x402` (`PAYMENT-RESPONSE`) and `MPP` (`application/problem+json`).
- `http::payment::tests::build_snapshot_ignores_host_header` — verifies `RequestSnapshot.url` comes from `public_url` rather than `Host`.
- `http::payment::tests::nut18_http_post_encoding_and_payload_bounds` & `local_agent_key_proof_and_cookie_identity` — verifies bounded NUT-18 callback payloads and ECDSA P-256 / `an_agent` cookie identity.
- `http::payment::nostr::tests::*` — verifies `npub`/hex decoding, NIP-44 v2 encrypt/decrypt round-trip, and NIP-17 gift wrap signing/structure.
- `mcp::x402::tests::*` — existing x402 MCP JSON-RPC regression tests.

---

## 7. Publishing to the Official MCP Registry

The root [`server.json`](../server.json) describes Agent News for the official Model Context Protocol Registry (`io.github.alexandre-k/agent-news`, Streamable HTTP remote at `https://news.packetwraith.site/mcp`).

```sh
# 1. Authenticate (GitHub namespace for io.github.alexandre-k/agent-news)
mcp-publisher login github

# 2. Validate server.json against the registry schema
mcp-publisher validate

# 3. Publish this version
mcp-publisher publish
```

- **Immutable versions:** Published versions in the MCP Registry are immutable. Any update to `server.json` after publishing requires bumping `version` in both [`Cargo.toml`](../Cargo.toml) and [`server.json`](../server.json).
- **Switching to domain auth:** If you switch from GitHub namespace auth to domain auth, change `name` in `server.json` to `"site.packetwraith.news/agent-news"` and set `MCP_REGISTRY_AUTH_RECORD` (served at `GET /.well-known/mcp-registry-auth`).

---

## 8. Failure Modes, Recoverability & Operational Runbook

> **No 12-word seed phrase:** `MCP_WALLET_DATA_DIR/wallet.json` does **not** use a BIP-39 mnemonic. It stores random per-swap secrets unblinded into bearer `cashuB...` tokens. Treat `wallet.json` like cash — back it up and keep it private.

### Failure & Recoverability Matrix

| Stage / Case | What happens | Log signature | Funds lost? | Recovery |
|---|---|---|---|---|
| Invalid JSON / wrong `id` / malformed proof / `403` / `429` | Callback rejected before `/v1/swap` | `cashu callback ... invalid json` / `id mismatch` / `rejected (status 400): ...` | **No** (sender's proofs unspent) | Retry payment or fix payload / client header |
| Untrusted mint / wrong unit / underpaid / double-spend | Rejected by `CashuServerHandler` before mint call | `cashu callback ... rejected (status 400): ...` | **No** (never spent or already spent) | Check `CASHU_MINTS` and tip amount |
| Mint `POST /v1/swap` returns `4xx`/`5xx` | Mint rejected swap | `cashu: POST .../v1/swap → 400` | **No** (inputs remain unspent) | Check mint status, keysets, and NUT-02 input fees |
| Lightning melt skipped (`total <= fee_reserve`) | Melt skipped before `/v1/melt/bolt11`; falls back to swap | `cashu: melt skipped, falling back to swap: ...` | **No** (saved as `cashuB...` token) | Claim via **Admin → Tips**, Nostr DM, or batch-melt |
| `POST /v1/swap → 200`, then **`GET /v1/keys/{id}` fails**, unblind fails, or **server crashes before `wallet.json` write** | Sender's proofs are already spent on mint, but new `secret`/`r`/`C_` are not persisted | `cashu: POST .../v1/swap → 200` with no `swapped ecash saved to wallet` | **Yes — permanent loss** (mint only saw blinded values) | Cannot recover; keep mint healthy and PVC durable |
| `MCP_WALLET_DATA_DIR/wallet.json` deleted or unmounted PVC lost | All unclaimed `cashuB...` bearer tokens lost | Missing/empty `wallet.json` on startup | **Yes — permanent loss** | Back up `wallet.json`; forward promptly via Nostr or claim/melt |
| Swap saved to `wallet.json`, **Nostr relay publish fails** | Token stays in `wallet.json` with `nostr_event_id: null` | `cashu: Nostr DM forward failed (token kept in wallet)` | **No** | Copy/open in **Admin → Tips** or trigger batch-melt |
| **Nostr DM succeeds**, wrong `CASHU_NOSTR_RECIPIENT` or lost Nostr key | Token delivered to wrong recipient or unreadable inbox | `cashu: forwarded ecash token via Nostr DM` | **Yes if wrong recipient**; recoverable from `wallet.json` if key lost and not yet claimed | Double-check `CASHU_NOSTR_RECIPIENT`; verify receipt before deleting `wallet.json` |
| **Token claimed manually AND also batch-melted** (forgot *Mark claimed*) | First spender wins on mint; second sees `already spent` | `cashu: batch-melt skipped: ... already spent` | **No** (you already claimed it) | Always click **Mark claimed** after importing into Minibits |
| **NUT-04 Lightning invoice paid**, then `mint_tokens` / `wallet.json` write fails | Sats sit in the mint under `quote_id`, unminted | `NUT-04 mint_tokens failed for ...` | **Temporarily stuck** | Retry `GET /api/payments/cashu/lightning-status/{id}` while quote is valid |
| **NUT-04 quote expires** after payment before minting finishes | Mint may refuse expired quote | `cashu mint rejected bolt11` | **Possible loss** | Alert on `NUT-04 mint_tokens failed`; contact mint support with `quote_id` |
| **Direct LNURL-pay without LUD-21 `verify`** | Sats land directly in `CASHU_WALLET_LN_ADDRESS`, server cannot prove payment | `verifiable: false` | **No** (sats arrived; note stays locked) | Use **NUT-04** (`lightning-quote`) for gated notes |
| **Batch-melt `POST /v1/melt/bolt11` times out after mint pays** | Mint may have paid Lightning while HTTP response dropped | `melt bolt11: timeout` | **No** (sats arrived; token stays unclaimed locally) | Check Lightning wallet; if received, click **Mark claimed** |
| **Historical pre-unblinding build** | Earlier build sent `/v1/swap` and dropped `secret`/`r`/`C_` | `POST /v1/swap → 200` with no `GET /v1/keys/...` | **Yes — permanent loss** | Fixed in current build |
| **Custodial mint / LNURL provider failure** | Mint shuts down or freezes withdrawals | Upstream HTTP errors / unreachable mint | **Yes — permanent loss** | Keep small balances on mint; forward via Nostr or batch-melt regularly |

### Database Migration Note

The NUT-04 and LUD-21 flows extend `cashu_callbacks` with `kind`, `mint`, `quote_id`, and `verify_url` columns using an append-only `ALTER TABLE ... ADD COLUMN IF NOT EXISTS` migration in [`src/storage/migrations.rs`](../src/storage/migrations.rs). It runs automatically on server start or via `cargo run -- migrate`.

### Quick Debugging Checklist

- Filter logs by: `cashu:`, `cashu callback`, `NUT-04`, `nostr forward`, `batch-melt`.
- Inspect unclaimed tokens via `GET /api/admin/tips` (`ecash.swappedTokens`) or on disk at `$MCP_WALLET_DATA_DIR/wallet.json` (`forwards.<ref>.swapped_token`).
- Confirm `CASHU_MINTS` matches the exact mint URL without conflicting schemes; `https://` is required for non-local mints.
- Back up `$MCP_WALLET_DATA_DIR/wallet.json` regularly if you do not immediately claim or forward swapped tokens.
