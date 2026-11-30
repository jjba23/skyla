// Skýla -- a standalone wallpaper engine for GTK4 Wayland desktops
//
// SPDX-License-Identifier: MIT
// Copyright © Josep Bigorra <jjbigorra@gmail.com>

//! The words a person, a keybinding or a bar button uses to change the picture.
//!
//! Skýla owns the background: it draws the picture, and it rotates the
//! collection on its own clock.  What it could not do until now was be *told*
//! which picture to show, so a desktop that wanted a key for it kept a second
//! program that wrote Skýla's settings file - the file a renderer owns - and
//! hoped the two never disagreed about whose choice was on screen.
//!
//! This module is the answer: the choice lives in a state file Skýla writes and
//! watches, and one short-lived process per verb writes it.  The verbs are the
//! previous front end's own words - `next`, `prev`, `random`, `set PATH`,
//! `restore`, `current`, `list` - so a keybinding, a bar button or a program
//! that called it keeps working, and the engine becomes the one owner of what
//! the background is showing.
//!
//! Nothing here needs a display: a verb reads the settings the same way the
//! daemon does (see [`crate::settings`]) and exits.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::Settings;
use crate::collection::{collect, is_usable};
use crate::rotation::step_path;

/// The verbs, in the order the usage line prints them.
pub const VERBS: [&str; 8] = [
    "next", "prev", "random", "set", "restore", "current", "list", "help",
];

/// The line a verb prints when it does not know what was asked.
///
/// `pick` is listed because it is a word the program answers to, though the
/// picker is a window rather than a line: `main` starts it before this module
/// is reached.
pub const USAGE: &str = "skyla [next|prev|random|set PATH|restore|current|list|pick]\n";

/// Whether `word` names a verb rather than an option.
///
/// The check is on the first argument alone: `skyla --interval 30` is the
/// daemon, `skyla next` is a picture.
pub fn is_verb(word: &str) -> bool {
    VERBS.contains(&word)
}

/// Where the chosen picture is recorded.
///
/// It is a state file rather than a setting: `~/.config/skyla/settings.scm` is
/// rendered by the desktop, and a program that wrote it would be overwritten by
/// the next render.  `XDG_STATE_HOME` is honoured, with the documented
/// `~/.local/state` fallback.
pub fn state_file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .map(|home| home.join(".local/state"))
        })?;

    Some(base.join("skyla").join("current"))
}

/// The picture `file` names, or `None` when it names nothing that exists.
pub fn read_at(file: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(file).ok()?;
    let line = text.lines().next()?.trim();

    if line.is_empty() {
        return None;
    }

    // A record of a picture that has since been deleted is not a choice: the
    // engine would start on a file it cannot draw.
    let path = PathBuf::from(line);

    path.is_file().then_some(path)
}

/// Record `picture` in `file`, and say whether that changed anything.
///
/// The write is atomic - a temporary file beside it, then a rename - because
/// the daemon watches this file: a reader must see the whole line or no line.
/// Recording the picture that is already there is not a write at all, which is
/// what keeps the daemon's own rotation from waking its own watch.
pub fn record_at(file: &Path, picture: &Path) -> io::Result<bool> {
    if read_at(file).as_deref() == Some(picture) {
        return Ok(false);
    }

    if let Some(directory) = file.parent() {
        fs::create_dir_all(directory)?;
    }

    let temporary = file.with_extension("new");

    fs::write(&temporary, format!("{}\n", picture.display()))?;
    fs::rename(&temporary, file)?;

    Ok(true)
}

/// The picture the state file names, if it names one that is still there.
pub fn read_state() -> Option<PathBuf> {
    read_at(&state_file()?)
}

/// Record `picture` as the one on screen, through [`record_at`].
pub fn record(picture: &Path) -> io::Result<bool> {
    match state_file() {
        Some(file) => record_at(&file, picture),
        None => Ok(false),
    }
}

/// Every picture the settings describe, in the order a step walks them.
pub fn candidates(settings: &Settings) -> Vec<PathBuf> {
    collect(&settings.paths, settings.current.as_deref(), settings.video)
        .into_iter()
        .map(|item| item.path)
        .collect()
}

/// The picture `by` places from the one on screen.
///
/// `shuffle` is the difference between `random` and `next`: a shuffled step
/// picks an item that is not the one already there.
pub fn step(settings: &Settings, by: i32, shuffle: bool) -> Option<PathBuf> {
    let items = collect(&settings.paths, settings.current.as_deref(), settings.video);
    let current = read_state().or_else(|| settings.current.clone());
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() as u64)
        .unwrap_or(0);

    step_path(&items, current.as_deref(), by, shuffle, seed)
}

/// Run one verb; return the exit status the caller should exit with.
///
/// Every verb that chooses a picture prints it, so the answer is in the
/// terminal that ran it as well as on the screen.
pub fn run(word: &str, args: &[String], settings: &Settings) -> ExitCode {
    match word {
        "help" => {
            print!("{USAGE}");

            ExitCode::SUCCESS
        }
        "current" => match read_state().or_else(|| settings.current.clone()) {
            Some(path) => {
                println!("{}", path.display());

                ExitCode::SUCCESS
            }
            None => ExitCode::FAILURE,
        },
        "list" => {
            for candidate in candidates(settings) {
                println!("{}", candidate.display());
            }

            ExitCode::SUCCESS
        }
        "restore" => {
            // Rewriting the state file is what tells a running daemon to read
            // it again: nothing is chosen, the choice that is there is applied.
            match read_state().or_else(|| settings.current.clone()) {
                Some(path) => match record(&path) {
                    Ok(_) => ExitCode::SUCCESS,
                    Err(error) => {
                        eprintln!("skyla: cannot record {}: {error}", path.display());

                        ExitCode::FAILURE
                    }
                },
                None => ExitCode::FAILURE,
            }
        }
        "set" => match args.first() {
            None => {
                eprintln!("skyla: set needs a path");

                ExitCode::from(2)
            }
            Some(given) => {
                let path = PathBuf::from(given);

                if !path.is_file() || !is_usable(&path, settings.video) {
                    eprintln!("skyla: no such wallpaper: {given}");

                    return ExitCode::FAILURE;
                }

                choose(&path)
            }
        },
        verb => {
            let (by, shuffle) = match verb {
                "next" => (1, false),
                "prev" => (-1, false),
                "random" => (1, true),
                other => {
                    eprintln!("skyla: unknown command: {other}");
                    eprint!("{USAGE}");

                    return ExitCode::from(2);
                }
            };

            match step(settings, by, shuffle) {
                Some(path) => choose(&path),
                None => {
                    eprintln!("skyla: no supported pictures in the collection");

                    ExitCode::FAILURE
                }
            }
        }
    }
}

/// Record `picture` and print it, which is what every choosing verb ends with.
fn choose(picture: &Path) -> ExitCode {
    match record(picture) {
        Ok(_) => {
            println!("{}", picture.display());

            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("skyla: cannot record {}: {error}", picture.display());

            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace(name: &str) -> PathBuf {
        let directory =
            std::env::temp_dir().join(format!("skyla-control-{}-{name}", std::process::id()));

        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).expect("a temporary directory");

        directory
    }

    #[test]
    fn every_word_the_front_end_had_is_a_verb() {
        for word in [
            "next", "prev", "random", "set", "restore", "current", "list",
        ] {
            assert!(is_verb(word), "{word} should be a verb");
        }

        // An option is not a verb: the daemon has to keep parsing it.
        assert!(!is_verb("--interval"));
        assert!(!is_verb("--config"));
    }

    #[test]
    fn the_state_file_follows_xdg_state_home() {
        let file = state_file().expect("a state file under a test environment");

        assert!(file.ends_with("skyla/current"), "{file:?}");
    }

    #[test]
    fn recording_the_picture_already_there_is_not_a_write() {
        let directory = workspace("record");
        let file = directory.join("current");
        let picture = directory.join("a.png");

        fs::write(&picture, b"not really a png").expect("a picture");

        assert!(
            record_at(&file, &picture).expect("the first record"),
            "the first record writes"
        );
        assert_eq!(read_at(&file).as_deref(), Some(picture.as_path()));
        assert!(
            !record_at(&file, &picture).expect("the second record"),
            "the same picture twice is not a change, so no watch fires"
        );

        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn a_picture_that_is_gone_is_not_a_choice() {
        let directory = workspace("gone");
        let file = directory.join("current");
        let picture = directory.join("a.png");

        fs::write(&picture, b"not really a png").expect("a picture");
        record_at(&file, &picture).expect("a record");
        fs::remove_file(&picture).expect("the picture goes");

        assert_eq!(
            read_at(&file),
            None,
            "a record of a deleted picture starts the engine on nothing"
        );

        let _ = fs::remove_dir_all(&directory);
    }
}
