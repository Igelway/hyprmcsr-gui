//! The generated Toolscreen-style EyeZoom ruler overlay: one box per magnified
//! source column, alternating pink/light-blue, an absolute-distance label, and
//! a white centre line. Generated as an RGBA image of the pane's **target
//! size**, so it stays crisp at any (also non-integer) magnification. Pure CPU
//! code, kept out of the GL module so it can be unit-tested.

use crate::control::source_column;

/// Toolscreen's box height at 1080p: `fontSize * 1.2` with font size 42.
#[cfg(test)]
const BOX_HEIGHT_1080: i32 = 50;
/// Toolscreen fits the labels to `0.82 * min(column width, box height)`.
const LABEL_FIT: f32 = 0.82;
const GRID_1: [u8; 3] = [255, 182, 193]; // pink, even columns
const GRID_2: [u8; 3] = [173, 216, 230]; // light blue, odd columns
const LINE: [u8; 3] = [255, 255, 255];
const LABEL: [u8; 3] = [0, 0, 0];

/// 5x7 bitmap digits 0..9, one bit per pixel, MSB on the left.
const DIGITS: [[u8; 7]; 10] = [
    [
        0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
    ],
    [
        0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
    ],
    [
        0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111,
    ],
    [
        0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110,
    ],
    [
        0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
    ],
    [
        0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
    ],
    [
        0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
    ],
    [
        0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
    ],
    [
        0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
    ],
    [
        0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100,
    ],
];

/// One ruler box, in pane-target pixels, `x..right` exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RulerBox {
    /// Source column index, i.e. what Toolscreen calls `boxIndex`.
    pub index: i32,
    pub x: i32,
    pub right: i32,
    pub y: i32,
    pub h: i32,
    /// `abs(offset)` from the centre line, 1..=labels per side.
    pub label: u32,
    pub color: [u8; 3],
}

/// The ruler boxes for a pane of `size` pixels showing `src_w` source columns.
/// A box covers exactly the screen columns whose sampled source column is its
/// `index` (see [`source_column`]), so it sits on one magnified source pixel.
/// `box_height` is the control file's `overlayBoxHeight` (`50 * monitorH /
/// 1080`); it never exceeds the pane height.
pub fn boxes(size: [i32; 2], src_w: i32, overlay_width: i32, box_height: i32) -> Vec<RulerBox> {
    let (dst_w, dst_h) = (size[0], size[1]);
    if dst_w <= 0 || dst_h <= 0 || src_w < 2 {
        return Vec::new();
    }
    let labels_per_side = src_w / 2;
    let visible = overlay_width.clamp(1, labels_per_side);
    let first = labels_per_side - visible;
    let last = labels_per_side + visible - 1;

    // The screen-column span of every source column.
    let mut spans: Vec<Option<(i32, i32)>> = vec![None; src_w as usize];
    for x in 0..dst_w {
        let column = source_column(x, src_w, dst_w);
        if !(0..src_w).contains(&column) {
            continue;
        }
        match &mut spans[column as usize] {
            Some((_, end)) => *end = x + 1,
            slot @ None => *slot = Some((x, x + 1)),
        }
    }

    let h = box_height.max(1).min(dst_h);
    let y = (dst_h - h) / 2;
    (first..=last)
        .filter_map(|index| {
            let (x, right) = spans.get(index as usize).copied().flatten()?;
            let label = if index < labels_per_side {
                (labels_per_side - index) as u32
            } else {
                (index - labels_per_side + 1) as u32
            };
            let color = if index % 2 == 0 { GRID_1 } else { GRID_2 };
            Some(RulerBox {
                index,
                x,
                right,
                y,
                h,
                label,
                color,
            })
        })
        .collect()
}

/// The left edge of the 2 px white centre line (`panelW / 2`).
pub fn centre_line(size: [i32; 2]) -> i32 {
    size[0] / 2
}

/// The number of decimal digits of a label.
pub fn digit_count(value: u32) -> u32 {
    let mut digits = 1;
    let mut value = value;
    while value >= 10 {
        value /= 10;
        digits += 1;
    }
    digits
}

/// One shared glyph scale (Toolscreen's `fontSizeMode = Auto`), fitted to
/// `0.82 * min(column width, box height)` for the widest label. The 5x7 cells
/// are scaled anisotropically: two-digit labels stay the full height but get
/// narrower columns so they still fit one box.
pub fn glyph_scale(min_box_w: i32, box_h: i32, max_label: u32) -> (f32, f32) {
    let fit = LABEL_FIT * min_box_w.min(box_h).max(1) as f32;
    let scale_y = fit / 7.0;
    let units = 5.0 * digit_count(max_label) as f32 + (digit_count(max_label) - 1) as f32;
    let scale_x = (fit / units).min(scale_y);
    (scale_x.max(0.01), scale_y.max(0.01))
}

/// Renders the overlay as straight (unpremultiplied) RGBA, `size` pixels big.
pub fn render(size: [i32; 2], src_w: i32, overlay_width: i32, box_height: i32) -> Vec<u8> {
    let w = size[0].max(1);
    let h = size[1].max(1);
    let mut pixels = vec![0u8; (w as usize) * (h as usize) * 4];
    let boxes = boxes(size, src_w, overlay_width, box_height);
    for b in &boxes {
        fill(&mut pixels, w, h, (b.x, b.y, b.right, b.y + b.h), b.color);
    }
    if let Some(min_box_w) = boxes.iter().map(|b| b.right - b.x).min() {
        let box_h = boxes[0].h;
        let max_label = boxes.iter().map(|b| b.label).max().unwrap_or(1);
        let (scale_x, scale_y) = glyph_scale(min_box_w, box_h, max_label);
        for b in &boxes {
            draw_label(&mut pixels, w, h, b, scale_x, scale_y);
        }
    }
    let centre = centre_line(size);
    fill(&mut pixels, w, h, (centre, 0, centre + 2, h), LINE);
    pixels
}

fn fill(pixels: &mut [u8], w: i32, h: i32, area: (i32, i32, i32, i32), color: [u8; 3]) {
    let (x0, y0, x1, y1) = area;
    let x0 = x0.clamp(0, w);
    let x1 = x1.clamp(0, w);
    let y0 = y0.clamp(0, h);
    let y1 = y1.clamp(0, h);
    for y in y0..y1 {
        for x in x0..x1 {
            let at = ((y * w + x) * 4) as usize;
            pixels[at..at + 3].copy_from_slice(&color);
            pixels[at + 3] = 255;
        }
    }
}

fn draw_label(pixels: &mut [u8], w: i32, h: i32, b: &RulerBox, sx: f32, sy: f32) {
    let text = b.label.to_string();
    let digits = text.len() as i32;
    let units = 5 * digits + (digits - 1);
    let label_w = (units as f32 * sx).round() as i32;
    let label_h = (7.0 * sy).round() as i32;
    let x0 = b.x + (b.right - b.x - label_w) / 2;
    let y0 = b.y + (b.h - label_h) / 2;
    for (digit, ch) in text.chars().enumerate() {
        let Some(value) = ch.to_digit(10) else {
            continue;
        };
        for (row, bits) in DIGITS[value as usize].iter().enumerate() {
            for col in 0..5i32 {
                if bits & (1u8 << (4 - col)) == 0 {
                    continue;
                }
                let cell = digit as i32 * 6 + col;
                let cx0 = x0 + (cell as f32 * sx).round() as i32;
                let cx1 = x0 + ((cell + 1) as f32 * sx).round() as i32;
                let cy0 = y0 + (row as f32 * sy).round() as i32;
                let cy1 = y0 + ((row as f32 + 1.0) * sy).round() as i32;
                fill(
                    pixels,
                    w,
                    h,
                    (cx0, cy0, cx1.max(cx0 + 1), cy1.max(cy0 + 1)),
                    LABEL,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_eyezoom_panel_gets_one_box_per_labelled_column() {
        let boxes = boxes([616, 810], 30, 12, BOX_HEIGHT_1080);
        assert_eq!(boxes.len(), 24);
        assert_eq!(boxes[0].index, 3);
        assert_eq!(boxes[23].index, 26);
        // Labels mirror around the centre: 12..1 | 1..12.
        assert_eq!(boxes[0].label, 12);
        assert_eq!(boxes[11].label, 1);
        assert_eq!(boxes[12].label, 1);
        assert_eq!(boxes[23].label, 12);
        // A box is exactly the screen columns sampling one source column.
        assert_eq!((boxes[0].x, boxes[0].right), (62, 82));
        assert_eq!(source_column(boxes[0].right - 1, 30, 616), 3);
        assert_eq!(boxes[0].y, 380);
        assert_eq!(boxes[0].h, 50);
        // Even source columns pink, odd light blue.
        assert_eq!(boxes[0].color, GRID_2);
        assert_eq!(boxes[11].color, GRID_1);
        // The exact centre is the boundary between the two middle columns.
        assert_eq!((boxes[11].right, boxes[12].x), (308, 308));
        assert_eq!(centre_line([616, 810]), 308);
    }

    #[test]
    fn a_narrow_strip_uses_fewer_boxes() {
        let boxes = boxes([120, 40], 30, 4, BOX_HEIGHT_1080);
        assert_eq!(boxes.len(), 8);
        assert_eq!(boxes.first().unwrap().index, 11);
        assert_eq!(boxes.last().unwrap().index, 18);
        // The box shrinks to the pane height.
        assert_eq!(boxes[0].h, 40);
        assert_eq!(boxes[0].y, 0);
    }

    #[test]
    fn the_box_height_follows_the_monitor() {
        // 50 px at 1080p, rounded from `50 * monitorH / 1080`.
        let full_hd = boxes([616, 810], 30, 12, 50);
        assert_eq!((full_hd[0].h, full_hd[0].y), (50, 380));
        let qhd = boxes([872, 1080], 30, 12, 67);
        assert_eq!((qhd[0].h, qhd[0].y), (67, 506));
        // Never taller than the pane, never zero.
        let tall_box = boxes([616, 40], 30, 12, 67);
        assert_eq!((tall_box[0].h, tall_box[0].y), (40, 0));
        let zero = boxes([616, 810], 30, 12, 0);
        assert_eq!(zero[0].h, 1);
    }

    #[test]
    fn the_centre_line_is_two_white_pixels_in_the_rendered_overlay() {
        let size = [616, 810];
        let pixels = render(size, 30, 12, BOX_HEIGHT_1080);
        let pixel = |x: i32, y: i32| {
            let at = ((y * size[0] + x) * 4) as usize;
            &pixels[at..at + 4]
        };
        assert_eq!(pixel(308, 0), &[255, 255, 255, 255]);
        assert_eq!(pixel(309, 0), &[255, 255, 255, 255]);
        assert_eq!(pixel(307, 0), &[0, 0, 0, 0]);
        // Inside the band the boxes are drawn before the line.
        assert_eq!(pixel(306, 380), &[255, 182, 193, 255]);
        assert_eq!(pixel(310, 380), &[173, 216, 230, 255]);
    }

    #[test]
    fn two_digit_labels_get_a_narrower_shared_glyph_scale() {
        assert_eq!(digit_count(1), 1);
        assert_eq!(digit_count(9), 1);
        assert_eq!(digit_count(12), 2);
        assert_eq!(digit_count(100), 3);

        let (single_x, single_y) = glyph_scale(20, 50, 9);
        let (double_x, double_y) = glyph_scale(20, 50, 12);
        let fit = 0.82 * 20.0;
        // A single digit is height-limited; two digits share one narrower x
        // scale so the whole label still fits the column.
        assert!((7.0 * single_y - fit).abs() < 0.1);
        assert!(5.0 * single_x <= fit + 0.1);
        assert!(double_x < single_x);
        assert!(double_x < double_y);
        assert!(11.0 * double_x <= fit + 0.1);
        assert!((7.0 * double_y - fit).abs() < 0.1);
    }
}
