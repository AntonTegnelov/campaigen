//! Every graphic stays on its picture, whatever is written in it, and moves
//! until it stands still.

use campaigen_graphics::{MOVING_MS, Picture, Shape, paint, unwritable};
use campaigen_worker_api::graphics::{Graphic, Labelled, MAX_LABEL_CHARS, MAX_UNIT_CHARS};

fn labelled(label: &str, value: f64) -> Labelled {
    Labelled {
        label: label.to_owned(),
        value,
    }
}

/// Each kind with as much in it as fits, and with little.
fn all_kinds() -> Vec<Graphic> {
    let long = "Wide words MMMM <b>&amp;".repeat(4)[..MAX_LABEL_CHARS].to_owned();
    let unbroken = "W".repeat(MAX_LABEL_CHARS);
    let unit = "W".repeat(MAX_UNIT_CHARS);
    let many = |count: usize| -> Vec<Labelled> {
        (0..count)
            .map(|place| labelled(&long, f64::from(u32::try_from(place).unwrap()) * 1e9))
            .collect()
    };
    vec![
        Graphic::Title {
            title: unbroken.clone(),
            subtitle: long.clone(),
        },
        Graphic::Title {
            title: "Two days".to_owned(),
            subtitle: String::new(),
        },
        Graphic::Change {
            title: long.clone(),
            from: -999_999_999_999.25,
            to: 0.0,
            unit: unit.clone(),
        },
        Graphic::Comparison {
            title: long.clone(),
            values: many(6),
            unit: unit.clone(),
        },
        Graphic::Comparison {
            title: "Nothing".to_owned(),
            values: vec![labelled("One", 0.0), labelled("Other", 0.0)],
            unit: String::new(),
        },
        Graphic::Curve {
            title: long.clone(),
            values: many(12),
            unit,
        },
        Graphic::Curve {
            title: "Flat".to_owned(),
            values: vec![labelled("One", 5.0), labelled("Other", 5.0)],
            unit: String::new(),
        },
        Graphic::Steps {
            title: long.clone(),
            steps: vec![
                long,
                unbroken.clone(),
                unbroken.clone(),
                unbroken.clone(),
                unbroken,
            ],
        },
    ]
}

/// Whether something else than the ground is at a place.
fn is_drawn(picture: &Picture, width: usize, x: usize, y: usize) -> bool {
    let at = (y * width + x) * 4;
    picture.rgba()[at..at + 3] != picture.rgba()[..3]
}

#[test]
fn whatever_is_written_stays_on_the_picture() {
    for shape in [Shape::Upright, Shape::Wide] {
        // A quarter of the size, to be quick.
        let (width, height) = shape.size();
        let (width, height) = ((width / 4) as usize, (height / 4) as usize);
        for graphic in all_kinds() {
            assert!(graphic.can_be_drawn(), "{graphic:?}");

            let picture = paint(&graphic, shape, MOVING_MS, u32::try_from(width).unwrap());

            let edge = 8;
            let over = (0..height).any(|y| {
                (0..width).any(|x| {
                    let at_edge = x < edge || x >= width - edge || y < edge || y >= height - edge;
                    at_edge && is_drawn(&picture, width, x, y)
                })
            });
            let drawn = (0..height).any(|y| (0..width).any(|x| is_drawn(&picture, width, x, y)));
            assert!(!over && drawn, "{shape:?} {graphic:?}");
        }
    }
}

#[test]
fn a_graphic_moves_and_then_stands_still() {
    for graphic in all_kinds() {
        let at = |ms| paint(&graphic, Shape::Wide, ms, 480).rgba().to_vec();

        assert_eq!(at(MOVING_MS), at(MOVING_MS + 5_000), "{graphic:?}");
    }
    let change = &all_kinds()[2];
    let start = paint(change, Shape::Wide, 0, 480);
    let end = paint(change, Shape::Wide, MOVING_MS, 480);
    assert_ne!(start.rgba(), end.rgba());
}

#[test]
fn a_picture_is_a_png_of_its_size() {
    let png = paint(&all_kinds()[1], Shape::Upright, MOVING_MS, 540).png();

    assert!(png.starts_with(b"\x89PNG"));
    let number = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
    assert_eq!((number(16), number(20)), (540, 960));
}

#[test]
fn letters_the_font_does_not_have_are_found() {
    let title = |title: &str| Graphic::Title {
        title: title.to_owned(),
        subtitle: String::new(),
    };

    assert_eq!(unwritable(&title("Två dagar: 50\u{a0}% – “klart”")), None);
    assert_eq!(unwritable(&title("Ready \u{1f3ae}")), Some('\u{1f3ae}'));
    assert_eq!(unwritable(&title("\u{958b}\u{767a}")), Some('\u{958b}'));
    assert_eq!(unwritable(&title("a\u{ffff}b")), Some('\u{ffff}'));
}

#[test]
fn a_number_on_its_way_never_leaves_the_room_it_ends_in() {
    let change = Graphic::Change {
        title: "Views".to_owned(),
        from: 100_000.0,
        to: 1_111_111.0,
        unit: "views".to_owned(),
    };
    let (width, height) = (480, 270);
    // The lowest row anything is drawn in, which is that of the number.
    let lowest = |ms| {
        let picture = paint(&change, Shape::Wide, ms, width);
        (0..height)
            .rev()
            .find(|y| (0..width as usize).any(|x| is_drawn(&picture, width as usize, x, *y)))
            .unwrap()
    };

    let end = lowest(MOVING_MS);
    for ms in (0..MOVING_MS).step_by(100) {
        assert!(lowest(ms).abs_diff(end) <= 1, "{ms}");
    }
}
