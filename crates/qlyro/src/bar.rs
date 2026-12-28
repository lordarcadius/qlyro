//! The icon in the top bar.
//!
//! It is an old-style tray icon, a small X11 window that the bar takes in. GNOME answers a click on
//! the newer kind with a menu, and tells the app nothing about it.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::sleep;
use std::time::Duration;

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
const GREY: u16 = 0xf2;
/// How dark the edge around the icon is, of 255. It shows the icon on a light bar.
const EDGE: u16 = 191;
/// GNOME starts XWayland again after a crash.
const TRY_AGAIN: Duration = Duration::from_secs(2);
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

pub struct Bar {
    private: Arc<AtomicBool>,
    changed: UnixStream,
}

impl Bar {
    pub fn start(choices: async_channel::Sender<Choice>) -> Result<Self> {
        let (changed, news) = UnixStream::pair()?;
        changed.set_nonblocking(true)?;
        news.set_nonblocking(true)?;
        let private = Arc::<AtomicBool>::default();
        let link = Link {
            choices,
            private: private.clone(),
            news,
        };
        std::thread::Builder::new()
            .name("bar".into())
            .spawn(move || link.keep_icon())?;
        Ok(Self { private, changed })
    }

    pub fn show(&self, private: bool) {
        if self.private.swap(private, Ordering::SeqCst) != private {
            // It fails only if the thread has enough such messages waiting already.
            let _ = (&self.changed).write(&[0]);
        }
    }
}

/// The thread's side of `Bar`, which stays when the X server goes.
struct Link {
    choices: async_channel::Sender<Choice>,
    private: Arc<AtomicBool>,
    /// Something to read here means that `private` has changed.
    news: UnixStream,
}

impl Link {
    fn keep_icon(&self) {
        let mut told = false;
        loop {
            let ended = Icon::connect(self).and_then(|icon| {
                told = false;
                icon.run()
            });
            if let Err(error) = ended
                && !told
            {
                eprintln!("qlyro: no icon in the bar: {error:#}");
                told = true;
            }
            sleep(TRY_AGAIN);
        }
    }
}

struct Icon<'a> {
    link: &'a Link,
    x: RustConnection,
    screen: usize,
    atoms: Atoms,
    /// Belongs to the bar that takes icons in.
    selection: Atom,
    docked: Option<Docked>,
}

/// The icon's window in a bar.
struct Docked {
    window: Window,
    colormap: Colormap,
    depth: u8,
    size: (u16, u16),
}

impl<'a> Icon<'a> {
    fn connect(link: &'a Link) -> Result<Self> {
        let (x, screen) = x11rb::connect(None).context("cannot connect to the X server")?;
        let atoms = Atoms::new(&x)?.reply()?;
        let selection = format!("_NET_SYSTEM_TRAY_S{screen}");
        let selection = x.intern_atom(false, selection.as_bytes())?.reply()?.atom;
        Ok(Self {
            link,
            x,
            screen,
            atoms,
            selection,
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

    fn wait(&self) -> Result<()> {
        let mut sources = [
            PollFd::new(self.x.stream(), PollFlags::IN),
            PollFd::new(&self.link.news, PollFlags::IN),
        ];
        match poll(&mut sources, None) {
            Ok(_) | Err(rustix::io::Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
        if let Ok(1..) = (&self.link.news).read(&mut [0; 64]) {
            self.draw()?;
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
        let _ = self.link.choices.try_send(choice);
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
        let private = self.link.private.load(Ordering::SeqCst);
        let pixels = picture(private, width.into(), height.into())?;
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

/// The icon in grey with a dark edge, in the middle of a see-through picture, as the X server takes it.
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
    // One empty line on each side, so that every pixel has neighbours.
    let mut alphas = vec![0; (side + 2) * (side + 2)];
    let place = |x: usize, y: usize| (y + 1) * (side + 2) + x + 1;
    for y in 0..side {
        for x in 0..side {
            alphas[place(x, y)] = bytes[y * row + x * 4 + 3];
        }
    }
    let mut pixels = vec![0; width * height * 4];
    for y in 0..side {
        for x in 0..side {
            let at = place(x, y);
            let near = [at, at - 1, at + 1, at - side - 2, at + side + 2];
            let edge = near.into_iter().map(|at| alphas[at]).max().unwrap_or(0);
            let start = ((top + y) * width + left + x) * 4;
            pixels[start..start + 4].copy_from_slice(&pixel(alphas[at], edge));
        }
    }
    Ok(pixels)
}

/// The icon over its edge, as blue, green, red and alpha. The colours are already weakened by the alpha.
fn pixel(icon: u8, edge: u8) -> [u8; 4] {
    let icon = u16::from(icon);
    let edge = u16::from(edge) * EDGE / 255;
    let grey = (GREY * icon / 255) as u8;
    let alpha = icon + edge * (255 - icon) / 255;
    [grey, grey, grey, alpha as u8]
}

#[cfg(test)]
mod tests {
    use gtk::gio;

    use super::*;

    const DRAWN: [u8; 4] = [0xf2, 0xf2, 0xf2, 255];

    #[test]
    fn a_pixel_is_as_strong_as_the_icon_and_its_edge_there() {
        assert_eq!(pixel(0, 0), [0; 4]);
        assert_eq!(pixel(255, 255), DRAWN);
        assert_eq!(pixel(0, 255), [0, 0, 0, 191]);
        assert_eq!(pixel(51, 51), [48, 48, 48, 51 + 30]);
    }

    #[test]
    fn a_thin_dark_edge_is_around_the_icon_and_nowhere_else() {
        gio::resources_register_include!("qlyro.gresource").unwrap();
        for (private, side) in [(false, 16), (true, 16), (false, 48), (true, 48)] {
            let pixels = picture(private, side, side).unwrap();
            let at = |x: usize, y: usize| &pixels[(y * side + x) * 4..][..4];
            let mut dark = 0;
            for y in 1..side - 1 {
                for x in 1..side - 1 {
                    let near = [at(x - 1, y), at(x + 1, y), at(x, y - 1), at(x, y + 1)];
                    if at(x, y) == DRAWN {
                        assert!(near.iter().all(|pixel| pixel[3] >= 191));
                    }
                    if at(x, y)[0] == 0 && near.iter().all(|pixel| pixel[0] == 0) {
                        assert_eq!(at(x, y)[3], 0);
                    }
                    dark += usize::from(at(x, y)[0] < 32 && at(x, y)[3] > 128);
                }
            }
            assert!(dark > side, "{dark} dark pixels at {side}");
        }
    }

    #[test]
    fn the_icon_is_in_the_middle_with_nothing_around_it() {
        gio::resources_register_include!("qlyro.gresource").unwrap();
        for private in [false, true] {
            let pixels = picture(private, 40, 24).unwrap();
            assert_eq!(pixels.len(), 40 * 24 * 4);
            let at = |x: usize, y: usize| &pixels[(y * 40 + x) * 4..][..4];
            assert!(pixels.chunks(4).any(|pixel| pixel == DRAWN));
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
