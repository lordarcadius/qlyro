use std::borrow::Cow;

pub const TEXT: &str = "text/plain;charset=utf-8";
pub const URI_LIST: &str = "text/uri-list";

/// How much of an item can be searched.
const SEARCHABLE_BYTES: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text = 0,
    Image = 1,
    Files = 2,
}

impl Kind {
    pub(crate) fn from_i64(value: i64) -> Self {
        match value {
            1 => Kind::Image,
            2 => Kind::Files,
            _ => Kind::Text,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Format {
    pub name: String,
    pub data: Vec<u8>,
}

/// One copy: every format its app offered, and which of them is the main content.
#[derive(Clone, Debug)]
pub struct Clip {
    kind: Kind,
    main: usize,
    formats: Vec<Format>,
    pub(crate) cut_short: bool,
}

impl Clip {
    /// Returns `None` when no format can be shown in a history.
    pub fn new(formats: Vec<Format>) -> Option<Self> {
        let find = |wanted: &dyn Fn(&Format) -> bool| {
            formats.iter().position(|f| !f.data.is_empty() && wanted(f))
        };
        let (kind, main) = find(&|f| f.name == URI_LIST && f.data.starts_with(b"file://"))
            .map(|i| (Kind::Files, i))
            .or_else(|| find(&|f| f.name == TEXT).map(|i| (Kind::Text, i)))
            .or_else(|| find(&|f| f.name.starts_with("image/")).map(|i| (Kind::Image, i)))
            .or_else(|| find(&|f| f.name.starts_with("text/")).map(|i| (Kind::Text, i)))?;
        Some(Self {
            kind,
            main,
            formats,
            cut_short: false,
        })
    }

    /// Some formats may be missing, so it must not replace the formats of an item in the history.
    pub fn cut_short(mut self) -> Self {
        self.cut_short = true;
        self
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    pub fn formats(&self) -> &[Format] {
        &self.formats
    }

    pub fn main(&self) -> &[u8] {
        &self.formats[self.main].data
    }

    pub fn size(&self) -> usize {
        self.formats.iter().map(|f| f.data.len()).sum()
    }

    /// Identifies the content. Two copies with the same hash are the same history item.
    pub(crate) fn hash(&self) -> [u8; 32] {
        let mut hasher = blake3::Hasher::new();
        hasher.update(&[self.kind as u8]);
        hasher.update(self.main());
        hasher.finalize().into()
    }

    /// Removes the spaces around the plain text. Returns `None` when only spaces were copied.
    pub(crate) fn trimmed(mut self) -> Option<Self> {
        for format in self.formats.iter_mut().filter(|f| f.name == TEXT) {
            if let Ok(text) = std::str::from_utf8(&format.data) {
                format.data = text.trim().as_bytes().to_vec();
            }
        }
        if !self.main().is_empty() {
            return Some(self);
        }
        self.formats.retain(|f| !f.data.is_empty());
        let cut_short = self.cut_short;
        let rest = Self::new(self.formats).filter(|clip| clip.kind != Kind::Text)?;
        Some(Self { cut_short, ..rest })
    }

    pub(crate) fn searchable_text(&self) -> String {
        match self.kind {
            Kind::Image => imagesize::blob_size(self.main())
                .map(|size| format!("{} × {}", size.width, size.height))
                .unwrap_or_default(),
            Kind::Text => start_of(self.main()).into_owned(),
            Kind::Files => file_paths(&start_of(self.main())),
        }
    }
}

/// Leaves only the plain text of a copy. A copy without text stays as it is.
pub fn only_text(formats: Vec<Format>) -> Vec<Format> {
    let find = |name: &str| {
        formats
            .iter()
            .find(|f| f.name == name && !f.data.is_empty())
    };
    let text = match (find(TEXT), find(URI_LIST)) {
        (Some(text), _) => text.data.clone(),
        (None, Some(files)) => file_paths(&String::from_utf8_lossy(&files.data)).into_bytes(),
        (None, None) => return formats,
    };
    vec![Format {
        name: TEXT.into(),
        data: text,
    }]
}

fn file_paths(list: &str) -> String {
    list.lines()
        .map(|line| decode_percent(line.strip_prefix("file://").unwrap_or(line)))
        .collect::<Vec<_>>()
        .join("\n")
}

fn start_of(data: &[u8]) -> Cow<'_, str> {
    let mut end = data.len().min(SEARCHABLE_BYTES);
    while end < data.len() && end > 0 && data[end] & 0xC0 == 0x80 {
        end -= 1;
    }
    String::from_utf8_lossy(&data[..end])
}

fn decode_percent(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let code = (bytes[i] == b'%')
            .then(|| text.get(i + 1..i + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        out.push(code.unwrap_or(bytes[i]));
        i += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(formats: &[(&str, &[u8])]) -> Option<Clip> {
        Clip::new(
            formats
                .iter()
                .map(|(name, data)| Format {
                    name: name.to_string(),
                    data: data.to_vec(),
                })
                .collect(),
        )
    }

    #[test]
    fn finds_the_kind_from_the_formats() {
        let kind = |formats: &[(&str, &[u8])]| clip(formats).map(|c| c.kind());
        assert_eq!(
            kind(&[("image/png", b"x"), (TEXT, b"42")]),
            Some(Kind::Text)
        );
        assert_eq!(
            kind(&[("text/html", b"<img>"), ("image/png", b"x")]),
            Some(Kind::Image)
        );
        assert_eq!(
            kind(&[(TEXT, b"/a"), (URI_LIST, b"file:///a")]),
            Some(Kind::Files)
        );
        assert_eq!(
            kind(&[(TEXT, b"https://a.b"), (URI_LIST, b"https://a.b")]),
            Some(Kind::Text)
        );
        assert_eq!(kind(&[("text/html", b"<b>a</b>")]), Some(Kind::Text));
        assert_eq!(kind(&[(TEXT, b"")]), None);
        assert_eq!(kind(&[("application/x-private", b"x")]), None);
    }

    #[test]
    fn file_names_are_searchable_as_the_user_sees_them() {
        let files = clip(&[(
            URI_LIST,
            "file:///home/a/My%20File%e2%82%b9.txt\r\n".as_bytes(),
        )]);
        assert_eq!(files.unwrap().searchable_text(), "/home/a/My File₹.txt");
    }

    #[test]
    fn only_text_leaves_the_plain_text_or_the_paths() {
        let format = |name: &str, data: &str| Format {
            name: name.into(),
            data: data.into(),
        };
        let rich = vec![format("text/html", "<b>a</b>"), format(TEXT, "a")];
        assert_eq!(only_text(rich), [format(TEXT, "a")]);
        let files = vec![format(URI_LIST, "file:///a%20b\r\nfile:///c\r\n")];
        assert_eq!(only_text(files), [format(TEXT, "/a b\n/c")]);
        let picture = vec![format("image/png", "x")];
        assert_eq!(only_text(picture.clone()), picture);
    }

    #[test]
    fn long_text_is_cut_between_characters() {
        let text = "न".repeat(SEARCHABLE_BYTES);
        let cut = clip(&[(TEXT, text.as_bytes())]).unwrap().searchable_text();
        assert_eq!(cut.len(), SEARCHABLE_BYTES / 3 * 3);
        assert!(text.starts_with(&cut));
    }
}
