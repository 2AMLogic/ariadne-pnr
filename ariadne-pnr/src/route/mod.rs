//! The [`global`] kernel routes nets on a capacity grid. The [`detailed`]
//! kernel assigns tracks and vias on a graph of wire and via moves.
//! Both kernels operate on plain data. For a placed LEF/DEF design, [`supply`]
//! derives the global grid's wire capacities from tracks, blockages, the
//! obstructions of placed components and the wiring of special nets. The [`inputs`]
//! builder derives the detailed kernel's graph, access candidates and conflicts.

mod area;
mod coverage;
pub mod detailed;
pub mod flow;
pub mod global;
pub mod inputs;
pub mod supply;

pub(crate) use area::{
    candidates as patch_candidates, Index as ShapeIndex, Shape as ShapeIndexEntry,
};

/// The gap between two `[x0, y0, x1, y1]` rectangles on each axis: negative
/// when they overlap on it, zero when they touch.
pub(crate) fn gap(a: &[i128; 4], b: &[i128; 4]) -> (i128, i128) {
    (
        a[0].max(b[0]) - a[2].min(b[2]),
        a[1].max(b[1]) - a[3].min(b[3]),
    )
}

/// The shorter side of an `[x0, y0, x1, y1]` rectangle.
pub(crate) fn rect_width([x0, y0, x1, y1]: [i128; 4]) -> i128 {
    (x1 - x0).min(y1 - y0)
}
