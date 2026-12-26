//! Necessary capacity bounds for partial placement blockages.
use super::regions::{
    allowed_rows, Confinement, Demand, OwnedInterval, HORIZONTAL, ORIENTATION_MASKS,
};
use super::{LegalizeError, Model, Partial, Rect, SiteInterval};
use std::collections::BTreeMap;

/// Overlap exceeds the allowed width exactly when both ends of the cluster
/// cross the cap's endpoints moved inwards by that width. Translate that
/// open DBU range to an inclusive range of integer site starts.
pub(super) fn forbidden_starts(
    interval: &SiteInterval,
    sites: i64,
    cap: Rect,
    room: i128,
) -> Option<(i128, i128)> {
    let height = i128::from(cap.y1.min(interval.y + interval.site_height))
        - i128::from(cap.y0.max(interval.y));
    if height <= 0 {
        return None;
    }
    let pitch = i128::from(interval.site_width);
    let width = i128::from(sites) * pitch;
    let allowed = room / height;
    if allowed >= width.min(i128::from(cap.x1) - i128::from(cap.x0)) {
        return None;
    }
    let left = i128::from(cap.x0) + allowed - width - i128::from(interval.x);
    let right = i128::from(cap.x1) - allowed - i128::from(interval.x);
    Some((left.div_euclid(pitch) + 1, (right - 1).div_euclid(pitch)))
}

impl Partial {
    fn shortfall(&self, required: i128) -> LegalizeError {
        LegalizeError::PartialCapacity {
            blockage: self.blockage,
            required,
            available: self.capacity,
        }
    }

    /// First and last site in this run whose charge alone exceeds the cap.
    pub(super) fn unusable_sites(&self, run: &SiteInterval) -> Option<(i64, i64)> {
        let (lo, hi) = forbidden_starts(run, 1, self.rect, self.capacity)?;
        let lo = lo.max(0);
        let hi = hi.min(i128::from(run.sites - 1));
        (lo <= hi).then_some((lo as i64, hi as i64))
    }

    /// Remove sites whose individual charge exceeds the entire budget. A
    /// row of any length has at most one such range for this rectangle.
    /// Return the least charge of a removed site, attained at a range end.
    fn cut_unusable_sites(&self, runs: &mut Vec<SiteInterval>) -> Option<i128> {
        let mut kept = Vec::new();
        let mut least = None;
        for &run in runs.iter() {
            let Some((lo, hi)) = self.unusable_sites(&run) else {
                kept.push(run);
                continue;
            };
            for site in [lo, hi] {
                let area = self.rect.shared_area(&run.footprint(site, 1));
                least = Some(least.unwrap_or(area).min(area));
            }
            if lo > 0 {
                kept.push(SiteInterval { sites: lo, ..run });
            }
            if hi + 1 < run.sites {
                kept.push(SiteInterval {
                    x: run.x + (hi + 1) * run.site_width,
                    sites: run.sites - hi - 1,
                    ..run
                });
            }
        }
        *runs = kept;
        least
    }
}

#[derive(Clone, Copy, Default)]
struct Need {
    area: i128,
    widest: i64,
}

/// All cells share each rectangle's budget, while only a subset of the
/// free sites may be reachable by cells of a given region and site type.
pub(super) fn check_partial_capacity(
    model: &Model<'_>,
    confinement: &Confinement,
    demands: &[Demand],
    owned: &[OwnedInterval],
) -> Result<(), LegalizeError> {
    let caps: Vec<_> = model
        .partials
        .iter()
        .filter(|cap| cap.capacity < cap.usable)
        .collect();
    if caps.is_empty() || demands.is_empty() {
        return Ok(());
    }
    let overflow = || LegalizeError::Overflow {
        subject: format!("partial blockage {}", caps[0].blockage),
    };
    let mut total = 0_i128;
    let mut groups = BTreeMap::<_, [Need; ORIENTATION_MASKS]>::new();
    for demand in demands {
        let cell = &model.cells[demand.component];
        let area = i128::from(cell.size.0) * i128::from(cell.size.1);
        total = total.checked_add(area).ok_or_else(overflow)?;
        let mask = allowed_rows(cell.symmetry, model.sites[demand.site].symmetric_y);
        let counts = groups
            .entry((confinement.confined[demand.component], demand.site))
            .or_default();
        counts[mask].area += area;
        counts[mask].widest = counts[mask].widest.max(demand.sites);
    }
    let orientation = |run: &SiteInterval| {
        1 << HORIZONTAL
            .iter()
            .position(|&o| o == run.orientation)
            .expect("supported row orientation")
    };
    // A shared budget can bind across several classes even when each
    // class by itself would fit. Count each reachable interval once.
    if groups.len() > 1 {
        let all = owned
            .iter()
            .filter(|piece| {
                let run = &piece.interval;
                groups.iter().any(|(&(region, site), counts)| {
                    model.rows[run.row].site == site
                        && confinement.admits_class(region, &piece.owners)
                        && counts
                            .iter()
                            .enumerate()
                            .any(|(mask, need)| need.area > 0 && mask & orientation(run) != 0)
                })
            })
            .map(|piece| piece.interval)
            .collect();
        check_runs(
            model,
            &caps,
            all,
            Need {
                area: total,
                widest: 0,
            },
        )?;
    }

    // What each class must put inside each rectangle. The classes hold
    // different cells, so these add up.
    let mut forced = vec![0_i128; caps.len()];
    for ((region, site), counts) in groups {
        let mut runs = confinement.runs(owned, region);
        runs.retain(|run| model.rows[run.row].site == site);
        // As in the regional site-capacity check, members restricted to
        // any subset of the four orientations must fit there together.
        let present = (0..ORIENTATION_MASKS)
            .filter(|&mask| counts[mask].area > 0)
            .fold(0, |union, mask| union | mask);
        for subset in 1..ORIENTATION_MASKS {
            let mut need = Need::default();
            let mut used = 0;
            for (mask, count) in counts.iter().enumerate() {
                if count.area > 0 && mask & subset == mask {
                    used |= mask;
                    need.area += count.area;
                    need.widest = need.widest.max(count.widest);
                }
            }
            if used == subset {
                let admitted = runs
                    .iter()
                    .copied()
                    .filter(|run| orientation(run) & subset != 0)
                    .collect();
                let least = check_runs(model, &caps, admitted, need)?;
                if subset == present {
                    for (sum, least) in forced.iter_mut().zip(least) {
                        *sum = sum.checked_add(least).ok_or_else(overflow)?;
                    }
                }
            }
        }
    }
    for (cap, required) in caps.iter().zip(forced) {
        if required > cap.capacity {
            return Err(cap.shortfall(required));
        }
    }
    Ok(())
}

/// Filling all accessible sites outside a cap gives a lower bound on the
/// demand inside it. Removing individually impossible sites first lets
/// overlapping zero-capacity rectangles exclude their union exactly once.
/// Returns that bound for each of `caps`.
fn check_runs(
    model: &Model<'_>,
    caps: &[&Partial],
    mut runs: Vec<SiteInterval>,
    need: Need,
) -> Result<Vec<i128>, LegalizeError> {
    let area = |rect: &Rect, runs: &[SiteInterval]| {
        rect.usable_area(runs)
            .ok_or_else(|| LegalizeError::Overflow {
                subject: format!("partial blockage {}", caps[0].blockage),
            })
    };
    let mut available = area(&model.die, &runs)?;
    let fits_width = |runs: &[SiteInterval]| runs.iter().any(|run| run.sites >= need.widest);
    let initially_wide_enough = fits_width(&runs);
    for &cap in caps {
        let inside = area(&cap.rect, &runs)?;
        if inside <= cap.capacity {
            continue;
        }
        let required = need.area - (available - inside);
        if required > cap.capacity {
            return Err(cap.shortfall(required));
        }
        if let Some(least) = cap.cut_unusable_sites(&mut runs) {
            available = area(&model.die, &runs)?;
            if need.area > available || (initially_wide_enough && !fits_width(&runs)) {
                return Err(cap.shortfall(least));
            }
        }
    }

    let least = caps
        .iter()
        .map(|cap| Ok((need.area - (available - area(&cap.rect, &runs)?)).max(0)))
        .collect::<Result<Vec<_>, LegalizeError>>()?;

    // On the surviving sites, disjoint cap reductions add. Overlapping
    // positive caps keep their independent budgets.
    let mut reductions = Vec::new();
    for &cap in caps {
        let loss = area(&cap.rect, &runs)? - cap.capacity;
        if loss > 0 {
            reductions.push((cap, loss));
        }
    }
    if reductions.is_empty() {
        return Ok(least);
    }
    let mut by_edge = reductions.clone();
    reductions.sort_by_key(|&(_, loss)| std::cmp::Reverse(loss));
    by_edge.sort_by_key(|&(cap, _)| (cap.rect.x1, cap.rect.y1));
    for order in [reductions, by_edge] {
        let mut chosen: Vec<&Partial> = Vec::new();
        let mut remaining = available;
        for (cap, loss) in order {
            if chosen.iter().all(|other| !other.rect.overlaps(&cap.rect)) {
                chosen.push(cap);
                remaining -= loss;
            }
        }
        if need.area > remaining {
            let cap = chosen
                .into_iter()
                .min_by_key(|cap| (cap.blockage, cap.nth))
                .expect("a positive reduction");
            return Err(cap.shortfall(cap.capacity + (need.area - remaining)));
        }
    }
    Ok(least)
}
