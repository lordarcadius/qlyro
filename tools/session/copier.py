"""A small GTK 4 app that copies known content when a number key is pressed."""
import gi

gi.require_version("Gdk", "4.0")
gi.require_version("Gtk", "4.0")
from gi.repository import Gdk, GLib, Gtk

TEXT = "text/plain;charset=utf-8"


def picture(colour):
    from gi.repository import GdkPixbuf
    pixbuf = GdkPixbuf.Pixbuf.new(GdkPixbuf.Colorspace.RGB, False, 8, 64, 64)
    pixbuf.fill(colour)
    return bytes(pixbuf.save_to_bufferv("png", [], [])[1])


COPIES = {
    "1": [(TEXT, "GTK 4 नमस्ते 🎉".encode()), ("text/html", b"<b>GTK 4</b>")],
    "2": [("image/png", picture(0x3366CCFF))],
    "3": [("text/uri-list", b"file:///etc/hostname\r\n"), (TEXT, b"/etc/hostname"),
          ("x-special/gnome-copied-files", b"copy\nfile:///etc/hostname")],
    "4": [(TEXT, b"hunter2"), ("x-kde-passwordManagerHint", b"secret")],
    "6": [(TEXT, b"0123456789abcde\n" * (100 * 65536))],
    "7": [(TEXT, b"a second copy..\n" * (100 * 65536))],
    "8": [(TEXT, b"over the limit.\n" * (10 * 65536))],
    "9": [("text/plain", b"old password"), ("x-kde-passwordManagerHint", b"secret")],
    "0": [("image/png", picture(0xCC6633FF)), ("image/svg+xml", b"<svg xmlns='http://www.w3.org/2000/svg'/>")],
}


class App(Gtk.Application):
    def do_activate(self):
        window = Gtk.ApplicationWindow(application=self, title="Copier")
        keys = Gtk.EventControllerKey()
        keys.connect("key-pressed", self.pressed)
        window.add_controller(keys)
        window.present()
        self.clipboard = window.get_clipboard()

    def copy(self, formats):
        providers = [Gdk.ContentProvider.new_for_bytes(name, GLib.Bytes.new(data)) for name, data in formats]
        self.clipboard.set_content(Gdk.ContentProvider.new_union(providers))

    def pressed(self, _keys, value, *_):
        name = Gdk.keyval_name(value)
        if name in COPIES:
            self.copy(COPIES[name])
        elif name == "5":
            self.count = 0
            GLib.timeout_add(20, self.next_quick_copy)

    def next_quick_copy(self):
        self.copy([(TEXT, f"quick {self.count}".encode())])
        self.count += 1
        return self.count < 50


App(application_id="test.qlyro.copier").run()
