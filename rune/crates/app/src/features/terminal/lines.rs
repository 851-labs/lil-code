//! Box drawing and block characters as shapes. A font's own glyphs leave gaps
//! between rows, because the grid's line height isn't the font's.

use rune::{Color, LineCap, Shape};

/// U+2500 to U+257F as two bits per arm: up, right, down, left from the lowest.
/// 1 is light, 2 heavy and 3 double. Zero is drawn another way.
const ARMS: [u8; 128] = [
    0x44, 0x88, 0x11, 0x22, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x14, 0x18, 0x24, 0x28,
    0x50, 0x90, 0x60, 0xa0, 0x05, 0x09, 0x06, 0x0a, 0x41, 0x81, 0x42, 0x82, 0x15, 0x19, 0x16, 0x25,
    0x26, 0x1a, 0x29, 0x2a, 0x51, 0x91, 0x52, 0x61, 0x62, 0x92, 0xa1, 0xa2, 0x54, 0x94, 0x58, 0x98,
    0x64, 0xa4, 0x68, 0xa8, 0x45, 0x85, 0x49, 0x89, 0x46, 0x86, 0x4a, 0x8a, 0x55, 0x95, 0x59, 0x99,
    0x56, 0x65, 0x66, 0x96, 0x5a, 0xa5, 0x69, 0x9a, 0xa9, 0xa6, 0x6a, 0xaa, 0x00, 0x00, 0x00, 0x00,
    0xcc, 0x33, 0x1c, 0x34, 0x3c, 0xd0, 0x70, 0xf0, 0x0d, 0x07, 0x0f, 0xc1, 0x43, 0xc3, 0x1d, 0x37,
    0x3f, 0xd1, 0x73, 0xf3, 0xdc, 0x74, 0xfc, 0xcd, 0x47, 0xcf, 0xdd, 0x77, 0xff, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x40, 0x01, 0x04, 0x10, 0x80, 0x02, 0x08, 0x20, 0x48, 0x21, 0x84, 0x12,
];

/// Quadrants of U+2596 to U+259F: upper left, upper right, lower left, lower right.
const QUADRANTS: [u8; 10] = [4, 8, 1, 13, 9, 7, 11, 2, 6, 14];

/// Where a cell is and how it's drawn. `px` is one device pixel in points.
pub struct Cell {
    pub x: f32,
    pub w: f32,
    pub h: f32,
    pub px: f32,
    pub color: Color,
}

/// Add `letter` to the shape. `None` leaves it to the font.
pub fn draw(shape: &mut Shape, letter: char, cell: &Cell) -> Option<()> {
    let add = |shape: &mut Shape, rect: [f32; 4], color: Color| {
        *shape = std::mem::take(shape).rect([cell.x + rect[0], rect[1], rect[2], rect[3]], color);
    };
    let Cell {
        w, h, px, color, ..
    } = *cell;
    let code = letter as u32;
    let snap = |points: f32| (points / px).round() * px;
    match code {
        0x2571..=0x2573 => {
            let thin = snap(1.0).max(px);
            let mut line = |from: [f32; 2], to: [f32; 2]| {
                let at = |p: [f32; 2]| [cell.x + p[0], p[1]];
                *shape = std::mem::take(shape).line(at(from), at(to), thin, LineCap::Butt, color);
            };
            if code != 0x2572 {
                line([0.0, h], [w, 0.0]);
            }
            if code != 0x2571 {
                line([0.0, 0.0], [w, h]);
            }
        }
        0x256d..=0x2570 => arc(shape, code, cell),
        0x2500..=0x257f => {
            let arms = *ARMS.get(code as usize - 0x2500)?;
            if arms == 0 {
                return None;
            }
            for rect in strokes(arms, w, h, px) {
                add(shape, rect, color);
            }
        }
        0x2580 => add(shape, [0.0, 0.0, w, snap(h / 2.0)], color),
        0x2581..=0x2588 => {
            let top = snap(h * (0x2588 - code) as f32 / 8.0);
            add(shape, [0.0, top, w, h - top], color);
        }
        0x2589..=0x258f => {
            let wide = snap(w * (0x2590 - code) as f32 / 8.0).max(px);
            add(shape, [0.0, 0.0, wide, h], color);
        }
        0x2590 => {
            let left = snap(w / 2.0);
            add(shape, [left, 0.0, w - left, h], color);
        }
        0x2591..=0x2593 => {
            let shade = (code - 0x2590) as f32 * 0.25;
            add(shape, [0.0, 0.0, w, h], color.alpha(color.a * shade));
        }
        0x2594 => add(shape, [0.0, 0.0, w, snap(h / 8.0).max(px)], color),
        0x2595 => {
            let wide = snap(w / 8.0).max(px);
            add(shape, [w - wide, 0.0, wide, h], color);
        }
        0x2596..=0x259f => {
            let (left, top) = (snap(w / 2.0), snap(h / 2.0));
            let parts = *QUADRANTS.get(code as usize - 0x2596)?;
            for (bit, rect) in [
                [0.0, 0.0, left, top],
                [left, 0.0, w - left, top],
                [0.0, top, left, h - top],
                [left, top, w - left, h - top],
            ]
            .into_iter()
            .enumerate()
            {
                if parts & (1 << bit) != 0 {
                    add(shape, rect, color);
                }
            }
        }
        _ => return None,
    }
    Some(())
}

/// A rounded corner that meets the straight light lines beside it.
fn arc(shape: &mut Shape, code: u32, cell: &Cell) {
    let Cell {
        w, h, px, color, ..
    } = *cell;
    let thin = px.max((1.0 / px).round() * px);
    let middle = |side: f32| ((side - thin) / 2.0 / px).floor() * px + thin / 2.0;
    let (cx, cy) = (middle(w), middle(h));
    // Which edges the corner joins.
    let (right, down) = match code {
        0x256d => (true, true),
        0x256e => (false, true),
        0x256f => (false, false),
        _ => (true, false),
    };
    let (ex, ey) = (if right { w } else { 0.0 }, if down { h } else { 0.0 });
    let radius = (w / 2.0).min(h / 2.0);
    let (sx, sy) = ((ex - cx).signum(), (ey - cy).signum());
    let mut points = vec![[cell.x + cx, ey]];
    for step in 0..=8 {
        let angle = std::f32::consts::FRAC_PI_2 * step as f32 / 8.0;
        points.push([
            cell.x + cx + sx * radius * (1.0 - angle.cos()),
            cy + sy * radius * (1.0 - angle.sin()),
        ]);
    }
    points.push([cell.x + ex, cy]);
    *shape = std::mem::take(shape).stroke_with(points, false, thin, LineCap::Butt, color);
}

/// The rectangles that make up straight arms from the edges to the center.
fn strokes(arms: u8, w: f32, h: f32, px: f32) -> Vec<[f32; 4]> {
    let arm = |index: u8| arms >> (index * 2) & 3;
    let light = px.max((1.0 / px).round() * px);
    let thick = |weight: u8| match weight {
        0 => 0.0,
        2 => light * 2.0,
        _ => light,
    };
    // The left or top edge of a centered line, on a whole pixel.
    let start = |side: f32, thick: f32| ((side - thick) / 2.0 / px).floor() * px;
    let mut out = vec![];
    for index in 0..4 {
        let weight = arm(index);
        if weight == 0 {
            continue;
        }
        let vertical = index % 2 == 0;
        let (length, breadth) = if vertical { (h, w) } else { (w, h) };
        let toward_start = index == 0 || index == 3;
        // The arms across this one: left and right of an upright, or up and down.
        let (before, after) = if vertical {
            (arm(3), arm(1))
        } else {
            (arm(0), arm(2))
        };
        let opposite = arm((index + 2) % 4);
        let across = before.max(after);
        let offsets: &[f32] = if weight == 3 { &[-1.0, 1.0] } else { &[0.0] };
        for &side in offsets {
            // How far past the center line this stroke reaches.
            let near = if side < 0.0 { before } else { after };
            let reach = match across {
                0 => light / 2.0,
                3 if weight == 3 && near == 3 => -light / 2.0,
                3 if weight == 3 => light * 1.5,
                3 if opposite != 0 => light / 2.0,
                3 if before == 3 && after == 3 => -light / 2.0,
                3 => light * 1.5,
                other => thick(other) / 2.0,
            };
            let width = thick(weight);
            let cross = start(breadth, width) + side * light;
            let center = start(length, light) + light / 2.0;
            let (from, to) = if toward_start {
                (0.0, center + reach)
            } else {
                (center - reach, length)
            };
            out.push(if vertical {
                [cross, from, width, to - from]
            } else {
                [from, cross, to - from, width]
            });
        }
    }
    out
}
