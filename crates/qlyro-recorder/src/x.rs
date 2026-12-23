use std::collections::HashMap;

use anyhow::{Context, Result};
use x11rb::connection::Connection;
use x11rb::errors::ReplyError;
use x11rb::protocol::xfixes::{ConnectionExt as _, SelectionEventMask};
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ConnectionExt as _, CreateWindowAux, EventMask, Timestamp, Window, WindowClass,
};
use x11rb::rust_connection::RustConnection;

/// On Wayland this connects to XWayland, whose clipboard GNOME keeps in step with Wayland's.
pub struct X {
    pub conn: RustConnection,
    root: Window,
    names: HashMap<Atom, String>,
    pub clipboard: Atom,
    pub targets: Atom,
    pub incr: Atom,
    pub property: Atom,
}

impl X {
    pub fn connect() -> Result<Self> {
        let (conn, screen) = x11rb::connect(None).context("cannot connect to the X server")?;
        let root = conn.setup().roots[screen].root;
        let atom = |name: &str| -> Result<Atom> {
            Ok(conn.intern_atom(false, name.as_bytes())?.reply()?.atom)
        };
        let (clipboard, targets) = (atom("CLIPBOARD")?, atom("TARGETS")?);
        let (incr, property) = (atom("INCR")?, atom("QLYRO_TRANSFER")?);
        conn.xfixes_query_version(5, 0)?.reply()?;
        Ok(Self {
            conn,
            root,
            names: HashMap::new(),
            clipboard,
            targets,
            incr,
            property,
        })
    }

    /// Creates a hidden window that receives changes of its own properties.
    pub fn window(&self) -> Result<Window> {
        let window = self.conn.generate_id()?;
        let events = CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE);
        let class = WindowClass::INPUT_ONLY;
        self.conn
            .create_window(0, window, self.root, 0, 0, 1, 1, 0, class, 0, &events)?;
        Ok(window)
    }

    pub fn watch_clipboard(&self, window: Window) -> Result<()> {
        let all = SelectionEventMask::SET_SELECTION_OWNER
            | SelectionEventMask::SELECTION_WINDOW_DESTROY
            | SelectionEventMask::SELECTION_CLIENT_CLOSE;
        self.conn
            .xfixes_select_selection_input(window, self.clipboard, all)?;
        Ok(())
    }

    pub fn request(&self, window: Window, target: Atom, time: Timestamp) -> Result<()> {
        self.conn
            .convert_selection(window, self.clipboard, target, self.property, time)?;
        Ok(())
    }

    /// Reads and deletes the transfer property. Deleting it asks the source for the next part.
    pub fn take_property(&self, window: Window) -> Result<(Atom, Vec<u8>)> {
        let all = u32::MAX / 4;
        let reply = self
            .conn
            .get_property(true, window, self.property, AtomEnum::ANY, 0, all)?
            .reply()?;
        Ok((reply.type_, reply.value))
    }

    pub fn atom(&self, name: &str) -> Result<Atom> {
        Ok(self.conn.intern_atom(false, name.as_bytes())?.reply()?.atom)
    }

    /// Returns `None` for a number that names nothing. Apps can send any number.
    pub fn name(&mut self, atom: Atom) -> Result<Option<String>> {
        if let Some(name) = self.names.get(&atom) {
            return Ok(Some(name.clone()));
        }
        let reply = match self.conn.get_atom_name(atom)?.reply() {
            Ok(reply) => reply,
            Err(ReplyError::X11Error(_)) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let name = String::from_utf8_lossy(&reply.name).into_owned();
        self.names.insert(atom, name.clone());
        Ok(Some(name))
    }
}
