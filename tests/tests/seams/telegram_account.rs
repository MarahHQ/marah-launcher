//! Seam 1, core app API: the player signs in to a Telegram account from the Telegram Channels
//! plugin's page. The block says how; Sign in opens the popup on a QR code, or the phone
//! number, the code and the 2-step password. The session is kept in a private file, and the
//! next start reads it. A fake Telegram stands in for Telegram's servers.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use launcher_api::{ConfigScope, async_trait};
use launcher_core::{Command, Route};
use launcher_testkit::{FakeHost, TestCore};
use launcher_ui_api::{DialogVm, SlotVm};
use telegram_channels::account::{Account, App, File, Qr, Sent, Step, Telegram};
use telegram_channels::page::{Page, Post, PostVideo};
use telegram_channels::sign_in::{
    CLOSE, CODE, NEW_CODE, PASSWORD, PHONE, QR_POLL, QR_SHOWS, SESSION, SIGN_IN, SIGN_OUT, USE_PHONE, USE_QR,
};

use crate::common::*;

pub(crate) const NAME: &str = "Mona Saleh";
const KEYS: &[u8] = b"the session's keys";

fn plugin() -> launcher_api::PluginId {
    id("telegram-channels")
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Telegram, as the fake has it.
#[derive(Default)]
pub(crate) struct Script {
    /// What each ask of the QR sign-in answers, in order; then the last link again.
    pub(crate) qr: Mutex<VecDeque<Qr>>,
    /// What each ask for a code answers, in order; then a code sent.
    pub(crate) sent: Mutex<VecDeque<Sent>>,
    /// The account has a 2-step password.
    pub(crate) password: bool,
    /// Every call, with what it was given.
    pub(crate) calls: Mutex<Vec<String>>,
    /// The apps and sessions of the connections made.
    pub(crate) connects: Mutex<Vec<(App, Option<Vec<u8>>)>>,
    /// Each channel's title and posts, oldest first, as the account reads them.
    pub(crate) channels: Mutex<std::collections::BTreeMap<String, (String, Vec<Post>)>>,
    /// Each video file's bytes, by `<channel>/<post>`.
    pub(crate) files: Mutex<std::collections::BTreeMap<String, Vec<u8>>>,
    /// Each video's thumbnail's bytes, by `<channel>/<post>`.
    pub(crate) thumbnails: Mutex<std::collections::BTreeMap<String, Vec<u8>>>,
    /// Telegram takes this long to say whose a kept session is.
    pub(crate) slow_me: Option<Duration>,
    /// Telegram never answers a sign-out.
    pub(crate) silent_sign_out: bool,
    /// The next read of a channel's posts fails with this, such as a FLOOD_WAIT.
    pub(crate) refuse_posts: Mutex<Option<String>>,
}

#[derive(Clone, Default)]
pub(crate) struct FakeTelegram(pub(crate) Arc<Script>);

impl Telegram for FakeTelegram {
    fn connect(&self, app: &App, session: Option<&[u8]>) -> Result<Arc<dyn Account>, String> {
        lock(&self.0.connects).push((app.clone(), session.map(<[u8]>::to_vec)));
        Ok(Arc::new(FakeAccount { script: self.0.clone(), kept: session == Some(KEYS) }))
    }
}

struct FakeAccount {
    script: Arc<Script>,
    /// Made from the kept session.
    kept: bool,
}

impl FakeAccount {
    fn call(&self, call: String) {
        lock(&self.script.calls).push(call);
    }
}

#[async_trait]
impl Account for FakeAccount {
    async fn me(&self) -> Result<Option<String>, String> {
        self.call("me".into());
        if let Some(wait) = self.script.slow_me {
            tokio::time::sleep(wait).await;
        }
        Ok(self.kept.then(|| NAME.to_owned()))
    }

    async fn qr(&self) -> Result<Qr, String> {
        self.call("qr".into());
        let mut answers = lock(&self.script.qr);
        match answers.len() {
            0 => Ok(Qr::Scan("tg://login?token=AAAA".into())),
            1 => Ok(answers.front().cloned().unwrap()),
            _ => Ok(answers.pop_front().unwrap()),
        }
    }

    async fn send_code(&self, phone: &str) -> Result<Sent, String> {
        self.call(format!("send_code {phone}"));
        Ok(lock(&self.script.sent).pop_front().unwrap_or(Sent::Code))
    }

    async fn sign_in(&self, code: &str) -> Result<Step, String> {
        self.call(format!("sign_in {code}"));
        Ok(match code {
            "12345" if self.script.password => Step::Password { hint: "the cat".into() },
            "12345" => Step::SignedIn(NAME.into()),
            "00000" => Step::Expired,
            _ => Step::Wrong,
        })
    }

    async fn check_password(&self, password: &str) -> Result<Step, String> {
        self.call(format!("check_password {password}"));
        Ok(if password == "open sesame" { Step::SignedIn(NAME.into()) } else { Step::Wrong })
    }

    async fn sign_out(&self) -> Result<(), String> {
        self.call("sign_out".into());
        if self.script.silent_sign_out {
            std::future::pending::<()>().await;
        }
        Ok(())
    }

    async fn posts(&self, channel: &str, before: Option<u64>, limit: usize) -> Result<Page, String> {
        self.call(format!("posts {channel} {before:?}"));
        if let Some(refused) = lock(&self.script.refuse_posts).take() {
            return Err(refused);
        }
        let channels = lock(&self.script.channels);
        let (title, all) = channels.get(channel).ok_or("no such channel on Telegram")?;
        let older: Vec<Post> = all.iter().filter(|p| before.is_none_or(|b| p.number < b)).cloned().collect();
        let posts: Vec<Post> = older[older.len().saturating_sub(limit)..].to_vec();
        let before = (older.len() > limit).then(|| posts[0].number);
        Ok(Page { title: title.clone(), picture: None, before, posts })
    }

    async fn post(&self, channel: &str, number: u64) -> Result<Option<Post>, String> {
        self.call(format!("post {channel} {number}"));
        let channels = lock(&self.script.channels);
        Ok(channels.get(channel).and_then(|(_, all)| all.iter().find(|p| p.number == number).cloned()))
    }

    async fn file(&self, channel: &str, number: u64) -> Result<Option<File>, String> {
        self.call(format!("file {channel} {number}"));
        let files = lock(&self.script.files);
        Ok(files
            .get(&format!("{channel}/{number}"))
            .map(|bytes| File { size: Some(bytes.len() as u64), extension: "mkv".into() }))
    }

    async fn piece(&self, channel: &str, number: u64, offset: u64) -> Result<Vec<u8>, String> {
        self.call(format!("piece {channel} {number} {offset}"));
        let files = lock(&self.script.files);
        let bytes = files.get(&format!("{channel}/{number}")).ok_or("the post has no video now")?;
        let start = (offset as usize).min(bytes.len());
        let end = (start + launcher_api::VIDEO_PIECE as usize).min(bytes.len());
        Ok(bytes[start..end].to_vec())
    }

    async fn thumbnail(&self, channel: &str, number: u64) -> Result<Option<Vec<u8>>, String> {
        self.call(format!("thumbnail {channel} {number}"));
        Ok(lock(&self.script.thumbnails).get(&format!("{channel}/{number}")).cloned())
    }

    fn session(&self) -> Vec<u8> {
        KEYS.to_vec()
    }
}

/// A post of `channel` with a video, read through the account, linking to `links`.
pub(crate) fn video_post(channel: &str, number: u64, text: &str, links: Vec<(String, u64)>) -> Post {
    Post {
        channel: channel.into(),
        number,
        text: text.into(),
        posted: "2026-11-02T10:00:00Z".into(),
        links,
        videos: vec![PostVideo { number, seconds: Some(95), in_account: true, ..PostVideo::default() }],
        ..Post::default()
    }
}

/// The app set, and the session kept as a sign-in left it: the plugin starts signed in.
pub(crate) fn signed_in_host(channels: &[&str]) -> FakeHost {
    let host = FakeHost::new();
    let config = serde_json::json!({ "plugins": { "telegram-channels": { "emulator": {
        "channels": channels, "app_id": 12345, "app_hash": "0123456789abcdef"
    } } } });
    std::fs::write(host.data_dir().join("config.json"), config.to_string()).unwrap();
    let file = host.data_dir().join("plugins/telegram-channels").join(SESSION);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, KEYS).unwrap();
    host
}

async fn boot(telegram: &FakeTelegram) -> TestCore {
    let plugin = telegram_channels::TelegramChannels::with_telegram(Arc::new(telegram.clone()));
    FakeHost::new().built_in(launcher_api::PluginBox::code(plugin)).boot_core().await
}

/// Sets the app, as the player does in the settings above the block.
async fn set_app(t: &TestCore) {
    let value = serde_json::json!({ "channels": [], "app_id": 12345, "app_hash": "0123456789abcdef" });
    t.core.dispatch(Command::SetConfig { plugin: plugin(), scope: ConfigScope::Emulator, value }).await.unwrap();
}

async fn open_page(t: &TestCore) {
    t.core.dispatch(Command::Navigate(Route::Plugin(plugin()))).await.unwrap();
}

fn block(t: &TestCore) -> SlotVm {
    let page = t.core.view().plugin_page.expect("the plugin's page");
    page.blocks.into_iter().find(|b| b.id == "account").expect("the Telegram account block")
}

fn dialog(t: &TestCore) -> Option<DialogVm> {
    t.core.view().plugin_page.and_then(|p| p.dialog)
}

/// Runs `action` with the typed line `text`, as a popup's button does.
async fn act(t: &TestCore, action: &str, text: &str) {
    let args = serde_json::json!({ "text": text });
    t.core.dispatch(Command::RunAction { plugin: plugin(), action: action.into(), game: None, args }).await.unwrap();
}

/// Waits until `done` holds for the page, moving the clock a QR poll at a time.
async fn page_when(t: &TestCore, done: impl Fn(&TestCore) -> bool) {
    assert!(t.until_clock(QR_POLL, 10, || done(t)).await, "the page didn't get there");
}

fn session_file(t: &TestCore) -> std::path::PathBuf {
    t.host.data_dir().join("plugins/telegram-channels").join(SESSION)
}

#[tokio::test]
async fn without_the_app_the_block_says_where_to_get_it_and_offers_no_sign_in() {
    let t = boot(&FakeTelegram::default()).await;
    open_page(&t).await;

    let block = block(&t);
    assert_eq!(block.text, "Telegram account");
    assert_eq!(block.rows[0].value, "Not signed in");
    assert!(block.rows[0].hint.contains("my.telegram.org"), "{}", block.rows[0].hint);
    assert!(block.rows.iter().all(|r| r.action.is_empty()), "no button: {:?}", block.rows);
    assert!(dialog(&t).is_none());

    let fields = t.core.view().plugin_page.unwrap().panels[0].fields.clone();
    let keys: Vec<&str> = fields.iter().map(|f| f.key.as_str()).collect();
    assert!(keys.contains(&"app_id") && keys.contains(&"app_hash"), "{keys:?}");
}

#[tokio::test]
async fn sign_in_shows_the_qr_code_and_a_scan_signs_in_and_keeps_the_session_private() {
    let telegram = FakeTelegram::default();
    lock(&telegram.0.qr).extend([
        Qr::Scan("tg://login?token=AAAA".into()),
        Qr::Scan("tg://login?token=AAAA".into()),
        Qr::Done(Step::SignedIn(NAME.into())),
    ]);
    let t = boot(&telegram).await;
    set_app(&t).await;
    open_page(&t).await;
    let sign_in = block(&t).rows.iter().find(|r| r.label == "Sign in").expect("a Sign in button").action.clone();
    assert_eq!(sign_in, SIGN_IN);

    act(&t, SIGN_IN, "").await;
    page_when(&t, |t| dialog(t).is_some_and(|d| !d.qr.is_empty())).await;
    let shown = dialog(&t).unwrap();
    assert_eq!(shown.title, "Sign in to Telegram");
    assert!(shown.text.contains("Link Desktop Device"), "{}", shown.text);
    assert_eq!(shown.qr.len(), (shown.qr_size * shown.qr_size) as usize);
    assert!(!shown.input);
    assert_eq!(shown.close, CLOSE);
    assert_eq!(shown.buttons.iter().map(|b| b.action.as_str()).collect::<Vec<_>>(), [USE_PHONE]);
    let (app, session) = lock(&telegram.0.connects)[0].clone();
    assert_eq!(app, App { id: 12345, hash: "0123456789abcdef".into() });
    assert_eq!(session, None, "a sign-in starts a new session");

    // The phone scans the code: the next ask signs in.
    page_when(&t, |t| dialog(t).is_none()).await;
    assert_eq!(block(&t).rows[0].value, NAME);
    assert!(block(&t).rows.iter().any(|r| r.action == SIGN_OUT));
    assert_eq!(std::fs::read(session_file(&t)).unwrap(), KEYS);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(session_file(&t)).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "only the player's own account reads the session");
    }
}

#[tokio::test]
async fn a_new_qr_link_from_telegram_replaces_the_one_shown() {
    let telegram = FakeTelegram::default();
    lock(&telegram.0.qr).push_back(Qr::Scan("tg://login?token=AAAA".into()));
    let t = boot(&telegram).await;
    set_app(&t).await;
    open_page(&t).await;
    act(&t, SIGN_IN, "").await;
    page_when(&t, |t| dialog(t).is_some_and(|d| !d.qr.is_empty())).await;
    let first = dialog(&t).unwrap().qr;
    // Telegram answers the same link again: it stays.
    t.clock.advance(QR_POLL * 2).await;
    assert_eq!(dialog(&t).unwrap().qr, first);

    // The login token expired: Telegram's next answer is a new link, and the popup shows it. The
    // fake answers it from now on: the page may show it a poll after Telegram gave it.
    *lock(&telegram.0.qr) = VecDeque::from([Qr::Scan("tg://login?token=BBBBBBBB".into())]);
    page_when(&t, |t| dialog(t).is_some_and(|d| !d.qr.is_empty() && d.qr != first)).await;
    let newest = dialog(&t).unwrap();
    assert_eq!(newest.problem, "");
    // Telegram answers the newest link again: it stays.
    t.clock.advance(QR_POLL * 2).await;
    assert_eq!(dialog(&t).unwrap().qr, newest.qr);
}

#[tokio::test]
async fn the_phone_way_takes_the_number_the_code_and_the_password_and_says_what_is_wrong() {
    let telegram = FakeTelegram(Arc::new(Script { password: true, ..Script::default() }));
    let t = boot(&telegram).await;
    set_app(&t).await;
    open_page(&t).await;
    act(&t, SIGN_IN, "").await;
    act(&t, USE_PHONE, "").await;

    let phone = dialog(&t).expect("the popup");
    assert!(phone.input && !phone.secret);
    assert_eq!(phone.input_label, "Phone number");
    assert_eq!(
        phone.buttons.iter().map(|b| (b.action.as_str(), b.primary)).collect::<Vec<_>>(),
        [(PHONE, true), (USE_QR, false)]
    );
    act(&t, PHONE, "  ").await;
    assert_eq!(dialog(&t).unwrap().problem, "Type your phone number first.");
    act(&t, PHONE, " +20 100 123 4567 ").await;

    let code = dialog(&t).unwrap();
    assert_eq!(code.input_label, "Code");
    assert!(code.text.contains("+20 100 123 4567"), "{}", code.text);
    assert_eq!(code.problem, "");
    act(&t, CODE, "99999").await;
    assert_eq!(dialog(&t).unwrap().problem, "That code is wrong. Try again.");
    act(&t, CODE, "12345").await;

    let password = dialog(&t).unwrap();
    assert!(password.secret, "the password line shows dots");
    assert!(password.text.contains("Hint: the cat"), "{}", password.text);
    act(&t, PASSWORD, "wrong").await;
    assert_eq!(dialog(&t).unwrap().problem, "That password is wrong. Try again.");
    act(&t, PASSWORD, "open sesame").await;

    assert!(dialog(&t).is_none());
    assert_eq!(block(&t).rows[0].value, NAME);
    assert_eq!(
        lock(&telegram.0.calls).iter().filter(|c| !c.starts_with("qr")).cloned().collect::<Vec<_>>(),
        [
            "send_code +20 100 123 4567",
            "sign_in 99999",
            "sign_in 12345",
            "check_password wrong",
            "check_password open sesame"
        ]
    );
    // The kept session is the keys only: no number, code or password.
    let kept = std::fs::read(session_file(&t)).unwrap();
    assert_eq!(kept, KEYS);
}

#[tokio::test]
async fn an_expired_code_says_so_and_send_a_new_code_asks_again_for_the_same_number() {
    let telegram = FakeTelegram::default();
    let t = boot(&telegram).await;
    set_app(&t).await;
    open_page(&t).await;
    act(&t, SIGN_IN, "").await;
    act(&t, USE_PHONE, "").await;
    act(&t, PHONE, "+20 100 123 4567").await;
    let code = dialog(&t).unwrap();
    assert_eq!(
        code.buttons.iter().map(|b| (b.action.as_str(), b.primary)).collect::<Vec<_>>(),
        [(CODE, true), (NEW_CODE, false), (USE_PHONE, false)]
    );

    act(&t, CODE, "00000").await;
    assert_eq!(dialog(&t).unwrap().problem, "That code has expired. Choose Send a new code.");
    act(&t, CODE, "99999").await;
    assert_eq!(dialog(&t).unwrap().problem, "That code is wrong. Try again.", "a wrong code says so, not expired");

    act(&t, NEW_CODE, "").await;
    let again = dialog(&t).unwrap();
    assert_eq!(again.problem, "", "the new code's popup starts clean");
    assert!(again.text.contains("+20 100 123 4567"), "{}", again.text);
    act(&t, CODE, "12345").await;
    assert!(dialog(&t).is_none());
    assert_eq!(block(&t).rows[0].value, NAME);
    assert_eq!(
        lock(&telegram.0.calls).iter().filter(|c| !c.starts_with("qr")).cloned().collect::<Vec<_>>(),
        ["send_code +20 100 123 4567", "sign_in 00000", "sign_in 99999", "send_code +20 100 123 4567", "sign_in 12345"]
    );
}

#[tokio::test]
async fn a_code_request_that_signs_in_at_once_keeps_the_session_and_one_asking_a_payment_says_so() {
    let telegram = FakeTelegram::default();
    lock(&telegram.0.sent).extend([Sent::PaymentRequired, Sent::Done(Step::SignedIn(NAME.into()))]);
    let t = boot(&telegram).await;
    set_app(&t).await;
    open_page(&t).await;
    act(&t, SIGN_IN, "").await;
    act(&t, USE_PHONE, "").await;

    // Telegram wants a payment for a code to this number: the popup stays on the number.
    act(&t, PHONE, "+20 100 123 4567").await;
    let phone = dialog(&t).expect("the popup stays");
    assert_eq!(phone.input_label, "Phone number");
    assert!(phone.problem.contains("payment") && phone.problem.contains("QR code"), "{}", phone.problem);
    assert_eq!(block(&t).rows[0].value, "Not signed in");

    // The next ask signs in with no code.
    act(&t, PHONE, "+20 100 123 4567").await;
    assert!(dialog(&t).is_none(), "signed in: the popup closed");
    assert_eq!(block(&t).rows[0].value, NAME);
    assert_eq!(std::fs::read(session_file(&t)).unwrap(), KEYS, "the session is kept");
}

#[tokio::test]
async fn back_closes_the_popup_and_a_sign_in_left_half_way_stops_asking() {
    let telegram = FakeTelegram::default();
    let t = boot(&telegram).await;
    set_app(&t).await;
    open_page(&t).await;
    act(&t, SIGN_IN, "").await;
    page_when(&t, |t| dialog(t).is_some_and(|d| !d.qr.is_empty())).await;

    act(&t, CLOSE, "").await;
    assert!(dialog(&t).is_none());
    let asked = lock(&telegram.0.calls).len();
    t.clock.advance(QR_POLL * 4).await;
    assert_eq!(lock(&telegram.0.calls).len(), asked, "no more asks once the popup is closed");
    assert_eq!(block(&t).rows[0].value, "Not signed in");
    assert!(!session_file(&t).exists());
}

#[tokio::test]
async fn the_next_start_reads_the_kept_session_and_sign_out_removes_it() {
    let telegram = FakeTelegram::default();
    // The data folder as a sign-in left it: the app in the settings, and the session.
    let host = FakeHost::new();
    let config =
        r#"{"plugins": {"telegram-channels": {"emulator": {"app_id": 12345, "app_hash": "0123456789abcdef"}}}}"#;
    std::fs::write(host.data_dir().join("config.json"), config).unwrap();
    let file = host.data_dir().join("plugins/telegram-channels").join(SESSION);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, KEYS).unwrap();
    let plugin = telegram_channels::TelegramChannels::with_telegram(Arc::new(telegram.clone()));
    let t = host.built_in(launcher_api::PluginBox::code(plugin)).boot_core().await;

    open_page(&t).await;
    assert!(t.until_clock(Duration::from_millis(10), 100, || block(&t).rows[0].value == NAME).await);
    assert!(lock(&telegram.0.connects).iter().any(|(_, s)| s.as_deref() == Some(KEYS)));

    act(&t, SIGN_OUT, "").await;
    assert_eq!(block(&t).rows[0].value, "Not signed in");
    assert!(lock(&telegram.0.calls).iter().any(|c| c == "sign_out"));
    assert!(!session_file(&t).exists(), "the session is gone from this computer");
}

#[tokio::test]
async fn the_app_hash_shows_as_dots_and_never_reaches_the_theme() {
    let t = boot(&FakeTelegram::default()).await;
    open_page(&t).await;
    let field = |t: &TestCore, key: &str| {
        let page = t.core.view().plugin_page.unwrap();
        page.panels[0].fields.iter().find(|f| f.key == key).unwrap().clone()
    };
    let empty = field(&t, "app_hash");
    assert!(empty.secret);
    assert_eq!(empty.value, "", "nothing set shows as nothing");
    assert!(!field(&t, "app_id").secret, "the App ID isn't a secret");

    set_app(&t).await;
    open_page(&t).await;
    assert_eq!(field(&t, "app_hash").value, "••••••••");
    let view = serde_json::to_string(&t.core.view()).unwrap();
    assert!(!view.contains("0123456789abcdef"), "the hash is in the view the theme gets");
}

#[tokio::test]
async fn signed_in_a_channel_that_hides_its_page_is_read_through_the_account_with_its_links() {
    let telegram = FakeTelegram::default();
    let mut posts = vec![video_post("hidden", 1, "", Vec::new())];
    posts.extend((2..=150).map(|n| Post {
        channel: "hidden".into(),
        number: n,
        text: format!("text {n}"),
        ..Post::default()
    }));
    posts.push(video_post("hidden", 151, "Episode 1\nmore words", vec![("other".into(), 9)]));
    lock(&telegram.0.channels).insert("hidden".into(), ("Hidden Cartoons".into(), posts));
    lock(&telegram.0.channels)
        .insert("other".into(), ("Other".into(), vec![video_post("other", 9, "Linked one", Vec::new())]));
    let channels = telegram_channels::TelegramChannels::with_telegram(Arc::new(telegram.clone()));
    let t = art_knows_nothing(signed_in_host(&["@hidden"]))
        .built_in(launcher_api::PluginBox::code(channels))
        .boot_core()
        .await;

    let provided = t.core.kernel().provided(&plugin()).await.unwrap();
    let videos = provided.videos.unwrap();
    let mut read = Vec::new();
    for _ in 0..300 {
        read = videos.sources().await.unwrap();
        if read.first().is_some_and(|s| s.updated.is_some()) && read.len() == 2 {
            break;
        }
        t.clock.advance(Duration::from_millis(10)).await;
    }
    let [hidden, other] = read.as_slice() else { panic!("two sources: {read:?}") };
    assert_eq!(hidden.title, "Hidden Cartoons");
    assert_eq!(hidden.problem, None);
    let listed: Vec<(&str, &str, &str)> =
        hidden.videos.iter().map(|v| (v.id.as_str(), v.title.as_str(), v.via.as_str())).collect();
    // All posted at once in the fake: newest first, then by id. The linked video shows under
    // its own channel, read in full as a source of its own.
    assert_eq!(listed, [("hidden/151", "Episode 1", ""), ("hidden/1", "Hidden Cartoons · 1", "")]);
    assert!(hidden.videos.iter().all(|v| v.downloadable && v.seconds == Some(95)), "{:?}", hidden.videos);
    assert_eq!((other.id.as_str(), other.title.as_str()), ("other", "Other"));
    let linked: Vec<(&str, &str, &str)> =
        other.videos.iter().map(|v| (v.id.as_str(), v.title.as_str(), v.via.as_str())).collect();
    assert_eq!(linked, [("other/9", "Linked one", "")]);
    // Two pages back to its start, the linked post on its own, and the linked channel.
    let calls = lock(&telegram.0.calls).clone();
    assert!(calls.contains(&"posts hidden None".to_owned()), "{calls:?}");
    assert!(calls.contains(&"posts hidden Some(52)".to_owned()), "{calls:?}");
    assert!(calls.contains(&"post other 9".to_owned()), "{calls:?}");
    assert!(calls.contains(&"posts other None".to_owned()), "{calls:?}");
    assert!(t.http.unserved().is_empty(), "asked the web: {:?}", t.http.unserved());
}

#[tokio::test]
async fn signed_in_a_private_channel_is_saved_and_read_through_the_account() {
    let telegram = FakeTelegram::default();
    // Telegram finds a private channel by its invite link, and gives its posts under its id.
    let id = "-1001234567890";
    lock(&telegram.0.channels)
        .insert("+AbCdEfGh123".into(), ("Family Videos".into(), vec![video_post(id, 5, "The trip", Vec::new())]));
    lock(&telegram.0.files).insert(format!("{id}/5"), vec![7; 1000]);
    let channels = telegram_channels::TelegramChannels::with_telegram(Arc::new(telegram.clone()));
    let t = art_knows_nothing(signed_in_host(&[])).built_in(launcher_api::PluginBox::code(channels)).boot_core().await;

    // Signed in, the list takes the invite link: the account reads what its member sees.
    let value = serde_json::json!({
        "channels": ["https://t.me/+AbCdEfGh123"], "app_id": 12345, "app_hash": "0123456789abcdef"
    });
    t.core.dispatch(Command::SetConfig { plugin: plugin(), scope: ConfigScope::Emulator, value }).await.unwrap();

    let provided = t.core.kernel().provided(&plugin()).await.unwrap();
    let videos = provided.videos.unwrap();
    let mut read = Vec::new();
    for _ in 0..300 {
        read = videos.sources().await.unwrap();
        if read.first().is_some_and(|s| s.updated.is_some()) {
            break;
        }
        t.clock.advance(Duration::from_millis(10)).await;
    }
    let [family] = read.as_slice() else { panic!("one source: {read:?}") };
    assert_eq!((family.title.as_str(), family.problem.as_deref()), ("Family Videos", None));
    let listed: Vec<(&str, &str, &str)> =
        family.videos.iter().map(|v| (v.id.as_str(), v.title.as_str(), v.link.as_str())).collect();
    assert_eq!(listed, [("-1001234567890/5", "The trip", "https://t.me/c/1234567890/5")]);
    assert!(family.videos[0].downloadable);

    // The video's file is asked for by the channel's id, which the video's id names.
    let file = videos.file("-1001234567890/5").await.unwrap();
    assert!(file.pieces && file.url.is_empty(), "{file:?}");
    assert_eq!(file.size, Some(1000));
    let calls = lock(&telegram.0.calls).clone();
    assert!(calls.contains(&"posts +AbCdEfGh123 None".to_owned()), "{calls:?}");
    assert!(calls.contains(&"file -1001234567890 5".to_owned()), "{calls:?}");
    assert!(t.http.unserved().is_empty(), "asked the web: {:?}", t.http.unserved());
}

#[tokio::test]
async fn signed_out_a_private_channel_from_before_leaves_the_list_editable() {
    let host = FakeHost::new();
    let app = serde_json::json!({ "channels": ["t.me/+AbCdEfGh123"], "app_id": 12345, "app_hash": "0123456789abcdef" });
    let config = serde_json::json!({ "plugins": { "telegram-channels": { "emulator": app } } });
    std::fs::write(host.data_dir().join("config.json"), config.to_string()).unwrap();
    let channels = telegram_channels::TelegramChannels::with_telegram(Arc::new(FakeTelegram::default()));
    let t = host.built_in(launcher_api::PluginBox::code(channels)).boot_core().await;
    let set = |channels: serde_json::Value| {
        let value = serde_json::json!({ "channels": channels, "app_id": 12345, "app_hash": "0123456789abcdef" });
        t.core.dispatch(Command::SetConfig { plugin: plugin(), scope: ConfigScope::Emulator, value })
    };

    // The private channel added while signed in stays, and a public one is added next to it.
    set(serde_json::json!(["t.me/+AbCdEfGh123", "@telegram"])).await.unwrap();
    // A private channel new to the list still asks for a sign-in.
    let error = set(serde_json::json!(["t.me/+AbCdEfGh123", "t.me/+ZyXwVuTs987"])).await.unwrap_err();
    assert!(error.to_string().contains("sign in to Telegram to read a private channel"), "{error}");
}

#[tokio::test]
async fn signed_in_a_video_downloads_through_the_account_a_piece_at_a_time() {
    let home = tempfile::tempdir().unwrap();
    let telegram = FakeTelegram::default();
    lock(&telegram.0.channels)
        .insert("hidden".into(), ("Hidden Cartoons".into(), vec![video_post("hidden", 151, "Episode 1", Vec::new())]));
    let bytes: Vec<u8> = (0..600_000u32).map(|i| (i % 253) as u8).collect();
    lock(&telegram.0.files).insert("hidden/151".into(), bytes.clone());
    let channels = telegram_channels::TelegramChannels::with_telegram(Arc::new(telegram.clone()));
    let t = art_knows_nothing(signed_in_host(&["@hidden"]))
        .home(home.path())
        .built_in(launcher_api::PluginBox::code(channels))
        .boot_core()
        .await;
    let videos = t.core.kernel().provided(&plugin()).await.unwrap().videos.unwrap();
    for _ in 0..300 {
        if videos.sources().await.unwrap().first().is_some_and(|s| s.videos.len() == 1) {
            break;
        }
        t.clock.advance(Duration::from_millis(10)).await;
    }

    let file = videos.file("hidden/151").await.unwrap();
    assert!(file.pieces && file.url.is_empty(), "{file:?}");
    assert_eq!((file.size, file.extension.as_str()), (Some(600_000), "mkv"));

    t.until(launcher_core::Area::Media, |core| core.view().media.video_cards.iter().any(|c| c.id == "hidden/151"))
        .await;
    let download = launcher_core::MediaCmd::Download { plugin: plugin(), video: "hidden/151".into() };
    t.core.dispatch(Command::Media(download)).await.unwrap();
    t.until(launcher_core::Area::Media, |core| {
        core.view().media.video_cards.iter().any(|c| c.id == "hidden/151" && c.saved)
    })
    .await;
    let saved =
        home.path().join("Videos").join(launcher_api::brand::PRODUCT_SHORT_NAME).join("Episode 1/Episode 1.mkv");
    assert_eq!(std::fs::read(saved).unwrap(), bytes);
    let pieces: Vec<String> = lock(&telegram.0.calls).iter().filter(|c| c.starts_with("piece")).cloned().collect();
    assert_eq!(pieces, ["piece hidden 151 0", "piece hidden 151 524288"], "the short piece is the last");
    assert!(t.http.unserved().is_empty(), "asked the web: {:?}", t.http.unserved());
}

#[tokio::test]
async fn signed_in_a_video_s_frame_never_shows_on_its_card() {
    const JPEG: [u8; 6] = [0xFF, 0xD8, 0xFF, 0xE0, 5, 5];
    let telegram = FakeTelegram::default();
    let mut with_thumbnail = video_post("hidden", 2, "Episode 2", Vec::new());
    with_thumbnail.videos[0].thumbnail_in_account = true;
    let posts = vec![video_post("hidden", 1, "Episode 1", Vec::new()), with_thumbnail];
    lock(&telegram.0.channels).insert("hidden".into(), ("Hidden Cartoons".into(), posts));
    lock(&telegram.0.thumbnails).insert("hidden/2".into(), JPEG.to_vec());
    let channels = telegram_channels::TelegramChannels::with_telegram(Arc::new(telegram.clone()));
    let t = art_knows_nothing(signed_in_host(&["@hidden"]))
        .built_in(launcher_api::PluginBox::code(channels))
        .boot_core()
        .await;
    let videos = t.core.kernel().provided(&plugin()).await.unwrap().videos.unwrap();
    for _ in 0..300 {
        if videos.sources().await.unwrap().first().is_some_and(|s| s.videos.len() == 2) {
            break;
        }
        t.clock.advance(Duration::from_millis(10)).await;
    }

    t.until(launcher_core::Area::Media, |core| core.view().media.video_cards.len() == 2).await;
    let cards = t.core.view().media.video_cards;
    let thumbnail = |id: &str| cards.iter().find(|c| c.id == id).unwrap().thumbnail.clone();
    // A frame is often black, an ad or a menu screen: the theme's cover shows.
    assert_eq!(thumbnail("hidden/2"), None, "a frame the account hands out shows none");
    assert_eq!(thumbnail("hidden/1"), None, "a video with no thumbnail shows none");
    let own = launcher_ui_api::ImageRef::VideoPoster { plugin: plugin(), id: "hidden/2".into() };
    assert_eq!(t.core.image_bytes(&own).await.unwrap(), JPEG, "the account still hands it out");
    assert!(t.http.unserved().is_empty(), "asked the web: {:?}", t.http.unserved());
}

#[tokio::test]
async fn a_copy_from_before_thumbnails_reads_its_linked_videos_again_for_theirs() {
    let telegram = FakeTelegram::default();
    let mut linked = video_post("other", 9, "Linked one", Vec::new());
    linked.videos[0].thumbnail_in_account = true;
    lock(&telegram.0.channels).insert("other".into(), ("Other".into(), vec![linked]));
    let hub = video_post("hubchannel", 1, "Links", vec![("other".into(), 9)]);
    lock(&telegram.0.channels).insert("hubchannel".into(), ("Hub".into(), vec![hub]));
    let host = signed_in_host(&["@hubchannel"]);
    // The copy an older version kept: the linked video read, with no thumbnail of the account's.
    let old = serde_json::json!({
        "format": 2, "title": "Hub", "newest": 1, "complete": true, "read": 1,
        "followed": { "other/9": { "id": "other/9", "source": "hubchannel", "via": "other",
            "title": "Linked one", "link": "https://t.me/other/9", "downloadable": true } },
    });
    let file = host.data_dir().join("plugins/telegram-channels/channels/hubchannel.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, old.to_string()).unwrap();
    let channels = telegram_channels::TelegramChannels::with_telegram(Arc::new(telegram.clone()));
    let t = host.built_in(launcher_api::PluginBox::code(channels)).boot_core().await;
    let videos = t.core.kernel().provided(&plugin()).await.unwrap().videos.unwrap();

    // Under the channel that links to it, or under its own once that is read in full.
    let linked = |sources: &[launcher_api::VideoSource]| {
        sources.iter().flat_map(|s| s.videos.iter()).find(|v| v.id == "other/9").cloned()
    };
    let mut served = false;
    for _ in 0..300 {
        let sources = videos.sources().await.unwrap();
        assert!(linked(&sources).is_some(), "the linked video stays listed while it is read again");
        served = linked(&sources).is_some_and(|v| v.serves_thumbnail);
        if served {
            break;
        }
        t.clock.advance(Duration::from_millis(10)).await;
    }
    assert!(served, "the linked video was read again: {:?}", lock(&telegram.0.calls));
    assert!(lock(&telegram.0.calls).contains(&"post other 9".to_owned()));
}

#[tokio::test]
async fn signed_out_a_thumbnail_is_refused_and_telegram_is_not_asked() {
    let telegram = FakeTelegram::default();
    let t = boot(&telegram).await;
    let videos = t.core.kernel().provided(&plugin()).await.unwrap().videos.unwrap();
    let refused = videos.thumbnail("hidden/2").await.unwrap_err();
    assert!(refused.to_string().contains("sign in"), "{refused}");
    assert!(!lock(&telegram.0.calls).iter().any(|c| c.starts_with("thumbnail")));
}

#[tokio::test]
async fn a_qr_code_left_showing_closes_after_a_while_and_stops_asking() {
    let telegram = FakeTelegram::default();
    let t = boot(&telegram).await;
    set_app(&t).await;
    open_page(&t).await;
    act(&t, SIGN_IN, "").await;
    page_when(&t, |t| dialog(t).is_some_and(|d| !d.qr.is_empty())).await;

    // The player went to another screen and left it.
    let polls = (QR_SHOWS.as_secs() / QR_POLL.as_secs()) as usize + 2;
    assert!(t.until_clock(QR_POLL, polls, || dialog(&t).is_none()).await, "the popup closed");
    let asked = lock(&telegram.0.calls).len();
    t.clock.advance(QR_POLL * 4).await;
    assert_eq!(lock(&telegram.0.calls).len(), asked, "no more asks");
    assert_eq!(block(&t).rows[0].value, "Not signed in");
}

#[tokio::test]
async fn sign_out_removes_the_session_even_when_telegram_never_answers() {
    let telegram = FakeTelegram(Arc::new(Script { silent_sign_out: true, ..Script::default() }));
    let channels = telegram_channels::TelegramChannels::with_telegram(Arc::new(telegram.clone()));
    let t = signed_in_host(&[]).built_in(launcher_api::PluginBox::code(channels)).boot_core().await;
    open_page(&t).await;
    assert!(t.until_clock(Duration::from_millis(10), 100, || block(&t).rows[0].value == NAME).await);

    let args = serde_json::json!({ "text": "" });
    let sign_out = t.core.dispatch(Command::RunAction { plugin: plugin(), action: SIGN_OUT.into(), game: None, args });
    // Telegram never answers, so the sign-out may never end: wait for what it leaves instead,
    // the file gone and then the page saying so.
    let signed_out = || !session_file(&t).exists() && block(&t).rows[0].value == "Not signed in";
    tokio::select! {
        _ = sign_out => {}
        _ = t.until_clock(Duration::from_millis(100), 100, signed_out) => {}
    }
    // The sign-out may end first: the page then says so a moment later.
    t.until_clock(Duration::from_millis(100), 100, signed_out).await;
    assert!(!session_file(&t).exists(), "the session is gone from this computer");
    assert_eq!(block(&t).rows[0].value, "Not signed in");
}

#[tokio::test]
async fn a_download_at_the_start_waits_for_the_kept_session() {
    let telegram = FakeTelegram(Arc::new(Script { slow_me: Some(Duration::from_secs(5)), ..Script::default() }));
    lock(&telegram.0.files).insert("hidden/151".into(), vec![1; 1_000]);
    let channels = telegram_channels::TelegramChannels::with_telegram(Arc::new(telegram.clone()));
    let t = art_knows_nothing(signed_in_host(&[])).built_in(launcher_api::PluginBox::code(channels)).boot_core().await;
    let videos = t.core.kernel().provided(&plugin()).await.unwrap().videos.unwrap();

    // Asked before Telegram said whose the session is: it waits, then goes through the account.
    let file = videos.file("hidden/151").await.unwrap();
    assert!(file.pieces, "{file:?}");
    assert_eq!(videos.piece("hidden/151", 0).await.unwrap(), vec![1; 1_000]);
    assert!(t.http.unserved().is_empty(), "asked the web: {:?}", t.http.unserved());
}

#[tokio::test]
async fn every_linked_post_is_read_over_a_few_reads_however_many_a_channel_links_to() {
    let telegram = FakeTelegram::default();
    let count = telegram_channels::FOLLOWS as u64 * 2 + 5;
    let links: Vec<(String, u64)> = (1..=count).map(|n| ("linkedto".to_owned(), n)).collect();
    let others: Vec<Post> =
        (1..=count).map(|n| video_post("linkedto", n, &format!("Linked {n}"), Vec::new())).collect();
    lock(&telegram.0.channels)
        .insert("hubchannel".into(), ("Hub".into(), vec![video_post("hubchannel", 1, "Links", links)]));
    lock(&telegram.0.channels).insert("linkedto".into(), ("Other".into(), others));
    let channels = telegram_channels::TelegramChannels::with_telegram(Arc::new(telegram.clone()));
    let t = signed_in_host(&["@hubchannel"]).built_in(launcher_api::PluginBox::code(channels)).boot_core().await;
    let videos = t.core.kernel().provided(&plugin()).await.unwrap().videos.unwrap();

    // Every linked post read, and the channel they are in read in full: its videos show under
    // it, and the channel that links to them shows its own one.
    let posts = || lock(&telegram.0.calls).iter().filter(|c| c.starts_with("post linkedto")).count();
    let mut listed = Vec::new();
    for _ in 0..400 {
        listed = videos.sources().await.unwrap().iter().map(|s| (s.id.clone(), s.videos.len())).collect();
        if posts() == count as usize && listed.len() == 2 && listed[1].1 == count as usize {
            break;
        }
        t.clock.advance(Duration::from_secs(1)).await;
    }
    assert_eq!(
        listed,
        [("hubchannel".to_owned(), 1), ("linkedto".to_owned(), count as usize)],
        "{:?}",
        lock(&telegram.0.calls).iter().take(8).collect::<Vec<_>>()
    );
    assert_eq!(posts(), count as usize, "each linked post read once");
}

/// Telegram's FLOOD_WAIT holds every read, a Refresh too. The Media Catalog's badge says until
/// when, and the reads go on once the wait is over.
#[tokio::test]
async fn refresh_waits_out_the_wait_telegram_asked_for_and_the_badge_says_until_when() {
    use launcher_core::Area;
    let telegram = FakeTelegram::default();
    let posts = vec![video_post("hidden", 1, "Episode 1", Vec::new())];
    lock(&telegram.0.channels).insert("hidden".into(), ("Hidden Cartoons".into(), posts));
    *lock(&telegram.0.refuse_posts) = Some("rpc error 420: FLOOD_WAIT (value: 600)".into());
    let channels = telegram_channels::TelegramChannels::with_telegram(Arc::new(telegram.clone()));
    let t = art_knows_nothing(signed_in_host(&["@hidden"]))
        .built_in(launcher_api::PluginBox::code(channels))
        .boot_core()
        .await;
    let status = |core: &launcher_core::Core| {
        let status = core.view().media.media_status;
        status.first().map(|s| (s.text.clone(), s.tone)).unwrap_or_default()
    };
    t.until(Area::Media, |core| status(core).0.starts_with("Telegram asked to wait until ")).await;
    let (said, tone) = status(&t.core);
    assert!(said.ends_with(" UTC"), "{said}");
    assert_eq!(tone, launcher_api::Tone::Warning);
    let reads = || lock(&telegram.0.calls).iter().filter(|c| c.starts_with("posts hidden")).count();
    assert_eq!(reads(), 1);

    let refresh = Command::RunAction {
        plugin: plugin(),
        action: telegram_channels::REFRESH.into(),
        game: None,
        args: serde_json::Value::Null,
    };
    t.core.dispatch(refresh).await.unwrap();
    let videos = t.core.kernel().provided(&plugin()).await.unwrap().videos.unwrap();
    for _ in 0..20 {
        videos.sources().await.unwrap();
        t.clock.advance(Duration::from_secs(10)).await;
    }
    assert_eq!(reads(), 1, "the wait holds the Refresh");
    assert!(status(&t.core).0.starts_with("Telegram asked to wait until "));

    t.clock.advance(Duration::from_secs(600)).await;
    for _ in 0..300 {
        if videos.sources().await.unwrap().first().is_some_and(|s| s.videos.len() == 1) {
            break;
        }
        t.clock.advance(Duration::from_millis(10)).await;
    }
    t.until(Area::Media, |core| status(core).0.starts_with("Updated ")).await;
    assert_eq!(reads(), 2, "read once the wait is over");
}
