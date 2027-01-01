//! `RECT` patches that bring the metal the router draws up to the minimum
//! `AREA` of its layer. See [`super::flow`], “Minimum area”.
//!
//! The pieces of metal are measured as `ariadne-check` measures them
//! ([`crate::check::area`]), from the route's metal alone: the pins a piece
//! touches count only where no patch is legal. Nets are patched in the inputs' order, each
//! patch a metal obstacle to those after it. A patch is one rectangle that
//! overlaps the piece, along the layer's direction first and across it
//! otherwise; of the legal candidates of a direction the one adding the
//! least metal wins. Only where no patch a wire or the piece wide is legal are
//! wider ones tried. Candidates are the only search: no net is rerouted.

use super::coverage::covers;
use super::detailed;
use super::inputs::{Inputs, RoutingSpacing};
use super::{gap, rect_width};
use crate::check::area::{self, Island, Metal};
use crate::check::drawn_metal;
use crate::def::Design;
use crate::lef::{Direction, LayerKind, Technology};
use std::collections::{BTreeSet, HashMap};

/// `[x0, y0, x1, y1]` in twice the DEF database units.
type Rect = [i128; 4];

/// Comparisons one coverage test may make.
const COVER_BUDGET: usize = 1 << 22;
/// The most cells of the index one shape is listed in; a larger one is
/// compared with every query.
const MAX_CELLS: i128 = 64;
/// Where a patch may sit beside the rectangle it grows from: the eighths of
/// its added length that lie before that rectangle.
const ALIGNMENTS: [i128; 7] = [0, 8, 4, 2, 6, 1, 7];

/// A patch to write: the `RECT` of a one-point wire of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Patch {
    /// The net, indexed as [`Inputs::nets`].
    pub net: usize,
    /// The LEF name of the layer.
    pub layer: String,
    /// The point of the wire, in DBU.
    pub at: (i64, i64),
    /// The `RECT` about that point.
    pub rect: [i64; 4],
}

/// Why no patch was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Failure {
    /// The design's metal cannot be drawn.
    Undrawable { net: String, reason: String },
    /// No candidate is legal for a piece of a net.
    NoPatch {
        net: String,
        layer: String,
        /// The piece's bounding box in DBU, rounded outward.
        bbox: [i64; 4],
    },
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Shape {
    pub layer: usize,
    pub rect: Rect,
    pub rule_width: i128,
    /// The net, indexed as the design's physical nets; `None` for metal
    /// that is foreign to every net.
    pub net: Option<usize>,
}

/// A uniform grid over the shapes of each layer.
pub(crate) struct Index {
    step: i128,
    pub shapes: Vec<Shape>,
    cells: HashMap<(usize, i128, i128), Vec<usize>>,
    large: HashMap<usize, Vec<usize>>,
}

impl Index {
    pub(crate) fn new(step: i128) -> Self {
        Self {
            step: step.max(1),
            shapes: Vec::new(),
            cells: HashMap::new(),
            large: HashMap::new(),
        }
    }

    fn span(&self, [x0, y0, x1, y1]: Rect) -> ([i128; 4], i128) {
        let [a, b, c, d] = [x0, y0, x1, y1].map(|v| v.div_euclid(self.step));
        ([a, b, c, d], (c - a + 1).saturating_mul(d - b + 1))
    }

    pub(crate) fn push(&mut self, shape: Shape) {
        let at = self.shapes.len();
        let ([a, b, c, d], count) = self.span(shape.rect);
        if count > MAX_CELLS {
            self.large.entry(shape.layer).or_default().push(at);
        } else {
            for x in a..=c {
                for y in b..=d {
                    self.cells.entry((shape.layer, x, y)).or_default().push(at);
                }
            }
        }
        self.shapes.push(shape);
    }

    /// The shapes of `layer` within `reach` of the query, possibly with extras.
    pub(crate) fn near(
        &self,
        layer: usize,
        [x0, y0, x1, y1]: Rect,
        reach: i128,
    ) -> BTreeSet<usize> {
        let query = [x0 - reach, y0 - reach, x1 + reach, y1 + reach];
        let ([a, b, c, d], count) = self.span(query);
        // A large spacing can make walking even the empty cells prohibitive.
        if count > MAX_CELLS.max(self.cells.len() as i128) {
            return self
                .shapes
                .iter()
                .enumerate()
                .filter_map(|(i, s)| {
                    let (dx, dy) = gap(&s.rect, &query);
                    (s.layer == layer && dx <= 0 && dy <= 0).then_some(i)
                })
                .collect();
        }
        let mut found: BTreeSet<usize> = self
            .large
            .get(&layer)
            .into_iter()
            .flatten()
            .copied()
            .collect();
        for x in a..=c {
            for y in b..=d {
                found.extend(self.cells.get(&(layer, x, y)).into_iter().flatten());
            }
        }
        found
    }
}

/// What the patches of one layer must satisfy.
struct Rules {
    spacing: RoutingSpacing,
    /// The layer's wire width in DBU.
    width: i128,
    horizontal: bool,
}

struct Field<'a> {
    index: Index,
    die: Option<Rect>,
    /// The manufacturing grid in DBU.
    grid: i128,
    /// The guides of the net being patched, by LEF layer.
    guides: &'a HashMap<usize, Vec<Rect>>,
}

impl Field<'_> {
    /// Whether `patch`, growing the piece `rects` of `net`, adds no short,
    /// spacing violation, same-net gap or metal outside the die and guides.
    fn legal(&self, net: usize, layer: usize, rules: &Rules, patch: Rect) -> bool {
        if let Some(die) = self.die {
            if patch[0] < die[0] || patch[1] < die[1] || patch[2] > die[2] || patch[3] > die[3] {
                return false;
            }
        }
        let guided = self
            .guides
            .get(&layer)
            .and_then(|guides| covers(guides, patch, &mut COVER_BUDGET.clone()));
        if guided != Some(true) {
            return false;
        }
        let [x0, y0, x1, y1] = patch;
        let near = self.index.near(layer, patch, rules.spacing.radius());
        // Each overlapping part can trigger a range, even if another is wider.
        let spacing = near
            .iter()
            .map(|&i| &self.index.shapes[i])
            .filter(|shape| {
                let (dx, dy) = gap(&shape.rect, &patch);
                shape.net == Some(net) && dx < 0 && dy < 0
            })
            .map(|shape| rules.spacing.for_width(shape.rule_width))
            .fold(rules.spacing.for_width(rect_width(patch)), i128::max);
        let own: Vec<Rect> = near
            .iter()
            .map(|&i| &self.index.shapes[i])
            .filter(|shape| shape.net == Some(net))
            .map(|shape| shape.rect)
            .chain([patch])
            .collect();
        near.iter().all(|&i| {
            let other = &self.index.shapes[i];
            let clearance = spacing.max(rules.spacing.for_width(other.rule_width));
            let (dx, dy) = gap(&patch, &other.rect);
            if dx >= clearance.max(1) || dy >= clearance.max(1) {
                return true;
            }
            if other.net != Some(net) {
                return false;
            }
            // Metal of the net that overlaps or shares an edge joins.
            if dx <= 0 && dy <= 0 && (dx, dy) != (0, 0) {
                return true;
            }
            // Else the opening between the two must be metal already.
            let span = |lo: i128, hi: i128| {
                let (a, b) = (lo.min(hi), lo.max(hi));
                if a == b {
                    (a - 1, b + 1)
                } else {
                    (a, b)
                }
            };
            let (left, right) = span(x0.max(other.rect[0]), x1.min(other.rect[2]));
            let (low, high) = span(y0.max(other.rect[1]), y1.min(other.rect[3]));
            covers(&own, [left, low, right, high], &mut COVER_BUDGET.clone()) == Some(true)
        })
    }
}

/// The candidate patches of a piece, best first: whether each runs
/// across the layer's direction, the area of the grown piece and the
/// rectangle. Thin candidates are a wire or the piece wide; `wide` ones
/// grow both dimensions, and may lie against the edges of a guide.
pub(crate) fn candidates(
    grid: i128,
    guides: &[Rect],
    width: i128,
    horizontal: bool,
    rects: &[Rect],
    island: &Island,
    wide: bool,
) -> Vec<(bool, i128, Rect)> {
    let down = |v: i128| v.div_euclid(grid) * grid;
    let up = |v: i128| down(v + grid - 1);
    // In DBU, rounded outward to the grid.
    let outward = |r: Rect| {
        [
            down(r[0].div_euclid(2)),
            down(r[1].div_euclid(2)),
            up((r[2] + 1).div_euclid(2)),
            up((r[3] + 1).div_euclid(2)),
        ]
    };
    let least_width = up(width);
    let mut bases: Vec<Rect> = rects.iter().copied().map(outward).collect();
    bases.push(outward(island.bbox));
    bases.sort_unstable();
    bases.dedup();
    let mut found = BTreeSet::new();
    let preferred = usize::from(!horizontal);
    for axis in [preferred, 1 - preferred] {
        let cross = 1 - axis;
        for base in &bases {
            let size = base[cross + 2] - base[cross];
            let centre = |wide: i128| down((base[cross] + base[cross + 2] - wide).div_euclid(2));
            // The guides about the base, in DBU and on the grid.
            let guides: Vec<Rect> = guides
                .iter()
                .map(|g| {
                    [
                        up((g[0] + 1).div_euclid(2)),
                        up((g[1] + 1).div_euclid(2)),
                        down(g[2].div_euclid(2)),
                        down(g[3].div_euclid(2)),
                    ]
                })
                .filter(|g| {
                    let (dx, dy) = gap(g, base);
                    wide && dx <= 0 && dy <= 0
                })
                .collect();
            let spans = if wide {
                // Widths an eighth apart, up to where the length is one wire.
                let most = up(island.required / (4 * least_width.max(1)) + 1);
                let mut widths = BTreeSet::new();
                let mut next = least_width.max(grid);
                while next < most {
                    widths.insert(next);
                    next += down(next / 8).max(grid);
                }
                widths.insert(most);
                widths.extend(guides.iter().map(|g| g[cross + 2] - g[cross]));
                let mut spans = BTreeSet::new();
                for width in widths.into_iter().filter(|&w| w > least_width) {
                    let mut starts = vec![centre(width), base[cross], base[cross + 2] - width];
                    for g in &guides {
                        starts.extend([g[cross], g[cross + 2] - width]);
                    }
                    spans.extend(starts.into_iter().map(|low| (low, low + width)));
                }
                spans.into_iter().collect()
            } else {
                let low = centre(least_width);
                let mut spans = vec![(low, low + least_width)];
                if size >= least_width {
                    spans.push((base[cross], base[cross + 2]));
                }
                spans
            };
            for (low, high) in spans {
                let across = high - low;
                if across <= 0 {
                    continue;
                }
                let length = base[axis + 2] - base[axis];
                // Alone this long, a patch covers the minimum.
                let longest = up(island.required / (4 * across) + 1) + length + least_width;
                // Where it starts along the axis, for a length.
                let mut starts: Vec<(i128, Option<i128>)> =
                    ALIGNMENTS.iter().map(|&eighths| (eighths, None)).collect();
                for g in &guides {
                    starts.extend([(0, Some(g[axis])), (8, Some(g[axis + 2]))]);
                }
                for (eighths, edge) in starts {
                    let at = |long: i128| {
                        let start = match edge {
                            Some(edge) => edge - long * eighths / 8,
                            None => base[axis] - down((long - length) * eighths / 8),
                        };
                        let mut patch = [0; 4];
                        patch[axis] = 2 * start;
                        patch[axis + 2] = 2 * (start + long);
                        patch[cross] = 2 * low;
                        patch[cross + 2] = 2 * high;
                        patch
                    };
                    let grown = |patch: Rect| {
                        let mut all = rects.to_vec();
                        all.push(patch);
                        area::union_area(&all)
                    };
                    // The shortest length, in grid steps, that is enough.
                    let (mut short, mut long) = (least_width / grid, longest / grid);
                    while short < long {
                        let middle = short + (long - short) / 2;
                        if grown(at(middle * grid)) >= island.required {
                            long = middle;
                        } else {
                            short = middle + 1;
                        }
                    }
                    let patch = at(short * grid);
                    // It must take hold of the piece by a full width.
                    let holds = rects.iter().any(|r| {
                        let (dx, dy) = gap(r, &patch);
                        let least = |side: i128| side.min(2 * least_width);
                        -dx >= least(r[2] - r[0]).max(1) && -dy >= least(r[3] - r[1]).max(1)
                    });
                    let total = grown(patch);
                    if holds && total >= island.required {
                        found.insert((axis != preferred, total, patch));
                    }
                }
            }
        }
    }
    found.into_iter().collect()
}

/// The patches that leave no piece of the routed metal of `routed` below its
/// layer's minimum `AREA`. Pieces wired wholly by `input`, the design before
/// routing, are left as they are.
pub(super) fn patches(
    input: &Design,
    routed: &Design,
    technology: &Technology,
    inputs: &Inputs,
    regions: &[Vec<(usize, detailed::Rect)>],
    notch_fills: &[detailed::NotchFill],
) -> Result<Vec<Patch>, Failure> {
    let Some(scale) = routed.scale else {
        return Ok(Vec::new());
    };
    let minimum = |layer: usize| match &technology.layers[layer].kind {
        LayerKind::Routing(routing) => routing
            .min_area
            .map(|least| area::required(least, technology.scale, scale)),
        _ => None,
    };
    if (0..technology.layers.len()).all(|layer| minimum(layer).is_none()) {
        return Ok(Vec::new());
    }
    let draw = |design| {
        drawn_metal(design, technology).map_err(|(net, reason)| Failure::Undrawable { net, reason })
    };
    let names = |design: &Design| -> Vec<String> {
        design
            .physical_nets()
            .iter()
            .map(|net| net.name.to_owned())
            .collect()
    };
    let (old_names, new_names) = (names(input), names(routed));
    let old: BTreeSet<(&str, usize, Rect)> = draw(input)?
        .0
        .iter()
        // A pin's shape that only the route's pad repeats was not wiring.
        .filter(|m| m.wired)
        .map(|m| (old_names[m.net].as_str(), m.layer, m.rect))
        .collect();
    let (metal, other_widths) = draw(routed)?;
    let net_of: HashMap<&str, usize> = new_names
        .iter()
        .enumerate()
        .map(|(at, name)| (name.as_str(), at))
        .collect();
    let layer_of: HashMap<&str, usize> = technology
        .layers
        .iter()
        .enumerate()
        .map(|(at, layer)| (layer.name.as_str(), at))
        .collect();
    let rules: HashMap<usize, Rules> = technology
        .layers
        .iter()
        .enumerate()
        .filter_map(|(at, layer)| {
            let LayerKind::Routing(routing) = &layer.kind else {
                return None;
            };
            Some((
                at,
                Rules {
                    spacing: RoutingSpacing::from_layer(routing)?,
                    width: i128::from(routing.width),
                    horizontal: routing.direction == Direction::Horizontal,
                },
            ))
        })
        .collect();

    // Cells of several wire pitches, so a query meets few of them.
    let step = rules.values().map(|r| 16 * r.width).min().unwrap_or(1);
    let mut index = Index::new(step);
    for obstacle in &inputs.obstacles {
        if let Some(&layer) = layer_of.get(obstacle.layer.as_str()) {
            index.push(Shape {
                layer,
                rect: obstacle.rect,
                rule_width: obstacle.rule_width,
                net: obstacle.net.as_deref().and_then(|n| net_of.get(n)).copied(),
            });
        }
    }
    // The individual rectangles in the area index may be narrower than
    // the conductor a notch joined. Preserve its spacing as patches grow.
    let first_routed = index.shapes.len();
    let mut notches = HashMap::<usize, Vec<(usize, Rect)>>::new();
    for fill in notch_fills {
        let layer = layer_of[inputs.layer_name(fill.layer)];
        if rules
            .get(&layer)
            .is_some_and(|r| r.spacing.width_dependent())
        {
            let net = net_of[inputs.nets[fill.net].name.as_str()];
            notches.entry(layer).or_default().push((net, fill.rect));
        }
    }
    let mut notch_budget = super::inputs::MAX_SHAPE_PROBES;
    let mut by_net: HashMap<usize, Vec<Metal>> = HashMap::new();
    for (at, &m) in metal.iter().enumerate() {
        let others = other_widths.get(&at).into_iter().flatten().copied();
        for rule_width in std::iter::once(m.rule_width).chain(others) {
            index.push(Shape {
                layer: m.layer,
                rect: m.rect,
                rule_width,
                net: Some(m.net),
            });
        }
        by_net.entry(m.net).or_default().push(m);
    }
    let die = routed
        .die_area
        .as_ref()
        .and_then(|die| die.bounds())
        .map(|[(x0, y0), (x1, y1)]| [x0, y0, x1, y1].map(|v| 2 * i128::from(v)));
    let grid = technology
        .manufacturing_grid
        .map_or(1, |grid| i128::from(grid).max(1));
    // The points the written wires of each net visit.
    let points: HashMap<&str, BTreeSet<(i64, i64)>> = routed
        .physical_nets()
        .into_iter()
        .map(|net| {
            let found = net
                .records
                .iter()
                .flat_map(|(record, _)| &record.routes)
                .flat_map(|route| &route.segments)
                .flat_map(|segment| &segment.points)
                .map(|point| point.location)
                .collect();
            (net.name, found)
        })
        .collect();

    let mut out = Vec::new();
    for (input_net, known) in inputs.nets.iter().enumerate() {
        let name = known.name.as_str();
        let Some(&net) = net_of.get(name) else {
            continue;
        };
        let Some(mut own) = by_net.remove(&net) else {
            continue;
        };
        let mut guides: HashMap<usize, Vec<Rect>> = HashMap::new();
        for &(layer, r) in regions.get(input_net).into_iter().flatten() {
            if let Some(&layer) = layer_of.get(inputs.layer_name(layer)) {
                guides
                    .entry(layer)
                    .or_default()
                    .push([r.x0, r.y0, r.x1, r.y1].map(|v| 2 * i128::from(v)));
            }
        }
        let mut field = Field {
            index,
            die,
            grid,
            guides: &guides,
        };
        // A patch is sized from the route's metal alone, so the piece passes
        // without the pins, which a stream of the route does not draw.
        let mut route: Vec<Metal> = own.iter().copied().filter(|m| m.wired).collect();
        // Pieces no patch fits, which pin metal brings up to the minimum.
        let mut settled = BTreeSet::new();
        // Each patch can merge pieces, so they are found again after it.
        while let Some(island) = area::small_islands(&route, minimum)
            .into_iter()
            .find(|island| {
                !settled.contains(&(island.layer, island.bbox))
                    && island.members.iter().any(|&i| {
                        let m = &route[i];
                        !old.contains(&(name, m.layer, m.rect))
                    })
            })
        {
            let layer = island.layer;
            let rects: Vec<Rect> = island.members.iter().map(|&i| route[i].rect).collect();
            // Thin patches first: the wider search is only for where none fits.
            let found = rules.get(&layer).and_then(|rules| {
                [false, true].into_iter().find_map(|wide| {
                    let regions = field.guides.get(&layer).map_or(&[][..], Vec::as_slice);
                    candidates(
                        field.grid,
                        regions,
                        rules.width,
                        rules.horizontal,
                        &rects,
                        &island,
                        wide,
                    )
                    .into_iter()
                    .map(|(.., patch)| patch)
                    .find(|&patch| {
                        field.legal(net, layer, rules, patch)
                            && notches.get(&layer).is_none_or(|fills| {
                                super::inputs::notch::area_patch_clear(
                                    &field.index.shapes,
                                    first_routed,
                                    fills,
                                    Shape {
                                        layer,
                                        rect: patch,
                                        rule_width: rect_width(patch),
                                        net: Some(net),
                                    },
                                    &rules.spacing,
                                    &mut notch_budget,
                                )
                            })
                    })
                })
            });
            if found.is_none() {
                let short_with_pins = area::small_islands(&own, minimum).iter().any(|whole| {
                    whole.layer == layer
                        && whole.members.iter().any(|&i| rects.contains(&own[i].rect))
                });
                if !short_with_pins {
                    settled.insert((layer, island.bbox));
                    continue;
                }
            }
            let Some(patch) = found else {
                let [x0, y0, x1, y1] = island.bbox;
                let dbu = |v: i128| i64::try_from(v).unwrap_or(i64::MAX);
                return Err(Failure::NoPatch {
                    net: name.to_owned(),
                    layer: technology.layers[layer].name.clone(),
                    bbox: [
                        dbu(x0.div_euclid(2)),
                        dbu(y0.div_euclid(2)),
                        dbu((x1 + 1).div_euclid(2)),
                        dbu((y1 + 1).div_euclid(2)),
                    ],
                });
            };
            let metal = Metal {
                net,
                layer,
                rect: patch,
                rule_width: rect_width(patch),
                wired: true,
            };
            own.push(metal);
            route.push(metal);
            field.index.push(Shape {
                layer,
                rect: patch,
                rule_width: rect_width(patch),
                net: Some(net),
            });
            // Anchor the wire at a point of the net on the piece, if any.
            let inside = |(x, y): (i64, i64)| {
                let (x, y) = (2 * i128::from(x), 2 * i128::from(y));
                rects
                    .iter()
                    .any(|r| r[0] <= x && x <= r[2] && r[1] <= y && y <= r[3])
            };
            let dbu = |v: i128| {
                i64::try_from(v).map_err(|_| Failure::Undrawable {
                    net: name.to_owned(),
                    reason: "a patch lies beyond the coordinate range".to_owned(),
                })
            };
            let [x0, y0, x1, y1] = patch.map(|v| v / 2);
            let at = match points
                .get(name)
                .and_then(|found| found.iter().copied().find(|&p| inside(p)))
            {
                Some(at) => at,
                None => (
                    dbu((x0 + x1).div_euclid(2 * grid) * grid)?,
                    dbu((y0 + y1).div_euclid(2 * grid) * grid)?,
                ),
            };
            let (x, y) = (i128::from(at.0), i128::from(at.1));
            out.push(Patch {
                net: input_net,
                layer: technology.layers[layer].name.clone(),
                at,
                rect: [dbu(x0 - x)?, dbu(y0 - y)?, dbu(x1 - x)?, dbu(y1 - y)?],
            });
        }
        index = field.index;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_patch_queries_the_full_spacing_radius_and_checks_both_widths() {
        let tech = crate::lef::parse(
            "UNITS DATABASE MICRONS 1000 ; END UNITS
             LAYER M1 TYPE ROUTING ; DIRECTION HORIZONTAL ; PITCH 1 ; WIDTH 0.14 ;
             SPACING 0.14 ; SPACING 0.28 RANGE 0.30 0.60 ;
             SPACING 0.32 RANGE 0.45 0.55 ;
             SPACINGTABLE PARALLELRUNLENGTH 0 WIDTH 0 0.10 WIDTH 0.7 0.21 ;
             END M1 END LIBRARY",
        )
        .unwrap();
        let LayerKind::Routing(layer) = &tech.layers[0].kind else {
            panic!()
        };
        let rules = Rules {
            spacing: RoutingSpacing::from_layer(layer).unwrap(),
            width: 140,
            horizontal: true,
        };
        let guides = HashMap::from([(0, vec![[0, 0, 5000, 5000]])]);
        let legal = |width: i128, other: i128, gap: i128| {
            // In doubled DBU, x=2400 lies in the next cell beyond the bare
            // spacing radius of the patch ending at x=2000.
            let mut index = Index::new(400);
            index.push(Shape {
                layer: 0,
                net: Some(1),
                rect: [2000 + 2 * gap, 0, 4000 + 2 * gap, 2 * other],
                rule_width: 2 * other,
            });
            let field = Field {
                index,
                die: None,
                grid: 1,
                guides: &guides,
            };
            field.legal(0, 0, &rules, [0, 0, 2000, 2 * width])
        };
        for (a, b) in [(300, 601), (601, 300)] {
            assert!(!legal(a, b, 200));
            assert!(!legal(a, b, 279));
            assert!(legal(a, b, 280));
        }
        assert!(legal(299, 601, 200));
        assert!(legal(140, 299, 200));
        assert!(legal(140, 601, 200));
        assert!(!legal(500, 601, 319));
        assert!(legal(500, 601, 320));
        assert!(!legal(299, 700, 209));
        assert!(legal(299, 700, 210));
    }

    #[test]
    fn a_patch_keeps_clear_of_other_metal_and_leaves_no_gap_beside_its_own() {
        let technology = crate::lef::parse(
            "UNITS DATABASE MICRONS 1000 ; END UNITS
             LAYER M1 TYPE ROUTING ; DIRECTION HORIZONTAL ; PITCH 1 ; WIDTH 0.1 ;
             SPACING 0.1 ; END M1 END LIBRARY",
        )
        .expect("a technology");
        let LayerKind::Routing(routing) = &technology.layers[0].kind else {
            panic!("a routing layer");
        };
        let rules = Rules {
            spacing: RoutingSpacing::from_layer(routing).expect("a spacing"),
            width: 100,
            horizontal: true,
        };
        let guides = HashMap::from([(0, vec![[-4000, -4000, 4000, 4000]])]);
        // In doubled units: the net is 0, its pad 200 square about the
        // origin, the spacing 200.
        let mut field = Field {
            index: Index::new(1600),
            die: Some([-3000, -3000, 3000, 3000]),
            grid: 1,
            guides: &guides,
        };
        let pad = [-100, -100, 100, 100];
        let mut shape = |net, rect| {
            field.index.push(Shape {
                layer: 0,
                rect,
                rule_width: rect_width(rect),
                net,
            });
        };
        shape(Some(0), pad);
        // Another net's metal to the right, an obstacle above, and metal of
        // the same net apart to the left.
        shape(Some(1), [800, -100, 1000, 100]);
        shape(None, [-100, 600, 100, 800]);
        shape(Some(0), [-1000, -100, -700, 100]);
        let legal = |patch| field.legal(0, 0, &rules, patch);
        assert!(legal([-100, -100, 600, 100]), "exactly the spacing away");
        assert!(!legal([-100, -100, 601, 100]), "too near the other net");
        assert!(!legal([-100, -100, 900, 100]), "over the other net");
        assert!(legal([-100, -100, 100, 400]));
        assert!(!legal([-100, -100, 100, 401]), "too near the obstacle");
        assert!(legal([-500, -100, 100, 100]), "the spacing from its own");
        assert!(!legal([-501, -100, 100, 100]), "a same-net gap");
        assert!(legal([-700, -100, 100, 100]), "joined to its own");
        assert!(!legal([-100, -3001, 100, 100]), "outside the die");
    }
}
