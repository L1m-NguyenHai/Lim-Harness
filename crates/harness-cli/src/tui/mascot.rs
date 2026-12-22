use ratatui::{
    style::{Color, Style},
    text::{Line, Span},
};

// Two pixel rows share one terminal cell. Every pose takes the same 11 × 4 cells.
const IDLE: [&[u8]; 8] = [
    b" o       o ",
    b"oo bbbbb oo",
    b" obbbbbbbo ",
    b"  bbebebb  ",
    b"  bbbobbb  ",
    b"  sbbbbbs  ",
    b"   sssss   ",
    b"           ",
];
const LISTEN: [&[u8]; 8] = [
    b"o         o",
    b" oo bbb oo ",
    b"  obbbbbo  ",
    b"  bbwbwbb  ",
    b"  bbbbbbb  ",
    b"  sbbobbs  ",
    b"   sssss   ",
    b"           ",
];
const HOP: [&[u8]; 8] = [
    b"  o     o  ",
    b" o bbbbb o ",
    b"oobbbbbbboo",
    b"  bbwbwbb  ",
    b"  bbbobbb  ",
    b"   sssss   ",
    b"           ",
    b"           ",
];
const APPROVAL: [&[u8]; 8] = [
    b" o   o   o ",
    b"oo bbbbb oo",
    b" obbbbbbbo ",
    b"  bbwbwbb  ",
    b"  booooob  ",
    b"  sbbbbbs  ",
    b"   sssss   ",
    b"           ",
];

pub(super) const WIDTH: u16 = 11;

/// Room for the mascot beside the chat without squeezing the text.
pub(super) fn fits(width: u16, height: u16) -> bool {
    width >= 90 && height >= 18
}

fn pixel(value: u8) -> Option<Color> {
    match value {
        b'b' => Some(Color::Rgb(102, 173, 250)),
        b's' => Some(Color::Rgb(55, 110, 177)),
        b'o' => Some(Color::Rgb(255, 163, 104)),
        b'e' => Some(Color::Rgb(20, 46, 79)),
        b'w' => Some(Color::Rgb(226, 243, 255)),
        _ => None,
    }
}

pub(super) fn draw(busy: bool, approval: bool, phase: bool, color: bool) -> Vec<Line<'static>> {
    if !color {
        let face = if approval {
            " O ! O "
        } else if busy && phase {
            " o ^ o "
        } else {
            " o . o "
        };
        return vec![
            Line::from(" /\\___/\\ "),
            Line::from(format!("( {face} )")),
            Line::from(" \\_____/ "),
        ];
    }
    let pose = if approval {
        &APPROVAL
    } else if busy && phase {
        &HOP
    } else if busy {
        &LISTEN
    } else {
        &IDLE
    };
    pose.chunks_exact(2)
        .map(|rows| {
            Line::from(
                rows[0]
                    .iter()
                    .zip(rows[1])
                    .map(|(&top, &bottom)| match (pixel(top), pixel(bottom)) {
                        (Some(top), Some(bottom)) => {
                            Span::styled("▀", Style::default().fg(top).bg(bottom))
                        }
                        (Some(top), None) => Span::styled("▀", Style::default().fg(top)),
                        (None, Some(bottom)) => Span::styled("▄", Style::default().fg(bottom)),
                        (None, None) => Span::raw(" "),
                    })
                    .collect::<Vec<_>>(),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn poses_keep_the_same_footprint_and_distinguish_approval() {
        for pixels in [IDLE, LISTEN, HOP, APPROVAL] {
            assert!(pixels.iter().all(|row| row.len() == 11));
        }
        assert_eq!(draw(false, false, false, true).len(), 4);
        assert_ne!(
            draw(true, false, false, true),
            draw(true, false, true, true)
        );
        assert_ne!(draw(true, false, true, true), draw(true, true, true, true));
        assert!(draw(false, true, false, false)
            .iter()
            .all(|line| line.width() <= 11));
    }
}
