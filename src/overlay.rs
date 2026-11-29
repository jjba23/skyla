// Skýla -- a standalone wallpaper engine for GTK4 Wayland desktops
//
// SPDX-License-Identifier: MIT
// Copyright © Josep Bigorra <jjbigorra@gmail.com>

//! The transition overlay: what the wallpaper draws *around* a change.
//!
//! A wallpaper changes on its own schedule, in the corner of the screen nobody
//! is looking at.  The overlay is the small piece of theatre that says one is
//! arriving: an outline that traces itself around the edges of the window, a
//! light that runs around the frame, a set of corner brackets, and — if asked
//! for — the name of the picture in a corner while the transition runs.
//!
//! Like [`crate::wallpaper`], this is data only: `overlay_rects` turns a
//! progress into a list of coloured rectangles, and the widget paints them.  No
//! GTK, so the geometry can be tested without a compositor.

use std::fmt;
use std::path::Path;

use crate::wallpaper::ease;

/// The outline drawn while a transition runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Overlay {
    /// Draw nothing: the wallpaper changes with no theatre at all.
    #[default]
    None,
    /// A rectangle that draws itself on, edge by edge, and fades away.
    Frame,
    /// A frame that stays, with a light running around it.
    Trace,
    /// Four corner brackets, growing out of the corners.
    Corners,
}

impl Overlay {
    pub const ALL: [Overlay; 4] = [
        Overlay::None,
        Overlay::Frame,
        Overlay::Trace,
        Overlay::Corners,
    ];

    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();

        if text.eq_ignore_ascii_case("off") {
            return Some(Overlay::None);
        }

        Self::ALL
            .into_iter()
            .find(|overlay| overlay.name().eq_ignore_ascii_case(text))
    }

    pub fn name(self) -> &'static str {
        match self {
            Overlay::None => "none",
            Overlay::Frame => "frame",
            Overlay::Trace => "trace",
            Overlay::Corners => "corners",
        }
    }

    pub fn names() -> Vec<&'static str> {
        Self::ALL.into_iter().map(Overlay::name).collect()
    }

    pub fn is_enabled(self) -> bool {
        self != Overlay::None
    }
}

/// Which corner the name of the arriving picture is written in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CaptionPosition {
    TopLeft,
    TopRight,
    #[default]
    BottomLeft,
    BottomRight,
}

impl CaptionPosition {
    pub const ALL: [CaptionPosition; 4] = [
        CaptionPosition::TopLeft,
        CaptionPosition::TopRight,
        CaptionPosition::BottomLeft,
        CaptionPosition::BottomRight,
    ];

    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();

        Self::ALL
            .into_iter()
            .find(|position| position.name().eq_ignore_ascii_case(text))
    }

    pub fn name(self) -> &'static str {
        match self {
            CaptionPosition::TopLeft => "top-left",
            CaptionPosition::TopRight => "top-right",
            CaptionPosition::BottomLeft => "bottom-left",
            CaptionPosition::BottomRight => "bottom-right",
        }
    }

    pub fn names() -> Vec<&'static str> {
        Self::ALL.into_iter().map(CaptionPosition::name).collect()
    }
}

/// A colour, as an overlay and a caption spell it.
///
/// Written in a settings file as `"#ffd166"`, `"#fc0"` or a name such as
/// `"white"`; read here once, so a typo is one clear error instead of a
/// wallpaper that quietly paints black.
#[derive(Clone, Copy, PartialEq)]
pub struct Colour {
    pub red: f64,
    pub green: f64,
    pub blue: f64,
    pub alpha: f64,
}

impl Default for Colour {
    fn default() -> Self {
        Colour::WHITE
    }
}

impl Colour {
    pub const WHITE: Colour = Colour {
        red: 1.0,
        green: 1.0,
        blue: 1.0,
        alpha: 1.0,
    };

    pub const BLACK: Colour = Colour {
        red: 0.0,
        green: 0.0,
        blue: 0.0,
        alpha: 1.0,
    };

    /// The names a settings file may use instead of a hex triplet.
    pub const NAMES: [(&'static str, Colour); 18] = [
        ("white", Colour::WHITE),
        ("black", Colour::BLACK),
        (
            "red",
            Colour {
                red: 0.94,
                green: 0.24,
                blue: 0.28,
                alpha: 1.0,
            },
        ),
        (
            "orange",
            Colour {
                red: 0.98,
                green: 0.58,
                blue: 0.20,
                alpha: 1.0,
            },
        ),
        (
            "gold",
            Colour {
                red: 1.0,
                green: 0.83,
                blue: 0.40,
                alpha: 1.0,
            },
        ),
        (
            "yellow",
            Colour {
                red: 1.0,
                green: 0.92,
                blue: 0.30,
                alpha: 1.0,
            },
        ),
        (
            "green",
            Colour {
                red: 0.35,
                green: 0.85,
                blue: 0.50,
                alpha: 1.0,
            },
        ),
        (
            "teal",
            Colour {
                red: 0.30,
                green: 0.85,
                blue: 0.80,
                alpha: 1.0,
            },
        ),
        (
            "cyan",
            Colour {
                red: 0.35,
                green: 0.90,
                blue: 1.0,
                alpha: 1.0,
            },
        ),
        (
            "sky",
            Colour {
                red: 0.55,
                green: 0.80,
                blue: 1.0,
                alpha: 1.0,
            },
        ),
        (
            "blue",
            Colour {
                red: 0.40,
                green: 0.62,
                blue: 0.98,
                alpha: 1.0,
            },
        ),
        (
            "purple",
            Colour {
                red: 0.72,
                green: 0.52,
                blue: 0.98,
                alpha: 1.0,
            },
        ),
        (
            "pink",
            Colour {
                red: 1.0,
                green: 0.62,
                blue: 0.80,
                alpha: 1.0,
            },
        ),
        (
            "silver",
            Colour {
                red: 0.80,
                green: 0.82,
                blue: 0.85,
                alpha: 1.0,
            },
        ),
        (
            "grey",
            Colour {
                red: 0.55,
                green: 0.57,
                blue: 0.60,
                alpha: 1.0,
            },
        ),
        (
            "slate",
            Colour {
                red: 0.38,
                green: 0.42,
                blue: 0.48,
                alpha: 1.0,
            },
        ),
        (
            "red-orange",
            Colour {
                red: 1.0,
                green: 0.42,
                blue: 0.26,
                alpha: 1.0,
            },
        ),
        (
            "transparent",
            Colour {
                red: 1.0,
                green: 1.0,
                blue: 1.0,
                alpha: 0.0,
            },
        ),
    ];

    /// `#rgb`, `#rrggbb`, `#rrggbbaa`, or one of [`Colour::NAMES`].
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();

        if let Some(hex) = text.strip_prefix('#') {
            return Self::from_hex(hex);
        }

        let mut lowered = text.to_ascii_lowercase();

        // Both spellings of grey are the same colour, and "gray" is the one
        // more people type.
        if lowered == "gray" {
            lowered = "grey".to_owned();
        }

        Self::NAMES
            .iter()
            .find(|(name, _)| *name == lowered.as_str())
            .map(|(_, colour)| *colour)
    }

    fn from_hex(hex: &str) -> Option<Self> {
        let digits = |text: &str| u8::from_str_radix(text, 16).ok();

        let (red, green, blue, alpha) = match hex.len() {
            3 => {
                let mut parts = [0u8; 4];

                for (index, character) in hex.chars().enumerate() {
                    let value = digits(&character.to_string())?;

                    parts[index] = value * 16 + value;
                }

                (parts[0], parts[1], parts[2], 255)
            }
            6 | 8 => {
                let mut parts = [0u8; 4];

                parts[3] = 255;

                for (index, chunk) in hex.as_bytes().chunks(2).enumerate() {
                    parts[index] = digits(std::str::from_utf8(chunk).ok()?)?;
                }

                (parts[0], parts[1], parts[2], parts[3])
            }
            _ => return None,
        };

        Some(Colour {
            red: f64::from(red) / 255.0,
            green: f64::from(green) / 255.0,
            blue: f64::from(blue) / 255.0,
            alpha: f64::from(alpha) / 255.0,
        })
    }

    /// The colour as `#rrggbb` (or `#rrggbbaa` when it is not opaque), which is
    /// how `--print-config` writes it back.
    pub fn hex(self) -> String {
        let channel = |value: f64| (value.clamp(0.0, 1.0) * 255.0).round() as u8;

        if (self.alpha - 1.0).abs() < f64::EPSILON {
            format!(
                "#{:02x}{:02x}{:02x}",
                channel(self.red),
                channel(self.green),
                channel(self.blue)
            )
        } else {
            format!(
                "#{:02x}{:02x}{:02x}{:02x}",
                channel(self.red),
                channel(self.green),
                channel(self.blue),
                channel(self.alpha)
            )
        }
    }
}

impl fmt::Display for Colour {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.hex())
    }
}

/// `--print-config` writes a colour as the hex string a settings file would
/// have used, so the printed configuration can be pasted back into one.
impl fmt::Debug for Colour {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.hex())
    }
}

/// One filled rectangle of an overlay, in view coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OverlayRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// The multiplication of the overlay's own alpha and the animation's.
    pub alpha: f64,
}

/// How long the outline takes to draw itself on, as a fraction of the
/// transition.
const DRAW_ON_END: f64 = 0.45;
/// The share of the perimeter the light of a `trace` covers behind its head.
const TRACE_TAIL: f64 = 0.28;
/// How many pieces the light of a `trace` is drawn as: enough for a gradient,
/// few enough that a wallpaper spends nothing on it.
const TRACE_STEPS: usize = 16;
/// The arm length of a corner bracket, as a fraction of the shorter side.
const CORNER_ARM: f64 = 0.08;
/// The width of the outline, when a settings file asks for something unusable.
pub const DEFAULT_OVERLAY_WIDTH: f64 = 3.0;
/// The largest outline a settings file may ask for, in pixels.
pub const MAX_OVERLAY_WIDTH: f64 = 64.0;

/// How visible the overlay is at `progress`: drawn in quickly, held, and gone
/// by the time the transition is.
pub fn overlay_alpha(progress: f64) -> f64 {
    let t = progress.clamp(0.0, 1.0);

    if t <= 0.0 {
        0.0
    } else if t < 0.08 {
        t / 0.08
    } else if t <= 0.72 {
        1.0
    } else {
        ((1.0 - t) / 0.28).clamp(0.0, 1.0)
    }
}

/// How visible the caption is at `progress`.
pub fn caption_alpha(progress: f64) -> f64 {
    let t = progress.clamp(0.0, 1.0);

    if t <= 0.0 {
        0.0
    } else if t < 0.15 {
        t / 0.15
    } else if t <= 0.75 {
        1.0
    } else {
        ((1.0 - t) / 0.25).clamp(0.0, 1.0)
    }
}

/// Every rectangle an overlay paints at `progress`.
///
/// `line` is the outline's width in pixels.  The outline is inset by half of
/// it, so a stroke on the very edge of an output is still fully inside the
/// surface the compositor gave us.
pub fn overlay_rects(
    overlay: Overlay,
    progress: f64,
    view_width: f64,
    view_height: f64,
    line: f64,
) -> Vec<OverlayRect> {
    let t = progress.clamp(0.0, 1.0);
    let mut rects = Vec::new();

    if !overlay.is_enabled() || view_width < 8.0 || view_height < 8.0 {
        return rects;
    }

    let alpha = overlay_alpha(t);

    if alpha <= 0.0 {
        return rects;
    }

    let line = line.clamp(1.0, MAX_OVERLAY_WIDTH);
    let inset = line / 2.0 + 2.0;
    let x = inset;
    let y = inset;
    let width = view_width - 2.0 * inset;
    let height = view_height - 2.0 * inset;

    if width <= 0.0 || height <= 0.0 {
        return rects;
    }

    let perimeter = 2.0 * (width + height);
    let draw_on = ease(t / DRAW_ON_END).clamp(0.0, 1.0);

    let bounds = Inset {
        x,
        y,
        width,
        height,
    };

    match overlay {
        Overlay::None => {}
        Overlay::Frame => {
            segment_rects(&mut rects, bounds, 0.0, draw_on * perimeter, line, alpha);
        }
        Overlay::Trace => {
            // The frame stays, faintly, and a light runs around it once.
            segment_rects(&mut rects, bounds, 0.0, perimeter, line, alpha * 0.22);

            let head = draw_on * perimeter;
            let tail = TRACE_TAIL * perimeter;
            let step = tail / TRACE_STEPS as f64;

            for index in 0..TRACE_STEPS {
                let from = (head - tail + step * index as f64).rem_euclid(perimeter);
                let to = from + step;
                let bright = alpha * (index as f64 + 1.0) / TRACE_STEPS as f64;

                if to <= perimeter {
                    segment_rects(&mut rects, bounds, from, to, line, bright);
                } else {
                    segment_rects(&mut rects, bounds, from, perimeter, line, bright);
                    segment_rects(&mut rects, bounds, 0.0, to - perimeter, line, bright);
                }
            }
        }
        Overlay::Corners => {
            let arm = (CORNER_ARM * width.min(height)).max(line * 3.0) * draw_on;
            let half = line / 2.0;

            // (corner, which way its arms grow)
            let corners = [
                (x, y, 1.0, 1.0),
                (x + width, y, -1.0, 1.0),
                (x, y + height, 1.0, -1.0),
                (x + width, y + height, -1.0, -1.0),
            ];

            for (corner_x, corner_y, horizontal_direction, vertical_direction) in corners {
                let arm_x = if horizontal_direction > 0.0 {
                    corner_x
                } else {
                    corner_x - arm
                };
                let arm_y = if vertical_direction > 0.0 {
                    corner_y
                } else {
                    corner_y - arm
                };

                rects.push(OverlayRect {
                    x: arm_x,
                    y: corner_y - half,
                    width: arm,
                    height: line,
                    alpha,
                });
                rects.push(OverlayRect {
                    x: corner_x - half,
                    y: arm_y,
                    width: line,
                    height: arm,
                    alpha,
                });
            }
        }
    }

    rects
}

/// The rectangle an overlay's outline is drawn inside, once per view.
#[derive(Debug, Clone, Copy)]
struct Inset {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

/// Append the pieces of a rectangle's perimeter between two distances along it.
///
/// Distances start at the top-left corner and run clockwise; a range that
/// crosses a corner becomes more than one rectangle, which is what turns the
/// frame into something that can draw itself on.
fn segment_rects(
    rects: &mut Vec<OverlayRect>,
    bounds: Inset,
    start: f64,
    end: f64,
    line: f64,
    alpha: f64,
) {
    if alpha <= 0.0 || end <= start {
        return;
    }

    let Inset {
        x,
        y,
        width,
        height,
    } = bounds;
    let half = line / 2.0;
    // (distance the edge starts at, edge length, horizontal?, where it sits)
    let edges = [
        (0.0, width, true, y),
        (width, height, false, x + width),
        (width + height, width, true, y + height),
        (2.0 * width + height, height, false, x),
    ];

    for (edge_start, edge_length, horizontal, fixed) in edges {
        let from = start.max(edge_start);
        let to = end.min(edge_start + edge_length);

        if to <= from {
            continue;
        }

        let offset = from - edge_start;
        let length = to - from;

        if horizontal {
            rects.push(OverlayRect {
                x: x + offset,
                y: fixed - half,
                width: length,
                height: line,
                alpha,
            });
        } else {
            rects.push(OverlayRect {
                x: fixed - half,
                y: y + offset,
                width: line,
                height: length,
                alpha,
            });
        }
    }
}

/// The name a caption shows for a wallpaper.
///
/// Its file's own name without the extension, and the directory it lives in —
/// two collections both holding a `01.png` should not look alike — with the
/// underscores and hyphens files are named with turned into spaces.
pub fn caption_for(path: &Path) -> String {
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();

    match path.parent().and_then(|parent| parent.file_name()) {
        Some(directory) => format!(
            "{} — {}",
            pretty_name(&stem),
            pretty_name(&directory.to_string_lossy())
        ),
        None => pretty_name(&stem),
    }
}

fn pretty_name(name: &str) -> String {
    name.replace(['_', '-'], " ")
}

/// Where the top-left corner of a caption of `text_width` × `text_height` goes.
pub fn caption_anchor(
    position: CaptionPosition,
    view_width: f64,
    view_height: f64,
    text_width: f64,
    text_height: f64,
    margin: f64,
) -> (f64, f64) {
    let right = view_width - text_width - margin;
    let bottom = view_height - text_height - margin;

    match position {
        CaptionPosition::TopLeft => (margin, margin),
        CaptionPosition::TopRight => (right.max(margin), margin),
        CaptionPosition::BottomLeft => (margin, bottom.max(margin)),
        CaptionPosition::BottomRight => (right.max(margin), bottom.max(margin)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_overlay_and_caption_name_round_trips() {
        for overlay in Overlay::ALL {
            assert_eq!(Overlay::parse(overlay.name()), Some(overlay));
        }

        for position in CaptionPosition::ALL {
            assert_eq!(CaptionPosition::parse(position.name()), Some(position));
        }

        assert_eq!(Overlay::parse("off"), Some(Overlay::None));
        assert_eq!(Overlay::parse("glitter"), None);
    }

    #[test]
    fn colours_are_read_from_hex_and_names() {
        let gold = Colour::parse("#ffd166").expect("a hex colour");

        assert_eq!(Colour::parse("white"), Some(Colour::WHITE));
        assert_eq!(Colour::parse("  White "), Some(Colour::WHITE));
        assert_eq!(Colour::parse("#fff"), Some(Colour::WHITE));
        assert_eq!(Colour::parse("#000"), Some(Colour::BLACK));
        assert_eq!(gold.hex(), "#ffd166");
        assert_eq!(Colour::parse(&gold.hex()), Some(gold));

        let translucent = Colour::parse("#ffffff80").expect("a colour with alpha");

        assert!((translucent.alpha - 128.0 / 255.0).abs() < 1e-9);
        assert_eq!(translucent.hex(), "#ffffff80");

        assert_eq!(Colour::parse("transparent").map(|c| c.alpha), Some(0.0));
        assert_eq!(Colour::parse("#ff"), None);
        assert_eq!(Colour::parse("#gggggg"), None);
        assert_eq!(Colour::parse("chartreuse"), None);
        assert_eq!(Colour::parse(""), None);
    }

    #[test]
    fn nothing_is_drawn_without_an_overlay() {
        assert!(overlay_rects(Overlay::None, 0.5, 1920.0, 1080.0, 3.0).is_empty());
        assert!(
            overlay_rects(Overlay::Frame, 0.0, 1920.0, 1080.0, 3.0).is_empty(),
            "a frame at the very start has not been drawn yet"
        );
        assert!(overlay_rects(Overlay::Frame, 0.5, 4.0, 4.0, 3.0).is_empty());
    }

    #[test]
    fn a_frame_draws_itself_on_and_covers_the_whole_perimeter() {
        let start = overlay_rects(Overlay::Frame, 0.02, 1000.0, 600.0, 4.0);
        let quarter = overlay_rects(Overlay::Frame, 0.2, 1000.0, 600.0, 4.0);
        let done = overlay_rects(Overlay::Frame, 0.6, 1000.0, 600.0, 4.0);

        assert_eq!(start.len(), 1, "only the top edge has begun");
        assert_eq!(quarter.len(), 2, "the top edge and part of the right");
        assert_eq!(done.len(), 4, "all four edges");

        // The finished frame is inset by half the line, so it stays inside.
        let top = done
            .iter()
            .find(|rect| rect.height == 4.0)
            .expect("a horizontal edge");

        assert!((top.y - 0.0).abs() < 4.0);

        // Every rectangle of a full frame has the same alpha: the outline is
        // one shape, not a gradient.
        let alphas: Vec<f64> = done.iter().map(|rect| rect.alpha).collect();

        assert!(alphas.windows(2).all(|pair| pair[0] == pair[1]));

        // And it is gone by the end of the transition.
        assert!(overlay_rects(Overlay::Frame, 1.0, 1000.0, 600.0, 4.0).is_empty());
    }

    #[test]
    fn a_trace_light_travels_around_the_frame() {
        let early = overlay_rects(Overlay::Trace, 0.3, 1000.0, 600.0, 3.0);
        let later = overlay_rects(Overlay::Trace, 0.6, 1000.0, 600.0, 3.0);

        // A faint frame plus the pieces of the light.
        assert!(early.len() > 4, "the trace draws the frame and a light");
        // The number of pieces only varies where the light wraps around the
        // starting corner, which splits one piece into two.
        assert!(
            (early.len() as i64 - later.len() as i64).abs() <= 2,
            "the light does not grow"
        );

        let brightest = |rects: &[OverlayRect]| -> OverlayRect {
            *rects
                .iter()
                .max_by(|left, right| left.alpha.total_cmp(&right.alpha))
                .expect("a light")
        };

        let head = |rects: &[OverlayRect]| -> (f64, f64) {
            let rect = brightest(rects);

            (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0)
        };

        assert_ne!(head(&early), head(&later), "the head has moved");
    }

    #[test]
    fn corner_brackets_grow_from_their_corners() {
        let small = overlay_rects(Overlay::Corners, 0.05, 1000.0, 600.0, 3.0);
        let grown = overlay_rects(Overlay::Corners, 0.4, 1000.0, 600.0, 3.0);

        assert_eq!(grown.len(), 8, "two arms for each of four corners");

        let arm = |rects: &[OverlayRect]| -> f64 {
            rects
                .iter()
                .map(|rect| rect.width.max(rect.height))
                .fold(0.0, f64::max)
        };

        assert!(arm(&grown) > arm(&small));

        // The bracket in the top-left corner starts at the inset corner.
        let first = grown
            .iter()
            .find(|rect| rect.height == 3.0)
            .expect("a horizontal arm");

        assert!(first.x < 100.0 && first.y < 100.0);
    }

    #[test]
    fn a_caption_names_the_file_and_the_collection_it_came_from() {
        assert_eq!(
            caption_for(Path::new("/home/you/Pictures/Wallpapers/night_sky.png")),
            "night sky — Wallpapers"
        );
        assert_eq!(
            caption_for(Path::new("/wallpapers/blue-hour.jpg")),
            "blue hour — wallpapers"
        );
        assert_eq!(caption_for(Path::new("night.png")), "night");
    }

    #[test]
    fn a_caption_fades_in_and_out_and_stays_in_its_corner() {
        assert_eq!(caption_alpha(0.0), 0.0);
        assert_eq!(caption_alpha(0.4), 1.0);
        assert_eq!(caption_alpha(1.0), 0.0);

        let (x, y) = caption_anchor(CaptionPosition::TopLeft, 1000.0, 600.0, 200.0, 40.0, 50.0);

        assert_eq!((x, y), (50.0, 50.0));

        let (x, y) = caption_anchor(
            CaptionPosition::BottomRight,
            1000.0,
            600.0,
            200.0,
            40.0,
            50.0,
        );

        assert_eq!((x, y), (750.0, 510.0));

        // A caption wider than the view still starts at the margin.
        let (x, _) = caption_anchor(CaptionPosition::TopRight, 300.0, 600.0, 400.0, 40.0, 50.0);

        assert_eq!(x, 50.0);
    }
}
