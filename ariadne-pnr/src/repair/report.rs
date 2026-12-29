//! The report as JSON, under the schema of the module's documentation.
use super::{Edit, Items, NetReport, Report, Standing, ViolationReport, SCHEMA};
use crate::legalize::Stats;
use crate::metrics::json::Writer;

impl Standing {
    fn write(self, w: &mut Writer<'_>) {
        w.string(self.as_str());
    }
}

impl Items<Edit> {
    fn write(&self, w: &mut Writer<'_>) {
        w.begin_object();
        counts(w, self);
        w.key("items");
        w.begin_array();
        for edit in &self.kept {
            w.begin_object();
            match edit {
                Edit::Upsizing {
                    component,
                    from_cell,
                    to_cell,
                    net,
                } => {
                    w.key("kind");
                    w.string("upsizing");
                    w.key("component");
                    w.string(component);
                    w.key("from_cell");
                    w.string(from_cell);
                    w.key("to_cell");
                    w.string(to_cell);
                    w.key("net");
                    w.string(net);
                }
                Edit::Repeater {
                    component,
                    cell,
                    from_net,
                    net,
                } => {
                    w.key("kind");
                    w.string("repeater");
                    w.key("component");
                    w.string(component);
                    w.key("cell");
                    w.string(cell);
                    w.key("from_net");
                    w.string(from_net);
                    w.key("net");
                    w.string(net);
                }
            }
            w.end_object();
        }
        w.end_array();
        w.end_object();
    }
}

impl Items<NetReport> {
    fn write(&self, w: &mut Writer<'_>) {
        w.begin_object();
        counts(w, self);
        w.key("items");
        w.begin_array();
        for net in &self.kept {
            w.begin_object();
            w.key("net");
            w.string(&net.name);
            w.key("origin");
            w.string(net.origin.as_str());
            w.key("capacitance");
            w.begin_object();
            w.key("load_ff");
            w.optional_float(net.load_ff);
            w.key("limit_ff");
            w.optional_float(net.limit_ff);
            w.key("status");
            net.capacitance.write(w);
            w.end_object();
            w.key("wire");
            w.begin_object();
            w.key("max_path_dbu");
            w.optional_float(net.max_path_dbu);
            w.key("status");
            net.wire.write(w);
            w.end_object();
            w.key("fanout");
            w.begin_object();
            w.key("sinks");
            w.usize(net.fanout);
            w.key("status");
            net.fanout_standing.write(w);
            w.end_object();
            w.key("slew");
            w.begin_object();
            if let Some(estimate) = &net.slew_estimate {
                w.key("worst_ps");
                w.optional_float(estimate.worst_ps);
                w.key("critical");
                match &estimate.critical {
                    Some(critical) => {
                        w.begin_object();
                        w.key("pin");
                        w.string(&critical.pin);
                        w.key("slew_ps");
                        w.float(critical.slew_ps);
                        w.key("limit_ps");
                        w.float(critical.limit_ps);
                        w.end_object();
                    }
                    None => w.null(),
                }
            }
            w.key("status");
            net.slew.write(w);
            w.end_object();
            w.end_object();
        }
        w.end_array();
        w.end_object();
    }
}

impl Items<ViolationReport> {
    fn write(&self, w: &mut Writer<'_>) {
        w.begin_object();
        counts(w, self);
        w.key("items");
        w.begin_array();
        for violation in &self.kept {
            w.begin_object();
            w.key("pin");
            w.string(&violation.pin);
            w.key("kind");
            w.string(violation.kind.as_str());
            w.key("net");
            w.optional_string(violation.net.as_deref());
            w.key("status");
            w.string(violation.outcome.as_str());
            w.end_object();
        }
        w.end_array();
        w.end_object();
    }
}

impl Items<super::Diagnostic> {
    fn write(&self, w: &mut Writer<'_>) {
        w.begin_object();
        counts(w, self);
        w.key("items");
        w.begin_array();
        for diagnostic in &self.kept {
            w.begin_object();
            w.key("code");
            w.string(diagnostic.code.as_str());
            w.key("subject");
            w.string(&diagnostic.subject);
            w.key("message");
            w.string(&diagnostic.message);
            w.end_object();
        }
        w.end_array();
        w.end_object();
    }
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
    fn write(&self, w: &mut Writer<'_>) {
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
    /// The JSON of the schema `ariadne-pnr/repair/1`: the module's
    /// documentation lists the keys.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        let mut w = Writer::new(&mut out);
        w.begin_object();
        w.key("schema");
        w.string(SCHEMA);
        w.key("design");
        w.string(&self.design);
        w.key("edits");
        self.edits.write(&mut w);
        w.key("nets");
        self.nets.write(&mut w);
        w.key("violations");
        self.violations.write(&mut w);
        w.key("diagnostics");
        self.diagnostics.write(&mut w);
        w.key("legalization");
        self.legalization.write(&mut w);
        w.end_object();
        out
    }
}
