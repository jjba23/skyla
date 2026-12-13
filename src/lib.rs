// Skýla -- a standalone wallpaper engine for GTK4 Wayland desktops
//
// SPDX-License-Identifier: MIT
// Copyright © Josep Bigorra <jjbigorra@gmail.com>

//! A standalone wallpaper engine.
//!
//! Skýla owns the background surfaces, the collection, the rotation clock and
//! the decoder.  It is configured from its own Scheme file, evaluated in this
//! process by libguile ([`settings`]); the command line still works and
//! overrides the file.  It has no compile-time dependency on WheLK or any other
//! shell, and needs no shell to be configured: a session starts it and it reads
//! `$XDG_CONFIG_HOME/skyla/settings.scm` itself.

use std::path::PathBuf;
use std::time::Duration;

use gtk::prelude::*;
use gtk4 as gtk;

pub mod cache;
pub mod collection;
pub mod control;
pub mod guile;
pub mod overlay;
pub mod picker;
pub mod rotation;
pub mod settings;
pub mod surface;
pub mod thumbs;
pub mod wallpaper;
pub mod wallpaper_view;

use overlay::{CaptionPosition, Colour, DEFAULT_OVERLAY_WIDTH, MAX_OVERLAY_WIDTH, Overlay};
use wallpaper::{
    Animation, Easing, Fit, KEN_BURNS_MAX_PERIOD_SECONDS, KEN_BURNS_MIN_PERIOD_SECONDS,
    KEN_BURNS_PERIOD_SECONDS, KenBurns,
};

/// The version this build reports, from the manifest that produced it.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The slowest and fastest frame rates a settings file may ask for.  Zero means
/// "every frame the compositor draws", which is the default: an animation that
/// asks for more frames than the screen has is just a warm CPU.
pub const MIN_FPS: u32 = 10;
pub const MAX_FPS: u32 = 240;

/// The largest and smallest caption a settings file may ask for, in points.
pub const MIN_CAPTION_SIZE: f64 = 6.0;
pub const MAX_CAPTION_SIZE: f64 = 96.0;

/// One output's own wallpaper, from `#:wallpapers` in the settings file.
///
/// The default is one wallpaper for the whole desktop: every output shows the
/// picture the rotation landed on, and every output changes together.  An
/// entry here gives *one* output a wallpaper of its own, matched by the
/// connector the compositor reports (`eDP-1`, `HDMI-A-1`, `DP-2`, ...), and an
/// output no entry names keeps showing the shared one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorWallpaper {
    /// The connector this entry is for, as the settings file wrote it.
    pub monitor: String,
    /// This output's own collection; empty means the shared `#:paths`.
    pub paths: Vec<PathBuf>,
    /// The picture this output starts on; `None` means the shared `#:current`.
    pub current: Option<PathBuf>,
}

impl MonitorWallpaper {
    /// Whether this entry is the one for `connector`.
    ///
    /// Connectors are compared without case or surrounding space: a settings
    /// file writes them by hand and a compositor reports what its driver calls
    /// the output, and `eDP-1` and `edp-1` are the same screen.
    pub fn is_for(&self, connector: &str) -> bool {
        self.monitor.trim().eq_ignore_ascii_case(connector.trim())
    }
}

/// One wallpaper configuration, already normalized to the values the engine
/// accepts.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub enabled: bool,
    pub paths: Vec<PathBuf>,
    /// The outputs that have a wallpaper of their own.  Empty is the default
    /// and means every output shows the same picture.
    pub wallpapers: Vec<MonitorWallpaper>,
    pub interval_seconds: u32,
    pub shuffle: bool,
    /// The animations a change may use.  One is the common case; a list picks
    /// the next one from it in turn, so a rotation never looks twice the same.
    pub animations: Vec<Animation>,
    pub animation_ms: u32,
    pub easing: Easing,
    pub fit: Fit,
    pub ken_burns: KenBurns,
    pub ken_burns_period: u32,
    pub video: bool,
    pub mute_video: bool,
    pub current: Option<PathBuf>,
    pub overlay: Overlay,
    pub overlay_colour: Colour,
    pub overlay_width: f64,
    pub caption: bool,
    pub caption_position: CaptionPosition,
    pub caption_size: f64,
    /// A frame-rate cap, or 0 for the compositor's own rate.
    pub fps: u32,
    /// Decode the next picture before it is needed.
    pub preload: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            paths: Vec::new(),
            wallpapers: Vec::new(),
            interval_seconds: 900,
            shuffle: true,
            animations: vec![Animation::default()],
            animation_ms: 1200,
            easing: Easing::default(),
            fit: Fit::default(),
            ken_burns: KenBurns::default(),
            ken_burns_period: KEN_BURNS_PERIOD_SECONDS,
            video: true,
            mute_video: true,
            current: None,
            overlay: Overlay::default(),
            overlay_colour: Colour::WHITE,
            overlay_width: DEFAULT_OVERLAY_WIDTH,
            caption: false,
            caption_position: CaptionPosition::default(),
            caption_size: 14.0,
            fps: 0,
            preload: true,
        }
    }
}

impl Settings {
    /// The wallpaper `#:wallpapers` gives this output, when it gives it one.
    ///
    /// A display that reports no connector (no layer shell, no compositor
    /// output to name) matches no entry: there is nothing to name it by.
    pub fn for_monitor(&self, connector: Option<&str>) -> Option<&MonitorWallpaper> {
        let connector = connector?.trim();

        if connector.is_empty() {
            return None;
        }

        self.wallpapers
            .iter()
            .find(|wallpaper| wallpaper.is_for(connector))
    }

    /// The animation a single transition uses when nothing asks for a
    /// particular one.
    pub fn animation(&self) -> Animation {
        self.animations.first().copied().unwrap_or_default()
    }

    /// The animation for the `step`-th change of a run: one animation repeats,
    /// a list is cycled through in order.
    pub fn animation_for(&self, step: usize) -> Animation {
        match self.animations.len() {
            0 => Animation::default(),
            1 => self.animations[0],
            count => self.animations[step % count],
        }
    }

    /// How long one Ken Burns cycle lasts.
    pub fn ken_burns_period(&self) -> Duration {
        Duration::from_secs(u64::from(
            self.ken_burns_period
                .clamp(KEN_BURNS_MIN_PERIOD_SECONDS, KEN_BURNS_MAX_PERIOD_SECONDS),
        ))
    }

    /// The shortest gap between two drawn frames, or `None` to draw whenever
    /// the compositor asks for one.
    pub fn frame_interval(&self) -> Option<Duration> {
        if self.fps == 0 {
            return None;
        }

        Some(Duration::from_secs_f64(
            1.0 / f64::from(self.fps.clamp(MIN_FPS, MAX_FPS)),
        ))
    }

    /// The outline width, kept inside what can actually be drawn.
    pub fn overlay_line(&self) -> f64 {
        self.overlay_width.clamp(1.0, MAX_OVERLAY_WIDTH)
    }
}

/// Whether this display can carry a layer-shell background.
pub fn layer_shell_available() -> bool {
    let Some(display) = gtk::gdk::Display::default() else {
        return false;
    };

    display.backend().is_wayland() && gtk4_layer_shell::is_supported()
}

/// Remove a GLib source by id.  A source that already fired is a no-op.
pub(crate) fn remove_source(source: gtk::glib::SourceId) {
    source.remove();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(monitor: &str) -> MonitorWallpaper {
        MonitorWallpaper {
            monitor: monitor.to_owned(),
            paths: Vec::new(),
            current: None,
        }
    }

    #[test]
    fn an_output_is_matched_by_its_connector_whatever_its_case() {
        let settings = Settings {
            wallpapers: vec![entry("eDP-1")],
            ..Settings::default()
        };

        assert!(settings.for_monitor(Some("eDP-1")).is_some());
        assert!(settings.for_monitor(Some("edp-1")).is_some());
        assert!(settings.for_monitor(Some("  EDP-1 ")).is_some());
        assert!(settings.for_monitor(Some("HDMI-A-1")).is_none());
        // A display that names no output has nothing an entry can match.
        assert!(settings.for_monitor(None).is_none());
        assert!(settings.for_monitor(Some("   ")).is_none());
    }

    #[test]
    fn a_wallpaper_with_no_entries_is_one_picture_for_every_output() {
        assert!(Settings::default().wallpapers.is_empty());
        assert!(Settings::default().for_monitor(Some("eDP-1")).is_none());
    }
}
