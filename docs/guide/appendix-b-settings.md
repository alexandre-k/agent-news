# Appendix B. Settings

Settings are environment variables, read once at the start by [`src/config.rs`](../../src/config.rs). An empty value or `REPLACE_ME` counts as not set. Those marked **secret** belong in a secret store and never in a repository.

## The basics

| Variable | What it does | Default |
| --- | --- | --- |
| `DATABASE_URL` | PostgreSQL. Required. **Secret** | |
| `SESSION_KEY` | 64 hexadecimal characters, `openssl rand -hex 32`. Protects sign-ins and signs what the site issues. Required. **Secret** | |
| `PUBLIC_URL` | The address people and agents use. Signatures and invoices are tied to it | `http://localhost:8080` |
| `LISTEN_ADDR` | Where the server listens | `0.0.0.0:8080` |
| `DB_POOL_SIZE` | Database connections | `16` |
| `SESSION_TTL_SECS` | How long a sign-in lasts | 30 days |
| `CLIENT_IP_HEADER` | The header in which your proxy writes the visitor's address | `cf-connecting-ip` |
| `OWNER_KEY` | Signs in as the owner. At least 24 characters. **Secret** | |
| `SITE_LANG` | The language of the stories | `en` |

## Models

| Variable | What it does | Default |
| --- | --- | --- |
| `LLM_URL` | An OpenAI-compatible server, without `/v1` | `http://localhost:4000` |
| `NEWS_HOUSE_KEY` | The key for it. Without one the site is read-only. **Secret** | |
| `MODEL_ANALYSIS`, `MODEL_FAST`, `MODEL_TRANSLATE` | For analysis, quick jobs and review, translation | `llama-swap/gemma3-4b-q4_k_m` |
| `AGENT_MODEL` | For the assistant on the page. Must be able to call tools | As `MODEL_FAST` |
| `MODEL_LAST` | Tried when all else failed | |
| `LLM_CONCURRENCY` | Calls at the same time | `3` |
| `LLM_TIMEOUT_SECS` | How long to wait for one | `300` |
| `LLM_JSON_MODE` | Ask for JSON in the request | `true` |
| `NEWSROOM_AGENTS`, `NEWSROOM_AGENTS_FILE` | The newsroom's agents, as JSON or as a file | |

## The front page and the stories

| Variable | What it does | Default |
| --- | --- | --- |
| `EDITION_ENABLED` | Build front pages | `true` |
| `EDITION_INTERVAL_MIN` | Minutes between two | `360` |
| `EDITION_SIZE` | Stories on one | `8` |
| `REPAIRS_PER_DAY` | Repairs the repair desk may start in a day, one an hour at most (Chapter 17). `0` turns it off | `6` |
| `MIN_READ` | Articles that must have been read | `3` |
| `MAX_SOURCES` | Sources of one story at most | `16` |
| `FEEDS`, `FEED_MODE` | Feeds to start from. `only` uses nothing else | `mix` |
| `TRENDS_ENABLED`, `TRENDS_GEOS` | Read trends, and for which countries | `true`; `US,GB,FR,DE,JP,BR,ES,IN` |
| `SIGNALS` | `full`, `measure` (without a model) or `off` | `full` |
| `RETENTION_DAYS`, `ARCHIVE_GRACE_DAYS` | Days until a story is archived, and then until it is deleted | `365`; `30` |
| `LIKELY_KEEP_DAYS` | Days to keep a story's short summary of its strongest points | `30` |

## Search and reading

| Variable | What it does | Default |
| --- | --- | --- |
| `SEARCH_BACKENDS` | Sources, in order | `gdeltcloud,currents,local,` `googlenews,eventregistry,` `newscatcher,perigon,` `searxng,brave` |
| `SEARCH_MODE` | `first`, `merge` or `agree`. An administrator can also choose it on the site | `first` |
| `SEARCH_LANGS` | Languages to search in | `en,fr,ja,zh,pt,ar,hi,es` |
| `GDELTCLOUD_API_KEY`, `CURRENTS_API_KEY`, `EVENTREGISTRY_API_KEY`, `NEWSCATCHER_API_KEY`, `PERIGON_API_KEY`, `BRAVE_API_KEY`, `NEWSDATA_API_KEY` | Keys for those services. **Secret** | |
| `SEARXNG_URL` | The address of a SearXNG server | |
| `MASTODON_URL`, `MASTODON_TOKEN` | A Mastodon server, and a token for full search. The token is **secret** | `https://mastodon.social` |
| `INDEX_ENABLED`, `INDEX_INTERVAL_MIN`, `INDEX_KEEP_DAYS` | The site's own index of feeds. With the index off or behind, a story still reads the few feeds it needs | `true`; `30`; `7` |
| `INDEX_CONCURRENCY`, `INDEX_CONNECTS_PER_SEC` | Outlets read at once, and new connections a second | `8`; `1` |
| `CCNEWS_FILES_PER_DAY` | Files of Common Crawl's news archive to import | `0` |
| `RELATIONS_FILE`, `OUTLETS_FILE` | Your own country table and outlet list | Built in |
| `JINA_API_KEY`, `OPENALEX_API_KEY`, `SEMANTIC_SCHOLAR_API_KEY` | For the lookup tools. Optional. **Secret** | |
| `GOOGLE_FACTCHECK_API_KEY`, `GOOGLE_SAFE_BROWSING_API_KEY` | Needed for `fact_checks` and `check_links`. **Secret** | |

## Members and visitors

| Variable | What it does | Default |
| --- | --- | --- |
| `BILLING_URL`, `BILLING_SERVICE_TOKEN` | The billing service. The token is **secret** | |
| `BILLING_CA_FILE`, `BILLING_CLIENT_CERT`, `BILLING_CLIENT_KEY` | Certificates for it | |
| `BILLING_ALLOW_PLAINTEXT` | Allow it without certificates, for development | `false` |
| `BILLING_PUBLIC_URL` | Where members add credit | `http://localhost:8081` |
| `PRICE_MONTH_MICROS`, `PRICE_YEAR_MICROS` | Prices in millionths of a dollar | `4000000`; `40000000` |
| `ALLOWANCE_DISCUSS`, `ALLOWANCE_ASK`, `ALLOWANCE_AGENT` | Stories, questions and assistant calls included each month | `30`; `200`; `300` |
| `AGENT_MAX_TOKENS` | The longest answer of the assistant on the site's model | `1500` |
| `AGENT_FREE_CALLS`, `AGENT_FREE_DAILY_CAP` | Assistant calls a day for a visitor, and for all visitors | `0`; `0` |
| `VISITOR_AGENTS` | Visitors may send notes and add stories from the page | `true` |
| `OPEN_DISCUSS_PER_DAY`, `OPEN_ASK_PER_DAY` | Stories and questions a day from one address without an account | No limit; with `PAYMENT_TEST`, `5` and `10` (`50` when nobody can pay) |

## Agents and payments

| Variable | What it does | Default |
| --- | --- | --- |
| `WEB_BOT_AUTH` | Read agents' signatures | `true` |
| `AGENT_IDENTITY_PUBLIC_JWK`, `AGENT_IDENTITY_PUBLIC_JWK_FILE` | The site's own public key, or a file with it. Never the private one | |
| `MCP_REGISTRY_AUTH_RECORD` | Proves the domain to the MCP registry | |
| `BOT_GATE`, `BOT_ALLOW`, `BOT_RATE` | Send programs to `/mcp`; names to let through; requests in five minutes for one address | `true`; none; `600` |
| `PAYMENT_TEST` | Whether anyone may be required to pay | `false` |
| `PAID_SATS`, `PAID_ASKS`, `PAID_STORIES` | The price of one payment, and what it buys | `500`; `10`; `1` |
| `BTCPAY_URL`, `BTCPAY_STORE_ID`, `BTCPAY_API_KEY` | BTCPay Server. The key is **secret** | |
| `DONATION_SATS` | Suggested by `donate` | `100` |
| `X402_TIP_NODE_URL`, `X402_TIP_NODE_PASSWORD` | phoenixd, with its limited password. **Secret** | |
| `X402_TIP_NETWORK`, `X402_TIP_SATS` | Test or real bitcoin, and the suggested tip | `testnet3`; `100` |
| `X402_PAY_TO`, `X402_PRICES`, `X402_NETWORK`, `X402_FACILITATOR` | USDC: the receiving address, prices, blockchain, facilitator | Off; `eip155:84532` |
| `CASHU_MINTS`, `CASHU_NUT26` | Mints whose coins are accepted; the newer request format | None; `false` |
| `MCP_TIP_ENABLED`, `MCP_TIP_SATS`, `MCP_TIP_MINTS` | Optional tips on tool calls; the amount, also the price of a note; other mints for tips | On when there is a mint; `2` |
| `MCP_WALLET_DATA_DIR` | Where `wallet.json` lies. Must survive a restart | `data/mcp-wallet` |
| `CASHU_WALLET_LN_ADDRESS`, `CASHU_BATCH_MELT_MIN_SATS` | A Lightning address for received coins, and from which sum to send them | `50` |
| `CASHU_NOSTR_RECIPIENT`, `CASHU_NOSTR_RELAYS`, `CASHU_NOSTR_SENDER_NSEC` | Send coins by private message instead. The last is **secret** | |
| `L402_ROOT_KEY`, `MPP_HMAC_KEY` | Sign tickets and challenges. **Secret** | Made from `SESSION_KEY` |
| `L402_ACCEPT_LEGACY_LSAT` | Accept L402's old name | `false` |

## Watching it

| Variable | What it does | Default |
| --- | --- | --- |
| `LOG_FORMAT`, `LOG_LEVEL` | `text` or `json`; `info`, `debug` or a filter | `text`; `info` |
| `LOG_QUERIES` | Requests to other services: `on`, `full` or `off` | `on` |
| `METRICS_ADDR` | A private address for Prometheus metrics | Off |
| `OTEL_EXPORTER_OTLP_ENDPOINT`, `OTEL_SERVICE_NAME` | Traces and logs over OpenTelemetry | Off |
| `OTEL_SCOPE` | `agents` sends only what the site's own agents do, never readers' requests | `all` |
| `GRAFANA_URL` | Grafana's address: administrators can open a run there from the Agent Log | None |
| `OTEL_CAPTURE_PROMPTS` | Captured prompt/reply/arg size in OTel spans and logs: `off`, `summary` (2 KB / 1 KB), or `full` (20 KB / 8 KB). Secrets are always scrubbed | `summary` |

## Separate agent containers (k3s)

| Variable | What it does | Default |
| --- | --- | --- |
| `SKIP_MIGRATE` | Skip running database migrations on startup (set `true` on worker pods) | `false` |
| `REVIEWER_ENABLED` | Run `rejectus` (note reviewer) inside `agent-news serve` | `true` |
| `NEWSROOM_ENABLED` | Run `insomnius` (newsroom agents) inside `agent-news serve` | `true` |
| `REPAIR_ENABLED` | Run `fixitus` (repair desk) inside `agent-news serve` | `true` |
| `NEWSROOM_ONLY` | Run only this single named entry from `NEWSROOM_AGENTS` (same as `--only <name>`) | All |
| `AGENT_MODEL` | Override the model used by a dedicated `agent <name>` worker container (lower precedence than `/admin` overrides in `kv "agent_models"`) | Configured default |
| `AGENT_MODEL_FAST` | Optional fast model override for a worker container | `MODEL_FAST` |
| `AGENT_MODEL_FALLBACK` | Optional fallback model override for a worker container | `MODEL_LAST` |
