//! Starts the recorder, and both programs at login, through systemd.

use gtk::prelude::*;
use gtk::{gio, glib};

const SYSTEMD: &str = "org.freedesktop.systemd1";
const PATH: &str = "/org/freedesktop/systemd1";
const MANAGER: &str = "org.freedesktop.systemd1.Manager";
const RECORDER: &str = "qlyro-recorder.service";
const APP: &str = "qlyro.service";

pub struct Services {
    bus: gio::DBusConnection,
}

impl Services {
    pub fn new(bus: gio::DBusConnection) -> Self {
        Self { bus }
    }

    pub async fn start_recorder(&self) -> Result<(), glib::Error> {
        let unit = (RECORDER, "replace").to_variant();
        self.call("StartUnit", unit).await.map(drop)
    }

    pub async fn start_at_login(&self, on: bool) -> Result<(), glib::Error> {
        let units = [APP, RECORDER].as_slice();
        if on {
            self.call("EnableUnitFiles", (units, false, false).to_variant())
                .await?;
        } else {
            self.call("DisableUnitFiles", (units, false).to_variant())
                .await?;
        }
        self.call("Reload", ().to_variant()).await.map(drop)
    }

    pub async fn starts_at_login(&self) -> bool {
        let state = self.call("GetUnitFileState", (APP,).to_variant()).await;
        state.is_ok_and(|state| state == ("enabled",).to_variant())
    }

    async fn call(
        &self,
        method: &str,
        values: glib::Variant,
    ) -> Result<glib::Variant, glib::Error> {
        self.bus
            .call_future(
                Some(SYSTEMD),
                PATH,
                MANAGER,
                method,
                Some(&values),
                None,
                gio::DBusCallFlags::NONE,
                5000,
            )
            .await
    }
}
