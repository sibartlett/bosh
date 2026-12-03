//! Secrets kept out of what outside requests log and say went wrong. Alone
//! in its binary: it captures the log, which tracing does per thread only
//! when no other test registers its log lines first.

#![allow(clippy::unwrap_used)]

use crate::common;

use std::io::Write;
use std::sync::{Arc, Mutex};

use common::{context, public_pinned, serve, url};
use integrations::{Budget, Call, Limits, OutsideClient, Reach, Redactor, Secret};

/// Log lines written while the test runs.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn secrets_never_appear_in_errors_or_logs() {
    let captured = Captured::default();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .with_writer({
            let captured = captured.clone();
            move || captured.clone()
        })
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let addr = serve().await;
    let public = public_pinned(addr, "hunter2");
    let mut errors = Vec::new();
    // A secret in the path, in the query, and as the host itself.
    for address in [
        format!("http://public.test:{}/to-loopback?key=hunter2", addr.port()),
        format!("http://public.test:{}/hunter2/ok", addr.port()),
        format!("http://127.0.0.1:{}/ok?key=hunter2", addr.port()),
        "http://hunter2.invalid/ok".to_owned(),
    ] {
        if let Err(err) = public.send(Call::get(url(&address))).await {
            errors.push(err.to_string());
        }
    }
    // One that's refused: nothing listens on port 9 here.
    let local = OutsideClient::new(
        context(),
        Reach::Local,
        Budget::new(context(), Limits::default()),
        Redactor::new([&Secret::new("hunter2".into())]),
    )
    .unwrap();
    errors.push(local.send(Call::get(url("http://127.0.0.1:9/hunter2"))).await.unwrap_err().to_string());

    assert_eq!(errors.len(), 4, "{errors:?}");
    let logs = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("outside request"), "the requests were logged: {logs}");
    for text in errors.iter().chain([&logs]) {
        assert!(!text.contains("hunter2"), "{text}");
    }
}
