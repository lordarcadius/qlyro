//! One desktop notification, which each new message replaces.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gio, glib};

const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const UNDO: &str = "undo";

pub struct Notifier {
    bus: gio::DBusConnection,
    shown: Cell<u32>,
    subscription: RefCell<Option<gio::SignalSubscription>>,
}

impl Notifier {
    pub fn new(bus: gio::DBusConnection, undo: impl Fn() + 'static) -> Rc<Self> {
        let notifier = Rc::new(Self {
            bus,
            shown: Cell::new(0),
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
                    if let Some((id, action)) = signal.parameters.get::<(u32, String)>()
                        && id == notifier.shown.get()
                        && action == UNDO
                    {
                        undo();
                    }
                }
            ),
        );
        notifier.subscription.replace(Some(subscription));
        notifier
    }

    pub fn show(self: &Rc<Self>, title: &str, text: &str, undo: bool) {
        let actions: Vec<&str> = if undo { vec![UNDO, "Undo"] } else { vec![] };
        // GNOME keeps no transient message, so copied text does not stay in its list.
        let hints: HashMap<&str, glib::Variant> = HashMap::from([
            ("transient", true.to_variant()),
            ("desktop-entry", crate::ID.to_variant()),
        ]);
        let text = glib::markup_escape_text(text);
        let message = (
            "Qlyro",
            self.shown.get(),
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
                        notifier.shown.set(id);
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
