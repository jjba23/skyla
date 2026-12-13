// Skýla -- a standalone wallpaper engine for GTK4 Wayland desktops
//
// SPDX-License-Identifier: MIT
// Copyright © Josep Bigorra <jjbigorra@gmail.com>

//! Skýla's own Scheme configuration, read without a shell and without a
//! display: every key the language exposes, the defaults a file that says
//! nothing keeps, the names it refuses, the presets it offers, and the two
//! failures -- a file that raises and a file that is not there.
//!
//! The decoded settings are checked through the library ([`skyla::settings`]),
//! and the program is run to prove `--print-config` is headless: once for a
//! complete file, once for a broken one.
//!
//! The test binary has its own `main` (`harness = false`) because Guile is
//! global and thread-affine, and libtest's worker threads are exactly what a
//! thread-affine runtime cannot be handed to.

use std::path::{Path, PathBuf};
use std::process::Command;

use skyla::overlay::{CaptionPosition, Overlay};
use skyla::settings::{self, Config};
use skyla::wallpaper::{Animation, Easing, Fit, KenBurns};
use skyla::{Settings, VERSION};

fn write(directory: &Path, name: &str, body: &str) -> PathBuf {
    let path = directory.join(name);

    std::fs::write(&path, body).expect("write the settings file");

    path
}

/// The program the test binary was built beside.  `--print-config` returns
/// before GTK is started, so running it needs no display.
fn program() -> &'static str {
    env!("CARGO_BIN_EXE_skyla")
}

fn print_config(config: &Path) -> std::process::Output {
    Command::new(program())
        .arg("--print-config")
        .arg("--config")
        .arg(config)
        .output()
        .expect("run the program")
}

fn main() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let guile = Config::open().expect("Guile starts");

    // A complete configuration: every key the language exposes, each one away
    // from its default so a key that is not read cannot pass by accident.
    let config = write(
        directory.path(),
        "full.scm",
        r##"
(use-modules (skyla config))
(skyla!
 #:enabled? #f
 #:paths (list "/wallpapers/a" "/wallpapers/b")
 #:wallpapers '((eDP-1 . "~/Pictures/laptop.png")
                (HDMI-A-1 . ((paths . ("/wallpapers/big"))
                             (current . "/wallpapers/big/night.png")))
                ("DP-1" . "/wallpapers/dp.png"))
 #:current "/wallpapers/b/sky.png"
 #:interval 60
 #:shuffle? #f
 #:animation (list 'slide-left 'circle)
 #:animation-duration 400
 #:easing 'expo
 #:fit 'contain
 #:ken-burns 'drift
 #:ken-burns-period 30
 #:video? #f
 #:mute-video? #f
 #:overlay 'trace
 #:overlay-colour "#ffd166"
 #:overlay-width 5
 #:caption? #t
 #:caption-position 'top-right
 #:caption-size 20
 #:fps 60
 #:preload? #f)
"##,
    );
    let settings = settings::normalized(guile.read(&config).expect("the configuration is read"));

    assert!(!settings.enabled);
    assert_eq!(
        settings.paths,
        vec![
            PathBuf::from("/wallpapers/a"),
            PathBuf::from("/wallpapers/b")
        ]
    );
    assert_eq!(
        settings.current,
        Some(PathBuf::from("/wallpapers/b/sky.png"))
    );

    // `#:wallpapers` gives an output a wallpaper of its own, by connector; the
    // outputs nobody names keep showing the shared one.  A leading `~` is the
    // home directory here too, and a connector may be a symbol or a string.
    let home = std::env::var("HOME").unwrap_or_default();

    assert_eq!(settings.wallpapers.len(), 3);
    assert_eq!(settings.wallpapers[0].monitor, "eDP-1");
    assert!(settings.wallpapers[0].paths.is_empty());
    assert_eq!(
        settings.wallpapers[0].current,
        Some(PathBuf::from(format!("{home}/Pictures/laptop.png")))
    );
    assert_eq!(settings.wallpapers[1].monitor, "HDMI-A-1");
    assert_eq!(
        settings.wallpapers[1].paths,
        vec![PathBuf::from("/wallpapers/big")]
    );
    assert_eq!(
        settings.wallpapers[1].current,
        Some(PathBuf::from("/wallpapers/big/night.png"))
    );
    assert_eq!(settings.wallpapers[2].monitor, "DP-1");
    assert_eq!(
        settings.wallpapers[2].current,
        Some(PathBuf::from("/wallpapers/dp.png"))
    );
    // The match the engine makes is by connector, without case.
    assert!(settings.for_monitor(Some("hdmi-a-1")).is_some());
    assert!(settings.for_monitor(Some("eDP-2")).is_none());
    assert_eq!(settings.interval_seconds, 60);
    assert!(!settings.shuffle);
    assert_eq!(
        settings.animations,
        vec![Animation::SlideLeft, Animation::Circle]
    );
    assert_eq!(settings.animation(), Animation::SlideLeft);
    assert_eq!(settings.animation_ms, 400);
    assert_eq!(settings.easing, Easing::Expo);
    assert_eq!(settings.fit, Fit::Contain);
    assert_eq!(settings.ken_burns, KenBurns::Drift);
    assert_eq!(settings.ken_burns_period, 30);
    assert!(!settings.video);
    assert!(!settings.mute_video);
    assert_eq!(settings.overlay, Overlay::Trace);
    assert_eq!(settings.overlay_colour.hex(), "#ffd166");
    assert_eq!(settings.overlay_width, 5.0);
    assert!(settings.caption);
    assert_eq!(settings.caption_position, CaptionPosition::TopRight);
    assert_eq!(settings.caption_size, 20.0);
    assert_eq!(settings.fps, 60);
    assert!(!settings.preload);

    // A file that says nothing keeps today's defaults, including the picture
    // directory a bare `skyla` has always used.
    let defaults = settings::normalized(
        guile
            .read(&write(
                directory.path(),
                "empty.scm",
                "(use-modules (skyla config))\n(skyla!)\n",
            ))
            .expect("an empty configuration is read"),
    );
    let engine = Settings::default();

    assert_eq!(defaults.paths, vec![settings::default_pictures_directory()]);
    assert_eq!(defaults.current, None);
    // One wallpaper for the whole desktop: no output has an entry of its own.
    assert!(defaults.wallpapers.is_empty());
    assert!(defaults.for_monitor(Some("eDP-1")).is_none());
    assert_eq!(defaults.interval_seconds, engine.interval_seconds);
    assert_eq!(defaults.shuffle, engine.shuffle);
    assert_eq!(defaults.animations, engine.animations);
    assert_eq!(defaults.animation_ms, engine.animation_ms);
    assert_eq!(defaults.easing, engine.easing);
    assert_eq!(defaults.fit, engine.fit);
    assert_eq!(defaults.ken_burns, engine.ken_burns);
    assert_eq!(defaults.overlay, engine.overlay);
    assert_eq!(defaults.overlay_colour, engine.overlay_colour);
    assert_eq!(defaults.overlay_width, engine.overlay_width);
    assert!(!defaults.caption);
    assert_eq!(defaults.video, engine.video);
    assert_eq!(defaults.mute_video, engine.mute_video);
    assert_eq!(defaults.fps, 0);
    assert!(defaults.preload);

    // A file that stops calling `(skyla!)` goes back to the defaults rather
    // than keeping the wallpaper the previous save asked for.
    let forgotten = settings::normalized(
        guile
            .read(&write(
                directory.path(),
                "forgotten.scm",
                "(use-modules (skyla config))\n;; nothing configured any more\n",
            ))
            .expect("a file that configures nothing is read"),
    );

    assert_eq!(forgotten.interval_seconds, engine.interval_seconds);
    assert_eq!(forgotten.animations, engine.animations);

    // `#f` is "unset": a collection but no starting picture.
    let unset = guile
        .read(&write(
            directory.path(),
            "unset.scm",
            "(use-modules (skyla config)) (skyla! #:paths \"/wallpapers/a\" #:current #f)\n",
        ))
        .expect("a single path and an unset current are read");

    assert_eq!(unset.paths, vec![PathBuf::from("/wallpapers/a")]);
    assert_eq!(unset.current, None);

    // A name may be written as a symbol or as a string, and the bounds are the
    // engine's own.
    let names = settings::normalized(
        guile
            .read(&write(
                directory.path(),
                "names.scm",
                "(use-modules (skyla config))\n(skyla! #:animation \"Fade\" #:fit \"fill\" \
                 #:easing \"EASE-OUT\" #:overlay \"corners\" \
                 #:interval 999999 #:animation-duration 999999 #:fps 2 #:caption-size 400)\n",
            ))
            .expect("string names are read"),
    );

    assert_eq!(names.animation(), Animation::Fade);
    assert_eq!(names.fit, Fit::Fill);
    assert_eq!(names.easing, Easing::EaseOut);
    assert_eq!(names.overlay, Overlay::Corners);
    assert_eq!(names.interval_seconds, 86_400);
    assert_eq!(names.animation_ms, 10_000);
    assert_eq!(names.fps, skyla::MIN_FPS);
    assert_eq!(names.caption_size, skyla::MAX_CAPTION_SIZE);

    // The boolean spelling of Ken Burns is the same setting as the mode.
    let breathing = guile
        .read(&write(
            directory.path(),
            "breathing.scm",
            "(use-modules (skyla config)) (skyla! #:ken-burns? #t)\n",
        ))
        .expect("the Ken Burns boolean is read");

    assert_eq!(breathing.ken_burns, KenBurns::Zoom);

    // A key the language does not know is ignored, and the file still loads.
    let extended = guile
        .read(&write(
            directory.path(),
            "extended.scm",
            "(use-modules (skyla config)) (skyla! #:fit 'cover #:future-key 1)\n",
        ))
        .expect("an unknown keyword is ignored");

    assert_eq!(extended.fit, Fit::Cover);

    // A file may use the helpers, because the file is Scheme and not a format.
    let helpers = guile
        .read(&write(
            directory.path(),
            "helpers.scm",
            r#"
(use-modules (skyla config))
(skyla! #:paths (list (skyla-expand "~/pictures/wallpapers")
                       (skyla-env "WALLPAPER_DIR" "/usr/share/backgrounds")))
"#,
        ))
        .expect("the helpers are read");
    let home = std::env::var("HOME").unwrap_or_default();

    assert_eq!(
        helpers.paths,
        vec![
            PathBuf::from(format!("{home}/pictures/wallpapers")),
            PathBuf::from("/usr/share/backgrounds"),
        ]
    );

    // A preset fills in the values a file does not name; a keyword beside it
    // always wins.
    let preset = guile
        .read(&write(
            directory.path(),
            "preset.scm",
            "(use-modules (skyla config)) (skyla! #:preset 'live #:interval 42)\n",
        ))
        .expect("a preset is read");

    assert_eq!(preset.interval_seconds, 42);
    assert_eq!(preset.animation_ms, 900);
    assert_eq!(preset.easing, Easing::Expo);
    assert_eq!(preset.ken_burns, KenBurns::Drift);
    assert_eq!(preset.overlay, Overlay::Trace);
    assert!(preset.caption);
    assert_eq!(
        preset.animations,
        vec![
            Animation::WipeLeft,
            Animation::Defocus,
            Animation::Zoom,
            Animation::Circle
        ]
    );

    // And a preset can be applied as a whole, which is how a file starts from
    // one without naming its keys.
    let applied = guile
        .read(&write(
            directory.path(),
            "applied.scm",
            "(use-modules (skyla config)) (apply skyla! (skyla-preset 'minimal))\n",
        ))
        .expect("a preset is applied");

    assert_eq!(applied.interval_seconds, 1800);
    assert_eq!(applied.animations, vec![Animation::Fade]);
    assert_eq!(applied.animation_ms, 600);
    assert_eq!(applied.easing, Easing::Linear);
    assert_eq!(applied.ken_burns, KenBurns::None);

    // A value whose name is wrong is reported, with the names that would have
    // worked -- a typo must not silently become the default.
    for (name, body, wanted) in [
        (
            "bad-animation.scm",
            "(skyla! #:animation 'crossfad)",
            "crossfade",
        ),
        ("bad-easing.scm", "(skyla! #:easing 'bouncy)", "ease-in"),
        ("bad-fit.scm", "(skyla! #:fit 'squish)", "contain"),
        ("bad-overlay.scm", "(skyla! #:overlay 'glitter)", "corners"),
        (
            "bad-colour.scm",
            "(skyla! #:overlay-colour \"#gggggg\")",
            "colour",
        ),
        (
            "bad-type.scm",
            "(skyla! #:interval \"soon\")",
            "whole number",
        ),
        ("bad-preset.scm", "(skyla! #:preset 'loud)", "cinematic"),
        // A `#:wallpapers` entry has to say what the output shows: a number or
        // a key the engine does not have is reported, not silently dropped.
        (
            "bad-wallpaper.scm",
            "(skyla! #:wallpapers '((eDP-1 . 42)))",
            "wallpapers expects",
        ),
        (
            "bad-wallpaper-key.scm",
            "(skyla! #:wallpapers '((eDP-1 . ((bogus . 1)))))",
            "expects paths or current",
        ),
        (
            "bad-wallpaper-shape.scm",
            "(skyla! #:wallpapers \"none\")",
            "alist of outputs",
        ),
    ] {
        let broken = write(
            directory.path(),
            name,
            &format!("(use-modules (skyla config))\n{body}\n"),
        );
        let error = guile.read(&broken).expect_err("the name is refused");

        assert!(
            error.contains(wanted),
            "{name}: '{error}' does not mention '{wanted}'"
        );
    }

    // A file that raises is an error, not a panic.
    let broken = write(
        directory.path(),
        "broken.scm",
        "(use-modules (skyla config)) (skyla! #:paths (list",
    );

    assert!(guile.read(&broken).is_err());

    // A missing file is an error the caller can report; the program decides to
    // run on its defaults instead.
    assert!(guile.read(&directory.path().join("absent.scm")).is_err());

    // `--print-config` needs no display, and prints what the engine will use.
    let printed = print_config(&config);

    assert!(
        printed.status.success(),
        "{}",
        String::from_utf8_lossy(&printed.stderr)
    );

    let output = String::from_utf8_lossy(&printed.stdout);

    assert!(output.contains(&format!("skyla {VERSION}")), "{output}");
    assert!(output.contains("interval_seconds: 60"), "{output}");
    assert!(output.contains("wallpapers: ["), "{output}");
    assert!(output.contains("monitor: \"HDMI-A-1\""), "{output}");
    assert!(output.contains("animation_ms: 400"), "{output}");
    assert!(output.contains("easing: Expo"), "{output}");
    assert!(output.contains("fit: Contain"), "{output}");
    assert!(output.contains("ken_burns: Drift"), "{output}");
    assert!(output.contains("overlay: Trace"), "{output}");
    assert!(output.contains("overlay_colour: #ffd166"), "{output}");
    assert!(output.contains("caption: true"), "{output}");
    assert!(output.contains("caption_position: TopRight"), "{output}");
    assert!(output.contains("fps: 60"), "{output}");
    assert!(output.contains("preload: false"), "{output}");
    assert!(output.contains("video: false"), "{output}");
    assert!(output.contains("mute_video: false"), "{output}");

    // A broken file is reported and the program does not pretend it read it.
    let printed = print_config(&broken);

    assert!(!printed.status.success());
    assert!(printed.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&printed.stderr).contains("Scheme raised an exception"),
        "{}",
        String::from_utf8_lossy(&printed.stderr)
    );

    // A missing file prints the defaults, because that is what starts.
    let printed = print_config(&directory.path().join("absent.scm"));

    assert!(printed.status.success());

    let output = String::from_utf8_lossy(&printed.stdout);

    assert!(output.contains("interval_seconds: 900"), "{output}");
    assert!(
        output.contains("animations: [\n        Crossfade,\n    ]"),
        "{output}"
    );

    // The Scheme the language lives in is never the working directory.
    for path in settings::scheme_paths() {
        assert!(path.is_absolute(), "{} is relative", path.display());
    }

    println!("skyla config: ok");
}
