//! Where everything in a graphic is, as SVG.

use std::fmt::Write as _;

use campaigen_worker_api::graphics::{Graphic, Labelled};

use crate::{MOVING_MS, Shape, text_width};

const GROUND: &str = "#14161f";
const TEXT: &str = "#f4f4f0";
const QUIET: &str = "#a3a8bd";
const ACCENT: &str = "#7c94f5";

const REGULAR: u32 = 400;
const BOLD: u32 = 600;

/// How far apart two lines of a text are, in sizes of its letters.
const LINE_HEIGHT: f32 = 1.2;

pub(crate) fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// How far a movement that takes `of_ms` from `from_ms` on has come, from 0
/// to 1, slowing down towards its end.
fn eased(at_ms: u32, from_ms: u32, of_ms: u32) -> f32 {
    #[expect(clippy::cast_precision_loss, reason = "it is some seconds at most")]
    let part = at_ms.saturating_sub(from_ms).min(of_ms) as f32 / of_ms as f32;
    1.0 - (1.0 - part).powi(3)
}

/// The area things are put in, below the title.
#[derive(Clone, Copy)]
struct Area {
    left: f32,
    top: f32,
    width: f32,
    height: f32,
}

/// An SVG being drawn.
struct Canvas {
    svg: String,
}

/// How a text is written.
#[derive(Clone, Copy)]
struct Style {
    weight: u32,
    color: &'static str,
    /// The size of its letters at most.
    size: f32,
    /// How many lines it is on at most.
    lines: usize,
}

impl Canvas {
    fn add(&mut self, element: std::fmt::Arguments<'_>) {
        self.svg
            .write_fmt(element)
            .expect("writing to a string does not fail");
    }

    /// The text in lines no wider than `width`, and the size of letters at
    /// which that is so: the style's, or as much smaller as it takes.
    fn fitted(text: &str, width: f32, style: Style) -> (Vec<String>, f32) {
        let mut size = style.size;
        loop {
            let lines = Self::wrapped(text, width, size, style.weight);
            let fits = lines.len() <= style.lines
                && lines
                    .iter()
                    .all(|line| text_width(line, style.weight) * size / 100.0 <= width);
            if fits || size < 12.0 {
                return (lines, size);
            }
            size *= 0.92;
        }
    }

    fn wrapped(text: &str, width: f32, size: f32, weight: u32) -> Vec<String> {
        let mut lines: Vec<String> = Vec::new();
        for word in text.split_whitespace() {
            if let Some(last) = lines.last_mut() {
                let longer = format!("{last} {word}");
                if text_width(&longer, weight) * size / 100.0 <= width {
                    *last = longer;
                    continue;
                }
            }
            lines.push(word.to_owned());
        }
        lines
    }

    /// Writes a text from `top` down, centred on `middle` or starting at
    /// `left`; returns where it ends.
    fn text(&mut self, text: &str, at: Anchor, top: f32, width: f32, style: Style) -> f32 {
        let (lines, size) = Self::fitted(text, width, style);
        let (x, anchor) = match at {
            Anchor::Left(x) => (x, "start"),
            Anchor::Middle(x) => (x, "middle"),
            Anchor::Right(x) => (x, "end"),
        };
        let mut bottom = top;
        for line in lines {
            // Letters stand a little above the bottom of their line.
            let base = bottom + size * 0.95;
            self.add(format_args!(
                r#"<text x="{x:.1}" y="{base:.1}" text-anchor="{anchor}" font-size="{size:.1}" font-weight="{}" fill="{}">{}</text>"#,
                style.weight,
                style.color,
                escaped(&line)
            ));
            bottom += size * LINE_HEIGHT;
        }
        bottom
    }
}

#[derive(Clone, Copy)]
enum Anchor {
    Left(f32),
    Middle(f32),
    Right(f32),
}

/// The graphic as it looks `at_ms` after it appeared.
pub(crate) fn svg(graphic: &Graphic, shape: Shape, at_ms: u32) -> String {
    let (width, height) = shape.size();
    let mut canvas = Canvas {
        svg: format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}"><rect width="{width}" height="{height}" fill="{GROUND}"/>"#
        ),
    };
    // On an upright picture the platforms put buttons and titles near the
    // top and the bottom.
    let area = match shape {
        Shape::Upright => Area {
            left: 90.0,
            top: 330.0,
            width: 900.0,
            height: 1_100.0,
        },
        Shape::Wide => Area {
            left: 200.0,
            top: 110.0,
            width: 1_520.0,
            height: 800.0,
        },
    };
    match graphic {
        Graphic::Title { title, subtitle } => titled(&mut canvas, area, title, subtitle, at_ms),
        Graphic::Change {
            title,
            from,
            to,
            unit,
        } => {
            let rest = headed(&mut canvas, area, title);
            change(&mut canvas, rest, (*from, *to), unit, at_ms);
        }
        Graphic::Comparison {
            title,
            values,
            unit,
        } => {
            let rest = headed(&mut canvas, area, title);
            comparison(&mut canvas, rest, values, unit, at_ms);
        }
        Graphic::Curve {
            title,
            values,
            unit,
        } => {
            let rest = headed(&mut canvas, area, title);
            curve(&mut canvas, rest, values, unit, at_ms);
        }
        Graphic::Steps { title, steps } => {
            let rest = headed(&mut canvas, area, title);
            chain(&mut canvas, rest, steps, at_ms);
        }
    }
    canvas.svg.push_str("</svg>");
    canvas.svg
}

/// Writes the title of a graphic, and returns the area below it.
fn headed(canvas: &mut Canvas, area: Area, title: &str) -> Area {
    let style = Style {
        weight: BOLD,
        color: TEXT,
        size: 72.0,
        lines: 2,
    };
    let bottom = canvas.text(title, Anchor::Left(area.left), area.top, area.width, style) + 60.0;
    Area {
        top: bottom,
        height: area.top + area.height - bottom,
        ..area
    }
}

fn titled(canvas: &mut Canvas, area: Area, title: &str, subtitle: &str, at_ms: u32) {
    let middle = area.left + area.width / 2.0;
    let large = Style {
        weight: BOLD,
        color: TEXT,
        size: 130.0,
        lines: 3,
    };
    let small = Style {
        weight: REGULAR,
        color: QUIET,
        size: 60.0,
        lines: 2,
    };
    let height_of = |text: &str, style: Style| {
        let (lines, size) = Canvas::fitted(text, area.width, style);
        lines.iter().map(|_| size * LINE_HEIGHT).sum::<f32>()
    };
    let height = height_of(title, large) + 40.0 + height_of(subtitle, small);
    let shown = eased(at_ms, 0, 600);
    let top = area.top + (area.height - height) / 2.0 + 40.0 * (1.0 - shown);
    canvas.add(format_args!(r#"<g opacity="{shown:.3}">"#));
    let below = canvas.text(title, Anchor::Middle(middle), top, area.width, large) + 40.0;
    canvas.add(format_args!("</g>"));
    canvas.add(format_args!(
        r#"<g opacity="{:.3}">"#,
        eased(at_ms, 400, 600)
    ));
    canvas.text(subtitle, Anchor::Middle(middle), below, area.width, small);
    canvas.add(format_args!("</g>"));
}

/// How many digits after the point a number is written with.
fn decimals(value: f64) -> usize {
    (0..2)
        .find(|digits| {
            let rounded: f64 = format!("{value:.digits$}")
                .parse()
                .expect("a number that was written is a number");
            (rounded - value).abs() < 1e-9 * value.abs().max(1.0)
        })
        .unwrap_or(2)
}

/// A number as people read it: thousands apart, and a real minus.
fn written(value: f64, decimals: usize) -> String {
    let plain = format!("{:.decimals$}", value.abs());
    let (whole, rest) = plain
        .split_once('.')
        .map_or((plain.as_str(), None), |(whole, rest)| (whole, Some(rest)));
    let mut number = String::new();
    for (place, digit) in whole.chars().enumerate() {
        if place > 0 && (whole.len() - place).is_multiple_of(3) && whole.len() > 4 {
            number.push('\u{a0}');
        }
        number.push(digit);
    }
    if let Some(rest) = rest {
        number.push('.');
        number.push_str(rest);
    }
    let is_zero = plain.chars().all(|letter| matches!(letter, '0' | '.'));
    if value < 0.0 && !is_zero {
        number.insert(0, '\u{2212}');
    }
    number
}

/// A number with its unit, which stands close when it is a sign.
fn measured(value: f64, decimals: usize, unit: &str) -> String {
    let unit = unit.trim();
    let gap = if unit.is_empty() || !unit.starts_with(char::is_alphanumeric) {
        ""
    } else {
        "\u{a0}"
    };
    format!("{}{gap}{unit}", written(value, decimals))
}

fn change(canvas: &mut Canvas, area: Area, (from, to): (f64, f64), unit: &str, at_ms: u32) {
    let digits = decimals(from).max(decimals(to));
    let now = from + (to - from) * f64::from(eased(at_ms, 300, MOVING_MS - 300));
    let small = Style {
        weight: REGULAR,
        color: QUIET,
        size: 70.0,
        lines: 1,
    };
    let large = Style {
        weight: BOLD,
        color: ACCENT,
        size: 240.0,
        lines: 1,
    };
    // As large as the wider of both numbers allows, so it does not jump.
    let widest = [from, to]
        .map(|value| measured(value, digits, unit))
        .into_iter()
        .max_by(|one, other| {
            let width = |text: &str| text_width(text, BOLD);
            width(one).total_cmp(&width(other))
        })
        .expect("there are two");
    let (_, size) = Canvas::fitted(&widest, area.width, large);
    let top = area.top + (area.height - size * LINE_HEIGHT - 110.0).max(0.0) / 2.0;
    let before = format!("From {}", measured(from, digits, unit));
    let below = canvas.text(&before, Anchor::Left(area.left), top, area.width, small) + 10.0;
    let style = Style { size, ..large };
    let now = measured(now, digits, unit);
    canvas.text(&now, Anchor::Left(area.left), below, area.width, style);
}

/// The digits after the point that all the values are written with.
fn digits_of(values: &[Labelled]) -> usize {
    values
        .iter()
        .map(|value| decimals(value.value))
        .max()
        .unwrap_or(0)
}

/// A value as a part of `whole`, which is not zero.
fn share(value: f64, whole: f64) -> f32 {
    #[expect(clippy::cast_possible_truncation, reason = "it is a share")]
    let share = (value / whole) as f32;
    share
}

#[expect(clippy::cast_precision_loss, reason = "there are a dozen at most")]
fn count(items: usize) -> f32 {
    items as f32
}

fn comparison(canvas: &mut Canvas, area: Area, values: &[Labelled], unit: &str, at_ms: u32) {
    let digits = digits_of(values);
    let most = values.iter().map(|value| value.value).fold(0.0, f64::max);
    let row = (area.height / count(values.len())).min(230.0);
    let text = (row * 0.27).min(56.0);
    let bar = row * 0.32;
    let grown = eased(at_ms, 200, MOVING_MS - 200);
    for (place, value) in values.iter().enumerate() {
        let top = area.top + row * count(place);
        let name = Style {
            weight: REGULAR,
            color: TEXT,
            size: text,
            lines: 1,
        };
        let number = Style {
            weight: BOLD,
            ..name
        };
        let amount = measured(value.value, digits, unit);
        let room = text_width(&amount, BOLD) * text / 100.0 + 40.0;
        canvas.text(
            &value.label,
            Anchor::Left(area.left),
            top,
            area.width - room,
            name,
        );
        canvas.text(
            &amount,
            Anchor::Right(area.left + area.width),
            top,
            area.width,
            number,
        );
        let part = if most > 0.0 {
            share(value.value, most)
        } else {
            0.0
        };
        let (left, y, width) = (area.left, top + text * LINE_HEIGHT + 8.0, area.width);
        canvas.add(format_args!(
            r##"<rect x="{left}" y="{y:.1}" width="{width}" height="{bar:.1}" rx="8" fill="#262a3a"/>"##
        ));
        let long = width * part * grown;
        if long >= 1.0 {
            canvas.add(format_args!(
                r#"<rect x="{left}" y="{y:.1}" width="{long:.1}" height="{bar:.1}" rx="8" fill="{ACCENT}"/>"#
            ));
        }
    }
}

fn curve(canvas: &mut Canvas, area: Area, values: &[Labelled], unit: &str, at_ms: u32) {
    let digits = digits_of(values);
    let least = values
        .iter()
        .map(|value| value.value)
        .fold(f64::INFINITY, f64::min);
    let most = values
        .iter()
        .map(|value| value.value)
        .fold(f64::NEG_INFINITY, f64::max);
    let text = 46.0;
    // Room for a number above the highest point and the names below.
    let top = area.top + text * 2.0;
    let bottom = area.top + area.height.min(area.width * 0.75) - text * 2.0;
    let step = area.width / count(values.len() - 1);
    let points: Vec<(f32, f32)> = values
        .iter()
        .enumerate()
        .map(|(place, value)| {
            let part = if most > least {
                share(value.value - least, most - least)
            } else {
                0.5
            };
            (
                area.left + step * count(place),
                bottom - (bottom - top) * part,
            )
        })
        .collect();
    let line = points
        .iter()
        .map(|(x, y)| format!("{x:.1},{y:.1}"))
        .collect::<Vec<_>>()
        .join(" ");
    let (left, right) = (area.left, area.left + area.width);
    canvas.add(format_args!(
        r##"<line x1="{left}" y1="{bottom:.1}" x2="{right}" y2="{bottom:.1}" stroke="#3a3f55" stroke-width="4"/>"##
    ));
    let seen = 40.0 + (area.width + 40.0) * eased(at_ms, 200, MOVING_MS - 200);
    canvas.add(format_args!(
        r#"<clipPath id="seen"><rect x="{:.1}" y="0" width="{seen:.1}" height="1920"/></clipPath><g clip-path="url(#seen)"><polyline points="{line}" fill="none" stroke="{ACCENT}" stroke-width="12" stroke-linejoin="round" stroke-linecap="round"/>"#,
        left - 40.0
    ));
    for (x, y) in &points {
        canvas.add(format_args!(
            r#"<circle cx="{x:.1}" cy="{y:.1}" r="14" fill="{TEXT}"/>"#
        ));
    }
    canvas.add(format_args!("</g>"));
    let ends = [
        (0, Anchor::Left(left)),
        (values.len() - 1, Anchor::Right(right)),
    ];
    let half = area.width / 2.0 - 20.0;
    for (place, anchor) in ends {
        let name = Style {
            weight: REGULAR,
            color: QUIET,
            size: text,
            lines: 2,
        };
        let number = Style {
            weight: BOLD,
            color: TEXT,
            size: text * 1.2,
            lines: 1,
        };
        let value = &values[place];
        canvas.text(&value.label, anchor, bottom + 24.0, half, name);
        // The last number comes with its point.
        let shown = if place == 0 {
            1.0
        } else {
            eased(at_ms, MOVING_MS - 400, 400)
        };
        canvas.add(format_args!(r#"<g opacity="{shown:.3}">"#));
        let above = points[place].1 - text * 1.2 * LINE_HEIGHT - 24.0;
        let amount = measured(value.value, digits, unit);
        canvas.text(&amount, anchor, above, half, number);
        canvas.add(format_args!("</g>"));
    }
}

fn chain(canvas: &mut Canvas, area: Area, steps: &[String], at_ms: u32) {
    let rows = count(steps.len());
    let gap = (area.height * 0.32 / rows).clamp(36.0, 70.0);
    let tall = ((area.height - gap * (rows - 1.0)) / rows).min(190.0);
    let each = MOVING_MS / u32::try_from(steps.len()).expect("there are five at most");
    let (left, width) = (area.left, area.width);
    let mut starts = 0;
    for (place, step) in steps.iter().enumerate() {
        let top = area.top + (tall + gap) * count(place);
        let shown = eased(at_ms, starts, each);
        starts += each;
        canvas.add(format_args!(r#"<g opacity="{shown:.3}">"#));
        if place > 0 {
            let middle = left + 60.0;
            let (from, to) = (top - gap + 6.0, top - 8.0);
            canvas.add(format_args!(
                r#"<path d="M{middle} {from:.1} V{to:.1} M{:.1} {:.1} L{middle} {to:.1} L{:.1} {:.1}" fill="none" stroke="{QUIET}" stroke-width="6" stroke-linecap="round" stroke-linejoin="round"/>"#,
                middle - 12.0,
                to - 12.0,
                middle + 12.0,
                to - 12.0
            ));
        }
        let last = place + 1 == steps.len();
        let (fill, color) = if last {
            (ACCENT, GROUND)
        } else {
            ("#262a3a", TEXT)
        };
        canvas.add(format_args!(
            r#"<rect x="{left}" y="{top:.1}" width="{width}" height="{tall:.1}" rx="16" fill="{fill}"/>"#
        ));
        let style = Style {
            weight: BOLD,
            color,
            size: (tall * 0.36).min(56.0),
            lines: 2,
        };
        let (lines, size) = Canvas::fitted(step, width - 80.0, style);
        let high = count(lines.len()) * size * LINE_HEIGHT;
        let inner = top + (tall - high) / 2.0;
        canvas.text(step, Anchor::Left(left + 40.0), inner, width - 80.0, style);
        canvas.add(format_args!("</g>"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_written_as_people_read_them() {
        for (value, unit, wanted) in [
            (900.0, "hp", "900\u{a0}hp"),
            (1_234.0, "", "1234"),
            (1_234_567.0, "views", "1\u{a0}234\u{a0}567\u{a0}views"),
            (12.5, "%", "12.5%"),
            (-3.25, "", "\u{2212}3.25"),
            (0.1, "", "0.1"),
            (2.0 / 3.0, "", "0.67"),
        ] {
            assert_eq!(measured(value, decimals(value), unit), wanted);
        }
        // On its way to a negative number, nothing is not less than nothing.
        assert_eq!(written(-0.2, 0), "0");
    }

    #[test]
    fn a_movement_starts_at_its_time_and_ends_whole() {
        let close = |one: f32, other: f32| (one - other).abs() < 1e-6;

        assert!(close(eased(0, 300, 1_000), 0.0));
        assert!(close(eased(300, 300, 1_000), 0.0));
        assert!(eased(800, 300, 1_000) > 0.5);
        assert!(close(eased(1_300, 300, 1_000), 1.0));
        assert!(close(eased(u32::MAX, 300, 1_000), 1.0));
    }
}
