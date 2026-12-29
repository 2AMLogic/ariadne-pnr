//! The declared ranges of the vector pins of cells. LEF names the bits of a
//! bus and not their order, which a concatenation depends on, so it is read
//! from the cells' Liberty.
use crate::check::liberty;
use std::collections::HashMap;

/// The range of each bus pin of each cell, as Liberty declares it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CellBuses {
    /// `(from, to)` by cell and pin; `None` when two libraries disagree.
    ranges: HashMap<(String, String), Option<(u32, u32)>>,
}

impl CellBuses {
    /// Adds the `bus` groups of one Liberty file: those whose `bus_type`
    /// names a `type` group that states `bit_from` and `bit_to`.
    pub fn add_liberty(&mut self, source: &str) -> Result<(), String> {
        for range in liberty::bus_ranges(source)? {
            let found = Some((range.from, range.to));
            let entry = self.ranges.entry((range.cell, range.pin)).or_insert(found);
            if *entry != found {
                *entry = None;
            }
        }
        Ok(())
    }

    /// Whether the pin `stem` of `cell`, of the bits `low` to `high`, is
    /// declared ascending; `None` when that is not established.
    pub(super) fn ascending(&self, cell: &str, stem: &str, low: u32, high: u32) -> Option<bool> {
        let key = (cell.to_owned(), stem.to_owned());
        let (from, to) = (*self.ranges.get(&key)?)?;
        (from.min(to) == low && from.max(to) == high).then_some(from < to)
    }
}
