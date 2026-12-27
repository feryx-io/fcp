//! A request body nobody read, read before the answer goes.
//!
//! hyper closes the connection when a response is sent and the request's
//! body was not read to its end. A client that writes its whole body before
//! reading, as most HTTP libraries do, then fails with a broken pipe and never
//! sees the answer: a bad token's 401, a rate limit's 429, a permission's 403,
//! an upload refused at 413. [`drain_unread`] sits outside every other layer,
//! hands the request on with its body behind a tap, and once the answer is
//! made reads and drops what is left, up to [`DRAIN_BYTES`] and
//! [`DRAIN_TIME`]. Past either the connection is closed as before.
//!
//! A client that sent `Expect: 100-continue` and whose body nobody asked
//! for has sent nothing yet: it is answered at once, and never asked for a
//! body only to be refused.

use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::body::{Body, Bytes, HttpBody};
use axum::extract::Request;
use axum::http::header;
use axum::middleware::Next;
use axum::response::Response;
use futures_util::StreamExt;
use http_body::{Frame, SizeHint};

/// The most an unread body is read for: a sender that declared more is
/// not waited for.
pub const DRAIN_BYTES: u64 = 64 * 1024 * 1024;
/// The longest an unread body is read for.
pub const DRAIN_TIME: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Shared {
    body: Mutex<Option<Body>>,
    /// Asked for at least once (with `Expect: 100-continue`, hyper sends
    /// the 100 then).
    polled: AtomicBool,
    /// Read to its end, or broken off: nothing to drain.
    done: AtomicBool,
}

/// The body the handler sees: the request's, read through [`Shared`] so
/// what the handler leaves is still here afterwards.
struct Tap(Arc<Shared>);

impl HttpBody for Tap {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        let shared = &self.0;
        shared.polled.store(true, Ordering::Relaxed);
        let mut body = shared.body.lock().unwrap_or_else(|e| e.into_inner());
        let Some(inner) = body.as_mut() else {
            return Poll::Ready(None);
        };
        let polled = Pin::new(inner).poll_frame(cx);
        if matches!(polled, Poll::Ready(None) | Poll::Ready(Some(Err(_)))) {
            shared.done.store(true, Ordering::Relaxed);
        }
        polled
    }

    fn is_end_stream(&self) -> bool {
        let body = self.0.body.lock().unwrap_or_else(|e| e.into_inner());
        body.as_ref().is_none_or(|b| b.is_end_stream())
    }

    fn size_hint(&self) -> SizeHint {
        let body = self.0.body.lock().unwrap_or_else(|e| e.into_inner());
        body.as_ref().map(|b| b.size_hint()).unwrap_or_default()
    }
}

/// The middleware: see the module's documentation.
pub async fn drain_unread(request: Request, next: Next) -> Response {
    let headers = request.headers();
    let declared = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    let chunked = headers.contains_key(header::TRANSFER_ENCODING);
    if declared.unwrap_or(0) == 0 && !chunked {
        return next.run(request).await;
    }
    let expects = headers
        .get(header::EXPECT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("100-continue"));

    let (parts, body) = request.into_parts();
    let shared = Arc::new(Shared {
        body: Mutex::new(Some(body)),
        ..Shared::default()
    });
    let request = Request::from_parts(parts, Body::new(Tap(Arc::clone(&shared))));
    let response = next.run(request).await;

    // A handler still holding the body (moved into a task of its own) is
    // left to read it.
    let held = Arc::strong_count(&shared) > 1;
    let unread = !held && !shared.done.load(Ordering::Relaxed);
    let sent = !expects || shared.polled.load(Ordering::Relaxed);
    let small = declared.is_none_or(|n| n <= DRAIN_BYTES);
    if unread && sent && small {
        let body = shared.body.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(body) = body {
            drain(body).await;
        }
    }
    response
}

/// Read and drop `body`, up to [`DRAIN_BYTES`] and [`DRAIN_TIME`].
async fn drain(body: Body) {
    let mut stream = body.into_data_stream();
    let _ = tokio::time::timeout(DRAIN_TIME, async {
        let mut read = 0u64;
        while let Some(Ok(chunk)) = stream.next().await {
            read += chunk.len() as u64;
            if read > DRAIN_BYTES {
                return;
            }
        }
    })
    .await;
}
