//! The request and the timing evidence of hold repair as JSON read, and its
//! report as JSON written. The documentation of [`super`] gives the schemas.
use super::{
    DelayCell, EndpointTiming, HoldOptions, HoldReport, HoldTiming, REQUEST_SCHEMA, SCHEMA,
    TIMING_SCHEMA,
};
use crate::check::json::{self, Value};
use crate::cts::request::{number, object};
use crate::metrics::json::Writer;
use crate::place::guidance::MAX_BYTES;
use crate::repair::report::counts;
use crate::repair::Items;

/// Reads a document of at most [`MAX_BYTES`] bytes that declares `schema`.
fn document(text: &str, role: &str, schema: &str, keys: &[&str]) -> Result<Value, String> {
    if text.len() > MAX_BYTES {
        return Err(format!("{role} is larger than {MAX_BYTES} bytes"));
    }
    let value = json::parse(text)?;
    object(&value, role, keys)?;
    let found = value.string("schema", role)?;
    if found != schema {
        return Err(format!("the schema of {role} is {found}, not {schema}"));
    }
    Ok(value)
}

/// The whole number `key`, at least zero.
fn count(value: &Value, role: &str, key: &str) -> Result<usize, String> {
    value
        .get(key)
        .and_then(Value::as_int)
        .and_then(|count| usize::try_from(count).ok())
        .ok_or_else(|| format!("{role}: {key} must be a whole number"))
}

/// The entries of the array `key`, each read as an object of `keys`.
fn entries<T>(
    value: &Value,
    role: &str,
    key: &str,
    keys: &[&str],
    read: impl Fn(&Value, &str) -> Result<T, String>,
) -> Result<Vec<T>, String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{role}: {key} must be an array"))?
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let role = format!("{key}[{index}]");
            object(entry, &role, keys)?;
            read(entry, &role)
        })
        .collect()
}

impl HoldOptions {
    /// Reads a document of the schema [`REQUEST_SCHEMA`]. Whether a number
    /// is in range is [`super::repair_hold`]'s to judge.
    ///
    /// # Errors
    ///
    /// What in the document the schema does not describe.
    pub fn parse_json(text: &str) -> Result<Self, String> {
        const ROLE: &str = "the hold request";
        let value = document(
            text,
            ROLE,
            REQUEST_SCHEMA,
            &[
                "schema",
                "hold_margin_ps",
                "setup_margin_ps",
                "max_cells_per_endpoint",
                "delay_cells",
            ],
        )?;
        Ok(Self {
            hold_margin_ps: number(&value, ROLE, "hold_margin_ps")?,
            setup_margin_ps: number(&value, ROLE, "setup_margin_ps")?,
            max_cells_per_endpoint: count(&value, ROLE, "max_cells_per_endpoint")?,
            delay_cells: entries(
                &value,
                ROLE,
                "delay_cells",
                &["cell", "min_delay_ps", "max_delay_ps"],
                |entry, role| {
                    Ok(DelayCell {
                        cell: entry.string("cell", role)?.to_owned(),
                        min_delay_ps: number(entry, role, "min_delay_ps")?,
                        max_delay_ps: number(entry, role, "max_delay_ps")?,
                    })
                },
            )?,
        })
    }
}

impl HoldTiming {
    /// Reads a document of the schema [`TIMING_SCHEMA`].
    ///
    /// # Errors
    ///
    /// What in the document the schema does not describe.
    pub fn parse_json(text: &str) -> Result<Self, String> {
        const ROLE: &str = "the hold timing";
        let value = document(
            text,
            ROLE,
            TIMING_SCHEMA,
            &["schema", "design", "endpoints_omitted", "endpoints"],
        )?;
        Ok(Self {
            design: value.string("design", ROLE)?.to_owned(),
            endpoints_omitted: count(&value, ROLE, "endpoints_omitted")?,
            endpoints: entries(
                &value,
                ROLE,
                "endpoints",
                &["endpoint", "startpoint", "hold_slack_ps", "setup_slack_ps"],
                |entry, role| {
                    Ok(EndpointTiming {
                        endpoint: entry.string("endpoint", role)?.to_owned(),
                        startpoint: entry
                            .non_null("startpoint")
                            .map(|_| entry.string("startpoint", role).map(str::to_owned))
                            .transpose()?,
                        hold_slack_ps: number(entry, role, "hold_slack_ps")?,
                        setup_slack_ps: entry
                            .non_null("setup_slack_ps")
                            .map(|_| number(entry, role, "setup_slack_ps"))
                            .transpose()?,
                    })
                },
            )?,
        })
    }
}

/// Writes a bounded list under `key`, each item an object that `write` fills.
fn list<T>(w: &mut Writer<'_>, key: &str, items: &Items<T>, write: impl Fn(&mut Writer<'_>, &T)) {
    w.key(key);
    w.begin_object();
    counts(w, items);
    w.key("items");
    w.begin_array();
    for item in &items.kept {
        w.begin_object();
        write(w, item);
        w.end_object();
    }
    w.end_array();
    w.end_object();
}

fn string(w: &mut Writer<'_>, key: &str, value: &str) {
    w.key(key);
    w.string(value);
}

fn float(w: &mut Writer<'_>, key: &str, value: f64) {
    w.key(key);
    w.float(value);
}

fn integer(w: &mut Writer<'_>, key: &str, value: usize) {
    w.key(key);
    w.usize(value);
}

/// What an edited and a skipped endpoint share.
fn endpoint(w: &mut Writer<'_>, timing: &EndpointTiming, net: Option<&str>, target: f64) {
    string(w, "endpoint", &timing.endpoint);
    w.key("startpoint");
    w.optional_string(timing.startpoint.as_deref());
    w.key("net");
    w.optional_string(net);
    float(w, "hold_slack_ps", timing.hold_slack_ps);
    w.key("setup_slack_ps");
    w.optional_float(timing.setup_slack_ps);
    float(w, "target_hold_slack_ps", target);
}

impl HoldReport {
    /// The JSON of the schema [`SCHEMA`].
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        let w = &mut Writer::new(&mut out);
        w.begin_object();
        string(w, "schema", SCHEMA);
        string(w, "design", &self.design);
        float(w, "hold_margin_ps", self.hold_margin_ps);
        float(w, "setup_margin_ps", self.setup_margin_ps);
        integer(w, "max_cells_per_endpoint", self.max_cells_per_endpoint);
        w.key("evidence");
        w.begin_object();
        integer(w, "endpoints", self.endpoints);
        integer(w, "failing", self.failing);
        integer(w, "omitted", self.endpoints_omitted);
        w.end_object();
        list(w, "edits", &self.edits, |w, edit| {
            string(w, "component", &edit.component);
            string(w, "cell", &edit.cell);
            string(w, "from_net", &edit.from_net);
            string(w, "net", &edit.net);
            string(w, "endpoint", &edit.endpoint);
        });
        let target = self.hold_margin_ps;
        list(w, "endpoints", &self.edited, |w, edited| {
            endpoint(w, &edited.timing, Some(&edited.net), target);
            string(w, "cell", &edited.cell);
            integer(w, "cells", edited.cells);
            w.key("added_delay_ps");
            w.begin_object();
            float(w, "min", edited.min_delay_ps);
            float(w, "max", edited.max_delay_ps);
            w.end_object();
            float(
                w,
                "estimated_hold_slack_ps",
                edited.timing.hold_slack_ps + edited.min_delay_ps,
            );
            w.key("estimated_setup_slack_ps");
            w.optional_float(
                edited
                    .timing
                    .setup_slack_ps
                    .map(|slack| slack - edited.max_delay_ps),
            );
        });
        list(w, "skipped", &self.skipped, |w, skipped| {
            endpoint(w, &skipped.timing, skipped.net.as_deref(), target);
            string(w, "reason", skipped.reason.as_str());
            string(w, "message", &skipped.message);
        });
        w.key("unusable_cells");
        w.begin_array();
        for (cell, reason) in &self.unusable_cells {
            w.begin_object();
            string(w, "cell", cell);
            string(w, "reason", reason);
            w.end_object();
        }
        w.end_array();
        w.key("legalization");
        match &self.legalization {
            Some(stats) => stats.write_json(w),
            None => w.null(),
        }
        w.end_object();
        out
    }
}
