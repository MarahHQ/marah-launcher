//! What the plugin asks of a Telegram account: the sign-in steps. [`crate::mtproto`] talks to
//! Telegram; the tests put a fake in its place ([`crate::TelegramChannels::with_telegram`]).

use std::sync::Arc;

use launcher_api::async_trait;

use crate::page::{Page, Post};

/// The app the player made on my.telegram.org: every sign-in names one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    pub id: i32,
    pub hash: String,
}

/// Where a sign-in step left the account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Signed in, as the account with this name.
    SignedIn(String),
    /// The account has a 2-step password, with this hint ("" for none).
    Password { hint: String },
    /// The code or the password typed is wrong.
    Wrong,
    /// The code typed has expired: a new code is needed.
    Expired,
}

/// What Telegram did when asked to send a code to a phone number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sent {
    /// It sent a code to the account's Telegram app.
    Code,
    /// It sent no code, as the step is done already: signed in, for example.
    Done(Step),
    /// It asks for a payment before it sends a code to this number.
    PaymentRequired,
}

/// Where the QR sign-in is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Qr {
    /// Show this link as the QR code, until the next ask.
    Scan(String),
    /// The phone accepted the code.
    Done(Step),
}

/// The file of a post's video, as read through the account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub size: Option<u64>,
    /// Its extension, from its type: "mp4" when the type says none.
    pub extension: String,
}

/// A connection to Telegram as one session.
#[async_trait]
pub trait Account: Send + Sync {
    /// The signed-in account's name; `None` when the session isn't signed in.
    async fn me(&self) -> Result<Option<String>, String>;
    /// The QR sign-in: the link to show now, or the end of the sign-in. Ask again every few
    /// seconds while the code shows.
    async fn qr(&self) -> Result<Qr, String>;
    /// Asks Telegram to send a code to the account of `phone`. A new ask makes the code sent
    /// before stop working.
    async fn send_code(&self, phone: &str) -> Result<Sent, String>;
    /// Signs in with the code Telegram sent: after [`Account::send_code`].
    async fn sign_in(&self, code: &str) -> Result<Step, String>;
    /// Signs in with the 2-step password: after a [`Step::Password`].
    async fn check_password(&self, password: &str) -> Result<Step, String>;
    async fn sign_out(&self) -> Result<(), String>;
    /// Up to `limit` posts of `channel`, older than the post `before` (`None`: the newest), as a
    /// web page lists them: oldest first, with `before` set when older posts are left. Its
    /// videos are [`crate::page::PostVideo::in_account`].
    async fn posts(&self, channel: &str, before: Option<u64>, limit: usize) -> Result<Page, String>;
    /// The post `number` of `channel`; `None` when there is none.
    async fn post(&self, channel: &str, number: u64) -> Result<Option<Post>, String>;
    /// The video file of the post `number` of `channel`; `None` when the post has no video.
    async fn file(&self, channel: &str, number: u64) -> Result<Option<File>, String>;
    /// The piece of that file from `offset`, a multiple of [`launcher_api::VIDEO_PIECE`], at
    /// most that long: empty past the end.
    async fn piece(&self, channel: &str, number: u64, offset: u64) -> Result<Vec<u8>, String>;
    /// The bytes of the thumbnail of the video of the post `number` of `channel`, a JPEG;
    /// `None` when the post has no video or the video has no thumbnail.
    async fn thumbnail(&self, channel: &str, number: u64) -> Result<Option<Vec<u8>>, String>;
    /// The bytes of the photo of the post `number` of `channel`, at its biggest size, a JPEG;
    /// `None` when the post has no photo. The default has none.
    async fn photo(&self, _channel: &str, _number: u64) -> Result<Option<Vec<u8>>, String> {
        Ok(None)
    }
    /// What a later start needs to be signed in without the steps: the keys of the session.
    fn session(&self) -> Vec<u8>;
}

/// Makes the connections.
pub trait Telegram: Send + Sync {
    /// A connection as the app `app`, from a kept `session`, or a new one for `None`.
    fn connect(&self, app: &App, session: Option<&[u8]>) -> Result<Arc<dyn Account>, String>;
}
