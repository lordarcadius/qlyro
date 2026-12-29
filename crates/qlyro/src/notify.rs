//! One desktop notification, which each new message replaces.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gio, glib};

const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const UNDO: &str = "undo";
/// The action of a click on the notification itself.
const OPEN: &str = "default";

pub struct Notifier {
    bus: gio::DBusConnection,
    shown: Cell<u32>,
    /// The notification about a new version, which no other message replaces.
    update: Cell<u32>,
    subscription: RefCell<Option<gio::SignalSubscription>>,
}

impl Notifier {
    pub fn new(
        bus: gio::DBusConnection,
        undo: impl Fn() + 'static,
        open_update: impl Fn() + 'static,
    ) -> Rc<Self> {
        let notifier = Rc::new(Self {
            bus,
            shown: Cell::new(0),
            update: Cell::new(0),
            subscription: RefCell::new(None),
        });
        let subscription = notifier.bus.subscribe_to_signal(
            Some(SERVICE),
            Some(SERVICE),
            Some("ActionInvoked"),
            Some(PATH),
            None,
            gio::DBusSignalFlags::NONE,
            glib::clone!(
                #[weak]
                notifier,
                move |signal| {
                    let Some((id, action)) = signal.parameters.get::<(u32, String)>() else {
                        return;
                    };
                    if id == notifier.shown.get() && action == UNDO {
                        undo();
                    } else if id == notifier.update.get() && action == OPEN {
                        open_update();
                    }
                }
            ),
        );
        notifier.subscription.replace(Some(subscription));
        notifier
    }

    pub fn show(self: &Rc<Self>, title: &str, text: &str, undo: bool) {
        let actions: &[&str] = if undo { &[UNDO, "Undo"] } else { &[] };
        // GNOME keeps no transient message, so copied text does not stay in its list.
        self.send(title, text, actions, true, |notifier| &notifier.shown);
    }

    /// Stays in GNOME's list until the person opens it.
    pub fn show_update(self: &Rc<Self>, title: &str, text: &str) {
        self.send(title, text, &[OPEN, "Open"], false, |notifier| {
            &notifier.update
        });
    }

    fn send(
        self: &Rc<Self>,
        title: &str,
        text: &str,
        actions: &[&str],
        transient: bool,
        place: fn(&Self) -> &Cell<u32>,
    ) {
        let hints: HashMap<&str, glib::Variant> = HashMap::from([
            ("transient", transient.to_variant()),
            ("desktop-entry", crate::ID.to_variant()),
        ]);
        let text = glib::markup_escape_text(text);
        let message = (
            "Qlyro",
            place(self).get(),
            crate::ID,
            title,
            text.as_str(),
            actions,
            hints,
            -1i32,
        );
        let answer = self.call("Notify", message.to_variant());
        let notifier = self.clone();
        glib::spawn_future_local(async move {
            match answer.await {
                Ok(answer) => {
                    if let Some((id,)) = answer.get::<(u32,)>() {
                        place(&notifier).set(id);
                    }
                }
                Err(error) => eprintln!("qlyro: cannot show a notification: {error}"),
            }
        });
    }

    pub fn close(&self) {
        let id = self.shown.get();
        if id != 0 {
            let answer = self.call("CloseNotification", (id,).to_variant());
            // It may be gone already, which is fine.
            glib::spawn_future_local(async move { drop(answer.await) });
        }
    }

    fn call(
        &self,
        method: &str,
        values: glib::Variant,
    ) -> impl Future<Output = Result<glib::Variant, glib::Error>> + 'static {
        self.bus.call_future(
            Some(SERVICE),
            PATH,
            SERVICE,
            method,
            Some(&values),
            None,
            gio::DBusCallFlags::NONE,
            5000,
        )
    }
}
