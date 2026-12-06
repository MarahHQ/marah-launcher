//! Keeps the screen from sleeping while a video of the Media Library plays in the window. Its
//! own thread does the work, so a slow session bus never holds up the UI thread:
//! - Linux: the desktop's `org.freedesktop.ScreenSaver` (KDE, GNOME and others), over D-Bus.
//! - Windows: `SetThreadExecutionState`, on that thread, which lives as long as the app.
//! - macOS: the system's `caffeinate`, which stops by itself if the app quits.

use std::sync::LazyLock;
use std::sync::mpsc::{Sender, channel};

/// Keeps the screen awake while `on`; `false` lets it sleep again.
pub fn keep(on: bool) {
    static SCREEN: LazyLock<Option<Sender<bool>>> = LazyLock::new(|| {
        let (tx, rx) = channel::<bool>();
        std::thread::Builder::new()
            .name("keep-awake".into())
            .spawn(move || {
                #[allow(
                    clippy::default_constructed_unit_structs,
                    reason = "a unit struct on Windows only; it has fields on Linux and macOS"
                )]
                let mut screen = Screen::default();
                for on in rx {
                    screen.keep(on);
                }
            })
            .inspect_err(|e| tracing::warn!(error = %e, "the screen may sleep while a video plays"))
            .ok()?;
        Some(tx)
    });
    if let Some(screen) = SCREEN.as_ref() {
        let _ = screen.send(on);
    }
}

#[cfg(target_os = "linux")]
#[derive(Default)]
struct Screen {
    bus: Option<zbus::Connection>,
    /// What the desktop gave to let the screen sleep again; `Some` while it is kept awake.
    cookie: Option<u32>,
}

#[cfg(target_os = "linux")]
impl Screen {
    const NAME: &str = "org.freedesktop.ScreenSaver";
    const PATH: &str = "/org/freedesktop/ScreenSaver";

    fn keep(&mut self, on: bool) {
        match (on, self.cookie) {
            (true, None) => {
                let why = (launcher_api::brand::PRODUCT_NAME, "A video plays");
                match self.call("Inhibit", &why).and_then(|reply| reply.body().deserialize::<u32>()) {
                    Ok(cookie) => self.cookie = Some(cookie),
                    Err(e) => tracing::info!(error = %e, "the screen may sleep while a video plays"),
                }
            }
            (false, Some(cookie)) => {
                self.cookie = None;
                if let Err(e) = self.call("UnInhibit", &(cookie,)) {
                    tracing::info!(error = %e, "the desktop didn't hear that the screen may sleep again");
                }
            }
            _ => {}
        }
    }

    /// A call to the desktop's screen saver, on the session bus. The connection stays open: the
    /// desktop lets the screen sleep again when it closes. Only this thread calls `block_on`, so
    /// the connection stays on this thread's runtime, which zbus runs on a helper thread between
    /// calls.
    fn call<B>(&mut self, method: &str, body: &B) -> zbus::Result<zbus::message::Message>
    where
        B: zbus::export::serde::Serialize + zbus::DynamicType,
    {
        zbus::block_on(async {
            let bus = match self.bus.take() {
                Some(bus) => bus,
                None => zbus::Connection::session().await?,
            };
            let reply = bus.call_method(Some(Self::NAME), Self::PATH, Some(Self::NAME), method, body).await;
            self.bus = Some(bus);
            reply
        })
    }
}

#[cfg(windows)]
#[derive(Default)]
struct Screen;

#[cfg(windows)]
#[allow(unsafe_code)] // A Win32 call, a foreign function, wrapped in a safe method here.
impl Screen {
    fn keep(&mut self, on: bool) {
        use windows_sys::Win32::System::Power::{
            ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
        };
        let state = if on { ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS };
        // SAFETY: it takes flags only, and holds no pointer.
        if unsafe { SetThreadExecutionState(state) } == 0 {
            tracing::info!("the screen may sleep while a video plays");
        }
    }
}

#[cfg(target_os = "macos")]
#[derive(Default)]
struct Screen(Option<std::process::Child>);

#[cfg(target_os = "macos")]
impl Screen {
    fn keep(&mut self, on: bool) {
        if on && self.0.is_none() {
            // -d: the display stays on; -w: it stops when this app does, if the app crashes.
            self.0 = std::process::Command::new("/usr/bin/caffeinate")
                .args(["-d", "-w", &std::process::id().to_string()])
                .spawn()
                .inspect_err(|e| tracing::info!(error = %e, "the screen may sleep while a video plays"))
                .ok();
        } else if !on && let Some(mut caffeinate) = self.0.take() {
            let _ = caffeinate.kill();
            let _ = caffeinate.wait();
        }
    }
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
#[derive(Default)]
struct Screen;

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
impl Screen {
    fn keep(&mut self, _on: bool) {}
}
