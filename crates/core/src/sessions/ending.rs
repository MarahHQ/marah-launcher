//! What a game's end means for the player: the notice it earns, if any.
//!
//! The rule is pure. [`crate::launch`] reads the ending's facts, shows the notice, and does
//! the rest of what a game's end needs (the screen, the plugin's `on_exit`, the events).

use std::path::Path;
use std::time::Duration;

use launcher_api::ExitInfo;

use super::Session;

/// A game that closes with an error sooner than this closed "right after it started".
const EARLY_EXIT: Duration = Duration::from_secs(10);

/// What is known when a game ends.
pub(crate) struct Ending<'a> {
    /// The session as it ended.
    pub session: &'a Session,
    /// `false`: nothing was played, as the game another program starts never showed.
    pub played_any: bool,
    pub exit: &'a ExitInfo,
    pub played: Duration,
    /// How long the launcher waited for a game another program starts.
    pub hand_over: Duration,
}

/// A notice for the game, when it didn't start or it crashed.
pub(crate) fn problem(ending: &Ending) -> Option<String> {
    let Ending { session, played_any, exit, played, hand_over } = ending;
    // A player's Stop is no crash and no failure to start.
    if session.stopping {
        None
    } else if !played_any {
        Some(format!("{} didn't start: its game didn't show up within {} seconds", session.title, hand_over.as_secs()))
    } else if !exit.success {
        Some(crash_notice(&session.title, exit, *played, &session.log))
    } else {
        None
    }
}

/// "Astro Bot closed right after it started (code 1). Its log: …".
fn crash_notice(title: &str, exit: &ExitInfo, played: Duration, log: &Path) -> String {
    let how = match exit.code {
        Some(code) => format!("code {code}"),
        None => "stopped by the system".into(),
    };
    let when = if played < EARLY_EXIT { "right after it started" } else { "with an error" };
    format!("{title} closed {when} ({how}). Its log: {}", log.display())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Instant;

    use launcher_api::GameKey;

    use super::*;

    fn session(stopping: bool) -> Session {
        Session {
            game: "emu:astro".parse::<GameKey>().unwrap(),
            title: "Astro Bot".into(),
            stopping,
            shown: true,
            pid: None,
            started: Instant::now(),
            log: PathBuf::from("/logs/astro.log"),
            game_env: None,
        }
    }

    fn exit(code: Option<i32>) -> ExitInfo {
        ExitInfo { code, success: code == Some(0), duration_ms: 0 }
    }

    /// The notice of an ending.
    fn ended(stopping: bool, played_any: bool, code: Option<i32>, secs: u64) -> Option<String> {
        let session = session(stopping);
        let exit = exit(code);
        problem(&Ending {
            session: &session,
            played_any,
            exit: &exit,
            played: Duration::from_secs(secs),
            hand_over: Duration::from_secs(120),
        })
    }

    #[test]
    fn a_game_that_closed_well_has_no_notice() {
        assert_eq!(ended(false, true, Some(0), 600), None);
    }

    #[test]
    fn a_crash_says_how_soon_and_how_it_ended_with_the_log() {
        let early = ended(false, true, Some(1), 4);
        assert_eq!(
            early.as_deref(),
            Some("Astro Bot closed right after it started (code 1). Its log: /logs/astro.log")
        );
        let just_before = ended(false, true, Some(1), 9).unwrap();
        assert!(just_before.contains("right after it started"), "{just_before}");
        let just_after = ended(false, true, Some(1), 10).unwrap();
        assert!(just_after.contains("with an error"), "{just_after}");
        let late = ended(false, true, None, 90);
        assert_eq!(
            late.as_deref(),
            Some("Astro Bot closed with an error (stopped by the system). Its log: /logs/astro.log")
        );
    }

    #[test]
    fn a_game_the_player_stopped_is_no_crash() {
        assert_eq!(ended(true, true, Some(137), 1), None);
    }

    #[test]
    fn a_game_that_never_showed_says_so_unless_the_player_stopped_it() {
        assert_eq!(
            ended(false, false, None, 0).as_deref(),
            Some("Astro Bot didn't start: its game didn't show up within 120 seconds")
        );
        assert_eq!(ended(true, false, None, 0), None, "Stop before it shows ends it quietly");
    }
}
