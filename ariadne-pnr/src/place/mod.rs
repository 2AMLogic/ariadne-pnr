//! Analytical global placement. The wirelength and electrostatic density
//! kernels supply objectives and gradients over plain floating-point cell
//! coordinates, independent of the LEF and DEF readers; [`global`] runs the
//! optimizer over a LEF and DEF design. [`pins`] places the top-level pins
//! the optimizer needs.

pub mod density;
pub mod global;
pub mod guidance;
pub mod pins;
pub mod wirelength;
