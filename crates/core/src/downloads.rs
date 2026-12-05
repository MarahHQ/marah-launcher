//! The download manager: a long-lived task that fetches the files of a [`DownloadPlan`] into a
//! plugin's data folder.
//!
//! The app talks to it through a channel: submit, pause, resume, cancel. The task owns every
//! job. It runs at most [`HostConfig::max_downloads`](crate::HostConfig) at once and queues the
//! rest. Each running job is a worker task that reports progress back on a second channel.
//! The task publishes a snapshot of the jobs after each change, which the view reads.
//!
//! Each file goes to `<dest>.part` first. A later attempt continues from the end of that file
//! with a Range request; if the server sends the whole file instead, the part starts over.
//! When all bytes are in, the SHA-256 (and the signature, if any) must match before the part
//! becomes `<dest>`. A file that fails the check is deleted. A paused job keeps its part
//! files; a cancelled job deletes them.
//!
//! A job is a plugin's [`DownloadPlan`], into the plugin's data folder, or one file to a full
//! path ([`Downloads::submit_file`]), such as a video into the player's videos folder. A file
//! has no SHA-256: its size is checked, the size its plugin gave or else the size the server
//! sent. Its address may work for a while only, so the job asks for it ([`Locate`]) at each
//! start. A file can also come from its plugin itself, a piece at a time ([`Pieces`]), as a
//! video read through a sign-in: a later attempt then goes on from the last whole piece.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use futures::StreamExt;
use launcher_api::{
    Artifact, DownloadPlan, DownloadedArtifact, Event, JobId, Permissions, PluginError, PluginId, PluginResult,
    SignatureAlgorithm,
};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot, watch};

use crate::facades::check_url;
use crate::{
    Clock, ConfigService, CoreError, CoreResult, DirStorage, EventBus, HostConfig, HttpTransport, ProcessSpawner,
};

/// Where a download job is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobPhase {
    Queued,
    Downloading,
    Verifying,
    Unpacking,
    Paused,
    Done,
    Failed,
    Cancelled,
}

impl JobPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Downloading => "downloading",
            Self::Verifying => "verifying",
            Self::Unpacking => "unpacking",
            Self::Paused => "paused",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    /// The job will not run again.
    pub fn is_over(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Cancelled)
    }
}

#[derive(Clone, Debug)]
pub struct Job {
    pub id: JobId,
    pub plugin: PluginId,
    pub label: String,
    /// Where it comes from, for the player: a video's channel. Empty for a plugin's plan.
    pub from: String,
    /// One file of the player's, such as a video: it follows "Download only through a VPN".
    pub file: bool,
    pub received: u64,
    pub total: Option<u64>,
    /// Bytes a second, while it downloads; 0 otherwise.
    pub rate: u64,
    pub phase: JobPhase,
    /// Paused until the VPN is back, by "Download only through a VPN".
    pub waiting_vpn: bool,
    pub error: Option<String>,
}

/// A file job: one file of the player's, which the job puts at `dest`.
pub(crate) struct FileJob {
    pub label: String,
    /// Where it comes from, for the player.
    pub from: String,
    pub dest: PathBuf,
    /// Finds its address at each start.
    pub locate: Locate,
    /// The config path of the job's record; the manager removes it when the job ends.
    pub saved_at: Option<Vec<String>>,
    /// How far the job wrote the file, for a reader of the same file on this computer.
    pub written: Option<Arc<Written>>,
}

/// How far a file job wrote its file, start to end: a reader on this computer, such as the
/// stream of a video that downloads ([`crate::video_stream`]), reads those bytes from the disk.
///
/// The job writes `<dest>.part` in order, from its start. `bytes` is never more than the part
/// holds: the job lowers it before it cuts the part, and raises it only once a chunk is in the
/// file. When the part becomes `<dest>`, `done` is set. A reader that finds fewer bytes than it
/// asked for, or no file, reads them from the source again.
#[derive(Debug, Default)]
pub(crate) struct Written {
    bytes: AtomicU64,
    done: std::sync::atomic::AtomicBool,
}

impl Written {
    /// How many bytes from the start of the part are in it.
    pub fn bytes(&self) -> u64 {
        self.bytes.load(Ordering::SeqCst)
    }

    /// The part became the file: every byte is at `<dest>`.
    pub fn done(&self) -> bool {
        self.done.load(Ordering::SeqCst)
    }

    fn set(&self, bytes: u64) {
        self.bytes.store(bytes, Ordering::SeqCst);
    }

    fn finish(&self) {
        self.done.store(true, Ordering::SeqCst);
    }
}

/// The result of a job: the checked files.
pub(crate) type Outcome = CoreResult<Vec<DownloadedArtifact>>;

/// Where a file job's file is now: its address, and its size when known.
#[derive(Clone)]
pub(crate) struct Located {
    pub url: String,
    pub size: Option<u64>,
    /// The plugin hands out the file itself, in place of `url`.
    pub pieces: Option<Pieces>,
}

/// The piece of a file that starts at an offset, a multiple of
/// [`launcher_api::VIDEO_PIECE`]: empty past the end.
pub(crate) type Pieces = Arc<dyn Fn(u64) -> futures::future::BoxFuture<'static, PluginResult<Vec<u8>>> + Send + Sync>;

/// Finds a file job's address, at each start of the job.
pub(crate) type Locate = Arc<dyn Fn() -> futures::future::BoxFuture<'static, CoreResult<Located>> + Send + Sync>;

/// What a job fetches.
#[derive(Clone)]
enum Work {
    /// A plugin's plan, into its data folder.
    Plan(DownloadPlan),
    /// One file, to the full path `dest`.
    File { dest: PathBuf, locate: Locate, written: Option<Arc<Written>> },
}

/// Who waits for a job's end, and what it gets.
enum Reply {
    Plan(oneshot::Sender<Outcome>),
    /// The file's size.
    File(oneshot::Sender<CoreResult<u64>>),
}

/// What a job got.
enum Done {
    Plan(Vec<DownloadedArtifact>),
    File(u64),
}

enum Msg {
    Submit {
        id: JobId,
        plugin: PluginId,
        label: String,
        from: String,
        work: Work,
        /// The config path of the job's record, which the manager removes when it ends.
        saved_at: Option<Vec<String>>,
        reply: Reply,
    },
    Pause(JobId, oneshot::Sender<CoreResult<()>>),
    /// Takes an ended job off the list.
    Remove(JobId, oneshot::Sender<CoreResult<()>>),
    Resume(JobId, oneshot::Sender<CoreResult<()>>),
    Cancel(JobId, oneshot::Sender<CoreResult<()>>),
}

/// What a worker tells the manager.
enum Report {
    Phase(JobId, JobPhase),
    Total(JobId, u64),
    Progress(JobId, u64),
    Ended(JobId, Result<Done, Stopped>),
    /// The VPN the file jobs wait for is back.
    VpnBack,
}

/// Why a worker ended without the files.
enum Stopped {
    /// The manager asked it to stop.
    Asked,
    /// "Download only through a VPN" is on, and no VPN is connected.
    Vpn,
    Error(CoreError),
}

/// The ports the download manager takes: the files come over HTTP, and an AppImage runs to
/// unpack itself.
pub(crate) struct DownloadPorts {
    pub http: Arc<dyn HttpTransport>,
    pub spawner: Arc<dyn ProcessSpawner>,
    pub clock: Arc<dyn Clock>,
    /// For a 7z download.
    pub archives: Arc<dyn crate::Archives>,
}

/// What the download manager reads besides its ports: where each plugin's data folder is,
/// what each plugin may fetch, and where it saves and announces its jobs.
pub(crate) struct DownloadContext {
    pub ports: DownloadPorts,
    /// The data folder, the system, and how many downloads run at once.
    pub host: HostConfig,
    /// Each loaded plugin's permissions, as its manifest declares them.
    pub permissions: BTreeMap<PluginId, Permissions>,
    /// Holds a job's record under `app.downloads` until it ends.
    pub config: Arc<ConfigService>,
    pub bus: EventBus,
    /// "Download only through a VPN", which file jobs follow.
    pub vpn: crate::vpn::VpnRule,
}

impl DownloadContext {
    /// The rule is on and no VPN is connected.
    async fn without_vpn(&self) -> bool {
        self.vpn.only() && self.vpn.read().await.1.is_none()
    }
}

impl DownloadContext {
    fn permissions(&self, plugin: &PluginId) -> CoreResult<&Permissions> {
        self.permissions.get(plugin).ok_or_else(|| CoreError::UnknownPlugin(plugin.clone()))
    }
}

/// The app's handle on the download manager. Dropping it stops the manager; running jobs stop
/// where they are and keep their part files.
pub(crate) struct Downloads {
    next: AtomicU64,
    tx: mpsc::UnboundedSender<Msg>,
    jobs: watch::Receiver<BTreeMap<JobId, Job>>,
}

impl Downloads {
    /// Starts the manager task. Needs a Tokio runtime.
    pub fn spawn(context: DownloadContext) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        let (jobs_tx, jobs) = watch::channel(BTreeMap::new());
        let (reports_tx, reports) = mpsc::unbounded_channel();
        let max_running = context.host.max_downloads.max(1);
        let manager = Manager {
            context: Arc::new(context),
            max_running,
            jobs: jobs_tx,
            entries: BTreeMap::new(),
            queue: VecDeque::new(),
            reports_tx,
            vpn_watched: false,
        };
        tokio::spawn(manager.run(rx, reports));
        Self { next: AtomicU64::new(0), tx, jobs }
    }

    /// A new job id. Game installs take theirs from here too, so Downloads lists one id space.
    pub(crate) fn next_id(&self) -> JobId {
        JobId(self.next.fetch_add(1, Ordering::SeqCst) + 1)
    }

    pub fn jobs(&self) -> Vec<Job> {
        self.jobs.borrow().values().cloned().collect()
    }

    /// Queues the plan as one job. The receiver gets the checked files when the job ends.
    /// `saved_as` is the key under `app.downloads` that holds the job's record; the manager
    /// removes it when the job ends.
    pub fn submit(
        &self,
        plugin: &PluginId,
        plan: DownloadPlan,
        saved_as: Option<String>,
    ) -> (JobId, oneshot::Receiver<Outcome>) {
        let id = self.next_id();
        let (reply, rx) = oneshot::channel();
        let saved_at = saved_as.map(|key| vec!["app".to_owned(), "downloads".to_owned(), key]);
        let label = plan.label.clone();
        // A closed channel means the app is stopping; the receiver then reports that.
        let _ = self.tx.send(Msg::Submit {
            id,
            plugin: plugin.clone(),
            label,
            from: String::new(),
            work: Work::Plan(plan),
            saved_at,
            reply: Reply::Plan(reply),
        });
        (id, rx)
    }

    /// Queues one file as a job of `plugin`, to the full path `dest`. `locate` finds its address
    /// at each start. The receiver gets the file's size when the job ends. `saved_at` is the
    /// config path of the job's record; the manager removes it when the job ends.
    pub fn submit_file(&self, plugin: &PluginId, job: FileJob) -> (JobId, oneshot::Receiver<CoreResult<u64>>) {
        let id = self.next_id();
        let (reply, rx) = oneshot::channel();
        let _ = self.tx.send(Msg::Submit {
            id,
            plugin: plugin.clone(),
            label: job.label,
            from: job.from,
            work: Work::File { dest: job.dest, locate: job.locate, written: job.written },
            saved_at: job.saved_at,
            reply: Reply::File(reply),
        });
        (id, rx)
    }

    /// Runs the plan and waits for the checked files.
    pub async fn run(&self, plugin: &PluginId, plan: DownloadPlan) -> Outcome {
        let (_, rx) = self.submit(plugin, plan, None);
        rx.await.unwrap_or_else(|_| Err(stopping()))
    }

    pub async fn pause(&self, job: JobId) -> CoreResult<()> {
        self.ask(|reply| Msg::Pause(job, reply)).await
    }

    pub async fn resume(&self, job: JobId) -> CoreResult<()> {
        self.ask(|reply| Msg::Resume(job, reply)).await
    }

    pub async fn cancel(&self, job: JobId) -> CoreResult<()> {
        self.ask(|reply| Msg::Cancel(job, reply)).await
    }

    /// Takes a job that ended (done, failed or cancelled) off the list.
    pub async fn remove(&self, job: JobId) -> CoreResult<()> {
        self.ask(|reply| Msg::Remove(job, reply)).await
    }

    async fn ask(&self, msg: impl FnOnce(oneshot::Sender<CoreResult<()>>) -> Msg) -> CoreResult<()> {
        let (reply, rx) = oneshot::channel();
        self.tx.send(msg(reply)).map_err(|_| stopping())?;
        rx.await.unwrap_or_else(|_| Err(stopping()))
    }
}

fn stopping() -> CoreError {
    CoreError::Download("the download manager stopped".into())
}

struct Entry {
    plugin: PluginId,
    work: Work,
    saved_at: Option<Vec<String>>,
    reply: Option<Reply>,
    /// Set while a worker runs. Sending `true` asks it to stop.
    stop: Option<watch::Sender<bool>>,
    /// What to do when the worker has stopped.
    after_stop: AfterStop,
    /// When the speed was last worked out, and what had come then.
    sample: Option<(std::time::Instant, u64)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AfterStop {
    Nothing,
    Pause,
    Cancel,
}

struct Manager {
    context: Arc<DownloadContext>,
    max_running: usize,
    jobs: watch::Sender<BTreeMap<JobId, Job>>,
    entries: BTreeMap<JobId, Entry>,
    queue: VecDeque<JobId>,
    reports_tx: mpsc::UnboundedSender<Report>,
    /// A task waits for the VPN, for the file jobs that wait.
    vpn_watched: bool,
}

impl Manager {
    async fn run(mut self, mut rx: mpsc::UnboundedReceiver<Msg>, mut reports: mpsc::UnboundedReceiver<Report>) {
        loop {
            tokio::select! {
                msg = rx.recv() => match msg {
                    Some(msg) => self.handle(msg),
                    None => break,
                },
                Some(report) = reports.recv() => self.report(report).await,
            }
            self.start_queued();
        }
        // The app is stopping: stop every worker where it is. Saved records stay, so the next
        // start resumes these jobs.
        for entry in self.entries.values() {
            if let Some(stop) = &entry.stop {
                let _ = stop.send(true);
            }
        }
    }

    fn set(&self, id: JobId, f: impl FnOnce(&mut Job)) {
        self.jobs.send_modify(|jobs| {
            if let Some(job) = jobs.get_mut(&id) {
                f(job);
            }
        });
    }

    fn phase(&self, id: JobId) -> Option<JobPhase> {
        self.jobs.borrow().get(&id).map(|j| j.phase)
    }

    fn handle(&mut self, msg: Msg) {
        let bus = self.context.bus.clone();
        match msg {
            Msg::Submit { id, plugin, label, from, work, saved_at, reply } => {
                let total = match &work {
                    Work::Plan(plan) => plan.artifacts.iter().map(|a| a.size).sum::<Option<u64>>(),
                    // Known once the job finds the file.
                    Work::File { .. } => None,
                };
                let job = Job {
                    id,
                    plugin: plugin.clone(),
                    label: label.clone(),
                    from,
                    file: matches!(work, Work::File { .. }),
                    received: 0,
                    total,
                    rate: 0,
                    phase: JobPhase::Queued,
                    waiting_vpn: false,
                    error: None,
                };
                self.jobs.send_modify(|jobs| {
                    jobs.insert(id, job);
                });
                bus.publish(Event::DownloadQueued { job: id, plugin: plugin.clone(), label });
                self.entries.insert(
                    id,
                    Entry {
                        plugin,
                        work,
                        saved_at,
                        reply: Some(reply),
                        stop: None,
                        after_stop: AfterStop::Nothing,
                        sample: None,
                    },
                );
                self.queue.push_back(id);
            }
            Msg::Pause(id, reply) => {
                let _ = reply.send(self.pause(id));
            }
            Msg::Resume(id, reply) => {
                let _ = reply.send(self.resume(id));
            }
            Msg::Cancel(id, reply) => {
                let _ = reply.send(self.cancel(id));
            }
            Msg::Remove(id, reply) => {
                let _ = reply.send(self.remove(id));
            }
        }
    }

    fn pause(&mut self, id: JobId) -> CoreResult<()> {
        let phase = self.phase(id).ok_or(CoreError::UnknownJob(id))?;
        if !matches!(phase, JobPhase::Queued | JobPhase::Downloading) {
            return Err(CoreError::Invalid(format!("download {id} is {}, so it can't pause", phase.as_str())));
        }
        let entry = self.entries.get_mut(&id).ok_or(CoreError::UnknownJob(id))?;
        match &entry.stop {
            // Paused once the worker has stopped and written what it has.
            Some(stop) => {
                let _ = stop.send(true);
                entry.after_stop = AfterStop::Pause;
            }
            None => {
                self.queue.retain(|queued| *queued != id);
                self.paused(id);
            }
        }
        Ok(())
    }

    fn resume(&mut self, id: JobId) -> CoreResult<()> {
        let phase = self.phase(id).ok_or(CoreError::UnknownJob(id))?;
        if phase != JobPhase::Paused {
            return Err(CoreError::Invalid(format!("download {id} is {}, not paused", phase.as_str())));
        }
        // A paused job has no worker, so it goes straight back in the queue. One that waited
        // for the VPN checks it again when it starts.
        self.queue.push_back(id);
        self.set(id, |j| {
            j.phase = JobPhase::Queued;
            j.waiting_vpn = false;
        });
        self.context.bus.publish(Event::DownloadResumed { job: id });
        Ok(())
    }

    fn cancel(&mut self, id: JobId) -> CoreResult<()> {
        let phase = self.phase(id).ok_or(CoreError::UnknownJob(id))?;
        if phase.is_over() {
            return Err(CoreError::Invalid(format!("download {id} is already {}", phase.as_str())));
        }
        let entry = self.entries.get_mut(&id).ok_or(CoreError::UnknownJob(id))?;
        match &entry.stop {
            Some(stop) => {
                let _ = stop.send(true);
                entry.after_stop = AfterStop::Cancel;
            }
            None => {
                self.queue.retain(|queued| *queued != id);
                self.finish_cancel(id);
            }
        }
        Ok(())
    }

    fn remove(&mut self, id: JobId) -> CoreResult<()> {
        let phase = self.phase(id).ok_or(CoreError::UnknownJob(id))?;
        if !phase.is_over() {
            return Err(CoreError::Invalid(format!("download {id} is {}: cancel it first", phase.as_str())));
        }
        self.jobs.send_modify(|jobs| {
            jobs.remove(&id);
        });
        Ok(())
    }

    /// Works out the speed of job `id`, which has `received` bytes now: over a second at least,
    /// and smoothed.
    fn sample(&mut self, id: JobId, received: u64) {
        let now = self.context.ports.clock.now();
        let Some(entry) = self.entries.get_mut(&id) else { return };
        let Some((then, before)) = entry.sample else {
            entry.sample = Some((now, received));
            return;
        };
        let elapsed = now.saturating_duration_since(then).as_secs_f64();
        if elapsed < 1.0 {
            return;
        }
        entry.sample = Some((now, received));
        let now_rate = (received.saturating_sub(before) as f64 / elapsed) as u64;
        self.set(id, |j| j.rate = if j.rate == 0 { now_rate } else { (j.rate * 2 + now_rate) / 3 });
    }

    /// Job `id` doesn't download now: it has no speed.
    fn still(&mut self, id: JobId) {
        if let Some(entry) = self.entries.get_mut(&id) {
            entry.sample = None;
        }
        self.set(id, |j| j.rate = 0);
    }

    /// Job `id` waits for the VPN, paused; a task looks for the VPN every `vpn_poll`.
    fn wait_for_vpn(&mut self, id: JobId) {
        self.set(id, |j| {
            j.phase = JobPhase::Paused;
            j.waiting_vpn = true;
        });
        self.context.bus.publish(Event::DownloadPaused { job: id });
        if std::mem::replace(&mut self.vpn_watched, true) {
            return;
        }
        let (context, reports) = (self.context.clone(), self.reports_tx.clone());
        tokio::spawn(async move {
            loop {
                context.ports.clock.sleep(context.host.vpn_poll).await;
                if !context.without_vpn().await {
                    let _ = reports.send(Report::VpnBack);
                    return;
                }
            }
        });
    }

    /// The VPN is back: the jobs that waited for it, and only those, go on.
    fn vpn_back(&mut self) {
        self.vpn_watched = false;
        let waiting: Vec<JobId> = self
            .jobs
            .borrow()
            .values()
            .filter(|j| j.waiting_vpn && j.phase == JobPhase::Paused)
            .map(|j| j.id)
            .collect();
        for id in waiting {
            self.queue.push_back(id);
            self.set(id, |j| {
                j.phase = JobPhase::Queued;
                j.waiting_vpn = false;
            });
            self.context.bus.publish(Event::DownloadResumed { job: id });
        }
    }

    fn running(&self) -> usize {
        self.entries.values().filter(|e| e.stop.is_some()).count()
    }

    fn start_queued(&mut self) {
        while self.running() < self.max_running {
            let Some(id) = self.queue.pop_front() else { break };
            let Some(entry) = self.entries.get_mut(&id) else { continue };
            let (stop, stop_rx) = watch::channel(false);
            entry.stop = Some(stop);
            entry.after_stop = AfterStop::Nothing;
            let worker = Worker {
                context: self.context.clone(),
                id,
                plugin: entry.plugin.clone(),
                work: entry.work.clone(),
                reports: self.reports_tx.clone(),
                stop: stop_rx,
            };
            tokio::spawn(worker.run());
        }
    }

    async fn report(&mut self, report: Report) {
        match report {
            Report::Phase(id, phase) => {
                // A pause or cancel already set the phase the player sees.
                if self.entries.get(&id).is_some_and(|e| e.after_stop == AfterStop::Nothing) {
                    self.set(id, |j| j.phase = phase);
                }
                if phase != JobPhase::Downloading {
                    self.still(id);
                }
            }
            Report::Total(id, total) => self.set(id, |j| j.total = Some(total)),
            Report::Progress(id, received) => {
                self.set(id, |j| j.received = received);
                self.sample(id, received);
                let total = self.jobs.borrow().get(&id).and_then(|j| j.total);
                self.context.bus.publish(Event::DownloadProgress { job: id, received, total });
            }
            Report::Ended(id, result) => {
                self.still(id);
                self.ended(id, result).await;
            }
            Report::VpnBack => self.vpn_back(),
        }
    }

    async fn ended(&mut self, id: JobId, result: Result<Done, Stopped>) {
        let Some(entry) = self.entries.get_mut(&id) else { return };
        entry.stop = None;
        let after = std::mem::replace(&mut entry.after_stop, AfterStop::Nothing);
        let bus = self.context.bus.clone();
        match result {
            Ok(files) => {
                self.set(id, |j| j.phase = JobPhase::Done);
                bus.publish(Event::DownloadFinished { job: id });
                self.close(id, Ok(files));
            }
            Err(Stopped::Error(error)) => {
                let message = error.to_string();
                let plugin = &self.entries[&id].plugin;
                tracing::warn!(plugin_id = %plugin, job = %id, error = %message, "download failed");
                self.set(id, |j| {
                    j.phase = JobPhase::Failed;
                    j.error = Some(message.clone());
                });
                bus.publish(Event::DownloadFailed { job: id, error: message });
                self.close(id, Err(error));
            }
            // The parts stay for when the VPN is back. A pause or a cancel asked meanwhile wins.
            Err(Stopped::Vpn) => match after {
                AfterStop::Cancel => {
                    self.delete_parts(id).await;
                    self.finish_cancel(id);
                }
                AfterStop::Pause => self.paused(id),
                AfterStop::Nothing => self.wait_for_vpn(id),
            },
            Err(Stopped::Asked) => match after {
                AfterStop::Cancel => {
                    self.delete_parts(id).await;
                    self.finish_cancel(id);
                }
                // The part files stay for a resume.
                AfterStop::Pause => self.paused(id),
                // Only the manager stopping asks without a reason, and then nothing runs on.
                AfterStop::Nothing => {}
            },
        }
    }

    fn paused(&self, id: JobId) {
        self.set(id, |j| j.phase = JobPhase::Paused);
        self.context.bus.publish(Event::DownloadPaused { job: id });
    }

    fn finish_cancel(&mut self, id: JobId) {
        self.set(id, |j| j.phase = JobPhase::Cancelled);
        self.context.bus.publish(Event::DownloadCancelled { job: id });
        self.close(id, Err(CoreError::Cancelled(id)));
    }

    /// Ends a job for good: forgets its record and tells whoever waits for it.
    fn close(&mut self, id: JobId, outcome: CoreResult<Done>) {
        let Some(mut entry) = self.entries.remove(&id) else { return };
        if let Some(path) = entry.saved_at.take() {
            let path: Vec<&str> = path.iter().map(String::as_str).collect();
            if let Err(e) = self.context.config.remove(&path) {
                tracing::warn!(error = %e, "could not save download state");
            }
        }
        match entry.reply.take() {
            Some(Reply::Plan(reply)) => {
                let _ = reply.send(outcome.map(|done| match done {
                    Done::Plan(files) => files,
                    Done::File(_) => Vec::new(),
                }));
            }
            Some(Reply::File(reply)) => {
                let _ = reply.send(outcome.map(|done| match done {
                    Done::File(size) => size,
                    Done::Plan(files) => files.iter().map(|f| f.size).sum(),
                }));
            }
            None => {}
        }
    }

    async fn delete_parts(&self, id: JobId) {
        let Some(entry) = self.entries.get(&id) else { return };
        match &entry.work {
            Work::Plan(plan) => {
                let storage = DirStorage::new(self.context.host.plugin_dir(&entry.plugin));
                for artifact in &plan.artifacts {
                    if let Ok(dest) = storage.resolve(&artifact.dest) {
                        let _ = tokio::fs::remove_file(part_path(&dest)).await;
                    }
                }
            }
            Work::File { dest, written, .. } => {
                if let Some(written) = written {
                    written.set(0);
                }
                let _ = tokio::fs::remove_file(part_path(dest)).await;
            }
        }
    }
}

/// One file to fetch: its address, its size when known, and how it is checked.
struct Target {
    url: String,
    /// The file comes from its plugin, a piece at a time, in place of `url`.
    pieces: Option<Pieces>,
    size: Option<u64>,
    check: Check,
    /// What an error calls the file.
    name: String,
}

/// How a fetched file is checked before it takes its place.
enum Check {
    /// A plugin's file: its SHA-256, and its signature when it has one.
    Sha256 { sha256: String, signature: Option<launcher_api::Signature> },
    /// A file with no SHA-256: its size, when the plugin or the server gave it.
    Size,
}

impl Target {
    fn of(artifact: &Artifact) -> Self {
        Self {
            url: artifact.url.clone(),
            pieces: None,
            size: artifact.size,
            check: Check::Sha256 { sha256: artifact.sha256.clone(), signature: artifact.signature.clone() },
            name: artifact.dest.to_string(),
        }
    }
}

/// Runs one job's files in order and reports back.
struct Worker {
    context: Arc<DownloadContext>,
    id: JobId,
    plugin: PluginId,
    work: Work,
    reports: mpsc::UnboundedSender<Report>,
    stop: watch::Receiver<bool>,
}

impl Worker {
    async fn run(mut self) {
        let result = self.run_job().await;
        let _ = self.reports.send(Report::Ended(self.id, result));
    }

    fn report(&self, report: Report) {
        let _ = self.reports.send(report);
    }

    async fn run_job(&mut self) -> Result<Done, Stopped> {
        match self.work.clone() {
            Work::Plan(plan) => self.run_plan(&plan.artifacts).await.map(Done::Plan),
            Work::File { dest, locate, .. } => self.run_file(&dest, &locate).await.map(Done::File),
        }
    }

    /// Finds the file, then fetches it to `dest` and checks its size.
    async fn run_file(&mut self, dest: &Path, locate: &Locate) -> Result<u64, Stopped> {
        if self.context.without_vpn().await {
            return Err(Stopped::Vpn);
        }
        let located = locate().await.map_err(Stopped::Error)?;
        let permissions = self.context.permissions(&self.plugin).map_err(Stopped::Error)?;
        if located.pieces.is_none() {
            check_url(&self.plugin, permissions, &located.url)
                .map_err(|e| Stopped::Error(CoreError::Download(e.to_string())))?;
        }
        if let Some(size) = located.size {
            self.report(Report::Total(self.id, size));
        }
        let name = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut target =
            Target { url: located.url, pieces: located.pieces, size: located.size, check: Check::Size, name };
        self.fetch(&mut target, dest, 0).await
    }

    async fn run_plan(&mut self, artifacts: &[Artifact]) -> Result<Vec<DownloadedArtifact>, Stopped> {
        let failed = |e: String| Stopped::Error(CoreError::Download(e));
        let permissions = self.context.permissions(&self.plugin).map_err(Stopped::Error)?;
        // Check every address before fetching anything.
        for artifact in artifacts {
            check_url(&self.plugin, permissions, &artifact.url).map_err(|e| failed(e.to_string()))?;
        }
        let storage = DirStorage::new(self.context.host.plugin_dir(&self.plugin));
        let mut done_before = 0u64;
        let mut out = Vec::new();
        for artifact in artifacts {
            let dest = storage.resolve(&artifact.dest).map_err(|e| failed(e.to_string()))?;
            let sha256 = artifact.sha256.to_lowercase();
            let Some(unpack) = &artifact.unpack else {
                let size = self.fetch(&mut Target::of(artifact), &dest, done_before).await?;
                done_before += size;
                out.push(DownloadedArtifact { dest: artifact.dest.clone(), sha256, size, unpacked: None });
                continue;
            };
            let into = storage.resolve(&unpack.into).map_err(|e| failed(e.to_string()))?;
            // Already unpacked from this very file, with every file it keeps (the app stopped
            // after the unpack).
            let size = match unpacked_from(&into, &sha256, unpack).await {
                Some(size) => size,
                None => {
                    let size = self.fetch(&mut Target::of(artifact), &dest, done_before).await?;
                    self.report(Report::Phase(self.id, JobPhase::Unpacking));
                    let root = storage.root().to_path_buf();
                    let permissions = self.context.permissions(&self.plugin).map_err(Stopped::Error)?.clone();
                    let may_run = move |path: &Path| {
                        let rel = path.strip_prefix(&root).ok().map(|p| p.to_string_lossy().replace('\\', "/"));
                        rel.and_then(|r| launcher_api::RelPath::new(r).ok())
                            .is_some_and(|r| permissions.allows_program(&launcher_api::Location::Data(r)))
                    };
                    crate::unpack::unpack(
                        &self.context.ports,
                        self.context.host.platform,
                        &may_run,
                        unpack.format,
                        &unpack.only,
                        &dest,
                        &into,
                    )
                    .await
                    .map_err(Stopped::Error)?;
                    tokio::fs::write(into.join(UNPACKED_MARK), format!("{sha256} {size}")).await.map_err(io)?;
                    let _ = tokio::fs::remove_file(&dest).await;
                    size
                }
            };
            done_before += size;
            out.push(DownloadedArtifact {
                dest: artifact.dest.clone(),
                sha256,
                size,
                unpacked: Some(unpack.into.clone()),
            });
        }
        Ok(out)
    }

    /// Fetches one file to `dest` and returns its size. A `dest` that is already there and
    /// passes the checks is kept. A target with no size takes the size the server sends.
    async fn fetch(&mut self, target: &mut Target, dest: &Path, done_before: u64) -> Result<u64, Stopped> {
        let written = self.written();
        if let Ok(meta) = tokio::fs::metadata(dest).await
            && meta.is_file()
        {
            self.report(Report::Phase(self.id, JobPhase::Verifying));
            if verify(dest, target).await.is_ok() {
                if let Some(written) = &written {
                    written.set(meta.len());
                    written.finish();
                }
                return Ok(meta.len());
            }
            let _ = tokio::fs::remove_file(dest).await;
        }
        let part = part_path(dest);
        if let Some(parent) = part.parent() {
            tokio::fs::create_dir_all(parent).await.map_err(io)?;
        }
        let offset = tokio::fs::metadata(&part).await.map(|m| m.len()).unwrap_or(0);
        self.report(Report::Phase(self.id, JobPhase::Downloading));
        // A part that already has every byte (the app stopped before the check) needs no
        // request: servers refuse a range that starts at the end of the file.
        let complete = target.size.is_some_and(|size| offset >= size);
        let received = if complete {
            if let Some(written) = &written {
                written.set(offset);
            }
            offset
        } else {
            let (received, total) = self.receive(target, &part, offset, done_before).await?;
            target.size = target.size.or(total);
            received
        };

        self.report(Report::Phase(self.id, JobPhase::Verifying));
        if let Err(e) = verify(&part, target).await {
            if let Some(written) = &written {
                written.set(0);
            }
            let _ = tokio::fs::remove_file(&part).await;
            return Err(Stopped::Error(e));
        }
        tokio::fs::rename(&part, dest).await.map_err(io)?;
        if let Some(written) = &written {
            written.finish();
        }
        Ok(received)
    }

    /// How far a file job wrote its file, when a reader follows it.
    fn written(&self) -> Option<Arc<Written>> {
        match &self.work {
            Work::File { written, .. } => written.clone(),
            Work::Plan(_) => None,
        }
    }

    /// Opens `url` at `offset`, following redirects that stay in the allowlist.
    async fn open(&self, url: &str, offset: u64) -> PluginResult<crate::Body> {
        let permissions = self.context.permissions(&self.plugin).map_err(|e| PluginError::Other(e.to_string()))?;
        let mut url = url.to_owned();
        for _ in 0..=crate::facades::MAX_REDIRECTS {
            match self.context.ports.http.open(&url, offset).await? {
                crate::Opened::Body(body) => return Ok(body),
                crate::Opened::Redirect(location) => {
                    url = crate::facades::next_hop(&self.plugin, permissions, &url, &location)?;
                }
            }
        }
        Err(PluginError::Network(format!("more than {} redirects", crate::facades::MAX_REDIRECTS)))
    }

    /// Downloads the rest of `target` into `part`, from `offset`. Returns the part's size, and
    /// the whole file's size when the server sent it. Stops between chunks when the manager
    /// asks, with every byte so far written.
    async fn receive(
        &mut self,
        target: &Target,
        part: &Path,
        mut offset: u64,
        done_before: u64,
    ) -> Result<(u64, Option<u64>), Stopped> {
        let written = self.written();
        let body = match &target.pieces {
            Some(pieces) => {
                // Pieces start at whole multiples: a part cut in a piece goes back to its start.
                offset -= offset % launcher_api::VIDEO_PIECE;
                if let Some(written) = &written {
                    written.set(written.bytes().min(offset));
                }
                if offset > 0 {
                    let file = tokio::fs::OpenOptions::new().write(true).open(part).await.map_err(io)?;
                    file.set_len(offset).await.map_err(io)?;
                }
                piece_body(pieces.clone(), offset, target.size)
            }
            None => {
                self.open(&target.url, offset).await.map_err(|e| Stopped::Error(CoreError::Download(e.to_string())))?
            }
        };
        let mut file = if body.resumed && offset > 0 {
            tokio::fs::OpenOptions::new().append(true).open(part).await.map_err(io)?
        } else {
            offset = 0;
            if let Some(written) = &written {
                written.set(0);
            }
            tokio::fs::File::create(part).await.map_err(io)?
        };
        if let Some(written) = &written {
            written.set(offset);
        }
        let whole = body.total;
        if let Some(total) = body.total
            && target.size.is_none()
        {
            self.report(Report::Total(self.id, done_before + total));
        }

        let mut received = offset;
        let mut chunks = body.chunks;
        // A file job stops when the VPN drops, with "Download only through a VPN" on: the
        // kill switch, checked every `vpn_poll`.
        let file_job = matches!(self.work, Work::File { .. });
        let context = self.context.clone();
        let vpn_lost = async move {
            if !file_job {
                return std::future::pending().await;
            }
            loop {
                context.ports.clock.sleep(context.host.vpn_poll).await;
                if context.without_vpn().await {
                    return;
                }
            }
        };
        tokio::pin!(vpn_lost);
        loop {
            let stop = &mut self.stop;
            let chunk = tokio::select! {
                biased;
                () = async { let _ = stop.wait_for(|stop| *stop).await; } => {
                    file.flush().await.map_err(io)?;
                    return Err(Stopped::Asked);
                }
                () = &mut vpn_lost => {
                    file.flush().await.map_err(io)?;
                    return Err(Stopped::Vpn);
                }
                chunk = chunks.next() => chunk,
            };
            let Some(chunk) = chunk else { break };
            let chunk = chunk.map_err(|e| Stopped::Error(CoreError::Download(e.to_string())))?;
            file.write_all(&chunk).await.map_err(io)?;
            received += chunk.len() as u64;
            if let Some(written) = &written {
                // A tokio file writes on another thread: the bytes are in only after a flush.
                file.flush().await.map_err(io)?;
                written.set(received);
            }
            self.report(Report::Progress(self.id, done_before + received));
        }
        file.flush().await.map_err(io)?;
        Ok((received, whole))
    }
}

/// A file its plugin hands out a piece at a time, from `offset`, as a body: each piece is a
/// chunk, until an empty or a short one.
fn piece_body(pieces: Pieces, offset: u64, total: Option<u64>) -> crate::Body {
    let chunks = futures::stream::unfold(Some(offset), move |at| {
        let pieces = pieces.clone();
        async move {
            let at = at?;
            match pieces(at).await {
                Ok(piece) if piece.is_empty() => None,
                Ok(piece) => {
                    // Only a whole piece has one after it.
                    let next =
                        (piece.len() as u64 == launcher_api::VIDEO_PIECE).then(|| at + launcher_api::VIDEO_PIECE);
                    Some((Ok(piece), next))
                }
                Err(e) => Some((Err(e), None)),
            }
        }
    });
    crate::Body { resumed: true, total, chunks: chunks.boxed() }
}

/// Written into an unpacked folder: the archive's SHA-256 and size.
const UNPACKED_MARK: &str = ".unpacked";

/// The archive's size, when `into` holds an unpack of the archive with this SHA-256. A 7z that
/// unpacks some of its paths ([`launcher_api::Unpack::only`]) keeps each of them: when one is
/// missing, a path added to the list after the unpack, it unpacks again. An AppImage's unpack
/// uses up the paths it keeps, so its mark is enough.
async fn unpacked_from(into: &Path, sha256: &str, unpack: &launcher_api::Unpack) -> Option<u64> {
    let mark = tokio::fs::read_to_string(into.join(UNPACKED_MARK)).await.ok()?;
    let (sha, size) = mark.trim().split_once(' ')?;
    if sha != sha256 {
        return None;
    }
    if unpack.format == launcher_api::ArchiveFormat::SevenZip {
        for path in &unpack.only {
            if !tokio::fs::try_exists(into.join(path)).await.unwrap_or(false) {
                return None;
            }
        }
    }
    size.parse().ok()
}

fn part_path(dest: &Path) -> PathBuf {
    let mut name = dest.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    name.push(".part");
    dest.with_file_name(name)
}

fn io(e: std::io::Error) -> Stopped {
    Stopped::Error(CoreError::Io(e.to_string()))
}

fn io_error(e: std::io::Error) -> CoreError {
    CoreError::Io(e.to_string())
}

async fn verify(path: &Path, target: &Target) -> CoreResult<()> {
    let (sha256, signature) = match &target.check {
        Check::Sha256 { sha256, signature } => (sha256, signature),
        Check::Size => {
            let Some(size) = target.size else { return Ok(()) };
            let len = tokio::fs::metadata(path).await.map_err(io_error)?.len();
            if len != size {
                return Err(CoreError::Download(format!(
                    "the size of {} is {len} bytes, not the {size} bytes expected",
                    target.name
                )));
            }
            return Ok(());
        }
    };
    let mut file = tokio::fs::File::open(path).await.map_err(io_error)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buffer).await.map_err(io_error)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    let actual = hex::encode(hasher.finalize());
    if !actual.eq_ignore_ascii_case(sha256) {
        return Err(CoreError::Download(format!(
            "checksum mismatch for {}: expected {sha256}, got {actual}",
            target.name
        )));
    }
    if let Some(signature) = signature {
        match signature.algorithm {
            SignatureAlgorithm::Ed25519 => {
                let bytes = tokio::fs::read(path).await.map_err(io_error)?;
                verify_ed25519(&bytes, &signature.public_key, &signature.signature)
                    .map_err(|e| CoreError::Download(format!("bad signature for {}: {e}", target.name)))?;
            }
        }
    }
    Ok(())
}

fn verify_ed25519(message: &[u8], public_key_hex: &str, signature_hex: &str) -> Result<(), String> {
    let key: [u8; 32] = hex::decode(public_key_hex)
        .map_err(|e| e.to_string())?
        .try_into()
        .map_err(|_| "the public key must be 32 bytes".to_owned())?;
    let key = ed25519_dalek::VerifyingKey::from_bytes(&key).map_err(|e| e.to_string())?;
    let signature = hex::decode(signature_hex).map_err(|e| e.to_string())?;
    let signature = ed25519_dalek::Signature::from_slice(&signature).map_err(|e| e.to_string())?;
    key.verify_strict(message, &signature).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signature_from_another_key_or_message_fails() {
        // RFC 8032, section 7.1, test 1: empty message.
        let key = "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a";
        let sig = "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b";
        assert!(verify_ed25519(b"", key, sig).is_ok());
        assert!(verify_ed25519(b"x", key, sig).is_err());
        assert!(verify_ed25519(b"", &"00".repeat(32), sig).is_err());
    }
}
