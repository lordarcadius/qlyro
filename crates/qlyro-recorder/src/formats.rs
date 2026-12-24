use qlyro_core::{TEXT, URI_LIST};
use x11rb::protocol::xproto::Atom;

/// The mark password managers put on a copy that must not be recorded.
const PASSWORD_MARK: &str = "x-kde-passwordManagerHint";

/// GNOME keeps only this much of a closed app's text, and can cut it inside a character.
pub const KEPT_TEXT_BYTES: usize = 4 * 1024 * 1024;

/// Names for the same plain text, best first. GTK 3 apps change line endings in `text/plain`.
const TEXT_NAMES: [&str; 4] = ["utf8_string", TEXT, "text/plain", "string"];

/// The text GNOME keeps of a closed app has one of these pairs of names.
const KEPT_TEXT_NAMES: [[&str; 2]; 2] = [[TEXT, "UTF8_STRING"], ["text/plain", "STRING"]];

/// Formats of the same picture. One is enough: the one GNOME would keep, or else any other.
const PICTURES: [&str; 13] = [
    "image/png",
    "image/webp",
    "image/jpeg",
    "image/bmp",
    "image/tiff",
    "image/jpg",
    "image/avif",
    "image/heic",
    "image/x-bmp",
    "image/x-ms-bmp",
    "image/ico",
    "image/x-icon",
    "image/vnd.microsoft.icon",
];

/// Its process number follows. LibreOffice pastes its own last copy if the clipboard has this, whatever the content.
const LIBREOFFICE_MARK: &str = "application/x-libreoffice-internal-id-";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub name: String,
    pub target: Atom,
}

/// What to fetch from one copy, judged by the names of the formats it offers.
#[derive(Debug, PartialEq, Eq)]
pub struct Offered {
    /// The main content comes first. The same text can be listed again as a fallback.
    pub wanted: Vec<Wanted>,
    pub password: bool,
    /// Has the shape of what GNOME keeps after the source app closes: plain text or one picture.
    pub bare: bool,
}

impl Offered {
    pub fn new(names: &[(String, Atom)]) -> Self {
        let mut wanted = Vec::new();
        let mut want = |name: &str, target: Atom| {
            wanted.push(Wanted {
                name: name.into(),
                target,
            })
        };
        let find = |wanted: &str| names.iter().find(|(n, _)| n.eq_ignore_ascii_case(wanted));

        if let Some((name, target)) = find(URI_LIST) {
            want(name, *target);
        }
        for name in TEXT_NAMES {
            if let Some((_, target)) = find(name) {
                want(TEXT, *target);
            }
        }
        let picture = PICTURES.iter().find_map(|name| find(name));
        if let Some((name, target)) = picture {
            want(name, *target);
        }
        for (name, target) in names {
            let lower = name.to_ascii_lowercase();
            let known = lower == URI_LIST
                || lower.starts_with("text/plain")
                || PICTURES.contains(&lower.as_str())
                || lower == "application/x-qt-image"
                || lower.starts_with(LIBREOFFICE_MARK)
                || lower.starts_with("application/x-openoffice-bitmap");
            if name.contains('/') && !known {
                want(name, *target);
            }
        }

        let real = names.iter().filter(|(name, _)| !is_protocol_target(name));
        let real: Vec<&str> = real.map(|(name, _)| name.as_str()).collect();
        Self {
            wanted,
            password: find(PASSWORD_MARK).is_some(),
            bare: match real[..] {
                [name] => name.starts_with("image/") || name == TEXT,
                [a, b] => KEPT_TEXT_NAMES
                    .iter()
                    .any(|kept| [[a, b], [b, a]].contains(kept)),
                _ => false,
            },
        }
    }
}

fn is_protocol_target(name: &str) -> bool {
    ["TARGETS", "TIMESTAMP", "MULTIPLE", "SAVE_TARGETS", "DELETE"].contains(&name)
}

/// Older apps send text without saying which encoding it uses.
pub fn to_utf8(data: Vec<u8>) -> Vec<u8> {
    let may_be_cut = data.len() == KEPT_TEXT_BYTES;
    match String::from_utf8(data) {
        Ok(text) => text.into_bytes(),
        Err(error) if may_be_cut && error.utf8_error().error_len().is_none() => {
            let end = error.utf8_error().valid_up_to();
            let mut text = error.into_bytes();
            text.truncate(end);
            text
        }
        Err(error) => {
            let latin1 = error.into_bytes();
            latin1
                .into_iter()
                .map(char::from)
                .collect::<String>()
                .into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offered(names: &[&str]) -> Offered {
        let names: Vec<_> = names
            .iter()
            .zip(1..)
            .map(|(n, i)| (n.to_string(), i))
            .collect();
        Offered::new(&names)
    }

    fn wanted(names: &[&str]) -> Vec<(String, Atom)> {
        let wanted = offered(names).wanted.into_iter();
        wanted.map(|w| (w.name, w.target)).collect()
    }

    fn pairs(list: &[(&str, Atom)]) -> Vec<(String, Atom)> {
        list.iter().map(|(n, a)| (n.to_string(), *a)).collect()
    }

    #[test]
    fn asks_for_text_first_and_keeps_other_names_as_fallback() {
        assert_eq!(
            wanted(&[
                "TARGETS",
                "text/html",
                "STRING",
                "UTF8_STRING",
                "TEXT",
                TEXT
            ]),
            pairs(&[(TEXT, 4), (TEXT, 6), (TEXT, 3), ("text/html", 2)])
        );
        assert_eq!(wanted(&["text/plain;charset=UTF-8"]), pairs(&[(TEXT, 1)]));
        assert_eq!(wanted(&["text/plain;charset=utf-16"]), []);
    }

    #[test]
    fn files_come_before_their_text() {
        assert_eq!(
            wanted(&["UTF8_STRING", "x-special/gnome-copied-files", URI_LIST]),
            pairs(&[
                (URI_LIST, 3),
                (TEXT, 1),
                ("x-special/gnome-copied-files", 2)
            ])
        );
    }

    #[test]
    fn takes_one_format_of_a_picture_and_keeps_animation_and_vectors() {
        assert_eq!(
            wanted(&[
                "image/bmp",
                "image/gif",
                "image/tiff",
                "image/png",
                "image/svg+xml"
            ]),
            pairs(&[("image/png", 4), ("image/gif", 2), ("image/svg+xml", 5)])
        );
        assert_eq!(
            wanted(&["image/bmp", "image/jpeg"]),
            pairs(&[("image/jpeg", 2)])
        );
        assert_eq!(
            wanted(&["image/jpeg", "image/webp"]),
            pairs(&[("image/webp", 2)])
        );
    }

    #[test]
    fn leaves_out_names_that_only_work_inside_one_app() {
        assert_eq!(wanted(&["GTK_TEXT_BUFFER_CONTENTS", "COMPOUND_TEXT"]), []);
        assert_eq!(
            wanted(&["text/html", "application/x-libreoffice-internal-id-2462"]),
            pairs(&[("text/html", 1)])
        );
    }

    #[test]
    fn sees_passwords_and_leftovers() {
        assert!(offered(&[TEXT, "x-kde-passwordManagerHint"]).password);
        assert!(offered(&["TARGETS", "UTF8_STRING", TEXT]).bare);
        assert!(offered(&["text/plain", "STRING"]).bare);
        assert!(offered(&["image/png"]).bare);
        assert!(!offered(&[TEXT, "UTF8_STRING", "text/html"]).bare);
        assert!(!offered(&["UTF8_STRING", "STRING"]).bare);
    }

    #[test]
    fn reads_old_text_encodings() {
        assert_eq!(to_utf8("नमस्ते".into()), "नमस्ते".as_bytes());
        assert_eq!(to_utf8(vec![b'c', 0xE9]), "cé".as_bytes());
    }
}
