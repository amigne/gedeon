//! Life cycle of the requests that change something: they run to completion, with a bounded
//! time to receive their body, and the server waits for them when it stops.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes, HttpBody};
use axum::extract::multipart::{Field, MultipartError, MultipartRejection};
use axum::extract::{ConnectInfo, FromRequest, Multipart, Request, State};
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::serve::Listener;
use http_body::{Frame, SizeHint};
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::net::TcpListener;
use tokio::time::Sleep;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use tower::ServiceExt;
use tracing::Instrument;

/// Longest time to answer a request, and to receive its body.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(300);

/// Longest wait for the headers of a request, from the opening of the connection or from the
/// previous answer. Longer than the time a reverse proxy keeps an unused connection (2 minutes
/// for Caddy): the proxy closes it first, and never sends a request on a closed connection.
const HEADER_TIMEOUT: Duration = Duration::from_secs(130);

/// Longest wait for the requests in progress when the server stops. Shorter than
/// `stop_grace_period` in `compose.yaml`, after which the container is killed.
const STOP_TIMEOUT: Duration = Duration::from_secs(25);

/// Requests that go on without their client.
#[derive(Clone)]
pub struct Requests {
    tasks: TaskTracker,
    body_timeout: Duration,
    header_timeout: Duration,
}

impl Default for Requests {
    fn default() -> Self {
        Self {
            tasks: TaskTracker::new(),
            body_timeout: REQUEST_TIMEOUT,
            header_timeout: HEADER_TIMEOUT,
        }
    }
}

/// Runs a request that changes something to its end, even when the client closes the
/// connection or the time to answer is over: a sent e-mail is always logged and counted, a
/// working directory always deleted (issues #143 and #144). A read may be abandoned.
pub async fn to_completion(State(requests): State<Requests>, req: Request, next: Next) -> Response {
    if matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS) {
        return next.run(req).await;
    }
    let timeout = requests.body_timeout;
    let req = req.map(|body| Body::new(TimedBody::new(body, timeout)));
    match requests.tasks.spawn(next.run(req).in_current_span()).await {
        Ok(res) => res,
        Err(e) => {
            tracing::error!(erreur = %e, "requête interrompue");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// Request body that fails when it is not complete in time.
struct TimedBody {
    body: Body,
    deadline: Pin<Box<Sleep>>,
}

impl TimedBody {
    fn new(body: Body, timeout: Duration) -> Self {
        Self {
            body,
            deadline: Box::pin(tokio::time::sleep(timeout)),
        }
    }
}

impl HttpBody for TimedBody {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        // The deadline goes first: a client that keeps sending does not postpone it.
        if self.deadline.as_mut().poll(cx).is_ready() {
            return Poll::Ready(Some(Err(axum::Error::new(std::io::Error::from(
                std::io::ErrorKind::TimedOut,
            )))));
        }
        Pin::new(&mut self.body).poll_frame(cx)
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

/// Most bytes of a form received without giving anything to its reader.
const MAX_UNREAD: usize = 4 * 1024 * 1024;

/// Bytes given to the reader before it must look at what it has.
const READ_STEP: usize = 1024 * 1024;

/// Multipart form whose reader never keeps much in memory. The parser holds everything that
/// comes before the first part, and the headers of each part, whatever their size: only the
/// limit of the whole request, meant for large files, would stop it.
pub struct Form {
    parts: Multipart,
    reading: Arc<Reading>,
    started: bool,
}

/// What the reader of a form and its body tell each other.
#[derive(Default)]
struct Reading {
    /// Bytes received since the reader last asked for something.
    unread: AtomicUsize,
    /// The parser must use what it holds before it receives more: it reads first otherwise, and
    /// many small parts would pile up in memory.
    pause: AtomicBool,
}

impl Reading {
    fn ask(&self) {
        self.unread.store(0, Ordering::Relaxed);
        self.pause.store(true, Ordering::Relaxed);
    }
}

impl<S: Send + Sync> FromRequest<S> for Form {
    type Rejection = MultipartRejection;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let reading = Arc::new(Reading::default());
        let req = req.map(|body| {
            Body::new(FormBody {
                body,
                reading: reading.clone(),
                step: 0,
            })
        });
        let parts = Multipart::from_request(req, state).await?;
        Ok(Self {
            parts,
            reading,
            started: false,
        })
    }
}

impl Form {
    /// Next part. The previous one must have been read to its end.
    pub async fn next_part(&mut self) -> Result<Option<Part<'_>>, MultipartError> {
        // The parser holds nothing before the first part, and does not support a pause there.
        if self.started {
            self.reading.ask();
        }
        self.started = true;
        Ok(self.parts.next_field().await?.map(|field| Part {
            field,
            reading: &self.reading,
        }))
    }
}

/// Part of a form.
pub struct Part<'a> {
    pub field: Field<'a>,
    reading: &'a Reading,
}

impl Part<'_> {
    pub async fn chunk(&mut self) -> Result<Option<Bytes>, MultipartError> {
        self.reading.ask();
        self.field.chunk().await
    }
}

struct FormBody {
    body: Body,
    reading: Arc<Reading>,
    /// Bytes given since the last pause.
    step: usize,
}

impl HttpBody for FormBody {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        // The parser reads as long as data is available: a pause makes it use what it has.
        if self.reading.pause.swap(false, Ordering::Relaxed) || self.step >= READ_STEP {
            self.step = 0;
            cx.waker().wake_by_ref();
            return Poll::Pending;
        }
        // It has looked at all it holds, and still asks for more.
        if self.reading.unread.load(Ordering::Relaxed) > MAX_UNREAD {
            return Poll::Ready(Some(Err(axum::Error::new(std::io::Error::other(
                "form part too long",
            )))));
        }
        let frame = std::task::ready!(Pin::new(&mut self.body).poll_frame(cx));
        if let Some(Ok(f)) = &frame
            && let Some(data) = f.data_ref()
        {
            self.step += data.len();
            self.reading.unread.fetch_add(data.len(), Ordering::Relaxed);
        }
        Poll::Ready(frame)
    }
}

/// Accepts connections until `stopping`, then waits for them to end. `axum::serve` does the same,
/// without any time limit to receive the headers.
async fn accept(
    mut listener: TcpListener,
    router: Router,
    header_timeout: Duration,
    stopping: CancellationToken,
) {
    let mut http = hyper::server::conn::http1::Builder::new();
    http.timer(TokioTimer::new())
        .header_read_timeout(header_timeout);
    let connections = TaskTracker::new();
    loop {
        let (stream, address) = tokio::select! {
            connection = Listener::accept(&mut listener) => connection,
            () = stopping.cancelled() => break,
        };
        let router = router.clone();
        let service = hyper::service::service_fn(move |mut req: hyper::Request<_>| {
            req.extensions_mut().insert(ConnectInfo(address));
            router
                .clone()
                .oneshot(req.map(Body::new::<hyper::body::Incoming>))
        });
        let connection = http.serve_connection(TokioIo::new(stream), service);
        let stopping = stopping.clone();
        connections.spawn(async move {
            let mut connection = std::pin::pin!(connection);
            let ended = tokio::select! {
                ended = connection.as_mut() => ended,
                () = stopping.cancelled() => {
                    connection.as_mut().graceful_shutdown();
                    connection.await
                }
            };
            if let Err(e) = ended {
                tracing::trace!(erreur = %e, "connexion interrompue");
            }
        });
    }
    drop(listener);
    connections.close();
    connections.wait().await;
}

/// Serves until `stop`, then waits for the requests in progress, for a bounded time.
pub async fn serve(
    listener: TcpListener,
    router: Router,
    requests: Requests,
    stop: impl Future<Output = ()>,
) -> anyhow::Result<()> {
    serve_with(listener, router, requests, stop, STOP_TIMEOUT).await
}

async fn serve_with(
    listener: TcpListener,
    router: Router,
    requests: Requests,
    stop: impl Future<Output = ()>,
    stop_timeout: Duration,
) -> anyhow::Result<()> {
    let stopping = CancellationToken::new();
    let mut server = tokio::spawn(accept(
        listener,
        router,
        requests.header_timeout,
        stopping.clone(),
    ));
    tokio::select! {
        ended = &mut server => return Ok(ended?),
        () = stop => {}
    }
    stopping.cancel();
    requests.tasks.close();
    let end = async {
        (&mut server).await?;
        // A request whose client has left no longer has a connection.
        requests.tasks.wait().await;
        anyhow::Ok(())
    };
    match tokio::time::timeout(stop_timeout, end).await {
        Ok(ended) => ended?,
        Err(_) => tracing::warn!(
            requetes = requests.tasks.len(),
            "arrêt sans attendre la fin des requêtes ou connexions en cours"
        ),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::{get, post};
    use std::net::SocketAddr;
    use std::time::Instant;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    fn requests(body_timeout: Duration) -> Requests {
        Requests {
            body_timeout,
            ..Default::default()
        }
    }

    fn with_completion(router: Router, requests: &Requests) -> Router {
        router.layer(axum::middleware::from_fn_with_state(
            requests.clone(),
            to_completion,
        ))
    }

    /// Reads a form of `start`, then `blocks` blocks of 64 KB, then `end`. Returns the status, the
    /// bytes received by the handler and those taken from the client.
    async fn read_form(start: &str, blocks: usize, end: &str) -> (StatusCode, usize, usize) {
        async fn size(mut form: Form) -> Result<String, StatusCode> {
            let bad = |_| StatusCode::BAD_REQUEST;
            let mut size = 0;
            while let Some(mut part) = form.next_part().await.map_err(bad)? {
                while let Some(chunk) = part.chunk().await.map_err(bad)? {
                    size += chunk.len();
                }
            }
            Ok(size.to_string())
        }
        const BLOCK: usize = 64 * 1024;
        let taken = Arc::new(AtomicUsize::new(0));
        let counter = taken.clone();
        let body = std::iter::once(Bytes::from(start.to_owned()))
            .chain(std::iter::repeat_n(Bytes::from(vec![b'a'; BLOCK]), blocks))
            .chain(std::iter::once(Bytes::from(end.to_owned())))
            .map(move |b| {
                counter.fetch_add(b.len(), Ordering::Relaxed);
                Ok::<_, std::io::Error>(b)
            });
        let res = Router::new()
            .route("/", post(size))
            .layer(axum::extract::DefaultBodyLimit::disable())
            .oneshot(
                Request::post("/")
                    .header("content-type", "multipart/form-data; boundary=b")
                    .body(Body::from_stream(futures_util::stream::iter(body)))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = res.status();
        let text = axum::body::to_bytes(res.into_body(), 1024).await.unwrap();
        let size = std::str::from_utf8(&text).unwrap().parse().unwrap_or(0);
        (status, size, taken.load(Ordering::Relaxed))
    }

    #[tokio::test]
    async fn form_parser_memory_is_bounded() {
        // Large file: received in full.
        let head = "--b\r\nContent-Disposition: form-data; name=\"files\"\r\n\r\n";
        let (status, size, _) = read_form(head, 320, "\r\n--b--\r\n").await;
        assert_eq!((status, size), (StatusCode::OK, 320 * 64 * 1024));
        // Endless header of a part, endless text before the first one: refused early.
        for start in ["--b\r\nX-A: ", "aaaa"] {
            let (status, _, taken) = read_form(start, 320, "").await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{start:?}");
            assert!(taken < MAX_UNREAD + 2 * READ_STEP, "{start:?}: {taken}");
        }
    }

    /// Many small parts received at once do not pile up in memory.
    #[tokio::test]
    async fn small_parts_do_not_pile_up() {
        const PART: &str = "--b\r\nContent-Disposition: form-data; name=\"x\"\r\n\r\n1\r\n";
        let block = Bytes::from(PART.repeat(1000));
        let taken = Arc::new(AtomicUsize::new(0));
        let counter = taken.clone();
        let body = std::iter::repeat_n(block, 400).map(move |b| {
            counter.fetch_add(b.len(), Ordering::Relaxed);
            Ok::<_, std::io::Error>(b)
        });
        let req = Request::post("/")
            .header("content-type", "multipart/form-data; boundary=b")
            .body(Body::from_stream(futures_util::stream::iter(body)))
            .unwrap();
        let mut form = Form::from_request(req, &()).await.unwrap();
        for i in 0..3000 {
            let mut part = form.next_part().await.unwrap().expect("part");
            assert_eq!(part.chunk().await.unwrap().unwrap(), "1", "{i}");
            assert!(part.chunk().await.unwrap().is_none(), "{i}");
        }
        let taken = taken.load(Ordering::Relaxed);
        assert!(taken < 3000 * PART.len() + 2 * READ_STEP, "{taken}");
    }

    /// The client has left: a change goes on to its end, a read stops (#144).
    #[tokio::test]
    async fn change_runs_to_completion() {
        let done = Arc::new(AtomicUsize::new(0));
        let d = done.clone();
        let slow = move || async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            d.fetch_add(1, Ordering::SeqCst);
        };
        let requests = Requests::default();
        let app = with_completion(
            Router::new().route("/", get(slow.clone()).post(slow)),
            &requests,
        );
        for method in ["GET", "POST"] {
            let req = Request::builder()
                .method(method)
                .uri("/")
                .body(Body::empty())
                .unwrap();
            let cut =
                tokio::time::timeout(Duration::from_millis(20), app.clone().oneshot(req)).await;
            assert!(cut.is_err());
        }
        requests.tasks.close();
        requests.tasks.wait().await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(done.load(Ordering::SeqCst), 1);
    }

    /// Starts a server; returns its address, the stop signal and the end of the server.
    async fn start(
        app: Router,
        requests: Requests,
        stop_timeout: Duration,
    ) -> (
        SocketAddr,
        tokio::sync::oneshot::Sender<()>,
        tokio::task::JoinHandle<anyhow::Result<()>>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let server = tokio::spawn(serve_with(
            listener,
            app,
            requests,
            async {
                let _ = stopped.await;
            },
            stop_timeout,
        ));
        (address, stop, server)
    }

    /// Sends the start of a request whose body is never complete.
    async fn incomplete_request(address: SocketAddr) -> TcpStream {
        let mut client = TcpStream::connect(address).await.unwrap();
        client
            .write_all(b"POST / HTTP/1.1\r\nHost: test\r\nContent-Length: 10\r\n\r\nabc")
            .await
            .unwrap();
        client
    }

    async fn until_running(requests: &Requests) {
        while requests.tasks.is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    #[tokio::test]
    async fn incomplete_body_is_abandoned() {
        let requests = requests(Duration::from_millis(200));
        let app = with_completion(
            Router::new().route(
                "/",
                post(|body: Bytes| async move { body.len().to_string() }),
            ),
            &requests,
        );
        let (address, _stop, _server) = start(app, requests.clone(), Duration::from_secs(10)).await;

        let mut client = incomplete_request(address).await;
        let mut answer = String::new();
        tokio::time::timeout(Duration::from_secs(5), client.read_to_string(&mut answer))
            .await
            .expect("the connection is closed")
            .unwrap();
        assert!(answer.starts_with("HTTP/1.1 400"));
        assert!(requests.tasks.is_empty());

        // A complete body is received as before.
        let mut client = TcpStream::connect(address).await.unwrap();
        client
            .write_all(
                b"POST / HTTP/1.1\r\nHost: test\r\nConnection: close\r\nContent-Length: 3\r\n\r\nabc",
            )
            .await
            .unwrap();
        let mut answer = String::new();
        client.read_to_string(&mut answer).await.unwrap();
        assert!(answer.starts_with("HTTP/1.1 200"));
        assert!(answer.ends_with("\r\n\r\n3"));
    }

    #[tokio::test]
    async fn stop_waits_for_a_change_without_client() {
        let done = Arc::new(AtomicUsize::new(0));
        let d = done.clone();
        let requests = Requests::default();
        let app = with_completion(
            Router::new().route(
                "/",
                post(move || async move {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    d.fetch_add(1, Ordering::SeqCst);
                }),
            ),
            &requests,
        );
        let (address, stop, server) = start(app, requests.clone(), Duration::from_secs(10)).await;
        let client = incomplete_request(address).await;
        until_running(&requests).await;
        drop(client);
        stop.send(()).unwrap();
        server.await.unwrap().unwrap();
        assert_eq!(done.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn stop_is_bounded() {
        let requests = Requests::default();
        let app = with_completion(
            Router::new().route("/", post(|_: Bytes| async {})),
            &requests,
        );
        let (address, stop, server) =
            start(app, requests.clone(), Duration::from_millis(300)).await;
        let _client = incomplete_request(address).await;
        until_running(&requests).await;
        let start = Instant::now();
        stop.send(()).unwrap();
        server.await.unwrap().unwrap();
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    /// Whether the server closes the connection of this client by itself.
    async fn closed(client: &mut TcpStream) -> bool {
        let mut rest = Vec::new();
        tokio::time::timeout(Duration::from_secs(5), client.read_to_end(&mut rest))
            .await
            .is_ok()
    }

    #[tokio::test]
    async fn headers_are_received_within_a_bounded_time() {
        let requests = Requests {
            header_timeout: Duration::from_millis(300),
            ..Default::default()
        };
        let app = Router::new().route(
            "/",
            get(|ConnectInfo(client): ConnectInfo<SocketAddr>| async move {
                // Longer than the limit, which does not apply to the answer.
                tokio::time::sleep(Duration::from_millis(600)).await;
                client.to_string()
            }),
        );
        let (address, _stop, _server) = start(app, requests, Duration::from_secs(10)).await;

        let mut silent = TcpStream::connect(address).await.unwrap();
        let mut partial = TcpStream::connect(address).await.unwrap();
        partial
            .write_all(b"GET / HTTP/1.1\r\nHost: te")
            .await
            .unwrap();
        assert!(closed(&mut silent).await);
        assert!(closed(&mut partial).await);

        // Two requests on the same connection, then nothing more.
        let mut client = TcpStream::connect(address).await.unwrap();
        let local = client.local_addr().unwrap().to_string();
        for _ in 0..2 {
            client
                .write_all(b"GET / HTTP/1.1\r\nHost: test\r\n\r\n")
                .await
                .unwrap();
            let mut answer = String::new();
            while !answer.ends_with(&local) {
                let mut part = [0; 1024];
                let n = client.read(&mut part).await.unwrap();
                assert!(n > 0, "closed too early: {answer}");
                answer.push_str(std::str::from_utf8(&part[..n]).unwrap());
            }
            assert!(answer.starts_with("HTTP/1.1 200"));
        }
        assert!(closed(&mut client).await);
    }
}
