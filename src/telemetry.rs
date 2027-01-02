//! Logs and traces.
//!
//! Every log line goes through `tracing`, so it carries its level, its module
//! (`target`) and the span it ran in. Environment:
//!
//! * LOG_FORMAT: `text` (the default, for a terminal) or `json`, one JSON object
//!   per line with every field, for Loki or any log shipper reading stdout.
//! * LOG_LEVEL (or RUST_LOG): which lines, such as `info` (the default),
//!   `debug`, or `info,altera_news::crawl::search=debug`.
//!   Levels: ERROR when something failed: any request answered or received
//!   with a 4xx or 5xx (with who asked, their User-Agent and why), a model
//!   call, a job, a build, storage; WARN when the work goes on degraded (a
//!   source skipped, a partial translation, a slow answer); INFO for
//!   what happened (jobs and build stages, changes made, passes done); DEBUG for
//!   each step (model answers, build progress, ordinary requests); TRACE for
//!   what an open page polls every few seconds (/api/admin/activity, jobs).
//! * LOG_QUERIES: `on` (default), `full` or `off`: each request this server
//!   sends to another service (qlog.rs).
//! * OTEL_EXPORTER_OTLP_ENDPOINT, such as
//!   http://otel-collector.monitoring.svc.cluster.local:4318: when set, traces
//!   and logs also go there over OTLP/HTTP (to Tempo and Loki through the
//!   collector). OTEL_SERVICE_NAME names the service (default `agent-news`);
//!   the other standard OTEL_* variables apply too.
//!
//! * OTEL_SCOPE: `all` (the default), or `agents`: only what the site's own agents do
//!   (src/editorial/runs.rs) goes to the collector, with the warnings and errors on the
//!   way. Readers' requests, with their addresses and browsers, and their questions to
//!   the assistant then stay in this server's own log.
//!
//! * OTEL_CAPTURE_PROMPTS: `off`, `summary` (default: clip prompt/reply to 2 KB,
//!   args to 1 KB), or `full` (clip to 20 KB). Secrets are always scrubbed.
//!
//! Spans: each request this server answers (`http`), each piece of work named
//! with `polite::why` (`work`, such as one discuss or one edition story), and
//! each request it sends (`query`). The model gateway gets a `traceparent`
//! header, so its own traces (LiteLLM) join the same trace.

use opentelemetry::KeyValue;
use opentelemetry::trace::TracerProvider as _;
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::logs::SdkLoggerProvider;
use opentelemetry_sdk::trace::SdkTracerProvider;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::sync::{LazyLock, Mutex};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};

/// How much prompt/completion/tool-arg text is attached to OTel spans and logs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureMode {
    Off,
    Summary,
    Full,
}

impl CaptureMode {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" | "none" | "false" | "0" => Self::Off,
            "full" | "all" => Self::Full,
            _ => Self::Summary,
        }
    }

    pub fn prompt_limit(self) -> usize {
        match self {
            Self::Off => 0,
            Self::Summary => 2_000,
            Self::Full => 20_000,
        }
    }

    pub fn args_limit(self) -> usize {
        match self {
            Self::Off => 0,
            Self::Summary => 1_000,
            Self::Full => 8_000,
        }
    }
}

static CAPTURE_MODE: LazyLock<Mutex<CaptureMode>> = LazyLock::new(|| {
    Mutex::new(CaptureMode::parse(&env("OTEL_CAPTURE_PROMPTS").unwrap_or_default()))
});

pub fn capture_mode() -> CaptureMode {
    *CAPTURE_MODE.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn set_capture_mode(mode: CaptureMode) {
    *CAPTURE_MODE.lock().unwrap_or_else(|e| e.into_inner()) = mode;
}

/// Map a code/config module identifier to its nickname identity (used as `agent.name`).
pub fn agent_identity(module: &str) -> &'static str {
    match module.trim().to_ascii_lowercase().as_str() {
        "agent_desk" | "desk" | "delegatus" | "knowitallus" => "knowitallus",
        "skeptic" | "contrarius" => "contrarius",
        "fact_checker" | "triangulation" | "nuancius" => "nuancius",
        "science_desk" | "science" | "pedantus" | "pendatus" => "pedantus",
        "translator" | "translate" | "polyglottus" => "polyglottus",
        "edition" | "builds" | "story_builder" | "lastminutus" => "lastminutus",
        "reviewer" | "review" | "rejectus" => "rejectus",
        "repair" | "repair-desk" | "newsroom:repair-desk" | "fixitus" => "fixitus",
        "newsroom" | "insomnius" => "insomnius",
        _ if module.starts_with("newsroom:") => "insomnius",
        _ => "knowitallus",
    }
}

/// Short SHA-256 fingerprint (12 hex chars) of a system prompt.
pub fn prompt_hash(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    hex::encode(&digest[..6])
}

/// Scrub common credential/key patterns from prompts, args, replies, and error strings.
pub fn scrub_secrets(input: &str) -> String {
    let mut out = input.to_string();
    for marker in ["authorization:", "x-api-key:", "cookie:", "set-cookie:", "bearer "] {
        let mut rebuilt = String::with_capacity(out.len());
        let mut rest = out.as_str();
        while let Some(pos) = rest.to_ascii_lowercase().find(marker) {
            let start = pos + marker.len();
            rebuilt.push_str(&rest[..start]);
            let tail = &rest[start..];
            let trimmed_len = tail.len() - tail.trim_start().len();
            rebuilt.push_str(&tail[..trimmed_len]);
            let after_ws = &tail[trimmed_len..];
            let end = after_ws
                .find(['\n', '\r', '"', '\'', ',', ';'])
                .unwrap_or(after_ws.len());
            rebuilt.push_str("[REDACTED]");
            rest = &after_ws[end..];
        }
        rebuilt.push_str(rest);
        out = rebuilt;
    }
    // Redact sk-... / ghp_... style inline API keys.
    let mut final_out = String::with_capacity(out.len());
    let mut i = 0;
    let bytes = out.as_bytes();
    while i < bytes.len() {
        let slice = &out[i..];
        let is_key = slice.starts_with("sk-") || slice.starts_with("ghp_");
        if is_key {
            let prefix_len = if slice.starts_with("sk-") { 3 } else { 4 };
            let rest = &slice[prefix_len..];
            let key_len = rest
                .find(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
                .unwrap_or(rest.len());
            if key_len >= 12 {
                final_out.push_str("[REDACTED_KEY]");
                i += prefix_len + key_len;
                continue;
            }
        }
        if let Some(ch) = slice.chars().next() {
            final_out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    final_out
}

/// Scrub secrets and clip text according to `OTEL_CAPTURE_PROMPTS`.
pub fn clip_captured(text: &str, is_args: bool) -> String {
    let mode = capture_mode();
    let limit = if is_args { mode.args_limit() } else { mode.prompt_limit() };
    if limit == 0 || text.is_empty() {
        return String::new();
    }
    crate::util::clip(&scrub_secrets(text), limit)
}

/// Current W3C trace id (32 hex chars) from the active tracing span, if exported.
pub fn current_trace_id() -> String {
    use opentelemetry::trace::TraceContextExt;
    use tracing_opentelemetry::OpenTelemetrySpanExt;
    let cx = tracing::Span::current().context();
    let sc = cx.span().span_context().clone();
    if sc.is_valid() {
        sc.trace_id().to_string()
    } else {
        String::new()
    }
}

/// Prometheus counters/sums for browser assistant, LLM, MCP, edition, and story builds.
#[derive(Default)]
struct AgentMetrics {
    assistant_turns: BTreeMap<(String, String), u64>,
    assistant_turn_secs: BTreeMap<String, f64>,
    assistant_tools: BTreeMap<(String, String), u64>,
    llm_calls: BTreeMap<(String, String, String), u64>,
    llm_call_secs: BTreeMap<(String, String), f64>,
    edition_runs: BTreeMap<String, u64>,
    edition_run_secs: f64,
    story_builds: BTreeMap<(String, String), u64>,
    story_build_secs: BTreeMap<String, f64>,
    mcp_tools: BTreeMap<(String, String), u64>,
    reader_requests: BTreeMap<(String, String), u64>,
    active_day: i64,
    active_callers: BTreeMap<&'static str, HashSet<String>>,
}

static AGENT_METRICS: LazyLock<Mutex<AgentMetrics>> = LazyLock::new(|| Mutex::new(AgentMetrics::default()));

fn prom_esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', " ")
}

pub fn record_assistant_turn(agent: &str, status: &str, seconds: f64) {
    let mut m = AGENT_METRICS.lock().unwrap_or_else(|e| e.into_inner());
    let name = agent_identity(agent).to_string();
    *m.assistant_turns.entry((name.clone(), status.to_string())).or_default() += 1;
    *m.assistant_turn_secs.entry(name).or_default() += seconds.max(0.0);
}

pub fn record_assistant_tool(tool: &str, status: &str) {
    let mut m = AGENT_METRICS.lock().unwrap_or_else(|e| e.into_inner());
    *m.assistant_tools.entry((tool.to_string(), status.to_string())).or_default() += 1;
}

pub fn record_llm_call(model: &str, caller: &str, status: &str, seconds: f64) {
    let mut m = AGENT_METRICS.lock().unwrap_or_else(|e| e.into_inner());
    *m.llm_calls
        .entry((model.to_string(), caller.to_string(), status.to_string()))
        .or_default() += 1;
    *m.llm_call_secs.entry((model.to_string(), caller.to_string())).or_default() += seconds.max(0.0);
}

pub fn record_edition_run(status: &str, seconds: f64) {
    let mut m = AGENT_METRICS.lock().unwrap_or_else(|e| e.into_inner());
    *m.edition_runs.entry(status.to_string()).or_default() += 1;
    m.edition_run_secs += seconds.max(0.0);
}

pub fn record_story_build(kind: &str, status: &str, seconds: f64) {
    let mut m = AGENT_METRICS.lock().unwrap_or_else(|e| e.into_inner());
    *m.story_builds.entry((kind.to_string(), status.to_string())).or_default() += 1;
    *m.story_build_secs.entry(kind.to_string()).or_default() += seconds.max(0.0);
}

pub fn record_mcp_tool(tool: &str, status: &str) {
    let mut m = AGENT_METRICS.lock().unwrap_or_else(|e| e.into_inner());
    *m.mcp_tools.entry((tool.to_string(), status.to_string())).or_default() += 1;
}

/// Fixed kinds emitted by `readers_active_today` even when zero.
pub const ACTIVE_CALLER_KINDS: &[&str] = &["human_signed_in", "local_agent", "mcp_caller"];

/// Count one human, bot-blocked, MCP, or browser-assistant request (no IP labels).
pub fn record_reader_request(kind: &str, page: &str) {
    let mut m = AGENT_METRICS.lock().unwrap_or_else(|e| e.into_inner());
    *m.reader_requests
        .entry((kind.to_string(), page.to_string()))
        .or_default() += 1;
}

/// Record a privacy-safe daily active caller (SHA-256 hashed, rotated at UTC midnight).
pub fn record_active_caller(kind: &'static str, raw_id: &str) {
    let id = raw_id.trim();
    if id.is_empty() {
        return;
    }
    let today = crate::now().div_euclid(86_400);
    record_active_caller_on(kind, id, today);
}

fn record_active_caller_on(kind: &'static str, id: &str, day: i64) {
    let mut m = AGENT_METRICS.lock().unwrap_or_else(|e| e.into_inner());
    if m.active_day != day {
        m.active_day = day;
        m.active_callers.clear();
    }
    let digest = Sha256::digest(format!("{day}:{kind}:{id}").as_bytes());
    let key = hex::encode(&digest[..8]);
    let set = m.active_callers.entry(kind).or_default();
    if set.len() < 50_000 {
        set.insert(key);
    }
}

/// Format agent, LLM, MCP, edition, and build metrics in Prometheus text exposition format.
pub fn agent_metrics() -> String {
    let m = AGENT_METRICS.lock().unwrap_or_else(|e| e.into_inner());
    let mut o = String::new();
    let _ = writeln!(o, "# HELP assistant_turns_total Browser assistant turns by agent nickname and status.\n# TYPE assistant_turns_total counter");
    for ((agent, status), v) in &m.assistant_turns {
        let _ = writeln!(o, "assistant_turns_total{{agent=\"{}\",status=\"{}\"}} {v}", prom_esc(agent), prom_esc(status));
    }
    let _ = writeln!(o, "# HELP assistant_turn_seconds_total Total seconds spent in browser assistant turns.\n# TYPE assistant_turn_seconds_total counter");
    for (agent, v) in &m.assistant_turn_secs {
        let _ = writeln!(o, "assistant_turn_seconds_total{{agent=\"{}\"}} {v:.3}", prom_esc(agent));
    }
    let _ = writeln!(o, "# HELP assistant_tool_calls_total Browser assistant tool calls by tool and status.\n# TYPE assistant_tool_calls_total counter");
    for ((tool, status), v) in &m.assistant_tools {
        let _ = writeln!(o, "assistant_tool_calls_total{{tool=\"{}\",status=\"{}\"}} {v}", prom_esc(tool), prom_esc(status));
    }
    let _ = writeln!(o, "# HELP llm_calls_total Server LLM calls by model, caller, and status.\n# TYPE llm_calls_total counter");
    for ((model, caller, status), v) in &m.llm_calls {
        let _ = writeln!(o, "llm_calls_total{{model=\"{}\",caller=\"{}\",status=\"{}\"}} {v}", prom_esc(model), prom_esc(caller), prom_esc(status));
    }
    let _ = writeln!(o, "# HELP llm_call_seconds_total Total seconds spent in server LLM calls.\n# TYPE llm_call_seconds_total counter");
    for ((model, caller), v) in &m.llm_call_secs {
        let _ = writeln!(o, "llm_call_seconds_total{{model=\"{}\",caller=\"{}\"}} {v:.3}", prom_esc(model), prom_esc(caller));
    }
    let _ = writeln!(o, "# HELP edition_runs_total Front-page edition runs (lastminutus) by status.\n# TYPE edition_runs_total counter");
    for (status, v) in &m.edition_runs {
        let _ = writeln!(o, "edition_runs_total{{agent=\"lastminutus\",status=\"{}\"}} {v}", prom_esc(status));
    }
    let _ = writeln!(o, "# HELP edition_run_seconds_total Total seconds spent in edition runs.\n# TYPE edition_run_seconds_total counter");
    let _ = writeln!(o, "edition_run_seconds_total{{agent=\"lastminutus\"}} {:.3}", m.edition_run_secs);
    let _ = writeln!(o, "# HELP story_builds_total Story builds (lastminutus) by kind and status.\n# TYPE story_builds_total counter");
    for ((kind, status), v) in &m.story_builds {
        let _ = writeln!(o, "story_builds_total{{agent=\"lastminutus\",kind=\"{}\",status=\"{}\"}} {v}", prom_esc(kind), prom_esc(status));
    }
    let _ = writeln!(o, "# HELP story_build_seconds_total Total seconds spent in story builds.\n# TYPE story_build_seconds_total counter");
    for (kind, v) in &m.story_build_secs {
        let _ = writeln!(o, "story_build_seconds_total{{agent=\"lastminutus\",kind=\"{}\"}} {v:.3}", prom_esc(kind));
    }
    let _ = writeln!(o, "# HELP mcp_tool_calls_total MCP tool calls by tool and status.\n# TYPE mcp_tool_calls_total counter");
    for ((tool, status), v) in &m.mcp_tools {
        let _ = writeln!(o, "mcp_tool_calls_total{{tool=\"{}\",status=\"{}\"}} {v}", prom_esc(tool), prom_esc(status));
    }
    let _ = writeln!(o, "# HELP reader_requests_total Requests by reader kind and page class (no IPs).\n# TYPE reader_requests_total counter");
    for ((kind, page), v) in &m.reader_requests {
        let _ = writeln!(o, "reader_requests_total{{kind=\"{}\",page=\"{}\"}} {v}", prom_esc(kind), prom_esc(page));
    }
    let today = crate::now().div_euclid(86_400);
    let _ = writeln!(o, "# HELP readers_active_today Unique daily active callers by kind (hashed, rotated at UTC midnight).\n# TYPE readers_active_today gauge");
    for kind in ACTIVE_CALLER_KINDS {
        let count = if m.active_day == today {
            m.active_callers.get(kind).map_or(0, HashSet::len)
        } else {
            0
        };
        let _ = writeln!(o, "readers_active_today{{kind=\"{kind}\"}} {count}");
    }
    o
}

/// Flushes what is still buffered for the collector when the server stops.
pub struct Guard {
    traces: Option<SdkTracerProvider>,
    logs: Option<SdkLoggerProvider>,
}

impl Guard {
    pub fn shutdown(&mut self) {
        if let Some(t) = self.traces.take() {
            let _ = t.shutdown();
        }
        if let Some(l) = self.logs.take() {
            let _ = l.shutdown();
        }
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn env(k: &str) -> Option<String> {
    std::env::var(k).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

/// Libraries speak only when something is wrong, unless LOG_LEVEL says more.
const QUIET: &str = "info,hyper=warn,hyper_util=warn,reqwest=warn,h2=warn,rustls=warn,tokio_postgres=warn,opentelemetry=warn,opentelemetry_sdk=warn,opentelemetry_otlp=warn";

fn filter() -> EnvFilter {
    let wanted = env("LOG_LEVEL").or_else(|| env("RUST_LOG"));
    let spec = match wanted {
        // A bare level ("debug") keeps the libraries quiet; a full spec is used as written.
        Some(w) if !w.contains('=') && !w.contains(',') => QUIET.replacen("info", &w, 1),
        Some(w) => w,
        None => QUIET.into(),
    };
    EnvFilter::try_new(&spec).unwrap_or_else(|e| {
        eprintln!("LOG_LEVEL {spec:?}: {e}; using info");
        EnvFilter::new(QUIET)
    })
}

/// The target of the lines that tell what an agent did in a run.
const RUNS: &str = "agent_run";
/// The spans that are a run of one of the site's agents.
const RUN_SPANS: &[&str] = &["newsroom.turn", "review.note", "story.build", "edition.run"];

/// Whether a span, or an event on one, goes to the trace store. A run's steps go to the logs alone.
fn to_traces(target: &str, name: &str, agents_only: bool, in_run: bool) -> bool {
    target != RUNS && (!agents_only || in_run || RUN_SPANS.contains(&name))
}

/// Whether a line goes to the log store. The exporter's own lines would loop back into it.
fn to_logs(target: &str, level: tracing::Level, agents_only: bool, in_run: bool) -> bool {
    !target.starts_with("opentelemetry") && (!agents_only || target == RUNS || (in_run && level <= tracing::Level::WARN))
}

/// Start logging (and exporting, when configured). Call once, first thing.
pub fn init() -> Guard {
    crate::qlog::set_level(crate::qlog::parse_level(&env("LOG_QUERIES").unwrap_or_default()));
    let json = env("LOG_FORMAT").is_some_and(|f| f.eq_ignore_ascii_case("json"));
    let stdout = if json {
        tracing_subscriber::fmt::layer()
            .json()
            .flatten_event(true)
            .with_current_span(true)
            .with_span_list(false)
            .with_writer(std::io::stderr)
            .boxed()
    } else {
        tracing_subscriber::fmt::layer().with_writer(std::io::stderr).with_target(true).boxed()
    };
    // An agent's every step, with what it asked and got (runs.rs), is for a log store: here
    // it is only when this output is what the store reads.
    let steps_here = json && env("OTEL_EXPORTER_OTLP_ENDPOINT").is_none();
    let stdout = stdout.with_filter(tracing_subscriber::filter::filter_fn(move |m| steps_here || m.target() != RUNS));
    let agents_only = env("OTEL_SCOPE").is_some_and(|s| s.eq_ignore_ascii_case("agents"));

    let mut guard = Guard { traces: None, logs: None };
    let mut problems = vec![];
    let mut otel_layers: Vec<Box<dyn Layer<_> + Send + Sync>> = vec![];
    if let Some(endpoint) = env("OTEL_EXPORTER_OTLP_ENDPOINT") {
        let resource = Resource::builder()
            .with_service_name(env("OTEL_SERVICE_NAME").unwrap_or_else(|| "agent-news".into()))
            .with_attribute(KeyValue::new("service.version", crate::util::version()))
            .build();
        opentelemetry::global::set_text_map_propagator(opentelemetry_sdk::propagation::TraceContextPropagator::new());
        match opentelemetry_otlp::SpanExporter::builder().with_http().build() {
            Ok(exp) => {
                let tp = SdkTracerProvider::builder().with_batch_exporter(exp).with_resource(resource.clone()).build();
                let tracer = tp.tracer("agent-news");
                let spans = tracing_opentelemetry::layer()
                    .with_tracer(tracer)
                    .with_filter(tracing_subscriber::filter::dynamic_filter_fn(move |m, _| to_traces(m.target(), m.name(), agents_only, crate::editorial::runs::inside())));
                otel_layers.push(spans.boxed());
                guard.traces = Some(tp);
            }
            Err(e) => problems.push(format!("traces to {endpoint}: {e}")),
        }
        match opentelemetry_otlp::LogExporter::builder().with_http().build() {
            Ok(exp) => {
                let lp = SdkLoggerProvider::builder().with_batch_exporter(exp).with_resource(resource).build();
                let bridge = opentelemetry_appender_tracing::layer::OpenTelemetryTracingBridge::new(&lp)
                    .with_filter(tracing_subscriber::filter::dynamic_filter_fn(move |m, _| to_logs(m.target(), *m.level(), agents_only, crate::editorial::runs::inside())));
                otel_layers.push(bridge.boxed());
                guard.logs = Some(lp);
            }
            Err(e) => problems.push(format!("logs to {endpoint}: {e}")),
        }
    }
    let exporting = !otel_layers.is_empty();
    // An empty Vec of layers would say "never" to every log line and silence
    // them all, so the exporters are added only when there are some.
    let otel = (!otel_layers.is_empty()).then_some(otel_layers);
    tracing_subscriber::registry().with(filter()).with(stdout).with(otel).init();
    for p in problems {
        tracing::warn!("telemetry: could not start exporting {p}");
    }
    if exporting {
        tracing::info!(
            endpoint = %env("OTEL_EXPORTER_OTLP_ENDPOINT").unwrap_or_default(),
            "telemetry: sending traces and logs over OTLP"
        );
    }
    guard
}

/// Header names and values for the current trace (`traceparent`), to pass to a
/// service that joins it. Empty when nothing is exported.
pub fn trace_headers() -> Vec<(String, String)> {
    use tracing_opentelemetry::OpenTelemetrySpanExt;
    struct Collect(Vec<(String, String)>);
    impl opentelemetry::propagation::Injector for Collect {
        fn set(&mut self, key: &str, value: String) {
            self.0.push((key.to_string(), value));
        }
    }
    let cx = tracing::Span::current().context();
    let mut c = Collect(vec![]);
    opentelemetry::global::get_text_map_propagator(|p| p.inject_context(&cx, &mut c));
    c.0
}

/// Join a trace a caller started (its `traceparent`), if any.
pub fn join_trace(span: &tracing::Span, headers: &axum::http::HeaderMap) {
    use tracing_opentelemetry::OpenTelemetrySpanExt;
    struct Read<'a>(&'a axum::http::HeaderMap);
    impl opentelemetry::propagation::Extractor for Read<'_> {
        fn get(&self, key: &str) -> Option<&str> {
            self.0.get(key).and_then(|v| v.to_str().ok())
        }
        fn keys(&self) -> Vec<&str> {
            self.0.keys().map(|k| k.as_str()).collect()
        }
    }
    let cx = opentelemetry::global::get_text_map_propagator(|p| p.extract(&Read(headers)));
    let _ = span.set_parent(cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nicknames_map_cleanly() {
        assert_eq!(agent_identity("agent_desk"), "knowitallus");
        assert_eq!(agent_identity("skeptic"), "contrarius");
        assert_eq!(agent_identity("fact_checker"), "nuancius");
        assert_eq!(agent_identity("science_desk"), "pedantus");
        assert_eq!(agent_identity("translator"), "polyglottus");
        assert_eq!(agent_identity("polyglottus"), "polyglottus");
        assert_eq!(agent_identity("edition"), "lastminutus");
        assert_eq!(agent_identity("reviewer"), "rejectus");
        assert_eq!(agent_identity("repair"), "fixitus");
        assert_eq!(agent_identity("repair-desk"), "fixitus");
        assert_eq!(agent_identity("newsroom:hermes"), "insomnius");
    }

    #[test]
    fn only_what_agents_do_leaves_with_otel_scope_agents() {
        use tracing::Level;
        // A reader's request, and what happens in it.
        assert!(!to_traces("agent_news::http", "http", true, false));
        assert!(!to_traces("agent_news::llm", "llm.call", true, false));
        assert!(!to_logs("agent_news::http", Level::ERROR, true, false));
        // An agent's run: its span opens just outside it.
        assert!(to_traces("agent_news::editorial::newsroom", "newsroom.turn", true, false));
        assert!(to_traces("agent_news::llm", "llm.call", true, true));
        assert!(to_logs(RUNS, Level::INFO, true, true));
        assert!(to_logs("agent_news::llm", Level::WARN, true, true));
        assert!(!to_logs("agent_news::qlog", Level::INFO, true, true));
        // With no scope everything goes, but never a run's steps twice, nor the exporter's own lines.
        assert!(to_traces("agent_news::http", "http", false, false));
        assert!(to_logs("agent_news::http", Level::INFO, false, false));
        assert!(!to_traces(RUNS, "event", false, true));
        assert!(!to_logs("opentelemetry_sdk", Level::ERROR, false, false));
    }

    #[test]
    fn secret_scrubbing_redacts_headers_and_keys() {
        let raw = "Authorization: Bearer abc.def.ghi\nX-Api-Key: secret123\nkey=sk-1234567890abcdef";
        let scrubbed = scrub_secrets(raw);
        assert!(!scrubbed.contains("abc.def.ghi"));
        assert!(!scrubbed.contains("secret123"));
        assert!(!scrubbed.contains("sk-1234567890abcdef"));
        assert!(scrubbed.contains("[REDACTED]"));
        assert!(scrubbed.contains("[REDACTED_KEY]"));
    }

    #[test]
    fn agent_metrics_formats_prometheus_output() {
        record_assistant_turn("skeptic", "ok", 1.5);
        record_edition_run("ok", 12.0);
        record_story_build("discuss", "ok", 3.2);
        record_mcp_tool("get_sources", "ok");
        record_reader_request("human", "story");
        record_active_caller("human_signed_in", "user:alice");
        let text = agent_metrics();
        assert!(text.contains("assistant_turns_total{agent=\"contrarius\",status=\"ok\"}"));
        assert!(text.contains("edition_runs_total{agent=\"lastminutus\",status=\"ok\"}"));
        assert!(text.contains("story_builds_total{agent=\"lastminutus\",kind=\"discuss\",status=\"ok\"}"));
        assert!(text.contains("mcp_tool_calls_total{tool=\"get_sources\",status=\"ok\"}"));
        assert!(text.contains("reader_requests_total{kind=\"human\",page=\"story\"}"));
        assert!(text.contains("readers_active_today{kind=\"human_signed_in\"}"));
        assert!(text.contains("readers_active_today{kind=\"local_agent\"}"));
        assert!(text.contains("readers_active_today{kind=\"mcp_caller\"}"));
    }

    #[test]
    fn combined_metrics_have_no_duplicate_type_headers() {
        let combined = crate::editorial::newsroom::metrics()
            + &crate::editorial::runs::metrics()
            + &agent_metrics()
            + &crate::mcp::identity::metrics();
        let mut seen = HashSet::new();
        for line in combined.lines() {
            if let Some(rest) = line.strip_prefix("# TYPE ") {
                let name = rest.split_whitespace().next().unwrap_or("");
                assert!(seen.insert(name.to_string()), "duplicate # TYPE {name}");
            }
        }
    }

    #[test]
    fn active_callers_rotate_on_new_utc_day() {
        record_active_caller_on("local_agent", "agent:test-rot", 20_000);
        record_active_caller_on("local_agent", "agent:test-rot", 20_001);
        let m = AGENT_METRICS.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(m.active_day, 20_001);
        assert_eq!(m.active_callers.get("local_agent").map_or(0, HashSet::len), 1);
    }
}
