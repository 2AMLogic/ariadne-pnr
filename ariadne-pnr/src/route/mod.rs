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
