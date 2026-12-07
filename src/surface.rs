// Skýla -- a standalone wallpaper engine for GTK4 Wayland desktops
//
// SPDX-License-Identifier: MIT
// Copyright © Josep Bigorra <jjbigorra@gmail.com>

//! The surfaces Skýla owns: one layer-shell window per output.
//!
//! One `SkylaWallpaperView` per output, and a rotation timer driven by the
//! collection/playlist modules.  Skýla is the only owner of the background; it
//! has no shell host.
//!
//! Two rules shape this module.
//!
//! *A save is not a restart.*  [`present`] compares what it is asked for with
//! what is already on screen: the same outputs and the same picture keep their
//! windows, their movies and their decoders, and only the settings that belong
//! to the view are re-applied.  A settings save therefore no longer flickers or
//! restarts a video that did not change.
//!
//! *A decode is the expensive part.*  [`crate::cache`] holds the last few
//! decoded pictures, and after a change (once the transition is over) the next
//! rotation's picture is decoded ahead of time, so a rotation paints a texture
//! it already has instead of making the main loop wait for a 4K JPEG.  The same
//! argument, one size down, is why this module also warms the picker's
//! thumbnails ([`crate::thumbs`]): the wallpaper daemon is the one process that
//! is running while nobody is asking for anything, so it is the one that can
//! spend a few milliseconds on the pictures `skyla pick` would draw -- a screen's
//! worth in the seconds after it starts, the rest of the collection a thumbnail
//! at a time -- and a picker that opens reads files instead of decoding
//! photographs.
//!
//! The surface set follows the outputs the way C's `sync_surfaces` does.  The
//! outputs are signed as `CONNECTOR:WxH;` in model order; a hotplug or a
//! resolution change rebuilds every surface once an idle has let the monitor
//! model settle, and an unchanged signature leaves a running movie alone.
//! Rebuilding cleans each surface's media first (`view.clear()` and a paused
//! `MediaStream`), so a removed output cannot leave a decoder running behind a
//! destroyed window.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use gdk_pixbuf::prelude::*;
use gtk::glib;
use gtk::prelude::*;
use gtk4 as gtk;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use crate::Settings;
use crate::cache::{Media, TextureCache};
use crate::collection::collect;
use crate::layer_shell_available;
use crate::overlay::caption_for;
use crate::picker;
use crate::rotation::Playlist;
use crate::thumbs;
use crate::wallpaper::{Animation, Kind, kind_for_path};
use crate::wallpaper_view::SkylaWallpaperView;

thread_local! {
    /// The windows and views this module presented last.  A repaint (a chosen
    /// picture, a settings save, a hotplug) replaces them instead of stacking a
    /// second background on the same outputs.
    static LIVE: RefCell<Vec<LiveSurface>> = const { RefCell::new(Vec::new()) };
    static ROTATION: RefCell<Option<glib::SourceId>> = const { RefCell::new(None) };
    /// The monitor model watched while a background is up.
    static MONITORS: RefCell<Option<(gtk::gio::ListModel, glib::SignalHandlerId)>> =
        const { RefCell::new(None) };
    /// One idle per burst of monitor changes.
    static SYNC: RefCell<Option<glib::SourceId>> = const { RefCell::new(None) };
    /// What a rebuild needs after `present` has returned.
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
    /// The decoded pictures, shared by every surface on every output.
    static CACHE: RefCell<TextureCache> = const { RefCell::new(TextureCache::new()) };
    /// The decode of the next picture, waiting until the transition is over.
    static PRELOAD: RefCell<Option<glib::SourceId>> = const { RefCell::new(None) };
    /// The sweep that keeps the picker's thumbnails warm.
    static THUMBS: RefCell<Option<glib::SourceId>> = const { RefCell::new(None) };
}

struct Surface {
    view: SkylaWallpaperView,
    generation: Rc<Cell<u64>>,
    /// The stream currently painting this surface, if the item is a video.
    /// Held so a rebuild can pause it instead of leaving it to the GC.
    media: RefCell<Option<gtk::MediaStream>>,
    /// The picture this surface is showing, so a reconfigure knows whether it
    /// has to load anything at all.
    loaded: RefCell<Option<PathBuf>>,
}

struct LiveSurface {
    window: gtk::ApplicationWindow,
    surface: Surface,
}

struct Session {
    application: gtk::Application,
    settings: Settings,
    playlist: Rc<RefCell<Playlist>>,
    /// The item a new output must show; rotation keeps it current.
    selected: PathBuf,
    outputs: String,
    /// How many pictures this run has changed: which animation of the list the
    /// next change uses.
    step: usize,
}

/// One output as the signature sees it.  Separated from `GdkMonitor` so the
/// signature and its rebuild rule can be tested without a display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    pub connector: Option<String>,
    pub width: i32,
    pub height: i32,
}

/// C's `monitor_signature`: `CONNECTOR:WxH;` for each output, in model order.
/// A missing connector is `?`, exactly as the C engine writes it.
pub fn signature(outputs: &[Output]) -> String {
    let mut signature = String::new();

    for output in outputs {
        signature.push_str(output.connector.as_deref().unwrap_or("?"));
        signature.push_str(&format!(":{}x{};", output.width, output.height));
    }

    signature
}

/// True when the surfaces no longer match the outputs.  C's `sync_surfaces`
/// rebuilds all of them rather than diffing, so `None` (nothing built yet), a
/// changed signature or a stale surface count all mean the same thing.
pub fn needs_rebuild(previous: Option<&str>, outputs: &[Output], surfaces: usize) -> bool {
    let current = signature(outputs);

    previous != Some(current.as_str()) || surfaces != outputs.len()
}

/// Destroy the backgrounds, the rotation timer and the monitor watch presented
/// last.
pub fn clear() {
    stop_rotation();
    stop_preload();
    stop_thumbnails();

    MONITORS.with(|slot| {
        if let Some((model, handler)) = slot.borrow_mut().take() {
            model.disconnect(handler);
        }
    });
    SYNC.with(|slot| {
        if let Some(source) = slot.borrow_mut().take() {
            crate::remove_source(source);
        }
    });
    SESSION.with(|slot| *slot.borrow_mut() = None);
    destroy_live();
}

/// The picture the live surfaces are showing, including one rotation chose.
/// A caller that wants to step the collection starts from here rather than
/// from the last value a settings reload happened to write.
pub fn selected() -> Option<PathBuf> {
    SESSION.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|session| session.selected.clone())
    })
}

/// Draw the wallpaper these settings describe.
///
/// When the outputs and the picture on screen are already the ones asked for,
/// this updates the live surfaces instead of rebuilding them: no new windows,
/// no restarted movie, no flash of black between two frames of the same
/// wallpaper.
pub fn present(application: &gtk::Application, settings: &Settings) {
    stop_rotation();

    if !settings.enabled {
        clear();

        return;
    }

    let items = collect(&settings.paths, settings.current.as_deref(), settings.video);

    if items.is_empty() {
        eprintln!(
            "skyla: wallpaper is enabled but no supported files were found in {:?}",
            settings.paths
        );
        clear();

        return;
    }

    // What `skyla pick` would draw, in the collection's own order: a thumbnail
    // is a picture a tile shows, and no collection warms more tiles than the
    // picker has.
    let pickable: Vec<PathBuf> = items
        .iter()
        .filter(|item| item.kind != Kind::Video)
        .map(|item| item.path.clone())
        .take(picker::MAX_TILES)
        .collect();
    let mut playlist = Playlist::new(items, settings.video, seed());

    playlist.resolve(settings.current.as_deref());

    let Some(first) = playlist.selected().map(Path::to_owned) else {
        return;
    };
    let outputs = current_outputs();
    let described: Vec<Output> = outputs.iter().map(|(_, output)| output.clone()).collect();
    let signed = signature(&described);

    if !reconfigure(settings, &first, &signed, described.len()) {
        destroy_live();
        MONITORS.with(|slot| {
            if let Some((model, handler)) = slot.borrow_mut().take() {
                model.disconnect(handler);
            }
        });

        let live = build_live(application, settings, &first, &outputs);

        LIVE.with(|slot| *slot.borrow_mut() = live);
    }

    let step = SESSION.with(|slot| slot.borrow().as_ref().map_or(0, |session| session.step));
    let playlist = Rc::new(RefCell::new(playlist));

    SESSION.with(|slot| {
        *slot.borrow_mut() = Some(Session {
            application: application.clone(),
            settings: settings.clone(),
            playlist: Rc::clone(&playlist),
            selected: first.clone(),
            outputs: signed,
            step,
        });
    });

    watch_monitors();

    if settings.interval_seconds > 0
        && SESSION.with(|slot| {
            slot.borrow().as_ref().is_some_and(|session| {
                session
                    .playlist
                    .borrow()
                    .should_rotate(true, settings.interval_seconds)
            })
        })
    {
        start_rotation(settings);
    }

    schedule_preload(&playlist, settings);
    schedule_thumbnails(pickable, thumbnail_scale(&outputs));
}

/// Update the surfaces that are already up.  Returns false when there is
/// nothing that can be reused, and the caller has to build the set again.
fn reconfigure(settings: &Settings, path: &Path, signed: &str, outputs: usize) -> bool {
    let Some((previous, shown, step)) = SESSION.with(|slot| {
        slot.borrow().as_ref().map(|session| {
            (
                session.outputs.clone(),
                session.selected.clone(),
                session.step,
            )
        })
    }) else {
        return false;
    };
    let surfaces = LIVE.with(|slot| slot.borrow().len());

    if previous != signed || surfaces == 0 || surfaces != outputs {
        return false;
    }

    let changed = shown != path;
    let step = if changed { step.wrapping_add(1) } else { step };
    let animation = settings.animation_for(step);

    LIVE.with(|slot| {
        for live in slot.borrow().iter() {
            live.surface.view.configure(settings);

            if changed {
                load_into_surface(&live.surface, path, settings, animation);
            }
        }
    });

    // The session's own bookkeeping is finished by `present`, which owns the
    // playlist it is about to replace; this only carries the step forward.
    SESSION.with(|slot| {
        if let Some(session) = slot.borrow_mut().as_mut() {
            session.step = step;
        }
    });

    true
}

fn current_outputs() -> Vec<(gtk::gdk::Monitor, Output)> {
    let Some(display) = gtk::gdk::Display::default() else {
        return Vec::new();
    };
    let model = display.monitors();
    let mut outputs = Vec::new();

    for index in 0..model.n_items() {
        if let Some(monitor) = model.item(index).and_downcast::<gtk::gdk::Monitor>() {
            let output = output_of(&monitor);

            outputs.push((monitor, output));
        }
    }

    outputs
}

fn output_of(monitor: &gtk::gdk::Monitor) -> Output {
    let geometry = monitor.geometry();

    Output {
        connector: monitor
            .connector()
            .map(|connector| connector.to_string())
            .filter(|connector| !connector.is_empty()),
        width: geometry.width(),
        height: geometry.height(),
    }
}

/// Build one surface per output, or a single monitor-less one on a display
/// that reports none, and give each the current picture.
fn build_live(
    application: &gtk::Application,
    settings: &Settings,
    path: &Path,
    outputs: &[(gtk::gdk::Monitor, Output)],
) -> Vec<LiveSurface> {
    let mut live = Vec::new();
    let animation = settings.animation_for(0);

    if outputs.is_empty() {
        let (window, surface) = create_surface(application, settings, None);

        load_into_surface(&surface, path, settings, animation);
        window.present();
        live.push(LiveSurface { window, surface });

        return live;
    }

    for (monitor, _) in outputs {
        let (window, surface) = create_surface(application, settings, Some(monitor));

        load_into_surface(&surface, path, settings, animation);
        window.present();
        live.push(LiveSurface { window, surface });
    }

    live
}

/// Follow the monitor model while a background is up.  An idle is the same
/// shape the bars and the locker use: rebuilding while the model is still
/// emitting makes a surface ask it for a monitor that is going away.
fn watch_monitors() {
    if MONITORS.with(|slot| slot.borrow().is_some()) {
        return;
    }

    let Some(display) = gtk::gdk::Display::default() else {
        return;
    };
    let model = display.monitors();
    let handler = model.connect_items_changed(|_, _, _, _| schedule_sync());

    MONITORS.with(|slot| *slot.borrow_mut() = Some((model, handler)));
}

fn schedule_sync() {
    if SYNC.with(|slot| slot.borrow().is_some()) {
        return;
    }

    let source = glib::idle_add_local_once(|| {
        SYNC.with(|slot| *slot.borrow_mut() = None);
        sync_surfaces();
    });

    SYNC.with(|slot| *slot.borrow_mut() = Some(source));
}

/// Bring the surfaces in line with the outputs.  C does not diff: a signature
/// change rebuilds the whole set, and each new surface gets the current item
/// while the old ones (and their decoders) are cleaned up first.
fn sync_surfaces() {
    let Some((application, settings, selected, previous)) = SESSION.with(|slot| {
        slot.borrow().as_ref().map(|session| {
            (
                session.application.clone(),
                session.settings.clone(),
                session.selected.clone(),
                session.outputs.clone(),
            )
        })
    }) else {
        return;
    };

    let outputs = current_outputs();
    let described: Vec<Output> = outputs.iter().map(|(_, output)| output.clone()).collect();
    let surfaces = LIVE.with(|slot| slot.borrow().len());

    if !needs_rebuild(Some(&previous), &described, surfaces) {
        return;
    }

    destroy_live();

    let live = build_live(&application, &settings, &selected, &outputs);

    LIVE.with(|slot| *slot.borrow_mut() = live);
    SESSION.with(|slot| {
        if let Some(session) = slot.borrow_mut().as_mut() {
            session.outputs = signature(&described);
        }
    });
}

fn stop_rotation() {
    ROTATION.with(|slot| {
        if let Some(timer) = slot.borrow_mut().take() {
            crate::remove_source(timer);
        }
    });
}

fn stop_preload() {
    PRELOAD.with(|slot| {
        if let Some(source) = slot.borrow_mut().take() {
            crate::remove_source(source);
        }
    });
}

fn start_rotation(settings: &Settings) {
    let Some(playlist) = SESSION.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|session| session.playlist.clone())
    }) else {
        return;
    };
    let interval = settings.interval_seconds;
    let shuffle = settings.shuffle;
    let timer = glib::timeout_add_seconds_local(interval, move || {
        let next = playlist.borrow_mut().advance(shuffle).map(Path::to_owned);

        if let Some(path) = next {
            // The session is the source of truth for what is on screen and for
            // which animation comes next, so a reload mid-run cannot make the
            // rotation draw with settings that were never presented.
            let Some((settings, animation)) = SESSION.with(|slot| {
                let mut slot = slot.borrow_mut();
                let session = slot.as_mut()?;

                session.step = session.step.wrapping_add(1);
                session.selected = path.clone();
                // The engine's own rotation is a choice like any other, so it
                // is recorded where `skyla next` reads it: a rotation and a key
                // that both moved leave the collection on the same picture.
                let _ = crate::control::record(&path);

                Some((
                    session.settings.clone(),
                    session.settings.animation_for(session.step),
                ))
            }) else {
                return glib::ControlFlow::Continue;
            };

            LIVE.with(|slot| {
                for live in slot.borrow().iter() {
                    load_into_surface(&live.surface, &path, &settings, animation);
                }
            });

            schedule_preload(&playlist, &settings);
        }

        glib::ControlFlow::Continue
    });

    ROTATION.with(|slot| *slot.borrow_mut() = Some(timer));
}

/// Decode the picture a rotation is about to show, once the transition that is
/// running has finished: a wallpaper that is already on screen can afford to
/// spend a few milliseconds on the next one, and then the rotation itself is
/// only a texture upload.
fn schedule_preload(playlist: &Rc<RefCell<Playlist>>, settings: &Settings) {
    stop_preload();

    if !settings.preload {
        return;
    }

    let Some(next) = playlist.borrow().peek_next(settings.shuffle) else {
        return;
    };

    // A movie is not decoded by gdk-pixbuf, and starting a decoder early would
    // paint a second stream on a surface that is still showing the old one.
    if kind_for_path(&next) == Kind::Video {
        return;
    }

    let delay = Duration::from_millis(u64::from(settings.animation_ms) + 750);
    let source = glib::timeout_add_local_once(delay, move || {
        PRELOAD.with(|slot| *slot.borrow_mut() = None);

        if CACHE.with(|cache| cache.borrow().holds(&next)) {
            return;
        }

        CACHE.with(|cache| cache.borrow_mut().warm(&next));
    });

    PRELOAD.with(|slot| *slot.borrow_mut() = Some(source));
}

/// How many thumbnails are warmed back to back: enough to fill the rows a
/// picker shows before it scrolls, at six columns a row and a card four rows
/// tall.  These are the tiles a person sees the moment the picker opens, so
/// they are the ones that have to be ready within a few seconds of a session
/// starting.
const THUMBNAIL_BURST: usize = 24;

/// How long the daemon waits between the thumbnails of that first screenful.
/// Long enough for a frame to be painted between two decodes, short enough that
/// the whole burst takes about four seconds.
const THUMBNAIL_STRIDE: Duration = Duration::from_millis(150);

/// How long it waits between the thumbnails after that.
///
/// A decode happens on the main thread, so it is a frame that waits for it: the
/// long tail of a big collection is warmed slowly on purpose.  Three quarters
/// of a second apart is a few percent of one core, and takes five minutes for
/// four hundred pictures -- five minutes of one session, against a picker that
/// opens immediately for the rest of it.
const THUMBNAIL_PAUSE: Duration = Duration::from_millis(750);

/// One walk over the collection, storing the thumbnails the cache is missing.
struct ThumbnailSweep {
    pictures: Vec<PathBuf>,
    /// The size the picker will ask for, in device pixels.
    width: i32,
    height: i32,
    /// How many thumbnails this sweep has stored.
    stored: Cell<usize>,
    /// Where the next scan for a missing thumbnail starts.
    next: Cell<usize>,
}

impl ThumbnailSweep {
    /// Store the next thumbnail the cache does not have, and say whether there
    /// is any of the collection left to look at.
    ///
    /// A picture already stored costs a lookup, not a decode, and the scan
    /// resumes where the last one stopped: a warm collection is walked past in
    /// one turn and the sweep ends there.
    fn warm_next(&self) -> bool {
        let start = self.next.get();
        let missing = self
            .pictures
            .iter()
            .enumerate()
            .skip(start)
            .find(|(_, picture)| !thumbs::holds(picture, self.width, self.height));
        let Some((index, picture)) = missing else {
            return false;
        };

        thumbs::warm(picture, self.width, self.height);
        self.next.set(index + 1);
        self.stored.set(self.stored.get() + 1);

        true
    }

    /// How long to wait before the next one.
    fn pause(&self) -> Duration {
        if self.stored.get() < THUMBNAIL_BURST {
            THUMBNAIL_STRIDE
        } else {
            THUMBNAIL_PAUSE
        }
    }
}

/// The scale the picker will draw its tiles at.
///
/// It sizes itself for the first output the display reports, so that is the
/// scale this warms: a thumbnail stored for a 2x screen is not a picture a 1x
/// picker has ever asked for, and warming the wrong one is work nobody uses.
fn thumbnail_scale(outputs: &[(gtk::gdk::Monitor, Output)]) -> i32 {
    outputs
        .first()
        .map_or(1, |(monitor, _)| monitor.scale_factor())
}

/// Turn the collection into picker thumbnails a few at a time, while the
/// wallpaper has nothing else to do.
///
/// This is the "active" half of the picker's cache: a session starts the
/// daemon, the daemon spends a handful of milliseconds every so often on the
/// pictures a picker would show, and by the time a key opens the picker there is
/// nothing left to decode.
fn schedule_thumbnails(pictures: Vec<PathBuf>, scale: i32) {
    stop_thumbnails();

    if pictures.is_empty() {
        return;
    }

    let (width, height) = picker::thumbnail_size(scale);

    arm_thumbnails(&Rc::new(ThumbnailSweep {
        pictures,
        width,
        height,
        stored: Cell::new(0),
        next: Cell::new(0),
    }));
}

/// Wait a turn, warm one thumbnail, and come back for the next.
///
/// One source per thumbnail rather than a timer that ticks forever: a sweep
/// with nothing left to do leaves no timer behind on a desktop that is only
/// watching a wallpaper.
fn arm_thumbnails(sweep: &Rc<ThumbnailSweep>) {
    let sweep = Rc::clone(sweep);
    let pause = sweep.pause();
    let source = glib::timeout_add_local(pause, move || {
        if sweep.warm_next() {
            arm_thumbnails(&sweep);
        } else {
            THUMBS.with(|slot| *slot.borrow_mut() = None);
        }

        glib::ControlFlow::Break
    });

    THUMBS.with(|slot| *slot.borrow_mut() = Some(source));
}

fn stop_thumbnails() {
    THUMBS.with(|slot| {
        if let Some(source) = slot.borrow_mut().take() {
            crate::remove_source(source);
        }
    });
}

/// Destroy every background, cleaning up its media first.  A video stream is
/// paused explicitly before its window goes away; dropping the view alone
/// would leave the decoder to the collector.
fn destroy_live() {
    LIVE.with(|slot| {
        for live in slot.borrow_mut().drain(..) {
            cleanup(&live.surface);
            live.window.set_child(None::<&gtk::Widget>);
            live.window.destroy();
        }
    });
}

fn cleanup(surface: &Surface) {
    // An animated wallpaper's frame timer holds a view clone and keeps
    // rescheduling until its generation moves.  Bump it before the view is
    // cleared, or a hotplug or repaint leaves a chain drawing forever against
    // a destroyed view.
    surface
        .generation
        .set(surface.generation.get().wrapping_add(1));

    if let Some(stream) = surface.media.borrow_mut().take() {
        stream.pause();
    }

    surface.loaded.borrow_mut().take();
    surface.view.clear();
}

fn create_surface(
    application: &gtk::Application,
    settings: &Settings,
    monitor: Option<&gtk::gdk::Monitor>,
) -> (gtk::ApplicationWindow, Surface) {
    let view = SkylaWallpaperView::new();

    view.configure(settings);
    view.set_can_target(false);

    let window = gtk::ApplicationWindow::builder()
        .application(application)
        .title("skyla wallpaper")
        .build();

    window.add_css_class("skyla-wallpaper-window");
    window.set_can_target(false);
    window.set_decorated(false);
    window.set_resizable(false);
    window.set_child(Some(&view));

    if layer_shell_available() {
        window.init_layer_shell();
        window.set_layer(Layer::Background);
        window.set_namespace(Some("skyla-wallpaper"));
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Bottom, true);
        window.set_anchor(Edge::Left, true);
        window.set_anchor(Edge::Right, true);
        window.set_exclusive_zone(-1);
        window.set_keyboard_mode(KeyboardMode::None);

        if let Some(monitor) = monitor {
            window.set_monitor(Some(monitor));
        }

        // A GTK window does not take its size from the compositor's configure:
        // a layer client asks for one.  An anchored surface without a size is
        // only as large as its content -- which is how a desktop ended up with
        // the picture drawn in one corner of the screen.
        let (width, height) = surface_size(monitor);
        window.set_default_size(width, height);
    } else {
        // Broadway and X11 have no layer shell.  Keep the same widget tree in
        // a normal window so the backend can still be developed and smoke
        // tested; it is not meant to replace a desktop background there.
        window.set_default_size(960, 540);
    }

    // A wallpaper is scenery, not a control.  A background layer surface takes
    // otherwise-unclaimed pointer input by default, which would swallow the
    // right click meant for the separate desktop surface above/below it.  An
    // empty input region is the Wayland way to say "clicks pass through".
    let pass_through = |window: &gtk::ApplicationWindow| {
        if let Some(surface) = window.surface() {
            surface.set_input_region(Some(&gtk::cairo::Region::create()));
        }
    };

    window.connect_realize(pass_through);
    // GTK sets the surface's input region from the widget tree when it maps;
    // clearing it here, after that commit, makes the scenery transparent to
    // pointer input instead of only on the first frame.
    window.connect_map(pass_through);

    (
        window,
        Surface {
            view,
            generation: Rc::new(Cell::new(0)),
            media: RefCell::new(None),
            loaded: RefCell::new(None),
        },
    )
}

/// The size a background surface asks for: its output's whole geometry.
///
/// A background is anchored on all four edges, so the compositor would clip it
/// to the output -- but it will not *enlarge* a GTK window that never asked for
/// a size, which is a wallpaper painted in one corner.  A monitor that reports
/// nothing usable keeps the fallback, so a headless backend still runs.
pub fn surface_size(monitor: Option<&gtk::gdk::Monitor>) -> (i32, i32) {
    let fallback = gtk::gdk::Display::default()
        .and_then(|display| display.monitors().item(0))
        .and_downcast::<gtk::gdk::Monitor>();
    let Some(monitor) = monitor.or(fallback.as_ref()) else {
        return (960, 540);
    };
    let geometry = monitor.geometry();

    (geometry.width().max(1), geometry.height().max(1))
}

/// Give one surface a picture: a video stream, a still texture or the first
/// frame of an animation.
fn load_into_surface(surface: &Surface, path: &Path, settings: &Settings, animation: Animation) {
    let generation = surface.generation.get().wrapping_add(1);

    surface.generation.set(generation);
    surface.loaded.borrow_mut().replace(path.to_owned());

    // Whatever this surface showed before is replaced now; pause it before
    // the new picture or stream takes over.
    if let Some(stream) = surface.media.borrow_mut().take() {
        stream.pause();
    }

    let caption = caption_for(path);

    if kind_for_path(path) == Kind::Video {
        if !settings.video {
            surface.view.clear();
            return;
        }

        let stream = gtk::MediaFile::for_filename(path);
        stream.set_loop(true);
        stream.set_muted(settings.mute_video);
        stream.play();
        surface.view.set_paintable(
            stream.upcast_ref(),
            animation,
            settings.animation_ms,
            Some(caption),
        );
        surface.media.borrow_mut().replace(stream.upcast());

        return;
    }

    match CACHE.with(|cache| cache.borrow_mut().load(path)) {
        Ok(Media::Still(texture)) => surface.view.set_paintable(
            texture.upcast_ref(),
            animation,
            settings.animation_ms,
            Some(caption),
        ),
        Ok(Media::Animated(animation_object)) => {
            let iter = animation_object.iter(None);
            let delay = frame_delay(iter.delay_time());
            let pixbuf = iter.pixbuf();
            let texture = gtk::gdk::Texture::for_pixbuf(&pixbuf);

            surface.view.set_paintable(
                texture.upcast_ref(),
                animation,
                settings.animation_ms,
                Some(caption),
            );

            schedule_frame(
                iter,
                surface.view.clone(),
                surface.generation.clone(),
                generation,
                delay,
            );
        }
        Err(message) => {
            eprintln!("skyla: {message}");
            surface.view.clear();
        }
    }
}

fn schedule_frame(
    iter: gdk_pixbuf::PixbufAnimationIter,
    view: SkylaWallpaperView,
    generation: Rc<Cell<u64>>,
    current_generation: u64,
    delay: Duration,
) {
    glib::timeout_add_local(delay, move || {
        if generation.get() != current_generation {
            return glib::ControlFlow::Break;
        }

        iter.advance(SystemTime::now());

        let pixbuf = iter.pixbuf();
        let texture = gtk::gdk::Texture::for_pixbuf(&pixbuf);
        view.set_frame(texture.upcast_ref());

        schedule_frame(
            iter.clone(),
            view.clone(),
            generation.clone(),
            current_generation,
            frame_delay(iter.delay_time()),
        );

        glib::ControlFlow::Break
    });
}

/// A GIF's zero delay is not "as fast as the CPU can decode": the C engine has
/// read it as 100 ms for years, and the Rust surface keeps that behaviour.
pub fn frame_delay(delay: Option<Duration>) -> Duration {
    match delay {
        Some(delay) if delay >= Duration::from_millis(20) => delay,
        _ => Duration::from_millis(100),
    }
}

fn seed() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};

    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0x9e37_79b9_7f4a_7c15)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(connector: &str, width: i32, height: i32) -> Output {
        Output {
            connector: Some(connector.to_owned()),
            width,
            height,
        }
    }

    #[test]
    fn the_signature_names_every_output_and_its_size() {
        let outputs = [output("HDMI-A-1", 2560, 1440), output("eDP-1", 1920, 1080)];

        assert_eq!(signature(&outputs), "HDMI-A-1:2560x1440;eDP-1:1920x1080;");
        assert_eq!(signature(&[]), "");
    }

    #[test]
    fn a_missing_connector_is_a_question_mark() {
        let outputs = [Output {
            connector: None,
            width: 800,
            height: 600,
        }];

        assert_eq!(signature(&outputs), "?:800x600;");
    }

    #[test]
    fn an_unchanged_output_set_keeps_its_surfaces() {
        let outputs = [output("eDP-1", 1920, 1080)];
        let signed = signature(&outputs);

        assert!(!needs_rebuild(Some(&signed), &outputs, 1));
        // A hotplug, a resolution change and a missing surface all rebuild.
        assert!(needs_rebuild(None, &outputs, 1));
        assert!(needs_rebuild(Some(&signed), &outputs, 0));
        assert!(needs_rebuild(
            Some(&signed),
            &[output("eDP-1", 1920, 1200)],
            1
        ));
        assert!(needs_rebuild(
            Some(&signed),
            &[output("eDP-1", 1920, 1080), output("HDMI-A-1", 2560, 1440)],
            1
        ));
    }

    #[test]
    fn a_frame_delay_is_at_least_a_fifth_of_a_second() {
        assert_eq!(frame_delay(None), Duration::from_millis(100));
        assert_eq!(
            frame_delay(Some(Duration::from_millis(0))),
            Duration::from_millis(100)
        );
        assert_eq!(
            frame_delay(Some(Duration::from_millis(40))),
            Duration::from_millis(40)
        );
    }
}
