//! The report as JSON: objects keep their key order, integers print exactly,
//! and a float prints as Rust's shortest round-trip decimal, which is never
//! an exponent and so is always a JSON number. A non-finite float, which the
//! evaluation never produces, prints as `null` rather than as an invalid
//! token.
use super::steiner::{Method, EXACT_POINTS, HEURISTIC_POINTS};
use super::{
    BinDensity, Displacement, GroupMetrics, NetClass, NetMetrics, Tightness, UnsupportedTracks,
    SCHEMA,
};
use crate::legalize::KeepOut;
use std::fmt::Write as _;

/// Writes one JSON value, keeping one comma state per open container.
pub struct Writer<'a> {
    out: &'a mut String,
    commas: Vec<bool>,
}

impl<'a> Writer<'a> {
    pub fn new(out: &'a mut String) -> Self {
        Self {
            out,
            commas: vec![false],
        }
    }

    fn separate(&mut self) {
        if let Some(need) = self.commas.last_mut() {
            if *need {
                self.out.push(',');
            }
            *need = true;
        }
    }

    pub fn begin_object(&mut self) {
        self.separate();
        self.out.push('{');
        self.commas.push(false);
    }

    pub fn end_object(&mut self) {
        self.commas.pop();
        self.out.push('}');
    }

    pub fn begin_array(&mut self) {
        self.separate();
        self.out.push('[');
        self.commas.push(false);
    }

    pub fn end_array(&mut self) {
        self.commas.pop();
        self.out.push(']');
    }

    pub fn key(&mut self, key: &str) {
        self.separate();
        self.write_string(key);
        self.out.push(':');
        *self.commas.last_mut().expect("a container") = false;
    }

    pub fn string(&mut self, value: &str) {
        self.separate();
        self.write_string(value);
    }

    pub fn optional_string(&mut self, value: Option<&str>) {
        match value {
            Some(value) => self.string(value),
            None => self.null(),
        }
    }

    /// Appends `raw` as written: a complete JSON value this crate has
    /// already produced, such as [`super::Report::to_json`] returns.
    pub fn raw_json(&mut self, raw: &str) {
        self.separate();
        self.out.push_str(raw);
    }

    fn write_string(&mut self, value: &str) {
        self.out.push('"');
        for character in value.chars() {
            match character {
                '"' => self.out.push_str("\\\""),
                '\\' => self.out.push_str("\\\\"),
                '\n' => self.out.push_str("\\n"),
                '\r' => self.out.push_str("\\r"),
                '\t' => self.out.push_str("\\t"),
                '\u{8}' => self.out.push_str("\\b"),
                '\u{c}' => self.out.push_str("\\f"),
                control if control.is_control() => {
                    let code = u32::from(control);
                    write!(self.out, "\\u{code:04x}").expect("a String takes writes");
                }
                other => self.out.push(other),
            }
        }
        self.out.push('"');
    }

    pub fn null(&mut self) {
        self.separate();
        self.out.push_str("null");
    }

    pub fn boolean(&mut self, value: bool) {
        self.separate();
        self.out.push_str(if value { "true" } else { "false" });
    }

    pub fn int(&mut self, value: impl Into<i128>) {
        self.separate();
        write!(self.out, "{}", value.into()).expect("a String takes writes");
    }

    pub fn usize(&mut self, value: usize) {
        self.int(i128::try_from(value).expect("a usize fits 128 bits"));
    }

    /// The counts of a bounded list: `total`, `returned` and `omitted`.
    fn bounded_counts(&mut self, total: usize, returned: usize) {
        self.key("total");
        self.usize(total);
        self.key("returned");
        self.usize(returned);
        self.key("omitted");
        self.usize(total - returned);
    }

    /// Writes a bounded list in the order kept. Each item is an object
    /// whose fields are written by `fields`.
    pub(crate) fn bounded_list<T>(
        &mut self,
        kept: &[T],
        omitted: usize,
        fields: impl Fn(&mut Self, &T),
    ) {
        self.begin_object();
        self.bounded_counts(kept.len() + omitted, kept.len());
        self.key("items");
        self.begin_array();
        for item in kept {
            self.begin_object();
            fields(self, item);
            self.end_object();
        }
        self.end_array();
        self.end_object();
    }

    pub fn half(&mut self, value: super::HalfDbu) {
        self.separate();
        self.out.push_str(&value.to_string());
    }

    pub fn float(&mut self, value: f64) {
        self.separate();
        if value.is_finite() {
            write!(self.out, "{value}").expect("a String takes writes");
        } else {
            self.out.push_str("null");
        }
    }

    pub fn optional_float(&mut self, value: Option<f64>) {
        match value {
            Some(value) => self.float(value),
            None => self.null(),
        }
    }

    pub fn optional_int(&mut self, value: Option<i128>) {
        match value {
            Some(value) => self.int(value),
            None => self.null(),
        }
    }

    pub fn int_array(&mut self, values: impl IntoIterator<Item = i128>) {
        self.begin_array();
        for value in values {
            self.int(value);
        }
        self.end_array();
    }

    pub fn float_array(&mut self, values: impl IntoIterator<Item = f64>) {
        self.begin_array();
        for value in values {
            self.float(value);
        }
        self.end_array();
    }
}

impl super::Report {
    /// Appends the report as JSON to `out`.
    pub fn write_json(&self, out: &mut String) {
        let mut w = Writer::new(out);
        let grid = &self.grid;
        w.begin_object();
        w.key("schema");
        w.string(SCHEMA);
        w.key("design");
        w.string(&self.design);
        w.key("units");
        w.begin_object();
        w.key("distance");
        w.string("DEF DBU");
        w.key("area");
        w.string("DEF DBU^2");
        w.key("def_dbu_per_micron");
        w.int(self.def_dbu_per_micron);
        w.key("lef_dbu_per_micron");
        w.int(self.lef_dbu_per_micron);
        w.end_object();
        w.key("envelope");
        let envelope = self.envelope;
        w.begin_object();
        w.key("source");
        w.string(self.envelope_source.as_str());
        w.key("x");
        w.int_array([i128::from(envelope.x0), i128::from(envelope.x1)]);
        w.key("y");
        w.int_array([i128::from(envelope.y0), i128::from(envelope.y1)]);
        w.key("outside");
        w.string("clipped");
        w.end_object();
        w.key("grid");
        w.begin_object();
        w.key("columns");
        w.usize(grid.columns());
        w.key("rows");
        w.usize(grid.rows());
        w.key("bins");
        w.usize(grid.len());
        w.key("bin_width");
        w.int_array(grid.widths());
        w.key("bin_height");
        w.int_array(grid.heights());
        w.key("order");
        w.string("row-major: index = y * columns + x");
        w.key("boundary");
        w.string("[low, high) per bin, [low, high] for the last bin on an axis");
        w.end_object();
        w.key("limits");
        w.begin_object();
        w.key("top_hotspots");
        w.usize(self.top_hotspots);
        w.key("top_nets");
        w.usize(self.top_nets);
        w.key("top_groups");
        w.usize(self.top_groups);
        w.end_object();
        w.key("population");
        let population = self.population;
        w.begin_object();
        w.key("components");
        w.begin_object();
        for (name, value) in [
            ("total", population.components),
            ("movable", population.movable),
            ("fixed", population.fixed),
            ("cover", population.cover),
            ("unplaced", population.unplaced),
        ] {
            w.key(name);
            w.usize(value);
        }
        w.end_object();
        w.key("regular_nets");
        w.usize(population.regular_nets);
        w.key("special_nets");
        w.usize(population.special_nets);
        w.key("top_level_pins");
        w.usize(population.top_level_pins);
        w.end_object();
        w.key("wirelength");
        self.write_wirelength(&mut w);
        w.key("density");
        self.write_density(&mut w);
        w.key("tightness");
        self.write_tightness(&mut w, &self.tightness);
        w.key("empty_sites");
        match self.empty_sites {
            None => w.null(),
            Some(empty) => {
                w.begin_object();
                w.key("vacant_area");
                w.int(empty.vacant_area);
                w.key("largest_area");
                w.int(empty.largest_area);
                w.end_object();
            }
        }
        w.key("keep_outs");
        match &self.keep_outs {
            None => w.null(),
            Some(keep_outs) => {
                w.begin_object();
                for (name, value) in [
                    ("removed_area", keep_outs.removed_area),
                    ("blockage_area", keep_outs.blockage_area),
                    ("halo_area", keep_outs.halo_area),
                ] {
                    w.key(name);
                    w.int(value);
                }
                w.key("overlapping_cells");
                w.usize(keep_outs.overlapping_cells);
                w.key("detail");
                w.begin_object();
                w.bounded_counts(keep_outs.total, keep_outs.items.len());
                w.key("items");
                w.begin_array();
                for item in &keep_outs.items {
                    write_keep_out(&mut w, item);
                }
                w.end_array();
                w.end_object();
                w.end_object();
            }
        }
        w.key("displacement");
        self.write_displacement(&mut w);
        w.key("rudy");
        self.write_rudy(&mut w);
        w.key("groups");
        self.write_groups(&mut w);
        w.key("operations");
        w.begin_object();
        w.key("footprint_bin_visits");
        w.int(i128::try_from(self.operations.footprint_bin_visits).expect("a count fits 128 bits"));
        w.key("net_box_bin_visits");
        w.int(i128::try_from(self.operations.net_box_bin_visits).expect("a count fits 128 bits"));
        w.key("steiner_steps");
        w.int(i128::try_from(self.operations.steiner_steps).expect("a count fits 128 bits"));
        w.end_object();
        w.end_object();
    }

    fn write_wirelength(&self, w: &mut Writer<'_>) {
        let wirelength = &self.wirelength;
        w.begin_object();
        w.key("total_hpwl");
        w.half(wirelength.total);
        w.key("total_steiner");
        w.half(wirelength.total_steiner);
        w.key("steiner_methods");
        w.begin_object();
        for (method, limit) in [
            (Method::Exact, Some(EXACT_POINTS)),
            (Method::IteratedOneSteiner, Some(HEURISTIC_POINTS)),
            (Method::SpanningTree, None),
        ] {
            w.key(method.as_str());
            w.begin_object();
            w.key("point_limit");
            match limit {
                Some(limit) => w.usize(limit),
                None => w.null(),
            }
            w.key("nets");
            let estimated = |net: &&NetMetrics| net.steiner_method == method;
            w.usize(wirelength.nets.iter().filter(estimated).count());
            w.end_object();
        }
        w.end_object();
        w.key("nets");
        w.begin_object();
        let mut ranked: Vec<&NetMetrics> = wirelength.nets.iter().collect();
        ranked.sort_by(|a, b| b.hpwl.cmp(&a.hpwl).then_with(|| a.name.cmp(&b.name)));
        let total = ranked.len();
        let returned = total.min(self.top_nets);
        w.bounded_counts(total, returned);
        w.key("items");
        w.begin_array();
        for net in &ranked[..returned] {
            w.begin_object();
            w.key("name");
            w.string(&net.name);
            w.key("pins");
            w.usize(net.pins);
            w.key("hpwl");
            w.half(net.hpwl);
            w.key("steiner");
            w.half(net.steiner);
            w.key("steiner_method");
            w.string(net.steiner_method.as_str());
            w.key("class");
            w.string(net.class.as_str());
            w.key("bbox");
            match net.bbox {
                Some(bbox) => {
                    w.begin_array();
                    for coordinate in bbox {
                        w.half(coordinate);
                    }
                    w.end_array();
                }
                None => w.null(),
            }
            w.end_object();
        }
        w.end_array();
        w.end_object();
        w.end_object();
    }

    fn write_density(&self, w: &mut Writer<'_>) {
        let density = &self.density;
        w.begin_object();
        let sum = |select: fn(&BinDensity) -> i128| density.bins.iter().map(select).sum::<i128>();
        w.key("movable_area");
        w.int(sum(|bin| bin.movable));
        w.key("immutable_area");
        w.int(sum(|bin| bin.immutable));
        w.key("occupied_area");
        w.int(sum(|bin| bin.occupied()));
        w.key("outside_envelope_area");
        w.begin_object();
        w.key("movable");
        w.int(density.outside_movable);
        w.key("immutable");
        w.int(density.outside_immutable);
        w.end_object();
        for (name, select) in [
            ("bin_area", bin_area as fn(&BinDensity) -> i128),
            ("movable", |bin| bin.movable),
            ("immutable", |bin| bin.immutable),
            ("occupied", BinDensity::occupied),
        ] {
            w.key(name);
            w.int_array(density.bins.iter().map(select));
        }
        w.key("utilization");
        w.float_array(density.bins.iter().map(BinDensity::utilization));
        w.key("histogram");
        w.begin_object();
        w.key("buckets");
        w.begin_array();
        for (bucket, &count) in density.histogram.iter().enumerate() {
            w.begin_object();
            w.key("lower");
            w.float(bucket as f64 / 10.0);
            w.key("upper");
            if bucket + 1 < density.histogram.len() {
                w.float((bucket + 1) as f64 / 10.0);
            } else {
                w.null();
            }
            w.key("count");
            w.usize(count);
            w.end_object();
        }
        w.end_array();
        w.end_object();
        w.end_object();
    }

    fn write_tightness(&self, w: &mut Writer<'_>, tightness: &Tightness) {
        w.begin_object();
        w.key("footprint_area");
        w.int(tightness.footprint_area);
        write_box(w, tightness.bbox);
        w.key("fill");
        w.optional_float(tightness.fill);
        w.end_object();
    }

    fn write_groups(&self, w: &mut Writer<'_>) {
        let groups = &self.groups;
        w.begin_object();
        w.key("total");
        w.usize(groups.total);
        w.key("mean_fill");
        w.optional_float(groups.mean_fill);
        let classes = [
            NetClass::IntraGroup,
            NetClass::CrossBoundary,
            NetClass::Ungrouped,
        ];
        w.key("hpwl");
        w.begin_object();
        for (class, hpwl) in classes.into_iter().zip(groups.split.hpwl) {
            w.key(class.as_str());
            w.half(hpwl);
        }
        w.end_object();
        w.key("nets");
        w.begin_object();
        for (class, count) in classes.into_iter().zip(groups.split.nets) {
            w.key(class.as_str());
            w.usize(count);
        }
        w.end_object();
        w.key("detail");
        w.begin_object();
        w.bounded_counts(groups.total, groups.items.len());
        w.key("items");
        w.begin_array();
        for GroupMetrics {
            name,
            members,
            movable,
            footprint_area,
            bbox,
            fill,
        } in &groups.items
        {
            w.begin_object();
            w.key("name");
            w.string(name);
            w.key("members");
            w.usize(*members);
            w.key("movable");
            w.usize(*movable);
            w.key("footprint_area");
            w.int(*footprint_area);
            write_box(w, *bbox);
            w.key("fill");
            w.optional_float(*fill);
            w.end_object();
        }
        w.end_array();
        w.end_object();
        w.end_object();
    }

    fn write_displacement(&self, w: &mut Writer<'_>) {
        match self.displacement {
            None => w.null(),
            Some(Displacement {
                count,
                l1_sum,
                mean,
                p95,
                max,
            }) => {
                w.begin_object();
                w.key("count");
                w.usize(count);
                w.key("l1_sum");
                w.int(l1_sum);
                w.key("mean");
                w.optional_float(mean);
                w.key("p95");
                w.optional_int(p95);
                w.key("max");
                w.optional_int(max);
                w.end_object();
            }
        }
    }

    fn write_rudy(&self, w: &mut Writer<'_>) {
        let rudy = &self.rudy;
        w.begin_object();
        for (name, values) in [
            ("horizontal_demand", &rudy.horizontal_demand),
            ("vertical_demand", &rudy.vertical_demand),
        ] {
            w.key(name);
            w.float_array(values.iter().copied());
        }
        for (name, values) in [
            ("horizontal_supply", &rudy.horizontal_supply),
            ("vertical_supply", &rudy.vertical_supply),
        ] {
            w.key(name);
            w.int_array(values.iter().copied());
        }
        w.key("horizontal_demand_total");
        w.float(rudy.horizontal_demand_total);
        w.key("vertical_demand_total");
        w.float(rudy.vertical_demand_total);
        w.key("horizontal_supply_total");
        w.int(rudy.horizontal_supply_total);
        w.key("vertical_supply_total");
        w.int(rudy.vertical_supply_total);
        w.key("supply");
        w.begin_object();
        w.key("track_statements");
        w.usize(rudy.track_statements);
        w.key("layer_entries");
        w.usize(rudy.layer_entries);
        w.key("supported_layer_entries");
        w.usize(rudy.layer_entries - rudy.unsupported.len() - rudy.unsupported_omitted);
        w.key("deduplication");
        w.string("exact");
        w.key("unsupported");
        w.begin_object();
        w.key("total");
        w.usize(rudy.unsupported.len() + rudy.unsupported_omitted);
        w.key("omitted");
        w.usize(rudy.unsupported_omitted);
        w.key("items");
        w.begin_array();
        for UnsupportedTracks {
            statement,
            layer,
            reason,
        } in &rudy.unsupported
        {
            w.begin_object();
            w.key("tracks");
            w.usize(*statement);
            w.key("layer");
            w.string(layer);
            w.key("reason");
            w.string(reason);
            w.end_object();
        }
        w.end_array();
        w.end_object();
        w.end_object();
        w.key("hotspots");
        w.begin_object();
        w.bounded_counts(rudy.hotspot_total, rudy.hotspots.len());
        w.key("items");
        w.begin_array();
        for hotspot in &rudy.hotspots {
            w.begin_object();
            w.key("x");
            w.usize(hotspot.x);
            w.key("y");
            w.usize(hotspot.y);
            w.key("direction");
            w.string(hotspot.direction.as_str());
            w.key("demand");
            w.float(hotspot.demand);
            w.key("supply");
            w.int(hotspot.supply);
            w.key("ratio");
            w.optional_float(hotspot.ratio);
            w.end_object();
        }
        w.end_array();
        w.end_object();
        w.end_object();
    }
}

/// The `bbox` key: `[x_low, y_low, x_high, y_high]` or `null`.
fn write_box(w: &mut Writer<'_>, bbox: Option<[super::HalfDbu; 4]>) {
    w.key("bbox");
    match bbox {
        Some(bbox) => {
            w.begin_array();
            for coordinate in bbox {
                w.half(coordinate);
            }
            w.end_array();
        }
        None => w.null(),
    }
}

fn bin_area(bin: &BinDensity) -> i128 {
    bin.area
}

/// The JSON of an error that lists diagnostics, as [`super::MetricsError`]
/// and [`crate::place::guidance::GuidanceError`] render it: the `schema`,
/// then `error` with `diagnostics`, each `code`, `subject` and `message`,
/// and `omitted`.
pub(crate) fn diagnostic_error_json<'d>(
    schema: &str,
    diagnostics: impl IntoIterator<Item = (&'d str, &'d str, &'d str)>,
    omitted: usize,
) -> String {
    let mut out = String::new();
    let mut w = Writer::new(&mut out);
    w.begin_object();
    w.key("schema");
    w.string(schema);
    w.key("error");
    w.begin_object();
    w.key("diagnostics");
    w.begin_array();
    for (code, subject, message) in diagnostics {
        w.begin_object();
        w.key("code");
        w.string(code);
        w.key("subject");
        w.string(subject);
        w.key("message");
        w.string(message);
        w.end_object();
    }
    w.end_array();
    w.key("omitted");
    w.usize(omitted);
    w.end_object();
    w.end_object();
    out
}

impl super::MetricsError {
    /// The error as JSON: the schema, then `error` with `diagnostics` (each
    /// `code`, `subject` and `message`) and `omitted`.
    pub fn to_json(&self) -> String {
        diagnostic_error_json(
            SCHEMA,
            self.diagnostics
                .iter()
                .map(|d| (d.code.as_str(), d.subject.as_str(), d.message.as_str())),
            self.omitted,
        )
    }
}

fn write_keep_out(w: &mut Writer<'_>, keep_out: &KeepOut) {
    w.begin_object();
    w.key("soft");
    w.boolean(keep_out.soft);
    w.key("component");
    w.optional_string(keep_out.halo.as_deref());
    w.key("rect");
    let rect = keep_out.rect;
    w.int_array([rect.x0, rect.y0, rect.x1, rect.y1].map(i128::from));
    w.end_object();
}
