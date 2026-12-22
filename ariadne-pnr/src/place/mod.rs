//! Analytical global placement over plain floating-point cell coordinates,
//! independent of the LEF and DEF readers. The wirelength and electrostatic
//! density kernels supply objectives and gradients for global placement.

pub mod density;
pub mod wirelength;
