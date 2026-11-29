// Skýla -- a standalone wallpaper engine for GTK4 Wayland desktops
//
// SPDX-License-Identifier: MIT
// Copyright © Josep Bigorra <jjbigorra@gmail.com>

//! The wallpaper widget: one surface, two paintables and a transition.
//!
//! This is a direct port of `src/wallpaper_view.c`.  A `GdkPaintable` can be a
//! still texture or a `GtkMediaStream`, so the widget does not care whether the
//! picture is an image or a movie.  The C engine's fit, offset, opacity, zoom
//! and Ken Burns arithmetic stays in `wallpaper.rs`; this file only applies it
//! to a GTK snapshot.
//!
//! Three things changed once the arithmetic became a [`Transition`] the widget
//! can read:
//!
//! - a crossfade is one `push_cross_fade` node, which the renderer composites
//!   in a single pass instead of two opacity nodes it has to blend itself;
//! - wipes and the iris are a clip on the incoming picture, so the work is
//!   proportional to what is on screen and not to the whole output twice;
//! - a frame is drawn when the compositor asks for one, not every 33 ms, so an
//!   animation runs at the screen's own rate.  `#:fps` caps it again when
//!   battery matters more than smoothness.
//!
//! The overlay and the caption are drawn last, above both pictures, from
//! rectangles `overlay.rs` computed: the widget draws, it does not decide.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk4 as gtk;

use crate::Settings;
use crate::overlay::{
    CaptionPosition, Colour, Overlay, caption_alpha, caption_anchor, overlay_rects,
};
use crate::wallpaper::{
    Animation, Easing, Fit, KenBurns, Layer, Reveal, ken_burns_frame, pan_offset, transition_frame,
};

/// The margin a caption keeps from the edge of the output, in pixels.
const CAPTION_MARGIN: f64 = 56.0;
/// The font a caption is written in.  A wallpaper should not be able to ask for
/// a font the session does not have, so the family is the default sans.
const CAPTION_FAMILY: &str = "Sans";

mod imp {
    use super::*;

    pub struct SkylaWallpaperView {
        pub(crate) state: RefCell<ViewState>,
    }

    impl Default for SkylaWallpaperView {
        fn default() -> Self {
            Self {
                state: RefCell::new(ViewState::default()),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SkylaWallpaperView {
        const NAME: &'static str = "SkylaWallpaperView";
        type Type = super::SkylaWallpaperView;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for SkylaWallpaperView {
        fn constructed(&self) {
            self.parent_constructed();

            let widget = self.obj();
            widget.add_css_class("skyla-wallpaper-view");
            widget.set_hexpand(true);
            widget.set_vexpand(true);
        }

        fn dispose(&self) {
            if let Some(tick) = self.state.borrow_mut().tick_id.take() {
                tick.remove();
            }
        }
    }

    impl WidgetImpl for SkylaWallpaperView {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let view = self.obj();
            let width = f64::from(view.width());
            let height = f64::from(view.height());

            if width <= 0.0 || height <= 0.0 {
                return;
            }

            let state = self.state.borrow();
            let Some(current) = state.current.as_ref() else {
                // Nothing to show yet: a black surface, not the compositor's
                // own idea of a background.
                snapshot.append_color(
                    &gtk::gdk::RGBA::BLACK,
                    &gtk::graphene::Rect::new(0.0, 0.0, width as f32, height as f32),
                );

                return;
            };
            let job = state.job(width, height, current);

            paint_with_layout(snapshot, &job, Some(&view));
        }
    }
}

glib::wrapper! {
    pub struct SkylaWallpaperView(ObjectSubclass<imp::SkylaWallpaperView>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for SkylaWallpaperView {
    fn default() -> Self {
        Self::new()
    }
}

impl SkylaWallpaperView {
    pub fn new() -> Self {
        glib::Object::builder().build()
    }

    /// Take every setting that belongs to the view rather than to a picture.
    ///
    /// This is what a settings save calls: the picture on screen stays, and the
    /// way the next change is drawn follows the new file.
    pub fn configure(&self, settings: &Settings) {
        let mut state = self.imp().state.borrow_mut();
        let ken_burns_changed = state.ken_burns != settings.ken_burns;

        state.fit = settings.fit;
        state.easing = settings.easing;
        state.animation = settings.animation();
        state.duration_ms = settings.animation_ms;
        state.ken_burns = settings.ken_burns;
        state.ken_burns_period = settings.ken_burns_period();
        state.overlay = settings.overlay;
        state.overlay_colour = settings.overlay_colour;
        state.overlay_width = settings.overlay_line();
        state.caption_enabled = settings.caption;
        state.caption_position = settings.caption_position;
        state.caption_size = settings.caption_size;
        state.frame_interval = settings.frame_interval();

        if ken_burns_changed {
            // A fresh Ken Burns cycle starts where the setting was switched on,
            // rather than in the middle of the breath it would have been in.
            state.ken_burns_started = Instant::now();
        }

        let needs_tick = state.ken_burns.is_enabled() && state.current.is_some();

        drop(state);

        if needs_tick {
            self.ensure_tick();
        }

        self.queue_draw();
    }

    /// Start a transition to PAINTABLE.  There is no transition from the very
    /// first picture, from `Animation::None`, or from a zero duration.
    ///
    /// `caption` names the picture that is arriving, for the overlay's own use.
    pub fn set_paintable(
        &self,
        paintable: &gtk::gdk::Paintable,
        animation: Animation,
        duration_ms: u32,
        caption: Option<String>,
    ) {
        let mut state = self.imp().state.borrow_mut();
        let same = state
            .current
            .as_ref()
            .is_some_and(|current| current == paintable);

        if same {
            drop(state);
            self.queue_draw();
            return;
        }

        state.previous = state.current.take();
        state.current = Some(paintable.clone());
        state.caption = caption;
        state.animation = animation;
        state.duration_ms = duration_ms;
        state.progress = 0.0;
        state.transition_started = Instant::now();
        state.last_draw = None;
        state.transitioning =
            state.previous.is_some() && animation != Animation::None && duration_ms > 0;

        if !state.transitioning {
            state.previous = None;
            state.caption = None;
        }

        let needs_tick =
            state.transitioning || (state.ken_burns.is_enabled() && state.current.is_some());

        drop(state);

        if needs_tick {
            self.ensure_tick();
        }

        self.queue_draw();
    }

    /// Replace the picture without a transition: a new movie frame or an
    /// animated image's next frame.
    pub fn set_frame(&self, paintable: &gtk::gdk::Paintable) {
        let mut state = self.imp().state.borrow_mut();
        state.current = Some(paintable.clone());
        drop(state);
        self.queue_draw();
    }

    /// Drop both pictures, leaving the black surface.
    pub fn clear(&self) {
        let mut state = self.imp().state.borrow_mut();
        state.transitioning = false;
        state.progress = 0.0;
        state.previous = None;
        state.current = None;
        state.caption = None;

        if let Some(tick) = state.tick_id.take() {
            tick.remove();
        }

        drop(state);
        self.queue_draw();
    }

    fn ensure_tick(&self) {
        if self.imp().state.borrow().tick_id.is_some() {
            return;
        }

        let weak = self.downgrade();
        let tick = self.add_tick_callback(move |_, _| {
            let Some(view) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };

            view.tick()
        });

        self.imp().state.borrow_mut().tick_id = Some(tick);
    }

    fn tick(&self) -> glib::ControlFlow {
        let mut state = self.imp().state.borrow_mut();
        let now = Instant::now();

        if state.transitioning {
            state.progress = transition_progress(
                now.saturating_duration_since(state.transition_started),
                state.duration_ms,
            );

            if state.progress >= 1.0 {
                state.transitioning = false;
                state.previous = None;
                state.caption = None;
            }
        }

        // A tick callback already runs once per frame the compositor draws, so
        // drawing every time is drawing at the screen's own rate.  An `#:fps`
        // cap is the one thing that makes a frame cheaper than a screen.
        let draw = match state.frame_interval {
            Some(interval) => state
                .last_draw
                .is_none_or(|last| now.saturating_duration_since(last) >= interval),
            None => true,
        };

        if draw {
            state.last_draw = Some(now);
        }

        let keep = state.transitioning || (state.ken_burns.is_enabled() && state.current.is_some());

        if !keep {
            state.tick_id = None;
        }

        drop(state);

        if draw {
            self.queue_draw();
        }

        if keep {
            glib::ControlFlow::Continue
        } else {
            glib::ControlFlow::Break
        }
    }
}

/// The layer a still picture is drawn with: its Ken Burns breath and pan.
fn still_layer(
    mode: KenBurns,
    elapsed: Duration,
    period: Duration,
    width: f64,
    height: f64,
) -> Layer {
    let frame = ken_burns_frame(mode, elapsed, period);

    Layer {
        offset_x: pan_offset(frame.pan_x, frame.zoom, width),
        offset_y: pan_offset(frame.pan_y, frame.zoom, height),
        zoom: frame.zoom,
        alpha: 1.0,
        blur: 0.0,
    }
}

pub(crate) struct ViewState {
    current: Option<gtk::gdk::Paintable>,
    previous: Option<gtk::gdk::Paintable>,
    animation: Animation,
    easing: Easing,
    fit: Fit,
    duration_ms: u32,
    transition_started: Instant,
    progress: f64,
    transitioning: bool,
    ken_burns: KenBurns,
    ken_burns_period: Duration,
    ken_burns_started: Instant,
    overlay: Overlay,
    overlay_colour: Colour,
    overlay_width: f64,
    caption_enabled: bool,
    caption_position: CaptionPosition,
    caption_size: f64,
    /// The name of the picture that is arriving, while it arrives.
    caption: Option<String>,
    frame_interval: Option<Duration>,
    last_draw: Option<Instant>,
    tick_id: Option<gtk::TickCallbackId>,
}

impl Default for ViewState {
    fn default() -> Self {
        let now = Instant::now();

        Self {
            current: None,
            previous: None,
            animation: Animation::default(),
            easing: Easing::default(),
            fit: Fit::default(),
            duration_ms: 0,
            transition_started: now,
            progress: 0.0,
            transitioning: false,
            ken_burns: KenBurns::default(),
            ken_burns_period: Duration::from_secs(
                crate::wallpaper::KEN_BURNS_PERIOD_SECONDS.into(),
            ),
            ken_burns_started: now,
            overlay: Overlay::default(),
            overlay_colour: Colour::default(),
            overlay_width: crate::overlay::DEFAULT_OVERLAY_WIDTH,
            caption_enabled: false,
            caption_position: CaptionPosition::default(),
            caption_size: 14.0,
            caption: None,
            frame_interval: None,
            last_draw: None,
            tick_id: None,
        }
    }
}

/// One frame of a wallpaper, as numbers.
///
/// Everything [`paint`] needs and nothing it does not: no widget, no window, no
/// compositor.  The widget fills one in from its own state, and so does the
/// rendering test that draws a transition into a texture and looks at the
/// pixels.
pub struct PaintJob<'a> {
    pub view_width: f64,
    pub view_height: f64,
    pub fit: Fit,
    pub animation: Animation,
    pub easing: Easing,
    /// The transition's own progress, in 0..1.
    pub progress: f64,
    /// False for a still picture; a transition needs two pictures and this.
    pub transitioning: bool,
    pub ken_burns: KenBurns,
    pub ken_burns_elapsed: Duration,
    pub ken_burns_period: Duration,
    pub current: &'a gtk::gdk::Paintable,
    pub previous: Option<&'a gtk::gdk::Paintable>,
    pub overlay: Overlay,
    pub overlay_colour: Colour,
    pub overlay_width: f64,
    pub caption: Option<&'a str>,
    pub caption_position: CaptionPosition,
    pub caption_size: f64,
}

/// Paint one frame into SNAPSHOT.
///
/// The caption is skipped: laying text out needs a widget's own font context,
/// and this function is also how the rendering is exercised without one.
pub fn paint(snapshot: &gtk::Snapshot, job: &PaintJob<'_>) {
    paint_with_layout(snapshot, job, None);
}

impl ViewState {
    /// This state as the numbers `paint` takes, for a view of this size.
    pub(crate) fn job<'a>(
        &'a self,
        width: f64,
        height: f64,
        current: &'a gtk::gdk::Paintable,
    ) -> PaintJob<'a> {
        PaintJob {
            view_width: width,
            view_height: height,
            fit: self.fit,
            animation: self.animation,
            easing: self.easing,
            progress: if self.transitioning {
                self.progress
            } else {
                1.0
            },
            transitioning: self.transitioning,
            ken_burns: self.ken_burns,
            ken_burns_elapsed: self.ken_burns_started.elapsed(),
            ken_burns_period: self.ken_burns_period,
            current,
            previous: self.previous.as_ref(),
            overlay: self.overlay,
            overlay_colour: self.overlay_colour,
            overlay_width: self.overlay_width,
            caption: if self.caption_enabled {
                self.caption.as_deref()
            } else {
                None
            },
            caption_position: self.caption_position,
            caption_size: self.caption_size,
        }
    }
}

/// Transition progress in 0..1.  A zero duration completes immediately.
pub fn transition_progress(elapsed: Duration, duration_ms: u32) -> f64 {
    if duration_ms == 0 {
        return 1.0;
    }

    (elapsed.as_secs_f64() * 1000.0 / f64::from(duration_ms)).clamp(0.0, 1.0)
}

/// The frame itself: the layers, the reveal, the overlay, and -- when a widget
/// is at hand to lay it out -- the caption.
fn paint_with_layout(
    snapshot: &gtk::Snapshot,
    job: &PaintJob<'_>,
    view: Option<&SkylaWallpaperView>,
) {
    let width = job.view_width;
    let height = job.view_height;

    if width <= 0.0 || height <= 0.0 {
        return;
    }

    let transitioning = job.transitioning && job.previous.is_some();
    let frame = transition_frame(job.animation, job.easing, job.progress, width, height);
    let eased = job.easing.apply(job.progress);

    let target = DrawTarget {
        snapshot,
        view_width: width,
        view_height: height,
        fit: job.fit,
    };

    // The picture that is arriving: a slow Ken Burns breath when nothing is
    // moving at all.
    let incoming = if transitioning {
        frame.incoming
    } else {
        still_layer(
            job.ken_burns,
            job.ken_burns_elapsed,
            job.ken_burns_period,
            width,
            height,
        )
    };

    if transitioning && frame.cross_fade {
        // A cross fade owns both pictures: `push_cross_fade` records the start
        // image until its first pop and the end image until its second, so the
        // pair becomes one node the renderer composites in a single pass.
        snapshot.push_cross_fade(eased);

        if let Some(previous) = job.previous {
            layer_with_blur(snapshot, &target, previous, frame.out);
        }

        snapshot.pop();
        layer_with_blur(snapshot, &target, job.current, incoming);
        snapshot.pop();
    } else {
        // The picture that is leaving, blurred if this transition hides it
        // behind a growing blur, and then the one arriving inside whatever
        // clip the animation gives it.
        if transitioning && let Some(previous) = job.previous {
            layer_with_blur(snapshot, &target, previous, frame.out);
        }

        target.revealed(job.current, incoming, frame.reveal, transitioning);
    }

    if transitioning {
        target.draw_overlay(
            job.overlay,
            job.overlay_colour,
            job.overlay_width,
            job.progress,
        );

        if let (Some(view), Some(caption)) = (view, job.caption) {
            target.draw_caption(
                view,
                caption,
                job.caption_position,
                job.caption_size,
                job.progress,
            );
        }
    }
}

/// One layer, inside a blur node when the transition asks for one.
fn layer_with_blur(
    snapshot: &gtk::Snapshot,
    target: &DrawTarget<'_>,
    paintable: &gtk::gdk::Paintable,
    layer: Layer,
) {
    if layer.blur >= 1.0 {
        snapshot.push_blur(layer.blur);
        target.layer(paintable, layer);
        snapshot.pop();
    } else {
        target.layer(paintable, layer);
    }
}

struct DrawTarget<'a> {
    snapshot: &'a gtk::Snapshot,
    view_width: f64,
    view_height: f64,
    fit: Fit,
}

impl DrawTarget<'_> {
    /// One picture, at one layer of a transition.
    fn layer(&self, paintable: &gtk::gdk::Paintable, layer: Layer) {
        if layer.alpha <= 0.0 || layer.zoom <= 0.0 {
            return;
        }

        let mut image_width = paintable.intrinsic_width();
        let mut image_height = paintable.intrinsic_height();

        if image_width <= 0 || image_height <= 0 {
            image_width = (self.view_width as i32).max(1);
            image_height = (self.view_height as i32).max(1);
        }

        let geometry = self.fit.geometry(
            self.view_width,
            self.view_height,
            f64::from(image_width),
            f64::from(image_height),
            layer.zoom,
        );

        // An opacity node that multiplies by one is a node the renderer still
        // has to walk: only push one when it does something.
        let opaque = layer.alpha >= 1.0;

        if !opaque {
            self.snapshot.push_opacity(layer.alpha.clamp(0.0, 1.0));
        }

        self.snapshot.save();
        self.snapshot.translate(&gtk::graphene::Point::new(
            (layer.offset_x + geometry.offset_x) as f32,
            (layer.offset_y + geometry.offset_y) as f32,
        ));
        self.snapshot
            .scale(geometry.scale_x as f32, geometry.scale_y as f32);
        paintable.snapshot(
            self.snapshot,
            f64::from(image_width),
            f64::from(image_height),
        );
        self.snapshot.restore();

        if !opaque {
            self.snapshot.pop();
        }
    }

    /// The arriving picture, optionally inside the clip a wipe or the iris
    /// gives it.
    fn revealed(
        &self,
        paintable: &gtk::gdk::Paintable,
        layer: Layer,
        reveal: Reveal,
        transitioning: bool,
    ) {
        if !transitioning || reveal == Reveal::All {
            self.layer(paintable, layer);
            return;
        }

        match reveal {
            Reveal::All => self.layer(paintable, layer),
            Reveal::Rect {
                x,
                y,
                width,
                height,
            } => {
                if width <= 0.0 || height <= 0.0 {
                    return;
                }

                self.snapshot.push_clip(&gtk::graphene::Rect::new(
                    x as f32,
                    y as f32,
                    width as f32,
                    height as f32,
                ));
                self.layer(paintable, layer);
                self.snapshot.pop();
            }
            Reveal::Circle { x, y, radius } => {
                if radius <= 0.0 {
                    return;
                }

                let bounds = gtk::graphene::Rect::new(
                    (x - radius) as f32,
                    (y - radius) as f32,
                    (2.0 * radius) as f32,
                    (2.0 * radius) as f32,
                );
                // A square with a corner radius of half its side is a circle.
                let rounded = gtk::gsk::RoundedRect::from_rect(bounds, radius as f32);

                self.snapshot.push_rounded_clip(&rounded);
                self.layer(paintable, layer);
                self.snapshot.pop();
            }
        }
    }

    /// The animated outline, as the rectangles `overlay.rs` decided on.
    fn draw_overlay(&self, overlay: Overlay, colour: Colour, line: f64, progress: f64) {
        let rects = overlay_rects(overlay, progress, self.view_width, self.view_height, line);

        if rects.is_empty() {
            return;
        }

        for rect in rects {
            let rgba = colour_rgba(colour, rect.alpha);

            self.snapshot.append_color(
                &rgba,
                &gtk::graphene::Rect::new(
                    rect.x as f32,
                    rect.y as f32,
                    rect.width as f32,
                    rect.height as f32,
                ),
            );
        }
    }

    /// The name of the picture that is arriving, in the corner it was asked for.
    fn draw_caption(
        &self,
        view: &SkylaWallpaperView,
        caption: &str,
        position: CaptionPosition,
        size: f64,
        progress: f64,
    ) {
        let alpha = caption_alpha(progress);

        if alpha <= 0.0 {
            return;
        }

        let layout = view.create_pango_layout(Some(caption));
        let description = gtk::pango::FontDescription::from_string(&format!(
            "{CAPTION_FAMILY} {}",
            size.round().max(1.0) as i32
        ));
        layout.set_font_description(Some(&description));
        layout.set_attributes(Some(&caption_attributes(size)));

        let (text_width, text_height) = layout.pixel_size();
        let (x, y) = caption_anchor(
            position,
            self.view_width,
            self.view_height,
            f64::from(text_width),
            f64::from(text_height),
            CAPTION_MARGIN,
        );

        self.snapshot.save();
        self.snapshot
            .translate(&gtk::graphene::Point::new(x as f32, y as f32));
        self.snapshot
            .append_layout(&layout, &colour_rgba(Colour::WHITE, alpha));
        self.snapshot.restore();
    }
}

/// Bold, with a little letter spacing: a caption that stays legible over a
/// bright photograph without a background box.
fn caption_attributes(size: f64) -> gtk::pango::AttrList {
    let attributes = gtk::pango::AttrList::new();

    attributes.insert(gtk::pango::AttrInt::new_weight(
        gtk::pango::Weight::Semibold,
    ));
    attributes.insert(gtk::pango::AttrInt::new_letter_spacing(
        (size / 12.0 * 1024.0) as i32,
    ));
    attributes
}

fn colour_rgba(colour: Colour, alpha: f64) -> gtk::gdk::RGBA {
    gtk::gdk::RGBA::new(
        colour.red.clamp(0.0, 1.0) as f32,
        colour.green.clamp(0.0, 1.0) as f32,
        colour.blue.clamp(0.0, 1.0) as f32,
        (colour.alpha * alpha).clamp(0.0, 1.0) as f32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_transition_is_over_when_its_time_is() {
        assert_eq!(transition_progress(Duration::ZERO, 0), 1.0);
        assert_eq!(transition_progress(Duration::from_millis(600), 1200), 0.5);
        assert_eq!(transition_progress(Duration::from_millis(1200), 1200), 1.0);
        assert_eq!(transition_progress(Duration::from_secs(5), 1200), 1.0);
    }

    #[test]
    fn a_colour_reaches_the_snapshot_multiplied_by_the_overlay_alpha() {
        let gold = Colour::parse("#ffd166").expect("a colour");
        let rgba = colour_rgba(gold, 0.5);

        assert!((rgba.red() - 1.0).abs() < 1e-6);
        assert!((rgba.alpha() - 0.5).abs() < 1e-6);
    }
}
