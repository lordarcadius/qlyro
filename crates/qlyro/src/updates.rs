//! Finds and installs new versions of Qlyro through PackageKit, the system's own update service.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gio, glib};

pub const RUNNING: &str = env!("CARGO_PKG_VERSION");

const SERVICE: &str = "org.freedesktop.PackageKit";
const PATH: &str = "/org/freedesktop/PackageKit";
const TRANSACTION: &str = "org.freedesktop.PackageKit.Transaction";
const PACKAGE: &str = "qlyro";
/// The source that the package sets up names this key.
const KEY: &str = "/usr/share/keyrings/qlyro.gpg";
/// PackageKit then refuses a package without a valid signature.
const ONLY_TRUSTED: u64 = 1 << 1;
const NO_FILTER: u64 = 0;

const NO_NETWORK: u32 = 2;
const DOWNLOAD_FAILED: u32 = 10;
const CANCELLED: u32 = 17;
const LOCKED: u32 = 26;
const BAD_SIGNATURE: u32 = 30;
const NO_SIGNATURE: u32 = 31;
const DISK_FULL: u32 = 46;
const NOT_ALLOWED: u32 = 48;
const UNSIGNED: u32 = 50;
const SOURCES_FAILED: u32 = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Unknown,
    Current,
    Checking,
    Ready(Update),
    Updating,
    Failed(String),
    /// The person switched the source off, or removed it.
    Off,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Update {
    pub version: String,
    pub news: Vec<String>,
    /// PackageKit's name for exactly this package.
    id: String,
}

/// An error of PackageKit, with its number. Zero is one of the message bus.
#[derive(Debug)]
struct Problem {
    code: u32,
    details: String,
}

impl From<glib::Error> for Problem {
    fn from(error: glib::Error) -> Self {
        Self {
            code: 0,
            details: error.message().into(),
        }
    }
}

impl Problem {
    fn reason(&self) -> String {
        let known = match self.code {
            0 => "The system's update service does not answer.",
            NO_NETWORK => "There is no internet connection.",
            DOWNLOAD_FAILED => "The download failed.",
            LOCKED => "Another update is running. Please try again later.",
            BAD_SIGNATURE | NO_SIGNATURE | UNSIGNED => "The new version has no valid signature.",
            DISK_FULL => "The disk is full.",
            SOURCES_FAILED if self.details.contains("signature") => {
                "The list of new versions has no valid signature."
            }
            SOURCES_FAILED => "The list of new versions could not be read.",
            _ => return self.details.lines().next().unwrap_or_default().into(),
        };
        known.into()
    }

    /// A refresh fails as a whole when one source of the system does not answer, and names its address.
    fn is_about_others(&self, address: &str) -> bool {
        self.code == SOURCES_FAILED
            && self.details.contains("://")
            && !self.details.contains(address)
    }
}

pub struct Updates {
    state: RefCell<State>,
    changed: Box<dyn Fn()>,
    subscription: RefCell<Option<gio::SignalSubscription>>,
}

impl Updates {
    /// `changed` runs after each change of the state.
    pub fn new(changed: impl Fn() + 'static) -> Rc<Self> {
        Rc::new(Self {
            state: RefCell::new(State::Unknown),
            changed: Box::new(changed),
            subscription: RefCell::default(),
        })
    }

    pub fn state(&self) -> State {
        self.state.borrow().clone()
    }

    fn set(&self, state: State) {
        if self.state.replace(state.clone()) != state {
            (self.changed)();
        }
    }

    fn is_busy(&self) -> bool {
        matches!(*self.state.borrow(), State::Checking | State::Updating)
    }

    /// Looks again each time the system has read its sources, which Ubuntu does once a day.
    pub async fn watch(self: &Rc<Self>) {
        let bus = match bus().await {
            Ok(bus) => bus,
            Err(error) => return eprintln!("qlyro: cannot look for updates: {error}"),
        };
        let subscription = bus.subscribe_to_signal(
            Some(SERVICE),
            Some(SERVICE),
            Some("UpdatesChanged"),
            Some(PATH),
            None,
            gio::DBusSignalFlags::NONE,
            glib::clone!(
                #[weak(rename_to = updates)]
                self,
                move |_| {
                    glib::spawn_future_local(async move { updates.look().await });
                }
            ),
        );
        self.subscription.replace(Some(subscription));
    }

    /// Looks for a new version in what the system knows already, without the internet.
    pub async fn look(&self) {
        if self.is_busy() {
            return;
        }
        let found = find().await;
        let keeps_failure =
            found == State::Current && matches!(*self.state.borrow(), State::Failed(_));
        if !self.is_busy() && !keeps_failure {
            self.set(found);
        }
    }

    /// Reads the sources from the internet first.
    pub async fn check(&self) {
        if self.is_busy() {
            return;
        }
        self.set(State::Checking);
        let found = match own_source().await {
            Ok(Some(address)) => {
                let read = run("RefreshCache", (false,).to_variant()).await;
                let found = find().await;
                match read {
                    // The list of before can still hold a new version.
                    Err(problem)
                        if found == State::Current && !problem.is_about_others(&address) =>
                    {
                        State::Failed(problem.reason())
                    }
                    _ => found,
                }
            }
            Ok(None) => State::Off,
            Err(problem) => State::Failed(problem.reason()),
        };
        self.set(found);
    }

    /// Returns false when nothing was installed. The package ends this app in the middle of it.
    pub async fn install(&self, update: Update) -> bool {
        // A second click came before the first one changed the state.
        if self.is_busy() {
            return true;
        }
        self.set(State::Updating);
        let packages = (ONLY_TRUSTED, vec![update.id.clone()]).to_variant();
        let installed = run("UpdatePackages", packages).await;
        let state = match &installed {
            Ok(_) => find().await,
            Err(problem) if [NOT_ALLOWED, CANCELLED].contains(&problem.code) => {
                State::Ready(update)
            }
            Err(problem) => State::Failed(problem.reason()),
        };
        self.set(state);
        installed.is_ok()
    }
}

async fn bus() -> Result<gio::DBusConnection, glib::Error> {
    let bus = gio::bus_get_future(gio::BusType::System).await?;
    // Otherwise a restart of this bus would end the app.
    bus.set_exit_on_close(false);
    Ok(bus)
}

/// The address of the source that Qlyro's package has set up, unless it is off.
async fn own_source() -> Result<Option<String>, Problem> {
    let sources = run("GetRepoList", (NO_FILTER,).to_variant()).await?;
    let sources = sources.iter().filter(|(name, _)| name == "RepoDetail");
    Ok(sources
        .filter_map(|(_, values)| values.get::<(String, String, bool)>())
        .filter(|(line, _, is_on)| *is_on && line.contains(KEY))
        .find_map(|(line, _, _)| address(&line)))
}

fn address(line: &str) -> Option<String> {
    let address = line.split(' ').find(|word| word.contains("://"))?;
    Some(address.trim_end_matches('/').into())
}

async fn find() -> State {
    match find_update().await {
        Ok(state) => state,
        Err(problem) => {
            eprintln!("qlyro: cannot look for updates: {}", problem.details);
            State::Failed(problem.reason())
        }
    }
}

async fn find_update() -> Result<State, Problem> {
    if own_source().await?.is_none() {
        return Ok(State::Off);
    }
    let updates = run("GetUpdates", (NO_FILTER,).to_variant()).await?;
    let packages = updates.iter().filter(|(name, _)| name == "Package");
    let new = packages
        .filter_map(|(_, values)| values.get::<(u32, String, String)>())
        .find_map(|(_, id, _)| Some((new_version(&id, RUNNING)?, id)));
    let Some((version, id)) = new else {
        return Ok(State::Current);
    };
    // The version counts also without its news, which need the internet.
    let details = run("GetUpdateDetail", (vec![id.clone()],).to_variant()).await;
    let details = details.unwrap_or_default();
    let details = details.iter().find(|(name, _)| name == "UpdateDetail");
    let text = details.and_then(|(_, values)| values.try_child_value(7)?.get::<String>());
    Ok(State::Ready(Update {
        version,
        news: news(&text.unwrap_or_default()),
        id,
    }))
}

/// The version in a package's id, such as `qlyro;0.1.4-1;amd64;stable`, if it is Qlyro's and newer.
///
/// While the package installs, PackageKit can still offer the version that just started.
fn new_version(id: &str, running: &str) -> Option<String> {
    let mut parts = id.split(';');
    if parts.next() != Some(PACKAGE) {
        return None;
    }
    let version = parts.next()?.split('-').next()?;
    let numbers = |version: &str| -> Vec<u32> {
        let parts = version.split('.');
        parts.map(|part| part.parse().unwrap_or(0)).collect()
    };
    (numbers(version) > numbers(running)).then(|| version.into())
}

fn news(changelog: &str) -> Vec<String> {
    let lines = changelog.lines();
    lines
        .filter_map(|line| line.trim().strip_prefix("* "))
        .map(String::from)
        .collect()
}

/// Runs one transaction of PackageKit, and returns the signals that it sent.
async fn run(method: &str, values: glib::Variant) -> Result<Vec<(String, glib::Variant)>, Problem> {
    let bus = bus().await?;
    let call = |path: &str, interface: &str, method: &str, values: Option<&glib::Variant>| {
        bus.call_future(
            Some(SERVICE),
            path,
            interface,
            method,
            values,
            None,
            gio::DBusCallFlags::NONE,
            // An update waits for the person's password.
            i32::MAX,
        )
    };
    let created = call(PATH, SERVICE, "CreateTransaction", None).await?;
    let path: glib::variant::ObjectPath = created.child_get(0);
    let (signals, received) = async_channel::unbounded::<(String, glib::Variant)>();
    let gone = signals.clone();
    let _signals = bus.subscribe_to_signal(
        Some(SERVICE),
        Some(TRANSACTION),
        None,
        Some(path.as_str()),
        None,
        gio::DBusSignalFlags::NONE,
        move |signal| {
            let _ = signals.try_send((signal.signal_name.into(), signal.parameters.clone()));
        },
    );
    let _owner = bus.subscribe_to_signal(
        Some("org.freedesktop.DBus"),
        Some("org.freedesktop.DBus"),
        Some("NameOwnerChanged"),
        None,
        Some(SERVICE),
        gio::DBusSignalFlags::NONE,
        move |signal| {
            let _ = gone.try_send(("NameOwnerChanged".into(), signal.parameters.clone()));
        },
    );
    let hints = (vec!["interactive=true"],).to_variant();
    call(path.as_str(), TRANSACTION, "SetHints", Some(&hints)).await?;
    call(path.as_str(), TRANSACTION, method, Some(&values)).await?;

    let mut sent: Vec<(String, glib::Variant)> = Vec::new();
    let mut problem = None;
    while let Ok((name, values)) = received.recv().await {
        match name.as_str() {
            "ErrorCode" => {
                if let Some((code, details)) = values.get() {
                    problem = Some(Problem { code, details });
                }
            }
            "Finished" => break,
            "NameOwnerChanged" => {
                let details = "it stopped".into();
                problem = Some(Problem { code: 0, details });
                break;
            }
            _ => sent.push((name, values)),
        }
    }
    match problem {
        Some(problem) => Err(problem),
        None => Ok(sent),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offers_only_a_newer_version_of_this_app() {
        let new = |id: &str| new_version(id, "0.1.3");
        assert_eq!(new("qlyro;0.1.4-1;amd64;stable"), Some("0.1.4".into()));
        assert_eq!(new("qlyro;0.1.10-1;amd64;stable"), Some("0.1.10".into()));
        assert_eq!(new("qlyro;1.0.0;amd64;stable"), Some("1.0.0".into()));
        assert_eq!(new("qlyro;0.1.3-1;amd64;stable"), None);
        assert_eq!(new("qlyro;0.1.2-1;amd64;stable"), None);
        assert_eq!(new("qlyro-extras;9.0.0-1;amd64;stable"), None);
    }

    #[test]
    fn reads_the_news_without_the_rest_of_the_changelog() {
        let text = " == 0.1.4-1 ==\n * One thing.\n * Another - with a line.\n -- Qlyro <qlyro@localhost>  ";
        assert_eq!(news(text), ["One thing.", "Another - with a line."]);
        assert!(news("Changelog for this version is not yet available").is_empty());
    }

    #[test]
    fn finds_the_address_in_a_source() {
        let line = "/etc/apt/sources.list.d/qlyro.list:debarch=amd64 signed-by=/usr/share/keyrings/qlyro.gpg \
                    https://example.org/qlyro/ stable main";
        assert_eq!(address(line).unwrap(), "https://example.org/qlyro");
    }

    #[test]
    fn a_broken_source_of_another_app_is_no_failure() {
        let own = "https://example.org/qlyro";
        let problem = |code, details: &str| Problem {
            code,
            details: details.into(),
        };
        let other = problem(64, "E: https://other.org stable InRelease is not available");
        assert!(other.is_about_others(own));
        let both = "E: https://other.org is gone\nE: https://example.org/qlyro stable is gone";
        assert!(!problem(64, both).is_about_others(own));
        assert!(!problem(64, "E: Could not get lock /var/lib/apt/lists/lock").is_about_others(own));
        assert!(!problem(2, "offline").is_about_others(own));
    }

    #[test]
    fn names_a_clear_reason() {
        let reason = |code, details: &str| {
            let details = details.into();
            Problem { code, details }.reason()
        };
        assert_eq!(reason(2, "x"), "There is no internet connection.");
        let refused =
            "GPG error: https://example.org: The following signatures couldn't be verified";
        assert!(reason(64, refused).contains("no valid signature"));
        assert!(reason(64, "404 Not Found").contains("could not be read"));
        assert_eq!(reason(16, "dpkg failed\nmore"), "dpkg failed");
    }
}
