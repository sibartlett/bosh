//! What providers that stream over HTTP share: counting the connections
//! this server holds, tuning an address through the connection's
//! [`OutsideClient`], and fetching a logo.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use bytes::Bytes;
use futures_util::StreamExt;
use integrations::{Call, OutsideClient, OutsideError};
use url::Url;

use crate::{LiveError, LiveResult as Result, Locator, PICTURE_AT_MOST, Place, Tuned, leased};

/// How long a stream may take to start.
const TUNE_WAIT: Duration = Duration::from_secs(15);
/// How long a logo may take.
const LOGO_WAIT: Duration = Duration::from_secs(20);

/// The connections this server's leases hold on one provider.
#[derive(Debug, Clone, Default)]
pub struct InUse(Arc<AtomicU32>);

impl InUse {
    pub fn count(&self) -> u32 {
        self.0.load(Ordering::SeqCst)
    }

    /// One more, until the [`Held`] is dropped.
    pub fn hold(&self) -> Held {
        self.0.fetch_add(1, Ordering::SeqCst);
        Held(self.0.clone())
    }
}

/// One connection held; dropping it gives it back.
#[derive(Debug)]
pub struct Held(Arc<AtomicU32>);

impl Drop for Held {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Starts the stream `call` asks for, as an interactive call, and leases
/// it: the bytes go through the server's read proxy, since the address
/// holds credentials. An answer that says the provider has no connection
/// free (`403`, `429`, `458`, `503`, `509`, as IPTV panels and tuners
/// say it) is [`LiveError::Limited`]; one that says there's nothing there,
/// [`LiveError::NotFound`], or [`LiveError::NotYet`] for a playlist. One
/// served as HLS goes on from `place`, its requests from the same user agent.
pub async fn tune_address(http: &OutsideClient, call: Call, in_use: &InUse, place: &Place) -> Result<Tuned> {
    let held = in_use.hold();
    let user_agent = call.headers.get("user-agent").cloned();
    let streamed = http.stream(call.interactive().timeout(TUNE_WAIT)).await.map_err(unavailable)?;
    match streamed.status.as_u16() {
        200..=299 => {}
        _ if tuner_has_none(streamed.headers.get(TUNER_ERROR).and_then(|v| v.to_str().ok())) => {
            return Err(LiveError::NotFound);
        }
        404 if crate::hls::is_playlist("", &streamed.url) => return Err(LiveError::NotYet),
        404 | 410 => return Err(LiveError::NotFound),
        401 => return Err(LiveError::Refused),
        403 | 429 | 458 | 503 | 509 => return Err(LiveError::Limited),
        status => return Err(LiveError::Unavailable(format!("the feed answered {status}"))),
    }
    let content_type =
        streamed.headers.get("content-type").and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned();
    let url = streamed.url.clone();
    let mut body = streamed.body.map(|chunk| chunk.map_err(unavailable)).boxed();
    let body = if crate::hls::is_playlist(&content_type, &url) {
        let text = read_text(&mut body, Vec::new()).await?;
        crate::hls::follow(http.clone(), user_agent, url, text, place)
    } else {
        // A playlist served as something else is still a playlist.
        match body.next().await {
            Some(Ok(first)) if first.starts_with(b"#EXTM3U") => {
                let text = read_text(&mut body, first.to_vec()).await?;
                crate::hls::follow(http.clone(), user_agent, url, text, place)
            }
            Some(first) => futures_util::stream::iter([first]).chain(body).boxed(),
            None => body,
        }
    };
    let (stream, lease) = leased(body, held);
    Ok(Tuned { locator: Locator::Proxy, stream: Some(stream), lease, taken_back: None })
}

/// Why an HDHomeRun gives no stream: a number, then words.
const TUNER_ERROR: &str = "x-hdhomerun-error";

/// Whether an HDHomeRun's error says the channel isn't one it has (801) or
/// sends no picture (807), whatever the answer's status: its others are
/// about the tuner, as when each is in use.
fn tuner_has_none(error: Option<&str>) -> bool {
    error.and_then(|e| e.split_whitespace().next()).is_some_and(|code| matches!(code, "801" | "807"))
}

/// The most of a feed's playlist read.
const PLAYLIST_AT_MOST: usize = 2 << 20;

/// The rest of a playlist, after what came already.
async fn read_text(body: &mut crate::ByteStream, mut text: Vec<u8>) -> Result<String> {
    let read = async {
        while let Some(chunk) = body.next().await {
            let chunk = chunk?;
            if text.len() + chunk.len() > PLAYLIST_AT_MOST {
                return Err(LiveError::TooLarge);
            }
            text.extend_from_slice(&chunk);
        }
        Ok(text)
    };
    let text = tokio::time::timeout(TUNE_WAIT, read)
        .await
        .map_err(|_| LiveError::Unavailable("the feed's playlist didn't come".into()))??;
    Ok(String::from_utf8_lossy(&text).into_owned())
}

/// A logo, at most [`PICTURE_AT_MOST`] bytes. One that may come right
/// later (no answer in time, no connection, too many requests, the server
/// busy) is `Unavailable`; one too large, `TooLarge`; any other (an
/// address that can't or may not be asked, `404`), `NotFound`.
pub async fn fetch_logo(http: &OutsideClient, url: &Url) -> Result<Bytes> {
    let call = Call::get(url.clone()).timeout(LOGO_WAIT).at_most(PICTURE_AT_MOST);
    let answer = http.send(call).await.map_err(|err| match err {
        err if err.is_network_failure() => LiveError::Unavailable(err.to_string()),
        OutsideError::TooLarge { .. } => LiveError::TooLarge,
        _ => LiveError::NotFound,
    })?;
    if !answer.status.is_success() {
        return Err(logo_error(answer.status.as_u16()));
    }
    Ok(Bytes::from(answer.body))
}

fn logo_error(status: u16) -> LiveError {
    match status {
        // Every 5xx but those a server never gets over.
        408 | 429 | 500 | 502..=504 | 506.. => LiveError::Unavailable(format!("the logo's server answered {status}")),
        _ => LiveError::NotFound,
    }
}

/// What a call that went wrong is, for a provider.
pub fn unavailable(err: OutsideError) -> LiveError {
    match err {
        OutsideError::TooLarge { .. } => LiveError::TooLarge,
        err => LiveError::Unavailable(err.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tuners_error_says_the_channel_isnt_on_only_where_its_about_the_channel() {
        for error in ["801 Unknown Channel", "807 No Video Data"] {
            assert!(tuner_has_none(Some(error)), "{error}");
        }
        for error in ["803 System Busy", "804 Tuner In Use", "805 All Tuners In Use", "806 Tune Failed", ""] {
            assert!(!tuner_has_none(Some(error)), "{error}");
        }
        assert!(!tuner_has_none(None));
    }

    #[test]
    fn a_logo_that_may_come_later_is_unavailable() {
        for status in [408, 429, 500, 502, 503, 504, 522, 524] {
            assert!(matches!(logo_error(status), LiveError::Unavailable(_)), "{status}");
        }
        for status in [301, 403, 404, 410, 501, 505] {
            assert!(matches!(logo_error(status), LiveError::NotFound), "{status}");
        }
    }
}
