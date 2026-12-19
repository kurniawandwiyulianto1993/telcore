use metrics_exporter_prometheus::{PrometheusBuilder, PrometheusHandle};
use tracing_subscriber::{fmt::MakeWriter, EnvFilter};

/// Initializes structured JSON tracing to stdout for a Telcore service binary.
pub fn init_json_tracing(service_name: &str) {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,telcore=debug"));

    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .json()
        .with_current_span(true)
        .with_span_list(true)
        .with_target(true)
        .try_init();

    tracing::info!(
        service = service_name,
        "structured JSON tracing initialized"
    );
}

/// Builds a JSON tracing subscriber writing to a custom writer (used in tests and services).
pub fn build_json_subscriber<W>(writer: W) -> impl tracing::Subscriber + Send + Sync
where
    W: for<'a> MakeWriter<'a> + Send + Sync + 'static,
{
    tracing_subscriber::fmt()
        .with_writer(writer)
        .json()
        .with_current_span(true)
        .with_span_list(true)
        .with_target(true)
        .finish()
}

/// Installs a Prometheus metrics recorder handle compatible with Prometheus/VictoriaMetrics.
pub fn init_prometheus_recorder() -> Result<PrometheusHandle, String> {
    PrometheusBuilder::new()
        .install_recorder()
        .map_err(|err| format!("failed to install prometheus recorder: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::{Arc, Mutex};
    use tracing::info;

    #[derive(Clone, Default)]
    struct BufferWriter(Arc<Mutex<Vec<u8>>>);

    impl Write for BufferWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().expect("lock").extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> MakeWriter<'a> for BufferWriter {
        type Writer = BufferWriter;
        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }

    #[test]
    fn json_tracing_emits_structured_json_with_trace_id() {
        let buf = BufferWriter::default();
        let subscriber = build_json_subscriber(buf.clone());

        tracing::subscriber::with_default(subscriber, || {
            let span = tracing::info_span!("worker_event", trace_id = "trace-abc-123");
            let _guard = span.enter();
            info!(event_type = "infra.ping", "processed event");
        });

        let output = String::from_utf8(buf.0.lock().expect("lock").clone()).expect("utf8");
        let parsed: serde_json::Value =
            serde_json::from_str(output.trim()).expect("log line must be valid JSON");
        assert_eq!(parsed["span"]["trace_id"], "trace-abc-123");
        assert_eq!(parsed["fields"]["message"], "processed event");
    }
}
