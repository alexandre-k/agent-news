# Agent Observability, Tracing & Storage Limits

Agent News exports structured logs, distributed OpenTelemetry traces (OTLP/HTTP), and Prometheus metrics covering both browser-side and server-side agents.

## Agent Identities

Every trace span, log line, and metric uses the agent's nickname as `agent.name` (with the source module kept in `agent.module`):

| Side | `agent.name` | `agent.module` | Role |
|---|---|---|---|
| Browser | `knowitallus` | `agent_desk` | Main assistant orchestrator |
| Browser | `contrarius` | `skeptic` | Read-only debate opponent |
| Browser | `nuancius` | `fact_checker` | Triangulation desk (contextualizing, triangulation, provenance tracing, perspective mapping, evidence weighing, consensus mapping, steelmanning — no binary true/false verdicts) |
| Browser | `pedantus` | `science_desk` | Research & peer-review desk |
| Browser | `polyglottus` | `translator` | Translation desk (browser-side; Lingo Bridge & story translations) |
| Server | `lastminutus` | `edition` / `builds` | Front-page & story builder (`agent edition`) |
| Server | `rejectus` | `reviewer` | Reviewing agent (`agent reviewer`; merges or declines notes) |
| Server | `fixitus` | `repair` / `repair-desk` | Maintenance & repair desk (`agent repair`) |
| Server | `insomnius` | `newsroom:<name>` | Autonomous scheduled newsroom agents (`agent newsroom --only <name>`) |

Visitor/local-agent callers remain under `agent.caller_id` (`user:{sub}` or `agent:<thumbprint>` / `an_agent` cookie — never IP).

## Every Run, Step by Step

Each piece of work of the site's own agents (a newsroom turn, a review, a repair, a story's build, a front page) is a **run** (`src/editorial/runs.rs`). It keeps every step in the order it happened, each with its time: the story it took up, what it read, the wait for a model slot, each model call (model, time, tokens, what was sent, what came back), an answer the site couldn't use and why, the links it tested, its decision or note. It also keeps how the run ended and why, as a code: `timeout`, `busy`, `model`, `key`, `length` (cut off at its length limit), `empty`, `nojson`, `check` (its `why` says what was wrong), `sources`, `nostory`, `skip`, `gone`, `same`, `other`.

| Where | What |
|---|---|
| The Agent Log page, "Every run, step by step" | All runs, newest first, with the reader's own calls between them. Filters, each run's JSON to copy, and a link to it (`/agent-log#run-…`). The bar with the agents' faces and a story's log lead there |
| `GET /api/agent-runs` | `limit`, `before` (the last run's `at`), `agent` (`newsroom:skeptic`, `reviewer`, `builds`, `edition`), `story`, `result` (`failed`…), `steps=1` for every step |
| `GET /api/agent-runs/{id}` | One run with its steps |
| Loki | One JSON line for each start, step and end |
| Prometheus | `agent_runs_total{agent, module, result, reason}` |

Everyone can read who did what, when, how it ended and why. **Only a signed-in administrator** also gets what was sent to the model, its answer as it stood, and errors in the words of the service that gave them: a prompt holds the outlets' full articles, which are not the site's to publish. The build of a story that a reader started shows once the story is published. Runs are kept 14 days in `agent_runs` and `agent_steps`.

When a reader or another agent asked one of the site's agents by name (`ask_agent`, or `@insomnius` in the chat), its run has a first step `asked` and ends as `answered` (or `note` when it published one). Everyone sees that it was asked; the request's words are for administrators.

What the agents of the assistant did for a reader (`knowitallus`, `contrarius`…) is kept in that reader's browser alone, with the same steps and the same button to copy it.

### In Loki

The lines have the target `agent_run`. These fields are structured metadata, so they filter without parsing: `agent_run` (the run's id), `agent_name`, `agent_module`, `agent_event` (`start`, `step`, `end`), `agent_step`, `agent_result`, `agent_reason`, `agent_story`, `trace_id`. The line itself is JSON.

```logql
# How each run ended, and why
{service_name="agent-news"} | agent_event="end" | json | line_format "{{.module}} {{.result}} {{.reason}} {{.title}} {{.error}}"
# One run, step by step
{service_name="agent-news"} | agent_run="run-0123456789abcdef" | json
# What failed because the model was too slow
{service_name="agent-news"} | agent_event="end" | agent_reason="timeout"
```

With no collector and `LOG_FORMAT=json`, the same lines go to the server's own output, for a shipper that reads it. As text they are left out: a prompt is too long for a terminal.

## Environment Variables

| Variable | Default | Purpose |
|---|---|---|
| `OTEL_EXPORTER_OTLP_ENDPOINT` | *(unset)* | OTLP/HTTP collector base URL (e.g. `http://otel-collector.monitoring.svc.cluster.local:4318`) |
| `OTEL_SERVICE_NAME` | `agent-news` | Service name attached to traces and logs |
| `OTEL_CAPTURE_PROMPTS` | `summary` | `off` (hashes/metadata only), `summary` (2 KB prompt/reply, 1 KB args), or `full` (20 KB prompt/reply, 8 KB args). Secrets are always scrubbed. |
| `OTEL_SCOPE` | `all` | `agents`: export only the site's own agents' runs, with the warnings and errors on the way. Readers' requests (with their addresses and browsers) and their questions to the assistant stay out |
| `GRAFANA_URL` | *(empty)* | Grafana's address, such as `http://grafana.home.arpa`: administrators get "Open in Grafana" on each run |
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
- Reviewer (`rejectus`), repair desk (`fixitus`) & newsroom (`insomnius`): `newsroom_*`, `agent_runs_total`
- Per-container workers: set `OTEL_SERVICE_NAME` per Deployment (`lastminutus`, `rejectus`, `fixitus`, `insomnius-<name>`) and filter by the dashboard's **Container / service** variable.
- Runs of the site's agents: `agent_runs_total{agent, module, result, reason}`
- MCP tools: `mcp_tool_calls_total{tool, status}`
- MCP caller auth/payment: `mcp_caller_calls_total{signature, account, payment}`
- Readers & agents (no IPs): `reader_requests_total{kind, page}`, `readers_active_today{kind}` (SHA-256-hashed, rotated at UTC midnight)
- Admin-only IP overview (never in Prometheus): `GET /api/admin/traffic?limit=100` (bounded rolling 24h in-memory table with offline cloud-CIDR and User-Agent datacenter likelihood)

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

Import [agent-news-agents.json](../deploy/monitoring/agent-news-agents.json) in Grafana. Its first row has every run and its steps, with boxes to choose an agent, a result or one run. The panels name their data sources by uid, `prometheus` and `loki`: a panel that names none asks Grafana's default one, and a Loki query sent to Prometheus fails with "unexpected character: '|'".
