//! The account's connection to Telegram, through MTProto, Telegram's own protocol, with the
//! `grammers` crates. It is the one part of the plugin that doesn't go through the host's HTTP
//! client: MTProto runs over its own TCP connection to Telegram's servers. See the network note
//! in `plugin.toml`.
//!
//! Not run by the tests: they put a fake [`Telegram`] in its place.

use std::collections::HashMap;
use std::net::{SocketAddrV4, SocketAddrV6};
use std::sync::{Arc, Mutex, MutexGuard};

use grammers_client::media::{Document, Downloadable, Media, PhotoSize};
use grammers_client::message::Message;
use grammers_client::peer::Peer;
use grammers_client::sender::SenderPoolHandle;
use grammers_client::session::types::{ChannelState, DcOption, PeerId, PeerInfo, PeerRef, UpdateState, UpdatesState};
use grammers_client::session::{Session, SessionData};
use grammers_client::{Client, InvocationError, SenderPool, SignInError, client::PasswordToken, tl};
use launcher_api::async_trait;
use launcher_api::serde::{Deserialize, Serialize};
use launcher_api::serde_json;

use crate::account::{Account, App, File, Qr, Sent, Step, Telegram};
use crate::page::{self, Page, Post, PostVideo};

/// Connects to Telegram's servers.
#[derive(Debug, Default)]
pub struct Mtproto;

impl Telegram for Mtproto {
    fn connect(&self, app: &App, session: Option<&[u8]>) -> Result<Arc<dyn Account>, String> {
        let kept = match session {
            Some(bytes) => Kept::read(bytes)?,
            None => Kept::new(),
        };
        let session = Arc::new(kept);
        let pool = SenderPool::new(session.clone(), app.id);
        let handle = pool.handle.thin.clone();
        let client = Client::new(pool.handle);
        // The connections run in a task of their own, until the account is dropped.
        let runner = tokio::spawn(pool.runner.run());
        Ok(Arc::new(Connection {
            app: app.clone(),
            session,
            client,
            handle,
            runner,
            login: Mutex::new(None),
            password: Mutex::new(None),
            channels: Mutex::new(HashMap::new()),
            files: Mutex::new(HashMap::new()),
        }))
    }
}

struct Connection {
    app: App,
    session: Arc<Kept>,
    client: Client,
    /// The connections' handle: a sign-in that moves to another data center drops the old one.
    handle: SenderPoolHandle,
    runner: tokio::task::JoinHandle<()>,
    /// The code sent: the phone number and Telegram's hash of the code request, what
    /// [`Account::sign_in`] needs.
    login: Mutex<Option<(String, String)>>,
    /// The 2-step password's parameters: what [`Account::check_password`] needs.
    password: Mutex<Option<PasswordToken>>,
    /// Each channel looked up, with its title: Telegram allows few lookups by name.
    channels: Mutex<HashMap<String, Found>>,
    /// Each video file asked for, by channel and post: a download asks for many pieces.
    files: Mutex<HashMap<(String, u64), Document>>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.client.disconnect();
        self.runner.abort();
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn said(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn name_of(first: Option<&str>, full: String, username: Option<&str>) -> String {
    match (first, username) {
        (Some(_), _) if !full.trim().is_empty() => full.trim().to_owned(),
        (_, Some(username)) => format!("@{username}"),
        _ => "your account".into(),
    }
}

/// The problem when a number has no Telegram account: third-party apps can't make one.
const NO_ACCOUNT: &str = "this number has no Telegram account: make one in the Telegram app first";

/// What an answer to a code request says, before anything more is asked of Telegram.
#[derive(Debug, PartialEq, Eq)]
enum CodeAnswer {
    /// A code was sent: Telegram's hash of the request, which the sign-in names.
    Sent(String),
    /// Signed in with no code.
    SignedIn,
    /// The number has no account.
    SignUp,
    /// Telegram asks for a payment before it sends a code.
    Payment,
}

fn code_answer(answer: tl::enums::auth::SentCode) -> CodeAnswer {
    use tl::enums::auth::{Authorization, SentCode};
    match answer {
        SentCode::Code(code) => CodeAnswer::Sent(code.phone_code_hash),
        SentCode::Success(done) => match done.authorization {
            Authorization::Authorization(_) => CodeAnswer::SignedIn,
            Authorization::SignUpRequired(_) => CodeAnswer::SignUp,
        },
        SentCode::PaymentRequired(_) => CodeAnswer::Payment,
    }
}

/// The step a refused code leaves the sign-in at: [`Step::Expired`] for a code that expired,
/// [`Step::Wrong`] for any other code problem, and `None` when the problem isn't the code's.
fn code_problem(e: &InvocationError) -> Option<Step> {
    if e.is("PHONE_CODE_EXPIRED") {
        Some(Step::Expired)
    } else if e.is("PHONE_CODE_*") {
        Some(Step::Wrong)
    } else {
        None
    }
}

/// The data center a "see other" answer names: a number's account lives on one data center,
/// and its sign-in goes on there.
fn moved_to(e: &InvocationError) -> Option<i32> {
    match e {
        InvocationError::Rpc(rpc) if rpc.code == 303 => rpc.value.and_then(|dc| i32::try_from(dc).ok()),
        _ => None,
    }
}

/// A channel as looked up: how to reach it, its title, and the key its posts go by.
#[derive(Clone)]
struct Found {
    peer: PeerRef,
    title: String,
    /// The key itself, but a private channel's id (`-100<id>`) for one looked up by an invite
    /// link: its posts' links name the channel by id, `t.me/c/<id>/<post>`.
    key: String,
}

/// What a private channel the account isn't in says.
const NOT_JOINED: &str = "join that private channel in Telegram first: the launcher reads the private channels your account is in, and joins none";
/// What an invite link to a small group says: its posts have no channel's id or links.
const NOT_A_CHANNEL: &str = "that invite link opens a small group, not a channel: the launcher reads channels only";

impl Connection {
    /// The channel `key`, looked up once: a public channel's name, or a private channel's
    /// invite link or id ([`page::is_private`]).
    async fn channel(&self, key: &str) -> Result<(PeerRef, String), String> {
        self.found(key).await.map(|f| (f.peer, f.title))
    }

    async fn found(&self, key: &str) -> Result<Found, String> {
        if let Some(found) = lock(&self.channels).get(key) {
            return Ok(found.clone());
        }
        let peer = if let Some(hash) = key.strip_prefix('+') {
            self.invited(hash).await?
        } else if key.starts_with('-') {
            self.joined(key).await?
        } else {
            self.client.resolve_username(key).await.map_err(said)?.ok_or("no such channel on Telegram")?
        };
        let title = peer.name().unwrap_or(key).to_owned();
        let posts_key = match peer.id().bot_api_dialog_id() {
            Some(id) if page::is_private(key) => id.to_string(),
            _ => key.to_owned(),
        };
        let peer = peer.to_ref().await.map_err(said)?.ok_or("Telegram didn't say how to reach the channel")?;
        let found = Found { peer, title, key: posts_key.clone() };
        let mut channels = lock(&self.channels);
        channels.insert(key.to_owned(), found.clone());
        // Its posts' key finds it too, as a video's id names it by that.
        channels.entry(posts_key).or_insert_with(|| found.clone());
        Ok(found)
    }

    /// The private channel an invite link's `hash` opens, if the account is in it. Checking the
    /// link joins nothing.
    async fn invited(&self, hash: &str) -> Result<Peer, String> {
        let invite = tl::functions::messages::CheckChatInvite { hash: hash.to_owned() };
        let chat = match self.client.invoke(&invite).await.map_err(said)? {
            tl::enums::ChatInvite::Already(already) => already.chat,
            // A look in for a while, not a member: it is gone from the chats once that ends.
            tl::enums::ChatInvite::Peek(_) | tl::enums::ChatInvite::Invite(_) => return Err(NOT_JOINED.into()),
        };
        match Peer::from_raw(&self.client, chat) {
            // A supergroup has a channel's id and posts too.
            Peer::Group(group) if !group.is_megagroup() => Err(NOT_A_CHANNEL.into()),
            peer => Ok(peer),
        }
    }

    /// The private channel `key` (`-100<id>`), among the account's chats.
    async fn joined(&self, key: &str) -> Result<Peer, String> {
        let id = key.parse().ok().and_then(PeerId::from_bot_api_dialog_id).ok_or("that isn't a channel's id")?;
        let mut dialogs = self.client.iter_dialogs();
        while let Some(dialog) = dialogs.next().await.map_err(said)? {
            if dialog.peer.id() == id {
                return Ok(dialog.peer);
            }
        }
        Err(NOT_JOINED.into())
    }

    /// The video file of the post `number` of `channel`, from the ones asked for before unless
    /// `again`: Telegram's handle on a file works for a while only.
    async fn document(&self, channel: &str, number: u64, again: bool) -> Result<Option<Document>, String> {
        let key = (channel.to_owned(), number);
        if !again && let Some(found) = lock(&self.files).get(&key) {
            return Ok(Some(found.clone()));
        }
        let (peer, _) = self.channel(channel).await?;
        let id = i32::try_from(number).map_err(said)?;
        let found = self.client.get_messages_by_id(peer, &[id]).await.map_err(said)?;
        let document = found.into_iter().flatten().next().and_then(|message| match message.media() {
            Some(Media::Document(d)) if is_video(d.mime_type(), d.name(), d.duration()) => Some(d),
            _ => None,
        });
        if let Some(d) = &document {
            lock(&self.files).insert(key, d.clone());
        }
        Ok(document)
    }

    async fn password_step(&self) -> Result<Step, String> {
        let password: tl::types::account::Password =
            self.client.invoke(&tl::functions::account::GetPassword {}).await.map_err(said)?.into();
        let token = PasswordToken::new(password);
        let hint = token.hint().unwrap_or_default().to_owned();
        *lock(&self.password) = Some(token);
        Ok(Step::Password { hint })
    }

    async fn signed_in_name(&self) -> Result<Step, String> {
        let me = self.client.get_me().await.map_err(said)?;
        Ok(Step::SignedIn(name_of(me.first_name(), me.full_name(), me.username())))
    }

    /// Where an answer to the QR sign-in left it.
    async fn qr_answer(&self, answer: Result<tl::enums::auth::LoginToken, InvocationError>) -> Result<Qr, String> {
        use tl::enums::auth::LoginToken as Answer;
        match answer {
            // The newest link, always: a login token works for about 30 seconds, and the one
            // shown before may be dead.
            Ok(Answer::Token(token)) => Ok(Qr::Scan(qr_link(&token.token))),
            Ok(Answer::MigrateTo(to)) => {
                // The account is on another data center: the sign-in ends there, which is then
                // the session's home.
                let answer = self
                    .client
                    .invoke_in_dc(to.dc_id, &tl::functions::auth::ImportLoginToken { token: to.token })
                    .await;
                // A 2-step password is checked there too.
                if answer.as_ref().map_or_else(|e| e.is("SESSION_PASSWORD_NEEDED"), |_| true) {
                    self.session.home(to.dc_id);
                }
                Box::pin(self.qr_answer(answer)).await
            }
            Ok(Answer::Success(_)) => Ok(Qr::Done(self.signed_in_name().await?)),
            Err(e) if e.is("SESSION_PASSWORD_NEEDED") => Ok(Qr::Done(self.password_step().await?)),
            Err(e) => Err(said(e)),
        }
    }
}

/// The QR link for the login token `token`.
fn qr_link(token: &[u8]) -> String {
    format!("tg://login?token={}", base64url(token))
}

/// `bytes` in base64url without padding, as Telegram's QR links take it.
fn base64url(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        for i in 0..=chunk.len() {
            out.push(ABC[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

#[async_trait]
impl Account for Connection {
    async fn me(&self) -> Result<Option<String>, String> {
        if !self.client.is_authorized().await.map_err(said)? {
            return Ok(None);
        }
        match self.signed_in_name().await? {
            Step::SignedIn(name) => Ok(Some(name)),
            _ => Ok(None),
        }
    }

    async fn qr(&self) -> Result<Qr, String> {
        let ask = tl::functions::auth::ExportLoginToken {
            api_id: self.app.id,
            api_hash: self.app.hash.clone(),
            except_ids: Vec::new(),
        };
        let answer = self.client.invoke(&ask).await;
        self.qr_answer(answer).await
    }

    // Asked here, not with `Client::request_login_code`: that one panics on an answer of
    // success or of payment required.
    async fn send_code(&self, phone: &str) -> Result<Sent, String> {
        let ask = tl::functions::auth::SendCode {
            phone_number: phone.to_owned(),
            api_id: self.app.id,
            api_hash: self.app.hash.clone(),
            settings: tl::types::CodeSettings {
                allow_flashcall: false,
                current_number: false,
                allow_app_hash: false,
                allow_missed_call: false,
                allow_firebase: false,
                unknown_number: false,
                logout_tokens: None,
                token: None,
                app_sandbox: None,
            }
            .into(),
        };
        let mut answer = self.client.invoke(&ask).await;
        // The number's account is on another data center: the sign-in goes on there, which is
        // then the session's home.
        if let Some(dc) = answer.as_ref().err().and_then(moved_to) {
            let old = self.session.data().home_dc;
            self.session.home(dc);
            self.handle.disconnect_from_dc(old);
            answer = self.client.invoke(&ask).await;
        }
        // A new ask: the code sent before no longer works.
        *lock(&self.login) = None;
        match code_answer(answer.map_err(said)?) {
            CodeAnswer::Sent(hash) => {
                *lock(&self.login) = Some((phone.to_owned(), hash));
                Ok(Sent::Code)
            }
            CodeAnswer::SignedIn => Ok(Sent::Done(self.signed_in_name().await?)),
            CodeAnswer::SignUp => Err(NO_ACCOUNT.into()),
            CodeAnswer::Payment => Ok(Sent::PaymentRequired),
        }
    }

    // Asked here, not with `Client::sign_in`: that one says "invalid code" for a code that
    // expired too.
    async fn sign_in(&self, code: &str) -> Result<Step, String> {
        let Some((phone, hash)) = lock(&self.login).clone() else { return Err("send the code first".into()) };
        let ask = tl::functions::auth::SignIn {
            phone_number: phone,
            phone_code_hash: hash,
            phone_code: Some(code.to_owned()),
            email_verification: None,
        };
        let answer = self.client.invoke(&ask).await;
        // A wrong code, or Telegram offline, for example: the same code request takes another try.
        let step = match answer {
            Ok(tl::enums::auth::Authorization::Authorization(_)) => self.signed_in_name().await?,
            Ok(tl::enums::auth::Authorization::SignUpRequired(_)) => return Err(NO_ACCOUNT.into()),
            Err(e) if e.is("SESSION_PASSWORD_NEEDED") => self.password_step().await?,
            Err(e) => match code_problem(&e) {
                Some(Step::Wrong) => return Ok(Step::Wrong),
                Some(step) => step,
                None => return Err(said(e)),
            },
        };
        *lock(&self.login) = None;
        Ok(step)
    }

    async fn check_password(&self, password: &str) -> Result<Step, String> {
        let Some(token) = lock(&self.password).take() else { return Err("no password is asked for".into()) };
        match self.client.check_password(token, password.as_bytes()).await {
            Ok(me) => Ok(Step::SignedIn(name_of(me.first_name(), me.full_name(), me.username()))),
            // Each try takes new parameters from Telegram: they are good for one try only.
            Err(SignInError::InvalidPassword(_)) => {
                self.password_step().await?;
                Ok(Step::Wrong)
            }
            Err(e) => {
                let _ = self.password_step().await;
                Err(said(e))
            }
        }
    }

    async fn sign_out(&self) -> Result<(), String> {
        self.client.sign_out().await.map(|_| ()).map_err(said)
    }

    async fn posts(&self, channel: &str, before: Option<u64>, limit: usize) -> Result<Page, String> {
        let Found { peer, title, key } = self.found(channel).await?;
        let mut messages = self.client.iter_messages(peer).limit(limit);
        if let Some(before) = before {
            messages = messages.offset_id(i32::try_from(before).map_err(said)?);
        }
        let mut posts = Vec::new();
        while let Some(message) = messages.next().await.map_err(said)? {
            posts.push(post_of(&key, &message));
        }
        // Newest first from Telegram; oldest first as a web page lists them.
        posts.reverse();
        let before = if posts.len() == limit { posts.first().map(|p| p.number) } else { None };
        Ok(Page { title, picture: None, before, posts })
    }

    async fn post(&self, channel: &str, number: u64) -> Result<Option<Post>, String> {
        let Found { peer, key, .. } = self.found(channel).await?;
        let id = i32::try_from(number).map_err(said)?;
        let found = self.client.get_messages_by_id(peer, &[id]).await.map_err(said)?;
        Ok(found.into_iter().flatten().next().map(|m| post_of(&key, &m)))
    }

    async fn file(&self, channel: &str, number: u64) -> Result<Option<File>, String> {
        let document = self.document(channel, number, true).await?;
        Ok(document
            .map(|d| File { size: d.size().map(|s| s as u64), extension: extension_of(d.mime_type(), d.name()) }))
    }

    async fn piece(&self, channel: &str, number: u64, offset: u64) -> Result<Vec<u8>, String> {
        const PIECE: u64 = launcher_api::VIDEO_PIECE;
        if !offset.is_multiple_of(PIECE) {
            return Err(format!("a piece starts at a multiple of {PIECE} bytes"));
        }
        let index = i32::try_from(offset / PIECE).map_err(said)?;
        for again in [false, true] {
            let document = self.document(channel, number, again).await?.ok_or("the post has no video now")?;
            if document.size().is_some_and(|size| offset >= size as u64) {
                return Ok(Vec::new());
            }
            let mut pieces = self.client.iter_download(&document).chunk_size(PIECE as i32).skip_chunks(index);
            match pieces.next().await {
                Ok(piece) => return Ok(piece.unwrap_or_default()),
                // The handle on the file has expired: read the post again for a new one.
                Err(e) if !again && e.is("FILE_REFERENCE_*") => continue,
                Err(e) => return Err(said(e)),
            }
        }
        Err("Telegram keeps refusing the file".into())
    }

    async fn thumbnail(&self, channel: &str, number: u64) -> Result<Option<Vec<u8>>, String> {
        for again in [false, true] {
            let Some(document) = self.document(channel, number, again).await? else { return Ok(None) };
            let Some(thumb) = best_thumbnail(document.thumbs()) else { return Ok(None) };
            // The stripped one is in the message itself: no download.
            if let Some(bytes) = thumb.to_data() {
                return Ok(Some(bytes));
            }
            let thumb = Thumbnail { size: thumb, dc: Downloadable::dc_id(&document) };
            let mut chunks = self.client.iter_download(&thumb);
            let mut bytes = Vec::new();
            let refused = loop {
                match chunks.next().await {
                    Ok(Some(chunk)) => {
                        bytes.extend(chunk);
                        if bytes.len() > MAX_THUMBNAIL {
                            return Err("the thumbnail is too big".into());
                        }
                    }
                    Ok(None) => break None,
                    Err(e) => break Some(e),
                }
            };
            match refused {
                None => return Ok((!bytes.is_empty()).then_some(bytes)),
                // The handle on the file has expired: read the post again for a new one.
                Some(e) if !again && e.is("FILE_REFERENCE_*") => continue,
                Some(e) => return Err(said(e)),
            }
        }
        Err("Telegram keeps refusing the thumbnail".into())
    }

    async fn photo(&self, channel: &str, number: u64) -> Result<Option<Vec<u8>>, String> {
        let (peer, _) = self.channel(channel).await?;
        let id = i32::try_from(number).map_err(said)?;
        for again in [false, true] {
            // Each try reads the post again: the handle on the photo may have expired.
            let found = self.client.get_messages_by_id(peer, &[id]).await.map_err(said)?;
            let Some(Media::Photo(photo)) = found.into_iter().flatten().next().and_then(|m| m.media()) else {
                return Ok(None);
            };
            // A photo downloads at its biggest size.
            let mut chunks = self.client.iter_download(&photo);
            let mut bytes = Vec::new();
            let refused = loop {
                match chunks.next().await {
                    Ok(Some(chunk)) => {
                        bytes.extend(chunk);
                        if bytes.len() > MAX_THUMBNAIL {
                            return Err("the poster is too big".into());
                        }
                    }
                    Ok(None) => break None,
                    Err(e) => break Some(e),
                }
            };
            match refused {
                None => return Ok((!bytes.is_empty()).then_some(bytes)),
                Some(e) if !again && e.is("FILE_REFERENCE_*") => continue,
                Some(e) => return Err(said(e)),
            }
        }
        Err("Telegram keeps refusing the poster".into())
    }

    fn session(&self) -> Vec<u8> {
        self.session.write()
    }
}

/// The most bytes a thumbnail may have. Telegram's are a few dozen KiB.
const MAX_THUMBNAIL: usize = 4 * 1024 * 1024;

/// The thumbnail to show of a video's `thumbs`: the one with the most pixels of those Telegram
/// downloads (the `Size` and `Progressive` kinds). Only when there is none, the stripped one,
/// a small blurred copy in the message itself.
fn best_thumbnail(thumbs: Vec<PhotoSize>) -> Option<PhotoSize> {
    let pixels = |thumb: &PhotoSize| match thumb {
        PhotoSize::Size(s) => Some(i64::from(s.width) * i64::from(s.height)),
        PhotoSize::Progressive(s) => Some(i64::from(s.width) * i64::from(s.height)),
        _ => None,
    };
    let mut stripped = None;
    let mut best: Option<(i64, PhotoSize)> = None;
    for thumb in thumbs {
        match pixels(&thumb) {
            Some(p) if best.as_ref().is_none_or(|(b, _)| p > *b) => best = Some((p, thumb)),
            Some(_) => {}
            None if matches!(thumb, PhotoSize::Stripped(_)) && thumb.to_data().is_some_and(|d| !d.is_empty()) => {
                stripped.get_or_insert(thumb);
            }
            None => {}
        }
    }
    best.map(|(_, thumb)| thumb).or(stripped)
}

/// A video's thumbnail, downloaded from the data center that keeps the video: a `PhotoSize`
/// alone names none, and the download would ask the account's home first.
struct Thumbnail {
    size: PhotoSize,
    dc: Option<i32>,
}

impl Downloadable for Thumbnail {
    fn to_raw_input_location(&self) -> Option<tl::enums::InputFileLocation> {
        self.size.to_raw_input_location()
    }

    fn dc_id(&self) -> Option<i32> {
        self.dc
    }
}

/// The extensions of the files the Media Library plays, as the launcher's core lists them.
const VIDEO_EXTENSIONS: [&str; 9] = ["mp4", "m4v", "mkv", "webm", "mov", "avi", "ts", "mpg", "mpeg"];

/// The video extension of the file name `name`, lowercase: none when it has none.
fn video_extension(name: Option<&str>) -> Option<String> {
    let (_, extension) = name?.rsplit_once('.')?;
    let extension = extension.to_ascii_lowercase();
    VIDEO_EXTENSIONS.contains(&extension.as_str()).then_some(extension)
}

/// A video file's extension: its name's, else from its type.
fn extension_of(mime: Option<&str>, name: Option<&str>) -> String {
    if let Some(extension) = video_extension(name) {
        return extension;
    }
    match mime.and_then(|m| m.strip_prefix("video/")) {
        Some("x-matroska") => "mkv",
        Some("quicktime") => "mov",
        Some("webm") => "webm",
        Some("x-msvideo") => "avi",
        _ => "mp4",
    }
    .into()
}

/// A message as the web page's post: its text, date, links (hidden ones too), and its video,
/// if it is one.
fn post_of(channel: &str, message: &Message) -> Post {
    let number = u64::try_from(message.id()).unwrap_or_default();
    let text = message.text().to_owned();
    let video = match message.media() {
        Some(Media::Document(document)) if is_video(document.mime_type(), document.name(), document.duration()) => {
            Some(PostVideo {
                number,
                thumbnail: None,
                file: None,
                seconds: document.duration().map(|s| s.round() as u64),
                size: document.size().map(|s| s as u64),
                width: document.resolution().and_then(|(w, _)| u32::try_from(w).ok()).filter(|w| *w > 0),
                height: document.resolution().and_then(|(_, h)| u32::try_from(h).ok()).filter(|h| *h > 0),
                in_account: true,
                thumbnail_in_account: best_thumbnail(document.thumbs()).is_some(),
            })
        }
        _ => None,
    };
    let photo = matches!(message.media(), Some(Media::Photo(_)));
    // The links in the text, then the ones hidden behind words: those are entities, with their
    // address apart from the text.
    let mut links = page::links_in_text(&text);
    let mut channels = page::channels_in_text(&text);
    for entity in message.fmt_entities().into_iter().flatten() {
        if let tl::enums::MessageEntity::TextUrl(hidden) = entity {
            if let Some(link) = page::post_of_link(&hidden.url)
                && !links.contains(&link)
            {
                links.push(link);
            }
            page::add_channel(&mut channels, page::linked_channel(&hidden.url));
        }
    }
    Post {
        channel: channel.to_owned(),
        number,
        links,
        channels,
        text,
        posted: message.date().to_string(),
        videos: video.into_iter().collect(),
        photos: if photo { vec![number] } else { Vec::new() },
        album: message.grouped_id(),
        author: message.post_author().map(str::to_owned),
    }
}

/// A document that is a video: by its type, or by its length when it has no type.
/// Whether a file is a video: by its type, or by its name's extension. A film sent as a file
/// often has a type like `application/octet-stream`, and no length.
fn is_video(mime: Option<&str>, name: Option<&str>, seconds: Option<f64>) -> bool {
    match mime {
        Some(mime) if mime.starts_with("video/") => true,
        Some(_) => video_extension(name).is_some(),
        None => seconds.is_some() || video_extension(name).is_some(),
    }
}

/// The session: the home data center and the keys made with each data center, which are what
/// a later start needs. The peers and the update state live in memory only.
struct Kept(Mutex<SessionData>);

/// The session as kept in the file.
#[derive(Serialize, Deserialize)]
#[serde(crate = "launcher_api::serde")]
struct KeptFile {
    home: i32,
    dcs: Vec<KeptDc>,
}

#[derive(Serialize, Deserialize)]
#[serde(crate = "launcher_api::serde")]
struct KeptDc {
    id: i32,
    ipv4: SocketAddrV4,
    ipv6: SocketAddrV6,
    /// The key, in hex.
    key: Option<String>,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<[u8; 256]> {
    let mut key = [0u8; 256];
    if text.len() != 512 {
        return None;
    }
    for (i, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(key)
}

impl Kept {
    fn new() -> Self {
        Self(Mutex::new(SessionData::default()))
    }

    fn read(bytes: &[u8]) -> Result<Self, String> {
        let file: KeptFile =
            serde_json::from_slice(bytes).map_err(|e| format!("the session file doesn't read: {e}"))?;
        let mut data = SessionData { home_dc: file.home, ..SessionData::default() };
        for dc in file.dcs {
            let auth_key = dc.key.as_deref().and_then(unhex);
            data.dc_options.insert(dc.id, DcOption { id: dc.id, ipv4: dc.ipv4, ipv6: dc.ipv6, auth_key });
        }
        Ok(Self(Mutex::new(data)))
    }

    fn write(&self) -> Vec<u8> {
        let data = self.data();
        let mut dcs: Vec<KeptDc> = data
            .dc_options
            .values()
            .map(|dc| KeptDc { id: dc.id, ipv4: dc.ipv4, ipv6: dc.ipv6, key: dc.auth_key.as_ref().map(|k| hex(k)) })
            .collect();
        dcs.sort_by_key(|dc| dc.id);
        serde_json::to_vec(&KeptFile { home: data.home_dc, dcs }).unwrap_or_default()
    }

    fn data(&self) -> MutexGuard<'_, SessionData> {
        lock(&self.0)
    }

    fn home(&self, dc: i32) {
        self.data().home_dc = dc;
    }
}

/// The session's lock can't be poisoned for good: [`lock`] takes it back.
#[derive(Debug)]
pub struct NoError;

impl std::fmt::Display for NoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("no error")
    }
}

impl std::error::Error for NoError {}

type Done<'a, T> = grammers_client::session::BoxFuture<'a, Result<T, NoError>>;

impl Session for Kept {
    type Error = NoError;

    fn home_dc_id(&self) -> Result<i32, NoError> {
        Ok(self.data().home_dc)
    }

    fn set_home_dc_id(&self, dc_id: i32) -> Done<'_, ()> {
        self.home(dc_id);
        Box::pin(async { Ok(()) })
    }

    fn dc_option(&self, dc_id: i32) -> Result<Option<DcOption>, NoError> {
        Ok(self.data().dc_options.get(&dc_id).cloned())
    }

    fn set_dc_option(&self, dc_option: &DcOption) -> Done<'_, ()> {
        self.data().dc_options.insert(dc_option.id, dc_option.clone());
        Box::pin(async { Ok(()) })
    }

    fn peer(&self, peer: PeerId) -> Done<'_, Option<PeerInfo>> {
        let found = self.data().peer_infos.get(&peer).cloned();
        Box::pin(async move { Ok(found) })
    }

    fn cache_peer(&self, peer: PeerInfo) -> Done<'_, ()> {
        let mut data = self.data();
        let peers: &mut HashMap<PeerId, PeerInfo> = &mut data.peer_infos;
        peers.entry(peer.id()).or_insert_with(|| peer.clone()).extend_info(&peer);
        Box::pin(async { Ok(()) })
    }

    fn updates_state(&self) -> Done<'_, UpdatesState> {
        let state = self.data().updates_state.clone();
        Box::pin(async move { Ok(state) })
    }

    fn set_update_state(&self, update: UpdateState) -> Done<'_, ()> {
        let mut data = self.data();
        let state = &mut data.updates_state;
        match update {
            UpdateState::All(all) => *state = all,
            UpdateState::Primary { pts, date, seq } => {
                state.pts = pts;
                state.date = date;
                state.seq = seq;
            }
            UpdateState::Secondary { qts } => state.qts = qts,
            UpdateState::Channel { id, pts } => {
                state.channels.retain(|c| c.id != id);
                state.channels.push(ChannelState { id, pts });
            }
        }
        Box::pin(async { Ok(()) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_kept_session_reads_back_with_its_home_and_keys() {
        let kept = Kept::new();
        let mut dc = kept.dc_option(2).unwrap().unwrap();
        dc.auth_key = Some([7; 256]);
        kept.set_dc_option(&dc).await.unwrap();
        kept.home(2);

        let again = Kept::read(&kept.write()).unwrap();
        assert_eq!(again.home_dc_id().unwrap(), 2);
        assert_eq!(again.dc_option(2).unwrap().unwrap().auth_key, Some([7; 256]));
        assert_eq!(again.dc_option(1).unwrap().unwrap().auth_key, None);
    }

    fn refused(code: i32, name: &str, value: Option<u32>) -> InvocationError {
        InvocationError::Rpc(grammers_client::sender::RpcError { code, name: name.into(), value, caused_by: None })
    }

    #[test]
    fn a_code_request_s_answer_says_sent_signed_in_no_account_or_payment() {
        use tl::enums::auth::{Authorization, SentCode};
        let sent = SentCode::Code(tl::types::auth::SentCode {
            r#type: tl::types::auth::SentCodeTypeApp { length: 5 }.into(),
            phone_code_hash: "hash".into(),
            next_type: None,
            timeout: None,
        });
        assert_eq!(code_answer(sent), CodeAnswer::Sent("hash".into()));

        let signed_in = Authorization::Authorization(tl::types::auth::Authorization {
            setup_password_required: false,
            otherwise_relogin_days: None,
            tmp_sessions: None,
            future_auth_token: None,
            user: tl::types::UserEmpty { id: 1 }.into(),
        });
        let success = SentCode::Success(tl::types::auth::SentCodeSuccess { authorization: signed_in });
        assert_eq!(code_answer(success), CodeAnswer::SignedIn);

        let sign_up =
            Authorization::SignUpRequired(tl::types::auth::AuthorizationSignUpRequired { terms_of_service: None });
        let success = SentCode::Success(tl::types::auth::SentCodeSuccess { authorization: sign_up });
        assert_eq!(code_answer(success), CodeAnswer::SignUp);

        let payment = SentCode::PaymentRequired(tl::types::auth::SentCodePaymentRequired {
            store_product: "product".into(),
            phone_code_hash: "hash".into(),
            support_email_address: String::new(),
            support_email_subject: String::new(),
            premium_days: 0,
            currency: "USD".into(),
            amount: 100,
        });
        assert_eq!(code_answer(payment), CodeAnswer::Payment);
    }

    #[test]
    fn an_expired_code_is_told_from_a_wrong_one() {
        assert_eq!(code_problem(&refused(400, "PHONE_CODE_EXPIRED", None)), Some(Step::Expired));
        assert_eq!(code_problem(&refused(400, "PHONE_CODE_INVALID", None)), Some(Step::Wrong));
        assert_eq!(code_problem(&refused(400, "PHONE_CODE_EMPTY", None)), Some(Step::Wrong));
        assert_eq!(code_problem(&refused(420, "FLOOD_WAIT", Some(30))), None, "not the code's problem");
    }

    #[test]
    fn a_see_other_answer_names_the_data_center_to_go_on_at() {
        assert_eq!(moved_to(&refused(303, "PHONE_MIGRATE", Some(4))), Some(4));
        assert_eq!(moved_to(&refused(400, "PHONE_NUMBER_INVALID", None)), None);
        assert_eq!(moved_to(&refused(303, "PHONE_MIGRATE", None)), None, "no data center named");
    }

    #[test]
    fn a_qr_link_is_base64url_with_no_padding() {
        assert_eq!(base64url(b""), "");
        assert_eq!(base64url(b"f"), "Zg");
        assert_eq!(base64url(b"fo"), "Zm8");
        assert_eq!(base64url(b"foo"), "Zm9v");
        assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
        assert_eq!(qr_link(b"foo"), "tg://login?token=Zm9v");
    }

    #[test]
    fn a_video_file_s_extension_comes_from_its_name_else_its_type() {
        assert_eq!(extension_of(Some("video/mp4"), None), "mp4");
        assert_eq!(extension_of(Some("video/x-matroska"), None), "mkv");
        assert_eq!(extension_of(Some("video/quicktime"), None), "mov");
        assert_eq!(extension_of(Some("video/3gpp"), None), "mp4");
        assert_eq!(extension_of(None, None), "mp4");
        assert_eq!(extension_of(Some("application/octet-stream"), Some("Film.2024.MKV")), "mkv");
        assert_eq!(extension_of(Some("video/mp4"), Some("notes.txt")), "mp4", "a name that isn't a video's");
    }

    /// A video's document, with `thumbs`, as Telegram sends it in a message.
    fn video_with(thumbs: Vec<tl::enums::PhotoSize>) -> Document {
        let document = tl::types::Document {
            id: 1,
            access_hash: 2,
            file_reference: vec![3],
            date: 0,
            mime_type: "video/mp4".into(),
            size: 1_000,
            thumbs: Some(thumbs),
            video_thumbs: None,
            dc_id: 4,
            attributes: Vec::new(),
        };
        Document::from_raw_media(tl::types::MessageMediaDocument {
            nopremium: false,
            spoiler: false,
            video: true,
            round: false,
            voice: false,
            document: Some(document.into()),
            alt_documents: None,
            video_cover: None,
            video_timestamp: None,
            ttl_seconds: None,
        })
    }

    fn sized(kind: &str, w: i32, h: i32) -> tl::enums::PhotoSize {
        tl::types::PhotoSize { r#type: kind.into(), w, h, size: w * h / 10 }.into()
    }

    fn stripped() -> tl::enums::PhotoSize {
        tl::types::PhotoStrippedSize { r#type: "i".into(), bytes: vec![1, 40, 30, 9, 9] }.into()
    }

    fn picked(thumbs: Vec<tl::enums::PhotoSize>) -> Option<PhotoSize> {
        best_thumbnail(video_with(thumbs).thumbs())
    }

    #[test]
    fn a_video_s_thumbnail_is_its_biggest_downloadable_one() {
        let best = picked(vec![stripped(), sized("s", 90, 50), sized("m", 320, 180), sized("x", 200, 112)]);
        assert!(matches!(&best, Some(PhotoSize::Size(s)) if (s.width, s.height) == (320, 180)), "{best:?}");

        let progressive =
            tl::types::PhotoSizeProgressive { r#type: "y".into(), w: 640, h: 360, sizes: vec![1_000, 9_000] };
        let best = picked(vec![sized("m", 320, 180), progressive.into()]);
        assert!(matches!(&best, Some(PhotoSize::Progressive(s)) if s.width == 640), "{best:?}");
        let best = best.unwrap();
        assert!(best.to_data().is_none() && best.to_raw_input_location().is_some(), "it downloads");
    }

    #[test]
    fn the_stripped_thumbnail_is_taken_only_when_no_bigger_one_exists() {
        let best = picked(vec![stripped()]);
        assert!(matches!(best, Some(PhotoSize::Stripped(_))), "{best:?}");
        let jpeg = best.unwrap().to_data().unwrap();
        assert_eq!(&jpeg[..2], [0xFF, 0xD8], "a JPEG, made from the message's bytes");

        let broken = tl::types::PhotoStrippedSize { r#type: "i".into(), bytes: vec![0, 1] };
        assert!(picked(vec![broken.into()]).is_none(), "bytes that make no JPEG");
        let empty = tl::types::PhotoSizeEmpty { r#type: "s".into() };
        assert!(picked(vec![empty.into()]).is_none());
        assert!(picked(Vec::new()).is_none());
    }

    #[test]
    fn a_thumbnail_downloads_from_the_video_s_data_center() {
        let document = video_with(vec![sized("m", 320, 180)]);
        let thumb = Thumbnail { size: best_thumbnail(document.thumbs()).unwrap(), dc: Downloadable::dc_id(&document) };
        assert_eq!(thumb.dc_id(), Some(4));
        let Some(tl::enums::InputFileLocation::InputDocumentFileLocation(at)) = thumb.to_raw_input_location() else {
            panic!("a document's thumbnail")
        };
        assert_eq!((at.id, at.thumb_size.as_str()), (1, "m"));
    }

    #[test]
    fn a_film_sent_as_a_file_is_a_video_by_its_name() {
        assert!(is_video(Some("video/mp4"), None, None));
        assert!(is_video(Some("application/octet-stream"), Some("Film.2024.1080p.mkv"), None));
        assert!(is_video(Some("application/x-matroska"), Some("film.avi"), None));
        assert!(!is_video(Some("application/pdf"), Some("book.pdf"), None));
        assert!(!is_video(Some("application/zip"), None, Some(5.0)), "a type that says it isn't one");
        assert!(is_video(None, None, Some(95.0)));
        assert!(is_video(None, Some("clip.webm"), None));
        assert!(!is_video(None, Some("song.mp3"), None));
    }
}

/// Live tests against Telegram's servers. Each variable's name starts with the product's prefix
/// (`[env] prefix` in `brand.toml`, read through [`launcher_api::brand::env`]). They skip unless
/// `<prefix>TELEGRAM_TESTS` is set, and read what they need only from environment variables
/// the player sets:
///
/// - `<prefix>TELEGRAM_API_ID` and `<prefix>TELEGRAM_API_HASH`: an app from my.telegram.org.
/// - `<prefix>TELEGRAM_SESSION` (optional): the text of a kept session, `account/session.json`
///   in the plugin's data folder. Without it, the channel test skips.
/// - `<prefix>TELEGRAM_CHANNEL` (optional): a public channel's name; `telegram` by default.
///
/// They never sign in and never send a code, and print no value of these variables.
#[cfg(test)]
mod live {
    use super::*;
    use launcher_api::brand::env;

    /// The app, when the live tests are on; `None` skips the test.
    fn app() -> Option<App> {
        let (on, id, hash) = (env("TELEGRAM_TESTS"), env("TELEGRAM_API_ID"), env("TELEGRAM_API_HASH"));
        if std::env::var_os(&on).is_none() {
            eprintln!("SKIPPED: set {on}=1 and the app's variables to talk to Telegram");
            return None;
        }
        let value = std::env::var(&id).unwrap_or_else(|_| panic!("{id} is set"));
        let value = value.trim().parse().unwrap_or_else(|_| panic!("{id} is a number"));
        let hash_value = std::env::var(&hash).unwrap_or_else(|_| panic!("{hash} is set"));
        Some(App { id: value, hash: hash_value.trim().to_owned() })
    }

    /// The link of a QR ask: the test fails when Telegram signs in with no scan.
    async fn link(account: &dyn Account) -> String {
        match account.qr().await {
            Ok(Qr::Scan(link)) => link,
            Ok(Qr::Done(_)) => panic!("a new connection signed in with no scan"),
            Err(e) => panic!("no QR link: {e}"),
        }
    }

    #[tokio::test]
    async fn live_a_new_connection_is_signed_out_and_gets_a_qr_link() {
        let Some(app) = app() else { return };
        let account = Mtproto.connect(&app, None).unwrap_or_else(|e| panic!("could not connect: {e}"));
        let me = account.me().await.unwrap_or_else(|e| panic!("Telegram didn't answer: {e}"));
        assert!(me.is_none(), "a new connection is signed out");

        let first = link(account.as_ref()).await;
        assert!(first.starts_with("tg://login?token="), "a login link");
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        let second = link(account.as_ref()).await;
        assert!(second.starts_with("tg://login?token="), "a login link");
        // Whether Telegram gives a new token for each ask: the popup shows the newest either way.
        eprintln!("a second ask gave a new link: {}", first != second);
    }

    #[tokio::test]
    async fn live_a_kept_session_reads_a_channel_and_a_piece_of_its_newest_video() {
        let Some(app) = app() else { return };
        let (session_var, channel_var) = (env("TELEGRAM_SESSION"), env("TELEGRAM_CHANNEL"));
        let Ok(session) = std::env::var(&session_var) else {
            eprintln!("SKIPPED: set {session_var} to read a channel through an account");
            return;
        };
        let channel = std::env::var(&channel_var).unwrap_or_else(|_| "telegram".into());
        let channel =
            page::channel_name(channel.trim()).unwrap_or_else(|_| panic!("{channel_var} is a channel's name"));
        let account =
            Mtproto.connect(&app, Some(session.as_bytes())).unwrap_or_else(|e| panic!("the session doesn't read: {e}"));
        let me = account.me().await.unwrap_or_else(|e| panic!("Telegram didn't answer: {e}"));
        assert!(me.is_some(), "the session is signed in");

        let page = account.posts(&channel, None, 20).await.unwrap_or_else(|e| panic!("no posts: {e}"));
        assert!(!page.title.is_empty(), "the channel has a title");
        assert!(!page.posts.is_empty(), "the channel has posts");
        assert!(page.posts.windows(2).all(|w| w[0].number < w[1].number), "oldest first");

        let Some(video) = page.posts.iter().rev().flat_map(|p| p.videos.iter()).next() else {
            eprintln!("no video in the newest 20 posts: the file and its piece are not checked");
            return;
        };
        let file = account.file(&channel, video.number).await.unwrap_or_else(|e| panic!("no file: {e}"));
        let file = file.expect("the post's video has a file");
        assert!(!file.extension.is_empty());
        let piece = account.piece(&channel, video.number, 0).await.unwrap_or_else(|e| panic!("no piece: {e}"));
        assert!(!piece.is_empty(), "the first piece has bytes");
        if let Some(size) = file.size {
            assert_eq!(piece.len() as u64, size.min(launcher_api::VIDEO_PIECE), "a whole first piece");
        }
    }
}
