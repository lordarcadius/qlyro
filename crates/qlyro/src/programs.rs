//! The open apps with the names that people know.

use anyhow::Result;
use gtk::gio;
use gtk::prelude::*;
use qlyro_core::IgnoredApp;
use qlyro_windows::{OpenApp, Windows, short_name};

/// Whether GNOME tells which Wayland app is active.
pub fn are_known() -> bool {
    qlyro_windows::knows_wayland_apps()
        .inspect_err(|error| eprintln!("qlyro: cannot tell which app is active: {error:#}"))
        .is_ok()
}

/// The apps that have a window now, by name. Slow, because it asks other programs.
pub fn open() -> Result<Vec<IgnoredApp>> {
    let installed: Vec<Installed> = gio::AppInfo::all().iter().map(Installed::new).collect();
    let own = std::env::current_exe().unwrap_or_default();
    let mut open: Vec<IgnoredApp> = Windows::connect()?
        .open_apps()
        .into_iter()
        .filter(|app| std::path::Path::new(&app.program) != own)
        .map(|app| IgnoredApp {
            name: name_of(&app, &installed),
            program: app.program,
        })
        .collect();
    open.sort_by_key(|app| app.name.to_lowercase());
    Ok(open)
}

/// What a desktop file tells about an app.
struct Installed {
    id: String,
    name: String,
    program: String,
}

impl Installed {
    fn new(app: &gio::AppInfo) -> Self {
        let id = app.id().unwrap_or_default();
        Self {
            id: id.trim_end_matches(".desktop").to_lowercase(),
            name: app.display_name().into(),
            program: short_name(&app.executable().unwrap_or_default().to_string_lossy()),
        }
    }
}

/// Windows and desktop files rarely name an app in the same way, so this tries, in this order:
/// - the class of the window, which is often the id of the desktop file or its last part
/// - the file name of the program
fn name_of(app: &OpenApp, installed: &[Installed]) -> String {
    let class = app.class.to_lowercase();
    let program = short_name(&app.program);
    let has_class = |known: &&Installed| {
        known.id == class || known.id.rsplit(['.', '_']).next() == Some(class.as_str())
    };
    let found = installed
        .iter()
        .find(|known| !class.is_empty() && has_class(known))
        .or_else(|| installed.iter().find(|known| known.program == program));
    match found {
        Some(known) => known.name.clone(),
        None if app.class.is_empty() => program,
        None => app.class.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_name_that_people_know() {
        let installed = [
            ("google-chrome", "Google Chrome", "google-chrome-stable"),
            ("org.gnome.gedit", "Text Editor", "gedit"),
            ("firefox_firefox", "Firefox Web Browser", "env"),
            ("org.gnome.terminal", "Terminal", "gnome-terminal-server"),
        ];
        let installed = installed.map(|(id, name, program)| Installed {
            id: id.into(),
            name: name.into(),
            program: program.into(),
        });
        let name = |class: &str, program: &str| {
            let app = OpenApp {
                class: class.into(),
                program: program.into(),
            };
            name_of(&app, &installed)
        };
        assert_eq!(
            name("Google-chrome", "/opt/google/chrome/chrome"),
            "Google Chrome"
        );
        assert_eq!(name("Gedit", "/usr/bin/gedit"), "Text Editor");
        assert_eq!(
            name("firefox", "/snap/firefox/usr/lib/firefox/firefox"),
            "Firefox Web Browser"
        );
        assert_eq!(name("", "/usr/libexec/gnome-terminal-server"), "Terminal");
        assert_eq!(name("Vault", "/opt/vault/v"), "Vault");
        assert_eq!(name("", "/opt/vault/v"), "v");
    }
}
