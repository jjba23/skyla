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

use gtk::prelude::*;
use gtk4 as gtk;

pub mod collection;
pub mod guile;
pub mod rotation;
pub mod settings;
pub mod surface;
pub mod wallpaper;
pub mod wallpaper_view;

use wallpaper::{Animation, Fit};

/// The version this build reports, from the manifest that produced it.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// One wallpaper configuration, already normalized to the values the engine
/// accepts.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub enabled: bool,
    pub paths: Vec<PathBuf>,
    pub interval_seconds: u32,
    pub shuffle: bool,
    pub animation: Animation,
    pub animation_ms: u32,
    pub fit: Fit,
    pub ken_burns: bool,
    pub video: bool,
    pub mute_video: bool,
    pub current: Option<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            paths: Vec::new(),
            interval_seconds: 900,
            shuffle: true,
            animation: Animation::Crossfade,
            animation_ms: 1200,
            fit: Fit::Cover,
            ken_burns: false,
            video: true,
            mute_video: true,
            current: None,
        }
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
