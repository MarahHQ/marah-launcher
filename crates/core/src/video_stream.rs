//! A video of the Media Catalog played before it is downloaded: a stream
//! ([`MediaCmd::Stream`](crate::MediaCmd)).
//!
//! The core serves the video's file to the player in the window over HTTP, on this computer
//! only: a server on 127.0.0.1, at a port the system picks, at a path with a random token. It
//! answers only that path, and only to a request that names that address as its host. It
//! answers Range requests, so the player can seek. The bytes come from the video's plugin: a
//! piece at a time ([`launcher_api::Videos::piece`]), with a few pieces read ahead and kept,
//! or from the video's address, which the core fetches, checking each redirect against the
//! plugin's network permissions as a download does. An address that stops working is asked
//! for again once.
//!
//! A video that downloads too is read from the disk first: the part of its file the download
//! wrote ([`OnDisk`]), or its whole file once the download is done. Only the bytes past what
//! the download wrote come from the plugin, so the bytes come once for both.
//!
//! One video streams at a time. Its server lives in [`Stream`]: the Media subsystem keeps it
//! beside the video playing, and drops it when the player closes the video, when another video
//! plays, and when the launcher closes. The server then stops, with every connection and every
//! piece it was reading ahead.

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Seek};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Weak};

use futures::StreamExt;
use futures::future::{BoxFuture, FutureExt, Shared};
use launcher_api::{Capability, Permissions, PluginId, VIDEO_PIECE};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::app::Core;
use crate::downloads::{Pieces, Written};
use crate::error::require;
use crate::{CoreError, CoreResult, HttpTransport};

/// How many pieces the server reads ahead of the one the player asks for.
const READ_AHEAD: u64 = 4;
/// How many pieces it keeps: 16 of 512 KiB, 8 MiB.
const KEEP_PIECES: usize = 16;
/// The longest request head it reads.
const MAX_HEAD: usize = 16 * 1024;
/// The most bytes it reads from the disk at once, for a video from an address.
const DISK_READ: u64 = 256 * 1024;

/// A piece as it comes: every reader of the same piece waits on one ask to the plugin.
type Piece = Shared<BoxFuture<'static, Result<Arc<Vec<u8>>, String>>>;

/// Asks the plugin for the video's address again, when the one it gave stops working.
pub(crate) type Relocate = Arc<dyn Fn() -> BoxFuture<'static, CoreResult<String>> + Send + Sync>;

/// Where a stream's bytes come from.
pub(crate) enum Origin {
    /// The plugin hands out the file a piece at a time.
    Pieces(Pieces),
    /// The file's address, on a host of the plugin's network permissions.
    Url {
        plugin: PluginId,
        permissions: Box<Permissions>,
        http: Arc<dyn HttpTransport>,
        url: String,
        relocate: Relocate,
    },
}

/// The download of a video, as the stream reads it: its file, and how far the download wrote
/// it.
#[derive(Debug)]
pub(crate) struct OnDisk {
    /// The file once it is in. Until then the download writes `<file>.part`.
    pub file: PathBuf,
    pub written: Arc<Written>,
}

impl OnDisk {
    /// How many bytes from `at` are on the disk, of a file of `size` bytes.
    fn has(&self, at: u64, size: u64) -> u64 {
        let end = if self.written.done() { size } else { self.written.bytes().min(size) };
        end.saturating_sub(at)
    }

    /// The `len` bytes at `at`: from the part, or from the file once the part became it.
    /// `None` when neither holds them all.
    fn read(&self, at: u64, len: u64) -> Option<Vec<u8>> {
        let read = |path: &std::path::Path| -> std::io::Result<Vec<u8>> {
            let mut file = std::fs::File::open(path)?;
            file.seek(std::io::SeekFrom::Start(at))?;
            let mut bytes = vec![0; usize::try_from(len).map_err(std::io::Error::other)?];
            file.read_exact(&mut bytes)?;
            Ok(bytes)
        };
        if !self.written.done() {
            let mut part = self.file.clone().into_os_string();
            part.push(".part");
            if let Ok(bytes) = read(std::path::Path::new(&part)) {
                return Some(bytes);
            }
        }
        // The part may have become the file since the reader looked.
        read(&self.file).ok()
    }
}

/// Finds the download of the video that streams, at each read: the player may start it after
/// the stream.
pub(crate) type Local = Arc<dyn Fn() -> Option<Arc<OnDisk>> + Send + Sync>;

/// The `len` bytes at `at` of a file of `size` bytes, when its download has them on the disk.
async fn from_disk(local: &Local, at: u64, len: u64, size: u64) -> Option<Vec<u8>> {
    let on_disk = local()?;
    if len == 0 || on_disk.has(at, size) < len {
        return None;
    }
    tokio::task::spawn_blocking(move || on_disk.read(at, len)).await.ok().flatten()
}

/// The server of one video. Dropping it stops the server.
pub(crate) struct Stream {
    url: String,
    server: tokio::task::JoinHandle<()>,
}

impl Stream {
    /// Starts a server for the file of `size` bytes from `origin`. `extension`: the file's
    /// name extension, for its type. `local` finds the video's download, read first.
    pub(crate) async fn start(origin: Origin, size: u64, extension: &str, local: Local) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let host = format!("127.0.0.1:{}", listener.local_addr()?.port());
        let extension: String = extension.chars().filter(char::is_ascii_alphanumeric).collect();
        let path = format!("/{}/video.{}", token(), if extension.is_empty() { "bin" } else { &extension });
        let url = format!("http://{host}{path}");
        let origin = match origin {
            Origin::Pieces(pieces) => Source::Pieces(Arc::new(PieceCache {
                pieces,
                local: local.clone(),
                size,
                kept: Mutex::new(Kept::default()),
                ahead: Mutex::new(tokio::task::JoinSet::new()),
            })),
            Origin::Url { plugin, permissions, http, url, relocate } => Source::Url(Arc::new(Address {
                plugin,
                permissions: *permissions,
                http,
                url: Mutex::new(url),
                relocate,
            })),
        };
        let served = Arc::new(Served { source: origin, local, size, mime: mime(&extension), path, host });
        let server = tokio::spawn(serve(listener, served));
        Ok(Self { url, server })
    }

    /// The address the player opens. It holds the token: keep it out of logs and the view.
    pub(crate) fn url(&self) -> &str {
        &self.url
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        // Its connections are in the server's task: they stop with it.
        self.server.abort();
    }
}

impl std::fmt::Debug for Stream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Stream")
    }
}

/// A token of 32 hex digits from std's hasher, whose secret keys std seeds from the system's
/// random source. std doesn't promise those keys for security: `getrandom`, already in the lock
/// file, is the stronger choice if the core may add it.
fn token() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut token = String::with_capacity(32);
    for part in 0u8..2 {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u8(part);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        hasher.write_u128(now.as_nanos());
        token.push_str(&format!("{:016x}", hasher.finish()));
    }
    token
}

/// The type of a file with the name extension `extension`.
fn mime(extension: &str) -> &'static str {
    match extension.to_ascii_lowercase().as_str() {
        "mp4" | "m4v" => "video/mp4",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "avi" => "video/x-msvideo",
        "ts" => "video/mp2t",
        _ => "application/octet-stream",
    }
}

/// What one server serves, and where.
struct Served {
    source: Source,
    /// The video's download, read first.
    local: Local,
    size: u64,
    mime: &'static str,
    /// The path with the token, `/<token>/video.<extension>`.
    path: String,
    /// `127.0.0.1:<port>`, the only `Host` it answers.
    host: String,
}

enum Source {
    Pieces(Arc<PieceCache>),
    Url(Arc<Address>),
}

/// Takes connections until the stream is dropped.
async fn serve(listener: TcpListener, served: Arc<Served>) {
    let mut connections = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((socket, _)) => {
                    connections.spawn(answer(served.clone(), socket));
                }
                Err(e) => {
                    tracing::debug!(error = %e, "a stream didn't take a connection");
                    // Out of files, for example: a moment before the next.
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
            },
            Some(_) = connections.join_next(), if !connections.is_empty() => {}
        }
    }
}

/// One request on one connection, which then closes.
async fn answer(served: Arc<Served>, mut socket: TcpStream) {
    let Some(head) = read_head(&mut socket).await else { return };
    let request = Request::parse(&head);
    let refusal = match &request {
        None => Some("400 Bad Request"),
        Some(r) if r.host.as_deref() != Some(served.host.as_str()) || r.target != served.path => Some("404 Not Found"),
        Some(r) if r.method != "GET" && r.method != "HEAD" => Some("405 Method Not Allowed"),
        Some(_) => None,
    };
    if let Some(status) = refusal {
        let _ = socket.write_all(plain(status, "").as_bytes()).await;
        return;
    }
    let Some(request) = request else { return };
    let (start, end, partial) = match span(request.range.as_deref(), served.size) {
        Some(span) => span,
        None => {
            let range = format!("Content-Range: bytes */{}\r\n", served.size);
            let _ = socket.write_all(plain("416 Range Not Satisfiable", &range).as_bytes()).await;
            return;
        }
    };
    let head = |served: &Served| {
        let mut head = format!(
            "HTTP/1.1 {}\r\nContent-Type: {}\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\n",
            if partial { "206 Partial Content" } else { "200 OK" },
            served.mime,
            end - start
        );
        if partial {
            head.push_str(&format!("Content-Range: bytes {start}-{}/{}\r\n", end.saturating_sub(1), served.size));
        }
        head.push_str("Cache-Control: no-store\r\nConnection: close\r\n\r\n");
        head
    };
    if request.method == "HEAD" || start == end {
        let _ = socket.write_all(head(&served).as_bytes()).await;
        return;
    }
    let sent = match &served.source {
        Source::Pieces(cache) => send_pieces(cache, &mut socket, start, end, &head(&served)).await,
        Source::Url(address) => {
            send_url(address, &served.local, served.size, &mut socket, start, end, &head(&served)).await
        }
    };
    match sent {
        Ok(()) => {}
        // The player closes a request when it seeks or has read enough ahead: no problem.
        Err(Cut::Gone) => tracing::debug!("the player closed a stream's request"),
        Err(e) => tracing::warn!(error = %e, "a stream's request ended early"),
    }
}

/// Why a request's body ended early.
enum Cut {
    /// Before the head: the player gets a 502.
    Source(String),
    /// After it: the body is short.
    Late(String),
    /// The player went away.
    Gone,
}

impl std::fmt::Display for Cut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Source(e) | Self::Late(e) => f.write_str(e),
            Self::Gone => f.write_str("the player closed the connection"),
        }
    }
}

/// Sends `start..end` from the plugin's pieces. The first piece comes before the head, so a
/// piece that fails there is a 502.
async fn send_pieces(
    cache: &Arc<PieceCache>,
    socket: &mut TcpStream,
    start: u64,
    end: u64,
    head: &str,
) -> Result<(), Cut> {
    let mut at = start - start % VIDEO_PIECE;
    let mut piece = match cache.piece(at).await {
        Ok(piece) => piece,
        Err(e) => {
            let _ = socket.write_all(plain("502 Bad Gateway", "").as_bytes()).await;
            return Err(Cut::Source(e));
        }
    };
    socket.write_all(head.as_bytes()).await.map_err(|_| Cut::Gone)?;
    loop {
        let from = (start.max(at) - at) as usize;
        let to = (end - at).min(piece.len() as u64) as usize;
        if from < to {
            socket.write_all(&piece[from..to]).await.map_err(|_| Cut::Gone)?;
        }
        let whole = piece.len() as u64 == VIDEO_PIECE;
        at += VIDEO_PIECE;
        if at >= end {
            return Ok(());
        }
        if !whole {
            return Err(Cut::Late("the file ended before its size".into()));
        }
        piece = cache.piece(at).await.map_err(Cut::Late)?;
    }
}

/// Sends `start..end`: the bytes the video's download wrote from the disk, the rest from the
/// video's address. The first bytes come before the head, so a source that fails there is a
/// 502. The address closes as soon as the download has the next bytes.
async fn send_url(
    address: &Address,
    local: &Local,
    size: u64,
    socket: &mut TcpStream,
    start: u64,
    end: u64,
    head: &str,
) -> Result<(), Cut> {
    let mut at = start;
    let mut headed = false;
    let mut body: Option<futures::stream::BoxStream<'static, launcher_api::PluginResult<Vec<u8>>>> = None;
    while at < end {
        let len = local().map_or(0, |d| d.has(at, size).min(end - at).min(DISK_READ));
        let chunk = match from_disk(local, at, len, size).await {
            Some(bytes) => {
                body = None;
                bytes
            }
            None => {
                let chunks = match &mut body {
                    Some(chunks) => chunks,
                    None => match address.open(at).await {
                        Ok(opened) => body.insert(opened.chunks),
                        Err(e) if !headed => {
                            let _ = socket.write_all(plain("502 Bad Gateway", "").as_bytes()).await;
                            return Err(Cut::Source(e));
                        }
                        Err(e) => return Err(Cut::Late(e)),
                    },
                };
                match chunks.next().await {
                    Some(Ok(chunk)) => chunk,
                    Some(Err(e)) => return Err(Cut::Late(e.to_string())),
                    None => return Err(Cut::Late("the file ended before its size".into())),
                }
            }
        };
        if !headed {
            socket.write_all(head.as_bytes()).await.map_err(|_| Cut::Gone)?;
            headed = true;
        }
        let take = (chunk.len() as u64).min(end - at) as usize;
        socket.write_all(&chunk[..take]).await.map_err(|_| Cut::Gone)?;
        at += take as u64;
    }
    Ok(())
}

/// An answer with no body.
fn plain(status: &str, headers: &str) -> String {
    format!("HTTP/1.1 {status}\r\n{headers}Content-Length: 0\r\nConnection: close\r\n\r\n")
}

/// Reads a request's head, up to the blank line. `None` when the connection closes first, or
/// the head is too long.
async fn read_head(socket: &mut TcpStream) -> Option<String> {
    let mut head = Vec::with_capacity(1024);
    let mut buffer = [0u8; 1024];
    loop {
        let read = socket.read(&mut buffer).await.ok()?;
        if read == 0 {
            return None;
        }
        head.extend_from_slice(&buffer[..read]);
        if let Some(end) = head.windows(4).position(|w| w == b"\r\n\r\n") {
            head.truncate(end);
            return String::from_utf8(head).ok();
        }
        if head.len() > MAX_HEAD {
            return None;
        }
    }
}

/// What the server reads of a request.
#[derive(Debug, PartialEq)]
struct Request {
    method: String,
    target: String,
    host: Option<String>,
    range: Option<String>,
}

impl Request {
    fn parse(head: &str) -> Option<Self> {
        let mut lines = head.split("\r\n");
        let mut first = lines.next()?.split(' ');
        let (method, target) = (first.next()?.to_owned(), first.next()?.to_owned());
        let mut request = Self { method, target, host: None, range: None };
        for line in lines {
            let (name, value) = line.split_once(':')?;
            let value = value.trim().to_owned();
            if name.eq_ignore_ascii_case("host") {
                request.host = Some(value);
            } else if name.eq_ignore_ascii_case("range") {
                request.range = Some(value);
            }
        }
        Some(request)
    }
}

/// The bytes `start..end` a request asks for of a file of `size` bytes, and whether that is a
/// part of it. `None`: a range past the end. A range the server doesn't read, such as one of
/// several parts, counts as the whole file.
fn span(range: Option<&str>, size: u64) -> Option<(u64, u64, bool)> {
    let whole = Some((0, size, false));
    let Some(spec) = range.and_then(|r| r.trim().strip_prefix("bytes=")) else { return whole };
    if spec.contains(',') {
        return whole;
    }
    let Some((first, last)) = spec.split_once('-') else { return whole };
    let (first, last) = (first.trim(), last.trim());
    if first.is_empty() {
        // The last `n` bytes.
        let Ok(n) = last.parse::<u64>() else { return whole };
        return (n > 0 && size > 0).then(|| (size.saturating_sub(n), size, true));
    }
    let Ok(start) = first.parse::<u64>() else { return whole };
    let end = match last {
        "" => size,
        last => match last.parse::<u64>() {
            Ok(last) if last >= start => last.saturating_add(1).min(size),
            _ => return whole,
        },
    };
    (start < size).then_some((start, end, true))
}

/// The pieces of one video: the ones read, the last [`KEEP_PIECES`] kept, and the ones read
/// ahead.
struct PieceCache {
    pieces: Pieces,
    /// The video's download, read before the plugin.
    local: Local,
    size: u64,
    kept: Mutex<Kept>,
    /// The reads ahead. They stop when the cache goes, with the stream.
    ahead: Mutex<tokio::task::JoinSet<()>>,
}

#[derive(Default)]
struct Kept {
    pieces: HashMap<u64, Piece>,
    /// The offsets, the one used last at the back.
    order: VecDeque<u64>,
}

impl PieceCache {
    /// The piece at `at`, and the next [`READ_AHEAD`] read ahead. A piece that fails isn't
    /// kept: the next read asks again. A piece the download has on the disk reads nothing
    /// ahead: the download is ahead of the player, and the next pieces come from the disk too.
    async fn piece(self: &Arc<Self>, at: u64) -> Result<Arc<Vec<u8>>, String> {
        let (wanted, _) = self.kept(at);
        let on_disk = (self.local)().is_some_and(|d| d.has(at, self.size) >= self.len(at));
        if !on_disk {
            self.read_ahead(at);
        }
        let got = wanted.clone().await;
        if got.is_err() {
            forget(&Arc::downgrade(self), at, &wanted);
        }
        got
    }

    /// Asks for the [`READ_AHEAD`] pieces after `at` that aren't kept.
    fn read_ahead(self: &Arc<Self>, at: u64) {
        let mut ahead = self.ahead.lock().unwrap_or_else(|p| p.into_inner());
        while ahead.try_join_next().is_some() {}
        for next in 1..=READ_AHEAD {
            let offset = at + next * VIDEO_PIECE;
            if offset >= self.size {
                break;
            }
            let (piece, new) = self.kept(offset);
            if new {
                let cache = Arc::downgrade(self);
                ahead.spawn(async move {
                    if piece.clone().await.is_err() {
                        forget(&cache, offset, &piece);
                    }
                });
            }
        }
    }

    /// How many bytes the piece at `at` has.
    fn len(&self, at: u64) -> u64 {
        VIDEO_PIECE.min(self.size.saturating_sub(at))
    }

    /// The piece at `at`, kept or asked for now; `true` when asked for now. It comes from the
    /// disk when the download has it, else from the plugin.
    fn kept(&self, at: u64) -> (Piece, bool) {
        let mut kept = self.kept.lock().unwrap_or_else(|p| p.into_inner());
        kept.order.retain(|o| *o != at);
        kept.order.push_back(at);
        if let Some(piece) = kept.pieces.get(&at) {
            return (piece.clone(), false);
        }
        let (pieces, local, len, size) = (self.pieces.clone(), self.local.clone(), self.len(at), self.size);
        let piece = async move {
            if let Some(bytes) = from_disk(&local, at, len, size).await {
                return Ok(Arc::new(bytes));
            }
            pieces(at).await.map(Arc::new).map_err(|e| e.to_string())
        }
        .boxed()
        .shared();
        kept.pieces.insert(at, piece.clone());
        while kept.order.len() > KEEP_PIECES {
            if let Some(old) = kept.order.pop_front() {
                kept.pieces.remove(&old);
            }
        }
        (piece, true)
    }
}

/// Lets go of the piece at `at` when it is still `piece`.
fn forget(cache: &Weak<PieceCache>, at: u64, piece: &Piece) {
    let Some(cache) = cache.upgrade() else { return };
    let mut kept = cache.kept.lock().unwrap_or_else(|p| p.into_inner());
    if kept.pieces.get(&at).is_some_and(|p| p.ptr_eq(piece)) {
        kept.pieces.remove(&at);
        kept.order.retain(|o| *o != at);
    }
}

/// A video's address, and how to ask for it again.
struct Address {
    plugin: PluginId,
    permissions: Permissions,
    http: Arc<dyn HttpTransport>,
    url: Mutex<String>,
    relocate: Relocate,
}

impl Address {
    /// The file from `offset`. An address that fails is asked for again, once.
    async fn open(&self, offset: u64) -> Result<crate::Body, String> {
        let url = self.url.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let first = match self.open_at(&url, offset).await {
            Ok(body) => return Ok(body),
            Err(e) => e,
        };
        tracing::info!(plugin_id = %self.plugin, error = %first, "a stream's address failed: asking for it again");
        let url = (self.relocate)().await.map_err(|e| e.to_string())?;
        crate::facades::check_url(&self.plugin, &self.permissions, &url).map_err(|e| e.to_string())?;
        *self.url.lock().unwrap_or_else(|p| p.into_inner()) = url.clone();
        self.open_at(&url, offset).await
    }

    /// `url` from `offset`, following redirects that stay in the plugin's network permissions.
    /// A server that sends the file from its start, for an offset, fails.
    async fn open_at(&self, url: &str, offset: u64) -> Result<crate::Body, String> {
        let mut url = url.to_owned();
        for _ in 0..=crate::facades::MAX_REDIRECTS {
            match self.http.open(&url, offset).await.map_err(|e| e.to_string())? {
                crate::Opened::Body(body) if offset > 0 && !body.resumed => {
                    return Err("the server sends only the whole file".into());
                }
                crate::Opened::Body(body) => return Ok(body),
                crate::Opened::Redirect(location) => {
                    url = crate::facades::next_hop(&self.plugin, &self.permissions, &url, &location)
                        .map_err(|e| e.to_string())?;
                }
            }
        }
        Err(format!("more than {} redirects", crate::facades::MAX_REDIRECTS))
    }
}

/// Streams the video `video` of `plugin` to the player in the window. Refused when it can't
/// be downloaded, when its size can't be found, and while "Download only through a VPN" is on
/// with no VPN connected, as a stream fetches what a download does.
pub(crate) async fn play(core: &Core, plugin: &PluginId, video: &str) -> CoreResult<()> {
    let snapshot = core.media().snapshot();
    let (_, found) = crate::video_downloads::listed(&snapshot, plugin, video)?;
    let title = if found.title.is_empty() { found.id.clone() } else { found.title.clone() };
    // In English messages the title keeps its own direction.
    let named = crate::display::part(&title);
    if !found.downloadable {
        return Err(CoreError::Invalid(format!("{named} can be watched on its page only")));
    }
    let vpn = &core.ports().vpn;
    if vpn.only() && vpn.read().await.1.is_none() {
        return Err(CoreError::Invalid(format!(
            "{named} can't stream: \"Download only through a VPN\" is on, and no VPN is connected"
        )));
    }
    let file = crate::video_downloads::locate_once(core, plugin, video).await?;
    let kernel = core.kernel();
    let (origin, size) = if file.pieces {
        let size = file.size.ok_or_else(|| CoreError::Invalid(format!("{named} can't stream: its size is unknown")))?;
        (Origin::Pieces(crate::video_downloads::pieces_of(core, plugin, video)), size)
    } else {
        let permissions = kernel.manifest(plugin)?.permissions.clone();
        crate::facades::check_url(plugin, &permissions, &file.url)
            .map_err(|error| CoreError::Plugin { plugin: plugin.clone(), error })?;
        let http = core.ports().http.clone();
        let address = Address {
            plugin: plugin.clone(),
            permissions: permissions.clone(),
            http: http.clone(),
            url: Mutex::new(file.url.clone()),
            relocate: relocate(core, plugin, video),
        };
        let size = match file.size {
            Some(size) => size,
            // The server says it at the first byte.
            None => address
                .open(0)
                .await
                .map_err(CoreError::Download)?
                .total
                .ok_or_else(|| CoreError::Invalid(format!("{named} can't stream: its size is unknown")))?,
        };
        let url = address.url.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let relocate = address.relocate.clone();
        (Origin::Url { plugin: plugin.clone(), permissions: Box::new(permissions), http, url, relocate }, size)
    };
    let local = core.media().on_disk_finder(place_key(plugin, video));
    let stream = Stream::start(origin, size, &file.extension, local).await.map_err(|e| CoreError::Io(e.to_string()))?;
    let start = place(core, plugin, video).unwrap_or(0.0);
    core.media().play_stream(plugin, video, &found.link, &title, start, stream);
    Ok(())
}

/// Asks the plugin for the address of `video` again.
fn relocate(core: &Core, plugin: &PluginId, video: &str) -> Relocate {
    let weak = Arc::downgrade(&core.inner);
    let (plugin, video) = (plugin.clone(), video.to_owned());
    Arc::new(move || {
        let (weak, plugin, video) = (weak.clone(), plugin.clone(), video.clone());
        Box::pin(async move {
            let inner = weak.upgrade().ok_or_else(|| CoreError::Download("the launcher is closing".into()))?;
            let core = Core { inner };
            let provided = core.kernel().provided(&plugin).await?;
            let videos = require(&plugin, Capability::Videos, provided.videos)?;
            let file = core.kernel().guard(&plugin, "videos.file", videos.file(&video)).await?;
            Ok(file.url)
        })
    })
}

/// The config key of a streamed video's place, and of its download: `<plugin>:<video>`.
pub(crate) fn place_key(plugin: &PluginId, video: &str) -> String {
    format!("{plugin}:{video}")
}

/// Where the player stopped watching the stream of `video`, in seconds.
pub(crate) fn place(core: &Core, plugin: &PluginId, video: &str) -> Option<f64> {
    core.kernel().config().get(&["app", "stream_places", &place_key(plugin, video)]).as_f64()
}

/// Keeps where the player is in the stream of `video`, or with `None` forgets it: it was
/// watched to the end, or only begun.
pub(crate) fn keep_place(core: &Core, plugin: &PluginId, video: &str, seconds: Option<f64>) {
    let key = place_key(plugin, video);
    let path = ["app", "stream_places", &key];
    let kept = match seconds {
        Some(seconds) => core.kernel().config().set(&path, serde_json::json!(seconds)),
        None if core.kernel().config().get(&path).is_null() => Ok(()),
        None => core.kernel().config().remove(&path),
    };
    if let Err(e) = kept {
        tracing::warn!(error = %e, "could not keep a streamed video's place");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_range_names_the_bytes_it_asks_for() {
        assert_eq!(span(None, 100), Some((0, 100, false)));
        assert_eq!(span(Some("bytes=0-"), 100), Some((0, 100, true)));
        assert_eq!(span(Some("bytes=10-19"), 100), Some((10, 20, true)));
        assert_eq!(span(Some("bytes=90-200"), 100), Some((90, 100, true)), "cut at the end");
        assert_eq!(span(Some("bytes=-30"), 100), Some((70, 100, true)), "the last 30");
        assert_eq!(span(Some("bytes=-300"), 100), Some((0, 100, true)));
        assert_eq!(span(Some("bytes=100-"), 100), None, "past the end");
        assert_eq!(span(Some("bytes=-0"), 100), None);
        assert_eq!(span(Some("bytes=0-1,5-6"), 100), Some((0, 100, false)), "several parts: the whole file");
        assert_eq!(span(Some("bytes=5-2"), 100), Some((0, 100, false)), "a range backwards is ignored");
        assert_eq!(span(Some("items=0-5"), 100), Some((0, 100, false)));
        assert_eq!(span(Some("bytes=0-"), 0), None, "an empty file has no byte 0");
    }

    #[test]
    fn a_request_head_gives_its_method_path_host_and_range() {
        let head = "GET /abc/video.mp4 HTTP/1.1\r\nHost: 127.0.0.1:4000\r\nrange: bytes=5-\r\nUser-Agent: mpv";
        assert_eq!(
            Request::parse(head),
            Some(Request {
                method: "GET".into(),
                target: "/abc/video.mp4".into(),
                host: Some("127.0.0.1:4000".into()),
                range: Some("bytes=5-".into()),
            })
        );
        assert_eq!(Request::parse("GET"), None);
        assert_eq!(Request::parse("GET / HTTP/1.1\r\nno colon"), None);
    }

    #[test]
    fn each_token_is_new_and_long() {
        let (a, b) = (token(), token());
        assert_eq!(a.len(), 32);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }
}
