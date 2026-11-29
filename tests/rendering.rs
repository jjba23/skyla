// Skýla -- a standalone wallpaper engine for GTK4 Wayland desktops
//
// SPDX-License-Identifier: MIT
// Copyright © Josep Bigorra <jjbigorra@gmail.com>

//! Skýla's drawing, rendered and inspected pixel by pixel.
//!
//! `wallpaper_view::paint` is a function of a snapshot and a set of numbers, so
//! a transition can be drawn into a texture with GSK's Cairo renderer and read
//! back: a wipe that uncovers the wrong side, an iris that grows from a corner,
//! an outline drawn outside the output -- all of them fail here, without a
//! compositor and without a window.
//!
//! GTK needs a display to initialize, so this test binary reports its checks as
//! skipped in a container that has none.  Everything else about the animation
//! (the arithmetic, the easings, the overlay rectangles) is covered by the
//! library's own tests, which need nothing at all.
//!
//! It has its own `main` because GTK's snapshot API may only be called from the
//! main thread, and libtest's worker threads are not it.

use std::time::Duration;

use gtk::prelude::*;
use gtk4 as gtk;

use skyla::overlay::{CaptionPosition, Colour, Overlay};
use skyla::wallpaper::{Animation, Easing, Fit, KenBurns};
use skyla::wallpaper_view::{PaintJob, paint};

/// The view every check draws into.
const SIZE: i32 = 100;

const RED: (u8, u8, u8) = (255, 0, 0);
const BLUE: (u8, u8, u8) = (0, 0, 255);

fn main() {
    if gtk::init().is_err() {
        println!("skyla rendering: skipped (no display to initialize GTK with)");

        return;
    }

    still();
    crossfade();
    wipes();
    circle();
    slides();
    defocus();
    overlay();
    ken_burns();

    println!("skyla rendering: ok");
}

// ---------------------------------------------------------------------------
// Pictures and frames
// ---------------------------------------------------------------------------

/// One colour, as the texture a decoded wallpaper becomes.
fn wall(colour: (u8, u8, u8)) -> gtk::gdk::Texture {
    let mut pixels = Vec::with_capacity((SIZE * SIZE * 4) as usize);

    for _ in 0..SIZE * SIZE {
        pixels.extend_from_slice(&[colour.0, colour.1, colour.2, 255]);
    }

    let bytes = gtk::glib::Bytes::from_owned(pixels);

    gtk::gdk::MemoryTexture::new(
        SIZE,
        SIZE,
        gtk::gdk::MemoryFormat::R8g8b8a8Premultiplied,
        &bytes,
        (SIZE * 4) as usize,
    )
    .upcast()
}

/// Two colours side by side, so a pan or a zoom has an edge to move.
fn halves(left: (u8, u8, u8), right: (u8, u8, u8)) -> gtk::gdk::Texture {
    let mut pixels = Vec::with_capacity((SIZE * SIZE * 4) as usize);

    for _ in 0..SIZE {
        for x in 0..SIZE {
            let colour = if x < SIZE / 2 { left } else { right };

            pixels.extend_from_slice(&[colour.0, colour.1, colour.2, 255]);
        }
    }

    let bytes = gtk::glib::Bytes::from_owned(pixels);

    gtk::gdk::MemoryTexture::new(
        SIZE,
        SIZE,
        gtk::gdk::MemoryFormat::R8g8b8a8Premultiplied,
        &bytes,
        (SIZE * 4) as usize,
    )
    .upcast()
}

struct Rendered {
    width: i32,
    height: i32,
    stride: usize,
    pixels: Vec<u8>,
}

impl Rendered {
    fn pixel(&self, x: i32, y: i32) -> (u8, u8, u8) {
        let offset = y as usize * self.stride + x as usize * 4;

        (
            self.pixels[offset],
            self.pixels[offset + 1],
            self.pixels[offset + 2],
        )
    }
}

fn render(job: &PaintJob<'_>) -> Rendered {
    let snapshot = gtk::Snapshot::new();

    paint(&snapshot, job);

    let node = snapshot.to_node().expect("the frame recorded a node");
    let viewport = gtk::graphene::Rect::new(0.0, 0.0, SIZE as f32, SIZE as f32);
    let renderer = gtk::gsk::CairoRenderer::new();
    let display = gtk::gdk::Display::default().expect("a display to render for");

    renderer
        .realize_for_display(&display)
        .expect("the Cairo renderer starts");

    let texture = renderer.render_texture(&node, Some(&viewport));

    renderer.unrealize();
    let mut downloader = gtk::gdk::TextureDownloader::new(&texture);

    downloader.set_format(gtk::gdk::MemoryFormat::R8g8b8a8Premultiplied);

    let (bytes, stride) = downloader.download_bytes();

    Rendered {
        width: texture.width(),
        height: texture.height(),
        stride,
        pixels: bytes.as_ref().to_vec(),
    }
}

/// An arriving picture, a leaving one, and how far through the change is.
fn job<'a>(
    previous: Option<&'a gtk::gdk::Paintable>,
    current: &'a gtk::gdk::Paintable,
    animation: Animation,
    progress: f64,
) -> PaintJob<'a> {
    PaintJob {
        view_width: f64::from(SIZE),
        view_height: f64::from(SIZE),
        fit: Fit::Cover,
        animation,
        easing: Easing::Linear,
        progress,
        transitioning: previous.is_some() && animation != Animation::None,
        ken_burns: KenBurns::None,
        ken_burns_elapsed: Duration::ZERO,
        ken_burns_period: Duration::from_secs(60),
        current,
        previous,
        overlay: Overlay::None,
        overlay_colour: Colour::WHITE,
        overlay_width: 3.0,
        caption: None,
        caption_position: CaptionPosition::BottomLeft,
        caption_size: 14.0,
    }
}

fn near(actual: (u8, u8, u8), expected: (u8, u8, u8), name: &str) {
    let close = |left: u8, right: u8| left.abs_diff(right) <= 8;

    assert!(
        close(actual.0, expected.0) && close(actual.1, expected.1) && close(actual.2, expected.2),
        "{name}: expected {expected:?}, drew {actual:?}"
    );
}

// ---------------------------------------------------------------------------
// The checks
// ---------------------------------------------------------------------------

fn still() {
    let red = wall(RED);
    let rendered = render(&job(None, red.upcast_ref(), Animation::Crossfade, 1.0));

    assert_eq!((rendered.width, rendered.height), (SIZE, SIZE));

    for (x, y) in [(0, 0), (50, 50), (99, 99)] {
        near(rendered.pixel(x, y), RED, "a still picture fills the view");
    }
}

fn crossfade() {
    let red = wall(RED);
    let blue = wall(BLUE);
    let rendered = render(&job(
        Some(red.upcast_ref()),
        blue.upcast_ref(),
        Animation::Crossfade,
        0.5,
    ));

    // Half of each colour, everywhere: one composite, not two pictures.
    let middle = rendered.pixel(50, 50);

    assert!(
        middle.0.abs_diff(128) <= 8 && middle.2.abs_diff(128) <= 8 && middle.1 <= 8,
        "a crossfade at half way is half of each colour, drew {middle:?}"
    );
    near(
        rendered.pixel(0, 0),
        middle,
        "a crossfade does not have a side",
    );
    near(
        rendered.pixel(99, 99),
        middle,
        "a crossfade does not have a side",
    );
}

fn wipes() {
    let red = wall(RED);
    let blue = wall(BLUE);

    let right = render(&job(
        Some(red.upcast_ref()),
        blue.upcast_ref(),
        Animation::WipeRight,
        0.5,
    ));

    near(
        right.pixel(10, 50),
        BLUE,
        "wipe-right uncovers from the left",
    );
    near(
        right.pixel(90, 50),
        RED,
        "wipe-right leaves the right alone",
    );

    let left = render(&job(
        Some(red.upcast_ref()),
        blue.upcast_ref(),
        Animation::WipeLeft,
        0.5,
    ));

    near(left.pixel(10, 50), RED, "wipe-left leaves the left alone");
    near(
        left.pixel(90, 50),
        BLUE,
        "wipe-left uncovers from the right",
    );

    let down = render(&job(
        Some(red.upcast_ref()),
        blue.upcast_ref(),
        Animation::WipeDown,
        0.5,
    ));

    near(down.pixel(50, 10), BLUE, "wipe-down uncovers from the top");
    near(down.pixel(50, 90), RED, "wipe-down leaves the bottom alone");

    let up = render(&job(
        Some(red.upcast_ref()),
        blue.upcast_ref(),
        Animation::WipeUp,
        0.5,
    ));

    near(up.pixel(50, 10), RED, "wipe-up leaves the top alone");
    near(up.pixel(50, 90), BLUE, "wipe-up uncovers from the bottom");
}

fn circle() {
    let red = wall(RED);
    let blue = wall(BLUE);
    let rendered = render(&job(
        Some(red.upcast_ref()),
        blue.upcast_ref(),
        Animation::Circle,
        0.3,
    ));

    // The iris opens in the middle of the output, and nowhere else yet.
    near(rendered.pixel(50, 50), BLUE, "the iris opens at the centre");
    near(
        rendered.pixel(2, 2),
        RED,
        "the iris has not reached the corner",
    );
    near(
        rendered.pixel(97, 97),
        RED,
        "the iris has not reached the corner",
    );

    // A finished iris covers the output, corners included.
    let done = render(&job(
        Some(red.upcast_ref()),
        blue.upcast_ref(),
        Animation::Circle,
        1.0,
    ));

    near(done.pixel(0, 0), BLUE, "a finished iris covers the corner");
    near(
        done.pixel(99, 99),
        BLUE,
        "a finished iris covers the corner",
    );
}

fn slides() {
    let red = wall(RED);
    let blue = wall(BLUE);
    let rendered = render(&job(
        Some(red.upcast_ref()),
        blue.upcast_ref(),
        Animation::SlideLeft,
        0.5,
    ));

    near(
        rendered.pixel(10, 50),
        RED,
        "slide-left moves the old picture out",
    );
    near(
        rendered.pixel(90, 50),
        BLUE,
        "slide-left brings the new picture in",
    );

    let rendered = render(&job(
        Some(red.upcast_ref()),
        blue.upcast_ref(),
        Animation::SlideUp,
        0.5,
    ));

    near(
        rendered.pixel(50, 10),
        RED,
        "slide-up moves the old picture out",
    );
    near(
        rendered.pixel(50, 90),
        BLUE,
        "slide-up brings the new picture in",
    );
}

fn defocus() {
    let red = wall(RED);
    let blue = wall(BLUE);
    let rendered = render(&job(
        Some(red.upcast_ref()),
        blue.upcast_ref(),
        Animation::Defocus,
        0.5,
    ));
    let middle = rendered.pixel(50, 50);

    // Both pictures are on screen, so both channels are; the blur of a flat
    // colour is the same flat colour, which is what makes this checkable.
    assert!(
        middle.0 > 60 && middle.2 > 60,
        "a defocus shows both pictures, drew {middle:?}"
    );
}

fn overlay() {
    let red = wall(RED);
    let blue = wall(BLUE);
    let mut frame = job(
        Some(red.upcast_ref()),
        blue.upcast_ref(),
        Animation::Crossfade,
        0.5,
    );

    frame.overlay = Overlay::Frame;
    frame.overlay_colour = Colour::WHITE;
    frame.overlay_width = 4.0;

    let rendered = render(&frame);

    // The frame sits just inside the edge -- half its width plus two pixels --
    // and the middle of the output has none of it.
    near(
        rendered.pixel(50, 4),
        (255, 255, 255),
        "a frame is drawn along the top edge",
    );
    near(
        rendered.pixel(4, 50),
        (255, 255, 255),
        "a frame is drawn along the left edge",
    );

    let middle = rendered.pixel(50, 50);

    assert!(
        middle.0.abs_diff(128) <= 8 && middle.2.abs_diff(128) <= 8,
        "a frame leaves the picture alone, drew {middle:?}"
    );

    // Corner brackets are in the corners and not along the middle of an edge.
    frame.overlay = Overlay::Corners;

    let rendered = render(&frame);

    near(
        rendered.pixel(6, 4),
        (255, 255, 255),
        "a corner bracket is drawn in its corner",
    );

    let edge = rendered.pixel(50, 4);

    assert!(
        edge.0.abs_diff(128) <= 8,
        "a corner bracket does not draw the whole edge, drew {edge:?}"
    );
}

/// Where the picture changes from its left colour to its right one.
fn edge(rendered: &Rendered) -> i32 {
    (0..SIZE)
        .find(|x| rendered.pixel(*x, SIZE / 2).2 > rendered.pixel(*x, SIZE / 2).0)
        .unwrap_or(SIZE)
}

fn ken_burns() {
    // A picture with an edge down its middle, so a pan has something to move.
    let stripes = halves(RED, BLUE);
    let mut frame = job(None, stripes.upcast_ref(), Animation::Crossfade, 1.0);

    frame.ken_burns = KenBurns::None;

    let still = render(&frame);

    near(
        still.pixel(45, 50),
        RED,
        "the edge starts where the picture says",
    );
    near(
        still.pixel(55, 50),
        BLUE,
        "the edge starts where the picture says",
    );

    // A pan spends the room the zoom leaves: at a quarter of the cycle it has
    // moved the picture as far as it goes, so the edge down the middle has
    // moved with it.
    let still_edge = edge(&still);

    assert_eq!(still_edge, 50, "the edge starts in the middle");

    frame.ken_burns = KenBurns::Pan;
    frame.ken_burns_elapsed = Duration::from_secs(15);
    frame.ken_burns_period = Duration::from_secs(60);

    let panned = render(&frame);
    let panned_edge = edge(&panned);

    assert!(
        panned_edge >= still_edge + 3,
        "a pan moves the picture: the edge went from {still_edge} to {panned_edge}"
    );
}
