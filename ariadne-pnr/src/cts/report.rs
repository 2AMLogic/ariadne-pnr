//! The report as JSON, under the schema of the module's documentation.
use super::buffer::{Items, Report, Status, SCHEMA};
use crate::legalize::Stats;
use crate::metrics::json::Writer;

fn status(w: &mut Writer<'_>, status: Status) {
    w.string(status.as_str());
}

/// A point as `[x, y]`.
fn point(w: &mut Writer<'_>, (x, y): (f64, f64)) {
    w.begin_array();
    w.float(x);
    w.float(y);
    w.end_array();
}

/// `total`, `returned` and `omitted`, the counts of a list.
fn counts<T>(w: &mut Writer<'_>, items: &Items<T>) {
    w.key("total");
    w.usize(items.total());
    w.key("returned");
    w.usize(items.kept.len());
    w.key("omitted");
    w.usize(items.omitted);
}

impl Stats {
    /// The legalizer's figures, spelled as `repair` spells them.
    fn write_figures(&self, w: &mut Writer<'_>) {
        w.begin_object();
        for (key, value) in [
            ("cells", self.cells),
            ("obstacles", self.obstacles),
            ("intervals", self.intervals),
        ] {
            w.key(key);
            w.usize(value);
        }
        for (key, value) in [
            ("row_trials", self.row_trials),
            ("interval_trials", self.interval_trials),
            ("merges", self.merges),
        ] {
            w.key(key);
            w.int(i128::from(value));
        }
        w.key("squared_displacement_dbu2");
        w.float(self.squared_displacement);
        w.key("l1_displacement_dbu");
        w.float(self.l1_displacement);
        w.end_object();
    }
}

impl Report {
    /// The JSON of the schema `ariadne-pnr/cts/1`: the module's
    /// documentation lists the keys.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        let mut w = Writer::new(&mut out);
        w.begin_object();
        w.key("schema");
        w.string(SCHEMA);
        w.key("design");
        w.string(&self.design);
        w.key("net");
        w.string(&self.net);
        w.key("units");
        w.begin_object();
        for (key, value) in [
            ("length", "DEF database units (DBU)"),
            ("capacitance", "fF"),
            ("resistance", "ohm"),
            ("delay", "fs"),
        ] {
            w.key(key);
            w.string(value);
        }
        w.end_object();
        w.key("phases");
        w.begin_object();
        for (key, value) in [
            (
                "designed",
                "the tree before legalization, every buffer at its merging point",
            ),
            (
                "legalized",
                "the designed wire with every pin where the final placement puts it, each edge \
                 lengthened to the distance between its final ends",
            ),
            (
                "rebalanced",
                "the wire balanced again from the final pin positions, the faster side of each \
                 merge lengthened",
            ),
        ] {
            w.key(key);
            w.string(value);
        }
        w.end_object();
        let summary = &self.summary;
        w.key("summary");
        w.begin_object();
        for (key, value) in [
            ("sinks", summary.sinks),
            ("buffers", summary.buffers),
            ("stages", summary.stages),
        ] {
            w.key(key);
            w.usize(value);
        }
        let phases = [
            ("designed", summary.designed),
            ("legalized", summary.legalized),
            ("rebalanced", summary.rebalanced),
        ];
        for (key, figure) in [
            ("wirelength_dbu", 0),
            ("detour_dbu", 1),
            ("latency_fs", 2),
            ("skew_fs", 3),
        ] {
            w.key(key);
            w.begin_object();
            for (phase, values) in phases {
                w.key(phase);
                let value = match figure {
                    0 => values.wirelength,
                    1 => values.detour,
                    2 => values.latency,
                    _ => values.skew,
                };
                w.float(value);
            }
            w.end_object();
        }
        w.key("largest_load_ff");
        match &summary.largest_load {
            Some((value, buffer, limit)) => {
                w.begin_object();
                w.key("value_ff");
                w.float(*value);
                w.key("buffer");
                w.string(buffer);
                w.key("limit_ff");
                w.float(*limit);
                w.end_object();
            }
            None => w.null(),
        }
        if let Some(transition) = &summary.transition {
            w.key("transition");
            w.begin_object();
            w.key("limit_ps");
            w.float(transition.limit_ps);
            w.key("worst_ps");
            w.begin_object();
            for ((phase, _), worst) in phases.iter().zip(transition.worst_ps) {
                w.key(phase);
                w.optional_float(worst);
            }
            w.end_object();
            w.key("root_stage");
            w.string(if transition.source_modeled {
                "modeled"
            } else {
                "unmodeled"
            });
            w.key("unmodeled_pins");
            w.usize(transition.unmodeled_pins);
            w.end_object();
        }
        w.end_object();

        w.key("stages");
        w.begin_object();
        counts(&mut w, &self.stages);
        w.key("items");
        w.begin_array();
        for stage in &self.stages.kept {
            w.begin_object();
            w.key("net");
            w.string(&stage.net);
            w.key("driver");
            w.string(&stage.driver);
            w.key("component");
            w.optional_string(stage.component.as_deref());
            w.key("cell");
            w.optional_string(stage.cell.as_deref());
            w.key("depth");
            w.usize(stage.depth);
            w.key("load_ff");
            w.float(stage.load_ff);
            w.key("limit_ff");
            w.optional_float(stage.limit_ff);
            w.key("status");
            status(&mut w, stage.status);
            w.key("sinks");
            w.usize(stage.sinks);
            w.key("buffers");
            w.usize(stage.buffers);
            w.key("wire_dbu");
            w.float(stage.wire_dbu);
            w.end_object();
        }
        w.end_array();
        w.end_object();

        w.key("buffers");
        w.begin_object();
        counts(&mut w, &self.buffers);
        w.key("items");
        w.begin_array();
        for buffer in &self.buffers.kept {
            w.begin_object();
            w.key("component");
            w.string(&buffer.component);
            w.key("cell");
            w.string(&buffer.cell);
            w.key("cell_index");
            w.usize(buffer.cell_index);
            w.key("net");
            w.string(&buffer.net);
            w.key("input_net");
            w.string(&buffer.input_net);
            w.key("location");
            w.int_array(
                [buffer.location.0, buffer.location.1]
                    .into_iter()
                    .map(i128::from),
            );
            w.key("orientation");
            w.string(buffer.orientation.keyword());
            w.key("target");
            point(&mut w, buffer.target);
            w.key("displacement_dbu");
            w.float(buffer.displacement);
            w.key("load_ff");
            w.float(buffer.load_ff);
            w.key("limit_ff");
            w.float(buffer.limit_ff);
            w.key("status");
            status(&mut w, buffer.status);
            w.key("delay_fs");
            w.float(buffer.delay_fs);
            w.end_object();
        }
        w.end_array();
        w.end_object();

        w.key("sinks");
        w.begin_object();
        counts(&mut w, &self.sinks);
        w.key("items");
        w.begin_array();
        for sink in &self.sinks.kept {
            w.begin_object();
            w.key("pin");
            w.string(&sink.pin);
            w.key("net");
            w.string(&sink.net);
            w.key("arrival_fs");
            w.begin_object();
            for (phase, arrival) in phases.iter().zip(sink.arrival_fs) {
                w.key(phase.0);
                w.float(arrival);
            }
            w.end_object();
            w.key("buffers");
            w.usize(sink.buffers);
            w.end_object();
        }
        w.end_array();
        w.end_object();

        w.key("wire");
        w.begin_object();
        counts(&mut w, &self.wire);
        w.key("items");
        w.begin_array();
        for edge in &self.wire.kept {
            w.begin_object();
            w.key("parent");
            w.usize(edge.parent);
            w.key("from");
            point(&mut w, edge.from);
            w.key("to");
            point(&mut w, edge.to);
            w.key("pin");
            w.optional_string(edge.pin.as_deref());
            w.key("net");
            w.string(&edge.net);
            w.key("wire_dbu");
            w.float(edge.wire_dbu);
            w.key("detour_dbu");
            w.float(edge.detour_dbu);
            w.end_object();
        }
        w.end_array();
        w.end_object();

        w.key("legalization");
        self.legalization.write_figures(&mut w);

        w.end_object();
        out
    }
}
