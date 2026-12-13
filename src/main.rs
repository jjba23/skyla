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

use skyla::overlay::{CaptionPosition, Colour, Overlay};
use skyla::settings::{self, Config};
use skyla::wallpaper::{Animation, Easing, Fit, KenBurns};
use skyla::{MonitorWallpaper, Settings, VERSION, control, picker, surface};

const HELP: &str = "\
skyla -- a standalone wallpaper engine for GTK4 Wayland desktops

Usage: skyla [OPTIONS]

  --config PATH             Read this Scheme settings file
                            (default: $XDG_CONFIG_HOME/skyla/settings.scm)
  --path DIR                Add a wallpaper directory (repeatable)
  --wallpaper CONNECTOR=PATH
                            Show PATH on this output (repeatable); every
                            output not named keeps the shared wallpaper
  --current FILE            Start with FILE
  --interval SECONDS        Rotation interval, 0 disables it (default 900)
  --shuffle / --no-shuffle  Shuffle the rotation (default on)
  --animation NAME          none, crossfade, fade, slide-left, slide-right,
                            slide-up, slide-down, zoom, wipe-left, wipe-right,
                            wipe-up, wipe-down, circle or defocus (repeatable:
                            the list is cycled through)
  --animation-duration MS   Transition length, 0..10000 (default 1200)
  --easing NAME             linear, smooth, ease-in, ease-out or expo
  --fit NAME                cover, contain or fill
  --ken-burns / --no-ken-burns
  --ken-burns-mode NAME     none, zoom, pan or drift
  --ken-burns-period S      Seconds for one Ken Burns cycle (5..3600)
  --overlay NAME            none, frame, trace or corners
  --overlay-colour COLOUR   #rrggbb, #rgb or a name such as gold
  --overlay-width PX        Outline width, 1..64 (default 3)
  --caption / --no-caption  Draw the arriving picture's name
  --caption-position NAME   top-left, top-right, bottom-left, bottom-right
  --caption-size POINTS     Caption size, 6..96 (default 14)
  --fps RATE                Frame-rate cap, 0 for the screen's own rate
  --preload / --no-preload  Decode the next picture before it is needed
  --video / --no-video      Allow video wallpapers (default on)
  --mute-video / --unmute-video
  --enable / --disable      Draw a background, or draw nothing
  --print-config            Print the normalized configuration and exit
  -h, --help                Show this help
  -V, --version             Show the version

Change the picture the running engine shows:

  skyla next|prev           step through the collection
  skyla random              pick one that is not on the screen
  skyla set PATH            show this picture
  skyla restore             apply the recorded choice again
  skyla current             print the picture on the screen
  skyla list                print the collection
  skyla pick                choose one from a floating grid

These run without a display and without starting a second engine: the choice is
written to $XDG_STATE_HOME/skyla/current, which the running engine watches, so a
keybinding, a bar button or a program can change the background and the rotation
carries on from what it chose.

`skyla pick` is the one verb that needs a display.  It opens the collection as a
grid of thumbnails, floating in the middle of the screen over a card that is
barely there, with the picture already on screen marked out of it.  A click (or
Enter on a focused tile) records that picture the way `skyla set` does and
closes; Escape closes it and chooses nothing.

The settings file is Scheme: `(skyla! #:paths (list \"~/Pictures\") ...)`.
Every flag above names the setting of the same name, and a flag given on the
command line wins over the file.  A file that is missing leaves the defaults; a
file that raises is reported and the wallpaper keeps what it has.

The file is watched: saving it re-reads the wallpaper without a restart.
";

const APPLICATION_ID: &str = "org.jointhefreeworld.skyla";

fn main() -> ExitCode {
    // A verb is the first argument and nothing else: `skyla next` is a picture,
    // `skyla --interval 30` is the daemon.  It is stripped before the options
    // are parsed so one parser serves both, and `set` takes its path with it -
    // a bare file name is not an option, and the parser is right to refuse one.
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let verb = arguments
        .first()
        .filter(|word| control::is_verb(word) || picker::is_verb(word))
        .cloned();
    let (verb_args, rest) = match &verb {
        Some(word) => {
            let operands = arguments[1..].to_vec();
            let options = if word == "set" {
                arguments.get(2..).unwrap_or_default().to_vec()
            } else {
                operands.clone()
            };

            (operands, options)
        }
        None => (Vec::new(), arguments),
    };

    let options = match Options::parse(rest.into_iter()) {
        Ok(options) => options,
        Err(message) => return usage_error(&message),
    };

    if options.help {
        print_text(HELP);

        return ExitCode::SUCCESS;
    }

    if options.version {
        print_line(&format!("skyla {VERSION}"));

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
        // A closed pipe (--print-config | head) is not a failure worth a panic.
        let printed = format!(
            "/* skyla {VERSION}: {} */\n{settings:#?}",
            options.config.display()
        );

        print_line(&printed);

        return ExitCode::SUCCESS;
    }

    // A verb answers here, before GTK is started: the picture is recorded and
    // the daemon that watches the record is the one that draws it.  `pick` is
    // the exception - it is a window, so it starts GTK itself - but it answers
    // the same way, by recording what was chosen.
    if let Some(word) = verb {
        if picker::is_verb(&word) {
            return picker::run(&settings);
        }

        return control::run(&word, &verb_args, &settings);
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
        state_watch: RefCell::new(None),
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

    // Skýla parses its own arguments, so GApplication is given none: a flag
    // this program understands (`--interval`) is not a GTK option, and handing
    // it over makes GApplication refuse to start at all.
    let program = std::env::args()
        .next()
        .unwrap_or_else(|| "skyla".to_owned());
    let _ = application.run_with_args(&[program.as_str()]);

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
    /// The state file's watch: the picture a verb chose.  Two watches, because
    /// they answer two questions - what the collection is, and which picture of
    /// it is on screen.
    state_watch: RefCell<Option<(gtk::gio::FileMonitor, gtk::glib::SignalHandlerId)>>,
}

impl Daemon {
    fn activate(self: &Rc<Self>, _application: &gtk::Application) {
        let mut settings = self.settings.borrow().clone();

        // The recorded choice is what is on screen: a settings render names a
        // start, and a person who pressed the key after that render has chosen
        // something newer than it.
        if let Some(chosen) = control::read_state() {
            settings.current = Some(chosen);
            *self.settings.borrow_mut() = settings.clone();
        }

        surface::present(&self.application, &settings);

        // Record the picture the start ended on, so `skyla next` walks from what
        // the screen shows even if nothing has been chosen yet.
        if let Some(shown) = surface::selected() {
            let _ = control::record(&shown);
        }

        self.watch();
        self.watch_state();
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

    /// Watch the state file a verb writes, so `skyla next` from a keybinding or
    /// a bar button changes the picture without a restart.
    ///
    /// It is a second watch rather than a second program: the choice is one
    /// line in one file, and the daemon that reads it is the daemon that draws.
    fn watch_state(self: &Rc<Self>) {
        let Some(file) = control::state_file() else {
            return;
        };

        let watched = gtk::gio::File::for_path(&file);
        let monitor = match watched.monitor_file(
            gtk::gio::FileMonitorFlags::NONE,
            None::<&gtk::gio::Cancellable>,
        ) {
            Ok(monitor) => monitor,
            Err(error) => {
                eprintln!(
                    "skyla: cannot watch {}: {error}; a verb needs a restart",
                    file.display()
                );

                return;
            }
        };
        let weak = Rc::downgrade(self);
        let handler = monitor.connect_changed(move |_, _, _, _| {
            if let Some(daemon) = weak.upgrade() {
                daemon.show_recorded();
            }
        });

        *self.state_watch.borrow_mut() = Some((monitor, handler));
    }

    /// Draw the picture the state file names, if it is not the one on screen.
    ///
    /// A record that names the picture already there is not a change, so this
    /// returns instead of re-presenting: that is what keeps the daemon's own
    /// rotation, which records what it chose, from presenting twice.
    fn show_recorded(&self) {
        let Some(chosen) = control::read_state() else {
            return;
        };

        if surface::selected().as_deref() == Some(chosen.as_path()) {
            return;
        }

        let mut settings = self.settings.borrow().clone();

        settings.current = Some(chosen);
        *self.settings.borrow_mut() = settings.clone();
        surface::present(&self.application, &settings);
    }
}

// ---------------------------------------------------------------------------
// The command line
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
struct Options {
    config: PathBuf,
    overrides: Overrides,
    help: bool,
    version: bool,
    print_config: bool,
}

/// The flags that were actually given.  A flag that is absent leaves the
/// settings file's value alone; a flag that is present wins over it.
#[derive(Debug, Clone, PartialEq, Default)]
struct Overrides {
    enabled: Option<bool>,
    paths: Option<Vec<PathBuf>>,
    wallpapers: Option<Vec<MonitorWallpaper>>,
    current: Option<PathBuf>,
    interval_seconds: Option<u32>,
    shuffle: Option<bool>,
    animations: Option<Vec<Animation>>,
    animation_ms: Option<u32>,
    easing: Option<Easing>,
    fit: Option<Fit>,
    ken_burns: Option<KenBurns>,
    ken_burns_period: Option<u32>,
    video: Option<bool>,
    mute_video: Option<bool>,
    overlay: Option<Overlay>,
    overlay_colour: Option<Colour>,
    overlay_width: Option<f64>,
    caption: Option<bool>,
    caption_position: Option<CaptionPosition>,
    caption_size: Option<f64>,
    fps: Option<u32>,
    preload: Option<bool>,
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
                "--wallpaper" => options
                    .overrides
                    .wallpapers
                    .get_or_insert_with(Vec::new)
                    .push(parse_wallpaper(&value()?, &name)?),
                "--interval" => {
                    options.overrides.interval_seconds = Some(parse_number(&value()?, &name)?)
                }
                "--animation" => options
                    .overrides
                    .animations
                    .get_or_insert_with(Vec::new)
                    .push(parse_animation(&value()?, &name)?),
                "--animation-duration" => {
                    options.overrides.animation_ms = Some(parse_number(&value()?, &name)?)
                }
                "--easing" => options.overrides.easing = Some(parse_easing(&value()?, &name)?),
                "--fit" => options.overrides.fit = Some(parse_fit(&value()?, &name)?),
                "--shuffle" => options.overrides.shuffle = Some(true),
                "--no-shuffle" => options.overrides.shuffle = Some(false),
                "--ken-burns" => options.overrides.ken_burns = Some(KenBurns::Zoom),
                "--no-ken-burns" => options.overrides.ken_burns = Some(KenBurns::None),
                "--ken-burns-mode" => {
                    options.overrides.ken_burns = Some(parse_ken_burns(&value()?, &name)?)
                }
                "--ken-burns-period" => {
                    options.overrides.ken_burns_period = Some(parse_number(&value()?, &name)?)
                }
                "--video" => options.overrides.video = Some(true),
                "--no-video" => options.overrides.video = Some(false),
                "--mute-video" => options.overrides.mute_video = Some(true),
                "--unmute-video" => options.overrides.mute_video = Some(false),
                "--overlay" => options.overrides.overlay = Some(parse_overlay(&value()?, &name)?),
                "--overlay-colour" | "--overlay-color" => {
                    options.overrides.overlay_colour = Some(parse_colour(&value()?, &name)?)
                }
                "--overlay-width" => {
                    options.overrides.overlay_width = Some(parse_float(&value()?, &name)?)
                }
                "--caption" => options.overrides.caption = Some(true),
                "--no-caption" => options.overrides.caption = Some(false),
                "--caption-position" => {
                    options.overrides.caption_position = Some(parse_position(&value()?, &name)?)
                }
                "--caption-size" => {
                    options.overrides.caption_size = Some(parse_float(&value()?, &name)?)
                }
                "--fps" => options.overrides.fps = Some(parse_number(&value()?, &name)?),
                "--preload" => options.overrides.preload = Some(true),
                "--no-preload" => options.overrides.preload = Some(false),
                "--enable" => options.overrides.enabled = Some(true),
                "--disable" => options.overrides.enabled = Some(false),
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
        if let Some(enabled) = self.enabled {
            settings.enabled = enabled;
        }

        if let Some(paths) = self.paths.as_ref() {
            settings.paths = paths.clone();
        }

        // A per-output flag adds to what the file configured: `--wallpaper` on
        // the same connector is the flag winning, which is what every other
        // flag does.
        if let Some(wallpapers) = self.wallpapers.as_ref() {
            for wallpaper in wallpapers {
                settings
                    .wallpapers
                    .retain(|existing| !existing.is_for(&wallpaper.monitor));
                settings.wallpapers.push(wallpaper.clone());
            }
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

        if let Some(animations) = self.animations.as_ref() {
            settings.animations = animations.clone();
        }

        if let Some(animation_ms) = self.animation_ms {
            settings.animation_ms = animation_ms;
        }

        if let Some(easing) = self.easing {
            settings.easing = easing;
        }

        if let Some(fit) = self.fit {
            settings.fit = fit;
        }

        if let Some(ken_burns) = self.ken_burns {
            settings.ken_burns = ken_burns;
        }

        if let Some(ken_burns_period) = self.ken_burns_period {
            settings.ken_burns_period = ken_burns_period;
        }

        if let Some(video) = self.video {
            settings.video = video;
        }

        if let Some(mute_video) = self.mute_video {
            settings.mute_video = mute_video;
        }

        if let Some(overlay) = self.overlay {
            settings.overlay = overlay;
        }

        if let Some(overlay_colour) = self.overlay_colour {
            settings.overlay_colour = overlay_colour;
        }

        if let Some(overlay_width) = self.overlay_width {
            settings.overlay_width = overlay_width;
        }

        if let Some(caption) = self.caption {
            settings.caption = caption;
        }

        if let Some(caption_position) = self.caption_position {
            settings.caption_position = caption_position;
        }

        if let Some(caption_size) = self.caption_size {
            settings.caption_size = caption_size;
        }

        if let Some(fps) = self.fps {
            settings.fps = fps;
        }

        if let Some(preload) = self.preload {
            settings.preload = preload;
        }
    }
}

/// `--wallpaper CONNECTOR=PATH`: one output's own picture, which is the command
/// line's spelling of one `#:wallpapers` entry.
///
/// A leading `~` is the user's home directory here too: no shell expands it, and
/// a path typed at a terminal should mean what it means in the settings file.
fn parse_wallpaper(value: &str, option: &str) -> Result<MonitorWallpaper, String> {
    let (monitor, picture) = value
        .split_once('=')
        .ok_or_else(|| format!("'{option}' needs CONNECTOR=PATH, not '{value}'"))?;
    let monitor = monitor.trim();

    if monitor.is_empty() || picture.trim().is_empty() {
        return Err(format!("'{option}' needs CONNECTOR=PATH, not '{value}'"));
    }

    Ok(MonitorWallpaper {
        monitor: monitor.to_owned(),
        paths: Vec::new(),
        current: Some(expand_home(picture.trim())),
    })
}

fn expand_home(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME").filter(|value| !value.is_empty())
    {
        return PathBuf::from(home).join(rest);
    }

    PathBuf::from(path)
}

fn parse_number(value: &str, option: &str) -> Result<u32, String> {
    value
        .parse()
        .map_err(|_| format!("'{option}' needs a number, not '{value}'"))
}

fn parse_float(value: &str, option: &str) -> Result<f64, String> {
    match value.parse::<f64>() {
        Ok(number) if number.is_finite() && number >= 0.0 => Ok(number),
        _ => Err(format!("'{option}' needs a number, not '{value}'")),
    }
}

fn parse_animation(value: &str, option: &str) -> Result<Animation, String> {
    Animation::parse(value).ok_or_else(|| {
        format!(
            "'{option}' needs a known animation, not '{value}' ({})",
            Animation::names().join(", ")
        )
    })
}

fn parse_easing(value: &str, option: &str) -> Result<Easing, String> {
    Easing::parse(value).ok_or_else(|| {
        format!(
            "'{option}' needs a known easing, not '{value}' ({})",
            Easing::names().join(", ")
        )
    })
}

fn parse_fit(value: &str, option: &str) -> Result<Fit, String> {
    Fit::parse(value).ok_or_else(|| {
        format!(
            "'{option}' needs a known fit, not '{value}' ({})",
            Fit::names().join(", ")
        )
    })
}

fn parse_ken_burns(value: &str, option: &str) -> Result<KenBurns, String> {
    KenBurns::parse(value).ok_or_else(|| {
        format!(
            "'{option}' needs a known Ken Burns mode, not '{value}' ({})",
            KenBurns::names().join(", ")
        )
    })
}

fn parse_overlay(value: &str, option: &str) -> Result<Overlay, String> {
    Overlay::parse(value).ok_or_else(|| {
        format!(
            "'{option}' needs a known overlay, not '{value}' ({})",
            Overlay::names().join(", ")
        )
    })
}

fn parse_colour(value: &str, option: &str) -> Result<Colour, String> {
    Colour::parse(value)
        .ok_or_else(|| format!("'{option}' needs a colour such as #ffd166 or gold, not '{value}'"))
}

fn parse_position(value: &str, option: &str) -> Result<CaptionPosition, String> {
    CaptionPosition::parse(value).ok_or_else(|| {
        format!(
            "'{option}' needs a corner, not '{value}' ({})",
            CaptionPosition::names().join(", ")
        )
    })
}

fn usage_error(message: &str) -> ExitCode {
    eprintln!("skyla: {message}; try --help");

    ExitCode::from(2)
}

/// Write to stdout without dying when the reader has gone away: `skyla
/// --print-config | head` is a normal way to read a configuration.
fn print_text(text: &str) {
    use std::io::Write;

    let mut stdout = std::io::stdout().lock();

    let _ = write!(stdout, "{text}");
    let _ = stdout.flush();
}

fn print_line(text: &str) {
    print_text(&format!("{text}\n"));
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
        assert_eq!(settings.animations, vec![Animation::Crossfade]);
        assert_eq!(settings.animation_ms, 1200);
        assert_eq!(settings.easing, Easing::Smooth);
        assert_eq!(settings.fit, Fit::Cover);
        assert!(settings.shuffle);
        assert_eq!(settings.ken_burns, KenBurns::None);
        assert_eq!(settings.overlay, Overlay::None);
        assert!(settings.video);
        assert!(settings.mute_video);
        assert!(settings.preload);
        assert_eq!(settings.paths, vec![settings::default_pictures_directory()]);
    }

    #[test]
    fn every_flag_is_an_override() {
        let options = parse(&[
            "--path",
            "/a",
            "--path=/b",
            "--wallpaper",
            "eDP-1=/c.png",
            "--wallpaper=HDMI-A-1=/d.png",
            "--current",
            "/c.png",
            "--interval",
            "30",
            "--no-shuffle",
            "--animation",
            "Zoom",
            "--animation",
            "circle",
            "--animation-duration",
            "500",
            "--easing",
            "ease-in",
            "--fit",
            "fill",
            "--ken-burns-mode",
            "drift",
            "--ken-burns-period",
            "120",
            "--no-video",
            "--unmute-video",
            "--overlay",
            "trace",
            "--overlay-colour",
            "#ffd166",
            "--overlay-width",
            "5.5",
            "--caption",
            "--caption-position",
            "top-right",
            "--caption-size",
            "22",
            "--fps",
            "90",
            "--no-preload",
            "--disable",
        ]);
        let settings = options.read(&mut None, None).expect("the flags");

        assert_eq!(
            settings.paths,
            vec![PathBuf::from("/a"), PathBuf::from("/b")]
        );
        assert_eq!(
            settings.wallpapers,
            vec![
                MonitorWallpaper {
                    monitor: "eDP-1".to_owned(),
                    paths: Vec::new(),
                    current: Some(PathBuf::from("/c.png")),
                },
                MonitorWallpaper {
                    monitor: "HDMI-A-1".to_owned(),
                    paths: Vec::new(),
                    current: Some(PathBuf::from("/d.png")),
                },
            ]
        );
        assert_eq!(settings.current, Some(PathBuf::from("/c.png")));
        assert_eq!(settings.interval_seconds, 30);
        assert!(!settings.shuffle);
        assert_eq!(
            settings.animations,
            vec![Animation::Zoom, Animation::Circle]
        );
        assert_eq!(settings.animation_ms, 500);
        assert_eq!(settings.easing, Easing::EaseIn);
        assert_eq!(settings.fit, Fit::Fill);
        assert_eq!(settings.ken_burns, KenBurns::Drift);
        assert_eq!(settings.ken_burns_period, 120);
        assert!(!settings.video);
        assert!(!settings.mute_video);
        assert_eq!(settings.overlay, Overlay::Trace);
        assert_eq!(settings.overlay_colour.hex(), "#ffd166");
        assert_eq!(settings.overlay_width, 5.5);
        assert!(settings.caption);
        assert_eq!(settings.caption_position, CaptionPosition::TopRight);
        assert_eq!(settings.caption_size, 22.0);
        assert_eq!(settings.fps, 90);
        assert!(!settings.preload);
        assert!(!settings.enabled);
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
    fn a_wallpaper_flag_replaces_the_entry_for_the_same_output() {
        let mut settings = Settings {
            wallpapers: vec![MonitorWallpaper {
                monitor: "eDP-1".to_owned(),
                paths: Vec::new(),
                current: Some(PathBuf::from("/file.png")),
            }],
            ..Settings::default()
        };

        parse(&[
            "--wallpaper",
            "edp-1=/flag.png",
            "--wallpaper",
            "DP-2=/other.png",
        ])
        .overrides
        .apply(&mut settings);

        // The flag wins over the file for the output it names, and a second
        // output is added beside it rather than replacing it.
        assert_eq!(settings.wallpapers.len(), 2);
        assert_eq!(settings.wallpapers[0].monitor, "edp-1");
        assert_eq!(
            settings.wallpapers[0].current,
            Some(PathBuf::from("/flag.png"))
        );
        assert_eq!(settings.wallpapers[1].monitor, "DP-2");
        assert_eq!(
            settings.wallpapers[1].current,
            Some(PathBuf::from("/other.png"))
        );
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
        // `--wallpaper` is CONNECTOR=PATH; a bare connector names no picture.
        assert!(
            Options::parse(["--wallpaper".to_owned(), "eDP-1".to_owned()].into_iter())
                .expect_err("no picture for the output")
                .contains("--wallpaper")
        );
        assert!(
            Options::parse(["--wallpaper".to_owned(), "eDP-1=".to_owned()].into_iter())
                .expect_err("an empty picture")
                .contains("--wallpaper")
        );
    }
}
