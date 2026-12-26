//! Routing over plain data, independent of the LEF and DEF readers. The
//! [`global`] kernel routes nets on a capacity grid; the [`detailed`] kernel
//! assigns tracks and vias on a graph of wire and via moves. [`supply`]
//! derives that grid's wire capacities from the tracks, blockages and fixed
//! macros of a LEF and DEF design.

pub mod detailed;
pub mod global;
pub mod supply;
