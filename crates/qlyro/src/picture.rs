//! Decodes pictures on their own thread, because a large one takes a while.

use std::io::Cursor;
use std::path::Path;

use anyhow::{Context, Result};
use gtk::{gdk, glib};
use image::{DynamicImage, ImageReader, imageops};
use qlyro_core::Store;

/// Twice the size on screen, for screens that show everything at double size.
const THUMBNAIL: u32 = 64;

pub struct Pictures {
    store: Store,
}

impl Pictures {
    pub fn open(history: &Path) -> Result<Self> {
        Ok(Self {
            store: Store::open(history)?,
        })
    }

    pub fn thumbnail(&self, id: i64) -> Result<Option<gdk::Texture>> {
        let small = |picture: DynamicImage| {
            let (width, height) = (picture.width(), picture.height());
            let side = width.min(height);
            let (x, y) = ((width - side) / 2, (height - side) / 2);
            let square = picture.crop_imm(x, y, side, side);
            texture(square.thumbnail_exact(THUMBNAIL, THUMBNAIL))
        };
        Ok(self.decode(id)?.map(small))
    }

    /// The picture, made smaller if it does not fit.
    pub fn fitted(&self, id: i64, width: u32, height: u32) -> Result<Option<gdk::Texture>> {
        let fit = |picture: DynamicImage| {
            if picture.width() <= width && picture.height() <= height {
                texture(picture)
            } else {
                texture(picture.resize(width, height, imageops::FilterType::Triangle))
            }
        };
        Ok(self.decode(id)?.map(fit))
    }

    /// Returns `None` when the item is gone.
    fn decode(&self, id: i64) -> Result<Option<DynamicImage>> {
        let formats = self.store.formats(id)?.unwrap_or_default();
        let Some(format) = formats.iter().find(|f| f.name.starts_with("image/")) else {
            return Ok(None);
        };
        let reader = ImageReader::new(Cursor::new(&format.data)).with_guessed_format()?;
        let picture = reader.decode().context("cannot show a picture")?;
        Ok(Some(picture))
    }
}

fn texture(picture: DynamicImage) -> gdk::Texture {
    let pixels = picture.into_rgba8();
    let (width, height) = pixels.dimensions();
    let bytes = glib::Bytes::from_owned(pixels.into_raw());
    let format = gdk::MemoryFormat::R8g8b8a8;
    gdk::MemoryTexture::new(
        width as i32,
        height as i32,
        format,
        &bytes,
        width as usize * 4,
    )
    .into()
}

#[cfg(test)]
mod tests {
    use gtk::prelude::*;
    use qlyro_core::{Clip, Format};

    use super::*;

    fn save(store: &mut Store, picture: Option<(u32, u32)>, copied: i64) {
        let data = match picture {
            Some((width, height)) => {
                let mut png = Cursor::new(Vec::new());
                DynamicImage::new_rgb8(width, height)
                    .write_to(&mut png, image::ImageFormat::Png)
                    .unwrap();
                png.into_inner()
            }
            None => b"broken".to_vec(),
        };
        let name = "image/png".into();
        let clip = Clip::new(vec![Format { name, data }]).unwrap();
        store.save(clip, copied).unwrap();
    }

    #[test]
    fn makes_pictures_as_small_as_needed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.db");
        let mut pictures = Pictures::open(&path).unwrap();
        save(&mut pictures.store, Some((300, 20)), 1);
        save(&mut pictures.store, Some((1, 900)), 2);
        save(&mut pictures.store, None, 3);
        let size = |texture: gdk::Texture| (texture.width(), texture.height());
        for id in [1, 2] {
            let thumbnail = pictures.thumbnail(id).unwrap().unwrap();
            assert_eq!(size(thumbnail), (64, 64));
        }
        let fitted = |id| size(pictures.fitted(id, 100, 100).unwrap().unwrap());
        assert_eq!(fitted(1), (100, 7));
        assert_eq!(fitted(2), (1, 100));
        assert!(pictures.fitted(3, 100, 100).is_err());
        assert!(pictures.fitted(4, 100, 100).unwrap().is_none());
    }
}
