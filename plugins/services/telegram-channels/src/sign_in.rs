//! The player's Telegram account: the "Telegram account" block on the plugin's page, and the
//! sign-in popup.
//!
//! **Sign in** opens the popup on a QR code, which the player scans with Telegram on a phone.
//! The popup can go to the phone number instead: Telegram sends a code to the player's
//! Telegram app, and an account with a 2-step password asks for it last. A code that expired
//! says so, and **Send a new code** asks Telegram for another one for the same number. The account's task
//! asks Telegram every [`QR_POLL`] whether the code was scanned.
//!
//! A sign-in keeps its session in the plugin's data folder, in [`SESSION`], which only the
//! player's own account can read; backups leave it out. The next start reads it and asks
//! Telegram whose it is. The phone number, the code and the password are kept nowhere.

use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use launcher_api::serde_json::Value;
use launcher_api::{
    ActionStyle, BlockRow, Dialog, DialogButton, DialogInput, Order, PluginError, PluginResult, RelPath, SLOTS_CHANGED,
    SlotContent, SlotItem, Tone,
};
use tokio::sync::Notify;

use crate::Channels;
use crate::account::{Account, App, Qr, Sent, Step, Telegram};

/// Where the session is kept, in the plugin's data folder.
pub const SESSION: &str = "account/session.json";
/// How often the account's task asks whether the QR code was scanned.
pub const QR_POLL: Duration = Duration::from_secs(3);
/// How long the QR code shows before the popup closes: the player may have left the page.
pub const QR_SHOWS: Duration = Duration::from_secs(5 * 60);
/// How long a read or a download waits for the kept session to be read at the start.
const RESTORE_WAIT: Duration = Duration::from_secs(30);

/// The actions of the block and of the popup.
pub const SIGN_IN: &str = "account.sign-in";
pub const SIGN_OUT: &str = "account.sign-out";
pub const USE_PHONE: &str = "account.use-phone";
pub const USE_QR: &str = "account.use-qr";
pub const PHONE: &str = "account.phone";
pub const CODE: &str = "account.code";
pub const NEW_CODE: &str = "account.new-code";
pub const PASSWORD: &str = "account.password";
pub const CLOSE: &str = "account.close";

/// Where the popup is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Stage {
    /// No popup.
    #[default]
    Closed,
    /// The QR code: its link, once Telegram gave one.
    Qr(Option<String>),
    /// The phone number to type.
    Phone,
    /// The code Telegram sent to the account of this phone number.
    Code(String),
    /// The 2-step password, with its hint.
    Password(String),
}

/// The account as the plugin knows it.
pub(crate) struct AccountState {
    telegram: Arc<dyn Telegram>,
    stage: Stage,
    /// The last step's problem, for the popup.
    problem: String,
    /// The connection of the sign-in in progress, or of the account signed in.
    account: Option<Arc<dyn Account>>,
    /// The signed-in account's name.
    me: Option<String>,
}

impl AccountState {
    pub(crate) fn new(telegram: Arc<dyn Telegram>) -> Self {
        Self { telegram, stage: Stage::Closed, problem: String::new(), account: None, me: None }
    }
}

fn lock(state: &Mutex<AccountState>) -> std::sync::MutexGuard<'_, AccountState> {
    state.lock().unwrap_or_else(|p| p.into_inner())
}

impl Channels {
    /// The signed-in account's connection, if any: channels are read through it.
    pub(crate) fn signed_in(&self) -> Option<Arc<dyn Account>> {
        let state = lock(&self.account);
        state.me.as_ref().and(state.account.clone())
    }

    /// [`Channels::signed_in`], once the kept session is read: a read or a download at the start
    /// waits for it, for at most [`RESTORE_WAIT`].
    pub(crate) async fn account(&self) -> Option<Arc<dyn Account>> {
        let mut restored = self.restored.subscribe();
        let _ = tokio::time::timeout(RESTORE_WAIT, restored.wait_for(|done| *done)).await;
        self.signed_in()
    }
}

fn session_path() -> RelPath {
    RelPath::new(SESSION).expect("the session's path is valid")
}

/// The account's task: at the start it reads the kept session, then, each time it is woken,
/// it asks Telegram every [`QR_POLL`] whether the QR code was scanned, while the code shows. It
/// ends when the plugin shuts down.
pub(crate) async fn account_task(channels: Weak<Channels>, wake: Arc<Notify>) {
    if let Some(channels) = channels.upgrade() {
        channels.restore().await;
        channels.restored.send_replace(true);
    }
    loop {
        wake.notified().await;
        let asks = QR_SHOWS.as_secs() / QR_POLL.as_secs();
        for _ in 0..asks {
            let Some(channels) = channels.upgrade() else { return };
            if !channels.qr_step().await {
                break;
            }
            drop(channels);
            let _ = tokio::time::timeout(QR_POLL, wake.notified()).await;
        }
        if let Some(channels) = channels.upgrade() {
            channels.qr_closed();
        }
    }
}

impl Channels {
    /// The app the player set, when both its fields are filled in.
    async fn app(&self) -> Option<App> {
        let settings = self.settings().await;
        let hash = settings.app_hash.trim();
        match settings.app_id {
            Some(id) if id > 0 && !hash.is_empty() => Some(App { id, hash: hash.to_owned() }),
            _ => None,
        }
    }

    fn account_changed(&self) {
        if let Err(e) = self.ctx.events().publish(SLOTS_CHANGED, Value::Null) {
            self.ctx.log().warn(&format!("could not tell the core the account changed: {e}"));
        }
    }

    /// Reads the kept session, and asks Telegram whose it is. A session Telegram no longer
    /// knows is removed.
    async fn restore(&self) {
        let Some(app) = self.app().await else { return };
        let Ok(session) = self.ctx.storage().read(&session_path()).await else { return };
        let telegram = lock(&self.account).telegram.clone();
        let account = match telegram.connect(&app, Some(&session)) {
            Ok(account) => account,
            Err(e) => {
                self.ctx.log().warn(&format!("could not read the Telegram session: {e}"));
                return;
            }
        };
        match account.me().await {
            Ok(Some(name)) => {
                let mut state = lock(&self.account);
                state.account = Some(account);
                state.me = Some(name);
            }
            Ok(None) => {
                self.ctx.log().info("the kept Telegram session is signed out: it is removed");
                let _ = self.ctx.storage().remove(&session_path()).await;
            }
            // Offline, for example: the next start tries again.
            Err(e) => self.ctx.log().warn(&format!("could not check the Telegram session: {e}")),
        }
        self.account_changed();
    }

    /// The QR code stops showing: it showed for [`QR_SHOWS`], or the sign-in left it.
    fn qr_closed(&self) {
        let mut state = lock(&self.account);
        if matches!(state.stage, Stage::Qr(_)) {
            state.stage = Stage::Closed;
            state.problem.clear();
            drop(state);
            self.account_changed();
        }
    }

    /// One ask of the QR sign-in, while its code shows. `false` when the code no longer shows.
    async fn qr_step(&self) -> bool {
        let account = {
            let state = lock(&self.account);
            if !matches!(state.stage, Stage::Qr(_)) {
                return false;
            }
            state.account.clone()
        };
        let Some(account) = account else { return false };
        let asked = account.qr().await;
        let changed = {
            let mut state = lock(&self.account);
            // The player closed the popup, or went to the phone number, while Telegram answered.
            if !matches!(state.stage, Stage::Qr(_)) {
                return false;
            }
            // The popup changes only when the link or the problem does.
            match &asked {
                Ok(Qr::Scan(link)) => {
                    let now = Stage::Qr(Some(link.clone()));
                    let changed = state.stage != now || !state.problem.is_empty();
                    state.stage = now;
                    state.problem.clear();
                    changed
                }
                Ok(Qr::Done(_)) => true,
                Err(e) => {
                    let problem = format!("Telegram didn't answer: {e}");
                    let changed = state.problem != problem;
                    state.problem = problem;
                    changed
                }
            }
        };
        let shows = match asked {
            Ok(Qr::Done(step)) => {
                self.step_done(account, step).await;
                false
            }
            _ => true,
        };
        if changed {
            self.account_changed();
        }
        shows
    }

    /// Acts on where a step left the account `account`.
    async fn step_done(&self, account: Arc<dyn Account>, step: Step) {
        match step {
            Step::SignedIn(name) => {
                if let Err(e) = self.ctx.storage().write_private(&session_path(), &account.session()).await {
                    self.ctx.log().warn(&format!("could not keep the Telegram session: {e}"));
                }
                let mut state = lock(&self.account);
                state.stage = Stage::Closed;
                state.problem.clear();
                state.account = Some(account);
                state.me = Some(name);
                drop(state);
                // Channels read through the account now: one that failed on the web, such as
                // one that hides its page, goes at once.
                self.tried.lock().unwrap_or_else(|p| p.into_inner()).clear();
                self.wake.notify_one();
            }
            Step::Password { hint } => {
                let mut state = lock(&self.account);
                state.stage = Stage::Password(hint);
                state.problem.clear();
            }
            Step::Wrong => {
                let mut state = lock(&self.account);
                state.problem = match state.stage {
                    Stage::Password(_) => "That password is wrong. Try again.".into(),
                    _ => "That code is wrong. Try again.".into(),
                };
            }
            // Telegram no longer takes this code, nor any other for its request.
            Step::Expired => {
                lock(&self.account).problem = "That code has expired. Choose Send a new code.".into();
            }
        }
    }

    /// Runs an action of the block or the popup; `None` when `action` isn't one of them.
    pub(crate) async fn account_action(&self, action: &str, args: &Value) -> Option<PluginResult<()>> {
        let typed = args.get("text").and_then(Value::as_str).unwrap_or_default().trim().to_owned();
        let result = match action {
            SIGN_IN => self.start_sign_in().await,
            USE_PHONE => {
                self.go_to(Stage::Phone);
                Ok(())
            }
            USE_QR => {
                self.go_to(Stage::Qr(None));
                self.account_wake.notify_one();
                Ok(())
            }
            CLOSE => {
                let mut state = lock(&self.account);
                state.stage = Stage::Closed;
                state.problem.clear();
                // A sign-in left half way keeps no connection.
                if state.me.is_none() {
                    state.account = None;
                }
                Ok(())
            }
            PHONE => self.send_code(typed).await,
            NEW_CODE => {
                let stage = lock(&self.account).stage.clone();
                match stage {
                    Stage::Code(phone) => self.send_code(phone).await,
                    _ => Err(PluginError::InvalidInput("no code was sent".into())),
                }
            }
            CODE | PASSWORD => self.check(action, typed).await,
            SIGN_OUT => self.sign_out().await,
            _ => return None,
        };
        self.account_changed();
        Some(result)
    }

    fn go_to(&self, stage: Stage) {
        let mut state = lock(&self.account);
        state.stage = stage;
        state.problem.clear();
    }

    async fn start_sign_in(&self) -> PluginResult<()> {
        let app = self.app().await.ok_or_else(|| {
            PluginError::InvalidInput("Fill in App ID and App hash first, from my.telegram.org".into())
        })?;
        let telegram = lock(&self.account).telegram.clone();
        let account = telegram.connect(&app, None).map_err(PluginError::Network)?;
        let mut state = lock(&self.account);
        state.account = Some(account);
        state.me = None;
        state.stage = Stage::Qr(None);
        state.problem.clear();
        drop(state);
        self.account_wake.notify_one();
        Ok(())
    }

    fn pending(&self) -> PluginResult<Arc<dyn Account>> {
        lock(&self.account).account.clone().ok_or_else(|| PluginError::InvalidInput("no sign-in is in progress".into()))
    }

    async fn send_code(&self, phone: String) -> PluginResult<()> {
        if phone.is_empty() {
            lock(&self.account).problem = "Type your phone number first.".into();
            return Ok(());
        }
        let account = self.pending()?;
        match account.send_code(&phone).await {
            Ok(Sent::Code) => self.go_to(Stage::Code(phone)),
            Ok(Sent::Done(step)) => self.step_done(account, step).await,
            Ok(Sent::PaymentRequired) => {
                lock(&self.account).problem =
                    "Telegram asks for a payment to send a code to this number. Sign in with the QR code instead."
                        .into();
            }
            Err(e) => lock(&self.account).problem = format!("Telegram refused the number: {e}"),
        }
        Ok(())
    }

    async fn check(&self, action: &str, typed: String) -> PluginResult<()> {
        if typed.is_empty() {
            lock(&self.account).problem =
                if action == CODE { "Type the code first." } else { "Type the password first." }.into();
            return Ok(());
        }
        let account = self.pending()?;
        let step = if action == CODE { account.sign_in(&typed).await } else { account.check_password(&typed).await };
        match step {
            Ok(step) => self.step_done(account, step).await,
            Err(e) => lock(&self.account).problem = format!("Telegram refused the sign-in: {e}"),
        }
        Ok(())
    }

    async fn sign_out(&self) -> PluginResult<()> {
        let account = {
            let mut state = lock(&self.account);
            state.me = None;
            state.stage = Stage::Closed;
            state.account.take()
        };
        // Signed out here whatever Telegram says: the session leaves this computer first, so a
        // Telegram that doesn't answer can't keep it.
        let removed = self.ctx.storage().remove(&session_path()).await;
        self.account_changed();
        if let Some(account) = account
            && let Err(e) = account.sign_out().await
        {
            self.ctx.log().warn(&format!("Telegram didn't take the sign-out: {e}"));
        }
        removed
    }

    /// The "Telegram account" block, and the popup while it shows.
    pub(crate) async fn account_items(&self) -> Vec<SlotItem> {
        let app = self.app().await.is_some();
        let state = lock(&self.account);
        let mut rows = vec![BlockRow {
            label: "Account".into(),
            value: state.me.clone().unwrap_or_else(|| "Not signed in".into()),
            tone: if state.me.is_some() { Tone::Success } else { Tone::Neutral },
            hint: match (&state.me, app) {
                (Some(_), _) => "Channels are read through your account.".into(),
                (None, false) => {
                    "To sign in, fill in App ID and App hash above. Get them free at my.telegram.org, under API development tools.".into()
                }
                (None, true) => {
                    "Sign in to read channels that hide their web page, and private channels you joined.".into()
                }
            },
            ..BlockRow::default()
        }];
        if state.me.is_some() {
            rows.push(BlockRow { label: "Sign out".into(), action: Some(SIGN_OUT.into()), ..BlockRow::default() });
        } else if app {
            rows.push(BlockRow { label: "Sign in".into(), action: Some(SIGN_IN.into()), ..BlockRow::default() });
        }
        let mut items = vec![SlotItem {
            id: "account".into(),
            order: Order::default(),
            content: SlotContent::Block { title: "Telegram account".into(), rows },
        }];
        if let Some(dialog) = dialog(&state) {
            items.push(SlotItem {
                id: "sign-in".into(),
                order: Order::default(),
                content: SlotContent::Dialog(dialog),
            });
        }
        items
    }
}

fn button(label: &str, action: &str, style: ActionStyle) -> DialogButton {
    DialogButton { label: label.into(), action: action.into(), style }
}

/// The popup for where the sign-in is; `None` when it is closed.
fn dialog(state: &AccountState) -> Option<Dialog> {
    let base = Dialog {
        title: "Sign in to Telegram".into(),
        problem: state.problem.clone(),
        close: CLOSE.into(),
        ..Dialog::default()
    };
    Some(match &state.stage {
        Stage::Closed => return None,
        Stage::Qr(link) => Dialog {
            text: match link {
                Some(_) => {
                    "On your phone, open Telegram, then Settings, Devices, Link Desktop Device, and scan this code."
                        .into()
                }
                None => "Getting the code from Telegram…".into(),
            },
            qr: link.clone(),
            buttons: vec![button("Use phone number instead", USE_PHONE, ActionStyle::Secondary)],
            ..base
        },
        Stage::Phone => Dialog {
            text: "Type your phone number with its country code. Telegram sends a code to your Telegram app.".into(),
            input: Some(DialogInput {
                label: "Phone number".into(),
                placeholder: "+20 100 123 4567".into(),
                secret: false,
            }),
            buttons: vec![
                button("Send code", PHONE, ActionStyle::Primary),
                button("Use QR code instead", USE_QR, ActionStyle::Secondary),
            ],
            ..base
        },
        Stage::Code(phone) => Dialog {
            text: format!("Type the code Telegram sent to your Telegram app for {phone}."),
            input: Some(DialogInput { label: "Code".into(), placeholder: "12345".into(), secret: false }),
            buttons: vec![
                button("Sign in", CODE, ActionStyle::Primary),
                button("Send a new code", NEW_CODE, ActionStyle::Secondary),
                button("Use another number", USE_PHONE, ActionStyle::Secondary),
            ],
            ..base
        },
        Stage::Password(hint) => Dialog {
            text: if hint.is_empty() {
                "Your account has a 2-step password. Type it to finish.".into()
            } else {
                format!("Your account has a 2-step password. Type it to finish. Hint: {hint}")
            },
            input: Some(DialogInput { label: "Password".into(), placeholder: String::new(), secret: true }),
            buttons: vec![button("Sign in", PASSWORD, ActionStyle::Primary)],
            ..base
        },
    })
}
