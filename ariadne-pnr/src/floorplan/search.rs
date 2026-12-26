//! The search: a depth-first branch-and-bound over every prefix when the
//! tree fits the budget, otherwise a greedy construction and simulated
//! annealing under an overlap and capacity penalty. The documentation of
//! [`super`] states both and the order they visit candidates in.

use super::model::{Choice, Cost, Model, Placed};
use super::{FloorplanError, Infeasible};
use std::cmp::Ordering;

/// What the search found.
pub(crate) struct Solution {
    pub state: Vec<Placed>,
    pub cost: Cost,
    pub total: i128,
    pub evaluations: u64,
    /// Whether every prefix was visited, which proves the optimum.
    pub exhaustive: bool,
}

/// Searches within `budget` candidate evaluations.
pub(crate) fn search(
    model: &Model<'_>,
    budget: u64,
    seed: u64,
) -> Result<Solution, FloorplanError> {
    if model.nodes() <= u128::from(budget) {
        exhaustive(model, budget)
    } else {
        local(model, budget, seed)
    }
}

/// Whether `(total, state)` beats the incumbent under the tie-breaking rule.
fn beats(incumbent: Option<&(i128, Vec<Placed>)>, total: i128, state: &[Placed]) -> bool {
    match incumbent {
        None => true,
        Some((best, best_state)) => match total.cmp(best) {
            Ordering::Less => true,
            Ordering::Equal => state < best_state.as_slice(),
            Ordering::Greater => false,
        },
    }
}

/// Visits every prefix of every feasible placement in the tie-breaking
/// order, pruned where a prefix is infeasible or costs as much as the
/// incumbent.
fn exhaustive(model: &Model<'_>, budget: u64) -> Result<Solution, FloorplanError> {
    let blocks = model.blocks.len();
    let mut state = vec![Placed::FIRST; blocks];
    let mut best: Option<(i128, Vec<Placed>)> = None;
    let mut used = 0_u64;
    let completed = descend(model, &mut state, 0, &mut best, &mut used, budget)?;
    let Some((total, state)) = best else {
        // With no incumbent nothing was pruned by cost, so a completed
        // search proves that there is no placement.
        return Err(if completed {
            no_placement(model).into()
        } else {
            FloorplanError::BudgetExhausted { budget, used }
        });
    };
    Ok(Solution {
        cost: model.cost(&state, blocks)?,
        total,
        state,
        evaluations: used,
        exhaustive: completed,
    })
}

fn descend(
    model: &Model<'_>,
    state: &mut [Placed],
    depth: usize,
    best: &mut Option<(i128, Vec<Placed>)>,
    used: &mut u64,
    budget: u64,
) -> Result<bool, FloorplanError> {
    for candidate in model.blocks[depth].placements() {
        if *used == budget {
            return Ok(false);
        }
        *used += 1;
        state[depth] = candidate;
        if !model.alone(depth, candidate) || !model.prefix_ok(state, depth) {
            continue;
        }
        // Adding blocks can only widen the envelope and net bounding boxes.
        let total = model.cost(state, depth + 1)?.total(model.weights)?;
        if best
            .as_ref()
            .is_some_and(|(incumbent, _)| total >= *incumbent)
        {
            continue;
        }
        if depth + 1 == state.len() {
            *best = Some((total, state.to_vec()));
        } else if !descend(model, state, depth + 1, best, used, budget)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The blocks at fault when no placement exists: those with no feasible
/// cell even alone, or else all of them together.
fn no_placement(model: &Model<'_>) -> Infeasible {
    let alone = |block: usize| {
        model.blocks[block]
            .placements()
            .any(|p| model.alone(block, p))
    };
    let mut blocks: Vec<usize> = (0..model.blocks.len()).filter(|&b| !alone(b)).collect();
    if blocks.is_empty() {
        blocks = (0..model.blocks.len()).collect();
    }
    Infeasible::NoPlacement {
        blocks: blocks
            .into_iter()
            .map(|block| model.blocks[block].name.clone())
            .collect(),
    }
}

/// The blocks by decreasing largest footprint area, then by index.
fn construction_order(model: &Model<'_>) -> Vec<usize> {
    let mut order: Vec<usize> = (0..model.blocks.len()).collect();
    order.sort_by_key(|&block| {
        let largest = model.blocks[block]
            .choices
            .iter()
            .map(|choice| i128::from(choice.width) * i128::from(choice.height))
            .max()
            .unwrap_or(0);
        (std::cmp::Reverse(largest), block)
    });
    order
}

/// Places each block in turn where it costs least with those already
/// placed, and returns the state with the blocks it could place. A block
/// it could not takes its fallback cell and stays unplaced.
fn construct(
    model: &Model<'_>,
    budget: u64,
    used: &mut u64,
) -> Result<Vec<Placed>, FloorplanError> {
    let blocks = model.blocks.len();
    let mut state: Vec<Placed> = model
        .blocks
        .iter()
        .map(|block| block.placements().next().expect("every block has a cell"))
        .collect();
    let mut placed = vec![false; blocks];
    for block in construction_order(model) {
        let mut best: Option<(i128, Placed)> = None;
        for trial in model.blocks[block].placements() {
            if *used == budget {
                break;
            }
            *used += 1;
            if !model.alone(block, trial) {
                continue;
            }
            if (0..blocks)
                .any(|other| placed[other] && !model.pair_ok(block, trial, other, state[other]))
            {
                continue;
            }
            state[block] = trial;
            let total = model
                .cost_with(&state, |b| b == block || placed[b])?
                .total(model.weights)?;
            if best.as_ref().is_none_or(|(cost, _)| total < *cost) {
                best = Some((total, trial));
            }
        }
        if let Some((_, trial)) = best {
            state[block] = trial;
            placed[block] = true;
        }
        if *used == budget {
            break;
        }
    }
    Ok(state)
}

/// A splitmix64 generator of numbers in `[0, 1)` and of words below a bound.
struct Random(u64);

impl Random {
    fn word(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn next(&mut self) -> f64 {
        (self.word() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.word() % bound.max(1)
    }

    fn block(&mut self, blocks: usize) -> usize {
        self.below(blocks as u64) as usize
    }
}

/// A random change of `current`: a shift, a relocation, a swap of two
/// blocks' cells, or a change of choice in place. `None` when the change
/// lands off the straps or outside a choice's cells.
fn propose(model: &Model<'_>, current: &[Placed], random: &mut Random) -> Option<Vec<Placed>> {
    let blocks = current.len();
    let mut trial = current.to_vec();
    let block = random.block(blocks);
    let choices = &model.blocks[block].choices;
    let cell = |index: usize, random: &mut Random| -> Option<Placed> {
        let choice = &choices[index];
        if choice.xs.is_empty() || choice.ys.is_empty() {
            return None;
        }
        Some(Placed {
            choice: index,
            sx: choice.xs.get(random.below(choice.xs.len())),
            sy: choice.ys.get(random.below(choice.ys.len())),
        })
    };
    match random.below(4) {
        0 => {
            let choice = &choices[current[block].choice];
            let (sx, sy) = (
                current[block].sx.checked_add(random.below(9) as i64 - 4)?,
                current[block].sy.checked_add(random.below(9) as i64 - 4)?,
            );
            if !choice.xs.contains(sx) || !choice.ys.contains(sy) {
                return None;
            }
            trial[block].sx = sx;
            trial[block].sy = sy;
        }
        1 => trial[block] = cell(random.block(choices.len()), random)?,
        2 if blocks > 1 => {
            let other = random.block(blocks - 1);
            let other = other + usize::from(other >= block);
            let (a, b) = (
                &model.blocks[block].choices[current[block].choice],
                &model.blocks[other].choices[current[other].choice],
            );
            if !a.xs.contains(current[other].sx)
                || !a.ys.contains(current[other].sy)
                || !b.xs.contains(current[block].sx)
                || !b.ys.contains(current[block].sy)
            {
                return None;
            }
            (trial[block].sx, trial[other].sx) = (trial[other].sx, trial[block].sx);
            (trial[block].sy, trial[other].sy) = (trial[other].sy, trial[block].sy);
        }
        _ => {
            let choice = random.block(choices.len());
            if choice == current[block].choice {
                return None;
            }
            let candidate = &choices[choice];
            if !candidate.xs.contains(current[block].sx)
                || !candidate.ys.contains(current[block].sy)
            {
                return None;
            }
            trial[block].choice = choice;
        }
    }
    Some(trial)
}

/// A relocation of a random block to a random cell that has one.
fn relocate(model: &Model<'_>, current: &[Placed], random: &mut Random) -> Vec<Placed> {
    let mut trial = current.to_vec();
    for _ in 0..current.len() {
        let block = random.block(current.len());
        let has_cell = |choice: &Choice| !choice.xs.is_empty() && !choice.ys.is_empty();
        let choices: Vec<usize> = (0..model.blocks[block].choices.len())
            .filter(|&c| has_cell(&model.blocks[block].choices[c]))
            .collect();
        let Some(&choice) = choices.get(random.below(choices.len() as u64) as usize) else {
            continue;
        };
        let candidate = &model.blocks[block].choices[choice];
        trial[block] = Placed {
            choice,
            sx: candidate.xs.get(random.below(candidate.xs.len())),
            sy: candidate.ys.get(random.below(candidate.ys.len())),
        };
        return trial;
    }
    trial
}

/// Keep the score used for annealing distinct from the cost of a feasible incumbent.
struct Evaluation {
    cost: i128,
    penalty: i128,
}

impl Evaluation {
    fn penalized(&self) -> u128 {
        // Both nonnegative terms fit in i128, so their sum fits in u128.
        self.cost as u128 + self.penalty as u128
    }
}

fn evaluate(model: &Model<'_>, state: &[Placed]) -> Result<Evaluation, FloorplanError> {
    Ok(Evaluation {
        cost: model.cost(state, state.len())?.total(model.weights)?,
        penalty: model.penalty(state)?,
    })
}

/// Improves a construction by simulated annealing and keeps the best
/// feasible placement it meets. Without transcendental functions, so that
/// every platform accepts the same moves: a worsening move is accepted
/// with probability `T / (T + delta)`, `T` starts at a hundredth of the
/// construction's objective and halves twelve times over the budget, and
/// every fourth halving returns to the incumbent. Once the current
/// placement is feasible it stays feasible: a trial that violates
/// something is refused outright, and the penalty only serves to repair a
/// construction that failed.
fn local(model: &Model<'_>, budget: u64, seed: u64) -> Result<Solution, FloorplanError> {
    const HALVINGS: u64 = 12;
    let mut used = 0_u64;
    let mut current = construct(model, budget, &mut used)?;
    let mut current_score = evaluate(model, &current)?;
    let mut best: Option<(i128, Vec<Placed>)> = None;
    if current_score.penalty == 0 {
        best = Some((current_score.cost, current.clone()));
    }
    let mut temperature = (current_score.penalized().max(1) as f64) * 0.01;
    let every = (budget - used) / HALVINGS + 1;
    let mut since = 0_u64;
    let mut halvings = 0_u64;
    let mut random = Random(seed);
    while used < budget {
        let trial = match propose(model, &current, &mut random) {
            Some(trial) => trial,
            None => relocate(model, &current, &mut random),
        };
        used += 1;
        let score = evaluate(model, &trial)?;
        if score.penalty == 0 && beats(best.as_ref(), score.cost, &trial) {
            best = Some((score.cost, trial.clone()));
        }
        if current_score.penalty == 0 && score.penalty > 0 {
            continue;
        }
        if score.penalized() > current_score.penalized() {
            let delta = (score.penalized() - current_score.penalized()) as f64;
            if random.next() >= temperature / (temperature + delta) {
                continue;
            }
        }
        current = trial;
        current_score = score;
        since += 1;
        if since == every {
            temperature *= 0.5;
            since = 0;
            halvings += 1;
            if halvings.is_multiple_of(4) {
                if let Some((total, state)) = &best {
                    current = state.clone();
                    current_score = Evaluation {
                        cost: *total,
                        penalty: 0,
                    };
                }
            }
        }
    }
    match best {
        Some((total, state)) => Ok(Solution {
            cost: model.cost(&state, state.len())?,
            total,
            state,
            evaluations: used,
            exhaustive: false,
        }),
        None => Err(FloorplanError::BudgetExhausted { budget, used }),
    }
}
