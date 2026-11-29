// Skýla -- a standalone wallpaper engine for GTK4 Wayland desktops
//
// SPDX-License-Identifier: MIT
// Copyright © Josep Bigorra <jjbigorra@gmail.com>

//! The wallpaper policy, as data.
//!
//! This is the first module moved out of `src/util/wallpaper.c`.  It has no
//! GTK, display server, or Guile dependency: a path, a transition and a
//! rectangle are enough.  Keeping it here means the migration can prove parity
//! before a single pixel is drawn by Rust.
//!
//! The policy answers one question for the widget: *given an animation, an
//! easing curve and a progress, what does each of the two pictures look like
//! right now?*  [`transition_frame`] is that answer, as plain numbers, so the
//! arithmetic of a slide or an iris can be tested without a compositor and the
//! widget is left with nothing to decide.

use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Image,
    Video,
    Unknown,
}

const IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "avif", "gif", "bmp", "tif", "tiff", "svg",
];

const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "webm", "mkv", "mov", "m4v", "ogv", "avi", "mpg", "mpeg",
];

pub fn kind_for_path(path: impl AsRef<Path>) -> Kind {
    let Some(extension) = path.as_ref().extension().and_then(|value| value.to_str()) else {
        return Kind::Unknown;
    };

    if IMAGE_EXTENSIONS
        .iter()
        .any(|candidate| extension.eq_ignore_ascii_case(candidate))
    {
        Kind::Image
    } else if VIDEO_EXTENSIONS
        .iter()
        .any(|candidate| extension.eq_ignore_ascii_case(candidate))
    {
        Kind::Video
    } else {
        Kind::Unknown
    }
}

pub fn is_supported(path: impl AsRef<Path>) -> bool {
    kind_for_path(path) != Kind::Unknown
}

/// How one wallpaper leaves and the next one arrives.
///
/// Three families share one vocabulary:
///
/// - *opacity*: `crossfade`, `fade`, `zoom`, `defocus`;
/// - *motion*: `slide-*` translates both pictures;
/// - *reveal*: `wipe-*` and `circle` uncover the incoming picture with a clip,
///   which is cheaper than moving a full-output texture and reads as a harder,
///   more deliberate cut.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Animation {
    None,
    #[default]
    Crossfade,
    Fade,
    SlideLeft,
    SlideRight,
    SlideUp,
    SlideDown,
    Zoom,
    WipeLeft,
    WipeRight,
    WipeUp,
    WipeDown,
    Circle,
    Defocus,
}

/// How far `zoom` grows the incoming picture, as a fraction.
pub const ZOOM_GROWTH: f64 = 0.12;

/// The radius, in pixels, of the blur `defocus` pulls behind a change.
pub const DEFOCUS_BLUR: f64 = 28.0;

impl Animation {
    pub const ALL: [Animation; 14] = [
        Animation::None,
        Animation::Crossfade,
        Animation::Fade,
        Animation::SlideLeft,
        Animation::SlideRight,
        Animation::SlideUp,
        Animation::SlideDown,
        Animation::Zoom,
        Animation::WipeLeft,
        Animation::WipeRight,
        Animation::WipeUp,
        Animation::WipeDown,
        Animation::Circle,
        Animation::Defocus,
    ];

    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();

        Self::ALL
            .into_iter()
            .find(|animation| animation.name().eq_ignore_ascii_case(text))
    }

    pub fn name(self) -> &'static str {
        match self {
            Animation::None => "none",
            Animation::Crossfade => "crossfade",
            Animation::Fade => "fade",
            Animation::SlideLeft => "slide-left",
            Animation::SlideRight => "slide-right",
            Animation::SlideUp => "slide-up",
            Animation::SlideDown => "slide-down",
            Animation::Zoom => "zoom",
            Animation::WipeLeft => "wipe-left",
            Animation::WipeRight => "wipe-right",
            Animation::WipeUp => "wipe-up",
            Animation::WipeDown => "wipe-down",
            Animation::Circle => "circle",
            Animation::Defocus => "defocus",
        }
    }

    /// Every name, for an error message that says what it accepts.
    pub fn names() -> Vec<&'static str> {
        Self::ALL.into_iter().map(Animation::name).collect()
    }
}

/// The curve a transition is drawn along.
///
/// An animation says where the pictures go; the easing says how fast they get
/// there.  `smooth` is the default and the one the engine has always used.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Easing {
    Linear,
    #[default]
    Smooth,
    EaseIn,
    EaseOut,
    Expo,
}

impl Easing {
    pub const ALL: [Easing; 5] = [
        Easing::Linear,
        Easing::Smooth,
        Easing::EaseIn,
        Easing::EaseOut,
        Easing::Expo,
    ];

    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();

        Self::ALL
            .into_iter()
            .find(|easing| easing.name().eq_ignore_ascii_case(text))
    }

    pub fn name(self) -> &'static str {
        match self {
            Easing::Linear => "linear",
            Easing::Smooth => "smooth",
            Easing::EaseIn => "ease-in",
            Easing::EaseOut => "ease-out",
            Easing::Expo => "expo",
        }
    }

    pub fn names() -> Vec<&'static str> {
        Self::ALL.into_iter().map(Easing::name).collect()
    }

    /// Map a linear 0..1 progress onto this curve.  Both ends are exact: 0 at
    /// 0 and 1 at 1, so a transition always starts and stops where it should.
    pub fn apply(self, progress: f64) -> f64 {
        let t = progress.clamp(0.0, 1.0);

        match self {
            Easing::Linear => t,
            // Smoothstep: no visible kick at either end.
            Easing::Smooth => t * t * (3.0 - 2.0 * t),
            Easing::EaseIn => t * t,
            Easing::EaseOut => 1.0 - (1.0 - t) * (1.0 - t),
            Easing::Expo => {
                if t <= 0.0 {
                    0.0
                } else if t >= 1.0 {
                    1.0
                } else if t < 0.5 {
                    (2.0_f64).powf(20.0 * t - 10.0) / 2.0
                } else {
                    (2.0 - (2.0_f64).powf(-20.0 * t + 10.0)) / 2.0
                }
            }
        }
    }
}

/// Smoothstep, the default curve, kept as a function for callers that only
/// want the one easing.
pub fn ease(progress: f64) -> f64 {
    Easing::Smooth.apply(progress)
}

/// One picture as a transition draws it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layer {
    pub offset_x: f64,
    pub offset_y: f64,
    /// A multiplier on the fitted geometry: 1.0 is exactly the fit.
    pub zoom: f64,
    pub alpha: f64,
    /// A blur radius in pixels; 0.0 leaves the picture sharp.
    pub blur: f64,
}

impl Default for Layer {
    fn default() -> Self {
        Self {
            offset_x: 0.0,
            offset_y: 0.0,
            zoom: 1.0,
            alpha: 1.0,
            blur: 0.0,
        }
    }
}

/// A region the incoming picture is allowed to paint in.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Reveal {
    /// The whole output: no clip at all.
    #[default]
    All,
    Rect {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    },
    Circle {
        x: f64,
        y: f64,
        radius: f64,
    },
}

/// Everything the widget needs for one frame of a transition.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transition {
    /// The picture that is leaving.
    pub out: Layer,
    /// The picture that is arriving.
    pub incoming: Layer,
    /// Where the arriving picture may paint.
    pub reveal: Reveal,
    /// When true the two pictures fade into one another as a single GPU node
    /// (`push_cross_fade`) instead of two opacity nodes: one composite, and
    /// both pictures keep their own alpha of 1.0.
    pub cross_fade: bool,
}

impl Default for Transition {
    fn default() -> Self {
        Self {
            out: Layer::default(),
            incoming: Layer::default(),
            reveal: Reveal::All,
            cross_fade: false,
        }
    }
}

/// The frame of `animation` at `progress`, eased by `easing`.
///
/// `width` and `height` are the output's own size, which is what a slide or a
/// wipe travels across.
pub fn transition_frame(
    animation: Animation,
    easing: Easing,
    progress: f64,
    width: f64,
    height: f64,
) -> Transition {
    let t = easing.apply(progress);
    let mut frame = Transition::default();

    match animation {
        Animation::None => {
            // Nothing to see: the outgoing picture is already gone.
            frame.out.alpha = 0.0;
        }
        Animation::Crossfade => frame.cross_fade = true,
        Animation::Zoom => {
            frame.cross_fade = true;
            frame.incoming.zoom = 1.0 + ZOOM_GROWTH * (1.0 - t);
        }
        Animation::Fade => {
            frame.incoming.alpha = t;
            frame.out.alpha = 1.0 - t;
        }
        Animation::Defocus => {
            // A focus pull: the picture leaving blurs away while the one
            // arriving comes out of the blur it started in.
            frame.cross_fade = true;
            frame.out.blur = DEFOCUS_BLUR * t;
            frame.incoming.blur = DEFOCUS_BLUR * 0.7 * (1.0 - t);
            frame.incoming.zoom = 1.0 + 0.02 * (1.0 - t);
        }
        Animation::SlideLeft => {
            frame.out.offset_x = -width * t;
            frame.incoming.offset_x = width * (1.0 - t);
        }
        Animation::SlideRight => {
            frame.out.offset_x = width * t;
            frame.incoming.offset_x = -width * (1.0 - t);
        }
        Animation::SlideUp => {
            frame.out.offset_y = -height * t;
            frame.incoming.offset_y = height * (1.0 - t);
        }
        Animation::SlideDown => {
            frame.out.offset_y = height * t;
            frame.incoming.offset_y = -height * (1.0 - t);
        }
        // A wipe edge travels towards the side it is named after, uncovering
        // the picture that arrives.
        Animation::WipeLeft => {
            frame.reveal = Reveal::Rect {
                x: width * (1.0 - t),
                y: 0.0,
                width: width * t,
                height,
            }
        }
        Animation::WipeRight => {
            frame.reveal = Reveal::Rect {
                x: 0.0,
                y: 0.0,
                width: width * t,
                height,
            }
        }
        Animation::WipeUp => {
            frame.reveal = Reveal::Rect {
                x: 0.0,
                y: height * (1.0 - t),
                width,
                height: height * t,
            }
        }
        Animation::WipeDown => {
            frame.reveal = Reveal::Rect {
                x: 0.0,
                y: 0.0,
                width,
                height: height * t,
            }
        }
        Animation::Circle => {
            frame.reveal = Reveal::Circle {
                x: width / 2.0,
                y: height / 2.0,
                radius: t * (width * width + height * height).sqrt() / 2.0,
            }
        }
    }

    frame
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Fit {
    #[default]
    Cover,
    Contain,
    Fill,
}

impl Fit {
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();

        [Fit::Cover, Fit::Contain, Fit::Fill]
            .into_iter()
            .find(|fit| fit.name().eq_ignore_ascii_case(text))
    }

    pub fn name(self) -> &'static str {
        match self {
            Fit::Cover => "cover",
            Fit::Contain => "contain",
            Fit::Fill => "fill",
        }
    }

    pub fn names() -> Vec<&'static str> {
        vec![Fit::Cover.name(), Fit::Contain.name(), Fit::Fill.name()]
    }

    pub fn geometry(
        self,
        view_width: f64,
        view_height: f64,
        image_width: f64,
        image_height: f64,
        zoom: f64,
    ) -> Geometry {
        if view_width <= 0.0 || view_height <= 0.0 || image_width <= 0.0 || image_height <= 0.0 {
            return Geometry {
                scale_x: 1.0,
                scale_y: 1.0,
                offset_x: 0.0,
                offset_y: 0.0,
            };
        }

        let zoom = if zoom > 0.0 { zoom } else { 1.0 };

        let (scale_x, scale_y) = match self {
            Fit::Contain => {
                let scale = (view_width / image_width).min(view_height / image_height) * zoom;
                (scale, scale)
            }
            Fit::Fill => (
                view_width / image_width * zoom,
                view_height / image_height * zoom,
            ),
            Fit::Cover => {
                let scale = (view_width / image_width).max(view_height / image_height) * zoom;
                (scale, scale)
            }
        };

        Geometry {
            scale_x,
            scale_y,
            offset_x: (view_width - image_width * scale_x) / 2.0,
            offset_y: (view_height - image_height * scale_y) / 2.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geometry {
    pub scale_x: f64,
    pub scale_y: f64,
    pub offset_x: f64,
    pub offset_y: f64,
}

// ---------------------------------------------------------------------------
// Ken Burns: making a still picture move
// ---------------------------------------------------------------------------

/// The default period of one Ken Burns breath, in seconds.
pub const KEN_BURNS_PERIOD_SECONDS: u32 = 60;
/// The shortest period a settings file may ask for: faster is a wobble.
pub const KEN_BURNS_MIN_PERIOD_SECONDS: u32 = 5;
/// The longest: slower than this and nothing appears to move at all.
pub const KEN_BURNS_MAX_PERIOD_SECONDS: u32 = 3600;
/// How much a `zoom` breath grows the picture, as a fraction.
pub const KEN_BURNS_ZOOM: f64 = 0.06;

/// How a still picture is kept alive.
///
/// `None` is off; `Zoom` is the slow breath the engine has always had; `Pan`
/// sweeps sideways through the spare pixels `cover` leaves behind; `Drift`
/// wanders in both directions at once.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum KenBurns {
    #[default]
    None,
    Zoom,
    Pan,
    Drift,
}

impl KenBurns {
    pub const ALL: [KenBurns; 4] = [
        KenBurns::None,
        KenBurns::Zoom,
        KenBurns::Pan,
        KenBurns::Drift,
    ];

    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();

        if text.eq_ignore_ascii_case("off") || text.eq_ignore_ascii_case("false") {
            return Some(KenBurns::None);
        }

        if text.eq_ignore_ascii_case("on") || text.eq_ignore_ascii_case("true") {
            return Some(KenBurns::Zoom);
        }

        Self::ALL
            .into_iter()
            .find(|mode| mode.name().eq_ignore_ascii_case(text))
    }

    pub fn name(self) -> &'static str {
        match self {
            KenBurns::None => "none",
            KenBurns::Zoom => "zoom",
            KenBurns::Pan => "pan",
            KenBurns::Drift => "drift",
        }
    }

    pub fn names() -> Vec<&'static str> {
        Self::ALL.into_iter().map(KenBurns::name).collect()
    }

    /// The old boolean: on means the breath, off means still.
    pub fn from_flag(enabled: bool) -> Self {
        if enabled {
            KenBurns::Zoom
        } else {
            KenBurns::None
        }
    }

    pub fn is_enabled(self) -> bool {
        self != KenBurns::None
    }
}

/// Where a still picture is right now: a zoom multiplier and a pan in -1..1
/// of the spare room the zoom leaves, along each axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KenBurnsFrame {
    pub zoom: f64,
    pub pan_x: f64,
    pub pan_y: f64,
}

impl Default for KenBurnsFrame {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            pan_x: 0.0,
            pan_y: 0.0,
        }
    }
}

/// The still-picture motion at `elapsed` into a `period`-long cycle.
///
/// Every mode is periodic, so a picture pans for as long as it is on screen
/// without ever jumping when a cycle ends; and every pan stays within -1..1,
/// which is exactly the margin `cover` (or the mode's own zoom) provides.
pub fn ken_burns_frame(mode: KenBurns, elapsed: Duration, period: Duration) -> KenBurnsFrame {
    if !mode.is_enabled() {
        return KenBurnsFrame::default();
    }

    let period = period.as_secs_f64().max(1.0);
    let phase = (elapsed.as_secs_f64() / period).rem_euclid(1.0);
    let angle = phase * std::f64::consts::TAU;

    match mode {
        KenBurns::None => KenBurnsFrame::default(),
        KenBurns::Zoom => KenBurnsFrame {
            zoom: 1.0 + KEN_BURNS_ZOOM * (0.5 - 0.5 * angle.cos()),
            pan_x: 0.0,
            pan_y: 0.0,
        },
        // The pan needs room to move in, so it zooms in a little first and
        // then spends exactly that margin.
        KenBurns::Pan => KenBurnsFrame {
            zoom: 1.0 + 2.0 * KEN_BURNS_ZOOM,
            pan_x: 0.95 * angle.sin(),
            pan_y: 0.0,
        },
        KenBurns::Drift => KenBurnsFrame {
            zoom: 1.0 + 2.0 * KEN_BURNS_ZOOM,
            pan_x: angle.sin(),
            pan_y: 0.6 * (2.0 * angle + 1.2).sin(),
        },
    }
}

/// The pixel offset a pan asks for: the spare room is `(zoom - 1) / 2` of the
/// view on each side, because a centred, `zoom`-times-larger picture spills
/// that much past every edge.
pub fn pan_offset(pan: f64, zoom: f64, dimension: f64) -> f64 {
    pan.clamp(-1.0, 1.0) * (zoom.max(1.0) - 1.0) / 2.0 * dimension
}

/// The next item in a collection.
///
/// Sequential order wraps around.  Shuffled order advances a caller-owned
/// xorshift state and never repeats the current index, matching the C engine's
/// reproducible rotation.
pub fn next_index(count: usize, current: usize, shuffle: bool, state: &mut u64) -> usize {
    if count <= 1 {
        return 0;
    }

    if !shuffle {
        return (current + 1) % count;
    }

    let mut x = if *state == 0 {
        0x9e37_79b9_7f4a_7c15
    } else {
        *state
    };

    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    *state = x;

    let candidate = ((x.wrapping_mul(0x2545_f491_4f6c_dd1d)) >> 33) as usize % count;

    if candidate == current {
        (candidate + 1) % count
    } else {
        candidate
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_round_trips() {
        for animation in Animation::ALL {
            assert_eq!(Animation::parse(animation.name()), Some(animation));
        }

        for easing in Easing::ALL {
            assert_eq!(Easing::parse(easing.name()), Some(easing));
        }

        for mode in KenBurns::ALL {
            assert_eq!(KenBurns::parse(mode.name()), Some(mode));
        }

        assert_eq!(KenBurns::parse("on"), Some(KenBurns::Zoom));
        assert_eq!(KenBurns::parse("off"), Some(KenBurns::None));
        assert_eq!(Animation::parse("  Zoom "), Some(Animation::Zoom));
        assert_eq!(Animation::parse("explode"), None);
        assert_eq!(Easing::parse("bouncy"), None);
    }

    #[test]
    fn every_easing_starts_at_zero_and_ends_at_one() {
        for easing in Easing::ALL {
            assert!(easing.apply(0.0).abs() < 1e-12, "{easing:?}");
            assert!((easing.apply(1.0) - 1.0).abs() < 1e-12, "{easing:?}");
            // Clamped outside 0..1, so a late tick cannot overshoot.
            assert_eq!(easing.apply(-1.0), 0.0, "{easing:?}");
            assert_eq!(easing.apply(2.0), 1.0, "{easing:?}");
        }

        assert!((ease(0.5) - 0.5).abs() < 1e-12);
        assert!((Easing::Linear.apply(0.25) - 0.25).abs() < 1e-12);
        assert!(Easing::EaseIn.apply(0.5) < 0.5);
        assert!(Easing::EaseOut.apply(0.5) > 0.5);
    }

    #[test]
    fn a_crossfade_is_one_composite_with_no_offsets() {
        let frame = transition_frame(Animation::Crossfade, Easing::Linear, 0.5, 800.0, 600.0);

        assert!(frame.cross_fade);
        assert_eq!(frame.out, Layer::default());
        assert_eq!(frame.incoming, Layer::default());
        assert_eq!(frame.reveal, Reveal::All);
    }

    #[test]
    fn a_slide_moves_both_pictures_across_the_output() {
        let frame = transition_frame(Animation::SlideLeft, Easing::Linear, 0.25, 800.0, 600.0);

        assert_eq!(frame.out.offset_x, -200.0);
        assert_eq!(frame.incoming.offset_x, 600.0);
        assert_eq!(frame.out.offset_y, 0.0);

        let frame = transition_frame(Animation::SlideDown, Easing::Linear, 0.5, 800.0, 600.0);

        assert_eq!(frame.out.offset_y, 300.0);
        assert_eq!(frame.incoming.offset_y, -300.0);

        // At the end the incoming picture sits exactly where it belongs.
        let frame = transition_frame(Animation::SlideUp, Easing::Linear, 1.0, 800.0, 600.0);

        assert_eq!(frame.incoming.offset_y, 0.0);
        assert_eq!(frame.out.offset_y, -600.0);
    }

    #[test]
    fn a_wipe_uncoveres_the_incoming_picture_from_the_side_it_is_named_after() {
        let quarter = transition_frame(Animation::WipeRight, Easing::Linear, 0.25, 800.0, 600.0);

        assert_eq!(
            quarter.reveal,
            Reveal::Rect {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 600.0,
            }
        );

        let quarter = transition_frame(Animation::WipeLeft, Easing::Linear, 0.25, 800.0, 600.0);

        assert_eq!(
            quarter.reveal,
            Reveal::Rect {
                x: 600.0,
                y: 0.0,
                width: 200.0,
                height: 600.0,
            }
        );

        let quarter = transition_frame(Animation::WipeDown, Easing::Linear, 0.25, 800.0, 600.0);

        assert_eq!(
            quarter.reveal,
            Reveal::Rect {
                x: 0.0,
                y: 0.0,
                width: 800.0,
                height: 150.0,
            }
        );

        let quarter = transition_frame(Animation::WipeUp, Easing::Linear, 0.25, 800.0, 600.0);

        assert_eq!(
            quarter.reveal,
            Reveal::Rect {
                x: 0.0,
                y: 450.0,
                width: 800.0,
                height: 150.0,
            }
        );

        // A finished wipe covers the output.
        let done = transition_frame(Animation::WipeDown, Easing::Linear, 1.0, 800.0, 600.0);

        assert_eq!(
            done.reveal,
            Reveal::Rect {
                x: 0.0,
                y: 0.0,
                width: 800.0,
                height: 600.0,
            }
        );
    }

    #[test]
    fn a_circle_grows_from_nothing_to_the_far_corner() {
        let start = transition_frame(Animation::Circle, Easing::Linear, 0.0, 800.0, 600.0);

        assert_eq!(
            start.reveal,
            Reveal::Circle {
                x: 400.0,
                y: 300.0,
                radius: 0.0,
            }
        );

        let done = transition_frame(Animation::Circle, Easing::Linear, 1.0, 800.0, 600.0);

        let Reveal::Circle { x, y, radius } = done.reveal else {
            panic!("a circle transition reveals with a circle");
        };

        assert_eq!((x, y), (400.0, 300.0));
        // The radius reaches the corner, so nothing is left uncovered.
        assert!(radius >= (400.0_f64 * 400.0 + 300.0 * 300.0).sqrt());
    }

    #[test]
    fn defocus_blurs_the_picture_that_leaves_and_sharpens_the_one_that_arrives() {
        let start = transition_frame(Animation::Defocus, Easing::Linear, 0.0, 800.0, 600.0);
        let end = transition_frame(Animation::Defocus, Easing::Linear, 1.0, 800.0, 600.0);

        assert!(start.cross_fade);
        assert_eq!(start.out.blur, 0.0);
        assert!(start.incoming.blur > 1.0);
        assert!(end.out.blur > 1.0);
        assert_eq!(end.incoming.blur, 0.0);
    }

    #[test]
    fn no_animation_means_no_transition() {
        let frame = transition_frame(Animation::None, Easing::Smooth, 0.5, 800.0, 600.0);

        assert_eq!(frame.out.alpha, 0.0);
        assert_eq!(frame.incoming, Layer::default());
        assert!(!frame.cross_fade);
    }

    #[test]
    fn the_zoom_animation_brings_the_incoming_picture_down_to_its_fit() {
        let start = transition_frame(Animation::Zoom, Easing::Linear, 0.0, 800.0, 600.0);
        let end = transition_frame(Animation::Zoom, Easing::Linear, 1.0, 800.0, 600.0);

        assert!((start.incoming.zoom - (1.0 + ZOOM_GROWTH)).abs() < 1e-12);
        assert!((end.incoming.zoom - 1.0).abs() < 1e-12);
    }

    #[test]
    fn ken_burns_off_leaves_the_picture_exactly_fitted() {
        let frame = ken_burns_frame(
            KenBurns::None,
            Duration::from_secs(30),
            Duration::from_secs(60),
        );

        assert_eq!(frame, KenBurnsFrame::default());
        assert!(!KenBurns::None.is_enabled());
        assert_eq!(KenBurns::from_flag(true), KenBurns::Zoom);
        assert_eq!(KenBurns::from_flag(false), KenBurns::None);
    }

    #[test]
    fn the_breath_starts_and_tops_out_where_it_should() {
        let period = Duration::from_secs(60);
        let start = ken_burns_frame(KenBurns::Zoom, Duration::ZERO, period);
        let peak = ken_burns_frame(KenBurns::Zoom, Duration::from_secs(30), period);

        assert!((start.zoom - 1.0).abs() < 1e-12);
        assert!((peak.zoom - (1.0 + KEN_BURNS_ZOOM)).abs() < 1e-9);
        assert_eq!(start.pan_x, 0.0);

        // A whole period later the breath is exactly where it started.
        let cycled = ken_burns_frame(KenBurns::Zoom, Duration::from_secs(120), period);

        assert!((cycled.zoom - start.zoom).abs() < 1e-9);
    }

    #[test]
    fn every_pan_stays_inside_the_room_the_zoom_leaves() {
        let period = Duration::from_secs(60);

        for mode in [KenBurns::Pan, KenBurns::Drift] {
            let mut zoom = f64::INFINITY;
            let mut furthest = 0.0_f64;

            for step in 0..240 {
                let frame = ken_burns_frame(mode, Duration::from_millis(step * 250), period);

                zoom = zoom.min(frame.zoom);
                furthest = furthest.max(frame.pan_x.abs()).max(frame.pan_y.abs());
                assert!(frame.pan_x.abs() <= 1.0, "{mode:?} pans past the margin");
                assert!(frame.pan_y.abs() <= 1.0, "{mode:?} pans past the margin");
            }

            assert!(zoom >= 1.0 + KEN_BURNS_ZOOM, "{mode:?} does not zoom in");
            assert!(furthest > 0.5, "{mode:?} barely moves");
        }
    }

    #[test]
    fn a_pan_offset_is_the_spare_room_between_the_edges() {
        // A 1.12 zoom leaves 6% of the view on each side.
        assert!((pan_offset(1.0, 1.12, 1000.0) - 60.0).abs() < 1e-9);
        assert!(pan_offset(0.0, 1.12, 1000.0).abs() < 1e-9);
        // A pan can never ask for more than that room.
        assert!((pan_offset(4.0, 1.12, 1000.0) - 60.0).abs() < 1e-9);
        // No zoom, no room.
        assert_eq!(pan_offset(1.0, 1.0, 1000.0), 0.0);
    }

    #[test]
    fn a_sequential_rotation_wraps_and_a_shuffle_never_repeats() {
        assert_eq!(next_index(4, 3, false, &mut 0), 0);
        assert_eq!(next_index(1, 0, false, &mut 0), 0);

        let mut state = 0x1234_5678_9abc_def0;

        for current in 0..4 {
            let next = next_index(4, current, true, &mut state);

            assert_ne!(next, current);
            assert!(next < 4);
        }
    }
}
