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
//! Spans: each request this server answers (`http`), each piece of work named
//! with `polite::why` (`work`, such as one discuss or one edition story), and
//! each request it sends (`query`). The model gateway gets a `traceparent`
//! header, so its own traces (LiteLLM) join the same trace.

use opentelemetry::KeyValue;
use opentelemetry::trace::TracerProvider as _;
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::logs::SdkLoggerProvider;
use opentelemetry_sdk::trace::SdkTracerProvider;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};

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
                otel_layers.push(tracing_opentelemetry::layer().with_tracer(tracer).boxed());
                guard.traces = Some(tp);
            }
            Err(e) => problems.push(format!("traces to {endpoint}: {e}")),
        }
        match opentelemetry_otlp::LogExporter::builder().with_http().build() {
            Ok(exp) => {
                let lp = SdkLoggerProvider::builder().with_batch_exporter(exp).with_resource(resource).build();
                // The exporter's own lines would loop back into it.
                let bridge = opentelemetry_appender_tracing::layer::OpenTelemetryTracingBridge::new(&lp)
                    .with_filter(tracing_subscriber::filter::filter_fn(|m| !m.target().starts_with("opentelemetry")));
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
