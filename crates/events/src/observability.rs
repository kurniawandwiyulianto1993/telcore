use metrics_exporter_prometheus::PrometheusHandle;
use std::io::Write;
use tracing_subscriber::fmt::MakeWriter;

/// Initializes structured JSON tracing to stdout for a Telcore service binary.
pub fn init_json_tracing(_service_name: &str) {
    todo!("implement init_json_tracing")
}

/// Builds a JSON tracing subscriber writing to a custom writer (used in tests and services).
pub fn build_json_subscriber<W>(_writer: W) -> impl tracing::Subscriber + Send + Sync
where
    W: for<'a> MakeWriter<'a> + Send + Sync + 'static,
{
    let _ = _writer;
    todo!("implement build_json_subscriber");
    #[allow(unreachable_code)]
    tracing_subscriber::fmt().json().finish()
}

/// Installs or builds a Prometheus metrics recorder handle compatible with Prometheus/VictoriaMetrics.
pub fn init_prometheus_recorder() -> Result<PrometheusHandle, String> {
    todo!("implement init_prometheus_recorder")
}

#[cfg(test)]
mod tests {
    use super::*;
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
