//! The icon in the top bar.
//!
//! It is an old-style tray icon, a small X11 window that the bar takes in. GNOME answers a click on
//! the newer kind with a menu, and tells the app nothing about it.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;

use anyhow::{Context, Result};
use gtk::gdk_pixbuf::Pixbuf;
use rustix::event::{PollFd, PollFlags, poll};
use x11rb::connection::Connection;
use x11rb::properties::WmSizeHints;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ButtonPressEvent, ChangeWindowAttributesAux, ClientMessageEvent, Colormap,
    ColormapAlloc, ConnectionExt as _, CreateGCAux, CreateWindowAux, EventMask, GcontextWrapper,
    ImageFormat, PropMode, Screen, Visualid, Window, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

const ICONS: &str = "/app/qlyro/icons/scalable/actions";
/// Until the bar gives the icon its size.
const FIRST_SIZE: u16 = 16;
/// The grey of the other icons in Ubuntu's bar. The colour that GNOME names for them is too dark to see there.
const GREY: u8 = 0xf2;
const REQUEST_DOCK: u32 = 0;
const XEMBED_VERSION: u32 = 0;
const XEMBED_MAPPED: u32 = 1;

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        MANAGER,
        UTF8_STRING,
        _NET_SYSTEM_TRAY_OPCODE,
        _NET_SYSTEM_TRAY_VISUAL,
        _NET_WM_NAME,
        _NET_WM_PID,
        _XEMBED_INFO,
    }
}

/// What the person wants with a click.
#[derive(Clone, Copy, Debug)]
pub enum Choice {
    Open,
    Settings,
}

pub struct Bar(UnixStream);

impl Bar {
    pub fn start(choices: async_channel::Sender<Choice>) -> Result<Self> {
        let (bar, news) = UnixStream::pair()?;
        news.set_nonblocking(true)?;
        std::thread::Builder::new()
            .name("bar".into())
            .spawn(move || {
                let ended = Icon::connect(choices, news).and_then(Icon::run);
                if let Err(error) = ended {
                    eprintln!("qlyro: no icon in the bar: {error:#}");
                }
            })?;
        Ok(Self(bar))
    }

    pub fn show(&self, private: bool) {
        // It fails only after the thread has ended, which is in the log then.
        let _ = (&self.0).write_all(&[private.into()]);
    }
}

struct Icon {
    x: RustConnection,
    screen: usize,
    atoms: Atoms,
    /// Belongs to the bar that takes icons in.
    selection: Atom,
    choices: async_channel::Sender<Choice>,
    news: UnixStream,
    private: bool,
    docked: Option<Docked>,
}

/// The icon's window in a bar.
struct Docked {
    window: Window,
    colormap: Colormap,
    depth: u8,
    size: (u16, u16),
}

impl Icon {
    fn connect(choices: async_channel::Sender<Choice>, news: UnixStream) -> Result<Self> {
        let (x, screen) = x11rb::connect(None).context("cannot connect to the X server")?;
        let atoms = Atoms::new(&x)?.reply()?;
        let selection = format!("_NET_SYSTEM_TRAY_S{screen}");
        let selection = x.intern_atom(false, selection.as_bytes())?.reply()?.atom;
        Ok(Self {
            x,
            screen,
            atoms,
            selection,
            choices,
            news,
            private: false,
            docked: None,
        })
    }

    fn run(mut self) -> Result<()> {
        // A bar that starts tells it here.
        let events = ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY);
        self.x
            .change_window_attributes(self.screen().root, &events)?;
        self.dock()?;
        loop {
            self.x.flush()?;
            // Any call that waits for a reply can leave events in memory, where `wait` cannot see them.
            match self.x.poll_for_event().context("lost the X server")? {
                Some(event) => self.handle(event)?,
                None => self.wait()?,
            }
        }
    }

    fn screen(&self) -> &Screen {
        &self.x.setup().roots[self.screen]
    }

    fn wait(&mut self) -> Result<()> {
        let mut sources = [
            PollFd::new(self.x.stream(), PollFlags::IN),
            PollFd::new(&self.news, PollFlags::IN),
        ];
        match poll(&mut sources, None) {
            Ok(_) | Err(rustix::io::Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
        let mut news = [0; 64];
        if let Ok(read @ 1..) = self.news.read(&mut news) {
            let private = news[read - 1] == 1;
            if self.private != private {
                self.private = private;
                self.draw()?;
            }
        }
        Ok(())
    }

    fn handle(&mut self, event: Event) -> Result<()> {
        let is_icon = |window| self.docked.as_ref().is_some_and(|d| d.window == window);
        match event {
            Event::ClientMessage(e)
                if e.type_ == self.atoms.MANAGER && e.data.as_data32()[1] == self.selection =>
            {
                self.dock()?;
            }
            Event::ButtonPress(e) => self.choose(e),
            Event::Expose(e) if e.count == 0 => self.draw()?,
            Event::ConfigureNotify(e) if is_icon(e.window) => {
                self.resized(e.width, e.height)?;
            }
            // Outside of a bar the window would lie on the desktop.
            Event::ReparentNotify(e) if is_icon(e.window) && e.parent == self.screen().root => {
                self.undock()?;
            }
            Event::DestroyNotify(e) if is_icon(e.window) => self.undock()?,
            _ => {}
        }
        Ok(())
    }

    fn resized(&mut self, width: u16, height: u16) -> Result<()> {
        if let Some(docked) = &mut self.docked {
            docked.size = (width, height);
            let window = docked.window;
            self.ask_for_size(window, height)?;
        }
        Ok(())
    }

    /// GNOME's bar sets only the height, and leaves the width to the icon.
    fn ask_for_size(&self, window: Window, side: u16) -> Result<()> {
        let hints = WmSizeHints {
            min_size: Some((side.into(), side.into())),
            ..WmSizeHints::default()
        };
        hints.set_normal_hints(&self.x, window)?;
        Ok(())
    }

    fn choose(&self, click: ButtonPressEvent) {
        let choice = match click.detail {
            1 => Choice::Open,
            3 => Choice::Settings,
            _ => return,
        };
        let _ = self.choices.try_send(choice);
    }

    /// Asks the bar to take the icon in. Without a bar this waits for the message of the next one.
    fn dock(&mut self) -> Result<()> {
        self.undock()?;
        let tray = self.x.get_selection_owner(self.selection)?.reply()?.owner;
        if tray == x11rb::NONE {
            return Ok(());
        }
        let docked = self.window_for(tray)?;
        let message = [x11rb::CURRENT_TIME, REQUEST_DOCK, docked.window, 0, 0];
        let message =
            ClientMessageEvent::new(32, tray, self.atoms._NET_SYSTEM_TRAY_OPCODE, message);
        self.x
            .send_event(false, tray, EventMask::NO_EVENT, message)?;
        self.docked = Some(docked);
        Ok(())
    }

    /// Creates the icon's window with the visual of the bar, which lets the bar show through.
    fn window_for(&self, tray: Window) -> Result<Docked> {
        let screen = self.screen();
        let visual = self.visual_of(tray)?.unwrap_or(screen.root_visual);
        let mut depths = screen.allowed_depths.iter();
        let depth = depths
            .find(|depth| depth.visuals.iter().any(|v| v.visual_id == visual))
            .context("the bar names an unknown visual")?
            .depth;

        let (colormap, window) = (self.x.generate_id()?, self.x.generate_id()?);
        self.x
            .create_colormap(ColormapAlloc::NONE, colormap, screen.root, visual)?;
        let look = CreateWindowAux::new()
            .background_pixel(0)
            .border_pixel(0)
            .colormap(colormap)
            .event_mask(
                EventMask::BUTTON_PRESS | EventMask::EXPOSURE | EventMask::STRUCTURE_NOTIFY,
            );
        let (size, class) = (FIRST_SIZE, WindowClass::INPUT_OUTPUT);
        self.x.create_window(
            depth,
            window,
            screen.root,
            0,
            0,
            size,
            size,
            0,
            class,
            visual,
            &look,
        )?;

        let (replace, atoms) = (PropMode::REPLACE, &self.atoms);
        // The bar uses the second name for people who hear the screen.
        let names = [
            (
                AtomEnum::WM_CLASS.into(),
                AtomEnum::STRING.into(),
                "qlyro\0Qlyro\0",
            ),
            (atoms._NET_WM_NAME, atoms.UTF8_STRING, "Qlyro"),
        ];
        for (name, kind, value) in names {
            self.x
                .change_property8(replace, window, name, kind, value.as_bytes())?;
        }
        let process = [std::process::id()];
        self.x.change_property32(
            replace,
            window,
            atoms._NET_WM_PID,
            AtomEnum::CARDINAL,
            &process,
        )?;
        self.ask_for_size(window, size)?;
        let (info, state) = (atoms._XEMBED_INFO, [XEMBED_VERSION, XEMBED_MAPPED]);
        self.x
            .change_property32(replace, window, info, info, &state)?;
        Ok(Docked {
            window,
            colormap,
            depth,
            size: (size, size),
        })
    }

    fn undock(&mut self) -> Result<()> {
        if let Some(docked) = self.docked.take() {
            self.x.destroy_window(docked.window)?;
            self.x.free_colormap(docked.colormap)?;
        }
        Ok(())
    }

    /// Returns nothing if the bar names none or has gone.
    fn visual_of(&self, tray: Window) -> Result<Option<Visualid>> {
        let (property, kind) = (self.atoms._NET_SYSTEM_TRAY_VISUAL, AtomEnum::VISUALID);
        let asked = self.x.get_property(false, tray, property, kind, 0, 1)?;
        let reply = asked.reply().ok();
        Ok(reply.and_then(|reply| reply.value32()?.next()))
    }

    fn draw(&self) -> Result<()> {
        let Some(docked) = &self.docked else {
            return Ok(());
        };
        let (width, height) = docked.size;
        let pixels = picture(self.private, width.into(), height.into())?;
        let gc = GcontextWrapper::create_gc(&self.x, docked.window, &CreateGCAux::new())?;
        self.x.put_image(
            ImageFormat::Z_PIXMAP,
            docked.window,
            gc.gcontext(),
            width,
            height,
            0,
            0,
            0,
            docked.depth,
            &pixels,
        )?;
        Ok(())
    }
}

/// The icon in grey in the middle of a see-through picture, as the X server takes it.
fn picture(private: bool, width: usize, height: usize) -> Result<Vec<u8>> {
    let name = if private {
        "qlyro-private-symbolic"
    } else {
        "qlyro-symbolic"
    };
    let side = width.min(height);
    let path = format!("{ICONS}/{name}.svg");
    let shape = Pixbuf::from_resource_at_scale(&path, side as i32, side as i32, true)?;
    let (bytes, row) = (shape.read_pixel_bytes(), shape.rowstride() as usize);
    let (left, top) = ((width - side) / 2, (height - side) / 2);
    let mut pixels = vec![0; width * height * 4];
    for y in 0..side {
        for x in 0..side {
            let alpha = bytes[y * row + x * 4 + 3];
            let start = ((top + y) * width + left + x) * 4;
            pixels[start..start + 4].copy_from_slice(&grey(alpha));
        }
    }
    Ok(pixels)
}

/// One pixel as blue, green, red and alpha. The colours are already weakened by the alpha.
fn grey(alpha: u8) -> [u8; 4] {
    let part = (u16::from(GREY) * u16::from(alpha) / 255) as u8;
    [part, part, part, alpha]
}

#[cfg(test)]
mod tests {
    use gtk::gio;

    use super::*;

    #[test]
    fn a_pixel_is_as_strong_as_the_icon_there() {
        assert_eq!(grey(0), [0; 4]);
        assert_eq!(grey(255), [0xf2, 0xf2, 0xf2, 255]);
        assert_eq!(grey(51), [48, 48, 48, 51]);
    }

    #[test]
    fn the_icon_is_in_the_middle_with_nothing_around_it() {
        gio::resources_register_include!("qlyro.gresource").unwrap();
        for private in [false, true] {
            let pixels = picture(private, 40, 24).unwrap();
            assert_eq!(pixels.len(), 40 * 24 * 4);
            let drawn = |pixel: &[u8]| pixel[3] == 255;
            let at = |x: usize, y: usize| &pixels[(y * 40 + x) * 4..][..4];
            assert!(pixels.chunks(4).any(drawn));
            for y in 0..24 {
                for x in (0..8).chain(32..40) {
                    assert_eq!(at(x, y), [0; 4]);
                }
            }
        }
        let usual = picture(false, 24, 24).unwrap();
        assert_ne!(usual, picture(true, 24, 24).unwrap());
    }
}
