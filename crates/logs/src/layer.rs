//! Writes each event as a [`Line`]: the server's log file's format.

use std::fmt;
use std::io::Write;
use std::sync::Arc;

use context::Clock;
use serde_json::{Map, Value};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::Context;
use tracing_subscriber::registry::LookupSpan;

use crate::areas::{Log, area_of};
use crate::line::{Level, Line, format_time};

/// A layer writing JSON lines to `writer`, timed by `clock`.
pub struct JsonLines<W> {
    log: Log,
    clock: Arc<dyn Clock>,
    writer: W,
}

impl<W> JsonLines<W> {
    pub fn new(log: Log, clock: Arc<dyn Clock>, writer: W) -> Self {
        Self { log, clock, writer }
    }
}

/// What a span says of its request, kept with it.
#[derive(Default, Clone)]
struct OfRequest {
    id: Option<String>,
    method: Option<String>,
    route: Option<String>,
}

impl OfRequest {
    fn route(&self) -> Option<String> {
        match (&self.method, &self.route) {
            (Some(method), Some(route)) => Some(format!("{method} {route}")),
            (None, Some(route)) => Some(route.clone()),
            _ => None,
        }
    }
}

/// A span's fields that name a request: `request` in any span, and `id`
/// in the spans the APIs open for each request.
struct SpanVisitor<'a> {
    request_span: bool,
    of: &'a mut OfRequest,
}

impl SpanVisitor<'_> {
    fn take(&mut self, field: &Field, value: String) {
        match field.name() {
            "request" => self.of.id = Some(value),
            "id" if self.request_span => self.of.id = Some(value),
            "method" if self.request_span => self.of.method = Some(value),
            "route" if self.request_span => self.of.route = Some(value),
            _ => {}
        }
    }
}

impl Visit for SpanVisitor<'_> {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.take(field, value.to_owned());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.take(field, format!("{value:?}"));
    }
}

fn is_request_span(name: &str) -> bool {
    matches!(name, "request" | "jellyfin")
}

#[derive(Default)]
struct EventVisitor {
    message: String,
    fields: Map<String, Value>,
    request: Option<String>,
}

impl EventVisitor {
    fn put(&mut self, field: &Field, value: Value) {
        match field.name() {
            "message" => {
                self.message = match value {
                    Value::String(s) => s,
                    other => other.to_string(),
                }
            }
            "request" => self.request = value.as_str().map(str::to_owned).or_else(|| Some(value.to_string())),
            name if name.starts_with("log.") => {}
            name => {
                self.fields.insert(name.to_owned(), value);
            }
        }
    }
}

impl Visit for EventVisitor {
    fn record_f64(&mut self, field: &Field, value: f64) {
        self.put(field, serde_json::Number::from_f64(value).map_or(Value::Null, Value::Number));
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.put(field, value.into());
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.put(field, value.into());
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.put(field, value.into());
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.put(field, value.into());
    }

    fn record_error(&mut self, field: &Field, value: &(dyn std::error::Error + 'static)) {
        self.put(field, value.to_string().into());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.put(field, format!("{value:?}").into());
    }
}

impl<S, W> Layer<S> for JsonLines<W>
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    W: for<'a> MakeWriter<'a> + 'static,
{
    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(id) else { return };
        let mut of = OfRequest::default();
        attrs.record(&mut SpanVisitor { request_span: is_request_span(span.name()), of: &mut of });
        if of.id.is_some() || of.route.is_some() {
            span.extensions_mut().insert(of);
        }
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(id) else { return };
        let mut extensions = span.extensions_mut();
        let mut of = extensions.get_mut::<OfRequest>().cloned().unwrap_or_default();
        values.record(&mut SpanVisitor { request_span: is_request_span(span.name()), of: &mut of });
        extensions.replace(of);
    }

    fn on_event(&self, event: &Event<'_>, ctx: Context<'_, S>) {
        let meta = event.metadata();
        let mut visitor = EventVisitor::default();
        event.record(&mut visitor);
        // The nearest span that names a request.
        let mut of = None;
        if let Some(scope) = ctx.event_scope(event) {
            for span in scope {
                if let Some(found) = span.extensions().get::<OfRequest>()
                    && found.id.is_some()
                {
                    of = Some(found.clone());
                    break;
                }
            }
        }
        // The request's span is filtered out below info (a config of
        // `warn`): the request the task works for still names it.
        let request = visitor
            .request
            .or_else(|| of.as_ref().and_then(|of| of.id.clone()))
            .or_else(|| context::RequestId::current().map(|id| id.to_string()));
        let line = Line {
            time: format_time(self.clock.now()),
            level: Level::from_tracing(*meta.level()),
            area: area_of(self.log, meta.target()).to_owned(),
            target: meta.target().to_owned(),
            message: visitor.message,
            fields: visitor.fields,
            request,
            route: of.and_then(|of| of.route()),
        };
        let mut json = line.to_json();
        json.push('\n');
        let _ = self.writer.make_writer_for(meta).write_all(json.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use context::ManualClock;
    use tracing_subscriber::prelude::*;

    use super::*;

    #[derive(Clone, Default)]
    struct Buffer(Arc<Mutex<Vec<u8>>>);

    impl Write for Buffer {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> MakeWriter<'a> for Buffer {
        type Writer = Buffer;
        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }

    #[test]
    fn events_are_lines_with_their_area_fields_and_request() {
        let buffer = Buffer::default();
        let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
        let subscriber = tracing_subscriber::registry().with(JsonLines::new(Log::Server, clock, buffer.clone()));
        tracing::subscriber::with_default(subscriber, || {
            let span = tracing::info_span!("request", id = "r-1", method = "GET", route = tracing::field::Empty);
            let _in = span.enter();
            span.record("route", "/api/v1/libraries");
            tracing::warn!(target: "scan::walk", folder = 7, why = %"no access", "a folder can't be read");
            drop(_in);
            tracing::info!(target: "jobs", request = "r-2", "done");
        });
        let text = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
        let lines: Vec<Line> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines.len(), 2, "{text}");
        assert_eq!(lines[0].area, "scan");
        assert_eq!(lines[0].level, Level::Warn);
        assert_eq!(lines[0].message, "a folder can't be read");
        assert_eq!(lines[0].fields["folder"], 7);
        assert_eq!(lines[0].fields["why"], "no access");
        assert_eq!(lines[0].request.as_deref(), Some("r-1"));
        assert_eq!(lines[0].route.as_deref(), Some("GET /api/v1/libraries"));
        assert_eq!(lines[1].request.as_deref(), Some("r-2"));
        assert_eq!(lines[1].time, "2026-11-18T11:06:40.000Z");
    }
}
