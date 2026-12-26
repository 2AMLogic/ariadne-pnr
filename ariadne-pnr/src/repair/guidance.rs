//! The electrical members of the timing guidance: which pin drives each
//! net and against which limit, the pins that break a limit, and the cells
//! a sizing pass or a repeater may use. The documentation of [`super`]
//! states the contract; [`crate::place::guidance`] judges the document,
//! its version and the records of `nets`.
use super::{Code, Diagnostic, Items};
use crate::check::json::{self, Value};
use crate::place::guidance::{
    Guidance as PlacementGuidance, GuidanceCode, GuidanceDiagnostic, GuidanceError,
};

/// The limit a violation breaks, as the guidance spells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViolationKind {
    /// `max_capacitance`: the load a pin drives, in fF.
    MaxCapacitance,
    /// `max_transition`: the slew at a pin, in ps.
    MaxTransition,
}

impl ViolationKind {
    /// The spelling in the guidance and the report.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MaxCapacitance => "max_capacitance",
            Self::MaxTransition => "max_transition",
        }
    }
}

/// A pin that breaks a drive limit.
#[derive(Debug, Clone, PartialEq)]
pub struct Violation {
    /// The pin, as `instance/pin`.
    pub pin: String,
    pub kind: ViolationKind,
    /// The limit, in fF or in ps.
    pub limit: f64,
    /// What the pin has: its load in fF, or its slew in ps.
    pub value: f64,
}

/// A cell a sizing pass or a repeater may use, and its drive.
#[derive(Debug, Clone, PartialEq)]
pub struct CellDrive {
    pub name: String,
    /// The drive resistance in ps/fF, where the guidance states it.
    pub drive_ps_per_ff: Option<f64>,
    /// The `cell_footprint` of the cell, where the guidance states one.
    pub footprint: Option<String>,
}

/// The electrical members of a `nets` record.
#[derive(Debug, Clone, PartialEq)]
pub struct NetRecord {
    pub name: String,
    /// The port or `instance/pin` that drives the net, where stated.
    pub driver_pin: Option<String>,
    /// The load the driver sees, in fF, where stated.
    pub total_load_ff: Option<f64>,
    /// The `max_capacitance` of the driver, in fF, where stated.
    pub max_cap_limit_ff: Option<f64>,
}

impl NetRecord {
    /// Whether the record states a load above the limit.
    pub fn overloaded(&self) -> bool {
        matches!((self.total_load_ff, self.max_cap_limit_ff), (Some(load), Some(limit)) if load > limit)
    }
}

/// The timing guidance of a design, as [`super::repair`] reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct Guidance {
    placement: PlacementGuidance,
    /// The `nets` records in document order.
    nets: Vec<NetRecord>,
    violations: Vec<Violation>,
    /// The `cell_groups`, each its cells from the weakest to the strongest.
    groups: Vec<Vec<CellDrive>>,
    /// The `buffer_cells`, from the weakest to the strongest.
    buffers: Vec<CellDrive>,
    /// The members left out because they are not what the contract reads.
    diagnostics: Items<Diagnostic>,
}

/// Records a member left out.
fn note(diagnostics: &mut Items<Diagnostic>, subject: &str, message: impl Into<String>) {
    diagnostics.push(Diagnostic {
        code: Code::MalformedGuidance,
        subject: subject.to_owned(),
        message: message.into(),
    });
}

/// A number of at least zero: `Some(None)` for an absent or `null` member
/// and `None` for one that is neither.
fn nonnegative(value: Option<&Value>) -> Option<Option<f64>> {
    match value {
        None | Some(Value::Null) => Some(None),
        Some(number) => number.as_f64().filter(|number| *number >= 0.0).map(Some),
    }
}

/// A string: `Some(None)` for an absent or `null` member and `None` for one
/// that is neither.
fn string(value: Option<&Value>) -> Option<Option<&str>> {
    match value {
        None | Some(Value::Null) => Some(None),
        Some(text) => text.as_str().map(Some),
    }
}

/// The cells of a `cell_groups` or `buffer_cells` array, each defective
/// entry left out with a diagnostic.
fn cells(where_: &str, entries: &[Value], diagnostics: &mut Items<Diagnostic>) -> Vec<CellDrive> {
    let mut cells = Vec::with_capacity(entries.len());
    for (index, entry) in entries.iter().enumerate() {
        let subject = format!("{where_}[{index}]");
        let Some(name) = entry.get("name").and_then(Value::as_str) else {
            note(
                diagnostics,
                &subject,
                "must be an object whose name is a string",
            );
            continue;
        };
        let drive_ps_per_ff = match nonnegative(entry.get("drive_ps_per_ff")) {
            Some(drive) => drive,
            None => {
                note(
                    diagnostics,
                    name,
                    "drive_ps_per_ff must be null or a number of at least zero",
                );
                None
            }
        };
        let footprint = match string(entry.get("footprint")) {
            Some(footprint) => footprint.filter(|footprint| !footprint.is_empty()),
            None => {
                note(diagnostics, name, "footprint must be null or a string");
                None
            }
        };
        cells.push(CellDrive {
            name: name.to_owned(),
            drive_ps_per_ff,
            footprint: footprint.map(str::to_owned),
        });
    }
    cells
}

/// The groups of `cell_groups`, each group whose `cells` is not an array
/// left out with a diagnostic.
fn groups(entries: &[Value], diagnostics: &mut Items<Diagnostic>) -> Vec<Vec<CellDrive>> {
    let mut groups = Vec::with_capacity(entries.len());
    for (index, entry) in entries.iter().enumerate() {
        let subject = format!("cell_groups[{index}]");
        match entry.get("cells").and_then(Value::as_array) {
            Some(cells_) => groups.push(cells(&format!("{subject}.cells"), cells_, diagnostics)),
            None => note(
                diagnostics,
                &subject,
                "must be an object whose cells is an array",
            ),
        }
    }
    groups
}

/// The violations of `violations`, each defective entry left out with a
/// diagnostic.
fn violations(entries: &[Value], diagnostics: &mut Items<Diagnostic>) -> Vec<Violation> {
    let mut violations = Vec::with_capacity(entries.len());
    for (index, entry) in entries.iter().enumerate() {
        let subject = format!("violations[{index}]");
        let mut defect = |message: &str| note(diagnostics, &subject, message);
        let Some(pin) = entry.get("pin").and_then(Value::as_str) else {
            defect("must be an object whose pin is a string");
            continue;
        };
        let kind = match entry.get("kind").and_then(Value::as_str) {
            Some("max_capacitance") => ViolationKind::MaxCapacitance,
            Some("max_transition") => ViolationKind::MaxTransition,
            _ => {
                defect("kind must be max_capacitance or max_transition");
                continue;
            }
        };
        let (Some(limit), Some(value)) = (
            nonnegative(entry.get("limit")).unwrap_or(None),
            nonnegative(entry.get("value")).unwrap_or(None),
        ) else {
            defect("limit and value must be numbers of at least zero");
            continue;
        };
        violations.push(Violation {
            pin: pin.to_owned(),
            kind,
            limit,
            value,
        });
    }
    violations
}

impl Guidance {
    /// Reads the guidance `text` states.
    ///
    /// # Errors
    ///
    /// [`GuidanceError`], as
    /// [`Guidance::parse`](crate::place::guidance::Guidance::parse) returns
    /// it: a document too large, malformed, of another version or with a
    /// defective `nets` record or `summary.nets_truncated`.
    pub fn parse(text: &str) -> Result<Self, GuidanceError> {
        let placement = PlacementGuidance::parse(text)?;
        // The placement contract has read the document already.
        let document = match json::parse(text) {
            Ok(document) => document,
            Err(message) => {
                return Err(GuidanceError {
                    diagnostics: vec![GuidanceDiagnostic {
                        code: GuidanceCode::MalformedJson,
                        subject: "document".to_owned(),
                        message,
                    }],
                    omitted: 0,
                });
            }
        };
        let mut diagnostics = Items::default();
        let nets =
            document
                .get("nets")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|record| {
                    let name = record.get("net_name").and_then(Value::as_str)?;
                    let driver_pin = match string(record.get("driver_pin")) {
                        Some(driver_pin) => driver_pin.map(str::to_owned),
                        None => {
                            note(
                                &mut diagnostics,
                                name,
                                "driver_pin must be null or a string",
                            );
                            None
                        }
                    };
                    let member = |member: &str| nonnegative(record.get(member));
                    let (total_load_ff, max_cap_limit_ff) =
                        match (member("total_load_ff"), member("max_cap_limit_ff")) {
                            (Some(load), Some(limit)) => (load, limit),
                            (load, limit) => {
                                for (member, value) in
                                    [("total_load_ff", load), ("max_cap_limit_ff", limit)]
                                {
                                    if value.is_none() {
                                        note(
                                    &mut diagnostics,
                                    name,
                                    format!("{member} must be null or a number of at least zero"),
                                );
                                    }
                                }
                                (load.unwrap_or(None), limit.unwrap_or(None))
                            }
                        };
                    Some(NetRecord {
                        name: name.to_owned(),
                        driver_pin,
                        total_load_ff,
                        max_cap_limit_ff,
                    })
                })
                .collect();
        let violations = match document.get("violations") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(entries)) => violations(entries, &mut diagnostics),
            Some(_) => {
                note(&mut diagnostics, "violations", "must be an array");
                Vec::new()
            }
        };
        let groups = match document.get("cell_groups") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(entries)) => groups(entries, &mut diagnostics),
            Some(_) => {
                note(&mut diagnostics, "cell_groups", "must be an array");
                Vec::new()
            }
        };
        let buffers = match document.get("buffer_cells") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(entries)) => cells("buffer_cells", entries, &mut diagnostics),
            Some(_) => {
                note(&mut diagnostics, "buffer_cells", "must be an array");
                Vec::new()
            }
        };
        Ok(Self {
            placement,
            nets,
            violations,
            groups,
            buffers,
            diagnostics,
        })
    }

    /// The `design` of the document as written, or `None` when it states no
    /// string. Compared with nothing.
    pub fn design(&self) -> Option<&str> {
        self.placement.design()
    }

    /// Whether `summary.nets_truncated` is set: the document leaves net
    /// bits out.
    pub fn truncated(&self) -> bool {
        self.placement.truncated()
    }

    /// The `nets` records in document order.
    pub fn records(&self) -> &[NetRecord] {
        &self.nets
    }

    /// The record of the net `name`, the first of its name.
    pub fn record(&self, name: &str) -> Option<&NetRecord> {
        self.nets.iter().find(|record| record.name == name)
    }

    /// The `violations`, in document order.
    pub fn violations(&self) -> &[Violation] {
        &self.violations
    }

    /// The `cell_groups`: the cells of each group, weakest to strongest.
    pub fn groups(&self) -> &[Vec<CellDrive>] {
        &self.groups
    }

    /// The `buffer_cells`, weakest to strongest.
    pub fn buffers(&self) -> &[CellDrive] {
        &self.buffers
    }

    /// The members left out because they are not what the contract reads.
    pub fn diagnostics(&self) -> &Items<Diagnostic> {
        &self.diagnostics
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A document of the contract's shape with the given `nets` records and
    /// the `rest` of its members.
    fn document(nets: &str, rest: &str) -> String {
        format!(
            "{{\"design\":\"top\",\"summary\":{{\"nets_truncated\":false}},\"nets\":[{nets}]{rest}}}"
        )
    }

    const RECORD: &str = "{\"net_name\":\"n1\",\"driver_pin\":\"u1/Z\",\"sink_count\":2,\
         \"total_load_ff\":7.3,\"max_cap_limit_ff\":6.0,\"cap_slack_ff\":-1.3,\
         \"worst_sink_slew_ps\":40.0,\"max_slew_limit_ps\":30.0,\"slew_slack_ps\":-10.0,\
         \"criticality\":0.5}";

    #[test]
    fn reads_the_electrical_members() {
        let text = document(
            RECORD,
            ",\"violations\":[{\"pin\":\"u1/Z\",\"kind\":\"max_capacitance\",\"limit\":6.0,\
             \"value\":7.3,\"slack\":-1.3},{\"pin\":\"u2/A\",\"kind\":\"max_transition\",\
             \"limit\":30.0,\"value\":40.0,\"slack\":-10.0}],\
             \"cell_groups\":[{\"cells\":[{\"name\":\"B1\",\"drive_ps_per_ff\":50.0,\
             \"footprint\":\"B\"},{\"name\":\"B2\",\"drive_ps_per_ff\":25.0,\"footprint\":\"B\"}]}],\
             \"buffer_cells\":[{\"name\":\"B2\",\"drive_ps_per_ff\":25.0,\"footprint\":\"B\"}]",
        );
        let guidance = Guidance::parse(&text).unwrap();
        assert_eq!(guidance.design(), Some("top"));
        assert!(!guidance.truncated());
        assert_eq!(
            guidance.records(),
            [NetRecord {
                name: "n1".to_owned(),
                driver_pin: Some("u1/Z".to_owned()),
                total_load_ff: Some(7.3),
                max_cap_limit_ff: Some(6.0),
            }]
        );
        assert!(guidance.record("n1").unwrap().overloaded());
        assert_eq!(
            guidance.violations(),
            [
                Violation {
                    pin: "u1/Z".to_owned(),
                    kind: ViolationKind::MaxCapacitance,
                    limit: 6.0,
                    value: 7.3,
                },
                Violation {
                    pin: "u2/A".to_owned(),
                    kind: ViolationKind::MaxTransition,
                    limit: 30.0,
                    value: 40.0,
                },
            ]
        );
        assert_eq!(guidance.groups().len(), 1);
        assert_eq!(
            guidance.groups()[0]
                .iter()
                .map(|cell| cell.name.as_str())
                .collect::<Vec<_>>(),
            ["B1", "B2"]
        );
        assert_eq!(guidance.buffers()[0].drive_ps_per_ff, Some(25.0));
        assert_eq!(guidance.diagnostics(), &Items::default());
        // The members may be absent altogether.
        let bare = Guidance::parse(&document(RECORD, "")).unwrap();
        assert!(bare.violations().is_empty());
        assert!(bare.groups().is_empty());
        assert!(bare.buffers().is_empty());
        // A record without electrical data reads with it absent.
        let thin = Guidance::parse(&document(
            "{\"net_name\":\"a\",\"driver_pin\":null,\"total_load_ff\":1.5,\
             \"max_cap_limit_ff\":null,\"criticality\":null}",
            "",
        ))
        .unwrap();
        assert_eq!(
            thin.record("a"),
            Some(&NetRecord {
                name: "a".to_owned(),
                driver_pin: None,
                total_load_ff: Some(1.5),
                max_cap_limit_ff: None,
            })
        );
        assert!(!thin.record("a").unwrap().overloaded());
    }

    #[test]
    fn leaves_out_what_the_contract_does_not_read() {
        let text = document(
            &[
                "{\"net_name\":\"a\",\"driver_pin\":7,\"total_load_ff\":-1.0,\
                 \"max_cap_limit_ff\":\"6\",\"criticality\":null}",
                "{\"net_name\":\"b\",\"total_load_ff\":1e999,\"criticality\":null}",
                RECORD,
            ]
            .join(","),
            ",\"violations\":\"none\",\"cell_groups\":[{\"cells\":[{\"name\":\"B1\"},\
             {\"drive_ps_per_ff\":1.0},{\"name\":\"B2\",\"drive_ps_per_ff\":-1.0,\
             \"footprint\":5},{\"name\":\"B3\",\"drive_ps_per_ff\":null,\"footprint\":\"\"}]}],\
             \"buffer_cells\":[{\"name\":\"B1\",\"drive_ps_per_ff\":null,\"footprint\":null}]",
        );
        let guidance = Guidance::parse(&text).unwrap();
        let nets: Vec<_> = guidance
            .records()
            .iter()
            .map(|record| record.name.as_str())
            .collect();
        assert_eq!(nets, ["a", "b", "n1"]);
        let b = guidance.record("b").unwrap();
        assert_eq!((b.total_load_ff, b.max_cap_limit_ff), (None, None));
        let diagnostics = &guidance.diagnostics().kept;
        assert_eq!(
            diagnostics
                .iter()
                .map(|diagnostic| (diagnostic.subject.as_str(), diagnostic.message.as_str()))
                .collect::<Vec<_>>(),
            [
                ("a", "driver_pin must be null or a string"),
                (
                    "a",
                    "total_load_ff must be null or a number of at least zero"
                ),
                (
                    "a",
                    "max_cap_limit_ff must be null or a number of at least zero"
                ),
                (
                    "b",
                    "total_load_ff must be null or a number of at least zero"
                ),
                ("violations", "must be an array"),
                (
                    "cell_groups[0].cells[1]",
                    "must be an object whose name is a string"
                ),
                (
                    "B2",
                    "drive_ps_per_ff must be null or a number of at least zero"
                ),
                ("B2", "footprint must be null or a string"),
            ]
        );
        assert!(diagnostics
            .iter()
            .all(|diagnostic| diagnostic.code == Code::MalformedGuidance));
        let cells = &guidance.groups()[0];
        assert_eq!(
            cells
                .iter()
                .map(|cell| (
                    cell.name.as_str(),
                    cell.drive_ps_per_ff,
                    cell.footprint.as_deref()
                ))
                .collect::<Vec<_>>(),
            [("B1", None, None), ("B2", None, None), ("B3", None, None)]
        );
    }

    #[test]
    fn leaves_out_defective_violations_in_order() {
        let text = document(
            RECORD,
            ",\"violations\":[{\"pin\":\"u1/Z\",\"kind\":\"max_capacitance\",\"limit\":6.0,\
             \"value\":7.3},7,{\"pin\":\"u1/A\",\"kind\":\"max_slew\",\"limit\":1.0,\"value\":2.0},\
             {\"kind\":\"max_transition\",\"limit\":1.0,\"value\":2.0},\
             {\"pin\":\"u1/A\",\"kind\":\"max_transition\",\"limit\":null,\"value\":2.0},\
             {\"pin\":\"u1/A\",\"kind\":\"max_transition\",\"limit\":30.0,\"value\":40.0}]",
        );
        let guidance = Guidance::parse(&text).unwrap();
        assert_eq!(guidance.violations().len(), 2);
        assert_eq!(guidance.violations()[1].pin, "u1/A");
        assert_eq!(
            guidance
                .diagnostics()
                .kept
                .iter()
                .map(|diagnostic| (diagnostic.subject.as_str(), diagnostic.message.as_str()))
                .collect::<Vec<_>>(),
            [
                ("violations[1]", "must be an object whose pin is a string"),
                (
                    "violations[2]",
                    "kind must be max_capacitance or max_transition"
                ),
                ("violations[3]", "must be an object whose pin is a string"),
                (
                    "violations[4]",
                    "limit and value must be numbers of at least zero"
                ),
            ]
        );
        // An unreadable `violations` leaves the records intact.
        let text = document(RECORD, ",\"violations\":{}");
        let guidance = Guidance::parse(&text).unwrap();
        assert_eq!(guidance.records().len(), 1);
        assert_eq!(guidance.diagnostics().kept[0].subject, "violations");
    }

    #[test]
    fn refuses_what_the_contract_refuses() {
        // No `nets_truncated`, a bad criticality, a later version and a
        // duplicate are the placement contract's errors.
        for text in [
            "{\"nets\":[]}",
            "{\"summary\":{\"nets_truncated\":false},\"nets\":[{\"net_name\":\"a\"}]}",
            "{\"version\":2,\"summary\":{\"nets_truncated\":false},\"nets\":[]}",
        ] {
            assert!(Guidance::parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn bounds_its_diagnostics() {
        let bad: Vec<String> = (0..super::super::MAX_ITEMS * 2)
            .map(|_| {
                "{\"pin\":\"u1/Z\",\"kind\":\"max_slew\",\"limit\":1.0,\"value\":2.0}".to_owned()
            })
            .collect();
        let text = document(RECORD, &format!(",\"violations\":[{}]", bad.join(",")));
        let guidance = Guidance::parse(&text).unwrap();
        assert_eq!(guidance.diagnostics().kept.len(), super::super::MAX_ITEMS);
        assert_eq!(guidance.diagnostics().omitted, super::super::MAX_ITEMS);
        assert_eq!(
            Guidance::parse(&text).unwrap().diagnostics(),
            guidance.diagnostics(),
            "the diagnostics of one document repeat"
        );
    }
}
