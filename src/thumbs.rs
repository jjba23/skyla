// Skýla -- a standalone wallpaper engine for GTK4 Wayland desktops
//
// SPDX-License-Identifier: MIT
// Copyright © Josep Bigorra <jjbigorra@gmail.com>

//! Thumbnails: the picker's small pictures, kept on disk between openings.
//!
//! [`crate::cache`] keeps a handful of *decoded wallpapers* so a rotation does
//! not decode the same 4K JPEG twice.  This module keeps something else: the
//! tile-sized previews the picker draws, one file each, so a picker opened for
//! the second time paints its grid without decoding a single photograph.
//!
//! The distinction matters because the picker is a process that starts, shows a
//! window and exits: an in-memory cache dies with it, and a folder of four
//! hundred photographs re-decodes four hundred full-size images every time a
//! key is pressed.  A thumbnail on disk turns that into four hundred reads of a
//! 164x96 PNG -- and the daemon warms those files while it is doing nothing
//! else (see [`crate::surface`]), so the first open after a session starts is
//! quick and every one after it is immediate.
//!
//! Three rules shape the cache.
//!
//! *A file is its own key.*  The name of a thumbnail is a hash of the picture's
//! path, modification time and length, plus the size that was asked for: an
//! edited picture is a different name and is decoded again, and a display
//! whose scale changed asks for a size the cache has never stored instead of
//! being handed a thumbnail that would be a blur.
//!
//! *A write is a rename.*  A thumbnail is written beside its final name and
//! renamed over it, so a picker reading the cache while the daemon warms it sees
//! a whole file or no file, never half of one.  Two processes warming the same
//! picture do the same work twice and agree about the answer, which costs one
//! decode and cannot produce a wrong tile.
//!
//! *No cache directory is not a failure.*  A machine with no `HOME` decodes
//! thumbnails the way it always did; nothing here is allowed to be the reason a
//! tile does not appear.

use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gtk4 as gtk;

/// The version of the thumbnail format, mixed into every key.
///
/// Bumping it is how a change to *how* thumbnails are made (a different
/// scaling filter, a different format) invalidates every stored one without
/// asking anybody to empty a directory by hand.
const FORMAT: u32 = 1;

/// How many thumbnails the cache keeps.  Four hundred is the most a picker
/// shows, so this is five collections' worth: a second screen or a changed
/// scale fits beside the first without evicting it, and a wall of pictures
/// cannot grow the cache without end.
const CAPACITY: usize = 2048;

/// How many new thumbnails are written before the cache is measured again.
/// Pruning reads a directory, so it is not something to do per picture.
const PRUNE_EVERY: usize = 64;

/// A part file this old is a write that no process is still making.
const STALE_PART: Duration = Duration::from_secs(3600);

/// The FNV-1a offset basis: the key is a hash of the picture, so it only has to
/// be stable and spread out, not cryptographic.
const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;

const PRIME: u64 = 0x0000_0100_0000_01b3;

thread_local! {
    /// Thumbnails written by this process since it started.
    static WRITTEN: Cell<usize> = const { Cell::new(0) };
}

/// The directory thumbnails live in, or `None` when this machine has no cache
/// directory to put them in.
///
/// `XDG_CACHE_HOME` is honoured, with the documented `~/.cache` fallback -- the
/// same rule [`crate::control::state_file`] follows for the state file, since a
/// cache is cache and belongs nowhere a person has to look at it.
pub fn directory() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .map(|home| home.join(".cache"))
        })?;

    Some(base.join("skyla").join("thumbnails"))
}

/// Whether a thumbnail of PICTURE at WIDTH by HEIGHT device pixels is already
/// stored.  This is a directory lookup: nothing is decoded.
pub fn holds(picture: &Path, width: i32, height: i32) -> bool {
    directory().is_some_and(|directory| holds_in(&directory, picture, width, height))
}

/// Decode PICTURE at the size a tile shows it and keep the thumbnail.
///
/// Warming a cache is an optimisation, so a picture that cannot be read is not
/// an error: the picker will draw its placeholder when it gets there.
pub fn warm(picture: &Path, width: i32, height: i32) {
    if let Some(directory) = directory() {
        warm_in(&directory, picture, width, height);
    }
}

/// The thumbnail of PICTURE at WIDTH by HEIGHT device pixels.
///
/// A stored thumbnail is read; a miss decodes the picture at the tile's own
/// size -- never a full decode followed by a scale -- and stores the result for
/// the next opening.  `None` when the picture cannot be decoded at all, which
/// is the picker's placeholder.
pub fn texture(picture: &Path, width: i32, height: i32) -> Option<gtk::gdk::Texture> {
    match directory() {
        Some(directory) => texture_in(&directory, picture, width, height),
        None => decode(picture, width, height).map(|pixbuf| gtk::gdk::Texture::for_pixbuf(&pixbuf)),
    }
}

// ---------------------------------------------------------------------------
// The cache, with its directory as an argument
// ---------------------------------------------------------------------------

/// The file a thumbnail of PICTURE at this size is stored in.
fn path_in(directory: &Path, picture: &Path, width: i32, height: i32) -> PathBuf {
    directory.join(name_of(picture, width, height))
}

/// What a stored thumbnail is called.
///
/// The picture's path, its modification time, its length and the size asked for
/// go into one hash: the name says which picture this is *and* which version of
/// it, so a picture edited in place is a name the cache has never seen.
fn name_of(picture: &Path, width: i32, height: i32) -> String {
    let metadata = fs::metadata(picture).ok();
    let modified = metadata
        .as_ref()
        .and_then(|metadata| metadata.modified().ok())
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_nanos());
    let length = metadata.as_ref().map_or(0, fs::Metadata::len);
    // The daemon warms what the picker reads, and the two are separate
    // processes with separate working directories: a path has to mean the same
    // thing in both of them or the cache is warm in a name nobody asks for.
    let absolute = std::path::absolute(picture).unwrap_or_else(|_| picture.to_owned());

    let mut hash = fnv1a(OFFSET, &FORMAT.to_le_bytes());

    hash = fnv1a(hash, absolute.as_os_str().as_encoded_bytes());
    hash = fnv1a(hash, &modified.to_le_bytes());
    hash = fnv1a(hash, &length.to_le_bytes());
    hash = fnv1a(hash, &width.to_le_bytes());
    hash = fnv1a(hash, &height.to_le_bytes());

    format!("{hash:016x}.png")
}

fn fnv1a(mut hash: u64, bytes: &[u8]) -> u64 {
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(PRIME);
    }

    hash
}

fn holds_in(directory: &Path, picture: &Path, width: i32, height: i32) -> bool {
    path_in(directory, picture, width, height).is_file()
}

fn warm_in(directory: &Path, picture: &Path, width: i32, height: i32) {
    let file = path_in(directory, picture, width, height);

    if file.is_file() {
        return;
    }

    if let Some(pixbuf) = decode(picture, width, height) {
        store(&file, &pixbuf);
    }
}

fn texture_in(
    directory: &Path,
    picture: &Path,
    width: i32,
    height: i32,
) -> Option<gtk::gdk::Texture> {
    let file = path_in(directory, picture, width, height);

    if let Some(texture) = read(&file) {
        return Some(texture);
    }

    let pixbuf = decode(picture, width, height)?;
    let texture = gtk::gdk::Texture::for_pixbuf(&pixbuf);

    store(&file, &pixbuf);

    Some(texture)
}

/// The texture a stored thumbnail holds.
///
/// A file that cannot be read is a miss, not a failure: the picture is decoded
/// and the file is written again over it.
fn read(file: &Path) -> Option<gtk::gdk::Texture> {
    let pixbuf = gdk_pixbuf::Pixbuf::from_file(file).ok()?;

    Some(gtk::gdk::Texture::for_pixbuf(&pixbuf))
}

/// Decode PICTURE at the tile's size, keeping its aspect ratio exactly as the
/// tile's `ContentFit::Cover` expects.
fn decode(picture: &Path, width: i32, height: i32) -> Option<gdk_pixbuf::Pixbuf> {
    gdk_pixbuf::Pixbuf::from_file_at_scale(picture, width.max(1), height.max(1), true).ok()
}

fn store(file: &Path, pixbuf: &gdk_pixbuf::Pixbuf) {
    let Some(directory) = file.parent() else {
        return;
    };

    if fs::create_dir_all(directory).is_err() {
        return;
    }

    // The temporary name carries the process: two processes warming the same
    // picture write two files and rename them over the same name, which is a
    // duplicate decode and never a mixed one.
    let temporary = file.with_extension(format!("{}.part", std::process::id()));

    if pixbuf.savev(&temporary, "png", &[]).is_err() {
        let _ = fs::remove_file(&temporary);

        return;
    }

    if fs::rename(&temporary, file).is_err() {
        let _ = fs::remove_file(&temporary);

        return;
    }

    written(directory);
}

/// Count one stored thumbnail, and measure the cache once every so often.
fn written(directory: &Path) {
    let count = WRITTEN.with(|slot| {
        let count = slot.get().wrapping_add(1);

        slot.set(count);

        count
    });

    if count.is_multiple_of(PRUNE_EVERY) {
        prune_in(directory, CAPACITY);
    }
}

/// Remove the oldest thumbnails past CAPACITY, and any part file old enough
/// that no process can still be writing it.
///
/// What the cache forgets is what it can afford to rebuild: a thumbnail is a
/// few kilobytes and one decode, and a picture that comes around again is
/// warmed again the next time the daemon has a spare turn.
fn prune_in(directory: &Path, capacity: usize) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    let now = SystemTime::now();
    let mut stored: Vec<(SystemTime, PathBuf)> = Vec::new();

    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        let Ok(modified) = metadata.modified() else {
            continue;
        };

        match path.extension().and_then(|extension| extension.to_str()) {
            Some("part") => {
                if now
                    .duration_since(modified)
                    .is_ok_and(|age| age > STALE_PART)
                {
                    let _ = fs::remove_file(&path);
                }
            }
            Some("png") => stored.push((modified, path)),
            _ => {}
        }
    }

    if stored.len() <= capacity {
        return;
    }

    let excess = stored.len() - capacity;

    stored.sort();

    for (_, file) in stored.into_iter().take(excess) {
        let _ = fs::remove_file(file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::prelude::*;

    /// A directory of this test's own, so a run never writes into the cache of
    /// the person running it.
    fn workspace(name: &str) -> PathBuf {
        let directory =
            std::env::temp_dir().join(format!("skyla-thumbs-{}-{name}", std::process::id()));

        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).expect("a temporary directory");

        directory
    }

    /// A picture on disk, of the given colour so two of them differ.  It goes
    /// in a directory of its own: a cache that counted the collection as
    /// thumbnails would be a cache that prunes what it is caching.
    fn picture(directory: &Path, name: &str, red: u8) -> PathBuf {
        let folder = directory.join("pictures");

        fs::create_dir_all(&folder).expect("a picture directory");

        let path = folder.join(name);
        let pixbuf = gdk_pixbuf::Pixbuf::new(gdk_pixbuf::Colorspace::Rgb, false, 8, 64, 48)
            .expect("a pixbuf");

        pixbuf.fill(0x0000_00ff | (u32::from(red) << 24));
        pixbuf.savev(&path, "png", &[]).expect("a picture");

        path
    }

    fn thumbnails(directory: &Path) -> Vec<PathBuf> {
        let Ok(entries) = fs::read_dir(directory) else {
            return Vec::new();
        };
        let mut thumbnails: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "png"))
            .collect();

        thumbnails.sort();

        thumbnails
    }

    #[test]
    fn a_thumbnail_is_named_after_its_picture_its_version_and_its_size() {
        let directory = workspace("name");
        let path = picture(&directory, "a.png", 10);

        let first = name_of(&path, 164, 96);

        assert_eq!(
            first,
            name_of(&path, 164, 96),
            "the same question, the same name"
        );
        assert_ne!(
            first,
            name_of(&path, 164, 192),
            "a display at twice the scale is a thumbnail of its own"
        );
        assert_ne!(first, name_of(&path, 328, 96));

        // A picture edited in place is a name the cache has never stored.
        let edited = picture(&directory, "a.png", 200);

        assert_ne!(first, name_of(&edited, 164, 96));

        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn a_warmed_thumbnail_is_a_hit_and_comes_back_as_the_picture() {
        let directory = workspace("round-trip");
        let cache = directory.join("cache");
        let path = picture(&directory, "a.png", 40);

        assert!(
            !holds_in(&cache, &path, 164, 96),
            "nothing is stored before anything is warmed"
        );

        warm_in(&cache, &path, 164, 96);

        assert!(
            holds_in(&cache, &path, 164, 96),
            "the warm thumbnail is stored"
        );
        assert_eq!(thumbnails(&cache).len(), 1);

        let texture = texture_in(&cache, &path, 164, 96).expect("the stored thumbnail");

        assert_eq!(
            (texture.width(), texture.height()),
            (128, 96),
            "a 64x48 picture keeps its shape inside a 164x96 tile"
        );
        assert_eq!(
            thumbnails(&cache).len(),
            1,
            "reading a stored thumbnail stores nothing new"
        );

        // A miss decodes the picture, stores it, and hands back the same size.
        let texture = texture_in(&cache, &path, 100, 100).expect("a decoded thumbnail");

        assert_eq!((texture.width(), texture.height()), (100, 75));
        assert_eq!(
            thumbnails(&cache).len(),
            2,
            "each size is a file of its own"
        );

        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn a_picture_this_machine_cannot_decode_is_not_a_thumbnail() {
        let directory = workspace("undecodable");
        let cache = directory.join("cache");
        let path = directory.join("notes.txt");

        fs::write(&path, b"not a picture").expect("a file");

        assert!(texture_in(&cache, &path, 164, 96).is_none());
        warm_in(&cache, &path, 164, 96);

        assert!(thumbnails(&cache).is_empty(), "nothing was stored");
        assert!(!holds_in(&cache, &path, 164, 96));

        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn the_cache_forgets_the_oldest_rather_than_growing_without_end() {
        let directory = workspace("prune");
        let cache = directory.join("cache");

        for index in 0..5 {
            let path = picture(&directory, &format!("{index}.png"), index as u8);

            warm_in(&cache, &path, 164, 96);
        }

        assert_eq!(thumbnails(&cache).len(), 5);

        prune_in(&cache, 3);

        assert_eq!(thumbnails(&cache).len(), 3, "the cache is its capacity");

        // A capacity larger than the cache removes nothing.
        prune_in(&cache, 100);

        assert_eq!(thumbnails(&cache).len(), 3);

        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn a_partial_write_is_not_a_thumbnail_of_anybody() {
        let directory = workspace("part");
        let cache = directory.join("cache");
        let part = cache.join("ffffffffffffffff.9999.part");

        fs::create_dir_all(&cache).expect("a cache directory");
        fs::write(&part, b"half a thumbnail").expect("a part file");

        for index in 0..3 {
            let path = picture(&directory, &format!("{index}.png"), index as u8);

            warm_in(&cache, &path, 164, 96);
        }

        prune_in(&cache, 1);

        assert_eq!(thumbnails(&cache).len(), 1);
        assert!(
            part.is_file(),
            "a part file being written now is nobody's to remove"
        );

        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn the_cache_lives_under_the_cache_directory() {
        let directory = directory().expect("a cache directory in a test environment");

        assert!(directory.ends_with("skyla/thumbnails"), "{directory:?}");
    }
}
