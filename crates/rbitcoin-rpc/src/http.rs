//! Shared HTTP/1 serving, unix socket binding, and reply byte budgeting for
//! `rbitcoin-rpc`, `rbitcoin-esplora`, and the health listener. Only this file
//! names hyper. `deny.toml` bans a direct dependency from other
//! workspace crates.

use axum::body::Bytes;
use axum::extract::Request;
use axum::middleware::{self, Next};
use axum::Router;
use http_body::{Body as HttpBody, Frame, SizeHint};
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use rbitcoin_net::write_deadline::{ResponseBudget, WriteDeadline};
use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{watch, OwnedSemaphorePermit, Semaphore};

pub use rbitcoin_net::write_deadline::DEFAULT_MIN_DRAIN_RATE;

/// Peer label attached to an HTTP request by the accept loop for API logs.
#[derive(Clone, Debug)]
pub struct ApiPeer(pub Arc<str>);

/// Convert a listener address into the peer label recorded in API logs.
pub trait ApiPeerLabel {
    fn api_peer_label(&self) -> Arc<str>;
}

impl ApiPeerLabel for std::net::SocketAddr {
    fn api_peer_label(&self) -> Arc<str> {
        Arc::from(self.to_string())
    }
}

#[cfg(unix)]
impl ApiPeerLabel for tokio::net::unix::SocketAddr {
    fn api_peer_label(&self) -> Arc<str> {
        Arc::from("unix")
    }
}

/// Built bulk reply bytes still held by caches or waiting to be written, across
/// a listener. A reply holds its share until the cache, every response body,
/// and every queued write slice are dropped. A single reply larger than this
/// takes the whole budget, so one still goes out at a time.
pub const DEFAULT_REPLY_BYTES: usize = 64 * 1024 * 1024;

/// How long a build waits for its share of [`DEFAULT_REPLY_BYTES`] before
/// answering 503.
const DEFAULT_REPLY_WAIT: Duration = Duration::from_secs(30);

/// Largest slice of a budgeted reply handed to hyper at once. Hyper polls for
/// the next slice only once its write buffer has room.
pub const DEFAULT_REPLY_CHUNK: usize = 64 * 1024;

/// Bind a unix domain socket and set its permission bits directly without
/// touching the process-wide `umask`. The socket file of a process that is
/// gone is replaced. Any other file at `path` is an error and stays.
#[cfg(unix)]
pub fn bind_unix_mode(
    path: &std::path::Path,
    mode: u32,
) -> std::io::Result<tokio::net::UnixListener> {
    use std::os::unix::fs::PermissionsExt;
    let lock = lock_socket_path(path)?;
    let bound = remove_stale_socket(path).and_then(|()| tokio::net::UnixListener::bind(path));
    // A child forked meanwhile shares the lock until it execs, so closing the
    // file is not enough.
    let _ = lock.unlock();
    let listener = bound?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
    Ok(listener)
}

/// Lock `{path}.lock`, so that of two starts over one stale socket the second
/// cannot remove what the first just bound. The file stays: removing it would
/// let two starts lock different files. Its holder is about to bind `path`, so
/// a held lock is an error at once.
#[cfg(unix)]
fn lock_socket_path(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    use std::fs::TryLockError;
    use std::io::Error;
    use std::os::unix::fs::OpenOptionsExt;
    let mut name = path.as_os_str().to_owned();
    name.push(".lock");
    let named = |e: Error| Error::new(e.kind(), format!("{}: {e}", name.display()));
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        // The open must not wait for the reader of a pipe someone put there.
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&name)
        .map_err(named)?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(socket_in_use()),
        Err(TryLockError::Error(e)) => Err(named(e)),
    }
}

#[cfg(unix)]
fn socket_in_use() -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::AddrInUse,
        "another process is using that socket",
    )
}

#[cfg(unix)]
fn remove_stale_socket(path: &std::path::Path) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    use std::os::unix::fs::FileTypeExt;
    let file_type = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta.file_type(),
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if !file_type.is_socket() {
        return Err(Error::new(
            ErrorKind::AlreadyExists,
            "a file that is not a socket is there",
        ));
    }
    // A datagram socket cannot connect to a stream listener, so this probe
    // takes no connection slot from one and never waits. Only a socket no
    // process holds refuses it.
    match std::os::unix::net::UnixDatagram::unbound()?.connect(path) {
        Err(e) if e.kind() == ErrorKind::ConnectionRefused => std::fs::remove_file(path),
        Err(e) if e.kind() == ErrorKind::PermissionDenied => Err(Error::new(
            e.kind(),
            "another user's socket is there; remove it if no node is using it",
        )),
        _ => Err(socket_in_use()),
    }
}

struct WithApiPeer {
    inner: TowerToHyperService<Router>,
    peer: Option<ApiPeer>,
}

impl hyper::service::Service<hyper::Request<hyper::body::Incoming>> for WithApiPeer {
    type Response = <TowerToHyperService<Router> as hyper::service::Service<
        hyper::Request<hyper::body::Incoming>,
    >>::Response;
    type Error = <TowerToHyperService<Router> as hyper::service::Service<
        hyper::Request<hyper::body::Incoming>,
    >>::Error;
    type Future = <TowerToHyperService<Router> as hyper::service::Service<
        hyper::Request<hyper::body::Incoming>,
    >>::Future;

    fn call(&self, mut req: hyper::Request<hyper::body::Incoming>) -> Self::Future {
        if let Some(peer) = &self.peer {
            req.extensions_mut().insert(peer.clone());
        }
        self.inner.call(req)
    }
}

/// Serve one accepted HTTP/1 socket with header and response-write deadlines.
/// When `shutdown` is `Some`, firing it triggers graceful connection shutdown.
pub fn serve_http1_connection<S>(
    io: S,
    app: Router,
    header_timeout: Duration,
    write_timeout: Duration,
    min_drain_rate: u64,
    shutdown: Option<watch::Receiver<()>>,
    peer: Option<ApiPeer>,
) -> impl Future<Output = ()> + Send
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let budget = Arc::new(ResponseBudget::default());
    let starts = Arc::clone(&budget);
    // Each response starts its own byte and stall totals.
    let app = app.layer(middleware::from_fn(move |req: Request, next: Next| {
        let starts = Arc::clone(&starts);
        async move {
            let response = next.run(req).await;
            starts.start();
            response
        }
    }));
    let service = WithApiPeer {
        inner: TowerToHyperService::new(app),
        peer,
    };
    async move {
        let mut http = http1::Builder::new();
        http.timer(TokioTimer::new())
            .header_read_timeout(header_timeout);
        let io = WriteDeadline::new(io, write_timeout, min_drain_rate, budget);
        let connection = http.serve_connection(TokioIo::new(io), service);
        if let Some(mut shutdown) = shutdown {
            tokio::pin!(connection);
            tokio::select! {
                _ = &mut connection => {}
                _ = shutdown.changed() => {
                    connection.as_mut().graceful_shutdown();
                    let _ = connection.await;
                }
            }
        } else {
            let _ = connection.await;
        }
    }
}

/// A built reply's bytes and their share of a [`ReplyBytes`] budget. Every
/// slice handed to hyper shares this allocation through `Arc`, so the share
/// goes back only when the cache, every response body, and every queued write
/// slice are dropped.
struct BudgetedReply {
    body: Vec<u8>,
    _bytes: OwnedSemaphorePermit,
}

/// Shared, zero-copy reply bytes holding one [`ReplyBytes`] share for the
/// backing buffer. Cloning bumps the `Arc` count without copying or taking
/// another share.
#[derive(Clone)]
pub struct SharedReply {
    inner: Arc<BudgetedReply>,
}

impl AsRef<[u8]> for SharedReply {
    fn as_ref(&self) -> &[u8] {
        &self.inner.body
    }
}

impl SharedReply {
    fn downgrade(&self) -> Weak<BudgetedReply> {
        Arc::downgrade(&self.inner)
    }

    pub fn into_body(self) -> axum::body::Body {
        axum::body::Body::new(ChunkedBytesBody {
            rest: Bytes::from_owner(self),
        })
    }
}

/// The unsent rest of a [`SharedReply`].
struct ChunkedBytesBody {
    rest: Bytes,
}

impl HttpBody for ChunkedBytesBody {
    type Data = Bytes;
    type Error = std::convert::Infallible;

    fn poll_frame(
        mut self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        if self.rest.is_empty() {
            return std::task::Poll::Ready(None);
        }
        let n = self.rest.len().min(DEFAULT_REPLY_CHUNK);
        let chunk = self.rest.split_to(n);
        std::task::Poll::Ready(Some(Ok(Frame::data(chunk))))
    }

    fn is_end_stream(&self) -> bool {
        self.rest.is_empty()
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.rest.len() as u64)
    }
}

/// A cached [`SharedReply`]: strong-pinned for sequential reuse while budget
/// allows, with a `Weak` fallback so concurrent readers keep sharing an active
/// allocation even after budget pressure unpins it.
pub struct CachedReply {
    pinned: Option<SharedReply>,
    live: Weak<BudgetedReply>,
}

impl CachedReply {
    pub fn for_budget(reply: SharedReply, pin: bool) -> Self {
        let live = reply.downgrade();
        Self {
            pinned: pin.then_some(reply),
            live,
        }
    }

    pub fn get(&self) -> Option<SharedReply> {
        if let Some(reply) = &self.pinned {
            return Some(reply.clone());
        }
        self.live.upgrade().map(|inner| SharedReply { inner })
    }

    pub fn unpin(&mut self) -> Option<SharedReply> {
        self.pinned.take()
    }
}

struct BudgetWaiter(Arc<AtomicUsize>);

impl Drop for BudgetWaiter {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A byte budget shared by the replies it was built for. One permit is one byte.
#[derive(Clone)]
pub struct ReplyBytes {
    permits: Arc<Semaphore>,
    waiters: Arc<AtomicUsize>,
    #[cfg(debug_assertions)]
    wait_count: Arc<AtomicUsize>,
    total: u32,
    wait: Duration,
}

impl ReplyBytes {
    pub fn new(total: usize) -> Self {
        Self::with_wait(total, DEFAULT_REPLY_WAIT)
    }

    pub fn with_wait(total: usize, wait: Duration) -> Self {
        let total = u32::try_from(total).unwrap_or(u32::MAX);
        Self {
            permits: Arc::new(Semaphore::new(total as usize)),
            waiters: Arc::new(AtomicUsize::new(0)),
            #[cfg(debug_assertions)]
            wait_count: Arc::new(AtomicUsize::new(0)),
            total,
            wait,
        }
    }

    pub fn available(&self) -> usize {
        self.permits.available_permits()
    }

    pub fn total(&self) -> usize {
        self.total as usize
    }

    pub fn has_waiters(&self) -> bool {
        self.waiters.load(Ordering::SeqCst) > 0
    }

    #[cfg(debug_assertions)]
    pub fn wait_count(&self) -> usize {
        self.wait_count.load(Ordering::SeqCst)
    }

    fn want(&self, len: usize) -> u32 {
        u32::try_from(len).map_or(self.total, |n| n.min(self.total))
    }

    pub fn try_take(&self, len: usize) -> Option<OwnedSemaphorePermit> {
        Arc::clone(&self.permits)
            .try_acquire_many_owned(self.want(len))
            .ok()
    }

    pub fn deadline(&self) -> tokio::time::Instant {
        tokio::time::Instant::now() + self.wait
    }

    /// Take `len` bytes (or the whole budget when `len` is larger), waiting up
    /// to `self.wait`. Before waiting, increments `waiters` and runs
    /// `on_pressure` so idle cached snapshots unpin immediately and concurrent
    /// publications see the queued waiter and publish unpinned.
    pub async fn take_or_unpin(
        &self,
        len: usize,
        on_pressure: impl FnOnce(),
    ) -> Option<OwnedSemaphorePermit> {
        self.take_or_unpin_until(len, self.deadline(), on_pressure)
            .await
    }

    /// Take `len` bytes waiting at most until `deadline`.
    pub async fn take_or_unpin_until(
        &self,
        len: usize,
        deadline: tokio::time::Instant,
        on_pressure: impl FnOnce(),
    ) -> Option<OwnedSemaphorePermit> {
        if let Some(permit) = self.try_take(len) {
            return Some(permit);
        }
        self.waiters.fetch_add(1, Ordering::SeqCst);
        let _waiter = BudgetWaiter(Arc::clone(&self.waiters));
        on_pressure();
        if let Some(permit) = self.try_take(len) {
            return Some(permit);
        }
        #[cfg(debug_assertions)]
        self.wait_count.fetch_add(1, Ordering::SeqCst);
        let want = self.want(len);
        let bytes = Arc::clone(&self.permits).acquire_many_owned(want);
        tokio::time::timeout_at(deadline, bytes).await.ok()?.ok()
    }

    /// Return any excess permits when the actual built length is below `permit`.
    pub fn shrink(&self, permit: &mut OwnedSemaphorePermit, actual_len: usize) {
        let want = self.want(actual_len) as usize;
        let held = permit.num_permits();
        if want < held {
            drop(permit.split(held - want));
        }
    }

    /// Adjust a pre-reserved permit to the actual built byte length without
    /// holding a partial share across a blocking wait, reusing one `deadline`.
    pub async fn adjust_until(
        &self,
        mut permit: OwnedSemaphorePermit,
        actual_len: usize,
        deadline: tokio::time::Instant,
        on_pressure: impl FnOnce(),
    ) -> Option<OwnedSemaphorePermit> {
        let want = self.want(actual_len) as usize;
        let held = permit.num_permits();
        if want == held {
            return Some(permit);
        }
        if want < held {
            self.shrink(&mut permit, actual_len);
            return Some(permit);
        }
        if let Some(more) = self.try_take(want - held) {
            permit.merge(more);
            return Some(permit);
        }
        drop(permit);
        self.take_or_unpin_until(actual_len, deadline, on_pressure)
            .await
    }

    /// Adjust a pre-reserved permit to the actual built byte length without
    /// holding a partial share across a blocking wait.
    pub async fn adjust(
        &self,
        permit: OwnedSemaphorePermit,
        actual_len: usize,
        on_pressure: impl FnOnce(),
    ) -> Option<OwnedSemaphorePermit> {
        self.adjust_until(permit, actual_len, self.deadline(), on_pressure)
            .await
    }

    pub fn share(&self, body: Vec<u8>, bytes: OwnedSemaphorePermit) -> SharedReply {
        SharedReply {
            inner: Arc::new(BudgetedReply {
                body,
                _bytes: bytes,
            }),
        }
    }

    /// Wrap `reply` in a chunked body holding its share of this budget until
    /// dropped. `None` when the share is not free within `self.wait`.
    pub async fn body(&self, reply: Vec<u8>) -> Option<axum::body::Body> {
        let bytes = self.take_or_unpin(reply.len(), || {}).await?;
        Some(self.share(reply, bytes).into_body())
    }
}

/// Non-blocking growth handle for a pre-reserved REST reply-byte permit.
///
/// Handlers call [`Self::ensure`] before allocating a larger JSON body; if
/// the extra permits are not immediately free, it returns `Err(want)` so the
/// async caller can drop the partial permit and reserve `want` before retry.
pub struct RestBuildBudget<'a> {
    reply_bytes: &'a ReplyBytes,
    permit: &'a mut OwnedSemaphorePermit,
    at_cap: bool,
}

impl<'a> RestBuildBudget<'a> {
    pub fn new(reply_bytes: &'a ReplyBytes, permit: &'a mut OwnedSemaphorePermit) -> Self {
        let at_cap = permit.num_permits() >= reply_bytes.total();
        Self {
            reply_bytes,
            permit,
            at_cap,
        }
    }

    /// Ensure the held permit covers `total_bytes` (clamped to budget total).
    pub fn ensure(&mut self, total_bytes: usize) -> Result<(), usize> {
        if self.at_cap || total_bytes <= self.permit.num_permits() {
            return Ok(());
        }
        let want = total_bytes.min(self.reply_bytes.total());
        let need = want.saturating_sub(self.permit.num_permits());
        if need == 0 {
            self.at_cap = true;
            return Ok(());
        }
        if let Some(extra) = self.reply_bytes.try_take(need) {
            self.permit.merge(extra);
            if self.permit.num_permits() >= self.reply_bytes.total() {
                self.at_cap = true;
            }
            return Ok(());
        }
        Err(want)
    }
}
