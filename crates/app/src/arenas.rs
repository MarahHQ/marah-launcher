//! glibc's heap setting, for a launcher that holds less memory.
//!
//! glibc gives each thread that allocates a heap (arena) of its own, up to eight for each core,
//! and a heap keeps what its threads freed. At most two here.
//!
//! glibc reads the variable when the process starts, and only then: the app can't set it for
//! itself once it runs (`mallopt` needs unsafe code). So the app starts itself again, once, with
//! it set. That covers every way it starts: a desktop entry, the TV session, the AppImage, the
//! start at login, the restart after an update. A value the player set stays.
//! [`launcher_core::OWN_ENV`] names it when it is set here, so the games don't get it.

use std::ffi::OsString;
use std::path::Path;
use std::process::Command;

/// The variable glibc reads, and its value here. Two heaps, so a thread that allocates seldom
/// waits for another.
const SETTING: (&str, &str) = ("MALLOC_ARENA_MAX", "2");

/// Starts this binary again with the [`SETTING`], with the same arguments, in place of this
/// process. Returns when it is set already, or the start fails: the app then runs as it is.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub fn cap() {
    use std::os::unix::process::CommandExt;
    let Ok(exe) = std::env::current_exe() else { return };
    let Some(mut again) = again(&exe, std::env::args_os().skip(1), |name| std::env::var_os(name)) else { return };
    let error = again.exec();
    eprintln!("launcher: could not start again with the memory setting: {error}");
}

/// glibc alone reads the variable.
#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
pub fn cap() {}

/// The start of `exe` again with `args` and the [`SETTING`], or `None` when `now` gives it.
#[cfg_attr(
    not(all(target_os = "linux", target_env = "gnu")),
    allow(dead_code, reason = "only glibc reads the variable")
)]
fn again(
    exe: &Path,
    args: impl IntoIterator<Item = OsString>,
    now: impl Fn(&str) -> Option<OsString>,
) -> Option<Command> {
    let (name, value) = SETTING;
    if now(name).is_some() {
        return None;
    }
    let mut command = Command::new(exe);
    command.args(args).env(name, value).env(launcher_core::OWN_ENV, name);
    Some(command)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    /// The variables the start again sets, when `now` are set already.
    fn set(now: &[(&str, &str)]) -> Option<BTreeMap<String, String>> {
        let now = |name: &str| now.iter().find(|(n, _)| *n == name).map(|(_, value)| OsString::from(value));
        let command = again(Path::new("/opt/launcher/launcher"), [], now)?;
        let text = |s: &std::ffi::OsStr| s.to_str().unwrap().to_owned();
        Some(command.get_envs().map(|(name, value)| (text(name), text(value.unwrap()))).collect())
    }

    #[test]
    fn the_start_again_has_the_same_arguments() {
        let args = ["--data-dir", "/tmp/data", "--safe-mode"].map(OsString::from);
        let command = again(Path::new("/opt/launcher/launcher"), args.clone(), |_| None).unwrap();
        assert_eq!(command.get_program(), "/opt/launcher/launcher");
        assert_eq!(command.get_args().collect::<Vec<_>>(), args.iter().map(OsString::as_os_str).collect::<Vec<_>>());
    }

    /// The start after it has the setting: it starts no more.
    #[test]
    fn the_start_again_sets_the_memory_setting_once_and_names_it() {
        let first = set(&[]).unwrap();
        assert_eq!(first["MALLOC_ARENA_MAX"], "2");
        assert_eq!(first[launcher_core::OWN_ENV], "MALLOC_ARENA_MAX");
        let now: Vec<(&str, &str)> = first.iter().map(|(n, v)| (n.as_str(), v.as_str())).collect();
        assert_eq!(set(&now), None, "started again already");
    }

    #[test]
    fn a_value_the_player_set_stays() {
        assert_eq!(set(&[("MALLOC_ARENA_MAX", "8")]), None);
    }
}
