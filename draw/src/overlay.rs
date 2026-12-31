/* BLOCK_HEADER_BEGIN =======================================================================
File    : overlay.rs
Updated : 2026-12-31

# Description
What is drawn over the surfaces: edges of faces, rims, locked points, marks, the outline of another
shape and point numbers with lines to their points; then the pictures side by side as one PNG.

# Notes and constraints
Whether something is hidden is asked of the map of nearness the card made, so this runs on the
picture as it came back. At the rim of a surface a pixel of that map may hold nothing of a surface
that reaches the place, so for a single place the triangles themselves decide there; lines ask the
map alone, as they ask at every pixel of their way. Words are written in plain capital letters and
digits.
========================================================================= BLOCK_HEADER_END */

use std::collections::HashMap;

use glam::DVec3;

use modelique_core::marks::Colour;

// ------------------------------------------------------------
/// Colour of the edges of faces.
// ------------------------------------------------------------
pub const EDGE: Colour = [25, 25, 25];

// ------------------------------------------------------------
/// Lines with no surface under them, on a dark background.
// ------------------------------------------------------------
pub const BRIGHT_EDGE: Colour = [170, 172, 180];

// ------------------------------------------------------------
/// Colour of the rims of a shape.
// ------------------------------------------------------------
pub const RIM: Colour = [70, 150, 255];

// ------------------------------------------------------------
/// Colour of the locked points.
// ------------------------------------------------------------
pub const LOCK: Colour = [25, 45, 150];

// ------------------------------------------------------------
/// Colour of the points.
// ------------------------------------------------------------
pub const POINT: Colour = [255, 110, 0];

// ------------------------------------------------------------
/// Colour of the outline of another shape.
// ------------------------------------------------------------
pub const OUTLINE: Colour = [255, 60, 60];
const LEADER: Colour = [255, 225, 60];
const PAPER: Colour = [235, 235, 235];
const INK: Colour = [10, 10, 10];
const BETWEEN: Colour = [20, 20, 20];

// ------------------------------------------------------------
/// Pixels between pictures that are side by side.
// ------------------------------------------------------------
pub const GAP: u32 = 8;

// --------------------------------------------------------------------------------
/// Letters as 3 by 5 dots, row by row from the top, the first dot in the
/// highest bit.
// --------------------------------------------------------------------------------
const LETTERS: [(char, u16); 43] = [
    ('0', 0b111101101101111),
    ('1', 0b010110010010111),
    ('2', 0b111001111100111),
    ('3', 0b111001111001111),
    ('4', 0b101101111001001),
    ('5', 0b111100111001111),
    ('6', 0b111100111101111),
    ('7', 0b111001001001001),
    ('8', 0b111101111101111),
    ('9', 0b111101111001111),
    ('A', 0b010101111101101),
    ('B', 0b110101110101110),
    ('C', 0b011100100100011),
    ('D', 0b110101101101110),
    ('E', 0b111100110100111),
    ('F', 0b111100110100100),
    ('G', 0b011100101101011),
    ('H', 0b101101111101101),
    ('I', 0b111010010010111),
    ('J', 0b001001001101010),
    ('K', 0b101101110101101),
    ('L', 0b100100100100111),
    ('M', 0b101111111101101),
    ('N', 0b110101101101101),
    ('O', 0b010101101101010),
    ('P', 0b110101110100100),
    ('Q', 0b010101101110011),
    ('R', 0b110101110101101),
    ('S', 0b011100010001110),
    ('T', 0b111010010010010),
    ('U', 0b101101101101111),
    ('V', 0b101101101101010),
    ('W', 0b101101111111101),
    ('X', 0b101101010101101),
    ('Y', 0b101101010010010),
    ('Z', 0b111001010100111),
    ('_', 0b000000000000111),
    ('-', 0b000000111000000),
    ('.', 0b000000000000010),
    (' ', 0),
    ('?', 0b111001010000010),
    ('#', 0b101111101111101),
    (':', 0b000010000010000),
];

// --------------------------------------------------------------------------------
/// Where the words of a point may go: directions in degrees, tried at each
/// distance in pixels.
// --------------------------------------------------------------------------------
const TURNS: [f64; 16] = [
    0.0, -45.0, 45.0, -90.0, 90.0, -135.0, 135.0, 180.0, -22.0, 22.0, -68.0, 68.0, -112.0, 112.0,
    -158.0, 158.0,
];
const GAPS: [f64; 6] = [4.0, 10.0, 18.0, 28.0, 40.0, 54.0];

// --------------------------------------------------------------------------------
/// Geometry that lies even lands exactly between two pixels, where the last
/// bit of the sum would decide which one; a nudge of this many pixels decides
/// it for all of them alike.
// --------------------------------------------------------------------------------
const NUDGE: f64 = 1e-3;

// --------------------------------------------------------------------------------
/// How far past a side of a triangle a place still lies under it, as a share
/// of the triangle, for the last bits of the sums. A triangle of less area
/// than this in pixels is seen edge on.
// --------------------------------------------------------------------------------
const ON_SIDE: f64 = 1e-6;

// --------------------------------------------------------------------------------
/// Rows, and columns, of the squares of a picture that its triangles are
/// sorted into, so that those over a place are found without going through
/// all.
// --------------------------------------------------------------------------------
const SQUARES: usize = 64;

// ------------------------------------------------------------
/// Height of a written word.
// ------------------------------------------------------------
const TALL: i64 = 12;

// --------------------------------------------------------------------------------
/// Points nearer than this crowd each other. The most crowded gets its
/// words first.
// --------------------------------------------------------------------------------
const NEAR: f64 = 40.0;

// ============================================================
/// Something written at a place of the picture.
// ============================================================
#[derive(Clone, PartialEq, Debug)]
pub struct Word {
    // ------------------------------------------------------------
    /// What is written.
    // ------------------------------------------------------------
    pub text: String,

    // ------------------------------------------------------------
    /// The place it belongs to, as the camera projects it.
    // ------------------------------------------------------------
    pub at: DVec3,

    // ------------------------------------------------------------
    /// The colour of the dot there.
    // ------------------------------------------------------------
    pub colour: Colour,
}

// ============================================================
/// One square picture that is being drawn on.
// ============================================================
#[derive(Clone, PartialEq, Debug)]
pub struct Canvas {
    // ------------------------------------------------------------
    /// Pixels across, and down.
    // ------------------------------------------------------------
    pub res: u32,

    // ------------------------------------------------------------
    /// RGB, rows from the top.
    // ------------------------------------------------------------
    pub pixels: Vec<Colour>,

    // How near the surface in each pixel is.
    near: Vec<f32>,
    // How far behind the surface a thing may lie and still be drawn on it.
    slack: f64,
    // The triangles of the map of nearness, as the camera projects them.
    triangles: Vec<[DVec3; 3]>,
    // For each square, row by row, the places of the triangles that reach into it.
    squares: Vec<Vec<u32>>,
}

impl Canvas {
    // region: Creation

    // --------------------------------------------------------------------------------
    /// The picture of the card, with the map of nearness if something is to
    /// be hidden by the surfaces; without one everything is seen.
    // --------------------------------------------------------------------------------
    pub fn new(res: u32, rgba: &[u8], near: Vec<f32>, slack: f64) -> Canvas {
        let pixels = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&[r, g, b, _]| [r, g, b])
            .collect();

        Canvas {
            res,
            pixels,
            near,
            slack,
            triangles: Vec::new(),
            squares: Vec::new(),
        }
    }

    // --------------------------------------------------------------------------------
    /// The triangles that the map of nearness was made of, projected, for the
    /// places it cannot tell; none let go of them.
    // --------------------------------------------------------------------------------
    pub fn under(&mut self, triangles: Vec<[DVec3; 3]>) {
        let count = if triangles.is_empty() {
            0
        } else {
            SQUARES * SQUARES
        };
        let mut squares = vec![Vec::new(); count];
        let beyond = f64::from(self.res) + 1.0;
        for (at, &[a, b, c]) in triangles.iter().enumerate() {
            let (low, high) = (a.min(b).min(c), a.max(b).max(c));
            if high.x < -1.0 || high.y < -1.0 || low.x > beyond || low.y > beyond {
                continue;
            }

            // A pixel around, for the places that lie on a side.
            for y in self.square(low.y - 1.0)..=self.square(high.y + 1.0) {
                for x in self.square(low.x - 1.0)..=self.square(high.x + 1.0) {
                    squares[y * SQUARES + x].push(at as u32);
                }
            }
        }

        self.triangles = triangles;
        self.squares = squares;
    }

    // The square a row or column of pixels is in; the outermost takes what lies beyond.
    fn square(&self, v: f64) -> usize {
        ((v / f64::from(self.res) * SQUARES as f64) as usize).min(SQUARES - 1)
    }

    // endregion: Creation

    // region: Drawing

    // --------------------------------------------------------------------------------
    /// Whether a projected place is inside by `border` pixels and not behind a
    /// surface.
    // --------------------------------------------------------------------------------
    pub fn seen(&self, at: DVec3, border: f64) -> bool {
        self.uncovered(at, border) && !(self.at_a_rim(at) && self.under_a_triangle(at))
    }

    // Seen as far as the one pixel holding the place tells.
    fn uncovered(&self, at: DVec3, border: f64) -> bool {
        let res = f64::from(self.res);
        let inside = |x: f64| x >= border - 1.0 && x < res - border;

        if !inside(at.x) || !inside(at.y) {
            return false;
        }

        let pixel = at.y.max(0.0) as usize * self.res as usize + at.x.max(0.0) as usize;
        self.near
            .get(pixel)
            .is_none_or(|&near| at.z >= f64::from(near) - self.slack)
    }

    // --------------------------------------------------------------------------------
    /// Whether the pixel of a place shows nothing as near as it, while one
    /// beside it shows something nearer.
    // --------------------------------------------------------------------------------
    fn at_a_rim(&self, at: DVec3) -> bool {
        let res = i64::from(self.res);
        let (x, y) = (at.x.max(0.0) as i64, at.y.max(0.0) as i64);
        let near = |x: i64, y: i64| {
            let within = |v: i64| v.clamp(0, res - 1);
            self.near
                .get((within(y) * res + within(x)) as usize)
                .map(|&near| f64::from(near))
        };

        near(x, y).is_some_and(|own| own < at.z - self.slack)
            && (y - 1..=y + 1)
                .flat_map(|y| (x - 1..=x + 1).map(move |x| (x, y)))
                .any(|(x, y)| near(x, y).is_some_and(|other| other > at.z + self.slack))
    }

    // Whether any of the triangles lies over a place and nearer than it.
    fn under_a_triangle(&self, at: DVec3) -> bool {
        let square = self.square(at.y) * SQUARES + self.square(at.x);
        self.squares.get(square).is_some_and(|there| {
            there
                .iter()
                .any(|&t| self.hides(self.triangles[t as usize], at))
        })
    }

    // --------------------------------------------------------------------------------
    /// Whether a triangle lies over a place, its sides counted in, and nearer
    /// than it. One seen edge on has no inside and hides nothing.
    // --------------------------------------------------------------------------------
    fn hides(&self, [a, b, c]: [DVec3; 3], at: DVec3) -> bool {
        let area = (b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y);
        // How far the place is towards the second and the third corner.
        let u = ((at.x - a.x) * (c.y - a.y) - (c.x - a.x) * (at.y - a.y)) / area;
        let v = ((b.x - a.x) * (at.y - a.y) - (at.x - a.x) * (b.y - a.y)) / area;

        area.abs() > ON_SIDE
            && u >= -ON_SIDE
            && v >= -ON_SIDE
            && u + v <= 1.0 + ON_SIDE
            && a.z + (b.z - a.z) * u + (c.z - a.z) * v > at.z + self.slack
    }

    // ------------------------------------------------------------
    /// A straight line, `width` pixels wide, where it is seen.
    // ------------------------------------------------------------
    pub fn line(&mut self, a: DVec3, b: DVec3, width: i64, colour: Colour, border: f64) {
        for p in trace(a, b, self.res) {
            if self.uncovered(p, border) {
                self.fill(
                    (p.x + NUDGE) as i64,
                    (p.y + NUDGE) as i64,
                    width,
                    width,
                    colour,
                );
            }
        }
    }

    // --------------------------------------------------------------------------------
    /// A square of `size` pixels around a place, where the place is seen.
    // --------------------------------------------------------------------------------
    pub fn dot(&mut self, at: DVec3, size: i64, colour: Colour, border: f64) {
        if self.seen(at, border) {
            let half = size / 2;
            self.fill(
                (at.x + NUDGE) as i64 - half,
                (at.y + NUDGE) as i64 - half,
                size,
                size,
                colour,
            );
        }
    }

    // --------------------------------------------------------------------------------
    /// Paints the pixels where another shape, given by its map of nearness,
    /// ends in front of what is behind it by more than `step`.
    // --------------------------------------------------------------------------------
    pub fn outline(&mut self, near: &[f32], step: f64) {
        let res = self.res as usize;
        for y in 1..res.saturating_sub(1) {
            for x in 1..res - 1 {
                let i = y * res + x;
                let here = f64::from(near[i]);
                if [i - 1, i + 1, i - res, i + res]
                    .iter()
                    .any(|&j| here > f64::from(near[j]) + step)
                {
                    self.pixels[i] = OUTLINE;
                }
            }
        }
    }

    // --------------------------------------------------------------------------------
    /// Writes words where they cover no others and no point; those that had to
    /// go far get a line to their point. Returns how many found no place.
    /// Words with no text only get their dot.
    // --------------------------------------------------------------------------------
    pub fn write(&mut self, words: &[Word]) -> usize {
        let res = i64::from(self.res);
        let mut taken = vec![false; (res * res) as usize];
        let take = |taken: &mut Vec<bool>, left: i64, top: i64, width: i64, height: i64| {
            let within = |at: i64| at.clamp(0, res);
            for y in within(top)..within(top + height) {
                let row = y * res;
                taken[(row + within(left)) as usize..(row + within(left + width)) as usize]
                    .fill(true);
            }
        };
        for word in words {
            take(&mut taken, word.at.x as i64 - 2, word.at.y as i64 - 2, 5, 5);
        }

        // The points sorted into squares, so that those near one are found
        // without going through all.
        let square = |p: DVec3| [(p.x / NEAR).floor() as i64, (p.y / NEAR).floor() as i64];
        let mut squares: HashMap<[i64; 2], Vec<DVec3>> = HashMap::new();
        for word in words {
            squares.entry(square(word.at)).or_default().push(word.at);
        }

        let crowd = |p: DVec3| {
            let [x, y] = square(p);
            (x - 1..=x + 1)
                .flat_map(|x| (y - 1..=y + 1).map(move |y| [x, y]))
                .filter_map(|at| squares.get(&at))
                .flatten()
                .filter(|q| (p.x - q.x).hypot(p.y - q.y) < NEAR)
                .count()
        };

        let mut order: Vec<(usize, usize)> = words
            .iter()
            .enumerate()
            .filter(|(_, word)| !word.text.is_empty())
            .map(|(at, word)| (crowd(word.at), at))
            .collect();
        order.sort_by_key(|&(crowd, at)| (std::cmp::Reverse(crowd), at));

        let mut placed = Vec::new();
        let mut missed = 0;
        for (_, at) in order {
            let word = &words[at];
            let (w, h) = (wide(&word.text), TALL);
            let free = |left: i64, top: i64| {
                if left < 0 || left + w >= res || top < 0 || top + h >= res {
                    return false;
                }

                (top..=top + h).all(|y| {
                    !taken[(y * res + left) as usize..=(y * res + left + w) as usize]
                        .contains(&true)
                })
            };
            let place = |gap: f64, turn: f64| {
                let (dy, dx) = turn.to_radians().sin_cos();
                let x = word.at.x + dx * (gap + w as f64 / 2.0 * dx.abs());
                let y = word.at.y + dy * (gap + h as f64 / 2.0 * dy.abs());
                ((x - w as f64 / 2.0) as i64, (y - h as f64 / 2.0) as i64)
            };
            let found = GAPS
                .iter()
                .flat_map(|&gap| TURNS.iter().map(move |&turn| (gap, turn)))
                .map(|(gap, turn)| (gap, place(gap, turn)))
                .find(|&(_, (left, top))| free(left, top));

            match found {
                Some((gap, (left, top))) => {
                    take(&mut taken, left, top, w + 1, h + 1);
                    placed.push((at, left, top, gap > GAPS[0]));
                }
                None => missed += 1,
            }
        }

        for &(at, left, top, far) in &placed {
            let word = &words[at];
            if far {
                let x = word
                    .at
                    .x
                    .clamp(left as f64, (left + wide(&word.text) - 1) as f64);
                let y = word.at.y.clamp(top as f64, (top + TALL - 1) as f64);
                for p in trace(word.at, DVec3::new(x, y, 0.0), self.res) {
                    self.fill(p.x as i64, p.y as i64, 1, 1, LEADER);
                }
            }
        }

        for word in words {
            self.fill(
                word.at.x as i64 - 2,
                word.at.y as i64 - 2,
                5,
                5,
                word.colour,
            );
        }

        for &(at, left, top, _) in &placed {
            let text = &words[at].text;
            self.fill(left, top, wide(text), TALL, PAPER);
            for (i, letter) in text.chars().map(letter).enumerate() {
                for dot in (0..15).filter(|dot| letter >> (14 - dot) & 1 == 1) {
                    let x = left + 1 + 8 * i as i64 + 2 * (dot % 3);
                    self.fill(x, top + 1 + 2 * (dot / 3), 2, 2, INK);
                }
            }
        }

        missed
    }

    // A filled rectangle; what lies outside is cut off.
    fn fill(&mut self, left: i64, top: i64, width: i64, height: i64, colour: Colour) {
        let res = i64::from(self.res);
        let within = |at: i64| at.clamp(0, res);
        for y in within(top)..within(top + height) {
            let row = y * res;
            self.pixels[(row + within(left)) as usize..(row + within(left + width)) as usize]
                .fill(colour);
        }
    }

    // endregion: Drawing
}

// ------------------------------------------------------------
/// Whether all of a text can be written into a picture.
// ------------------------------------------------------------
pub fn writable(text: &str) -> bool {
    text.chars().all(|c| {
        LETTERS
            .iter()
            .any(|letter| letter.0 == c.to_ascii_uppercase())
    })
}

// --------------------------------------------------------------------------------
/// Pictures of one size in rows of at most `across`, as one PNG, compressed
/// fast. Returns the bytes, the width and the height.
// --------------------------------------------------------------------------------
pub fn sheet(canvases: &[Canvas], across: usize) -> Result<(Vec<u8>, u32, u32), String> {
    let res = canvases.first().ok_or("there is no picture")?.res;
    let across = canvases.len().min(across.max(1)) as u32;
    let down = (canvases.len() as u32).div_ceil(across);
    let width = across * (res + GAP) - GAP;
    let height = down * (res + GAP) - GAP;
    let mut pixels = vec![BETWEEN; width as usize * height as usize];

    for (i, canvas) in canvases.iter().enumerate() {
        let left = (i as u32 % across) * (res + GAP);
        let top = (i as u32 / across) * (res + GAP);
        for (y, row) in canvas.pixels.chunks_exact(res as usize).enumerate() {
            let start = (top as usize + y) * width as usize + left as usize;
            pixels[start..start + res as usize].copy_from_slice(row);
        }
    }

    let told = |e: png::EncodingError| format!("the picture: {e}");
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().map_err(told)?;
    writer
        .write_image_data(pixels.as_flattened())
        .map_err(told)?;
    writer.finish().map_err(told)?;

    Ok((out, width, height))
}

fn wide(text: &str) -> i64 {
    8 * text.chars().count() as i64 + 1
}

// --------------------------------------------------------------------------------
/// The dots of a letter; those of a question mark for one that there are
/// none of.
// --------------------------------------------------------------------------------
fn letter(wanted: char) -> u16 {
    let found = |wanted: char| {
        LETTERS
            .iter()
            .find(|letter| letter.0 == wanted)
            .map(|letter| letter.1)
    };
    found(wanted.to_ascii_uppercase())
        .or_else(|| found('?'))
        .unwrap_or(0)
}

// --------------------------------------------------------------------------------
/// The straight way from a to b in steps of at most one pixel, both ends
/// included, without what lies outside of a picture `res` pixels wide and
/// high.
// --------------------------------------------------------------------------------
fn trace(a: DVec3, b: DVec3, res: u32) -> impl Iterator<Item = DVec3> {
    let count = (b.x - a.x).abs().max((b.y - a.y).abs()).min(1e7) as usize + 1;
    let (mut first, mut last) = (0.0f64, 1.0f64);

    for (from, to) in [(a.x, b.x), (a.y, b.y)] {
        let way = to - from;
        let edge = f64::from(res) + 1.0;
        // Along an axis it does not move on, it is inside all the way or not at all.
        if way != 0.0 {
            let (one, other) = ((-1.0 - from) / way, (edge - from) / way);
            (first, last) = (first.max(one.min(other)), last.min(one.max(other)));
        } else if from < -1.0 || from > edge {
            last = -1.0;
        }
    }

    let start = (first * count as f64) as usize;
    let end = if first > last {
        start
    } else {
        ((last * count as f64).ceil() as usize).min(count) + 1
    };

    (start..end).map(move |i| {
        if i == count {
            b
        } else {
            a.lerp(b, i as f64 / count as f64)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blank(res: u32, near: Vec<f32>) -> Canvas {
        Canvas::new(res, &vec![0; (res * res * 4) as usize], near, 0.01)
    }

    #[test]
    fn lines_are_hidden_by_what_is_nearer() {
        let mut near = vec![-1e30; 100];
        near[50..60].fill(1.0);
        let mut canvas = blank(10, near);
        canvas.line(
            DVec3::new(0.0, 2.0, 0.0),
            DVec3::new(9.0, 2.0, 0.0),
            1,
            EDGE,
            0.0,
        );
        canvas.line(
            DVec3::new(0.0, 5.0, 0.0),
            DVec3::new(9.0, 5.0, 0.0),
            1,
            RIM,
            0.0,
        );

        assert_eq!(canvas.pixels[25], EDGE);
        assert_eq!(canvas.pixels[55], [0; 3]);
    }

    #[test]
    fn words_do_not_cover_each_other() {
        let mut canvas = blank(64, Vec::new());
        let word = Word {
            text: "123".to_string(),
            at: DVec3::new(32.0, 32.0, 0.0),
            colour: POINT,
        };
        // Eight words at one place cannot all be put into so small a picture.
        let missed = canvas.write(&vec![word; 8]);
        assert!(missed > 0 && missed < 8, "{missed}");
        assert_eq!(canvas.pixels[32 * 64 + 32], POINT);
    }

    #[test]
    fn pictures_stand_side_by_side() {
        let canvas = blank(10, Vec::new());
        let (png, width, height) = sheet(&vec![canvas; 5], 4).unwrap();
        assert_eq!((width, height), (64, 28));
        assert_eq!(&png[..4], b"\x89PNG");
    }
}
