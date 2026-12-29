use std::os::unix::process::CommandExt;
use std::process::{Command, ExitCode};

use gtk::gio;
use gtk::prelude::*;

mod app;
mod bar;
mod keys;
mod list;
mod notify;
mod parts;
mod paste;
mod picture;
mod popup;
mod preview;
mod programs;
mod reader;
mod rows;
mod services;
mod settings;
mod setup;
mod shortcuts;
mod sidebar;
mod theme;
mod transfer;
mod updates;
mod window;
mod worker;
mod writer;

/// GTK also finds the app's icons by this name.
pub const ID: &str = "app.qlyro";

fn main() -> ExitCode {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|word| word == "undo-setup")
    {
        return match setup::undo() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("qlyro: the setup is not undone: {error:#}");
                ExitCode::FAILURE
            }
        };
    }
    // GTK's other renderer sometimes shows no window at all. The first instance draws all windows.
    if std::env::var_os("GSK_RENDERER").is_none()
        && !is_running()
        && let Ok(program) = std::env::current_exe()
    {
        let error = Command::new(program)
            .args(std::env::args_os().skip(1))
            .env("GSK_RENDERER", "cairo")
            .exec();
        eprintln!("qlyro: cannot start again with the CPU renderer: {error}");
    }
    gio::resources_register_include!("qlyro.gresource").expect("the app holds its own resources");
    let gtk_app = gtk::Application::builder()
        .application_id(ID)
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();
    app::set_up(&gtk_app);
    ExitCode::from(gtk_app.run().get())
}

fn on_wayland() -> bool {
    std::env::var("XDG_SESSION_TYPE").is_ok_and(|kind| kind == "wayland")
}

/// The path for the shortcuts, which do not know where the app is.
fn program() -> String {
    let installed = "/usr/bin/qlyro";
    match std::env::current_exe() {
        Ok(path) if path != std::path::Path::new(installed) => path.to_string_lossy().into(),
        _ => installed.into(),
    }
}

fn is_running() -> bool {
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        return false;
    };
    bus.call_sync(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "NameHasOwner",
        Some(&(ID,).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        1000,
        gio::Cancellable::NONE,
    )
    .is_ok_and(|answer| answer == (true,).to_variant())
}
