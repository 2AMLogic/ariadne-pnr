/// Whether a closed box (including a point or segment) lies in a union of
/// closed rectangles. Between consecutive Y edges the X intervals are
/// constant. Returns `None` when the comparison budget runs out.
pub(super) fn covers(
    rectangles: &[[i128; 4]],
    target: [i128; 4],
    budget: &mut usize,
) -> Option<bool> {
    *budget = budget.checked_sub(rectangles.len())?;
    if rectangles
        .iter()
        .any(|p| p[0] <= target[0] && p[1] <= target[1] && p[2] >= target[2] && p[3] >= target[3])
    {
        return Some(true);
    }
    let mut ys = vec![target[1], target[3]];
    let mut pieces: Vec<_> = rectangles
        .iter()
        .filter(|p| {
            p[0] <= target[2] && target[0] <= p[2] && p[1] <= target[3] && target[1] <= p[3]
        })
        .collect();
    for p in &pieces {
        ys.extend([p[1].max(target[1]), p[3].min(target[3])]);
    }
    ys.sort_unstable();
    ys.dedup();
    if ys.len() == 1 {
        ys.push(target[3]); // The target is a horizontal segment or point.
    }
    *budget = budget.checked_sub(pieces.len().saturating_mul(ys.len() - 1))?;
    pieces.sort_unstable_by_key(|p| p[0]);
    Some(ys.windows(2).all(|strip| {
        let mut end = target[0];
        for p in &pieces {
            if p[0] > end {
                break;
            }
            if p[1] <= strip[0] && p[3] >= strip[1] {
                end = end.max(p[2]);
                if end >= target[2] {
                    return true;
                }
            }
        }
        false
    }))
}
