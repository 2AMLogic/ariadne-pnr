//! Allocate inserted cell names that resolve to a compatible region.

use super::super::regions::{contains, coverage, rects};
use super::{FillError, Rect, SiteInterval};
use crate::def::{is_pattern, matches, Connection, Design, RegionType};
use std::collections::{HashMap, HashSet};

/// The two name prefixes of one kind of added cell, tried in order.
pub(in crate::legalize) type Prefixes = [&'static str; 2];
pub(in crate::legalize) const FILLERS: Prefixes = ["FILLER_", "ariadne_filler_"];
pub(in crate::legalize) const TAPS: Prefixes = ["TAP_", "ariadne_tap_"];

pub(in crate::legalize) struct Names<'a> {
    prefixes: Prefixes,
    regions: Vec<(RegionType, Vec<Rect>)>,
    taken: HashSet<&'a str>,
    literal: HashMap<&'a str, Vec<usize>>,
    patterns: Vec<(&'a str, usize)>,
    used: [HashSet<u64>; 2],
    // A number skipped for one set of compatible regions may still be
    // available to a filler with a different footprint.
    next: HashMap<Vec<bool>, [Option<u64>; 2]>,
}

impl<'a> Names<'a> {
    pub(in crate::legalize) fn new(
        design: &'a Design,
        declared: &HashMap<&str, usize>,
        prefixes: Prefixes,
    ) -> Self {
        let mut literal: HashMap<&str, Vec<usize>> = HashMap::new();
        let mut patterns = Vec::new();
        for group in &design.groups {
            let Some(region) = group.region.as_deref() else {
                continue;
            };
            let region = declared[region];
            for member in &group.members {
                if is_pattern(member) {
                    patterns.push((member.as_str(), region));
                } else {
                    literal.entry(member).or_default().push(region);
                }
            }
        }
        // Existing endpoints keep their meaning, even if a component is absent.
        let endpoints = design
            .nets
            .iter()
            .chain(&design.special_nets)
            .flat_map(|net| &net.connections)
            .filter_map(|connection| match connection {
                Connection::Component { component, .. } => Some(component.as_str()),
                Connection::Pin(_) => None,
            });
        Self {
            prefixes,
            regions: design
                .regions
                .iter()
                .map(|region| (region.region_type(), rects(region)))
                .collect(),
            taken: design
                .components
                .iter()
                .map(|c| c.name.as_str())
                .chain(endpoints)
                .collect(),
            literal,
            patterns,
            used: Default::default(),
            next: HashMap::new(),
        }
    }

    /// A name either has no binding region, or binds to exactly one.
    /// Keep overlapping spans separate: a filler must fit in one region,
    /// even when their union covers the whole row.
    pub(in crate::legalize) fn spans(
        &self,
        run: &SiteInterval,
        fence: Option<usize>,
    ) -> Result<Vec<(i64, i64)>, FillError> {
        let mut compatible: Vec<_> = self
            .regions
            .iter()
            .enumerate()
            .map(|(i, (kind, _))| fence.map_or(*kind == RegionType::Guide, |owner| i == owner))
            .collect();
        let Err(refused) = self.find(&compatible) else {
            return Ok(vec![(0, run.sites)]);
        };
        let mut spans = Vec::new();
        if fence.is_none() {
            for (i, (kind, rects)) in self.regions.iter().enumerate() {
                if *kind == RegionType::Inclusive {
                    compatible[i] = true;
                    if self.find(&compatible).is_ok() {
                        spans.extend(coverage(rects, run).0);
                    }
                    compatible[i] = false;
                }
            }
        }
        if spans.is_empty() {
            return Err(refused);
        }
        spans.sort_unstable();
        Ok(spans)
    }

    pub(in crate::legalize) fn take(
        &mut self,
        fence: Option<usize>,
        footprint: &Rect,
    ) -> Result<String, FillError> {
        let compatible: Vec<_> = self
            .regions
            .iter()
            .enumerate()
            .map(|(index, (kind, rects))| match fence {
                Some(fence) => index == fence,
                None => match kind {
                    RegionType::Guide => true,
                    RegionType::Inclusive => contains(rects, footprint),
                    RegionType::Fence => false,
                },
            })
            .collect();
        let (name, index, number) = self.find(&compatible)?;
        self.used[index].insert(number);
        // Earlier prefixes have been exhausted for this membership.
        let mut next = [Some(0); 2];
        next[..index].fill(None);
        next[index] = number.checked_add(1);
        self.next.insert(compatible, next);
        Ok(name)
    }

    // Probing a candidate must not consume a suffix or advance the cursor.
    fn find(&self, compatible: &[bool]) -> Result<(String, usize, u64), FillError> {
        let mut next = self.next.get(compatible).copied().unwrap_or([Some(0); 2]);
        let mut refused = None;
        for (index, (prefix, cursor)) in self.prefixes.into_iter().zip(&mut next).enumerate() {
            while let Some(number) = *cursor {
                let name = format!("{prefix}{number}");
                *cursor = number.checked_add(1);
                if self.taken.contains(name.as_str()) || self.used[index].contains(&number) {
                    continue;
                }
                let claims = self
                    .literal
                    .get(name.as_str())
                    .into_iter()
                    .flatten()
                    .copied()
                    .chain(
                        self.patterns
                            .iter()
                            .filter(|(pattern, _)| matches(pattern, &name))
                            .map(|&(_, region)| region),
                    );
                if allows(claims, compatible) {
                    return Ok((name, index, number));
                }
                refused = Some(name);
                *cursor = cursor
                    .and_then(|lower| first_suffix(prefix, lower, &self.patterns, compatible));
            }
        }
        Err(FillError::NameClaimed {
            name: refused.unwrap_or_else(|| format!("{}{}", self.prefixes[1], u64::MAX)),
        })
    }
}

fn allows(mut claims: impl Iterator<Item = usize>, compatible: &[bool]) -> bool {
    claims
        .next()
        .is_none_or(|region| compatible[region] && claims.all(|other| other == region))
}

// Unmatched tails of group patterns. Generated names are ASCII, so a
// single byte is a whole character for every transition we make.
type PatternTail<'a> = (&'a [u8], usize);
type State<'a> = Vec<PatternTail<'a>>;

fn advance<'a>(state: &[PatternTail<'a>], byte: u8) -> State<'a> {
    let mut next = Vec::new();
    for &(mut tail, region) in state {
        if tail.starts_with(b"*") {
            next.push((tail, region)); // The star can consume this byte.
            let skipped = tail.iter().take_while(|&&byte| byte == b'*').count();
            tail = &tail[skipped..];
        }
        if let Some((&first, rest)) = tail.split_first() {
            if first == byte || first == b'%' {
                next.push((rest, region));
            }
        }
    }
    next.sort_unstable();
    next.dedup();
    next
}

// Find the smallest allowed decimal suffix at or above the cursor. Search
// digits in order, remembering impossible pattern states at each position
// and bound. Thus even a union of patterns covering every suffix terminates
// without enumerating the numbers it excludes.
fn first_suffix(
    prefix: &str,
    lower: u64,
    patterns: &[(&str, usize)],
    compatible: &[bool],
) -> Option<u64> {
    let state = prefix.bytes().fold(
        patterns
            .iter()
            .map(|(pattern, region)| (pattern.as_bytes(), *region))
            .collect::<State<'_>>(),
        |state, byte| advance(&state, byte),
    );
    let lower = lower.to_string();
    // Canonical decimal spellings have at most 20 digits and no leading
    // zero, except for zero itself.
    let upper = u64::MAX.to_string();
    let mut first = [b'0'; 20];
    first[0] = b'1';
    for length in lower.len()..=upper.len() {
        let lower_bound = if length == lower.len() {
            lower.as_bytes()
        } else {
            &first[..length]
        };
        let upper_bound = if length == upper.len() {
            upper.as_bytes()
        } else {
            &[b'9'; 20][..length]
        };
        let mut search = SuffixSearch {
            lower: lower_bound,
            upper: upper_bound,
            compatible,
            failed: HashSet::new(),
        };
        if let Some(number) = search.complete(state.clone(), 0, 0, true, true) {
            return Some(number);
        }
    }
    None
}

struct SuffixSearch<'a, 'pattern> {
    lower: &'a [u8],
    upper: &'a [u8],
    compatible: &'a [bool],
    failed: HashSet<(usize, bool, bool, State<'pattern>)>,
}

impl<'pattern> SuffixSearch<'_, 'pattern> {
    fn complete(
        &mut self,
        state: State<'pattern>,
        depth: usize,
        number: u64,
        at_lower: bool,
        at_upper: bool,
    ) -> Option<u64> {
        let key = (depth, at_lower, at_upper, state);
        if self.failed.contains(&key) {
            return None;
        }
        let state = &key.3;
        if depth == self.lower.len() {
            let claims = state
                .iter()
                .filter(|(tail, _)| tail.iter().all(|&byte| byte == b'*'))
                .map(|&(_, region)| region);
            if allows(claims, self.compatible) {
                return Some(number);
            }
        } else {
            let low = if at_lower { self.lower[depth] } else { b'0' };
            let high = if at_upper { self.upper[depth] } else { b'9' };
            for byte in low..=high {
                if let Some(found) = self.complete(
                    advance(state, byte),
                    depth + 1,
                    number * 10 + u64::from(byte - b'0'),
                    at_lower && byte == low,
                    at_upper && byte == high,
                ) {
                    return Some(found);
                }
            }
        }
        self.failed.insert(key);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::first_suffix;

    #[test]
    fn name_search_skips_wildcards_covering_whole_lengths() {
        let patterns: Vec<_> = (1..19)
            .map(|len| format!("FILLER_{}", "%".repeat(len)))
            .collect();
        let patterns: Vec<_> = patterns
            .iter()
            .map(|pattern| (pattern.as_str(), 0))
            .collect();
        assert_eq!(
            first_suffix("FILLER_", 0, &patterns, &[false]),
            Some(1_000_000_000_000_000_000),
        );
    }

    #[test]
    fn name_search_detects_combined_claims_that_leave_no_number() {
        let endings = ["*0", "*1", "*2", "*3", "*4", "*5", "*6", "*7", "*8", "*9"];
        let patterns = endings.map(|ending| (ending, 0));
        assert_eq!(first_suffix("FILLER_", 0, &patterns, &[false]), None);
        let conflicting = [("FILLER_*", 0), ("*%*", 1)];
        assert_eq!(first_suffix("FILLER_", 0, &conflicting, &[true; 2]), None);
        assert_eq!(
            first_suffix("FILLER_", u64::MAX, &[("*5", 0)], &[false]),
            None
        );
        assert_eq!(first_suffix("FILLER_", u64::MAX, &[], &[]), Some(u64::MAX));
    }
}
