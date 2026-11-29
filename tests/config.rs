// Skýla -- a standalone wallpaper engine for GTK4 Wayland desktops
//
// SPDX-License-Identifier: MIT
// Copyright © Josep Bigorra <jjbigorra@gmail.com>

//! Skýla's own Scheme configuration, read without a shell and without a
//! display: every key the language exposes, the defaults a file that says
//! nothing keeps, the values a file cannot say, and the two failures -- a file
//! that raises and a file that is not there.
//!
//! The decoded settings are checked through the library ([`skyla::settings`]),
//! and the program is run twice to prove `--print-config` is headless: once for
//! a complete file, once for a broken one.

use std::path::Path;
use std::process::Command;

use skyla::settings::{self, Config};
use skyla::wallpaper::{Animation, Fit};
use skyla::{Settings, VERSION};

fn write(directory: &Path, name: &str, body: &str) -> std::path::PathBuf {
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
        r#"
(use-modules (skyla config))
(skyla!
 #:paths (list "/wallpapers/a" "/wallpapers/b")
 #:current "/wallpapers/b/sky.png"
 #:interval 60
 #:shuffle? #f
 #:animation 'slide-left
 #:animation-duration 400
 #:fit 'contain
 #:ken-burns? #t
 #:video? #f
 #:mute-video? #f)
"#,
    );
    let settings = settings::normalized(guile.read(&config).expect("the configuration is read"));

    assert_eq!(
        settings.paths,
        vec![
            std::path::PathBuf::from("/wallpapers/a"),
            std::path::PathBuf::from("/wallpapers/b")
        ]
    );
    assert_eq!(
        settings.current,
        Some(std::path::PathBuf::from("/wallpapers/b/sky.png"))
    );
    assert_eq!(settings.interval_seconds, 60);
    assert!(!settings.shuffle);
    assert_eq!(settings.animation, Animation::SlideLeft);
    assert_eq!(settings.animation_ms, 400);
    assert_eq!(settings.fit, Fit::Contain);
    assert!(settings.ken_burns);
    assert!(!settings.video);
    assert!(!settings.mute_video);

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
    assert_eq!(defaults.interval_seconds, engine.interval_seconds);
    assert_eq!(defaults.shuffle, engine.shuffle);
    assert_eq!(defaults.animation, engine.animation);
    assert_eq!(defaults.animation_ms, engine.animation_ms);
    assert_eq!(defaults.fit, engine.fit);
    assert_eq!(defaults.ken_burns, engine.ken_burns);
    assert_eq!(defaults.video, engine.video);
    assert_eq!(defaults.mute_video, engine.mute_video);

    // `#f` is "unset": a collection but no starting picture.
    let unset = guile
        .read(&write(
            directory.path(),
            "unset.scm",
            "(use-modules (skyla config)) (skyla! #:paths \"/wallpapers/a\" #:current #f)\n",
        ))
        .expect("a single path and an unset current are read");

    assert_eq!(unset.paths, vec![std::path::PathBuf::from("/wallpapers/a")]);
    assert_eq!(unset.current, None);

    // A name may be written as a symbol or as a string, and the bounds are the
    // engine's own.
    let names = guile
        .read(&write(
            directory.path(),
            "names.scm",
            "(use-modules (skyla config))\n(skyla! #:animation \"fade\" #:fit \"fill\" \
             #:interval 999999 #:animation-duration 999999)\n",
        ))
        .expect("string names are read");

    assert_eq!(names.animation, Animation::Fade);
    assert_eq!(names.fit, Fit::Fill);
    assert_eq!(names.interval_seconds, 86_400);
    assert_eq!(names.animation_ms, 10_000);

    // A key the language does not know is ignored, and the file still loads.
    let extended = guile
        .read(&write(
            directory.path(),
            "extended.scm",
            "(use-modules (skyla config)) (skyla! #:fit 'cover #:future-key 1)\n",
        ))
        .expect("an unknown keyword is ignored");

    assert_eq!(extended.fit, Fit::Cover);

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
    assert!(output.contains("animation: SlideLeft"), "{output}");
    assert!(output.contains("animation_ms: 400"), "{output}");
    assert!(output.contains("fit: Contain"), "{output}");
    assert!(output.contains("ken_burns: true"), "{output}");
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
    assert!(output.contains("animation: Crossfade"), "{output}");

    // The Scheme the language lives in is never the working directory.
    for path in settings::scheme_paths() {
        assert!(path.is_absolute(), "{} is relative", path.display());
    }

    println!("skyla config: ok");
}
