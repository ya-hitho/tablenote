//! Keeps Tables up to date from its releases on GitHub. The tools that download, unpack and verify
//! a release come with macOS.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use rune::{AppHandle, MessageButton, MessageDialog, Tx};

use crate::app::App;

const RELEASES: &str = "https://github.com/taylorotwell/tables/releases";
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// What a release must be before it replaces this app: Tables, signed with the Developer ID of
/// Laravel Holdings, Inc.
const SIGNED: &str = "=identifier \"app.tables\" and anchor apple generic \
    and certificate 1[field.1.2.840.113635.100.6.2.6] exists \
    and certificate leaf[field.1.2.840.113635.100.6.1.13] exists \
    and certificate leaf[subject.OU] = \"6QW7X7M5J4\"";

#[derive(Default)]
pub struct Updates {
    /// The newer version there is to install.
    pub available: Option<String>,
    pub installing: bool,
    checking: bool,
    app: Option<AppHandle<App>>,
}

/// Looks for a newer version now and once a day, saying nothing unless there is one.
pub fn start(app: AppHandle<App>) {
    let handle = app.clone();
    app.update(|app, _| app.updates.app = Some(handle));
    if bundle().is_none() {
        return;
    }
    std::thread::spawn(move || {
        loop {
            if let Ok(Some(version)) = newer() {
                app.update(|app, _| app.updates.available = Some(version));
            }
            std::thread::sleep(DAY);
        }
    });
}

impl Updates {
    /// Looks for a newer version because the person asked, and tells them either way.
    pub fn check(&mut self) {
        let Some(handle) = self.app.clone().filter(|_| !self.checking) else {
            return;
        };
        if self.installing {
            return;
        }
        self.checking = true;
        std::thread::spawn(move || {
            let found = newer();
            handle.update(move |app, _| {
                app.updates.checking = false;
                match found {
                    Ok(Some(version)) => {
                        let answer = MessageDialog::new(format!("Tables {version} is available"))
                            .detail(format!(
                                "You have {CURRENT}. Tables will restart when the update is ready."
                            ))
                            .button(MessageButton::default_action("Update"))
                            .button(MessageButton::cancel("Later"))
                            .show();
                        app.updates.available = Some(version);
                        if answer == Some(0) {
                            app.updates.install();
                        }
                    }
                    Ok(None) => {
                        MessageDialog::new("Tables is up to date")
                            .detail(format!("{CURRENT} is the latest version."))
                            .show();
                    }
                    Err(why) => {
                        MessageDialog::new("Couldn’t check for updates")
                            .detail(why)
                            .show();
                    }
                }
            });
        });
    }

    /// Puts the newer version in this one's place, then restarts into it.
    pub fn install(&mut self) {
        let (Some(handle), Some(version)) = (self.app.clone(), self.available.clone()) else {
            return;
        };
        if std::mem::replace(&mut self.installing, true) {
            return;
        }
        std::thread::spawn(move || {
            let done = replace(&version);
            handle.update(move |app, tx: &mut Tx| match done {
                Ok(()) => tx.relaunch(),
                Err(why) => {
                    app.updates.installing = false;
                    MessageDialog::new("Couldn’t update Tables")
                        .detail(why)
                        .show();
                }
            });
        });
    }
}

/// The app this program is in, unless it was started from outside one.
fn bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let bundle = exe
        .ancestors()
        .find(|p| p.extension() == Some(OsStr::new("app")))?;
    Some(bundle.to_path_buf())
}

/// The latest version, if this one is older. GitHub sends the page for the latest release on to
/// the page for its tag.
fn newer() -> Result<Option<String>, String> {
    let page = run(Command::new("/usr/bin/curl")
        .args(["-fsS", "--max-time", "20", "-o", "/dev/null"])
        .args(["-w", "%{redirect_url}"])
        .arg(format!("{RELEASES}/latest")))?;
    let latest = (page.trim().rsplit_once("/tag/v"))
        .map(|(_, version)| version)
        .filter(|v| parts(v).is_some())
        .ok_or("GitHub didn’t say what the latest version is.")?;
    Ok((parts(latest) > parts(CURRENT)).then(|| latest.into()))
}

fn parts(version: &str) -> Option<[u32; 3]> {
    let parts: Result<Vec<u32>, _> = version.split('.').map(str::parse).collect();
    parts.ok()?.try_into().ok()
}

/// Downloads a version, makes sure it's really Tables, and swaps it in.
fn replace(version: &str) -> Result<(), String> {
    let bundle = bundle().ok_or("Tables isn’t running from an app.")?;
    let path = bundle.to_string_lossy();
    if path.contains("/AppTranslocation/") || path.starts_with("/Volumes/") {
        return Err("Move tablenote to your Applications folder first, then open it again".into());
    }
    // Beside the app, so that the swap is only a rename.
    let work = bundle.with_file_name(".Tables-update");
    fs::remove_dir_all(&work).ok();
    fs::create_dir(&work).map_err(
        |_| "Your account can’t change the folder Tables is in. Download the new version instead.",
    )?;
    let done = fetch(version, &work).and_then(|new| swap(&new, &bundle, &work.join("old.app")));
    // Should the old app be stuck in there, it's the only copy.
    if bundle.exists() {
        fs::remove_dir_all(&work).ok();
    }
    done
}

fn fetch(version: &str, work: &Path) -> Result<PathBuf, String> {
    let zip = work.join("Tables.zip");
    run(Command::new("/usr/bin/curl")
        .args(["-fsSL", "--proto", "=https", "--max-time", "900", "-o"])
        .arg(&zip)
        .arg(format!("{RELEASES}/download/v{version}/Tables.zip")))?;
    run(Command::new("/usr/bin/ditto")
        .args(["-x", "-k"])
        .args([&zip, work]))?;
    let new = work.join("Tables.app");
    run(Command::new("/usr/bin/codesign")
        .args(["--verify", "--deep", "--strict", "-R", SIGNED])
        .arg(&new))
    .map_err(|why| format!("The download isn’t signed by the makers of Tables. {why}"))?;
    let got = run(Command::new("/usr/bin/plutil")
        .args(["-extract", "CFBundleShortVersionString", "raw"])
        .arg(new.join("Contents/Info.plist")))?;
    if got.trim() != version {
        return Err(format!("The download is version {} instead.", got.trim()));
    }
    Ok(new)
}

fn swap(new: &Path, bundle: &Path, old: &Path) -> Result<(), String> {
    let failed = |e| format!("Couldn’t replace the old version: {e}");
    fs::rename(bundle, old).map_err(failed)?;
    fs::rename(new, bundle)
        .inspect_err(|_| drop(fs::rename(old, bundle)))
        .map_err(failed)
}

/// What a command printed, or what it said was wrong.
fn run(command: &mut Command) -> Result<String, String> {
    let out = command.output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_as_numbers() {
        assert!(parts("0.1.10") > parts("0.1.9"));
        assert!(parts("1.0.0") > parts("0.20.3"));
        assert_eq!(parts("0.2"), None);
        assert_eq!(parts("0.2.0-beta"), None);
    }

    #[test]
    fn a_swap_that_fails_leaves_the_old_app_in_place() {
        let dir = std::env::temp_dir().join(format!("tables-swap-{}", std::process::id()));
        let (new, app, old) = (dir.join("new"), dir.join("Tables.app"), dir.join("old.app"));
        fs::create_dir_all(app.join("mine")).unwrap();
        assert!(swap(&new, &app, &old).is_err());
        assert!(app.join("mine").exists());
        fs::create_dir_all(new.join("theirs")).unwrap();
        swap(&new, &app, &old).unwrap();
        assert!(app.join("theirs").exists() && old.join("mine").exists());
        fs::remove_dir_all(&dir).ok();
    }
}
