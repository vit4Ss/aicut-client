//! Embedded assets (icons + sample images). Debug builds read from disk, release builds embed.

use std::borrow::Cow;

use anyhow::Result;
use gpui::{img, AssetSource, Img, ImageSource, Resource, SharedString};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "assets"]
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(Self::get(path).map(|f| f.data))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(Self::iter().filter(|p| p.starts_with(path)).map(SharedString::from).collect())
    }
}

/// An image from the embedded `assets/images` folder.
pub fn image(name: &str) -> Img {
    img(ImageSource::Resource(Resource::Embedded(format!("images/{name}").into())))
}
