//! Integer geometry shared by LEF and DEF. See the LEF/DEF 5.8 Language
//! Reference, “Units” and “Units (DEF)” for the micron-to-DBU convention.
use std::fmt;
use std::ops::{Add, Neg};

/// A physical distance in database units, interpreted at its file's scale.
pub type Dbu = i64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DbuScale(i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoordinateError {
    InvalidScale,
    InvalidDecimal,
    Overflow,
    OffGrid,
    NonTerminatingDecimal,
}

impl fmt::Display for CoordinateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidScale => "the number of database units per micron must be positive",
            Self::InvalidDecimal => "expected a decimal distance in microns",
            Self::Overflow => "distance exceeds the signed 64-bit DBU range",
            Self::OffGrid => "distance lies between database units",
            Self::NonTerminatingDecimal => "distance has no finite decimal spelling at this scale",
        })
    }
}

impl std::error::Error for CoordinateError {}

impl DbuScale {
    pub fn new(dbu_per_micron: i64) -> Result<Self, CoordinateError> {
        if dbu_per_micron <= 0 {
            return Err(CoordinateError::InvalidScale);
        }
        Ok(Self(dbu_per_micron))
    }

    pub fn dbu_per_micron(self) -> i64 {
        self.0
    }

    /// Convert `value` from the DBU of `self` to the DBU of `target`,
    /// exactly: `None` when it has no exact value there. `value` times the
    /// units per micron of `target` must fit in 128 bits.
    pub(crate) fn convert_to(self, target: Self, value: i128) -> Option<i128> {
        let scaled = value * i128::from(target.0);
        let from = i128::from(self.0);
        (scaled % from == 0).then(|| scaled / from)
    }

    /// Convert a signed decimal, optionally with a base-ten exponent, without rounding.
    pub fn parse_microns(self, input: &str) -> Result<Dbu, CoordinateError> {
        use CoordinateError::{InvalidDecimal, OffGrid, Overflow};
        let magnitude = input.strip_prefix(['-', '+']).unwrap_or(input);
        let (mantissa, exponent) = match magnitude.split_once(['e', 'E']) {
            Some((digits, exp)) => (digits, exp.parse::<i64>().map_err(|_| InvalidDecimal)?),
            None => (magnitude, 0),
        };
        let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let digits = [whole, fraction].concat();
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(InvalidDecimal);
        }
        let significant = digits.trim_start_matches('0');
        let leading_zeros = digits.len() - significant.len();
        let significant = significant.trim_end_matches('0');
        if significant.is_empty() {
            return Ok(0);
        }

        // Move the point in the significant digits, without expanding a large exponent.
        let point = whole.len() as i128 - leading_zeros as i128 + i128::from(exponent);
        if point > 19 {
            return Err(Overflow);
        }
        if point <= -19 {
            return Err(OffGrid); // A nonzero magnitude below one DBU at any i64 scale.
        }
        let split = point.clamp(0, significant.len() as i128) as usize;
        let (integer, fractional) = significant.split_at(split);
        let mut units: i128 = 0;
        for digit in integer.bytes() {
            units = units * 10 + i128::from(digit - b'0');
        }
        for _ in split as i128..point {
            units *= 10;
        }

        // Multiply the fractional part from right to left. Each output digit
        // after the point must be zero. The final carry is a whole DBU count.
        let scale = i128::from(self.0);
        let mut carry = 0;
        for digit in fractional.bytes().rev().chain((point..0).map(|_| b'0')) {
            let product = i128::from(digit - b'0') * scale + carry;
            if product % 10 != 0 {
                return Err(OffGrid);
            }
            carry = product / 10;
        }
        // At most 19 integer digits times a positive i64 fits in an i128.
        let dbu = units * scale + carry;
        let signed = if input.starts_with('-') { -dbu } else { dbu };
        signed.try_into().map_err(|_| Overflow)
    }

    /// Emit an exact decimal, or report a repeating fraction for a non-decimal scale.
    pub fn format_microns(self, dbu: Dbu) -> Result<String, CoordinateError> {
        let magnitude = i128::from(dbu).abs();
        let scale = i128::from(self.0);
        let sign = if dbu < 0 { "-" } else { "" };
        let mut out = format!("{sign}{}", magnitude / scale);
        let mut remainder = magnitude % scale;
        if remainder != 0 {
            out.push('.');
            // A terminating denominator divides 10^k with k <= 62, since
            // the reduced denominator is at most i64::MAX and has only 2/5 factors.
            for _ in 0..62 {
                remainder *= 10;
                out.push(char::from(b'0' + (remainder / scale) as u8));
                remainder %= scale;
                if remainder == 0 {
                    return Ok(out);
                }
            }
            return Err(CoordinateError::NonTerminatingDecimal);
        }
        Ok(out)
    }
}

/// The eight orientations, mirrored (`F`) and rotated about the origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    N,
    S,
    W,
    E,
    FN,
    FS,
    FE,
    FW,
}

impl Orientation {
    /// The orientation a LEF or DEF keyword names, in any ASCII case.
    pub(crate) fn from_keyword(keyword: &str) -> Option<Self> {
        match keyword.to_ascii_uppercase().as_str() {
            "N" => Some(Self::N),
            "S" => Some(Self::S),
            "W" => Some(Self::W),
            "E" => Some(Self::E),
            "FN" => Some(Self::FN),
            "FS" => Some(Self::FS),
            "FE" => Some(Self::FE),
            "FW" => Some(Self::FW),
            _ => None,
        }
    }

    /// The uppercase keyword both writers emit.
    pub fn keyword(self) -> &'static str {
        match self {
            Self::N => "N",
            Self::S => "S",
            Self::W => "W",
            Self::E => "E",
            Self::FN => "FN",
            Self::FS => "FS",
            Self::FE => "FE",
            Self::FW => "FW",
        }
    }

    /// Whether the orientation swaps the width and the height of a macro.
    pub fn swaps_axes(self) -> bool {
        matches!(self, Self::W | Self::E | Self::FW | Self::FE)
    }

    /// The orientation's linear map about the origin, applied to `(x, y)`:
    /// a rotation by 0, 90, 180 or 270 degrees composed with an optional
    /// mirror. Negation is `T`'s own unary minus.
    pub fn rotate<T: Neg<Output = T>>(self, x: T, y: T) -> (T, T) {
        match self {
            Self::N => (x, y),
            Self::S => (-x, -y),
            Self::W => (-y, x),
            Self::E => (y, -x),
            Self::FN => (-x, y),
            Self::FW => (y, x),
            Self::FS => (x, -y),
            Self::FE => (-y, -x),
        }
    }

    /// Where the origin of a macro's LEF coordinate system lies once the
    /// macro of `size` (width, height) is oriented with its box's lower left
    /// corner at zero. Zero is `T::default()`.
    pub fn anchor<T: Copy + Default>(self, (w, h): (T, T)) -> (T, T) {
        let zero = T::default();
        match self {
            Self::N | Self::FW => (zero, zero),
            Self::S => (w, h),
            Self::W => (h, zero),
            Self::E => (zero, w),
            Self::FN => (w, zero),
            Self::FS => (zero, h),
            Self::FE => (h, w),
        }
    }

    /// Where `point`, relative to a macro's LEF origin, lies relative to the
    /// lower left corner of the oriented box of a macro of `size` (width,
    /// height): the point turned by [`rotate`](Self::rotate), then moved by
    /// the [`anchor`](Self::anchor). A caller adds the component's location.
    pub fn place<T>(self, size: (T, T), point: (T, T)) -> (T, T)
    where
        T: Copy + Default + Neg<Output = T> + Add<Output = T>,
    {
        let (x, y) = self.rotate(point.0, point.1);
        let (ax, ay) = self.anchor(size);
        (x + ax, y + ay)
    }
}

/// A LEF point of a component's macro in the layout, [`Orientation::place`]
/// applied, then moved to where the component's box sits. This is the
/// placement convention the metrics use, which OpenROAD confirms as an
/// oracle. `point` and the result are twice the DEF database units, so that
/// a centre stays exact; `size`, `origin` and `location` are the macro's and
/// the component's, in DEF database units.
pub(crate) fn on_component(
    orientation: Orientation,
    location: (Dbu, Dbu),
    size: (Dbu, Dbu),
    origin: (Dbu, Dbu),
    point: (i128, i128),
) -> (i128, i128) {
    let doubled = |value: Dbu| 2 * i128::from(value);
    let (x, y) = orientation.place(
        (doubled(size.0), doubled(size.1)),
        (point.0 + doubled(origin.0), point.1 + doubled(origin.1)),
    );
    (x + doubled(location.0), y + doubled(location.1))
}

/// Whether the edge from `(x1, y1)` to `(x2, y2)` is horizontal, vertical or
/// at 45 degrees. A repeated vertex is accepted.
pub(crate) fn valid_polygon_edge((x1, y1): (Dbu, Dbu), (x2, y2): (Dbu, Dbu)) -> bool {
    x1 == x2 || y1 == y2 || x1.abs_diff(x2) == y1.abs_diff(y2)
}

/// The zero-based index of the first edge of the closed ring `points` that is
/// not a [`valid_polygon_edge`]. Edge `i` starts at point `i`, and the last
/// edge returns to the first point.
pub(crate) fn first_invalid_edge(points: &[(Dbu, Dbu)]) -> Option<usize> {
    points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .position(|(&a, &b)| !valid_polygon_edge(a, b))
}

/// Whether a simple octilinear polygon shares positive length with the span
/// from `a` to `b` at coordinate `t`. All coordinates use the same units.
/// A vertical span fixes x at `t` and a horizontal span fixes y.
pub(crate) fn polygon_meets_span(
    points: &[(i128, i128)],
    t: i128,
    a: i128,
    b: i128,
    vertical: bool,
) -> bool {
    let mut crossings: Vec<i128> = Vec::new();
    let mut along: Vec<(i128, i128)> = Vec::new();
    for (&p, &q) in points.iter().zip(points.iter().cycle().skip(1)) {
        let ((ax, ay), (bx, by)) = if vertical {
            ((p.1, p.0), (q.1, q.0))
        } else {
            (p, q)
        };
        if ay == by {
            if ay == t {
                along.push((ax.min(bx), ax.max(bx)));
            }
        } else if ay.min(by) <= t && t < ay.max(by) {
            // A diagonal moves one unit along the track per unit across it.
            let x = if ax == bx {
                ax
            } else if (ax < bx) == (ay < by) {
                ax + (t - ay)
            } else {
                ax - (t - ay)
            };
            crossings.push(x);
        }
    }
    crossings.sort_unstable();
    let overlaps = |low: i128, high: i128| low.max(a) < high.min(b);
    along.iter().any(|&(low, high)| overlaps(low, high))
        || crossings
            .as_chunks::<2>()
            .0
            .iter()
            .any(|&[low, high]| overlaps(low, high))
}

/// `[x0, y0, x1, y1]` in twice the database units.
type Doubled = [i128; 4];

/// The metal one DEF stroke draws.
pub(crate) struct StrokeMetal {
    /// The square joining a special wire's bend, then the body.
    pub rects: [Option<Doubled>; 2],
    /// Why `rects` is not all the metal, or not certainly the metal.
    pub unsupported: Option<&'static str>,
}

/// The metal between two path points, in doubled database units, as the GDS
/// stream and the DEF geometry check draw it. `width` is the wire's width in
/// database units, which is half of it doubled; `before` and `after` are the
/// reaches beyond the points. `join` says the wire is special and states no
/// extension at `from`, so it is joined to the `incoming` stroke of its run.
/// A pair of coincident points on a run has no axis and preserves it.
pub(crate) fn stroke_metal(
    [(x0, y0), (x1, y1)]: [(i128, i128); 2],
    width: i128,
    [mut before, after]: [i128; 2],
    join: bool,
    incoming: &mut Option<(i128, i128)>,
) -> StrokeMetal {
    let (delta, half) = ((x1 - x0, y1 - y0), width);
    let square = [x0 - half, y0 - half, x0 + half, y0 + half];
    let none = |unsupported| StrokeMetal {
        rects: [None, None],
        unsupported,
    };
    if delta == (0, 0) {
        return if before == 0 && after == 0 {
            none(None)
        } else if before == half && after == half {
            StrokeMetal {
                rects: [None, Some(square)],
                unsupported: None,
            }
        } else {
            none(Some("a coincident wire with directional extensions"))
        };
    }
    if delta.0 != 0 && delta.1 != 0 {
        return none(Some("a wire that is not horizontal or vertical"));
    }
    let (mut bend, mut unsupported) = (None, None);
    if let Some(last) = incoming.filter(|_| join) {
        if (last.0 == 0) != (delta.0 == 0) {
            let length = |(x, y): (i128, i128)| x.abs() + y.abs();
            if length(last) < half || length(delta) < half {
                unsupported = Some("a bend with an arm shorter than half the width");
            } else {
                bend = Some(square);
            }
        } else if last.0.signum() != delta.0.signum() || last.1.signum() != delta.1.signum() {
            before = half;
        }
    }
    *incoming = Some(delta);
    let extent = |start: i128, end: i128| {
        if start < end {
            (start - before, end + after)
        } else {
            (end - after, start + before)
        }
    };
    let body = if y0 == y1 {
        let (low, high) = extent(x0, x1);
        [low, y0 - half, high, y0 + half]
    } else {
        let (low, high) = extent(y0, y1);
        [x0 - half, low, x0 + half, high]
    };
    StrokeMetal {
        rects: [bend, Some(body)],
        unsupported,
    }
}
