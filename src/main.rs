// mural -- a wallpaper engine for GTK4 Wayland desktops
//
// SPDX-License-Identifier: MIT
// Copyright © Josep Bigorra <jjbigorra@gmail.com>

//! Mural's command line and GTK application.

use std::path::PathBuf;
use std::process::ExitCode;

use gtk::prelude::*;
use gtk4 as gtk;

use mural::wallpaper::{Animation, Fit};
use mural::{Settings, surface};

const HELP: &str = "\
mural -- a wallpaper engine for GTK4 Wayland desktops

Usage: mural [OPTIONS]

  --path DIR                Add a wallpaper directory (repeatable)
  --current FILE            Start with FILE
  --interval SECONDS        Rotation interval, 0 disables it (default 900)
  --shuffle / --no-shuffle  Shuffle the rotation (default on)
  --animation NAME          none, crossfade, fade, slide-left, slide-right,
                            slide-up, slide-down or zoom
  --animation-duration MS   Transition length, 0..10000 (default 1200)
  --fit NAME                cover, contain, fill, scale-down or center
  --ken-burns / --no-ken-burns
  --video / --no-video      Allow video wallpapers (default on)
  --mute-video / --unmute-video
  --print-config            Print the normalized configuration and exit
  -h, --help                Show this help
  -V, --version             Show the version
";

fn main() -> ExitCode {
    let mut settings = Settings::default();
    let mut args = std::env::args().skip(1);

    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--path" => match args.next() {
                Some(path) => settings.paths.push(PathBuf::from(path)),
                None => return usage_error("--path needs a directory"),
            },
            "--current" => match args.next() {
                Some(path) => settings.current = Some(PathBuf::from(path)),
                None => return usage_error("--current needs a file"),
            },
            "--interval" => match number(args.next(), "--interval") {
                Ok(value) => settings.interval_seconds = value.clamp(0, 86_400),
                Err(message) => return usage_error(&message),
            },
            "--shuffle" => settings.shuffle = true,
            "--no-shuffle" => settings.shuffle = false,
            "--animation" => match args.next().as_deref().and_then(Animation::parse) {
                Some(animation) => settings.animation = animation,
                None => return usage_error("--animation needs a known name"),
            },
            "--animation-duration" => match number(args.next(), "--animation-duration") {
                Ok(value) => settings.animation_ms = value.clamp(0, 10_000),
                Err(message) => return usage_error(&message),
            },
            "--fit" => match args.next().as_deref().and_then(Fit::parse) {
                Some(fit) => settings.fit = fit,
                None => return usage_error("--fit needs a known name"),
            },
            "--ken-burns" => settings.ken_burns = true,
            "--no-ken-burns" => settings.ken_burns = false,
            "--video" => settings.video = true,
            "--no-video" => settings.video = false,
            "--mute-video" => settings.mute_video = true,
            "--unmute-video" => settings.mute_video = false,
            "--print-config" => {
                println!("{settings:#?}");

                return ExitCode::SUCCESS;
            }
            "-h" | "--help" => {
                print!("{HELP}");

                return ExitCode::SUCCESS;
            }
            "-V" | "--version" => {
                println!("mural {}", env!("CARGO_PKG_VERSION"));

                return ExitCode::SUCCESS;
            }
            other => return usage_error(&format!("unknown option '{other}'")),
        }
    }

    if settings.paths.is_empty() {
        settings.paths.push(
            std::env::var("XDG_PICTURES_DIR")
                .map(PathBuf::from)
                .or_else(|_| std::env::var("HOME").map(|home| PathBuf::from(home).join("Pictures")))
                .unwrap_or_else(|_| PathBuf::from("Pictures")),
        );
    }

    let application = gtk::Application::builder()
        .application_id("org.jointhefreeworld.mural")
        .build();

    application.connect_activate(move |application| {
        surface::present(application, &settings);
    });

    let _ = application.run();

    ExitCode::SUCCESS
}

fn number(value: Option<String>, option: &str) -> Result<u32, String> {
    value
        .ok_or_else(|| format!("{option} needs a number"))?
        .parse()
        .map_err(|_| format!("{option} needs a number"))
}

fn usage_error(message: &str) -> ExitCode {
    eprintln!("mural: {message}; try --help");

    ExitCode::from(2)
}
