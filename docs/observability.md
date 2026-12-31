# Agent Observability, Tracing & Storage Limits

Agent News exports structured logs, distributed OpenTelemetry traces (OTLP/HTTP), and Prometheus metrics covering both browser-side and server-side agents.

## Agent Identities

Every trace span, log line, and metric uses the agent's nickname as `agent.name` (with the source module kept in `agent.module`):

| Side | `agent.name` | `agent.module` | Role |
|---|---|---|---|
| Browser | `delegatus` | `agent_desk` | Main assistant orchestrator |
| Browser | `contrarius` | `skeptic` | Read-only debate opponent |
| Browser | `nuancius` | `fact_checker` | Triangulation desk (contextualizing, triangulation, provenance tracing, perspective mapping, evidence weighing, consensus mapping, steelmanning — no binary true/false verdicts) |
| Browser | `pendatus` | `science_desk` | Research & peer-review desk |
| Server | `lastminutus` | `edition` / `builds` | Front-page & story builder |
| Server | `rejectus` | `reviewer` | Reviewing agent (merges or declines notes) |
| Server | `insomnius` | `newsroom:<name>` | Autonomous scheduled newsroom agents |

Visitor/local-agent callers remain under `agent.caller_id` (`user:{sub}` or `agent:<thumbprint>` / `an_agent` cookie — never IP).

## Environment Variables

| Variable | Default | Purpose |
|---|---|---|
| `OTEL_EXPORTER_OTLP_ENDPOINT` | *(unset)* | OTLP/HTTP collector base URL (e.g. `http://otel-collector.monitoring.svc.cluster.local:4318`) |
| `OTEL_SERVICE_NAME` | `agent-news` | Service name attached to traces and logs |
| `OTEL_CAPTURE_PROMPTS` | `summary` | `off` (hashes/metadata only), `summary` (2 KB prompt/reply, 1 KB args), or `full` (20 KB prompt/reply, 8 KB args). Secrets are always scrubbed. |
| `LOG_FORMAT` | `text` | Set to `json` for Loki / log shippers |
| `METRICS_ADDR` | *(empty)* | Separate non-public Prometheus port (e.g. `0.0.0.0:9090`), serving `/metrics` |

## Trace Correlation (Browser → Server → LiteLLM)

- The browser assistant generates a W3C `traceparent` header and attaches it to `/api/*` calls and `POST /api/agent/log`.
- `src/http/agent.rs::turn_log` creates an `assistant.turn` root span (with child `assistant.step` spans for tool/partner/subagent steps) joined to that `traceparent`.
- Server-side agents emit spans `edition.run`, `story.build`, `review.note`, `newsroom.turn`, `mcp.tool`, and `llm.call`.
- Outbound gateway calls (`src/qlog.rs`) propagate `traceparent` so LiteLLM joins the same Tempo trace.

## Prometheus Metrics (`METRICS_ADDR/metrics`)

- Browser assistant: `assistant_turns_total{agent, status}`, `assistant_turn_seconds_total{agent}`, `assistant_tool_calls_total{tool, status}`
- LLM calls: `llm_calls_total{model, caller, status}`, `llm_call_seconds_total{model, caller}`
- Front-page & builds (`lastminutus`): `edition_runs_total{agent, status}`, `edition_run_seconds_total{agent}`, `story_builds_total{agent, kind, status}`, `story_build_seconds_total{agent, kind}`
- Reviewer (`rejectus`) & newsroom (`insomnius`): `newsroom_*`
- MCP tools: `mcp_tool_calls_total{tool, status}`

## Storage Cap (100 GiB Hard Limit) & Rotation

Because only **600 GiB** of free space remains, keep total telemetry/log storage strictly **≤ 100 GiB**:

- Recommended split: Loki **50 GiB**, Tempo **35 GiB**, Prometheus **15 GiB** (`--storage.tsdb.retention.size=15GB`).
- Native retention: 7 days on Loki (`retention_period: 168h`) and Tempo (`block_retention: 168h`).
- Automated rotation script: [rotate-telemetry.sh](file:///home/alex/Documents/altera-news/deploy/monitoring/rotate-telemetry.sh)

```sh
# Example cron entry (every 15 minutes)
*/15 * * * * /path/to/deploy/monitoring/rotate-telemetry.sh \
  --root /var/lib/monitoring \
  --warn-gib 75 --hard-gib 90 --max-gib 100 --target-gib 70 \
  --namespace-quota agent-news=40 --namespace-quota monitoring=15 --namespace-quota default=20 \
  --metrics-file /var/lib/node_exporter/textfile_collector/telemetry_storage.prom
```

Run with `--dry-run` first to inspect per-namespace disk usage before enabling pruning.

## Grafana Dashboard

Import [agent-news-agents.json](file:///home/alex/Documents/altera-news/deploy/monitoring/agent-news-agents.json) in Grafana (5 rows: Overview, Browser Assistant, Server-Side Agents, LLM & Traces, Storage & Per-Namespace Quotas).
