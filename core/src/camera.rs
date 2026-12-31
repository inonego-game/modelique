/* BLOCK_HEADER_BEGIN =======================================================================
File    : camera.rs
Updated : 2026-12-31

# Description
Looking at a model along straight lines from one side, pointing that look at a part of it, and the
side of a model that counts as its front.

# Notes and constraints
Z is up. A camera counts its yaw from -y; a folder with another front adds `Front::yaw` to the yaw
it was asked for. A picture is square. The same options on the same points give the same camera.
Nothing here needs the graphics card, so a command can trace a pixel back without drawing.
========================================================================= BLOCK_HEADER_END */

use glam::{DMat4, DVec3, DVec4};

// ================================================================================
/// The side of a model that looks towards who sees it from the front.
// ================================================================================
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Front {
    /// -y, as Blender counts.
    #[default]
    NegativeY,
    /// +y.
    PositiveY,
    /// -x.
    NegativeX,
    /// +x.
    PositiveX,
}

impl Front {
    // ------------------------------------------------------------
    /// The words that name the sides.
    // ------------------------------------------------------------
    pub const NAMES: [&str; 4] = ["-y", "+y", "-x", "+x"];

    // ------------------------------------------------------------
    /// The side that a word names.
    // ------------------------------------------------------------
    pub fn parse(word: &str) -> Option<Front> {
        let sides = [
            Front::NegativeY,
            Front::PositiveY,
            Front::NegativeX,
            Front::PositiveX,
        ];
        sides.into_iter().find(|side| side.name() == word)
    }

    // ------------------------------------------------------------
    /// The word of the side.
    // ------------------------------------------------------------
    pub fn name(self) -> &'static str {
        match self {
            Front::NegativeY => "-y",
            Front::PositiveY => "+y",
            Front::NegativeX => "-x",
            Front::PositiveX => "+x",
        }
    }

    // --------------------------------------------------------------------------------
    /// The side as a direction, from the model to the one who looks at it.
    // --------------------------------------------------------------------------------
    pub fn facing(self) -> [f64; 3] {
        match self {
            Front::NegativeY => [0.0, -1.0, 0.0],
            Front::PositiveY => [0.0, 1.0, 0.0],
            Front::NegativeX => [-1.0, 0.0, 0.0],
            Front::PositiveX => [1.0, 0.0, 0.0],
        }
    }

    // ----------------------------------------------------------------------
    /// The yaw of the camera that sees this side from the front.
    // ----------------------------------------------------------------------
    pub fn yaw(self) -> f64 {
        match self {
            Front::NegativeY => 0.0,
            Front::PositiveX => 90.0,
            Front::PositiveY => 180.0,
            Front::NegativeX => 270.0,
        }
    }
}

// ================================================================================
/// A look at the model: where it comes from and how much of it is seen.
// ================================================================================
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Camera {
    // ------------------------------------------------------------
    /// What goes to the right in the picture.
    // ------------------------------------------------------------
    pub right: DVec3,

    // ------------------------------------------------------------
    /// What goes up in the picture.
    // ------------------------------------------------------------
    pub up: DVec3,

    // ------------------------------------------------------------
    /// From the model towards the one who looks.
    // ------------------------------------------------------------
    pub to: DVec3,

    // ------------------------------------------------------------
    /// What is in the middle of the picture.
    // ------------------------------------------------------------
    pub center: DVec3,

    // ----------------------------------------------------------------------
    /// From the middle of the picture to its border, in metres.
    // ----------------------------------------------------------------------
    pub size: f64,

    // ------------------------------------------------------------
    /// Pixels of the picture across, and down.
    // ------------------------------------------------------------
    pub res: u32,
}

impl Camera {
    // region: Creation

    // --------------------------------------------------------------------------------
    /// Looking at the front, turned around the model by `yaw` degrees and
    /// looking down on it by `pitch` degrees.
    // --------------------------------------------------------------------------------
    pub fn new(yaw: f64, pitch: f64, res: u32) -> Camera {
        let (sin, cos) = yaw.to_radians().sin_cos();
        let (sin_up, cos_up) = pitch.to_radians().sin_cos();
        // The front is -y; turned about Z it points here.
        let level = DVec3::new(sin, -cos, 0.0);
        let right = DVec3::Z.cross(level).normalize();
        let above = level.cross(right);

        Camera {
            right,
            up: above * cos_up - level * sin_up,
            to: level * cos_up + above * sin_up,
            center: DVec3::ZERO,
            size: 1.0,
            res,
        }
    }

    // endregion: Creation

    // region: Places

    // ----------------------------------------------------------------------
    /// Pixels from the left and from the top, and how near a place is.
    // ----------------------------------------------------------------------
    pub fn project(&self, point: DVec3) -> DVec3 {
        let from = point - self.center;
        let half = f64::from(self.res) / 2.0;
        let per = half / self.size;
        DVec3::new(
            half + from.dot(self.right) * per,
            half - from.dot(self.up) * per,
            from.dot(self.to),
        )
    }

    // ----------------------------------------------------------------------
    /// The place that is seen at a pixel, on the plane through the middle
    /// of the picture: what `project` gives the pixel for, without depth.
    // ----------------------------------------------------------------------
    pub fn place(&self, x: f64, y: f64) -> DVec3 {
        let half = f64::from(self.res) / 2.0;
        let per = self.size / half;
        self.center + self.right * ((x - half) * per) + self.up * ((half - y) * per)
    }

    // ----------------------------------------------------------------------
    /// From places seen from `origin` to the clip space of the card, for
    /// all that is no further than `reach` from the middle.
    // ----------------------------------------------------------------------
    pub fn matrix(&self, origin: DVec3, reach: f64) -> DMat4 {
        let middle = self.center - origin;
        let row = |way: DVec3, scale: f64, shift: f64| {
            let way = way * scale;
            DVec4::new(way.x, way.y, way.z, shift - middle.dot(way))
        };

        // Depth is 0 nearest to the viewer and 1 farthest.
        DMat4::from_cols(
            row(self.right, 1.0 / self.size, 0.0),
            row(self.up, 1.0 / self.size, 0.0),
            row(self.to, -0.5 / reach, 0.5),
            DVec4::W,
        )
        .transpose()
    }

    // endregion: Places

    // region: Framing

    // ----------------------------------------------------------------------
    /// Fits the shown points in, the middle of what they cover on the
    /// picture in the middle. `least` is the smallest size, for a single
    /// point.
    // ----------------------------------------------------------------------
    pub fn frame(&mut self, shown: impl Iterator<Item = DVec3>, least: f64) {
        let mut low = DVec3::INFINITY;
        let mut high = DVec3::NEG_INFINITY;

        // Across, up and towards the viewer.
        for point in shown {
            let seen = DVec3::new(
                point.dot(self.right),
                point.dot(self.up),
                point.dot(self.to),
            );
            low = low.min(seen);
            high = high.max(seen);
        }

        if !low.is_finite() {
            return;
        }

        let middle = (low + high) / 2.0;
        self.center = self.right * middle.x + self.up * middle.y + self.to * middle.z;
        let extent = (high.x - low.x).max(high.y - low.y);
        self.size = (extent * 0.6).max(least);
    }

    // --------------------------------------------------------------------------------
    /// Moves the middle to what a pixel shows: the nearest place of these
    /// triangles under it, or else the point closest to it.
    ///
    /// Holes that a material cuts are not seen here.
    // --------------------------------------------------------------------------------
    pub fn center_under(
        &mut self,
        triangles: impl Iterator<Item = [DVec3; 3]>,
        points: impl Iterator<Item = DVec3>,
        x: f64,
        y: f64,
    ) {
        let mut front: Option<(f64, DVec3)> = None;

        for corners in triangles {
            let [a, b, c] = corners.map(|corner| self.project(corner));
            let area = (b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y);
            // How far the pixel is towards the second and the third corner.
            let u = ((x - a.x) * (c.y - a.y) - (c.x - a.x) * (y - a.y)) / area;
            let v = ((b.x - a.x) * (y - a.y) - (x - a.x) * (b.y - a.y)) / area;
            // A pixel right on a shared edge is in one of the two at least.
            let slack = -1e-9;

            // An edge-on triangle gives no numbers here and is passed over.
            if !(u >= slack && v >= slack && u + v <= 1.0 - slack) {
                continue;
            }

            let depth = a.z + (b.z - a.z) * u + (c.z - a.z) * v;

            if front.is_none_or(|(nearest, _)| depth > nearest) {
                let [a, b, c] = corners;
                front = Some((depth, a + (b - a) * u + (c - a) * v));
            }
        }

        let off = |point: &DVec3| {
            let at = self.project(*point);
            (at.x - x).hypot(at.y - y)
        };
        let found = front
            .map(|(_, place)| place)
            .or_else(|| points.min_by(|a, b| off(a).total_cmp(&off(b))));

        if let Some(place) = found {
            self.center = place;
        }
    }

    // endregion: Framing
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_front_is_seen_upright() {
        let camera = Camera::new(0.0, 0.0, 100);
        assert!((camera.right - DVec3::X).length() < 1e-12);
        assert!((camera.up - DVec3::Z).length() < 1e-12);
        assert!((camera.to - DVec3::NEG_Y).length() < 1e-12);

        // Turned a quarter, the side at +x is in front.
        let side = Camera::new(90.0, 0.0, 100);
        assert!((side.to - DVec3::X).length() < 1e-12);

        // From above, the front is at the bottom.
        let top = Camera::new(0.0, 90.0, 100);
        assert!((top.to - DVec3::Z).length() < 1e-12);
        assert!((top.up - DVec3::Y).length() < 1e-12);
    }

    #[test]
    fn a_slanted_view_holds_all_it_frames() {
        // Two arms from a corner, which a box around them says little about.
        let points = [DVec3::ZERO, DVec3::X, DVec3::Y, DVec3::new(0.0, 0.0, 0.1)];
        let mut camera = Camera::new(45.0, 30.0, 500);
        camera.frame(points.into_iter(), 0.0);

        let at = points.map(|p| camera.project(p));
        let span = |of: fn(DVec3) -> f64| {
            let values = at.map(of);
            let low = values.into_iter().fold(f64::MAX, f64::min);
            (low, values.into_iter().fold(f64::MIN, f64::max))
        };
        for (low, high) in [span(|p| p.x), span(|p| p.y)] {
            assert!(low > 0.0 && high < 500.0, "{low} {high}");
            assert!((low + high - 500.0).abs() < 1e-6, "{low} {high}");
        }
    }

    #[test]
    fn a_pixel_picks_the_place_it_shows() {
        let mut camera = Camera::new(0.0, 0.0, 100);
        camera.size = 1.0;
        let wall = |y: f64| {
            [
                DVec3::new(-1.0, y, -1.0),
                DVec3::new(1.0, y, -1.0),
                DVec3::new(0.0, y, 1.0),
            ]
        };

        // Of two walls the one in front, which the front sees at -y.
        let mut aimed = camera;
        aimed.center_under(
            [wall(0.5), wall(-0.5)].into_iter(),
            [].into_iter(),
            60.0,
            50.0,
        );
        assert!((aimed.center - DVec3::new(0.2, -0.5, 0.0)).length() < 1e-12);

        // Where there is no surface, the closest point.
        let mut aimed = camera;
        let points = [DVec3::X, DVec3::NEG_X];
        aimed.center_under([wall(0.0)].into_iter(), points.into_iter(), 2.0, 2.0);
        assert_eq!(aimed.center, DVec3::NEG_X);
    }

    #[test]
    fn a_front_is_the_side_that_is_seen_first() {
        for (front, way) in [
            (Front::NegativeY, DVec3::NEG_Y),
            (Front::PositiveY, DVec3::Y),
            (Front::NegativeX, DVec3::NEG_X),
            (Front::PositiveX, DVec3::X),
        ] {
            let camera = Camera::new(front.yaw(), 0.0, 100);
            assert!((camera.to - way).length() < 1e-12, "{}", front.name());
            assert_eq!(Front::parse(front.name()), Some(front));
        }

        let mut camera = Camera::new(33.0, 21.0, 200);
        camera.size = 0.7;
        let at = camera.project(camera.place(31.0, 77.0));
        assert!((at.x - 31.0).abs() < 1e-9 && (at.y - 77.0).abs() < 1e-9);
    }

    #[test]
    fn the_matrix_agrees_with_the_pixels() {
        let mut camera = Camera::new(33.0, 21.0, 200);
        camera.center = DVec3::new(1.0, 2.0, 3.0);
        camera.size = 0.7;
        let origin = DVec3::new(0.5, 0.5, 0.5);
        let point = DVec3::new(1.2, 1.7, 3.4);

        let clip = camera.matrix(origin, 5.0) * (point - origin).extend(1.0);
        let at = camera.project(point);
        assert!((100.0 + clip.x * 100.0 - at.x).abs() < 1e-9);
        assert!((100.0 - clip.y * 100.0 - at.y).abs() < 1e-9);
        assert!(((0.5 - clip.z) * 10.0 - at.z).abs() < 1e-9);
    }
}
