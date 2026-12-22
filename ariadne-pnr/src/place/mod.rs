//! Analytical global placement over plain floating-point cell coordinates,
//! independent of the LEF and DEF readers. Only the wirelength term exists
//! so far: there is no density term, optimizer or legalization.

pub mod wirelength;
