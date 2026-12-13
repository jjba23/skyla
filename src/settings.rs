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

use crate::guile::{Guile, GuileError, SchemeValue};
use crate::overlay::{CaptionPosition, Colour, Overlay};
use crate::wallpaper::{
    Animation, Easing, Fit, KEN_BURNS_MAX_PERIOD_SECONDS, KEN_BURNS_MIN_PERIOD_SECONDS, KenBurns,
};
use crate::{MAX_CAPTION_SIZE, MAX_FPS, MIN_CAPTION_SIZE, MIN_FPS, MonitorWallpaper, Settings};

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

    // An entry with no connector names no output; it would only make the
    // engine look for a screen called "".
    settings
        .wallpapers
        .retain(|wallpaper| !wallpaper.monitor.trim().is_empty());

    if settings.animations.is_empty() {
        settings.animations.push(Animation::default());
    }

    settings.interval_seconds = settings.interval_seconds.min(86_400);
    settings.animation_ms = settings.animation_ms.min(10_000);
    settings.ken_burns_period = settings
        .ken_burns_period
        .clamp(KEN_BURNS_MIN_PERIOD_SECONDS, KEN_BURNS_MAX_PERIOD_SECONDS);
    settings.caption_size = settings
        .caption_size
        .clamp(MIN_CAPTION_SIZE, MAX_CAPTION_SIZE);

    if settings.fps != 0 {
        settings.fps = settings.fps.clamp(MIN_FPS, MAX_FPS);
    }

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

        // Every read starts from the defaults, so a file that no longer calls
        // `(skyla!)` cannot keep the wallpaper the previous save asked for.
        // Best effort: a build without the Scheme module reports that from the
        // load below, where the message can name the file it could not read.
        let _ = self.guile.reset_settings();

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
/// Values the module *does* know are checked in `scheme/skyla/config.scm`,
/// where a typo can be reported with the list of names that would have worked.
pub fn from_alist(entries: &[(String, SchemeValue)]) -> Settings {
    let mut settings = Settings::default();

    for (key, value) in entries {
        match key.as_str() {
            "enabled?" => {
                if let Some(enabled) = flag(value) {
                    settings.enabled = enabled;
                }
            }
            "paths" => {
                if let Some(paths) = path_list(value) {
                    settings.paths = paths;
                }
            }
            // The outputs that have a wallpaper of their own.  The Scheme module
            // has already checked and normalized the entries; a shape it could
            // not have written leaves the setting alone rather than stopping the
            // wallpaper.
            "wallpapers" => {
                if let Some(wallpapers) = wallpaper_list(value) {
                    settings.wallpapers = wallpapers;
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
                if let Some(animations) = animation_list(value) {
                    settings.animations = animations;
                }
            }
            "animation-duration" => {
                if let Some(number) = integer(value) {
                    settings.animation_ms = number.clamp(0, 10_000);
                }
            }
            "easing" => {
                if let Some(easing) = text(value).as_deref().and_then(Easing::parse) {
                    settings.easing = easing;
                }
            }
            "fit" => {
                if let Some(fit) = text(value).as_deref().and_then(Fit::parse) {
                    settings.fit = fit;
                }
            }
            // `ken-burns?` is the boolean the language started with; a
            // `ken-burns` mode is the richer spelling of the same setting.
            "ken-burns?" => {
                if let Some(enabled) = flag(value) {
                    settings.ken_burns = KenBurns::from_flag(enabled);
                }
            }
            "ken-burns" => {
                if let Some(mode) = flag(value)
                    .map(KenBurns::from_flag)
                    .or_else(|| text(value).as_deref().and_then(KenBurns::parse))
                {
                    settings.ken_burns = mode;
                }
            }
            "ken-burns-period" => {
                if let Some(number) = integer(value) {
                    settings.ken_burns_period = number;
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
            "overlay" => {
                if let Some(overlay) = flag(value)
                    .map(|enabled| {
                        if enabled {
                            Overlay::Frame
                        } else {
                            Overlay::None
                        }
                    })
                    .or_else(|| text(value).as_deref().and_then(Overlay::parse))
                {
                    settings.overlay = overlay;
                }
            }
            // Both spellings are accepted for the two keys whose name it is
            // safe to disagree about.
            "overlay-colour" | "overlay-color" => {
                if let Some(colour) = text(value).as_deref().and_then(Colour::parse) {
                    settings.overlay_colour = colour;
                }
            }
            "overlay-width" => {
                if let Some(width) = number(value) {
                    settings.overlay_width = width;
                }
            }
            "caption?" => {
                if let Some(enabled) = flag(value) {
                    settings.caption = enabled;
                }
            }
            "caption-position" => {
                if let Some(position) = text(value).as_deref().and_then(CaptionPosition::parse) {
                    settings.caption_position = position;
                }
            }
            "caption-size" => {
                if let Some(size) = number(value) {
                    settings.caption_size = size;
                }
            }
            "fps" => {
                if let Some(number) = integer(value) {
                    settings.fps = number;
                }
            }
            "preload?" => {
                if let Some(enabled) = flag(value) {
                    settings.preload = enabled;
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

fn number(value: &SchemeValue) -> Option<f64> {
    match value {
        SchemeValue::Integer(number) => Some((*number).max(0) as f64),
        SchemeValue::Number(number) if number.is_finite() && *number >= 0.0 => Some(*number),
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

/// `#:animation` is one name or a list of names to cycle through.
fn animation_list(value: &SchemeValue) -> Option<Vec<Animation>> {
    let names: Vec<String> = match value {
        SchemeValue::List(items) => items.iter().filter_map(text).collect(),
        single => text(single).into_iter().collect(),
    };
    let animations: Vec<Animation> = names
        .iter()
        .filter_map(|name| Animation::parse(name))
        .collect();

    if animations.is_empty() {
        return None;
    }

    Some(animations)
}

/// `#:wallpapers` is an alist from an output's connector to what that output
/// shows.
///
/// The Scheme module normalizes every entry to `(connector . ((paths . (...))
/// (current . ...)))`, which is the shape this reads.  The simpler shapes a
/// settings file may write are read too, because a connector written as a
/// string rather than a symbol arrives as a list of pairs instead of an alist:
///
/// ```scheme
/// '((eDP-1 . "~/Pictures/laptop.png")
///   (HDMI-A-1 . ((paths . ("~/Pictures/big"))
///                (current . "~/Pictures/big/night.png"))))
/// ```
fn wallpaper_list(value: &SchemeValue) -> Option<Vec<MonitorWallpaper>> {
    let wallpapers: Vec<MonitorWallpaper> = match value {
        SchemeValue::Alist(entries) => entries
            .iter()
            .map(|(monitor, shown)| monitor_wallpaper(monitor, shown))
            .collect(),
        SchemeValue::List(items) => items
            .iter()
            .filter_map(|item| {
                let SchemeValue::List(pair) = item else {
                    return None;
                };
                let (monitor, shown) = pair.split_first()?;

                Some(monitor_wallpaper(&text(monitor)?, shown.first()?))
            })
            .collect(),
        _ => Vec::new(),
    };
    // An entry that names no picture and no collection is not an entry: it is a
    // connector a settings file wrote and then said nothing about.
    let wallpapers: Vec<MonitorWallpaper> = wallpapers
        .into_iter()
        .filter(|wallpaper| wallpaper.current.is_some() || !wallpaper.paths.is_empty())
        .collect();

    (!wallpapers.is_empty()).then_some(wallpapers)
}

/// One `#:wallpapers` entry: a picture, or an alist of `paths` and `current`.
fn monitor_wallpaper(monitor: &str, shown: &SchemeValue) -> MonitorWallpaper {
    let mut wallpaper = MonitorWallpaper {
        monitor: monitor.trim().to_owned(),
        paths: Vec::new(),
        current: None,
    };

    match shown {
        SchemeValue::Alist(keys) => {
            for (key, value) in keys {
                match key.as_str() {
                    "paths" => wallpaper.paths = path_list(value).unwrap_or_default(),
                    "current" => wallpaper.current = text(value).map(PathBuf::from),
                    _ => {}
                }
            }
        }
        // A list of paths on its own is this output's own collection.
        SchemeValue::List(_) => wallpaper.paths = path_list(shown).unwrap_or_default(),
        other => wallpaper.current = text(other).map(PathBuf::from),
    }

    wallpaper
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
        assert_eq!(settings.animations, defaults.animations);
        assert_eq!(settings.animation_ms, defaults.animation_ms);
        assert_eq!(settings.easing, defaults.easing);
        assert_eq!(settings.fit, defaults.fit);
        assert_eq!(settings.shuffle, defaults.shuffle);
        assert_eq!(settings.ken_burns, KenBurns::None);
        assert_eq!(settings.overlay, Overlay::None);
        assert!(settings.video);
        assert!(settings.mute_video);
        assert!(settings.preload);
        assert_eq!(settings.fps, 0);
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
    fn the_scheme_module_s_alist_gives_one_output_a_wallpaper_of_its_own() {
        let entries = vec![(
            "wallpapers".to_owned(),
            SchemeValue::Alist(vec![
                (
                    "eDP-1".to_owned(),
                    SchemeValue::Alist(vec![
                        (
                            "paths".to_owned(),
                            SchemeValue::List(vec![SchemeValue::Text("/a".to_owned())]),
                        ),
                        (
                            "current".to_owned(),
                            SchemeValue::Text("/a/night.png".to_owned()),
                        ),
                    ]),
                ),
                (
                    "HDMI-A-1".to_owned(),
                    SchemeValue::Text("/b/day.png".to_owned()),
                ),
            ]),
        )];
        let settings = from_alist(&entries);

        assert_eq!(settings.wallpapers.len(), 2);
        assert_eq!(settings.wallpapers[0].monitor, "eDP-1");
        assert_eq!(settings.wallpapers[0].paths, vec![PathBuf::from("/a")]);
        assert_eq!(
            settings.wallpapers[0].current,
            Some(PathBuf::from("/a/night.png"))
        );
        assert_eq!(settings.wallpapers[1].monitor, "HDMI-A-1");
        assert!(settings.wallpapers[1].paths.is_empty());
        assert_eq!(
            settings.wallpapers[1].current,
            Some(PathBuf::from("/b/day.png"))
        );

        // And an output that is not named matches no entry, so it keeps the
        // wallpaper every output shares.
        assert!(settings.for_monitor(Some("DP-2")).is_none());
        assert!(settings.for_monitor(Some("hdmi-a-1")).is_some());
    }

    #[test]
    fn a_connector_written_as_a_string_is_read_too() {
        // `'((\"eDP-1\" . \"/a.png\"))` is not an alist as the bridge reads it
        // -- keys are symbols -- so it arrives as a list of pairs, and the
        // engine reads that shape as well.
        let entries = vec![(
            "wallpapers".to_owned(),
            SchemeValue::List(vec![SchemeValue::List(vec![
                SchemeValue::Text("eDP-1".to_owned()),
                SchemeValue::Text("/a.png".to_owned()),
            ])]),
        )];
        let settings = from_alist(&entries);

        assert_eq!(settings.wallpapers.len(), 1);
        assert_eq!(settings.wallpapers[0].monitor, "eDP-1");
        assert_eq!(
            settings.wallpapers[0].current,
            Some(PathBuf::from("/a.png"))
        );
    }

    #[test]
    fn a_wallpaper_entry_that_names_nothing_is_not_an_entry() {
        let entries = vec![(
            "wallpapers".to_owned(),
            SchemeValue::Alist(vec![("eDP-1".to_owned(), SchemeValue::List(Vec::new()))]),
        )];

        assert!(from_alist(&entries).wallpapers.is_empty());
        // Nothing configured is the default: one wallpaper for every output.
        assert!(from_alist(&[]).wallpapers.is_empty());
    }

    #[test]
    fn a_wallpaper_of_no_output_is_dropped_and_the_rest_kept() {
        let entries = vec![(
            "wallpapers".to_owned(),
            SchemeValue::Alist(vec![
                ("  ".to_owned(), SchemeValue::Text("/a.png".to_owned())),
                ("".to_owned(), SchemeValue::Text("/b.png".to_owned())),
                ("DP-1".to_owned(), SchemeValue::Text("/c.png".to_owned())),
            ]),
        )];
        let settings = normalized(from_alist(&entries));

        assert_eq!(settings.wallpapers.len(), 1);
        assert_eq!(settings.wallpapers[0].monitor, "DP-1");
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

    #[test]
    fn an_animation_list_survives_a_name_it_does_not_know() {
        let entries = vec![(
            "animation".to_owned(),
            SchemeValue::List(vec![
                SchemeValue::Symbol("zoom".to_owned()),
                SchemeValue::Text("explode".to_owned()),
                SchemeValue::Symbol("circle".to_owned()),
            ]),
        )];
        let settings = from_alist(&entries);

        assert_eq!(
            settings.animations,
            vec![Animation::Zoom, Animation::Circle]
        );
        assert_eq!(settings.animation(), Animation::Zoom);
        assert_eq!(settings.animation_for(0), Animation::Zoom);
        assert_eq!(settings.animation_for(1), Animation::Circle);
        assert_eq!(settings.animation_for(2), Animation::Zoom);
    }

    #[test]
    fn the_ken_burns_boolean_and_mode_are_one_setting() {
        let by_flag = from_alist(&[("ken-burns?".to_owned(), SchemeValue::Bool(true))]);

        assert_eq!(by_flag.ken_burns, KenBurns::Zoom);

        let by_mode = from_alist(&[(
            "ken-burns".to_owned(),
            SchemeValue::Symbol("drift".to_owned()),
        )]);

        assert_eq!(by_mode.ken_burns, KenBurns::Drift);

        let off = from_alist(&[("ken-burns".to_owned(), SchemeValue::Bool(false))]);

        assert_eq!(off.ken_burns, KenBurns::None);
    }

    #[test]
    fn an_overlay_reads_a_name_or_a_boolean() {
        let named = from_alist(&[(
            "overlay".to_owned(),
            SchemeValue::Symbol("trace".to_owned()),
        )]);

        assert_eq!(named.overlay, Overlay::Trace);

        let flag = from_alist(&[("overlay".to_owned(), SchemeValue::Bool(true))]);

        assert_eq!(flag.overlay, Overlay::Frame);

        let colour = from_alist(&[
            (
                "overlay-color".to_owned(),
                SchemeValue::Text("#ffd166".to_owned()),
            ),
            ("overlay-width".to_owned(), SchemeValue::Number(4.5)),
        ]);

        assert_eq!(colour.overlay_colour.hex(), "#ffd166");
        assert_eq!(colour.overlay_width, 4.5);
    }

    #[test]
    fn a_file_and_a_flag_share_their_bounds() {
        let settings = normalized(from_alist(&[
            ("fps".to_owned(), SchemeValue::Integer(4)),
            ("caption-size".to_owned(), SchemeValue::Number(400.0)),
            ("ken-burns-period".to_owned(), SchemeValue::Integer(1)),
        ]));

        assert_eq!(settings.fps, MIN_FPS);
        assert_eq!(settings.caption_size, MAX_CAPTION_SIZE);
        assert_eq!(settings.ken_burns_period, KEN_BURNS_MIN_PERIOD_SECONDS);
        assert_eq!(
            normalized(from_alist(&[("fps".to_owned(), SchemeValue::Integer(0))])).fps,
            0
        );
        assert_eq!(Settings::default().frame_interval(), None);
        assert_eq!(
            Settings {
                fps: 60,
                ..Settings::default()
            }
            .frame_interval(),
            Some(std::time::Duration::from_secs_f64(1.0 / 60.0))
        );
    }
}
