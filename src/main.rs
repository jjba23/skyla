// Skýla -- a standalone wallpaper engine for GTK4 Wayland desktops
//
// SPDX-License-Identifier: MIT
// Copyright © Josep Bigorra <jjbigorra@gmail.com>

//! Skýla's command line and GTK application.
//!
//! The wallpaper is configured by its own Scheme file, which this program
//! evaluates with libguile ([`skyla::settings`]).  The flags that used to be the
//! only way to configure it still work and override the file, so an existing
//! shell that starts it with arguments gets the same wallpaper it always got.
//!
//! The file is watched while the daemon stays resident: a save is read again
//! on the main loop, and a file that raises is reported with the wallpaper left
//! as it was.  The Guile runtime is created once, on the main thread, and is
//! thread-affine; nothing here moves it.

use std::cell::RefCell;
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;

use gtk::prelude::*;
use gtk4 as gtk;

use skyla::settings::{self, Config};
use skyla::wallpaper::{Animation, Fit};
use skyla::{Settings, VERSION, surface};

const HELP: &str = "\
skyla -- a standalone wallpaper engine for GTK4 Wayland desktops

Usage: skyla [OPTIONS]

  --config PATH             Read this Scheme settings file
                            (default: $XDG_CONFIG_HOME/skyla/settings.scm)
  --path DIR                Add a wallpaper directory (repeatable)
  --current FILE            Start with FILE
  --interval SECONDS        Rotation interval, 0 disables it (default 900)
  --shuffle / --no-shuffle  Shuffle the rotation (default on)
  --animation NAME          none, crossfade, fade, slide-left, slide-right,
                            slide-up, slide-down or zoom
  --animation-duration MS   Transition length, 0..10000 (default 1200)
  --fit NAME                cover, contain or fill
  --ken-burns / --no-ken-burns
  --video / --no-video      Allow video wallpapers (default on)
  --mute-video / --unmute-video
  --print-config            Print the normalized configuration and exit
  -h, --help                Show this help
  -V, --version             Show the version

The settings file is Scheme: `(skyla! #:paths (list \"~/Pictures\") ...)`.
Every flag above names the setting of the same name, and a flag given on the
command line wins over the file.  A file that is missing leaves the defaults; a
file that raises is reported and the wallpaper keeps what it has.

The file is watched: saving it re-reads the wallpaper without a restart.
";

const APPLICATION_ID: &str = "org.jointhefreeworld.skyla";

fn main() -> ExitCode {
    let options = match Options::parse(std::env::args().skip(1)) {
        Ok(options) => options,
        Err(message) => return usage_error(&message),
    };

    if options.help {
        print!("{HELP}");

        return ExitCode::SUCCESS;
    }

    if options.version {
        println!("skyla {VERSION}");

        return ExitCode::SUCCESS;
    }

    // The configuration is read before GTK is started, so `--print-config` and a
    // headless `--print-config --config FILE` need no display at all.
    let mut guile = None;
    let settings = match options.read(&mut guile, None) {
        Ok(settings) => settings,
        Err(message) => {
            eprintln!("skyla: {message}");

            return ExitCode::FAILURE;
        }
    };

    if options.print_config {
        println!("/* skyla {VERSION}: {} */", options.config.display());
        println!("{settings:#?}");

        return ExitCode::SUCCESS;
    }

    let application = gtk::Application::builder()
        .application_id(APPLICATION_ID)
        .build();
    let daemon = Rc::new(Daemon {
        application: application.clone(),
        options,
        guile: RefCell::new(guile),
        settings: RefCell::new(settings),
        watch: RefCell::new(None),
    });
    let activate = Rc::clone(&daemon);

    application.connect_activate(move |application| {
        activate.activate(application);
    });

    // A GTK application lives only as long as something holds it, and a window
    // is the usual holder.  A wallpaper whose collection is empty -- or whose
    // settings file has just been emptied -- has no window but is still the
    // program that will read the next save, so it holds the application itself
    // and stays resident until the session stops it.
    let _hold = application.hold();

    let _ = application.run();

    ExitCode::SUCCESS
}

// ---------------------------------------------------------------------------
// The running wallpaper
// ---------------------------------------------------------------------------

/// The resident wallpaper: what it was configured with, the Guile runtime that
/// reads the file again, and the file's own watch.
struct Daemon {
    application: gtk::Application,
    options: Options,
    /// The Guile runtime, created once on the main thread.  `None` until a
    /// settings file exists; the wallpaper then runs on its defaults and only
    /// pays for Guile once there is something to read.
    guile: RefCell<Option<Config>>,
    settings: RefCell<Settings>,
    /// The settings file's watch, so a save is picked up without a shell to say
    /// so.  Dropping the monitor stops the watch.
    watch: RefCell<Option<(gtk::gio::FileMonitor, gtk::glib::SignalHandlerId)>>,
}

impl Daemon {
    fn activate(self: &Rc<Self>, _application: &gtk::Application) {
        let settings = self.settings.borrow().clone();

        surface::present(&self.application, &settings);
        self.watch();
    }

    /// Read the settings file again and draw what it describes.
    ///
    /// The wallpaper that is on screen is where a reload starts: a save that
    /// only changed the interval, the fit or the transition keeps the picture
    /// rather than jumping back to the first item of the collection.
    fn reload(&self) {
        let shown = surface::selected();
        let settings = match self
            .options
            .read(&mut self.guile.borrow_mut(), shown.as_deref())
        {
            Ok(settings) => settings,
            Err(message) => {
                eprintln!("skyla: {message}; the wallpaper keeps what it has");

                return;
            }
        };

        *self.settings.borrow_mut() = settings.clone();
        surface::present(&self.application, &settings);
    }

    /// Watch the settings file.  The watch is on the file rather than on its
    /// directory, so a renderer that renames a temporary file over it still
    /// lands as a change to the file itself.  A file that does not exist yet is
    /// watched all the same: creating it is the save that configures a machine
    /// for the first time.
    fn watch(self: &Rc<Self>) {
        let file = gtk::gio::File::for_path(&self.options.config);
        let monitor = match file.monitor_file(
            gtk::gio::FileMonitorFlags::NONE,
            None::<&gtk::gio::Cancellable>,
        ) {
            Ok(monitor) => monitor,
            Err(error) => {
                eprintln!(
                    "skyla: cannot watch {}: {error}; a save needs a restart",
                    self.options.config.display()
                );

                return;
            }
        };
        let weak = Rc::downgrade(self);
        let handler = monitor.connect_changed(move |_, _, _, _| {
            if let Some(daemon) = weak.upgrade() {
                daemon.reload();
            }
        });

        *self.watch.borrow_mut() = Some((monitor, handler));
    }
}

// ---------------------------------------------------------------------------
// The command line
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
struct Options {
    config: PathBuf,
    overrides: Overrides,
    help: bool,
    version: bool,
    print_config: bool,
}

/// The flags that were actually given.  A flag that is absent leaves the
/// settings file's value alone; a flag that is present wins over it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Overrides {
    paths: Option<Vec<PathBuf>>,
    current: Option<PathBuf>,
    interval_seconds: Option<u32>,
    shuffle: Option<bool>,
    animation: Option<Animation>,
    animation_ms: Option<u32>,
    fit: Option<Fit>,
    ken_burns: Option<bool>,
    video: Option<bool>,
    mute_video: Option<bool>,
}

impl Options {
    fn parse<I: Iterator<Item = String>>(arguments: I) -> Result<Self, String> {
        let mut options = Self {
            config: settings::default_config_path(),
            overrides: Overrides::default(),
            help: false,
            version: false,
            print_config: false,
        };
        let mut arguments = arguments;

        while let Some(argument) = arguments.next() {
            let (name, inline) = match argument.split_once('=') {
                Some((name, value)) => (name.to_owned(), Some(value.to_owned())),
                None => (argument, None),
            };
            let mut value = || {
                inline
                    .clone()
                    .filter(|value| !value.is_empty())
                    .or_else(|| arguments.next().filter(|value| !value.is_empty()))
                    .ok_or_else(|| format!("'{name}' needs a value"))
            };

            match name.as_str() {
                "--config" => options.config = PathBuf::from(value()?),
                "--path" => options
                    .overrides
                    .paths
                    .get_or_insert_with(Vec::new)
                    .push(PathBuf::from(value()?)),
                "--current" => options.overrides.current = Some(PathBuf::from(value()?)),
                "--interval" => {
                    options.overrides.interval_seconds = Some(parse_number(&value()?, &name)?)
                }
                "--animation" => {
                    options.overrides.animation = Some(parse_animation(&value()?, &name)?)
                }
                "--animation-duration" => {
                    options.overrides.animation_ms = Some(parse_number(&value()?, &name)?)
                }
                "--fit" => options.overrides.fit = Some(parse_fit(&value()?, &name)?),
                "--shuffle" => options.overrides.shuffle = Some(true),
                "--no-shuffle" => options.overrides.shuffle = Some(false),
                "--ken-burns" => options.overrides.ken_burns = Some(true),
                "--no-ken-burns" => options.overrides.ken_burns = Some(false),
                "--video" => options.overrides.video = Some(true),
                "--no-video" => options.overrides.video = Some(false),
                "--mute-video" => options.overrides.mute_video = Some(true),
                "--unmute-video" => options.overrides.mute_video = Some(false),
                "--print-config" => options.print_config = true,
                "-h" | "--help" => options.help = true,
                "-V" | "--version" => options.version = true,
                other => return Err(format!("unknown option '{other}'")),
            }
        }

        Ok(options)
    }

    /// The settings this invocation asks for: the file when there is one, the
    /// defaults when there is not, and this command line's own flags on top.
    ///
    /// `next` is the picture to keep across a reload; a command line `--current`
    /// or a `#:current` in the file always wins over it.
    fn read(
        &self,
        guile: &mut Option<Config>,
        next: Option<&std::path::Path>,
    ) -> Result<Settings, String> {
        let mut file = if self.config.is_file() {
            if guile.is_none() {
                *guile = Some(Config::open()?);
            }

            let Some(runtime) = guile.as_ref() else {
                return Err("the Guile runtime could not be started".to_owned());
            };

            runtime.read(&self.config)?
        } else {
            Settings::default()
        };

        if file.current.is_none() {
            file.current = next.map(std::path::Path::to_owned);
        }

        self.overrides.apply(&mut file);

        Ok(settings::normalized(file))
    }
}

impl Overrides {
    fn apply(&self, settings: &mut Settings) {
        if let Some(paths) = self.paths.as_ref() {
            settings.paths = paths.clone();
        }

        if self.current.is_some() {
            settings.current = self.current.clone();
        }

        if let Some(interval) = self.interval_seconds {
            settings.interval_seconds = interval;
        }

        if let Some(shuffle) = self.shuffle {
            settings.shuffle = shuffle;
        }

        if let Some(animation) = self.animation {
            settings.animation = animation;
        }

        if let Some(animation_ms) = self.animation_ms {
            settings.animation_ms = animation_ms;
        }

        if let Some(fit) = self.fit {
            settings.fit = fit;
        }

        if let Some(ken_burns) = self.ken_burns {
            settings.ken_burns = ken_burns;
        }

        if let Some(video) = self.video {
            settings.video = video;
        }

        if let Some(mute_video) = self.mute_video {
            settings.mute_video = mute_video;
        }
    }
}

fn parse_number(value: &str, option: &str) -> Result<u32, String> {
    value
        .parse()
        .map_err(|_| format!("'{option}' needs a number, not '{value}'"))
}

fn parse_animation(value: &str, option: &str) -> Result<Animation, String> {
    Animation::parse(value)
        .ok_or_else(|| format!("'{option}' needs a known animation, not '{value}'"))
}

fn parse_fit(value: &str, option: &str) -> Result<Fit, String> {
    Fit::parse(value).ok_or_else(|| format!("'{option}' needs a known fit, not '{value}'"))
}

fn usage_error(message: &str) -> ExitCode {
    eprintln!("skyla: {message}; try --help");

    ExitCode::from(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A configuration path that cannot exist, so a test reads the defaults
    /// rather than whatever this machine has configured for itself.
    const ABSENT: &str = "/nonexistent/skyla/settings.scm";

    fn parse(arguments: &[&str]) -> Options {
        let mut all = vec!["--config", ABSENT];

        all.extend_from_slice(arguments);

        Options::parse(all.into_iter().map(str::to_owned)).expect("the arguments parse")
    }

    #[test]
    fn the_config_path_can_be_named() {
        let options = Options::parse(["--config".to_owned(), "/tmp/x.scm".to_owned()].into_iter())
            .expect("the arguments parse");

        assert_eq!(options.config, PathBuf::from("/tmp/x.scm"));
    }

    #[test]
    fn a_bare_command_line_keeps_the_defaults() {
        let options = parse(&[]);
        let settings = options.read(&mut None, None).expect("the defaults");

        assert_eq!(options.config, PathBuf::from(ABSENT));
        assert_eq!(settings.interval_seconds, 900);
        assert_eq!(settings.animation, Animation::Crossfade);
        assert_eq!(settings.animation_ms, 1200);
        assert_eq!(settings.fit, Fit::Cover);
        assert!(settings.shuffle);
        assert!(!settings.ken_burns);
        assert!(settings.video);
        assert!(settings.mute_video);
        assert_eq!(settings.paths, vec![settings::default_pictures_directory()]);
    }

    #[test]
    fn every_flag_is_an_override() {
        let options = parse(&[
            "--path",
            "/a",
            "--path=/b",
            "--current",
            "/c.png",
            "--interval",
            "30",
            "--no-shuffle",
            "--animation",
            "Zoom",
            "--animation-duration",
            "500",
            "--fit",
            "fill",
            "--ken-burns",
            "--no-video",
            "--mute-video",
        ]);
        let settings = options.read(&mut None, None).expect("the flags");

        assert_eq!(
            settings.paths,
            vec![PathBuf::from("/a"), PathBuf::from("/b")]
        );
        assert_eq!(settings.current, Some(PathBuf::from("/c.png")));
        assert_eq!(settings.interval_seconds, 30);
        assert!(!settings.shuffle);
        assert_eq!(settings.animation, Animation::Zoom);
        assert_eq!(settings.animation_ms, 500);
        assert_eq!(settings.fit, Fit::Fill);
        assert!(settings.ken_burns);
        assert!(!settings.video);
        assert!(settings.mute_video);
    }

    #[test]
    fn the_file_wins_over_the_defaults_and_the_flag_over_the_file() {
        // What a settings file produced, before any flag is applied.
        let from_file = Settings {
            interval_seconds: 60,
            fit: Fit::Fill,
            ..Settings::default()
        };
        let mut settings = from_file.clone();

        parse(&["--interval", "15"]).overrides.apply(&mut settings);

        assert_eq!(settings.interval_seconds, 15);
        assert_eq!(settings.fit, Fit::Fill);

        let mut settings = from_file;

        parse(&[]).overrides.apply(&mut settings);

        assert_eq!(settings.interval_seconds, 60);
        assert_eq!(settings.fit, Fit::Fill);

        // A picture named on the command line still wins over a reload's own.
        let mut guile = None;
        let shown = std::path::PathBuf::from("/shown.png");
        let kept = parse(&[])
            .read(&mut guile, Some(&shown))
            .expect("the defaults and a picture");

        assert_eq!(kept.current, Some(shown.clone()));

        let named = parse(&["--current", "/named.png"])
            .read(&mut guile, Some(&shown))
            .expect("the defaults, a picture and a flag");

        assert_eq!(named.current, Some(PathBuf::from("/named.png")));
    }

    #[test]
    fn a_flag_with_no_value_is_a_usage_error() {
        assert!(
            Options::parse(["--config".to_owned()].into_iter())
                .expect_err("a missing value")
                .contains("--config")
        );
        assert!(
            Options::parse(["--interval".to_owned(), "soon".to_owned()].into_iter())
                .expect_err("a bad number")
                .contains("--interval")
        );
        assert!(
            Options::parse(["--animation".to_owned(), "explode".to_owned()].into_iter())
                .expect_err("an unknown animation")
                .contains("--animation")
        );
    }
}
