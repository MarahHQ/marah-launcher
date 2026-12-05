use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use futures::StreamExt;
use launcher_api::{HttpRequest, HttpResponse, PluginError, PluginResult};
use launcher_core::{
    Body, Front, HttpTransport, LoginSession, Opened, Opener, ProcessExit, ProcessHandle, ProcessSpawner, SpawnCommand,
    Windows,
};
use sha2::{Digest, Sha256};
use tokio::sync::{oneshot, watch};

#[derive(Default)]
struct HttpState {
    files: BTreeMap<String, Vec<u8>>,
    /// URL start -> the body of each URL under it that `files` doesn't have.
    under: Vec<(String, Vec<u8>)>,
    /// URL -> bytes to send before the connection "drops", for the next request only.
    cut_after: BTreeMap<String, usize>,
    no_range: bool,
    /// URL -> bytes to send before waiting for the gate, for the next request only.
    hold_after: BTreeMap<String, (usize, watch::Receiver<bool>)>,
    /// URL -> the gate the next plain request waits for before it answers.
    hold_send: BTreeMap<String, watch::Receiver<bool>>,
    requests: Vec<(String, u64)>,
    /// URL -> where it redirects.
    redirects: BTreeMap<String, String>,
    /// URLs of plain (not download) requests.
    sent: Vec<String>,
    /// Plain requests' URLs, each with its Range header if it had one.
    sent_ranges: Vec<(String, Option<String>)>,
}

impl HttpState {
    /// What `url` answers: its own file, else the body of the first prefix it starts with.
    fn body(&self, url: &str) -> Option<&Vec<u8>> {
        self.files.get(url).or_else(|| self.under.iter().find(|(prefix, _)| url.starts_with(prefix)).map(|(_, b)| b))
    }
}

/// Lets a held download, request, lookup or unpack go on. Dropping it also lets it go on.
pub struct Gate(watch::Sender<bool>);

impl Gate {
    /// A closed gate, and what waits for it: `wait_for(|open| *open)`.
    pub(crate) fn new() -> (Gate, watch::Receiver<bool>) {
        let (tx, rx) = watch::channel(false);
        (Gate(tx), rx)
    }

    pub fn release(&self) {
        let _ = self.0.send(true);
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        self.release();
    }
}

/// An in-memory web server.
#[derive(Clone, Default)]
pub struct FakeHttp {
    state: Arc<Mutex<HttpState>>,
}

impl FakeHttp {
    fn lock(&self) -> std::sync::MutexGuard<'_, HttpState> {
        self.state.lock().unwrap()
    }

    /// Serves `body` at `url` and returns its SHA-256 in hex.
    pub fn serve(&self, url: &str, body: impl Into<Vec<u8>>) -> String {
        let body = body.into();
        let sha = hex::encode(Sha256::digest(&body));
        self.lock().files.insert(url.to_owned(), body);
        sha
    }

    /// Serves `body` at each URL that starts with `prefix` and that [`FakeHttp::serve`]
    /// doesn't serve: a site's answer to every search, for one. The first prefix that fits
    /// answers.
    pub fn serve_under(&self, prefix: &str, body: impl Into<Vec<u8>>) {
        self.lock().under.push((prefix.to_owned(), body.into()));
    }

    /// The next download of `url` stops with an error after `bytes` bytes.
    pub fn cut_next_after(&self, url: &str, bytes: usize) {
        self.lock().cut_after.insert(url.to_owned(), bytes);
    }

    /// The next download of `url` sends `bytes` bytes, then waits until the gate is released.
    pub fn hold_after(&self, url: &str, bytes: usize) -> Gate {
        let (tx, rx) = watch::channel(false);
        self.lock().hold_after.insert(url.to_owned(), (bytes, rx));
        Gate(tx)
    }

    /// The next plain request of `url` waits until the gate is released, then answers.
    pub fn hold_next(&self, url: &str) -> Gate {
        let (tx, rx) = watch::channel(false);
        self.lock().hold_send.insert(url.to_owned(), rx);
        Gate(tx)
    }

    /// Answers `from` with a 302 to `to` (absolute or relative).
    pub fn redirect(&self, from: &str, to: &str) {
        self.lock().redirects.insert(from.to_owned(), to.to_owned());
    }

    /// Ignore Range requests and always send the whole file.
    pub fn ignore_ranges(&self) {
        self.lock().no_range = true;
    }

    /// Every plain request so far (not downloads), by URL.
    pub fn sent(&self) -> Vec<String> {
        self.lock().sent.clone()
    }

    /// Every plain request so far, by URL, with its Range header (`bytes=a-b`) if it had one.
    pub fn sent_ranges(&self) -> Vec<(String, Option<String>)> {
        self.lock().sent_ranges.clone()
    }

    /// Every download request so far: URL and starting offset.
    pub fn requests(&self) -> Vec<(String, u64)> {
        self.lock().requests.clone()
    }

    /// Every URL asked for so far that this server doesn't serve, once each. It answers them
    /// with a 404, never with a request to the network.
    pub fn unserved(&self) -> Vec<String> {
        let state = self.lock();
        let asked = state.sent.iter().chain(state.requests.iter().map(|(url, _)| url));
        let mut out: Vec<String> =
            asked.filter(|url| state.body(url).is_none() && !state.redirects.contains_key(*url)).cloned().collect();
        out.sort();
        out.dedup();
        out
    }
}

#[async_trait]
impl HttpTransport for FakeHttp {
    async fn send(&self, request: HttpRequest) -> PluginResult<HttpResponse> {
        let held = {
            let mut state = self.lock();
            state.sent.push(request.url.clone());
            let range = request.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("range")).map(|(_, v)| v.clone());
            state.sent_ranges.push((request.url.clone(), range));
            state.hold_send.remove(&request.url)
        };
        // Not under the lock: other requests answer while this one waits.
        if let Some(mut gate) = held {
            let _ = gate.wait_for(|open| *open).await;
        }
        let state = self.lock();
        if let Some(to) = state.redirects.get(&request.url) {
            let headers = vec![("Location".to_owned(), to.clone())];
            return Ok(HttpResponse { status: 302, headers, body: Vec::new() });
        }
        let Some(body) = state.body(&request.url) else {
            return Ok(HttpResponse { status: 404, headers: Vec::new(), body: Vec::new() });
        };
        // `Range: bytes=a-b` gets a 206 with those bytes, unless ranges are ignored.
        let range = request
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("range"))
            .and_then(|(_, v)| v.strip_prefix("bytes="))
            .and_then(|v| v.split_once('-'))
            .and_then(|(a, b)| Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?)))
            .filter(|_| !state.no_range);
        match range {
            Some((from, to)) if from < body.len() => {
                let last = to.min(body.len() - 1);
                let piece = body[from..=last].to_vec();
                let headers = vec![("Content-Range".to_owned(), format!("bytes {from}-{last}/{}", body.len()))];
                Ok(HttpResponse { status: 206, headers, body: piece })
            }
            Some(_) => Ok(HttpResponse { status: 416, headers: Vec::new(), body: Vec::new() }),
            None => Ok(HttpResponse { status: 200, headers: Vec::new(), body: body.clone() }),
        }
    }

    async fn open(&self, url: &str, offset: u64) -> PluginResult<Opened> {
        let mut state = self.lock();
        state.requests.push((url.to_owned(), offset));
        if let Some(to) = state.redirects.get(url) {
            return Ok(Opened::Redirect(to.clone()));
        }
        let body = state.body(url).cloned().ok_or_else(|| PluginError::Network(format!("404 {url}")))?;
        let total = body.len() as u64;
        let (resumed, start) = if state.no_range || offset == 0 { (false, 0) } else { (true, offset as usize) };
        let mut rest = body[start.min(body.len())..].to_vec();
        let cut = state.cut_after.remove(url);
        if let Some(cut) = cut {
            rest.truncate(cut);
        }
        let (held, gate) = match state.hold_after.remove(url) {
            Some((bytes, gate)) => (rest.split_off(bytes.min(rest.len())), Some(gate)),
            None => (Vec::new(), None),
        };
        // Small chunks, so progress has several steps.
        let chunks_of =
            |bytes: &[u8]| bytes.chunks(4096).map(|c| Ok(c.to_vec())).collect::<Vec<PluginResult<Vec<u8>>>>();
        let mut stream = futures::stream::iter(chunks_of(&rest)).boxed();
        if let Some(mut gate) = gate {
            let wait = futures::stream::once(async move {
                let _ = gate.wait_for(|open| *open).await;
            })
            .filter_map(|()| async { None });
            stream = stream.chain(wait).chain(futures::stream::iter(chunks_of(&held))).boxed();
        }
        if cut.is_some() {
            stream =
                stream.chain(futures::stream::iter([Err(PluginError::Network("connection reset".into()))])).boxed();
        }
        Ok(Opened::Body(Body { resumed, total: Some(total), chunks: stream }))
    }
}

/// A process the fake spawner started.
#[derive(Clone)]
pub struct SpawnedProcess {
    pub command: SpawnCommand,
    /// The process id the fake gave it.
    pub id: u32,
    exit: Arc<Mutex<Option<oneshot::Sender<ProcessExit>>>>,
    signals: Arc<Mutex<Vec<Signal>>>,
}

/// What the host did to a process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    /// Asked it to close.
    Terminate,
    Kill,
}

impl SpawnedProcess {
    /// Makes the process exit with `code`.
    pub fn exit(&self, code: i32) {
        if let Some(tx) = self.exit.lock().unwrap().take() {
            let _ = tx.send(ProcessExit { code: Some(code), success: code == 0 });
        }
    }

    /// What the host did to it, in order.
    pub fn signals(&self) -> Vec<Signal> {
        self.signals.lock().unwrap().clone()
    }
}

/// Records spawn requests instead of starting programs. Each process runs until the test
/// calls [`SpawnedProcess::exit`], or the host kills it.
///
/// Programs run for their output ([`ProcessSpawner::output`]) print what the test set with
/// [`FakeSpawner::prints`], or hang with [`FakeSpawner::hangs`]. `PATH` is what the test set
/// with [`FakeSpawner::on_path`].
#[derive(Clone)]
pub struct FakeSpawner {
    spawned: Arc<Mutex<Vec<SpawnedProcess>>>,
    count: watch::Sender<usize>,
    outputs: Arc<Mutex<std::collections::HashMap<std::path::PathBuf, Option<Vec<u8>>>>>,
    path: Arc<Mutex<std::collections::HashMap<String, std::path::PathBuf>>>,
    ran: Arc<Mutex<Vec<SpawnCommand>>>,
    ignores_terminate: Arc<std::sync::atomic::AtomicBool>,
}

/// The first process id the fake gives out.
pub const FIRST_PID: u32 = 1000;

impl Default for FakeSpawner {
    fn default() -> Self {
        Self {
            spawned: Arc::default(),
            count: watch::channel(0).0,
            outputs: Arc::default(),
            path: Arc::default(),
            ran: Arc::default(),
            ignores_terminate: Arc::default(),
        }
    }
}

impl FakeSpawner {
    /// The program at `program` prints `output` and exits.
    pub fn prints(&self, program: &std::path::Path, output: &[u8]) {
        self.outputs.lock().unwrap().insert(program.to_path_buf(), Some(output.to_vec()));
    }

    /// The program at `program` never ends.
    pub fn hangs(&self, program: &std::path::Path) {
        self.outputs.lock().unwrap().insert(program.to_path_buf(), None);
    }

    /// `name` is on `PATH`, at `path`.
    pub fn on_path(&self, name: &str, path: &std::path::Path) {
        self.path.lock().unwrap().insert(name.into(), path.to_path_buf());
    }

    /// Processes spawned from now on don't close when asked: only a kill stops them.
    pub fn ignore_terminate(&self) {
        self.ignores_terminate.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// The programs run for their output, in order.
    pub fn ran(&self) -> Vec<SpawnCommand> {
        self.ran.lock().unwrap().clone()
    }

    pub fn spawned(&self) -> Vec<SpawnedProcess> {
        self.spawned.lock().unwrap().clone()
    }

    /// Waits until at least `n` processes were spawned.
    pub async fn wait_for(&self, n: usize) -> SpawnedProcess {
        let mut rx = self.count.subscribe();
        rx.wait_for(|count| *count >= n).await.expect("the spawner lives as long as the test");
        self.spawned()[n - 1].clone()
    }
}

struct FakeProcess {
    id: u32,
    exit: Option<oneshot::Receiver<ProcessExit>>,
    tx: Arc<Mutex<Option<oneshot::Sender<ProcessExit>>>>,
    signals: Arc<Mutex<Vec<Signal>>>,
    ignores_terminate: bool,
}

#[async_trait]
impl ProcessSpawner for FakeSpawner {
    async fn spawn(&self, command: SpawnCommand) -> PluginResult<Box<dyn ProcessHandle>> {
        let (tx, rx) = oneshot::channel();
        let tx = Arc::new(Mutex::new(Some(tx)));
        let signals = Arc::<Mutex<Vec<Signal>>>::default();
        let mut spawned = self.spawned.lock().unwrap();
        let id = FIRST_PID + spawned.len() as u32;
        spawned.push(SpawnedProcess { command, id, exit: tx.clone(), signals: signals.clone() });
        drop(spawned);
        self.count.send_modify(|c| *c += 1);
        let ignores_terminate = self.ignores_terminate.load(std::sync::atomic::Ordering::SeqCst);
        Ok(Box::new(FakeProcess { id, exit: Some(rx), tx, signals, ignores_terminate }))
    }

    async fn output(
        &self,
        command: SpawnCommand,
        _timeout: std::time::Duration,
        limit: usize,
    ) -> PluginResult<Option<Vec<u8>>> {
        let output = self.outputs.lock().unwrap().get(&command.program).cloned();
        self.ran.lock().unwrap().push(command.clone());
        match output {
            Some(Some(mut out)) => {
                out.truncate(limit);
                Ok(Some(out))
            }
            Some(None) => Ok(None),
            None => Err(PluginError::Other(format!("the test gave {:?} no output", command.program))),
        }
    }

    fn which(&self, name: &str) -> Option<std::path::PathBuf> {
        self.path.lock().unwrap().get(name).cloned()
    }
}

#[async_trait]
impl ProcessHandle for FakeProcess {
    fn id(&self) -> Option<u32> {
        self.exit.is_some().then_some(self.id)
    }

    async fn terminate(&mut self) -> PluginResult<()> {
        self.signals.lock().unwrap().push(Signal::Terminate);
        if !self.ignores_terminate
            && let Some(tx) = self.tx.lock().unwrap().take()
        {
            let _ = tx.send(ProcessExit { code: None, success: false });
        }
        Ok(())
    }

    async fn wait(&mut self) -> PluginResult<ProcessExit> {
        let rx = self.exit.as_mut().ok_or_else(|| PluginError::Other("already waited".into()))?;
        rx.await.map_err(|_| PluginError::Other("the test dropped the process".into()))
    }

    async fn kill(&mut self) -> PluginResult<()> {
        self.signals.lock().unwrap().push(Signal::Kill);
        self.exit = None;
        Ok(())
    }
}

/// A game's processes as the test says: the one the launcher started, and the ones the test
/// adds below it, as a start script that starts the game in the background, or a sandbox.
#[derive(Clone, Default)]
pub struct FakeProcessTree {
    state: Arc<Mutex<TreeState>>,
}

#[derive(Default)]
struct TreeState {
    /// The process the launcher started -> the processes below it.
    below: std::collections::BTreeMap<u32, Vec<u32>>,
    /// They don't close when asked, only when killed.
    stubborn: bool,
    /// Each `end`: the processes, and whether it killed them.
    ended: Vec<(Vec<u32>, bool)>,
    /// Processes the test started on their own, as a store's client starts a game: id ->
    /// command line.
    started: std::collections::BTreeMap<u32, String>,
    /// Processes that carry an environment variable, as Steam's runtime sets `SteamAppId` on a
    /// game it reparents out of the reaper's tree: id -> (key, value).
    envs: std::collections::BTreeMap<u32, (String, String)>,
    /// Those of them that ended.
    gone: std::collections::BTreeSet<u32>,
    /// Processes the test started below another it started: id -> parent.
    parents: std::collections::BTreeMap<u32, u32>,
}

impl FakeProcessTree {
    /// Process `id` runs below the game started as `root`.
    pub fn add(&self, root: u32, id: u32) {
        self.state.lock().unwrap().below.entry(root).or_default().push(id);
    }

    /// Process `id` starts with `command_line`, not below anything Marah Launcher started: a game a
    /// store's client started.
    pub fn start(&self, id: u32, command_line: &str) {
        self.state.lock().unwrap().started.insert(id, command_line.into());
    }

    /// Process `id` starts with `command_line`, below process `parent`, which the test started:
    /// a game's own helper, or what a sandbox starts.
    pub fn start_below(&self, parent: u32, id: u32, command_line: &str) {
        let mut state = self.state.lock().unwrap();
        state.started.insert(id, command_line.into());
        state.parents.insert(id, parent);
    }

    /// Process `id` runs carrying `key`=`value` in its environment, not below anything Marah Launcher
    /// started: a game Steam's runtime reparented out of its reaper (`SteamAppId`).
    pub fn with_env(&self, id: u32, key: &str, value: &str) {
        self.state.lock().unwrap().envs.insert(id, (key.into(), value.into()));
    }

    /// Process `id` ended by itself.
    pub fn exit(&self, id: u32) {
        let mut state = self.state.lock().unwrap();
        if state.started.remove(&id).is_some() {
            state.gone.insert(id);
        }
        state.envs.remove(&id);
        state.parents.remove(&id);
        for ids in state.below.values_mut() {
            ids.retain(|i| *i != id);
        }
    }

    /// The processes below a game don't close when asked to, only when killed.
    pub fn stubborn(&self) {
        self.state.lock().unwrap().stubborn = true;
    }

    /// Each `end` the core asked for: the processes, and whether it killed them.
    pub fn ended(&self) -> Vec<(Vec<u32>, bool)> {
        self.state.lock().unwrap().ended.clone()
    }
}

impl launcher_core::ProcessTree for FakeProcessTree {
    fn members(&self, root: u32) -> Vec<u32> {
        let state = self.state.lock().unwrap();
        let below = state.below.get(&root).cloned().unwrap_or_default();
        // A process the test started is gone once it ends; whether the launcher's own runs is
        // the fake handle's to say, and the core drops it once it exited.
        let root = (!state.gone.contains(&root)).then_some(root);
        root.into_iter().chain(below).collect()
    }

    fn find(&self, text: &str) -> Vec<u32> {
        let state = self.state.lock().unwrap();
        let matches = |id: &u32| state.started.get(id).is_some_and(|line| line.contains(text));
        // Each match not below another match, as the system's adapter gives them.
        state.started.keys().filter(|id| matches(id) && !state.parents.get(id).is_some_and(matches)).copied().collect()
    }

    fn with_env(&self, key: &str, value: &str) -> Vec<u32> {
        let state = self.state.lock().unwrap();
        let mut ids: Vec<u32> = state
            .envs
            .iter()
            .filter(|(id, (k, v))| !state.gone.contains(id) && k == key && v == value)
            .map(|(id, _)| *id)
            .collect();
        // And every process below them.
        let mut i = 0;
        while i < ids.len() {
            let parent = ids[i];
            ids.extend(
                state
                    .parents
                    .iter()
                    .filter(|(child, of)| **of == parent && !ids.contains(child))
                    .map(|(c, _)| *c)
                    .collect::<Vec<_>>(),
            );
            i += 1;
        }
        ids
    }

    fn end(&self, ids: &[u32], force: bool) {
        let mut state = self.state.lock().unwrap();
        state.ended.push((ids.to_vec(), force));
        if force || !state.stubborn {
            for below in state.below.values_mut() {
                below.retain(|i| !ids.contains(i));
            }
            for id in ids {
                if state.started.remove(id).is_some() {
                    state.gone.insert(*id);
                }
                state.envs.remove(id);
                state.parents.remove(id);
            }
        }
    }
}

/// What the host brought to the front.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    Game(u32),
    Launcher,
}

/// Windows the test controls. A game's window shows at once unless the test calls
/// [`FakeWindows::no_windows`]. Bringing a window to the front puts it in front, until the
/// test says otherwise with [`FakeWindows::set_front`].
#[derive(Clone)]
pub struct FakeWindows {
    front: Arc<Mutex<Front>>,
    windows: Arc<std::sync::atomic::AtomicBool>,
    shown: Arc<Mutex<Vec<Shown>>>,
    kept: Arc<Mutex<Vec<Vec<u32>>>>,
    prompts: Arc<Mutex<Vec<Vec<u32>>>>,
    problem: Arc<Mutex<Option<String>>>,
    /// A game whose windows all closed is over, as on macOS.
    window_ends_game: Arc<std::sync::atomic::AtomicBool>,
    /// Processes with no window, while games have theirs.
    windowless: Arc<Mutex<std::collections::BTreeSet<u32>>>,
}

impl Default for FakeWindows {
    fn default() -> Self {
        Self {
            front: Arc::new(Mutex::new(Front::Launcher)),
            windows: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            shown: Arc::default(),
            kept: Arc::default(),
            prompts: Arc::default(),
            problem: Arc::default(),
            window_ends_game: Arc::default(),
            windowless: Arc::default(),
        }
    }
}

impl FakeWindows {
    /// The desktop's problem, for example a missing tool: what `Windows::problem` says.
    pub fn set_problem(&self, problem: &str) {
        *self.problem.lock().unwrap() = Some(problem.into());
    }

    pub fn set_front(&self, front: Front) {
        *self.front.lock().unwrap() = front;
    }

    /// Games have no window to show: none yet, or the player closed it.
    pub fn no_windows(&self) {
        self.windows.store(false, std::sync::atomic::Ordering::SeqCst);
    }

    /// A game whose windows all closed is over, as on macOS, where a program outlives them.
    pub fn windows_end_games(&self) {
        self.window_ends_game.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Process `id` has no window, while the others keep theirs.
    pub fn windowless(&self, id: u32) {
        self.windowless.lock().unwrap().insert(id);
    }

    /// Games' windows show again, as when a slow game's window finally opens.
    pub fn windows_open(&self) {
        self.windows.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// What the host brought to the front, in order.
    pub fn shown(&self) -> Vec<Shown> {
        self.shown.lock().unwrap().clone()
    }

    /// The game processes the host asked to keep on screen, one list per ask, in order.
    pub fn kept(&self) -> Vec<Vec<u32>> {
        self.kept.lock().unwrap().clone()
    }

    /// The processes whose windows the host showed while it waited for a handed-over game,
    /// one list per time they were shown, in order.
    pub fn prompts(&self) -> Vec<Vec<u32>> {
        self.prompts.lock().unwrap().clone()
    }
}

impl Windows for FakeWindows {
    fn front(&self) -> Front {
        *self.front.lock().unwrap()
    }

    fn show_game(&self, ids: &[u32]) -> bool {
        if !self.windows.load(std::sync::atomic::Ordering::SeqCst) {
            return false;
        }
        let windowless = self.windowless.lock().unwrap().clone();
        let Some(&id) = ids.iter().find(|id| !windowless.contains(id)) else { return false };
        self.shown.lock().unwrap().push(Shown::Game(id));
        let mut front = self.front.lock().unwrap();
        // A desktop that doesn't say which window is in front still doesn't say.
        if *front != Front::Unknown {
            *front = Front::Other(id);
        }
        true
    }

    fn problem(&self) -> Option<String> {
        self.problem.lock().unwrap().clone()
    }

    fn keep_game(&self, ids: &[u32]) {
        self.kept.lock().unwrap().push(ids.to_vec());
    }

    /// Shown as a game's window is: at once, unless the processes have no window.
    fn show_prompt(&self, ids: &[u32]) -> bool {
        if !self.windows.load(std::sync::atomic::Ordering::SeqCst) {
            return false;
        }
        let windowless = self.windowless.lock().unwrap().clone();
        if ids.iter().all(|id| windowless.contains(id)) {
            return false;
        }
        self.prompts.lock().unwrap().push(ids.to_vec());
        true
    }

    fn has_window(&self, ids: &[u32]) -> Option<bool> {
        let windowless = self.windowless.lock().unwrap();
        let any = ids.iter().any(|id| !windowless.contains(id));
        Some(self.windows.load(std::sync::atomic::Ordering::SeqCst) && any)
    }

    fn window_close_ends_game(&self) -> bool {
        self.window_ends_game.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn show_launcher(&self) {
        self.shown.lock().unwrap().push(Shown::Launcher);
        let mut front = self.front.lock().unwrap();
        if *front != Front::Unknown {
            *front = Front::Launcher;
        }
    }
}

/// A login session the test controls. The build can start at login, as an installed one,
/// unless the test calls [`FakeLoginSession::no_login`].
#[derive(Clone)]
pub struct FakeLoginSession {
    login: Arc<std::sync::atomic::AtomicBool>,
    logins: Arc<Mutex<Vec<bool>>>,
    login_refusal: Arc<Mutex<Option<String>>>,
    packages: Arc<Mutex<Vec<(std::path::PathBuf, launcher_core::PackageManager)>>>,
    package_refusal: Arc<Mutex<Option<launcher_core::PackageError>>>,
}

impl Default for FakeLoginSession {
    fn default() -> Self {
        Self {
            login: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            logins: Arc::default(),
            login_refusal: Arc::default(),
            packages: Arc::default(),
            package_refusal: Arc::default(),
        }
    }
}

impl FakeLoginSession {
    /// The build can't start at login, as one that isn't installed.
    pub fn no_login(&self) {
        self.login.store(false, std::sync::atomic::Ordering::SeqCst);
    }

    /// The system refuses each change to start at login, with `error`.
    pub fn refuse_login(&self, error: &str) {
        *self.login_refusal.lock().unwrap() = Some(error.into());
    }

    /// Each change to start at login the system carried out, in order.
    pub fn logins(&self) -> Vec<bool> {
        self.logins.lock().unwrap().clone()
    }

    /// The package manager refuses each launcher package with `error`.
    pub fn refuse_packages(&self, error: launcher_core::PackageError) {
        *self.package_refusal.lock().unwrap() = Some(error);
    }

    /// Each launcher package the package manager installed, with the file it was given (which
    /// existed then), in order.
    pub fn packages(&self) -> Vec<(std::path::PathBuf, launcher_core::PackageManager)> {
        self.packages.lock().unwrap().clone()
    }
}

impl LoginSession for FakeLoginSession {
    fn can_start_at_login(&self) -> bool {
        self.login.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn start_at_login(&self, on: bool) -> Result<(), String> {
        if let Some(error) = self.login_refusal.lock().unwrap().clone() {
            return Err(error);
        }
        self.logins.lock().unwrap().push(on);
        Ok(())
    }

    fn install_package(
        &self,
        file: &std::path::Path,
        manager: launcher_core::PackageManager,
    ) -> Result<(), launcher_core::PackageError> {
        if let Some(error) = self.package_refusal.lock().unwrap().clone() {
            return Err(error);
        }
        assert!(file.is_file(), "the package manager is given a file that exists: {}", file.display());
        self.packages.lock().unwrap().push((file.to_path_buf(), manager));
        Ok(())
    }
}

/// An opener that keeps what it was asked to open, and opens nothing.
#[derive(Clone, Default)]
pub struct FakeOpener {
    links: Arc<Mutex<Vec<String>>>,
    paths: Arc<Mutex<Vec<std::path::PathBuf>>>,
}

impl FakeOpener {
    /// Each link opened, in order.
    pub fn links(&self) -> Vec<String> {
        self.links.lock().unwrap().clone()
    }

    /// Each file or folder opened, in order.
    pub fn paths(&self) -> Vec<std::path::PathBuf> {
        self.paths.lock().unwrap().clone()
    }
}

impl Opener for FakeOpener {
    fn open_link(&self, link: &str) -> Result<(), String> {
        self.links.lock().unwrap().push(link.to_owned());
        Ok(())
    }

    fn open_path(&self, path: &std::path::Path) -> Result<(), String> {
        self.paths.lock().unwrap().push(path.to_path_buf());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::FakeProcessTree;
    use crate::contract::{self, ProcessFixture};

    /// Starts the contract's processes in the fake, each with an id of its own.
    struct Processes {
        tree: FakeProcessTree,
        next: u32,
    }

    impl Processes {
        fn id(&mut self) -> u32 {
            self.next += 1;
            self.next
        }
    }

    impl ProcessFixture for Processes {
        fn parent_and_child(&mut self, text: &str) -> (u32, u32) {
            let (parent, child) = (self.id(), self.id());
            self.tree.start(parent, &format!("game {text}"));
            self.tree.start_below(parent, child, &format!("game --helper {text}"));
            (parent, child)
        }

        fn env_parent_and_child(&mut self, key: &str, value: &str) -> (u32, u32) {
            let (parent, child) = (self.id(), self.id());
            self.tree.start(parent, "reaper");
            self.tree.with_env(parent, key, value);
            self.tree.start_below(parent, child, "game");
            (parent, child)
        }
    }

    /// Gives the windows contract a process the fake shows a window for, and one it doesn't.
    struct Windowed(super::FakeWindows);

    impl contract::WindowFixture for Windowed {
        fn windowed(&mut self) -> u32 {
            7
        }

        fn windowless(&mut self) -> u32 {
            self.0.windowless(8);
            8
        }
    }

    #[test]
    fn the_fake_keeps_the_windows_contract() {
        let windows = super::FakeWindows::default();
        contract::windows(&windows, &mut Windowed(windows.clone()));
        // The fake always says, so it says no outright.
        use launcher_core::Windows;
        assert_eq!(windows.has_window(&[8]), Some(false));
        assert_eq!(windows.has_window(&[7]), Some(true));
    }

    #[test]
    fn the_fake_keeps_the_process_tree_contract() {
        let tree = FakeProcessTree::default();
        contract::process_tree(&tree, &mut Processes { tree: tree.clone(), next: 100 });
    }
}
