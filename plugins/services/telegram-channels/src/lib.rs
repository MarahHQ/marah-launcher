//! Telegram Channels: the videos of public Telegram channels, for Media mode's Media Catalog.
//!
//! The player sets the channels (`channels`, a list of names). For each, the plugin reads the
//! channel's public preview, `https://t.me/s/<channel>`, page by page back to its first post,
//! and keeps every post with a video. With **Follow links** on, a post's links to a public
//! post of another channel (`https://t.me/<other>/<post>`) are read too, one level deep: the
//! video of a linked post is listed under the channel whose post links to it. No sign-in, no
//! private channel.
//!
//! What it read is kept in the plugin's folder, one file per channel, `channels/<name>.json`:
//! the core's ask never waits for the network. The plugin's task reads each channel when it
//! has no copy, when its copy is over [`FRESH`] old, or [`RETRY`] after a read that failed. A
//! read takes at most [`PAGES`] pages and [`FOLLOWS`] linked posts, so a large channel fills in
//! over a few reads; once its start is reached, a read takes only the new posts. The linked
//! posts a read didn't get to are kept, and the next reads take them. When a copy
//! changes, the plugin publishes [`VIDEOS_CHANGED`].
//!
//! The Media Catalog's **Refresh** ([`REFRESH`], in the `media.action` slot) reads every
//! channel now, as if each were due. Its badge says how far a pass of reads got, the wait
//! Telegram asked for, or when a channel was last read. The plugin publishes [`SLOTS_CHANGED`]
//! when that changes.
//!
//! A video's file address on Telegram's file hosts works for a while only, so the copy keeps
//! the post, and [`Videos::file`] reads the post's page again for each download.
//!
//! The player can also sign in to a Telegram account ([`sign_in`]), with an app of their own
//! from my.telegram.org: its App ID and App hash are settings.

pub mod account;
mod mtproto;
pub mod page;
pub mod posters;
pub mod sign_in;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use launcher_api::schemars::{self, JsonSchema};
use launcher_api::serde::{Deserialize, Serialize};
use launcher_api::serde_json::{self, Value};
use launcher_api::{
    ActionStyle, CodePlugin, ConfigScope, Configurator, HttpRequest, Order, Plugin, PluginContext, PluginError,
    PluginFactory, PluginManifest, PluginResult, Provided, RelPath, SLOTS_CHANGED, SlotContent, SlotId, SlotItem,
    SlotRequest, Slots, Tone, VIDEOS_CHANGED, Video, VideoFile, VideoSource, Videos, async_trait, inventory,
};
use tokio::sync::Notify;

use crate::account::Telegram;

const MANIFEST: &str = include_str!("../plugin.toml");

/// The Media Catalog's **Refresh**: every channel is read now.
pub const REFRESH: &str = "refresh";

/// What a private channel needs: Telegram shows one to its members only, through their account.
const PRIVATE_SIGNED_OUT: &str = "sign in to Telegram to read a private channel: Telegram shows it to its members only";
/// How long a channel's copy is used before it is read again, in seconds.
pub const FRESH: u64 = 3600;
/// How long a read that failed waits before it tries again, in seconds.
pub const RETRY: u64 = 5 * 60;
/// The most preview pages one read of a channel takes: about 20 posts each.
pub const PAGES: usize = 25;
/// The most linked posts one read of a channel takes.
pub const FOLLOWS: usize = 30;
/// The most linked channels read: the channels the player's channels link to, each with a
/// chip of its own.
pub const LINKED: usize = 50;
/// The format of a channel's copy: 1 keeps the linked posts not read yet; 2 has films sent as
/// files, and each video's size and picture size; 3 says which videos read through the account
/// have a thumbnail; 4 has each video's poster, a photo posted with it; 5 has the channels its
/// posts link to, hidden links too.
const KEPT_FORMAT: u8 = 5;
/// The reads a linked post that fails gets before it is left out.
pub const LINK_TRIES: u8 = 3;
/// How long a read waits after one that stopped before the channel's start, in seconds: a
/// large channel fills in a few reads apart, not in one burst of requests.
pub const GO_ON: u64 = 30;
/// The posts one page takes through the player's account: Telegram's most for one ask.
pub const ACCOUNT_PAGE: usize = 100;
/// The longest title a video gets from its post's first line, in characters.
const TITLE: usize = 90;

/// The plugin's settings.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(crate = "launcher_api::serde")]
#[schemars(crate = "launcher_api::schemars", extend("x-order" = ["channels", "follow_links", "app_id", "app_hash"]))]
pub struct Settings {
    /// The public channels to list videos from: a name such as `@name`, or a link such as
    /// `t.me/name`. A name of your own after it, as in `@name My name`, is what the launcher calls it.
    #[serde(default)]
    #[schemars(title = "Channels")]
    pub channels: Vec<String>,
    /// Also list the videos of the public channels and posts that a channel's posts link to:
    /// each linked channel with videos shows as a chip of its own.
    #[serde(default = "on")]
    #[schemars(title = "Follow links")]
    pub follow_links: bool,
    /// Your app's App ID, from my.telegram.org, under API development tools. Free: it lets
    /// the launcher sign in to your Telegram account.
    #[serde(default)]
    #[schemars(title = "App ID")]
    pub app_id: Option<i32>,
    /// Your app's App hash, from the same page. Keep it secret: it shows as dots.
    #[serde(default)]
    #[schemars(title = "App hash", extend("writeOnly" = true))]
    pub app_hash: String,
}

fn on() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self { channels: Vec::new(), follow_links: true, app_id: None, app_hash: String::new() }
    }
}

impl Settings {
    /// The channels, by name, each once, in the player's order. One that doesn't read is left
    /// out: the settings check refuses it, so it is only in a file edited by hand.
    pub fn names(&self) -> Vec<String> {
        self.named().into_iter().map(|(name, _)| name).collect()
    }

    /// [`Settings::names`], each with the name the player gave it, if any.
    pub fn named(&self) -> Vec<(String, Option<String>)> {
        let mut seen = BTreeSet::new();
        self.channels
            .iter()
            .filter_map(|c| page::channel_entry(c).ok())
            .filter(|(n, _)| seen.insert(n.clone()))
            .collect()
    }
}

/// A channel's copy, as kept in `channels/<name>.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(crate = "launcher_api::serde", default)]
struct Kept {
    /// [`KEPT_FORMAT`] when written; 0 for a copy from before it.
    format: u8,
    title: String,
    picture: Option<String>,
    /// The channel's own videos, by post number.
    videos: BTreeMap<u64, Video>,
    /// The poster of a video read through the account, by the video's post number: the number
    /// of the photo's post ([`posters`]).
    posters: BTreeMap<u64, u64>,
    /// The linked posts read, by `<channel>/<post>`, with the video each had, if any: none is
    /// read twice.
    followed: BTreeMap<String, Option<Video>>,
    /// The linked posts noted and not read yet, by `<channel>/<post>`, with the reads that
    /// failed on each.
    links: BTreeMap<String, u8>,
    /// The other public channels its posts link to or name, by name: with Follow links, each is
    /// read too, as a source of its own.
    linked: BTreeSet<String>,
    /// The newest post read.
    newest: u64,
    /// The oldest post read, while the channel's start isn't reached: the next read goes on
    /// from there.
    resume: Option<u64>,
    /// The channel's start is reached: a read takes only the new posts.
    complete: bool,
    /// When the last read ended, in seconds since 1970.
    read: Option<u64>,
    problem: Option<String>,
}

impl Kept {
    fn source(&self, name: &str) -> VideoSource {
        let own = self.videos.iter().map(|(number, video)| match self.posters.contains_key(number) {
            // The account hands out the poster in place of the frame.
            true => Video { serves_thumbnail: true, poster: true, ..video.clone() },
            false => video.clone(),
        });
        let mut videos: Vec<Video> = own.chain(self.followed.values().flatten().cloned()).collect();
        videos.sort_by(|a, b| b.posted.cmp(&a.posted).then_with(|| b.id.cmp(&a.id)));
        VideoSource {
            id: name.to_owned(),
            title: self.title.clone(),
            picture: self.picture.clone(),
            videos,
            updated: self.read,
            problem: self.problem.clone(),
        }
    }
}

/// The Telegram Channels plugin.
pub struct TelegramChannels {
    telegram: Arc<dyn Telegram>,
    /// The reading task and the account's task.
    tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
}

impl Default for TelegramChannels {
    fn default() -> Self {
        Self::with_telegram(Arc::new(mtproto::Mtproto))
    }
}

impl TelegramChannels {
    /// The plugin, with `telegram` for the account's connections: for the tests, a fake.
    pub fn with_telegram(telegram: Arc<dyn Telegram>) -> Self {
        Self { telegram, tasks: Mutex::new(Vec::new()) }
    }

    fn stop_tasks(&self) {
        for task in self.tasks.lock().unwrap_or_else(|p| p.into_inner()).drain(..) {
            task.abort();
        }
    }
}

#[async_trait]
impl Plugin for TelegramChannels {
    fn manifest(&self) -> PluginManifest {
        PluginManifest::from_toml(MANIFEST).expect("the bundled manifest is valid")
    }

    async fn shutdown(&self) -> PluginResult<()> {
        self.stop_tasks();
        Ok(())
    }
}

#[async_trait]
impl CodePlugin for TelegramChannels {
    async fn init(&self, ctx: PluginContext) -> PluginResult<Provided> {
        let wake = Arc::new(Notify::new());
        let account_wake = Arc::new(Notify::new());
        let channels = Arc::new(Channels {
            ctx,
            wake: wake.clone(),
            tried: Mutex::new(BTreeMap::new()),
            paused: Mutex::new(0),
            forced: Mutex::new(BTreeSet::new()),
            pass: Mutex::new(None),
            account: Mutex::new(sign_in::AccountState::new(self.telegram.clone())),
            account_wake: account_wake.clone(),
            restored: tokio::sync::watch::Sender::new(false),
        });
        self.stop_tasks();
        let tasks = [
            tokio::spawn(read_task(Arc::downgrade(&channels), wake)),
            tokio::spawn(sign_in::account_task(Arc::downgrade(&channels), account_wake)),
        ];
        self.tasks.lock().unwrap_or_else(|p| p.into_inner()).extend(tasks);
        Ok(Provided {
            videos: Some(channels.clone()),
            configurator: Some(channels.clone()),
            slots: Some(channels),
            ..Provided::default()
        })
    }
}

inventory::submit! { PluginFactory::code(|| Box::new(TelegramChannels::default())) }

/// Reads the channels that are due, one at a time, each time it is woken and when the next one
/// gets due. It ends when the plugin shuts down.
async fn read_task(channels: Weak<Channels>, wake: Arc<Notify>) {
    let mut wait: Option<Duration> = None;
    loop {
        match wait {
            Some(wait) => {
                let _ = tokio::time::timeout(wait, wake.notified()).await;
            }
            None => wake.notified().await,
        }
        let Some(channels) = channels.upgrade() else { return };
        wait = channels.read_due().await;
    }
}

struct Channels {
    ctx: PluginContext,
    wake: Arc<Notify>,
    /// When each channel's last read failed, in seconds since 1970, for this run.
    tried: Mutex<BTreeMap<String, u64>>,
    /// Until when Telegram asked for no more reads (FLOOD_WAIT), in seconds since 1970.
    paused: Mutex<u64>,
    /// The channels **Refresh** asked to read now, by name. Each leaves when its read is tried,
    /// so a channel whose read fails waits as before.
    forced: Mutex<BTreeSet<String>>,
    /// The pass of reads under way: how many channels it read so far, of how many.
    pass: Mutex<Option<(usize, usize)>>,
    /// The player's Telegram account, and the sign-in in progress.
    account: Mutex<sign_in::AccountState>,
    /// Wakes the account's task: a QR code to show.
    account_wake: Arc<Notify>,
    /// Turns true once the account's task has read the kept session.
    restored: tokio::sync::watch::Sender<bool>,
}

impl Channels {
    async fn settings(&self) -> Settings {
        let stored = self.ctx.config().get(&ConfigScope::Emulator).await.unwrap_or(Value::Null);
        serde_json::from_value(stored).unwrap_or_default()
    }

    fn now(&self) -> u64 {
        self.ctx.calendar().unix_secs()
    }

    fn path(name: &str) -> PluginResult<RelPath> {
        Ok(RelPath::new(format!("channels/{name}.json"))?)
    }

    async fn kept(&self, name: &str) -> Kept {
        let Ok(path) = Self::path(name) else { return Kept::default() };
        let mut kept: Kept = match self.ctx.storage().read(&path).await {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
            Err(_) => return Kept { format: KEPT_FORMAT, ..Kept::default() },
        };
        // An older copy misses what the format added: the linked posts past [`FOLLOWS`] (1),
        // the films sent as files and the sizes (2), the account's thumbnails (3), and the
        // posters (4). The
        // channel is read again from its newest post. Its videos stay.
        if kept.format < KEPT_FORMAT {
            kept.format = KEPT_FORMAT;
            kept.read = None;
            kept.complete = false;
            kept.resume = None;
            kept.newest = 0;
            // The linked videos are read again too: a read takes only the links not read yet.
            let again: Vec<String> =
                kept.followed.iter().filter(|(_, v)| v.is_some()).map(|(k, _)| k.clone()).collect();
            for key in again {
                kept.links.entry(key).or_insert(0);
            }
        }
        kept
    }

    async fn keep(&self, name: &str, kept: &Kept) -> PluginResult<()> {
        self.ctx.storage().write(&Self::path(name)?, &serde_json::to_vec(kept)?).await
    }

    /// When `kept` is due for a read, in seconds from now: 0 when it is due now.
    /// A linked channel (`linked`) whose read failed waits [`FRESH`]: a link may name a channel
    /// that is gone, or one only a signed-in account can read.
    fn due_in(&self, name: &str, kept: &Kept, linked: bool) -> u64 {
        if self.forced.lock().unwrap_or_else(|p| p.into_inner()).contains(name) {
            return 0;
        }
        let now = self.now();
        let failed = self.tried.lock().unwrap_or_else(|p| p.into_inner()).get(name).copied();
        if let Some(failed) = failed {
            return (failed + if linked { FRESH } else { RETRY }).saturating_sub(now);
        }
        match kept.read {
            None => 0,
            // A channel whose start isn't reached yet goes on soon.
            Some(read) if !kept.complete || !kept.links.is_empty() => (read + GO_ON).saturating_sub(now),
            Some(read) => (read + FRESH).saturating_sub(now),
        }
    }

    /// Reads each channel that is due, and returns the wait until the next one is. While it
    /// reads, the Media Catalog's badge says how far it got ([`Channels::pass`]).
    async fn read_due(&self) -> Option<Duration> {
        let paused = *self.paused.lock().unwrap_or_else(|p| p.into_inner());
        if paused > self.now() {
            return Some(Duration::from_secs(paused - self.now()));
        }
        let settings = self.settings().await;
        let names = settings.names();
        let linked = self.linked(&settings).await;
        let all = names.into_iter().map(|n| (n, false)).chain(linked.into_iter().map(|n| (n, true)));
        let mut next: Option<u64> = None;
        let mut due = Vec::new();
        for (name, is_linked) in all {
            let kept = self.kept(&name).await;
            match self.due_in(&name, &kept, is_linked) {
                0 => due.push((name, is_linked, kept)),
                wait => next = Some(next.map_or(wait, |n| n.min(wait))),
            }
        }
        if due.is_empty() {
            return next.map(Duration::from_secs);
        }
        self.set_pass(Some((0, due.len())));
        let wait = self.read_each(due, &settings, next).await;
        self.set_pass(None);
        wait
    }

    /// Reads each channel of `due`, a name with whether it is a linked channel and its copy,
    /// and returns the wait until the next one is due: `next`, or sooner.
    async fn read_each(
        &self,
        due: Vec<(String, bool, Kept)>,
        settings: &Settings,
        mut next: Option<u64>,
    ) -> Option<Duration> {
        let total = due.len();
        for (done, (name, is_linked, mut kept)) in due.into_iter().enumerate() {
            self.forced.lock().unwrap_or_else(|p| p.into_inner()).remove(&name);
            let before = kept.clone();
            // A linked channel's own links are not followed: one step from the player's
            // channels, not all of Telegram.
            match self.read(&name, &mut kept, settings.follow_links && !is_linked).await {
                Ok(()) => {
                    self.tried.lock().unwrap_or_else(|p| p.into_inner()).remove(&name);
                    kept.problem = None;
                    kept.read = Some(self.now());
                }
                // Telegram asks for no more reads for a while: they all wait, and go on
                // from where this one stopped. It is no problem of the channel's.
                Err(problem) if flood_wait(&problem).is_some() => {
                    let wait = flood_wait(&problem).unwrap_or(RETRY);
                    self.ctx.log().info(&format!("Telegram asks to wait {wait} s before the next read"));
                    *self.paused.lock().unwrap_or_else(|p| p.into_inner()) = self.now() + wait;
                    if let Err(e) = self.keep(&name, &kept).await {
                        self.ctx.log().warn(&format!("could not keep the channel {name}: {e}"));
                    }
                    if kept != before {
                        self.changed();
                    }
                    return Some(Duration::from_secs(wait.max(1)));
                }
                Err(problem) => {
                    self.ctx.log().warn(&format!("could not read the channel {name}: {problem}"));
                    self.tried.lock().unwrap_or_else(|p| p.into_inner()).insert(name.clone(), self.now());
                    kept.problem = Some(problem);
                }
            }
            if let Err(e) = self.keep(&name, &kept).await {
                self.ctx.log().warn(&format!("could not keep the channel {name}: {e}"));
            }
            if kept != before {
                self.changed();
            }
            let due = self.due_in(&name, &kept, is_linked).max(1);
            next = Some(next.map_or(due, |n| n.min(due)));
            self.set_pass(Some((done + 1, total)));
        }
        next.map(Duration::from_secs)
    }

    /// Keeps how far the pass of reads got, and tells the core when that changed: the Media
    /// Catalog's badge says it.
    fn set_pass(&self, pass: Option<(usize, usize)>) {
        let old = std::mem::replace(&mut *self.pass.lock().unwrap_or_else(|p| p.into_inner()), pass);
        if old != pass {
            self.slots_changed();
        }
    }

    /// **Refresh** on the Media Catalog: every channel, the player's and the linked ones, is
    /// read now, a failed one too. A wait Telegram asked for (FLOOD_WAIT) still holds: the
    /// reads start when it ends.
    async fn refresh(&self) {
        let settings = self.settings().await;
        let mut names = settings.names();
        names.extend(self.linked(&settings).await);
        self.forced.lock().unwrap_or_else(|p| p.into_inner()).extend(names);
        self.wake.notify_one();
    }

    /// The Media Catalog's **Refresh** button, and a badge that says what the reads do: how far
    /// a pass of reads got, else the wait Telegram asked for, else when a channel of the
    /// player's was last read. None with no channel set.
    async fn media_items(&self) -> Vec<SlotItem> {
        let names = self.settings().await.names();
        if names.is_empty() {
            return Vec::new();
        }
        let paused = *self.paused.lock().unwrap_or_else(|p| p.into_inner());
        let pass = *self.pass.lock().unwrap_or_else(|p| p.into_inner());
        let (label, tone) = if let Some((done, total)) = pass {
            (format!("Reading channel {} of {total}…", (done + 1).min(total)), Tone::Info)
        } else if paused > self.now() {
            (format!("Telegram asked to wait until {}", time_words(paused)), Tone::Warning)
        } else {
            let mut newest = None;
            for name in &names {
                newest = newest.max(self.kept(name).await.read);
            }
            match newest {
                Some(read) => (format!("Updated {}", time_words(read)), Tone::Neutral),
                None => ("Not read yet".to_owned(), Tone::Neutral),
            }
        };
        let button = SlotContent::Action {
            label: "Refresh".into(),
            action: REFRESH.into(),
            args: Value::Null,
            style: ActionStyle::Secondary,
            icon: None,
        };
        let badge = SlotContent::Badge { label, short: String::new(), tone, icon: None };
        vec![
            SlotItem { id: "media-refresh".into(), order: Order::default(), content: button },
            SlotItem { id: "media-refresh-state".into(), order: Order::default(), content: badge },
        ]
    }

    fn slots_changed(&self) {
        if let Err(e) = self.ctx.events().publish(SLOTS_CHANGED, Value::Null) {
            self.ctx.log().warn(&format!("could not tell the core the reads' state changed: {e}"));
        }
    }

    /// The channels the player's channels link to, by name, at most [`LINKED`], with Follow
    /// links on: not one of the player's own.
    async fn linked(&self, settings: &Settings) -> Vec<String> {
        if !settings.follow_links {
            return Vec::new();
        }
        let names = settings.names();
        let mut linked = BTreeSet::new();
        for name in &names {
            linked.extend(self.kept(name).await.linked);
        }
        linked.into_iter().filter(|n| !names.contains(n)).take(LINKED).collect()
    }

    fn changed(&self) {
        if let Err(e) = self.ctx.events().publish(VIDEOS_CHANGED, Value::Null) {
            self.ctx.log().warn(&format!("could not tell the core the videos changed: {e}"));
        }
    }

    /// The page of `name`'s posts older than the post `before` (`None`: the newest): through
    /// the player's account when signed in, else from the channel's public preview.
    async fn page(&self, name: &str, before: Option<u64>) -> Result<page::Page, String> {
        match self.account().await {
            Some(account) => account.posts(name, before, ACCOUNT_PAGE).await,
            None if page::is_private(name) => Err(PRIVATE_SIGNED_OUT.into()),
            None => Ok(page::parse(&self.get(&page::channel_url(name, before)).await?)),
        }
    }

    async fn get(&self, url: &str) -> Result<String, String> {
        let response = self.ctx.http().send(HttpRequest::get(url)).await.map_err(|e| e.to_string())?;
        if response.status != 200 {
            return Err(format!("HTTP {} from {url}", response.status));
        }
        Ok(String::from_utf8_lossy(&response.body).into_owned())
    }

    /// One read of `name`: its new posts, then older ones while its start isn't reached, then
    /// the posts they link to. What it read before a failure is kept.
    async fn read(&self, name: &str, kept: &mut Kept, follow: bool) -> Result<(), String> {
        let mut links = Vec::new();
        let mut before = None;
        let mut pages = 0;
        let newest_before = kept.newest;
        // Every post this read takes: a poster may be on the page before its video's.
        let mut seen: Vec<page::Post> = Vec::new();
        // The new posts, from the newest back to the ones read before.
        loop {
            let page = self.page(name, before).await?;
            pages += 1;
            if pages == 1 {
                if page.posts.is_empty() && page.title.is_empty() {
                    return Err("no such public channel, or it shows no posts on the web".into());
                }
                kept.title = page.title.clone();
                // A read through the account has no picture: the web's stays.
                if page.picture.is_some() {
                    kept.picture = page.picture.clone();
                }
            }
            let oldest = page.posts.iter().map(|p| p.number).min();
            self.take(name, &page.posts, kept, &mut links);
            seen.extend(page.posts.iter().cloned());
            let caught_up = kept.read.is_some() && oldest.is_none_or(|o| o <= newest_before);
            match page.before {
                Some(b) if !caught_up && pages < PAGES => before = Some(b),
                None if kept.read.is_none() || !caught_up => {
                    kept.complete = true;
                    kept.resume = None;
                    break;
                }
                _ => {
                    if kept.read.is_none() {
                        kept.resume = page.before;
                    }
                    break;
                }
            }
        }
        // Older posts, where the last read stopped.
        while !kept.complete && pages < PAGES {
            let Some(resume) = kept.resume else { break };
            let page = self.page(name, Some(resume)).await?;
            pages += 1;
            self.take(name, &page.posts, kept, &mut links);
            seen.extend(page.posts.iter().cloned());
            match page.before {
                Some(b) if b < resume => kept.resume = Some(b),
                _ => {
                    kept.complete = true;
                    kept.resume = None;
                }
            }
        }
        link_posters(kept, &seen);
        if follow {
            for (channel, number) in links {
                let key = format!("{channel}/{number}");
                if !kept.followed.contains_key(&key) {
                    kept.links.entry(key).or_insert(0);
                }
            }
            self.follow(name, kept).await;
        }
        Ok(())
    }

    /// Keeps the videos of `posts`, and notes the links they have to other channels' posts.
    fn take(&self, name: &str, posts: &[page::Post], kept: &mut Kept, links: &mut Vec<(String, u64)>) {
        for post in posts {
            kept.newest = kept.newest.max(post.number);
            if kept.resume.is_some_and(|r| post.number < r) {
                kept.resume = Some(post.number);
            }
            for video in &post.videos {
                kept.videos.insert(video.number, video_of(name, "", post, video, &kept.title));
            }
            links.extend(post.links.iter().filter(|(channel, _)| channel != name).cloned());
            let named = post.channels.iter().chain(post.links.iter().map(|(channel, _)| channel));
            kept.linked.extend(named.filter(|channel| *channel != name).cloned());
        }
    }

    /// Reads the linked posts noted and not read yet, at most [`FOLLOWS`]: the rest wait for
    /// the next reads. One that fails is tried again at the next reads, [`LINK_TRIES`] times in
    /// all.
    async fn follow(&self, name: &str, kept: &mut Kept) {
        let next: Vec<(String, u8)> = kept.links.iter().take(FOLLOWS).map(|(k, n)| (k.clone(), *n)).collect();
        for (key, tries) in next {
            let Some((channel, number)) = key.split_once('/').and_then(|(c, n)| Some((c, n.parse::<u64>().ok()?)))
            else {
                kept.links.remove(&key);
                continue;
            };
            let page = match self.account().await {
                Some(account) => account
                    .post(channel, number)
                    .await
                    .map(|post| page::Page { posts: post.into_iter().collect(), ..page::Page::default() }),
                None => self.get(&page::post_url(channel, number)).await.map(|html| page::parse(&html)),
            };
            let page = match page {
                Ok(page) => page,
                Err(_) if tries + 1 < LINK_TRIES => {
                    kept.links.insert(key, tries + 1);
                    continue;
                }
                Err(_) => {
                    kept.links.remove(&key);
                    kept.followed.insert(key, None);
                    continue;
                }
            };
            let found = page.posts.iter().find_map(|post| {
                let video = post.videos.iter().find(|v| v.number == number).or(post.videos.first())?;
                Some(video_of(name, channel, post, video, &page.title))
            });
            kept.links.remove(&key);
            kept.followed.insert(key, found);
        }
    }

    /// The video `id` (`<channel>/<post>`)'s post, read again for its file: through the
    /// player's account when signed in, which hands out the file itself, else from the web.
    async fn find_file(&self, id: &str) -> PluginResult<VideoFile> {
        let (channel, number) = video_id(id)?;
        if let Some(account) = self.account().await {
            let file = account.file(&channel, number).await.map_err(PluginError::Network)?.ok_or_else(|| {
                PluginError::NotFound(format!("the post {} has no video now", page::post_link(&channel, number)))
            })?;
            return Ok(VideoFile { url: String::new(), size: file.size, extension: file.extension, pieces: true });
        }
        if page::is_private(&channel) {
            return Err(PluginError::PermissionDenied(PRIVATE_SIGNED_OUT.into()));
        }
        let html = self.get(&page::post_url(&channel, number)).await.map_err(PluginError::Network)?;
        let page = page::parse(&html);
        let video = page.posts.iter().flat_map(|p| p.videos.iter()).find(|v| v.number == number).ok_or_else(|| {
            PluginError::NotFound(format!("the post {} has no video now", page::post_link(&channel, number)))
        })?;
        let url = video.file.clone().ok_or_else(|| {
            PluginError::InvalidInput("this video can only be seen in Telegram: it has no file to download".into())
        })?;
        let extension = url
            .split(['?', '#'])
            .next()
            .and_then(|path| path.rsplit_once('.'))
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .filter(|ext| ext.len() <= 5 && ext.chars().all(|c| c.is_ascii_alphanumeric()))
            .unwrap_or_else(|| "mp4".into());
        Ok(VideoFile { size: self.size(&url).await, url, extension, pieces: false })
    }

    /// The file's size, from the answer to a request for its first byte.
    async fn size(&self, url: &str) -> Option<u64> {
        let mut request = HttpRequest::get(url);
        request.headers.push(("Range".into(), "bytes=0-0".into()));
        let response = self.ctx.http().send(request).await.ok()?;
        let header = |name: &str| {
            response.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_owned())
        };
        match response.status {
            206 => header("content-range")?.rsplit_once('/')?.1.parse().ok(),
            200 => header("content-length")?.parse().ok().or(Some(response.body.len() as u64)),
            _ => None,
        }
    }
}

/// Notes the poster of each video of `seen`, the posts one read took, and forgets the poster of
/// a video of `seen` that has none now.
fn link_posters(kept: &mut Kept, seen: &[page::Post]) {
    let found = posters::posters(seen);
    for video in seen.iter().flat_map(|p| &p.videos) {
        match found.get(&video.number) {
            Some(photo) => kept.posters.insert(video.number, *photo),
            None => kept.posters.remove(&video.number),
        };
    }
}

/// A video as listed: from `post` of `channel` (empty: the source's own), found in the source
/// `source`.
fn video_of(source: &str, via: &str, post: &page::Post, video: &page::PostVideo, channel_title: &str) -> Video {
    let first_line = post.text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let title = if first_line.is_empty() {
        let channel = if channel_title.is_empty() { &post.channel } else { channel_title };
        format!("{channel} · {}", video.number)
    } else if first_line.chars().count() > TITLE {
        let cut: String = first_line.chars().take(TITLE - 1).collect();
        format!("{}…", cut.trim_end())
    } else {
        first_line.to_owned()
    };
    Video {
        id: format!("{}/{}", post.channel, video.number),
        source: source.to_owned(),
        via: via.to_owned(),
        title,
        caption: post.text.clone(),
        posted: post.posted.clone(),
        seconds: video.seconds,
        size: video.size,
        width: video.width,
        height: video.height,
        thumbnail: video.thumbnail.clone(),
        serves_thumbnail: video.thumbnail_in_account,
        // The listing marks a video whose post came with a poster ([`Kept::posters`]).
        poster: false,
        link: page::post_link(&post.channel, video.number),
        downloadable: video.file.is_some() || video.in_account,
    }
}

#[async_trait]
impl Videos for Channels {
    async fn sources(&self) -> PluginResult<Vec<VideoSource>> {
        let settings = self.settings().await;
        let mut sources = Vec::new();
        let mut due = false;
        for (name, given) in settings.named() {
            let kept = self.kept(&name).await;
            due |= self.due_in(&name, &kept, false) == 0;
            let mut source = kept.source(&name);
            // The player's own name wins over Telegram's, and stands in while none is read.
            if let Some(given) = given {
                source.title = given;
            }
            if !settings.follow_links {
                source.videos.retain(|v| v.via.is_empty());
            }
            sources.push(source);
        }
        // The linked channels, each a source of its own once it has a video.
        let mut linked = Vec::new();
        for name in self.linked(&settings).await {
            let kept = self.kept(&name).await;
            due |= self.due_in(&name, &kept, true) == 0;
            let source = kept.source(&name);
            if !source.videos.is_empty() {
                linked.push(source);
            }
        }
        // A linked post's video shows in its own channel's chip, not twice.
        let shown: BTreeSet<&str> = linked.iter().flat_map(|s| s.videos.iter().map(|v| v.id.as_str())).collect();
        for source in &mut sources {
            source.videos.retain(|v| v.via.is_empty() || !shown.contains(v.id.as_str()));
        }
        sources.extend(linked);
        if due {
            self.wake.notify_one();
        }
        Ok(sources)
    }

    async fn file(&self, id: &str) -> PluginResult<VideoFile> {
        self.find_file(id).await
    }

    async fn piece(&self, id: &str, offset: u64) -> PluginResult<Vec<u8>> {
        let (channel, number) = video_id(id)?;
        let account = self
            .account()
            .await
            .ok_or_else(|| PluginError::Precondition("sign in to Telegram again to download this video".into()))?;
        account.piece(&channel, number, offset).await.map_err(PluginError::Network)
    }

    async fn thumbnail(&self, id: &str) -> PluginResult<Option<Vec<u8>>> {
        let (channel, number) = video_id(id)?;
        let account = self
            .account()
            .await
            .ok_or_else(|| PluginError::Precondition("sign in to Telegram again to see this thumbnail".into()))?;
        let poster = self.kept(&channel).await.posters.get(&number).copied();
        match poster {
            Some(photo) => account.photo(&channel, photo).await.map_err(PluginError::Network),
            None => account.thumbnail(&channel, number).await.map_err(PluginError::Network),
        }
    }
}

/// The seconds Telegram asks to wait, when `problem` is its FLOOD_WAIT answer, such as
/// `rpc error 420: FLOOD_WAIT (value: 23)`. A wait with no seconds is [`RETRY`].
fn flood_wait(problem: &str) -> Option<u64> {
    // FLOOD_PREMIUM_WAIT too: the same answer, to accounts without Premium.
    if !problem.contains("FLOOD_WAIT") && !problem.contains("FLOOD_PREMIUM_WAIT") {
        return None;
    }
    let value = problem.split_once("(value: ").and_then(|(_, rest)| rest.split(')').next()?.trim().parse().ok());
    Some(value.unwrap_or(RETRY))
}

/// `secs` since 1970 as words, "Dec 5, 2026 at 14:05 UTC", as the Game Catalog says when it
/// refreshed.
fn time_words(secs: u64) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    // The date of a count of days since 1970: Howard Hinnant's `civil_from_days`.
    let z = (secs / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let time = secs % 86_400;
    format!("{} {day}, {year} at {:02}:{:02} UTC", MONTHS[(month - 1) as usize], time / 3_600, time % 3_600 / 60)
}

/// The channel and the post number of the video `id` (`<channel>/<post>`).
fn video_id(id: &str) -> PluginResult<(String, u64)> {
    id.split_once('/')
        .and_then(|(c, n)| Some((page::channel_name(c).ok()?, n.parse::<u64>().ok()?)))
        .ok_or_else(|| PluginError::InvalidInput(format!("no video {id}")))
}

#[async_trait]
impl Configurator for Channels {
    async fn schema(&self, _scope: &ConfigScope) -> PluginResult<Value> {
        Ok(serde_json::to_value(schemars::schema_for!(Settings))?)
    }

    async fn defaults(&self, _scope: &ConfigScope) -> PluginResult<Value> {
        Ok(serde_json::to_value(Settings::default())?)
    }

    /// Each channel must be a channel's name or link, and each only once. A private channel's
    /// needs the player signed in: only the account reads it.
    async fn validate(&self, _scope: &ConfigScope, value: &Value) -> PluginResult<()> {
        let settings: Settings =
            serde_json::from_value(value.clone()).map_err(|e| PluginError::InvalidInput(e.to_string()))?;
        let mut seen = BTreeSet::new();
        for typed in &settings.channels {
            let (name, _) = page::channel_entry(typed).map_err(PluginError::InvalidInput)?;
            if !seen.insert(name.clone()) {
                return Err(PluginError::InvalidInput(format!("the channel {name} is in the list already")));
            }
        }
        // Only a private channel new to the list: one there already stays, signed in or not, so
        // the list can still be changed after a sign-out.
        let had = self.settings().await.names();
        let added = seen.iter().any(|name| page::is_private(name) && !had.contains(name));
        if added && self.account().await.is_none() {
            return Err(PluginError::InvalidInput(PRIVATE_SIGNED_OUT.into()));
        }
        // The channels changed: the task reads the new ones.
        self.wake.notify_one();
        Ok(())
    }
}

#[async_trait]
impl Slots for Channels {
    /// The settings panel on the plugin's page: the channels, as chips, Follow links and the
    /// app. Under it, the account's block, and the sign-in popup while it shows.
    async fn items(&self, request: &SlotRequest) -> PluginResult<Vec<SlotItem>> {
        Ok(match request.slot {
            SlotId::SettingsPanel => vec![SlotItem {
                id: "settings".into(),
                order: Order::default(),
                content: SlotContent::SettingsPanel { title: "Telegram Channels".into(), scope: ConfigScope::Emulator },
            }],
            SlotId::EmulatorPanel => self.account_items().await,
            SlotId::MediaAction => self.media_items().await,
            _ => Vec::new(),
        })
    }

    async fn run_action(&self, action: &str, _game: Option<&str>, args: &Value) -> PluginResult<()> {
        if action == REFRESH {
            self.refresh().await;
            return Ok(());
        }
        match self.account_action(action, args).await {
            Some(result) => result,
            None => Err(PluginError::InvalidInput(format!("no action {action}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pages_hosts_are_in_the_manifest() {
        let manifest = PluginManifest::from_toml(MANIFEST).unwrap();
        for host in ["t.me", "cdn1.telesco.pe", "cdn4.telesco.pe"] {
            assert!(manifest.permissions.allows_host(host), "{host}");
        }
    }

    #[test]
    fn the_names_are_read_each_once_in_order() {
        let settings = Settings {
            channels: vec!["@Telegram".into(), "t.me/durov".into(), "telegram".into(), "bad name".into()],
            ..Settings::default()
        };
        assert_eq!(settings.names(), ["telegram", "durov"]);
    }

    #[test]
    fn a_name_after_the_channel_is_the_player_s_own() {
        let settings = Settings {
            channels: vec!["@disney_misr   Disney  Misr ".into(), "t.me/durov".into(), "bad name here".into()],
            ..Settings::default()
        };
        assert_eq!(
            settings.named(),
            [("disney_misr".to_owned(), Some("Disney Misr".to_owned())), ("durov".to_owned(), None)]
        );
    }

    #[test]
    fn a_video_s_title_is_its_post_s_first_line_or_its_channel_and_number() {
        let post = page::Post {
            channel: "telegram".into(),
            number: 7,
            text: "\n  First line  \nsecond".into(),
            ..Default::default()
        };
        let video = page::PostVideo { number: 7, ..Default::default() };
        assert_eq!(video_of("telegram", "", &post, &video, "Telegram News").title, "First line");
        let bare = page::Post { text: String::new(), ..post.clone() };
        assert_eq!(video_of("telegram", "", &bare, &video, "Telegram News").title, "Telegram News · 7");
        let long = page::Post { text: "x".repeat(200), ..post };
        let title = video_of("telegram", "", &long, &video, "").title;
        assert_eq!(title.chars().count(), TITLE);
        assert!(title.ends_with('…'));
    }

    #[test]
    fn a_time_is_said_as_a_date_and_a_utc_time() {
        assert_eq!(time_words(0), "Jan 1, 1970 at 00:00 UTC");
        assert_eq!(time_words(1_000_000_000), "Sep 9, 2001 at 01:46 UTC");
        assert_eq!(time_words(951_782_400 + 3_600 * 23 + 60 * 59), "Feb 29, 2000 at 23:59 UTC");
        assert_eq!(time_words(1_796_479_500), "Dec 5, 2026 at 14:05 UTC");
    }

    #[test]
    fn telegram_s_flood_wait_gives_its_seconds() {
        assert_eq!(flood_wait("request error: rpc error 420: FLOOD_WAIT (value: 23)"), Some(23));
        assert_eq!(flood_wait("rpc error 420: FLOOD_PREMIUM_WAIT"), Some(RETRY));
        assert_eq!(flood_wait("rpc error 400: CHANNEL_INVALID"), None);
    }

    #[test]
    fn a_video_with_no_file_is_listed_but_not_downloadable() {
        let post = page::Post { channel: "telegram".into(), number: 7, ..Default::default() };
        let video = page::PostVideo { number: 7, ..Default::default() };
        let listed = video_of("telegram", "", &post, &video, "");
        assert!(!listed.downloadable);
        assert_eq!(listed.link, "https://t.me/telegram/7");
        assert_eq!(listed.id, "telegram/7");
    }
}
