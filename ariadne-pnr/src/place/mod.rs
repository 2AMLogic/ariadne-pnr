//! Analytical global placement. The wirelength and electrostatic density
//! kernels supply objectives and gradients over plain floating-point cell
//! coordinates, independent of the LEF and DEF readers; [`global`] runs the
//! optimizer over a LEF and DEF design. [`pins`] places the top-level pins
//! the optimizer needs. [`detail`] shortens the wires of a legal placement
//! with local moves.

pub mod density;
pub mod detail;
pub mod global;
pub mod guidance;
pub mod pins;
pub mod wirelength;
