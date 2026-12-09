//! Seven-segment digits drawn with filled rectangles, for the small panel
//! readouts (CABIN/SET, DC VOLTS, SPD).
//!
//! Every segment is drawn each time, lit or in the "off" colour (black on
//! these panels), so a changed digit overwrites the old one in place: no
//! clearing, no flicker, and only `fill_solid` calls, which an SPI display
//! driver turns into one window write per segment.

use embedded_graphics::prelude::*;
use embedded_graphics::primitives::Rectangle;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyph {
    /// 0-9.
    Digit(u8),
    /// The middle bar: a minus sign, or dashes for "no value".
    Dash,
    Blank,
}

/// Lit segments, bit 0 = a (top) … bit 6 = g (middle), clockwise from the
/// top as usual.
pub const fn segments(glyph: Glyph) -> u8 {
    const DIGITS: [u8; 10] = [
        0b011_1111, // 0
        0b000_0110, // 1
        0b101_1011, // 2
        0b100_1111, // 3
        0b110_0110, // 4
        0b110_1101, // 5
        0b111_1101, // 6
        0b000_0111, // 7
        0b111_1111, // 8
        0b110_1111, // 9
    ];
    match glyph {
        Glyph::Digit(d) if d < 10 => DIGITS[d as usize],
        Glyph::Digit(_) | Glyph::Dash => 0b100_0000,
        Glyph::Blank => 0,
    }
}

/// `value` right-aligned in `N` places with a leading minus if negative;
/// all dashes if it doesn't fit.
pub fn number<const N: usize>(value: i32) -> [Glyph; N] {
    let mut out = [Glyph::Blank; N];
    let mut v = value.unsigned_abs();
    let mut i = N;
    loop {
        if i == 0 {
            return dashes();
        }
        i -= 1;
        out[i] = Glyph::Digit((v % 10) as u8);
        v /= 10;
        if v == 0 {
            break;
        }
    }
    if value < 0 {
        if i == 0 {
            return dashes();
        }
        out[i - 1] = Glyph::Dash;
    }
    out
}

pub const fn dashes<const N: usize>() -> [Glyph; N] {
    [Glyph::Dash; N]
}

/// Digit geometry in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SevenSegment {
    pub width: u32,
    pub height: u32,
    /// Segment thickness.
    pub thickness: u32,
    /// Space between digits; the decimal point sits in it, so make it at
    /// least `thickness`.
    pub spacing: u32,
}

impl SevenSegment {
    /// Distance from one digit's origin to the next.
    pub const fn advance(&self) -> u32 {
        self.width + self.spacing
    }

    /// The area `n` digits cover.
    pub const fn size(&self, n: u32) -> Size {
        Size::new(n * self.advance(), self.height)
    }

    /// Segments a-g of the digit whose top-left corner is `origin`.
    pub fn segment_rects(&self, origin: Point) -> [Rectangle; 7] {
        let (w, h, t) = (self.width, self.height, self.thickness);
        let mid = (h - t) / 2;
        let upper = mid.saturating_sub(t);
        let lower = h.saturating_sub(mid + 2 * t);
        let r = |x: u32, y: u32, sw: u32, sh: u32| {
            Rectangle::new(origin + Point::new(x as i32, y as i32), Size::new(sw, sh))
        };
        [
            r(t, 0, w - 2 * t, t),       // a
            r(w - t, t, t, upper),       // b
            r(w - t, mid + t, t, lower), // c
            r(t, h - t, w - 2 * t, t),   // d
            r(0, mid + t, t, lower),     // e
            r(0, t, t, upper),           // f
            r(t, mid, w - 2 * t, t),     // g
        ]
    }

    /// The decimal point after the digit at `origin`.
    pub fn point_rect(&self, origin: Point) -> Rectangle {
        let t = self.thickness;
        let x = self.width + self.spacing.saturating_sub(t) / 2;
        Rectangle::new(
            origin + Point::new(x as i32, (self.height - t) as i32),
            Size::new(t, t),
        )
    }

    /// Draw `glyphs` left to right from `origin`, with a decimal point
    /// after glyph `point_after` (if any). Unlit segments and points are
    /// filled with `off`.
    pub fn draw<D: DrawTarget>(
        &self,
        target: &mut D,
        origin: Point,
        glyphs: &[Glyph],
        point_after: Option<usize>,
        on: D::Color,
        off: D::Color,
    ) -> Result<(), D::Error> {
        for (i, g) in glyphs.iter().enumerate() {
            let at = origin + Point::new((i as u32 * self.advance()) as i32, 0);
            let lit = segments(*g);
            for (n, rect) in self.segment_rects(at).iter().enumerate() {
                let color = if lit & (1 << n) != 0 { on } else { off };
                target.fill_solid(rect, color)?;
            }
            let point = if point_after == Some(i) { on } else { off };
            target.fill_solid(&self.point_rect(at), point)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use embedded_graphics::mock_display::MockDisplay;
    use embedded_graphics::pixelcolor::BinaryColor;

    const SMALL: SevenSegment = SevenSegment {
        width: 10,
        height: 20,
        thickness: 2,
        spacing: 4,
    };

    #[test]
    fn digit_segments() {
        assert_eq!(segments(Glyph::Digit(8)), 0x7F);
        assert_eq!(segments(Glyph::Digit(1)), 0b110);
        assert_eq!(segments(Glyph::Digit(7)), 0b111);
        assert_eq!(segments(Glyph::Dash), 0b100_0000);
        assert_eq!(segments(Glyph::Blank), 0);
        assert_eq!(segments(Glyph::Digit(12)), segments(Glyph::Dash));
    }

    #[test]
    fn numbers_right_aligned_with_sign_and_dashes_when_too_wide() {
        use Glyph::*;
        assert_eq!(number::<3>(72), [Blank, Digit(7), Digit(2)]);
        assert_eq!(number::<3>(126), [Digit(1), Digit(2), Digit(6)]);
        assert_eq!(number::<3>(0), [Blank, Blank, Digit(0)]);
        assert_eq!(number::<3>(-40), [Dash, Digit(4), Digit(0)]);
        assert_eq!(number::<2>(123), [Dash, Dash]);
        assert_eq!(number::<2>(-40), [Dash, Dash]);
    }

    #[test]
    fn segments_stay_inside_the_digit_and_never_overlap() {
        let rects = SMALL.segment_rects(Point::zero());
        let cell = Rectangle::new(Point::zero(), Size::new(SMALL.width, SMALL.height));
        for (i, a) in rects.iter().enumerate() {
            assert!(
                cell.contains(a.top_left) && cell.contains(a.bottom_right().unwrap()),
                "{i}"
            );
            for b in &rects[i + 1..] {
                assert!(a.intersection(b).is_zero_sized(), "{a:?} {b:?}");
            }
        }
        let p = SMALL.point_rect(Point::zero());
        assert!(p.top_left.x >= SMALL.width as i32);
        assert!(p.bottom_right().unwrap().x < SMALL.advance() as i32);
    }

    #[test]
    fn draws_lit_segments_on_and_the_rest_off() {
        let mut d = MockDisplay::<BinaryColor>::new();
        let glyphs = [Glyph::Digit(7), Glyph::Digit(1)];
        SMALL
            .draw(
                &mut d,
                Point::zero(),
                &glyphs,
                Some(0),
                BinaryColor::On,
                BinaryColor::Off,
            )
            .unwrap();
        let px = |x, y| d.get_pixel(Point::new(x, y));
        // 7: a lit (top bar), g (middle bar) off.
        assert_eq!(px(5, 0), Some(BinaryColor::On));
        assert_eq!(px(5, 9), Some(BinaryColor::Off));
        // The decimal point after the first digit.
        assert_eq!(px(11, 19), Some(BinaryColor::On));
        // 1 (second digit, origin x = 14): b lit, a off.
        assert_eq!(px(14 + 9, 4), Some(BinaryColor::On));
        assert_eq!(px(14 + 5, 0), Some(BinaryColor::Off));
        // Its decimal point is off.
        assert_eq!(px(14 + 11, 19), Some(BinaryColor::Off));
    }
}
