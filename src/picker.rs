// Skýla -- a standalone wallpaper engine for GTK4 Wayland desktops
//
// SPDX-License-Identifier: MIT
// Copyright © Josep Bigorra <jjbigorra@gmail.com>

//! The picker: the collection on screen, a click to choose.
//!
//! Everything else in Skýla is scenery.  This is the one window it puts in
//! front of a person: the collection as a grid of thumbnails, floating in the
//! middle of the output over a slightly transparent card, and the picture that
//! is already on screen marked out of the grid.  Choosing one is the same act
//! `skyla set PATH` is - [`crate::control::record`] writes the state file the
//! running daemon watches - so the picker holds no state of its own and needs
//! no daemon to be running: it records the choice and exits, and a wallpaper
//! that starts later honours it.
//!
//! Three rules shape the window.
//!
//! *It floats, and the compositor is not asked where.*  On a layer-shell
//! desktop the picker is an `Overlay` surface anchored to nothing, which is
//! the protocol's spelling of "centred on the output": no tiling layout can
//! take it, no window rules have to know it exists.  A display without layer
//! shell still gets a plain undecorated window at the same size.
//!
//! *It is a dialog, so it has the keyboard while it is up.*  Escape closes it,
//! the arrows walk the grid, Enter chooses what is focused - none of which
//! works on a layer surface that never asked for the keyboard.
//!
//! *A big collection still opens at once.*  Tiles are built a batch per main
//! loop turn: the window is on screen before the first thumbnail is decoded,
//! and a folder of four hundred photographs fills in as you look at it instead
//! of freezing the moment it opens.  The thumbnails themselves are kept on disk
//! by [`crate::thumbs`], and the daemon warms them while nothing else is
//! happening, so the second opening of the picker reads four hundred small PNGs
//! instead of decoding four hundred photographs again.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;
use gtk4 as gtk;
use gtk4_layer_shell::{KeyboardMode, Layer, LayerShell};

use crate::Settings;
use crate::collection::collect;
use crate::control;
use crate::layer_shell_available;
use crate::wallpaper::{Kind, kind_for_path};

/// The word that opens the picker.
pub const VERB: &str = "pick";

/// The picker's own application, and its own name.
///
/// `GApplication` is single-instance *per id*, so a picker sharing the
/// daemon's id would hand its activation to the running wallpaper instead of
/// opening a window.  A second name also makes a picker that is already open
/// be raised rather than doubled.
const APPLICATION_ID: &str = "org.jointhefreeworld.skyla.Picker";

/// One tile, in logical pixels - the whole tile, its own padding included.
const TILE_WIDTH: i32 = 176;
const TILE_HEIGHT: i32 = 108;
const TILE_PADDING: i32 = 6;
const TILE_SPACING: i32 = 10;

/// A few pixels kept back per column: a theme is free to add a border or a
/// shadow to a tile, and a column that only just fits is a column the grid
/// clips.
const TILE_SLACK: i32 = 4;

/// The card's padding, and the margin around it that the shadow is drawn in.
/// The margin is part of the surface, and the surface is exactly as large as
/// its contents: without it there would be nowhere for the shadow to fall, and
/// a Wayland surface clips at its own edge.
///
/// It has to be at least as deep as the shadow reaches -- the blur plus the
/// offset -- because a clipped shadow does not stop at nothing: it stops at a
/// straight line, and a rounded card with a square translucent band around it
/// is what that looks like.  The `box-shadow` on `.skyla-picker-card` below,
/// an offset of 12 and a blur of 40, is what this margin is sized to hold.
const CARD_PADDING: i32 = 16;
const SHADOW_MARGIN: i32 = 56;

/// The gap between the header and the grid.
const CARD_SPACING: i32 = 10;

/// The smallest and largest a picker is drawn.
const MIN_WIDTH: i32 = 380;
const MAX_WIDTH: i32 = 1220;
const MIN_HEIGHT: i32 = 280;
const MAX_HEIGHT: i32 = 760;
const MIN_COLUMNS: i32 = 2;
const MAX_COLUMNS: i32 = 6;

/// The most pictures one picker shows.  Four hundred thumbnails is already a
/// wall to scroll; a collection larger than that is one to search, and this is
/// not a search box.
pub const MAX_TILES: usize = 400;

/// How many tiles are built per main loop turn, so the window paints between
/// batches instead of waiting for the last thumbnail of the collection.
const BATCH: usize = 8;

/// The highest display scale a tile's thumbnail is decoded at.  Past this a
/// preview would be larger than the screen it is drawn on, and the cache would
/// be holding photographs to draw postage stamps.
const MAX_SCALE: i32 = 4;

/// The picker's own stylesheet.
///
/// Everything here is a refinement of the theme rather than a replacement for
/// it: the card is the theme's background colour, dimmed and rounded, and the
/// tiles are quiet until the pointer or the focus ring arrives.  The window
/// itself paints nothing, which is what leaves the corners and the margin
/// around the card transparent.
const CSS: &str = "
window.skyla-picker-window,
window.skyla-picker-window.background {
  background-color: transparent;
  background-image: none;
  border: none;
  box-shadow: none;
}

.skyla-picker-card {
  background-color: alpha(#0d0f14, 0.93);
  border: 1px solid alpha(#ffffff, 0.07);
  border-radius: 20px;
  /* The blur and the downward offset together stay inside SHADOW_MARGIN, so
     the shadow fades into the wallpaper instead of being cut off square by the
     edge of the surface it is drawn on. */
  box-shadow: 0 12px 40px alpha(#000000, 0.42);
  padding: 16px;
}

.skyla-picker-title {
  color: alpha(#ffffff, 0.90);
  font-size: 14px;
  font-weight: bold;
}

.skyla-picker-hint {
  color: alpha(#ffffff, 0.35);
  font-size: 11px;
}

.skyla-picker-close {
  min-width: 22px;
  min-height: 22px;
  padding: 2px;
  border-radius: 9999px;
  color: alpha(#ffffff, 0.45);
  background-color: transparent;
  background-image: none;
  box-shadow: none;
  border: none;
}

.skyla-picker-close:hover {
  color: alpha(#ffffff, 0.90);
  background-color: alpha(#ffffff, 0.10);
}

.skyla-picker-scroll {
  background-color: transparent;
  background-image: none;
}

.skyla-picker-grid {
  background-color: transparent;
  background-image: none;
}

.skyla-picker-grid flowboxchild {
  padding: 0;
  background-color: transparent;
  background-image: none;
  border: none;
  box-shadow: none;
}

.skyla-picker-tile {
  background-color: alpha(#ffffff, 0.045);
  border: 1px solid alpha(#ffffff, 0.05);
  border-radius: 12px;
  padding: 6px;
  transition: background-color 120ms ease-in-out, border-color 120ms ease-in-out;
}

.skyla-picker-tile:hover {
  background-color: alpha(#ffffff, 0.10);
  border-color: alpha(#ffffff, 0.16);
}

.skyla-picker-grid flowboxchild:focus .skyla-picker-tile {
  border-color: alpha(#ffffff, 0.45);
}

.skyla-picker-tile.skyla-picker-chosen {
  background-color: alpha(#8ecdf5, 0.10);
  border-color: alpha(#8ecdf5, 0.75);
}

.skyla-picker-name {
  color: alpha(#ffffff, 0.50);
  font-size: 11px;
}

.skyla-picker-placeholder {
  color: alpha(#ffffff, 0.55);
}
";

/// The shape a picker takes on an output of `width` by `height`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    /// How many tiles sit in a row at most.
    pub columns: i32,
    /// The surface: the card and the margin its shadow is drawn in.
    pub width: i32,
    /// The tallest the surface may be.  The card is as tall as the collection
    /// needs and scrolls inside itself past this; it never grows to fit.
    pub height: i32,
}

/// The layout for an output of `width` by `height`.
///
/// Two thirds of the output across and three fifths of it down, in as many
/// whole tiles as fit - clamped, so that a phone-sized output still gets a
/// usable grid and a 6K one does not get a second desktop.  The height is a
/// cap and not a size: four pictures make a small card, four hundred make one
/// that scrolls, and neither is a window that covers the wallpaper it is
/// choosing.
pub fn layout_for(width: i32, height: i32) -> Layout {
    let chrome = 2 * (CARD_PADDING + SHADOW_MARGIN);
    let unit = TILE_WIDTH + TILE_SPACING + TILE_SLACK;
    // The columns are what fits inside the card the card will actually be
    // given, not inside the two thirds it asked for: a grid one column too
    // wide is a grid with a column cut off the side.
    let target = (width.max(MIN_WIDTH) * 2 / 3).clamp(MIN_WIDTH, MAX_WIDTH);
    let room = (target - chrome + TILE_SPACING).max(TILE_WIDTH);
    let columns = (room / unit).clamp(MIN_COLUMNS, MAX_COLUMNS);
    let wanted = (columns * unit - TILE_SPACING + chrome).clamp(MIN_WIDTH, MAX_WIDTH);
    let width = wanted.min(width.max(1));
    // A card squeezed by an output smaller than the smallest picker keeps only
    // the columns it has room for.
    let columns = ((width - chrome + TILE_SPACING) / unit).clamp(1, columns);

    Layout {
        columns,
        width,
        height: (height.max(MIN_HEIGHT) * 3 / 5)
            .clamp(MIN_HEIGHT, MAX_HEIGHT)
            .min(height.max(1)),
    }
}

/// Whether `word` is the word that opens the picker.
pub fn is_verb(word: &str) -> bool {
    word == VERB
}

/// Open the picker and return the status the program exits with.
///
/// The chosen picture is printed to stdout and recorded, exactly as the
/// headless verbs do, so a shell that called the picker can read the answer.
/// A picker that is closed without choosing prints nothing and succeeds: not
/// choosing is not a failure.
pub fn run(settings: &Settings) -> ExitCode {
    let mut pictures: Vec<PathBuf> =
        collect(&settings.paths, settings.current.as_deref(), settings.video)
            .into_iter()
            .map(|item| item.path)
            .collect();

    if pictures.is_empty() {
        eprintln!(
            "skyla: no supported pictures to pick from in {:?}",
            settings.paths
        );

        return ExitCode::FAILURE;
    }

    if pictures.len() > MAX_TILES {
        eprintln!(
            "skyla: showing the first {MAX_TILES} of {} pictures",
            pictures.len()
        );
        pictures.truncate(MAX_TILES);
    }

    // GTK is initialized here rather than left to the application, so a
    // machine without a display gets a sentence instead of a toolkit warning.
    if gtk::init().is_err() {
        eprintln!(
            "skyla: the picker needs a display; `skyla list` prints the collection and `skyla set PATH` chooses from it without one"
        );

        return ExitCode::FAILURE;
    }

    let pictures = Rc::new(pictures);
    // The picture on screen is the one to start from: the picker opens where
    // the desktop already is, not at the top of the collection.
    let shown = control::read_state().or_else(|| settings.current.clone());
    let chosen: Rc<RefCell<Option<PathBuf>>> = Rc::new(RefCell::new(None));

    let application = gtk::Application::builder()
        .application_id(APPLICATION_ID)
        .build();
    {
        let pictures = Rc::clone(&pictures);
        let chosen = Rc::clone(&chosen);
        // The picker's own window, so a second `skyla pick` raises a picker
        // that is already open instead of stacking another one on top of it:
        // the application id makes the second run an activation of the first,
        // and an activation that built a window would be a second card.
        let open: Rc<RefCell<Option<gtk::Window>>> = Rc::new(RefCell::new(None));

        application.connect_activate(move |application| {
            if let Some(window) = open.borrow().clone() {
                window.present();

                return;
            }

            let window = build(application, &pictures, shown.as_deref(), &chosen);

            window.present();
            open.borrow_mut().replace(window);
        });
    }

    // Skýla parses its own arguments and has already done so: `pick` and the
    // flags after it are not GTK options, and handing them over makes
    // GApplication refuse to start.
    let program = std::env::args()
        .next()
        .unwrap_or_else(|| "skyla".to_owned());
    let _ = application.run_with_args(&[program.as_str()]);

    if let Some(picture) = chosen.borrow().clone() {
        println!("{}", picture.display());
    }

    ExitCode::SUCCESS
}

/// Build the picker window: the card, the grid, and the two ways out of it.
fn build(
    application: &gtk::Application,
    pictures: &Rc<Vec<PathBuf>>,
    shown: Option<&Path>,
    chosen: &Rc<RefCell<Option<PathBuf>>>,
) -> gtk::Window {
    install_css();

    let monitor = first_monitor();
    let (screen_width, screen_height) = monitor.as_ref().map_or((1600, 900), |monitor| {
        let geometry = monitor.geometry();

        (geometry.width(), geometry.height())
    });
    let layout = layout_for(screen_width, screen_height);
    let scale = monitor.as_ref().map_or(1, gtk::gdk::Monitor::scale_factor);

    let window = gtk::Window::builder()
        .application(application)
        .title("skyla picker")
        .decorated(false)
        .resizable(false)
        .build();

    window.add_css_class("skyla-picker-window");

    if layer_shell_available() {
        window.init_layer_shell();
        window.set_namespace(Some("skyla-picker"));
        window.set_layer(Layer::Overlay);
        // Anchored to nothing, which is how the protocol says "centred": a
        // tiling layout never sees this window, and no rule has to know it.
        window.set_keyboard_mode(KeyboardMode::Exclusive);
        // Nothing is reserved for it: the wallpaper behind is not displaced.
        window.set_exclusive_zone(-1);

        if let Some(monitor) = monitor.as_ref() {
            window.set_monitor(Some(monitor));
        }
    } else {
        // A display without layer shell still gets the same window; where it
        // lands is then the window manager's business.  Only the width is
        // asked for: the height is the collection's, exactly as it is on a
        // layer surface.
        window.set_default_size(layout.width, -1);
    }

    let card = gtk::Box::new(gtk::Orientation::Vertical, CARD_SPACING);

    card.add_css_class("skyla-picker-card");
    card.set_margin_top(SHADOW_MARGIN);
    card.set_margin_bottom(SHADOW_MARGIN);
    card.set_margin_start(SHADOW_MARGIN);
    card.set_margin_end(SHADOW_MARGIN);
    // The width is the grid's, so the columns line up whatever the collection
    // holds; the height is the collection's, up to the cap set on the scrolled
    // window below - a folder of four pictures should not open a card the size
    // of the screen with four tiles in the corner of it.
    card.set_size_request((layout.width - 2 * SHADOW_MARGIN).max(TILE_WIDTH), -1);

    let header = header(window.clone(), pictures.len());
    let header_height = header.measure(gtk::Orientation::Vertical, -1).1;

    card.append(&header);

    let grid = gtk::FlowBox::new();

    grid.add_css_class("skyla-picker-grid");
    grid.set_selection_mode(gtk::SelectionMode::Single);
    grid.set_activate_on_single_click(true);
    grid.set_homogeneous(true);
    // The same number of tiles on every row, so the grid reads as a grid: left
    // to the flow box itself, a collection balances into shorter, wider rows
    // and the columns move as pictures are added.
    grid.set_min_children_per_line(layout.columns.max(1).unsigned_abs());
    grid.set_max_children_per_line(layout.columns.max(1).unsigned_abs());
    grid.set_column_spacing(TILE_SPACING.unsigned_abs());
    grid.set_row_spacing(TILE_SPACING.unsigned_abs());
    grid.set_valign(gtk::Align::Start);

    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .propagate_natural_height(true)
        .max_content_height(
            (layout.height - 2 * (SHADOW_MARGIN + CARD_PADDING) - header_height - CARD_SPACING)
                .max(TILE_HEIGHT),
        )
        .child(&grid)
        .build();

    scroll.add_css_class("skyla-picker-scroll");
    card.append(&scroll);

    window.set_child(Some(&card));

    connect_grid(&grid, pictures, chosen, &window);
    connect_keys(&window);
    fill(&grid, pictures, shown, scale);

    window
}

/// The row above the grid: what this is, how to leave it, and how much of the
/// collection is here.
fn header(window: gtk::Window, count: usize) -> gtk::Box {
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 10);

    let title = gtk::Label::new(Some(&count_of(count)));

    title.add_css_class("skyla-picker-title");
    title.set_xalign(0.0);
    title.set_hexpand(true);
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);

    let hint = gtk::Label::new(Some("esc"));

    hint.add_css_class("skyla-picker-hint");
    hint.set_valign(gtk::Align::Center);

    // A window that is not decorated has no close button, and a picker that
    // cannot be left without choosing would be a booby trap on a compositor
    // that does not hand the surface its keyboard.
    let close = gtk::Button::builder()
        .icon_name("window-close-symbolic")
        .has_frame(false)
        .valign(gtk::Align::Center)
        .tooltip_text("Close the picker")
        .build();

    close.add_css_class("skyla-picker-close");
    close.connect_clicked(move |_| window.close());

    header.append(&title);
    header.append(&hint);
    header.append(&close);

    header
}

/// A click, or Enter on a focused tile: record the picture and close.
fn connect_grid(
    grid: &gtk::FlowBox,
    pictures: &Rc<Vec<PathBuf>>,
    chosen: &Rc<RefCell<Option<PathBuf>>>,
    window: &gtk::Window,
) {
    let pictures = Rc::clone(pictures);
    let chosen = Rc::clone(chosen);
    let window = window.clone();

    grid.connect_child_activated(move |_, child| {
        // The tiles are appended in the collection's own order and nothing is
        // ever removed, so a child's index is its picture's index.
        let index = usize::try_from(child.index()).unwrap_or(usize::MAX);
        let Some(picture) = pictures.get(index) else {
            return;
        };

        if let Err(error) = control::record(picture) {
            eprintln!("skyla: cannot record {}: {error}", picture.display());
        }

        chosen.borrow_mut().replace(picture.clone());
        window.close();
    });
}

/// Escape leaves without choosing, as it does in every other dialog.
fn connect_keys(window: &gtk::Window) {
    let keys = gtk::EventControllerKey::new();
    let target = window.clone();

    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gtk::gdk::Key::Escape {
            target.close();

            return glib::Propagation::Stop;
        }

        glib::Propagation::Proceed
    });

    window.add_controller(keys);
}

/// Build the tiles a batch per main loop turn.
fn fill(grid: &gtk::FlowBox, pictures: &Rc<Vec<PathBuf>>, shown: Option<&Path>, scale: i32) {
    let pictures = Rc::clone(pictures);
    let shown = shown.map(Path::to_owned);
    let grid = grid.clone();
    let next = Rc::new(Cell::new(0usize));
    let focused = Rc::new(Cell::new(false));

    glib::idle_add_local(move || {
        let start = next.get();

        if start >= pictures.len() {
            // Nothing in the collection is the picture on screen: the first
            // tile takes the focus, so the arrows and Enter work at once.
            if !focused.get()
                && let Some(first) = grid.first_child()
            {
                first.grab_focus();
            }

            return glib::ControlFlow::Break;
        }

        let end = (start + BATCH).min(pictures.len());

        for picture in &pictures[start..end] {
            let is_shown = shown.as_deref() == Some(picture.as_path());
            let tile = tile(picture, is_shown, scale);

            grid.append(&tile);

            if is_shown {
                tile.grab_focus();
                focused.set(true);
            }
        }

        next.set(end);

        glib::ControlFlow::Continue
    });
}

/// One picture in the grid: its thumbnail, its name, and a tooltip with the
/// whole path for the wallpapers whose names are not enough.
fn tile(picture: &Path, shown: bool, scale: i32) -> gtk::Widget {
    let width = TILE_WIDTH - 2 * TILE_PADDING;
    let height = TILE_HEIGHT - 2 * TILE_PADDING;
    let tile = gtk::Box::new(gtk::Orientation::Vertical, 4);

    tile.add_css_class("skyla-picker-tile");
    tile.set_size_request(TILE_WIDTH, TILE_HEIGHT + 20);
    tile.set_tooltip_text(Some(&picture.display().to_string()));

    if shown {
        tile.add_css_class("skyla-picker-chosen");
    }

    let preview = match kind_for_path(picture) {
        Kind::Video => placeholder("video-x-generic-symbolic"),
        _ => match thumbnail(picture, scale) {
            Some(texture) => {
                let image = gtk::Picture::builder()
                    .content_fit(gtk::ContentFit::Cover)
                    .can_shrink(true)
                    .build();

                image.set_paintable(Some(&texture));
                image.add_css_class("skyla-picker-picture");

                image.upcast()
            }
            // A picture this machine cannot decode is still a picture to
            // choose: gdk-pixbuf without its AVIF loader is not a reason to
            // hide it from the grid.
            None => placeholder("image-x-generic-symbolic"),
        },
    };

    preview.set_size_request(width, height);
    preview.set_hexpand(true);
    preview.set_vexpand(true);

    let name = gtk::Label::new(Some(&label_of(picture)));

    name.add_css_class("skyla-picker-name");
    name.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    name.set_max_width_chars(20);

    tile.append(&preview);
    tile.append(&name);

    tile.upcast()
}

/// A tile with nothing to show: an icon where the thumbnail would be.
fn placeholder(icon: &str) -> gtk::Widget {
    let holder = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let image = gtk::Image::from_icon_name(icon);

    image.add_css_class("skyla-picker-placeholder");
    image.set_pixel_size(28);
    image.set_halign(gtk::Align::Center);
    image.set_valign(gtk::Align::Center);
    image.set_vexpand(true);

    holder.set_hexpand(true);
    holder.set_vexpand(true);
    holder.append(&image);

    holder.upcast()
}

/// The size a tile's thumbnail is decoded and stored at, in device pixels, on a
/// display of `scale`.
///
/// The picker and the daemon both ask this question, and they have to get the
/// same answer: a thumbnail warmed at one size is a picture the other one has
/// never seen.  It is the tile's own drawing area, scaled, and clamped so that
/// a 3x laptop does not ask for a preview the size of a wallpaper.
pub fn thumbnail_size(scale: i32) -> (i32, i32) {
    let scale = scale.clamp(1, MAX_SCALE);

    (
        (TILE_WIDTH - 2 * TILE_PADDING) * scale,
        (TILE_HEIGHT - 2 * TILE_PADDING) * scale,
    )
}

/// Decode `picture` at the size a tile shows it, which is what keeps a
/// collection's worth of thumbnails out of the hundreds of megabytes: the
/// scale is asked for before the decode, not after it.
///
/// A thumbnail that is already in [`crate::thumbs`] is read back instead of
/// decoded, which is the whole of what makes a second opening of the picker
/// immediate -- and the daemon warms the cache, so the first one after a
/// session starts is usually reading files as well.
fn thumbnail(picture: &Path, scale: i32) -> Option<gtk::gdk::Texture> {
    let (width, height) = thumbnail_size(scale);

    crate::thumbs::texture(picture, width, height)
}

/// The picker's stylesheet, added at application priority so it refines the
/// theme instead of fighting it.  Only this process loads it: the wallpaper
/// daemon is a different program with its own display connection.
fn install_css() {
    let provider = gtk::CssProvider::new();

    provider.load_from_string(CSS);

    if let Some(display) = gtk::gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

/// The output the picker is sized for, and placed on: the first one the
/// display reports, which is the fallback the wallpaper surfaces use too.
fn first_monitor() -> Option<gtk::gdk::Monitor> {
    let display = gtk::gdk::Display::default()?;
    let monitors = display.monitors();

    (0..monitors.n_items())
        .find_map(|index| monitors.item(index).and_downcast::<gtk::gdk::Monitor>())
}

/// What the header says about the collection.
fn count_of(count: usize) -> String {
    match count {
        1 => "1 wallpaper".to_owned(),
        count => format!("{count} wallpapers"),
    }
}

/// The name a tile shows: the file's own, without the extension that every
/// wallpaper shares.
fn label_of(picture: &Path) -> String {
    picture
        .file_stem()
        .or_else(|| picture.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| picture.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picker_has_one_word() {
        assert!(is_verb("pick"));
        assert!(!is_verb("list"));
        assert!(!is_verb("--path"));
    }

    #[test]
    fn a_picker_is_a_part_of_its_output_and_never_all_of_it() {
        for (width, height) in [
            (1920, 1080),
            (2560, 1440),
            (3840, 2160),
            (1280, 800),
            (800, 600),
        ] {
            let layout = layout_for(width, height);

            assert!(
                layout.columns >= MIN_COLUMNS && layout.columns <= MAX_COLUMNS,
                "{width}x{height} gave {} columns",
                layout.columns
            );
            assert!(layout.width <= width, "{width}x{height} is too wide");
            assert!(layout.height <= height, "{width}x{height} is too tall");
            assert!(layout.width >= MIN_WIDTH, "{width}x{height} is too narrow");
            assert!(layout.height >= MIN_HEIGHT, "{width}x{height} is too short");
        }
    }

    #[test]
    fn every_column_fits_inside_the_card() {
        // A grid one column too wide is a grid with a column cut off, because
        // the scrolled window never scrolls sideways.
        for (width, height) in [
            (1920, 1080),
            (3840, 2160),
            (1280, 800),
            (800, 600),
            (320, 200),
        ] {
            let layout = layout_for(width, height);
            let content = layout.width - 2 * (CARD_PADDING + SHADOW_MARGIN);
            let needed = layout.columns * TILE_WIDTH + (layout.columns - 1) * TILE_SPACING;

            assert!(
                needed <= content,
                "{width}x{height}: {} columns need {needed}px of {content}px",
                layout.columns
            );
        }
    }

    #[test]
    fn a_wider_output_gets_more_columns() {
        let small = layout_for(1280, 800);
        let large = layout_for(3840, 2160);

        assert!(large.columns > small.columns);
        assert!(large.width > small.width);
    }

    #[test]
    fn a_tiny_output_still_gets_a_grid() {
        let layout = layout_for(320, 200);

        assert_eq!(layout.columns, 1);
        assert_eq!(layout.width, 320);
        assert_eq!(layout.height, 200);
    }

    #[test]
    fn a_thumbnail_is_the_tile_at_the_display_scale() {
        let (width, height) = thumbnail_size(1);

        assert_eq!((width, height), (164, 96));
        assert_eq!(thumbnail_size(2), (328, 192), "a 2x output wants a 2x tile");
        // A display that reports no scale, and one that reports more than the
        // cache is willing to store, are both answered inside the range.
        assert_eq!(thumbnail_size(0), (width, height));
        assert_eq!(thumbnail_size(-3), (width, height));
        assert_eq!(thumbnail_size(9), thumbnail_size(MAX_SCALE));
    }

    #[test]
    fn a_tile_is_named_after_its_picture() {
        assert_eq!(label_of(Path::new("/pictures/night sky.png")), "night sky");
        assert_eq!(label_of(Path::new("/pictures/arch.avif")), "arch");
        assert_eq!(label_of(Path::new("/pictures/README")), "README");
    }

    #[test]
    fn the_header_counts_the_collection() {
        assert_eq!(count_of(1), "1 wallpaper");
        assert_eq!(count_of(2), "2 wallpapers");
        assert_eq!(count_of(0), "0 wallpapers");
    }
}
