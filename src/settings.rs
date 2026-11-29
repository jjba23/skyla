// Skýla -- a standalone wallpaper engine for GTK4 Wayland desktops
//
// SPDX-License-Identifier: MIT
// Copyright © Josep Bigorra <jjbigorra@gmail.com>

//! The wallpaper engine's own settings: a Scheme file read by this program.
//!
//! A wallpaper that is configured by another program can be handed a command
//! line; a wallpaper that is started by the session reads its own Scheme.  This
//! module is that second path, and it needs no other program: libguile
//! evaluates `$XDG_CONFIG_HOME/skyla/settings.scm` (or `--config PATH`),
//! `(skyla config)` builds the alist, and [`from_alist`] turns it into the
//! engine's own [`Settings`].
//!
//! A missing settings file is not an error: a wallpaper with nothing
//! configured uses `$XDG_PICTURES_DIR` or `~/Pictures`, exactly as a bare
//! `skyla` always has.  A file that raises is reported and the wallpaper keeps
//! what it has, exactly as a file that names a value the engine does not know
//! leaves that value at its default.

use std::path::{Path, PathBuf};

use crate::Settings;
use crate::guile::{Guile, GuileError, SchemeValue};
use crate::wallpaper::{Animation, Fit};

/// The settings file a wallpaper reads when no path is given.
pub fn default_config_path() -> PathBuf {
    config_directory().join("skyla/settings.scm")
}

/// `$XDG_CONFIG_HOME`, or `~/.config` when it is unset.
pub fn config_directory() -> PathBuf {
    if let Some(directory) = std::env::var_os("XDG_CONFIG_HOME").filter(|value| !value.is_empty()) {
        return PathBuf::from(directory);
    }

    if let Some(home) = std::env::var_os("HOME").filter(|value| !value.is_empty()) {
        return PathBuf::from(home).join(".config");
    }

    PathBuf::from(".")
}

/// The directory `(skyla config)` may live in, most specific first.
///
/// Only paths the user or the installer chose: a packaged wallpaper must not
/// load whatever happens to sit beside the caller, so the working directory is
/// never a candidate.
pub fn scheme_paths() -> Vec<PathBuf> {
    let mut candidates = Vec::new();

    if let Some(directory) = std::env::var_os("SKYLA_SCHEME_DIR").filter(|value| !value.is_empty())
    {
        candidates.push(PathBuf::from(directory));
    }

    if let Ok(executable) = std::env::current_exe()
        && let Some(bin) = executable.parent()
        && let Some(prefix) = bin.parent()
    {
        candidates.push(prefix.join("share/guile/site/3.0"));
    }

    // A development build finds the checkout's own Scheme, which is where the
    // language is written; a packaged build never has this path.
    #[cfg(debug_assertions)]
    candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("scheme"));

    candidates.push(PathBuf::from("/usr/share/guile/site/3.0"));

    let mut paths = Vec::new();

    for candidate in candidates {
        let directory = std::fs::canonicalize(&candidate).unwrap_or(candidate);

        if directory.is_dir() && !paths.contains(&directory) {
            paths.push(directory);
        }
    }

    paths
}

/// The collection a wallpaper with no `#:paths` shows: the one a bare `skyla`
/// has always used.
pub fn default_pictures_directory() -> PathBuf {
    if let Some(directory) = std::env::var_os("XDG_PICTURES_DIR").filter(|value| !value.is_empty())
    {
        return PathBuf::from(directory);
    }

    if let Some(home) = std::env::var_os("HOME").filter(|value| !value.is_empty()) {
        return PathBuf::from(home).join("Pictures");
    }

    PathBuf::from("Pictures")
}

/// The values a settings file leaves out, plus the collection the engine falls
/// back to when none was named.  The command line's own bounds are applied here
/// too, so a file and a flag cannot disagree about what the engine accepts.
pub fn normalized(mut settings: Settings) -> Settings {
    if settings.paths.is_empty() {
        settings.paths.push(default_pictures_directory());
    }

    settings.interval_seconds = settings.interval_seconds.min(86_400);
    settings.animation_ms = settings.animation_ms.min(10_000);

    settings
}

/// A Guile runtime with the wallpaper configuration language on its load path.
///
/// One is created per process: Guile is global and thread-affine, so the
/// settings reader is created on the main thread and lives as long as the
/// wallpaper does.
pub struct Config {
    guile: Guile,
}

impl Config {
    pub fn open() -> Result<Self, String> {
        let guile = Guile::init(&scheme_paths()).map_err(|error| describe("start Guile", error))?;

        Ok(Self { guile })
    }

    /// Read `config` and return the wallpaper it describes.
    pub fn read(&self, config: &Path) -> Result<Settings, String> {
        if !config.is_file() {
            return Err(format!("no settings file at {}", config.display()));
        }

        self.guile
            .load(config)
            .map_err(|error| describe(&format!("read {}", config.display()), error))?;

        let value = self
            .guile
            .settings()
            .map_err(|error| describe("read the settings", error))?;

        match value {
            SchemeValue::Alist(entries) => Ok(from_alist(&entries)),
            // A settings file that evaluates to nothing is a wallpaper with the
            // defaults; only a shape the reader cannot use is an error.
            SchemeValue::Other | SchemeValue::List(_) => Ok(Settings::default()),
            other => Err(format!(
                "(skyla-settings) answered {} instead of an alist of settings",
                other.kind()
            )),
        }
    }
}

/// One `(skyla config)` alist as the engine's own settings.
///
/// A key the language does not know is ignored, and a value of the wrong type
/// leaves that setting at its default: a settings file is a place to add a key
/// before the engine learns it, not a contract that stops the wallpaper.
pub fn from_alist(entries: &[(String, SchemeValue)]) -> Settings {
    let mut settings = Settings::default();

    for (key, value) in entries {
        match key.as_str() {
            "paths" => {
                if let Some(paths) = path_list(value) {
                    settings.paths = paths;
                }
            }
            "current" => {
                settings.current = text(value)
                    .map(PathBuf::from)
                    .filter(|path| !path.as_os_str().is_empty());
            }
            "interval" => {
                if let Some(number) = integer(value) {
                    settings.interval_seconds = number.clamp(0, 86_400);
                }
            }
            "shuffle?" => {
                if let Some(flag) = flag(value) {
                    settings.shuffle = flag;
                }
            }
            "animation" => {
                if let Some(animation) = text(value).as_deref().and_then(Animation::parse) {
                    settings.animation = animation;
                }
            }
            "animation-duration" => {
                if let Some(number) = integer(value) {
                    settings.animation_ms = number.clamp(0, 10_000);
                }
            }
            "fit" => {
                if let Some(fit) = text(value).as_deref().and_then(Fit::parse) {
                    settings.fit = fit;
                }
            }
            "ken-burns?" => {
                if let Some(enabled) = flag(value) {
                    settings.ken_burns = enabled;
                }
            }
            "video?" => {
                if let Some(enabled) = flag(value) {
                    settings.video = enabled;
                }
            }
            "mute-video?" => {
                if let Some(enabled) = flag(value) {
                    settings.mute_video = enabled;
                }
            }
            // A key this build does not know: the settings file is still valid.
            _ => {}
        }
    }

    settings
}

fn flag(value: &SchemeValue) -> Option<bool> {
    match value {
        SchemeValue::Bool(flag) => Some(*flag),
        _ => None,
    }
}

/// A string or a symbol, which is how the language writes a name: `'cover` for
/// an animation and `"cover"` for the same animation are one value.
fn text(value: &SchemeValue) -> Option<String> {
    match value {
        SchemeValue::Text(text) | SchemeValue::Symbol(text) => {
            Some(text.trim().to_owned()).filter(|text| !text.is_empty())
        }
        _ => None,
    }
}

fn integer(value: &SchemeValue) -> Option<u32> {
    match value {
        SchemeValue::Integer(number) => u32::try_from((*number).clamp(0, i64::from(u32::MAX))).ok(),
        SchemeValue::Number(number) if number.is_finite() => {
            Some(number.clamp(0.0, f64::from(u32::MAX)) as u32)
        }
        _ => None,
    }
}

/// `#:paths` is a list; one path is accepted as the list of one path it means.
fn path_list(value: &SchemeValue) -> Option<Vec<PathBuf>> {
    let items = match value {
        SchemeValue::List(items) => items.iter().filter_map(text).collect::<Vec<_>>(),
        single => text(single).into_iter().collect(),
    };

    if items.is_empty() {
        return None;
    }

    Some(items.into_iter().map(PathBuf::from).collect())
}

fn describe(what: &str, error: GuileError) -> String {
    format!("could not {what}: {error}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_config_path_is_under_the_config_directory() {
        let path = default_config_path();

        assert!(path.ends_with("skyla/settings.scm"));
    }

    #[test]
    fn the_scheme_paths_never_include_the_working_directory() {
        for path in scheme_paths() {
            assert!(path.is_absolute(), "{} is relative", path.display());
        }
    }

    #[test]
    fn a_settings_file_that_says_nothing_keeps_the_defaults() {
        let settings = normalized(from_alist(&[]));
        let defaults = Settings::default();

        assert_eq!(settings.interval_seconds, defaults.interval_seconds);
        assert_eq!(settings.animation, defaults.animation);
        assert_eq!(settings.animation_ms, defaults.animation_ms);
        assert_eq!(settings.fit, defaults.fit);
        assert_eq!(settings.shuffle, defaults.shuffle);
        assert!(!settings.ken_burns);
        assert!(settings.video);
        assert!(settings.mute_video);
        assert_eq!(settings.current, None);
        assert_eq!(settings.paths, vec![default_pictures_directory()]);
    }

    #[test]
    fn a_key_the_engine_does_not_know_is_ignored() {
        let entries = vec![
            ("future-key".to_owned(), SchemeValue::Bool(true)),
            ("interval".to_owned(), SchemeValue::Integer(60)),
        ];
        let settings = from_alist(&entries);

        assert_eq!(settings.interval_seconds, 60);
    }

    #[test]
    fn a_value_of_the_wrong_type_leaves_the_default() {
        let entries = vec![
            ("interval".to_owned(), SchemeValue::Text("soon".to_owned())),
            ("fit".to_owned(), SchemeValue::Bool(true)),
        ];
        let settings = from_alist(&entries);

        assert_eq!(
            settings.interval_seconds,
            Settings::default().interval_seconds
        );
        assert_eq!(settings.fit, Settings::default().fit);
    }

    #[test]
    fn a_false_current_means_unset() {
        let entries = vec![("current".to_owned(), SchemeValue::Bool(false))];

        assert_eq!(from_alist(&entries).current, None);
    }
}
