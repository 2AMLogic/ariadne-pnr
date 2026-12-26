//! The report of one floorplan as JSON: the schema
//! `ariadne-pnr/floorplan/1`. Objects keep their key order, integers print
//! exactly, and every list is bounded with its omitted count.

use super::model::{Kind, Model, Rect};
use super::search::Solution;
use super::{
    Core, Orientation, Shape, Weights, MAX_CONTRIBUTORS, MAX_LISTED_BLOCKS, MAX_LISTED_NETS, SCHEMA,
};
use crate::def::Design;
use crate::metrics::json::Writer;

/// How the placement was searched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Search {
    Exhaustive,
    LocalSearch,
}

impl Search {
    /// The spelling in the report.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exhaustive => "exhaustive",
            Self::LocalSearch => "local_search",
        }
    }
}

/// One block as placed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockReport {
    pub name: String,
    /// `hard` or `soft`.
    pub kind: &'static str,
    /// The orientation of a hard block.
    pub orientation: Option<Orientation>,
    /// The shape of a soft module's fence.
    pub shape: Option<Shape>,
    /// The lower left corner, in DEF DBU.
    pub location: (i64, i64),
    /// `[x0, y0, x1, y1]` of the footprint, half-open, in DEF DBU.
    pub footprint: [i64; 4],
    pub area: i128,
    /// `[x0, y0, x1, y1]` of the halo, when there is one.
    pub halo: Option<[i64; 4]>,
    /// The whole sites the fence offers its members.
    pub available_sites: Option<i128>,
    /// The whole sites the members need at the target density.
    pub required_sites: Option<u128>,
    /// The width of the widest member, in sites.
    pub widest_member_sites: Option<i64>,
    pub members: Option<usize>,
    /// The members' cell area, in squared DEF DBU.
    pub member_area: Option<i128>,
}

/// The bounding box of the blocks' footprints and the blocks that attain
/// each of its limits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvelopeReport {
    pub x0: i64,
    pub y0: i64,
    pub x1: i64,
    pub y1: i64,
    pub area: i128,
    /// The blocks whose footprint starts at `x0`, in block order.
    pub x0_blocks: Vec<String>,
    pub x1_blocks: Vec<String>,
    pub y0_blocks: Vec<String>,
    pub y1_blocks: Vec<String>,
    /// Contributors the four lists leave out.
    pub omitted: usize,
}

/// Areas and the two ratios of the module documentation.
#[derive(Debug, Clone, PartialEq)]
pub struct MetricsReport {
    /// The sum of the blocks' footprint areas, in squared DEF DBU.
    pub block_area: i128,
    pub envelope_area: i128,
    pub core_area: i128,
    /// `block_area / envelope_area`; `None` when the envelope is empty.
    pub packing_efficiency: Option<f64>,
    /// `(core_area - block_area) / core_area`.
    pub dead_space_fraction: f64,
}

/// One net that counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetReport {
    pub name: String,
    /// `inter_block` or `io`.
    pub class: &'static str,
    pub endpoints: usize,
    /// The half-perimeter of the endpoints' bounding box, in half DBU.
    pub hpwl: i128,
    /// `hpwl` times the weight of its class.
    pub weighted: i128,
}

/// The wirelength estimate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HpwlReport {
    pub inter_block: i128,
    pub io: i128,
    /// The nets that count.
    pub nets: usize,
    /// The [`MAX_LISTED_NETS`] nets of greatest weighted HPWL, ties in
    /// `NETS` order.
    pub items: Vec<NetReport>,
    pub omitted: usize,
}

/// The grid the core lies on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GridReport {
    pub site: String,
    pub site_width: i64,
    pub row_height: i64,
    /// The origin of the first row.
    pub x0: i64,
    pub y0: i64,
    /// The core's extent in sites and rows.
    pub sites: i64,
    pub rows: i64,
}

/// What [`super::floorplan`] found; the JSON of the module's schema.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub design: String,
    pub seed: u64,
    pub budget: u64,
    /// The candidate evaluations the search made.
    pub evaluations: u64,
    pub search: Search,
    /// Whether the search visited every prefix, proving the optimum.
    pub optimal: bool,
    pub objective: i128,
    pub weights: Weights,
    pub core: Core,
    pub grid: GridReport,
    /// The first [`MAX_LISTED_BLOCKS`] blocks, hard blocks in request
    /// order then soft modules.
    pub blocks: Vec<BlockReport>,
    pub blocks_omitted: usize,
    pub envelope: Option<EnvelopeReport>,
    pub metrics: MetricsReport,
    pub hpwl: HpwlReport,
}

impl Report {
    /// The report of `solution` of `model`, whose request gives the seed
    /// and the budget.
    pub(crate) fn of(model: &Model<'_>, solution: &Solution, design: &Design) -> Self {
        let state = &solution.state;
        let mut blocks = Vec::with_capacity(state.len());
        let mut rects = Vec::with_capacity(state.len());
        for (index, &placed) in state.iter().enumerate() {
            let rect = model.block_rect(index, placed);
            let choice = &model.blocks[index].choices[placed.choice];
            let (kind, soft) = match &model.blocks[index].kind {
                Kind::Hard { .. } => ("hard", None),
                Kind::Soft {
                    area, need, module, ..
                } => (
                    "soft",
                    Some((
                        *area,
                        *need,
                        model.widest[*module],
                        model.request.soft[*module].members.len(),
                    )),
                ),
            };
            blocks.push(BlockReport {
                name: model.blocks[index].name.clone(),
                kind,
                orientation: choice.orientation,
                shape: choice.shape,
                location: (dbu(rect.x0), dbu(rect.y0)),
                footprint: [dbu(rect.x0), dbu(rect.y0), dbu(rect.x1), dbu(rect.y1)],
                area: rect.area(),
                halo: model
                    .halo_rect(index, placed)
                    .map(|halo| [dbu(halo.x0), dbu(halo.y0), dbu(halo.x1), dbu(halo.y1)]),
                available_sites: soft.map(|_| model.available_sites(index, rect)),
                required_sites: soft.map(|(_, need, _, _)| need),
                widest_member_sites: soft.map(|(_, _, widest, _)| widest),
                members: soft.map(|(_, _, _, members)| members),
                member_area: soft.map(|(area, _, _, _)| area),
            });
            rects.push(rect);
        }
        let envelope = envelope_of(&rects, &blocks);
        let cost = solution.cost;
        let mut nets: Vec<(usize, NetReport)> = model
            .nets
            .iter()
            .enumerate()
            .filter_map(|(index, net)| {
                let hpwl = model.net_half_perimeter(net, state, |_| true)?;
                let weight = if net.io {
                    model.weights.io
                } else {
                    model.weights.inter_block
                };
                Some((
                    index,
                    NetReport {
                        name: net.name.clone(),
                        class: if net.io { "io" } else { "inter_block" },
                        endpoints: net.ends.len(),
                        hpwl,
                        weighted: i128::from(weight) * hpwl,
                    },
                ))
            })
            .collect();
        // Heaviest first, in DEF order among equals, before truncation.
        nets.sort_by(|(a, x), (b, y)| y.weighted.cmp(&x.weighted).then(a.cmp(b)));
        let hpwl = HpwlReport {
            inter_block: cost.inter,
            io: cost.io,
            nets: nets.len(),
            omitted: nets.len().saturating_sub(MAX_LISTED_NETS),
            items: nets
                .into_iter()
                .take(MAX_LISTED_NETS)
                .map(|(_, net)| net)
                .collect(),
        };
        let core_area = model.core.area();
        let block_area: i128 = rects.iter().map(|rect| rect.area()).sum();
        let envelope_area = envelope.as_ref().map_or(0, |envelope| envelope.area);
        let metrics = MetricsReport {
            block_area,
            envelope_area,
            core_area,
            packing_efficiency: (envelope_area > 0)
                .then(|| block_area as f64 / envelope_area as f64),
            dead_space_fraction: (core_area - block_area) as f64 / core_area as f64,
        };
        let listed = blocks.len().min(MAX_LISTED_BLOCKS);
        let omitted = blocks.split_off(listed);
        Self {
            design: design.name.clone(),
            seed: model.request.seed,
            budget: model.request.budget,
            evaluations: solution.evaluations,
            search: if solution.exhaustive {
                Search::Exhaustive
            } else {
                Search::LocalSearch
            },
            optimal: solution.exhaustive,
            objective: cost.total(model.weights),
            weights: model.weights,
            core: Core {
                x0: dbu(model.core.x0),
                y0: dbu(model.core.y0),
                x1: dbu(model.core.x1),
                y1: dbu(model.core.y1),
            },
            grid: GridReport {
                site: model.site.to_owned(),
                site_width: model.site_width,
                row_height: model.row_height,
                x0: model.grid_x,
                y0: model.grid_y,
                sites: model.cols,
                rows: model.rows,
            },
            blocks_omitted: omitted.len(),
            blocks,
            envelope,
            metrics,
            hpwl,
        }
    }

    /// The JSON of the module's schema.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        let mut w = Writer::new(&mut out);
        w.begin_object();
        w.key("schema");
        w.string(SCHEMA);
        w.key("design");
        w.string(&self.design);
        w.key("seed");
        w.int(i128::from(self.seed));
        w.key("budget");
        w.int(i128::from(self.budget));
        w.key("evaluations");
        w.int(i128::from(self.evaluations));
        w.key("search");
        w.string(self.search.as_str());
        w.key("optimal");
        w.boolean(self.optimal);
        w.key("objective");
        w.int(self.objective);
        w.key("weights");
        w.begin_object();
        for (key, value) in [
            ("area", self.weights.area),
            ("inter_block", self.weights.inter_block),
            ("io", self.weights.io),
        ] {
            w.key(key);
            w.int(i128::from(value));
        }
        w.end_object();
        w.key("core");
        w.begin_object();
        for (key, value) in [
            ("x0", self.core.x0),
            ("y0", self.core.y0),
            ("x1", self.core.x1),
            ("y1", self.core.y1),
        ] {
            w.key(key);
            w.int(i128::from(value));
        }
        w.key("area");
        w.int(self.metrics.core_area);
        w.end_object();
        w.key("grid");
        w.begin_object();
        w.key("site");
        w.string(&self.grid.site);
        for (key, value) in [
            ("site_width", self.grid.site_width),
            ("row_height", self.grid.row_height),
            ("x0", self.grid.x0),
            ("y0", self.grid.y0),
            ("sites", self.grid.sites),
            ("rows", self.grid.rows),
        ] {
            w.key(key);
            w.int(i128::from(value));
        }
        w.end_object();
        w.key("blocks");
        w.begin_object();
        let total = self.blocks.len() + self.blocks_omitted;
        w.key("total");
        w.usize(total);
        w.key("returned");
        w.usize(self.blocks.len());
        w.key("omitted");
        w.usize(self.blocks_omitted);
        w.key("items");
        w.begin_array();
        for block in &self.blocks {
            w.begin_object();
            w.key("name");
            w.string(&block.name);
            w.key("kind");
            w.string(block.kind);
            w.key("orientation");
            w.optional_string(block.orientation.map(Orientation::keyword));
            w.key("shape");
            match block.shape {
                Some(shape) => {
                    w.begin_object();
                    w.key("sites");
                    w.int(i128::from(shape.sites));
                    w.key("rows");
                    w.int(i128::from(shape.rows));
                    w.end_object();
                }
                None => w.null(),
            }
            w.key("location");
            w.int_array([i128::from(block.location.0), i128::from(block.location.1)]);
            w.key("footprint");
            w.int_array(block.footprint.iter().map(|&v| i128::from(v)));
            w.key("area");
            w.int(block.area);
            w.key("halo");
            match block.halo {
                Some(halo) => w.int_array(halo.iter().map(|&v| i128::from(v))),
                None => w.null(),
            }
            w.key("available_sites");
            w.optional_int(block.available_sites);
            w.key("required_sites");
            w.optional_int(block.required_sites.map(|need| need as i128));
            w.key("widest_member_sites");
            w.optional_int(block.widest_member_sites.map(i128::from));
            w.key("members");
            match block.members {
                Some(members) => w.usize(members),
                None => w.null(),
            }
            w.key("member_area");
            w.optional_int(block.member_area);
            w.end_object();
        }
        w.end_array();
        w.end_object();
        w.key("envelope");
        match &self.envelope {
            Some(envelope) => {
                w.begin_object();
                for (key, value) in [
                    ("x0", envelope.x0),
                    ("y0", envelope.y0),
                    ("x1", envelope.x1),
                    ("y1", envelope.y1),
                ] {
                    w.key(key);
                    w.int(i128::from(value));
                }
                w.key("area");
                w.int(envelope.area);
                for (key, names) in [
                    ("x0_blocks", &envelope.x0_blocks),
                    ("x1_blocks", &envelope.x1_blocks),
                    ("y0_blocks", &envelope.y0_blocks),
                    ("y1_blocks", &envelope.y1_blocks),
                ] {
                    w.key(key);
                    w.begin_array();
                    for name in names {
                        w.string(name);
                    }
                    w.end_array();
                }
                w.key("omitted");
                w.usize(envelope.omitted);
                w.end_object();
            }
            None => w.null(),
        }
        w.key("metrics");
        w.begin_object();
        w.key("block_area");
        w.int(self.metrics.block_area);
        w.key("envelope_area");
        w.int(self.metrics.envelope_area);
        w.key("core_area");
        w.int(self.metrics.core_area);
        w.key("packing_efficiency");
        w.optional_float(self.metrics.packing_efficiency);
        w.key("dead_space_fraction");
        w.float(self.metrics.dead_space_fraction);
        w.end_object();
        w.key("hpwl");
        w.begin_object();
        w.key("units");
        w.string("half DEF DBU");
        w.key("inter_block");
        w.int(self.hpwl.inter_block);
        w.key("io");
        w.int(self.hpwl.io);
        w.key("nets");
        w.usize(self.hpwl.nets);
        w.key("omitted");
        w.usize(self.hpwl.omitted);
        w.key("items");
        w.begin_array();
        for net in &self.hpwl.items {
            w.begin_object();
            w.key("name");
            w.string(&net.name);
            w.key("class");
            w.string(net.class);
            w.key("endpoints");
            w.usize(net.endpoints);
            w.key("hpwl");
            w.int(net.hpwl);
            w.key("weighted");
            w.int(net.weighted);
            w.end_object();
        }
        w.end_array();
        w.end_object();
        w.end_object();
        out
    }
}

/// A coordinate inside the core, which the request gave in 64 bits.
fn dbu(value: i128) -> i64 {
    i64::try_from(value).expect("a coordinate inside the core")
}

/// The envelope of the footprints, with the blocks that attain each limit.
fn envelope_of(rects: &[Rect], blocks: &[BlockReport]) -> Option<EnvelopeReport> {
    let mut box_ = *rects.first()?;
    for rect in &rects[1..] {
        box_.include(rect);
    }
    let at = |edge: fn(&Rect) -> i128, value: i128| -> (Vec<String>, usize) {
        let names: Vec<String> = rects
            .iter()
            .zip(blocks)
            .filter(|(rect, _)| edge(rect) == value)
            .map(|(_, block)| block.name.clone())
            .collect();
        let omitted = names.len().saturating_sub(MAX_CONTRIBUTORS);
        let kept = names.len() - omitted;
        (names[..kept].to_vec(), omitted)
    };
    let (x0_blocks, a) = at(|rect| rect.x0, box_.x0);
    let (x1_blocks, b) = at(|rect| rect.x1, box_.x1);
    let (y0_blocks, c) = at(|rect| rect.y0, box_.y0);
    let (y1_blocks, d) = at(|rect| rect.y1, box_.y1);
    Some(EnvelopeReport {
        x0: dbu(box_.x0),
        y0: dbu(box_.y0),
        x1: dbu(box_.x1),
        y1: dbu(box_.y1),
        area: box_.area(),
        x0_blocks,
        x1_blocks,
        y0_blocks,
        y1_blocks,
        omitted: a + b + c + d,
    })
}

/// The error as JSON of the same schema: `{"schema", "error": {"class",
/// "code", "message", ...}}`, with the fields of an infeasibility.
pub(crate) fn error_json(error: &super::FloorplanError) -> String {
    let mut out = String::new();
    let mut w = Writer::new(&mut out);
    w.begin_object();
    w.key("schema");
    w.string(SCHEMA);
    w.key("error");
    w.begin_object();
    match error {
        super::FloorplanError::Input(input) => {
            w.key("class");
            w.string("input");
            w.key("code");
            w.string(input.code());
            w.key("message");
            w.string(&input.to_string());
        }
        super::FloorplanError::Infeasible(infeasible) => {
            w.key("class");
            w.string("infeasible");
            w.key("code");
            w.string(infeasible_code(infeasible));
            w.key("message");
            w.string(&infeasible.to_string());
            match infeasible {
                super::Infeasible::StrapPhase {
                    block,
                    axis,
                    site_pitch,
                    grid_origin,
                    strap_pitch,
                    strap_phase,
                } => {
                    w.key("block");
                    w.string(block);
                    w.key("axis");
                    w.string(axis.as_str());
                    for (key, value) in [
                        ("site_pitch", *site_pitch),
                        ("grid_origin", *grid_origin),
                        ("strap_pitch", *strap_pitch),
                        ("strap_phase", *strap_phase),
                    ] {
                        w.key(key);
                        w.int(i128::from(value));
                    }
                }
                super::Infeasible::SpanExceedsCore {
                    block,
                    axis,
                    span,
                    core_span,
                } => {
                    w.key("block");
                    w.string(block);
                    w.key("axis");
                    w.string(axis.as_str());
                    w.key("span");
                    w.int(i128::from(*span));
                    w.key("core_span");
                    w.int(i128::from(*core_span));
                }
                super::Infeasible::NoGridPosition { block, axis } => {
                    w.key("block");
                    w.string(block);
                    w.key("axis");
                    w.string(axis.as_str());
                }
                super::Infeasible::NoPlacement { blocks } => {
                    let listed = blocks.len().min(MAX_LISTED_BLOCKS);
                    w.key("blocks");
                    w.begin_array();
                    for block in &blocks[..listed] {
                        w.string(block);
                    }
                    w.end_array();
                    w.key("omitted_blocks");
                    w.int((blocks.len() - listed) as i128);
                }
                super::Infeasible::RegionTooNarrow {
                    module,
                    required_sites,
                    widest_shape_sites,
                } => {
                    w.key("block");
                    w.string(module);
                    w.key("required_sites");
                    w.int(i128::from(*required_sites));
                    w.key("widest_shape_sites");
                    w.int(i128::from(*widest_shape_sites));
                }
                super::Infeasible::InsufficientCapacity {
                    module,
                    required_sites,
                    largest_shape_sites,
                } => {
                    w.key("block");
                    w.string(module);
                    w.key("required_sites");
                    w.int(i128::try_from(*required_sites).unwrap_or(i128::MAX));
                    w.key("largest_shape_sites");
                    w.int(i128::from(*largest_shape_sites));
                }
            }
        }
        super::FloorplanError::BudgetExhausted { budget, used } => {
            w.key("class");
            w.string("budget_exhausted");
            w.key("code");
            w.string("budget_exhausted");
            w.key("message");
            w.string(&error.to_string());
            w.key("budget");
            w.int(i128::from(*budget));
            w.key("used");
            w.int(i128::from(*used));
        }
    }
    w.end_object();
    w.end_object();
    out
}

fn infeasible_code(infeasible: &super::Infeasible) -> &'static str {
    match infeasible {
        super::Infeasible::StrapPhase { .. } => "strap_phase",
        super::Infeasible::SpanExceedsCore { .. } => "span_exceeds_core",
        super::Infeasible::NoGridPosition { .. } => "no_grid_position",
        super::Infeasible::NoPlacement { .. } => "no_placement",
        super::Infeasible::RegionTooNarrow { .. } => "region_too_narrow",
        super::Infeasible::InsufficientCapacity { .. } => "insufficient_capacity",
    }
}
