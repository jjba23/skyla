// Skýla -- a standalone wallpaper engine for GTK4 Wayland desktops
//
// SPDX-License-Identifier: MIT
// Copyright © Josep Bigorra <jjbigorra@gmail.com>

//! Decoded wallpapers, kept for the next time they are wanted.
//!
//! A rotation over a handful of pictures re-decodes the same files forever, and
//! every settings save, hotplug or resolution change used to decode the current
//! picture again from scratch.  A decode is the expensive part of showing a
//! wallpaper -- a 4K JPEG is tens of milliseconds and a phone camera's are
//! hundreds -- so this module keeps the last few decodings around, keyed by the
//! file's path, size and modification time: a picture edited on disk is a
//! different key and is read again.
//!
//! The cache is main-thread only, because a `GdkTexture` and a
//! `GdkPixbufAnimation` are.  Nothing here is shared between threads.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

use gdk_pixbuf::prelude::*;
use gtk4 as gtk;

/// How many decoded wallpapers are kept.  Two are on screen or in flight at
/// once (the picture leaving and the one arriving), and the rest are the next
/// few rotations: enough to make a collection of a dozen pictures feel
/// instant, small enough that a wall of 8K photographs cannot eat the machine.
const CAPACITY: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Key {
    path: PathBuf,
    modified: Option<SystemTime>,
    length: u64,
}

impl Key {
    fn of(path: &Path) -> Self {
        let metadata = std::fs::metadata(path).ok();

        Self {
            path: path.to_owned(),
            modified: metadata
                .as_ref()
                .and_then(|metadata| metadata.modified().ok()),
            length: metadata.map(|metadata| metadata.len()).unwrap_or(0),
        }
    }
}

enum Source {
    Animation(Rc<gdk_pixbuf::PixbufAnimation>),
    Texture(gtk::gdk::Texture),
}

struct Entry {
    key: Key,
    source: Source,
    /// The texture of a still picture, built the first time it is asked for.
    texture: Option<gtk::gdk::Texture>,
}

/// A wallpaper the surface can paint.
#[derive(Clone)]
pub enum Media {
    /// One picture: paint the texture and stop.
    Still(gtk::gdk::Texture),
    /// Many frames, walked by the caller at their own delays.
    Animated(Rc<gdk_pixbuf::PixbufAnimation>),
}

impl Entry {
    fn media(&mut self) -> Result<Media, String> {
        match &self.source {
            Source::Texture(texture) => Ok(Media::Still(texture.clone())),
            Source::Animation(animation) => {
                if !animation.is_static_image() {
                    return Ok(Media::Animated(animation.clone()));
                }

                if self.texture.is_none() {
                    let pixbuf = animation.static_image().ok_or_else(|| {
                        format!("'{}' has no picture in it", self.key.path.display())
                    })?;

                    self.texture = Some(gtk::gdk::Texture::for_pixbuf(&pixbuf));
                }

                match self.texture.clone() {
                    Some(texture) => Ok(Media::Still(texture)),
                    None => Err(format!(
                        "'{}' could not be decoded",
                        self.key.path.display()
                    )),
                }
            }
        }
    }
}

/// The last few decoded wallpapers, most recently used last.
#[derive(Default)]
pub struct TextureCache {
    entries: VecDeque<Entry>,
}

impl TextureCache {
    pub const fn new() -> Self {
        Self {
            entries: VecDeque::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Whether PATH is decoded and ready, as of the file on disk right now.
    pub fn holds(&self, path: &Path) -> bool {
        let key = Key::of(path);

        self.entries.iter().any(|entry| entry.key == key)
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// PATH, decoded once and then kept.
    ///
    /// A miss decodes the file on this thread; a hit costs a hash and a list
    /// walk.
    pub fn load(&mut self, path: &Path) -> Result<Media, String> {
        let key = Key::of(path);

        if let Some(index) = self.entries.iter().position(|entry| entry.key == key) {
            let mut entry = self.entries.remove(index).expect("the index is in range");

            entry.key = key;
            let media = entry.media()?;

            self.push(entry);

            return Ok(media);
        }

        let mut entry = decode(path, key)?;
        let media = entry.media()?;

        self.push(entry);

        Ok(media)
    }

    /// Decode PATH and keep it, ignoring a file that cannot be read: warming a
    /// cache is an optimisation, never something that can fail a wallpaper.
    pub fn warm(&mut self, path: &Path) {
        let _ = self.load(path);
    }

    fn push(&mut self, entry: Entry) {
        self.entries.push_back(entry);

        while self.entries.len() > CAPACITY {
            self.entries.pop_front();
        }
    }
}

fn decode(path: &Path, key: Key) -> Result<Entry, String> {
    // The animation loader handles every still format as a one-frame
    // animation, and it is the only thing that can walk a GIF.
    if let Ok(animation) = gdk_pixbuf::PixbufAnimation::from_file(path) {
        return Ok(Entry {
            key,
            source: Source::Animation(Rc::new(animation)),
            texture: None,
        });
    }

    // GDK's own loader may know a format gdk-pixbuf does not: SVG is the one
    // that matters on a desktop.
    match gtk::gdk::Texture::from_filename(path) {
        Ok(texture) => Ok(Entry {
            key,
            source: Source::Texture(texture),
            texture: None,
        }),
        Err(error) => Err(format!(
            "cannot decode wallpaper '{}': {error}",
            path.display()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_notices_a_rewritten_file() {
        let directory = tempfile::tempdir().expect("a temporary directory");
        let path = directory.path().join("picture.png");

        std::fs::write(&path, b"first").expect("write the picture");

        let first = Key::of(&path);

        assert_eq!(first.path, path);
        assert_eq!(first.length, 5);

        std::fs::write(&path, b"a longer second write").expect("write the picture again");

        let second = Key::of(&path);

        assert_ne!(first, second, "a rewritten picture is a different key");
    }

    #[test]
    fn a_missing_file_is_a_key_of_its_own() {
        let key = Key::of(Path::new("/nonexistent/skyla/picture.png"));

        assert_eq!(key.length, 0);
        assert_eq!(key.modified, None);
        assert!(!TextureCache::new().holds(Path::new("/nonexistent/x.png")));
    }
}
