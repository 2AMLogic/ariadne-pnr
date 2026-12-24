//! Pure-`std` WebAssembly bridge for `ariadne-pnr`.
//!
//! Reads a delimited text request (`===GRID_BINS===`, `===WA_GAMMA===`,
//! `===LEF===`, `===DEF===`), parses and cross-checks LEF/DEF 5.8 inputs,
//! evaluates exact physical metrics (`ariadne-pnr/metrics/2`) and
//! weighted-average analytical wirelength gradients (`ariadne_pnr::place`),
//! and emits one bounded JSON document for the interactive die workbench.

use ariadne_pnr::def::{
    self, Connection, Design, NetKind, PinDirection as DefPinDirection, PinShape, Placement,
    Position, RouteStatus, Use,
};
use ariadne_pnr::diagnostic::{Diagnostic, Span};
use ariadne_pnr::geometry::Orientation;
use ariadne_pnr::lef::{
    self, AxisValues, Direction as LefDirection, LayerKind, Macro, MacroClass, PinUse as LefPinUse,
    Shape as LefShape, Technology,
};
use ariadne_pnr::metrics::json::Writer;
use ariadne_pnr::metrics::{self, MetricsOptions, MAX_GRID_AXIS};
use ariadne_pnr::place::wirelength::{self, Net as WaNet, Pin as WaPin};
use std::collections::HashMap;

pub const WORKBENCH_SCHEMA: &str = "ariadne-pnr/workbench/1";
const DEFAULT_GRID_BINS: usize = 8;
const DEFAULT_WA_GAMMA: f64 = 500.0;
const MAX_SNIPPET_CHARS: usize = 180;

#[derive(Debug, Clone, PartialEq)]
pub struct WorkbenchRequest<'a> {
    pub grid_columns: usize,
    pub grid_rows: usize,
    pub wa_gamma: f64,
    pub lef: &'a str,
    pub def: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpannedLocation {
    pub start: usize,
    pub end: usize,
    pub line: usize,
    pub column: usize,
    pub end_line: usize,
    pub end_column: usize,
    pub token: String,
    pub snippet: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkbenchDiagnostic {
    pub source: &'static str,
    pub code: String,
    pub subject: String,
    pub message: String,
    pub span: Option<SpannedLocation>,
}

/// Parses the `===SECTION===` framed stdin payload while preserving exact byte
/// slices for `LEF` and `DEF` so diagnostic byte spans align with the editor.
pub fn parse_request(payload: &str) -> Result<WorkbenchRequest<'_>, String> {
    let mut markers: Vec<(&str, usize, usize)> = Vec::new();
    let bytes = payload.as_bytes();
    let mut cursor = 0;

    while cursor < bytes.len() {
        let line_start = cursor;
        let mut line_end = cursor;
        while line_end < bytes.len() && bytes[line_end] != b'\n' {
            line_end += 1;
        }
        let next_cursor = if line_end < bytes.len() {
            line_end + 1
        } else {
            line_end
        };
        let raw_line = &payload[line_start..line_end];
        let trimmed = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if let Some(name) = parse_section_header(trimmed) {
            markers.push((name, line_start, next_cursor));
        }
        cursor = next_cursor;
    }

    if markers.is_empty() {
        return Err("stdin payload contains no ===SECTION=== headers".to_owned());
    }

    let mut grid_text: Option<&str> = None;
    let mut gamma_text: Option<&str> = None;
    let mut lef_text: Option<&str> = None;
    let mut def_text: Option<&str> = None;

    for (idx, &(name, _, content_start)) in markers.iter().enumerate() {
        let content_end = if idx + 1 < markers.len() {
            let next_line_start = markers[idx + 1].1;
            strip_single_line_break(payload, content_start, next_line_start)
        } else {
            payload.len()
        };
        let slice = &payload[content_start..content_end];
        match name {
            "GRID_BINS" => grid_text = Some(slice.trim()),
            "WA_GAMMA" => gamma_text = Some(slice.trim()),
            "LEF" => lef_text = Some(slice),
            "DEF" => def_text = Some(slice),
            _ => {}
        }
    }

    let (grid_columns, grid_rows) = match grid_text {
        Some(text) if !text.is_empty() => parse_grid_dims(text)?,
        _ => (DEFAULT_GRID_BINS, DEFAULT_GRID_BINS),
    };
    let wa_gamma = match gamma_text {
        Some(text) if !text.is_empty() => {
            let value: f64 = text
                .parse()
                .map_err(|_| format!("WA_GAMMA must be a positive number, got '{text}'"))?;
            if !value.is_finite() || value <= 0.0 {
                return Err(format!(
                    "WA_GAMMA must be finite and positive, got '{text}'"
                ));
            }
            value
        }
        _ => DEFAULT_WA_GAMMA,
    };

    let lef = lef_text.ok_or_else(|| "missing ===LEF=== section".to_owned())?;
    let def = def_text.ok_or_else(|| "missing ===DEF=== section".to_owned())?;

    Ok(WorkbenchRequest {
        grid_columns,
        grid_rows,
        wa_gamma,
        lef,
        def,
    })
}

fn parse_section_header(line: &str) -> Option<&str> {
    let inner = line.strip_prefix("===")?.strip_suffix("===")?;
    if inner.is_empty() {
        return None;
    }
    let valid = inner
        .bytes()
        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_');
    valid.then_some(inner)
}

fn strip_single_line_break(payload: &str, start: usize, end: usize) -> usize {
    if end <= start {
        return start;
    }
    let bytes = payload.as_bytes();
    if bytes[end - 1] == b'\n' {
        if end >= start + 2 && bytes[end - 2] == b'\r' {
            end - 2
        } else {
            end - 1
        }
    } else {
        end
    }
}

fn parse_grid_dims(text: &str) -> Result<(usize, usize), String> {
    let (cols, rows) = if let Some((c, r)) = text.split_once(['x', 'X']) {
        (parse_axis(c)?, parse_axis(r)?)
    } else {
        let n = parse_axis(text)?;
        (n, n)
    };
    Ok((cols, rows))
}

fn parse_axis(text: &str) -> Result<usize, String> {
    let count: usize = text.trim().parse().map_err(|_| {
        format!("grid bin count must be an integer in 1..={MAX_GRID_AXIS}, got '{text}'")
    })?;
    if !(1..=MAX_GRID_AXIS).contains(&count) {
        return Err(format!(
            "grid bin count must lie in 1..={MAX_GRID_AXIS}, got {count}"
        ));
    }
    Ok(count)
}

/// Evaluates a framed stdin payload and returns a complete JSON response.
pub fn evaluate_payload(payload: &str) -> String {
    let request = match parse_request(payload) {
        Ok(req) => req,
        Err(msg) => {
            return format_failure(
                "request_parse",
                &[WorkbenchDiagnostic {
                    source: "request",
                    code: "invalid_request".to_owned(),
                    subject: "stdin".to_owned(),
                    message: msg,
                    span: None,
                }],
                None,
                None,
                None,
            );
        }
    };

    let library = match lef::parse(request.lef) {
        Ok(lib) => lib,
        Err(diag) => {
            let spanned =
                diagnostic_from_span("lef", "lef_parse_error", "LEF 5.8", request.lef, &diag);
            return format_failure("lef_parse", &[spanned], None, None, None);
        }
    };

    let design = match def::parse(request.def) {
        Ok(d) => d,
        Err(diag) => {
            let spanned =
                diagnostic_from_span("def", "def_parse_error", "DEF 5.8", request.def, &diag);
            return format_failure("def_parse", &[spanned], None, None, None);
        }
    };

    let extracted = extract_layout(&design, &library, request.wa_gamma);

    if let Err(diag) = def::validate(request.def, &library) {
        let spanned = diagnostic_from_span(
            "def",
            "lef_def_mismatch",
            "LEF/DEF cross-check",
            request.def,
            &diag,
        );
        return format_failure(
            "lef_def_validate",
            &[spanned],
            Some(&extracted.layout),
            extracted.wa.as_ref(),
            None,
        );
    }

    let options = MetricsOptions {
        columns: request.grid_columns,
        rows: request.grid_rows,
        envelope: None,
        top_hotspots: 256,
        top_nets: 1000,
    };

    match metrics::evaluate(&design, &library, &options, None) {
        Ok(report) => {
            let report_json = report.to_json();
            format_success(&extracted.layout, extracted.wa.as_ref(), &report_json)
        }
        Err(metrics_err) => {
            let diags: Vec<WorkbenchDiagnostic> = metrics_err
                .diagnostics
                .iter()
                .map(|d| WorkbenchDiagnostic {
                    source: "metrics",
                    code: d.code.as_str().to_owned(),
                    subject: d.subject.clone(),
                    message: d.message.clone(),
                    span: None,
                })
                .collect();
            let err_json = metrics_err.to_json();
            format_failure(
                "metrics_evaluate",
                &diags,
                Some(&extracted.layout),
                extracted.wa.as_ref(),
                Some(&err_json),
            )
        }
    }
}

pub fn locate_span(source: &str, span: Span) -> SpannedLocation {
    let len = source.len();
    let start = span.start.min(len);
    let end = span.end.max(start).min(len);

    let (line, column, line_start) = line_and_column(source, start);
    let (end_line, end_column, _) = line_and_column(source, end);

    let line_end = source[line_start..]
        .find('\n')
        .map_or(len, |offset| line_start + offset);
    let raw_line = source[line_start..line_end]
        .strip_suffix('\r')
        .unwrap_or(&source[line_start..line_end]);
    let snippet: String = raw_line.chars().take(MAX_SNIPPET_CHARS).collect();

    let token = if source.is_char_boundary(start) && source.is_char_boundary(end) && end > start {
        source[start..end].chars().take(80).collect()
    } else {
        String::new()
    };

    SpannedLocation {
        start,
        end,
        line,
        column,
        end_line,
        end_column,
        token,
        snippet,
    }
}

fn line_and_column(source: &str, byte_offset: usize) -> (usize, usize, usize) {
    let prefix = &source[..byte_offset];
    let mut line = 1usize;
    let mut line_start = 0usize;
    for (idx, b) in prefix.bytes().enumerate() {
        if b == b'\n' {
            line += 1;
            line_start = idx + 1;
        }
    }
    let col = if source.is_char_boundary(byte_offset) && source.is_char_boundary(line_start) {
        source[line_start..byte_offset].chars().count() + 1
    } else {
        (byte_offset - line_start) + 1
    };
    (line, col, line_start)
}

fn diagnostic_from_span(
    source_kind: &'static str,
    code: &str,
    subject: &str,
    text: &str,
    diag: &Diagnostic,
) -> WorkbenchDiagnostic {
    WorkbenchDiagnostic {
        source: source_kind,
        code: code.to_owned(),
        subject: subject.to_owned(),
        message: diag.message.clone(),
        span: Some(locate_span(text, diag.span)),
    }
}

// --- Extracted geometry & WA structures ---

struct ExtractedWorkbench {
    layout: LayoutView,
    wa: Option<WaSummary>,
}

struct LayoutView {
    design_name: String,
    def_dbu_per_micron: i64,
    lef_dbu_per_micron: i64,
    die: Option<DieBounds>,
    rows: Vec<RowView>,
    layers: Vec<LayerView>,
    components: Vec<ComponentView>,
    pins: Vec<TopPinView>,
    nets: Vec<NetView>,
}

struct DieBounds {
    x0: i64,
    y0: i64,
    x1: i64,
    y1: i64,
    points: Vec<(i64, i64)>,
}

struct RowView {
    name: String,
    site: String,
    orientation: &'static str,
    x0: i64,
    y0: i64,
    x1: i64,
    y1: i64,
    site_width: i64,
    site_height: i64,
    count_x: i64,
    count_y: i64,
}

struct LayerView {
    name: String,
    index: usize,
    direction: &'static str,
    width_dbu: i64,
    pitch_dbu: i64,
}

struct ComponentPinView {
    name: String,
    purpose: &'static str,
    x: f64,
    y: f64,
    offset_x: f64,
    offset_y: f64,
}

struct ComponentView {
    name: String,
    model: String,
    macro_class: &'static str,
    status: &'static str,
    orientation: &'static str,
    known_macro: bool,
    placed: bool,
    x: i64,
    y: i64,
    width: i64,
    height: i64,
    pins: Vec<ComponentPinView>,
    wa_grad: Option<(f64, f64)>,
    wa_force: Option<(f64, f64)>,
}

struct TopPinView {
    name: String,
    net: String,
    direction: Option<&'static str>,
    purpose: &'static str,
    special: bool,
    placed: bool,
    x: f64,
    y: f64,
    bbox: Option<[i64; 4]>,
}

struct NetEndpointView {
    label: String,
    x: f64,
    y: f64,
}

struct WireSegmentView {
    layer: String,
    layer_index: Option<usize>,
    status: &'static str,
    width_dbu: i64,
    points: Vec<(i64, i64)>,
}

struct ViaPointView {
    name: String,
    x: i64,
    y: i64,
}

struct NetView {
    name: String,
    kind: &'static str,
    purpose: &'static str,
    endpoints: Vec<NetEndpointView>,
    segments: Vec<WireSegmentView>,
    vias: Vec<ViaPointView>,
}

struct WaSummary {
    gamma: f64,
    objective: f64,
    movable_cells: usize,
    evaluated_nets: usize,
    max_force: f64,
}

struct ConvertedMacro<'a> {
    mac: &'a Macro,
    size: Option<(f64, f64)>,
    origin: (f64, f64),
    pin_boxes: HashMap<&'a str, ([f64; 4], &'static str)>,
}

fn extract_layout(design: &Design, library: &Technology, wa_gamma: f64) -> ExtractedWorkbench {
    let lef_scale = library.scale.dbu_per_micron();
    let def_scale = design.scale.map_or(lef_scale, |s| s.dbu_per_micron());
    let ratio = def_scale as f64 / lef_scale as f64;

    let die = design.die_area.as_ref().and_then(|d| {
        if d.points.is_empty() {
            return None;
        }
        let x0 = d.points.iter().map(|p| p.0).min().unwrap_or(0);
        let x1 = d.points.iter().map(|p| p.0).max().unwrap_or(0);
        let y0 = d.points.iter().map(|p| p.1).min().unwrap_or(0);
        let y1 = d.points.iter().map(|p| p.1).max().unwrap_or(0);
        Some(DieBounds {
            x0,
            y0,
            x1,
            y1,
            points: d.points.clone(),
        })
    });

    // Routing layers in declaration order.
    let mut layers = Vec::new();
    let mut layer_lookup: HashMap<&str, (usize, i64)> = HashMap::new();
    for layer in &library.layers {
        if let LayerKind::Routing(routing) = &layer.kind {
            let idx = layers.len();
            let width_dbu = ((routing.width as f64) * ratio).round() as i64;
            let pitch_raw = match routing.pitch {
                AxisValues::One(p) => p,
                AxisValues::Two(px, _) => px,
            };
            let pitch_dbu = ((pitch_raw as f64) * ratio).round() as i64;
            layer_lookup.insert(layer.name.as_str(), (idx, width_dbu.max(1)));
            layers.push(LayerView {
                name: layer.name.clone(),
                index: idx,
                direction: lef_direction_str(routing.direction),
                width_dbu,
                pitch_dbu,
            });
        }
    }

    // Core sites in DEF DBU.
    let mut site_sizes: HashMap<&str, (i64, i64)> = HashMap::new();
    for site in &library.sites {
        let w = ((site.size.0 as f64) * ratio).round() as i64;
        let h = ((site.size.1 as f64) * ratio).round() as i64;
        site_sizes.insert(site.name.as_str(), (w, h));
    }

    let mut default_site = site_sizes.values().copied().next().unwrap_or((400, 2400));
    if default_site.0 <= 0 || default_site.1 <= 0 {
        default_site = (400, 2400);
    }

    let mut rows = Vec::with_capacity(design.rows.len());
    for row in &design.rows {
        let raw_site = site_sizes
            .get(row.site.as_str())
            .copied()
            .unwrap_or(default_site);
        let (site_w, site_h) = if swaps_axes(row.orientation) {
            (raw_site.1, raw_site.0)
        } else {
            raw_site
        };
        let (count_x, count_y) = row.count.unwrap_or((1, 1));
        let (step_x, step_y) = match row.step {
            Some((sx, Some(sy))) => (sx, sy),
            Some((sx, None)) => (sx, site_h),
            None => (site_w, site_h),
        };
        let span_w = (count_x.saturating_sub(1)) * step_x + site_w;
        let span_h = (count_y.saturating_sub(1)) * step_y + site_h;
        rows.push(RowView {
            name: row.name.clone(),
            site: row.site.clone(),
            orientation: orientation_str(row.orientation),
            x0: row.origin.0,
            y0: row.origin.1,
            x1: row.origin.0 + span_w,
            y1: row.origin.1 + span_h,
            site_width: site_w,
            site_height: site_h,
            count_x,
            count_y,
        });
    }

    // Index LEF macros converted to DEF DBU.
    let mut macros: HashMap<&str, ConvertedMacro<'_>> = HashMap::new();
    for mac in &library.macros {
        let origin = (mac.origin.0 as f64 * ratio, mac.origin.1 as f64 * ratio);
        let size = mac.size.map(|(w, h)| (w as f64 * ratio, h as f64 * ratio));
        let mut pin_boxes = HashMap::new();
        for pin in &mac.pins {
            if let Some(bounds) = macro_pin_bounds(pin, ratio) {
                pin_boxes.insert(pin.name.as_str(), (bounds, lef_pin_use_str(pin.purpose)));
            }
        }
        macros.insert(
            mac.name.as_str(),
            ConvertedMacro {
                mac,
                size,
                origin,
                pin_boxes,
            },
        );
    }

    // Components and movable cell table for WA gradients.
    let mut components = Vec::with_capacity(design.components.len());
    let mut comp_by_name: HashMap<&str, usize> = HashMap::with_capacity(design.components.len());
    let mut movable_cells: Vec<(f64, f64)> = Vec::new();
    let mut comp_to_movable: Vec<Option<usize>> = Vec::with_capacity(design.components.len());

    for (idx, comp) in design.components.iter().enumerate() {
        comp_by_name.insert(comp.name.as_str(), idx);
        let cmac = macros.get(comp.model.as_str());
        let known_macro = cmac.is_some();
        let macro_class = cmac.map_or("unknown", |m| macro_class_str(m.mac.class));
        let (status, pos_opt) = placement_info(comp.placement);

        if let Some(pos) = pos_opt {
            let unrotated = cmac
                .and_then(|m| m.size)
                .unwrap_or(((default_site.0 * 3) as f64, default_site.1 as f64));
            let (ow, oh) = if swaps_axes(pos.orientation) {
                (unrotated.1, unrotated.0)
            } else {
                unrotated
            };

            let mut resolved_pins = Vec::new();
            if let Some(m) = cmac {
                if let Some(sz) = m.size {
                    for pin in &m.mac.pins {
                        if let Some(&(bounds, purpose)) = m.pin_boxes.get(pin.name.as_str()) {
                            let (ox, oy) = oriented_pin_offset(bounds, m.origin, sz, pos);
                            resolved_pins.push(ComponentPinView {
                                name: pin.name.clone(),
                                purpose,
                                x: pos.location.0 as f64 + ox,
                                y: pos.location.1 as f64 + oy,
                                offset_x: ox,
                                offset_y: oy,
                            });
                        }
                    }
                }
            }

            let movable_index = if matches!(comp.placement, Placement::Placed(_)) && known_macro {
                let m_idx = movable_cells.len();
                movable_cells.push((pos.location.0 as f64, pos.location.1 as f64));
                Some(m_idx)
            } else {
                None
            };
            comp_to_movable.push(movable_index);

            components.push(ComponentView {
                name: comp.name.clone(),
                model: comp.model.clone(),
                macro_class,
                status,
                orientation: orientation_str(pos.orientation),
                known_macro,
                placed: true,
                x: pos.location.0,
                y: pos.location.1,
                width: ow.round() as i64,
                height: oh.round() as i64,
                pins: resolved_pins,
                wa_grad: None,
                wa_force: None,
            });
        } else {
            comp_to_movable.push(None);
            components.push(ComponentView {
                name: comp.name.clone(),
                model: comp.model.clone(),
                macro_class,
                status,
                orientation: "N",
                known_macro,
                placed: false,
                x: 0,
                y: 0,
                width: 0,
                height: 0,
                pins: Vec::new(),
                wa_grad: None,
                wa_force: None,
            });
        }
    }

    // Top-level I/O pins.
    let mut pins = Vec::with_capacity(design.pins.len());
    let mut top_pin_by_name: HashMap<&str, usize> = HashMap::with_capacity(design.pins.len());
    for (idx, pin) in design.pins.iter().enumerate() {
        top_pin_by_name.insert(pin.name.as_str(), idx);
        let bbox = top_pin_bounds(pin);
        let (placed, x, y) = match bbox {
            Some([x0, y0, x1, y1]) => (true, 0.5 * (x0 + x1) as f64, 0.5 * (y0 + y1) as f64),
            None => (false, 0.0, 0.0),
        };
        pins.push(TopPinView {
            name: pin.name.clone(),
            net: pin.net.clone(),
            direction: pin.direction.map(def_pin_dir_str),
            purpose: pin.purpose.map_or("signal", def_use_str),
            special: pin.special,
            placed,
            x,
            y,
            bbox,
        });
    }

    // Regular and special nets + WA netlist assembly.
    let mut nets_view = Vec::with_capacity(design.nets.len() + design.special_nets.len());
    let mut wa_nets: Vec<WaNet> = Vec::with_capacity(design.nets.len());

    let declares_macro_pin = |comp: &def::Component, pin_name: &str| -> bool {
        macros
            .get(comp.model.as_str())
            .is_some_and(|m| m.mac.pins.iter().any(|p| p.name == pin_name))
    };

    for (net_kind, net_slice) in [
        (NetKind::Regular, design.nets.as_slice()),
        (NetKind::Special, design.special_nets.as_slice()),
    ] {
        for net in net_slice {
            let mut endpoints = Vec::new();
            let mut wa_pins = Vec::new();

            for conn in &net.connections {
                if let Some(wild_pin) = conn.wildcard_pin() {
                    if let Some(targets) = design.wildcard_components(wild_pin, declares_macro_pin)
                    {
                        for target in targets {
                            if let Some(&c_idx) = comp_by_name.get(target.name.as_str()) {
                                push_component_endpoint(
                                    c_idx,
                                    wild_pin,
                                    &components,
                                    &comp_to_movable,
                                    &mut endpoints,
                                    &mut wa_pins,
                                );
                            }
                        }
                    }
                    continue;
                }
                match conn {
                    Connection::Component { component, pin } => {
                        if let Some(&c_idx) = comp_by_name.get(component.as_str()) {
                            push_component_endpoint(
                                c_idx,
                                pin,
                                &components,
                                &comp_to_movable,
                                &mut endpoints,
                                &mut wa_pins,
                            );
                        }
                    }
                    Connection::Pin(pin_name) => {
                        if let Some(&p_idx) = top_pin_by_name.get(pin_name.as_str()) {
                            let tp = &pins[p_idx];
                            if tp.placed {
                                endpoints.push(NetEndpointView {
                                    label: format!("PIN {}", tp.name),
                                    x: tp.x,
                                    y: tp.y,
                                });
                                wa_pins.push(WaPin::Fixed {
                                    position: (tp.x, tp.y),
                                });
                            }
                        }
                    }
                }
            }

            if matches!(net_kind, NetKind::Regular) && !wa_pins.is_empty() {
                wa_nets.push(WaNet {
                    weight: 1.0,
                    pins: wa_pins,
                });
            }

            let mut segments = Vec::new();
            let mut vias = Vec::new();
            for route in &net.routes {
                let status = route_status_str(route.status);
                for seg in &route.segments {
                    let layer_meta = layer_lookup.get(seg.layer.as_str()).copied();
                    let default_w = layer_meta.map_or(140, |(_, w)| w);
                    let width_dbu = seg.width.unwrap_or(default_w);
                    if seg.points.len() >= 2 {
                        segments.push(WireSegmentView {
                            layer: seg.layer.clone(),
                            layer_index: layer_meta.map(|(i, _)| i),
                            status,
                            width_dbu,
                            points: seg.points.iter().map(|pt| pt.location).collect(),
                        });
                    }
                    for pt in &seg.points {
                        for via in &pt.vias {
                            vias.push(ViaPointView {
                                name: via.name.clone(),
                                x: pt.location.0,
                                y: pt.location.1,
                            });
                        }
                    }
                }
            }

            nets_view.push(NetView {
                name: net.name.clone(),
                kind: match net_kind {
                    NetKind::Regular => "regular",
                    NetKind::Special => "special",
                },
                purpose: net.purpose.map_or(
                    match net_kind {
                        NetKind::Regular => "signal",
                        NetKind::Special => "power",
                    },
                    def_use_str,
                ),
                endpoints,
                segments,
                vias,
            });
        }
    }

    let wa = if let Ok(objective) = wirelength::evaluate(&movable_cells, &wa_nets, wa_gamma) {
        let mut max_force = 0.0_f64;
        for (comp, &m_opt) in components.iter_mut().zip(&comp_to_movable) {
            if let Some(m_idx) = m_opt {
                let (gx, gy) = objective.gradient[m_idx];
                let (fx, fy) = (-gx, -gy);
                let mag = fx.hypot(fy);
                if mag > max_force {
                    max_force = mag;
                }
                comp.wa_grad = Some((gx, gy));
                comp.wa_force = Some((fx, fy));
            }
        }
        Some(WaSummary {
            gamma: wa_gamma,
            objective: objective.value,
            movable_cells: movable_cells.len(),
            evaluated_nets: wa_nets.len(),
            max_force,
        })
    } else {
        None
    };

    ExtractedWorkbench {
        layout: LayoutView {
            design_name: design.name.clone(),
            def_dbu_per_micron: def_scale,
            lef_dbu_per_micron: lef_scale,
            die,
            rows,
            layers,
            components,
            pins,
            nets: nets_view,
        },
        wa,
    }
}

fn push_component_endpoint(
    comp_idx: usize,
    pin_name: &str,
    components: &[ComponentView],
    comp_to_movable: &[Option<usize>],
    endpoints: &mut Vec<NetEndpointView>,
    wa_pins: &mut Vec<WaPin>,
) {
    let comp = &components[comp_idx];
    if !comp.placed {
        return;
    }
    let Some(cpin) = comp.pins.iter().find(|p| p.name == pin_name) else {
        return;
    };
    endpoints.push(NetEndpointView {
        label: format!("{}.{}", comp.name, cpin.name),
        x: cpin.x,
        y: cpin.y,
    });
    if let Some(cell_idx) = comp_to_movable[comp_idx] {
        wa_pins.push(WaPin::Movable {
            cell: cell_idx,
            offset: (cpin.offset_x, cpin.offset_y),
        });
    } else {
        wa_pins.push(WaPin::Fixed {
            position: (cpin.x, cpin.y),
        });
    }
}

fn macro_pin_bounds(pin: &lef::Pin, ratio: f64) -> Option<[f64; 4]> {
    let mut bounds: Option<[f64; 4]> = None;
    let mut include = |x: f64, y: f64| match &mut bounds {
        None => bounds = Some([x, y, x, y]),
        Some(b) => {
            b[0] = b[0].min(x);
            b[1] = b[1].min(y);
            b[2] = b[2].max(x);
            b[3] = b[3].max(y);
        }
    };
    for port in &pin.ports {
        for layer in &port.geometry {
            for shape in &layer.shapes {
                match shape {
                    LefShape::Rect(a, b) => {
                        include(a.0 as f64 * ratio, a.1 as f64 * ratio);
                        include(b.0 as f64 * ratio, b.1 as f64 * ratio);
                    }
                    LefShape::Polygon(pts) => {
                        for &(x, y) in pts {
                            include(x as f64 * ratio, y as f64 * ratio);
                        }
                    }
                }
            }
        }
    }
    bounds
}

fn oriented_pin_offset(
    bounds: [f64; 4],
    origin: (f64, f64),
    size: (f64, f64),
    pos: Position,
) -> (f64, f64) {
    let cx = 0.5 * (bounds[0] + bounds[2]) + origin.0;
    let cy = 0.5 * (bounds[1] + bounds[3]) + origin.1;
    let (rx, ry) = rotate_f64(pos.orientation, cx, cy);
    let (ax, ay) = anchor_f64(pos.orientation, size);
    (ax + rx, ay + ry)
}

fn top_pin_bounds(pin: &def::Pin) -> Option<[i64; 4]> {
    let mut union: Option<[i64; 4]> = None;
    for port in &pin.ports {
        let (_, Some(pos)) = placement_info(port.placement) else {
            return None;
        };
        let mut port_box: Option<[i64; 4]> = None;
        let mut include = |x: i64, y: i64| match &mut port_box {
            None => port_box = Some([x, y, x, y]),
            Some(b) => {
                b[0] = b[0].min(x);
                b[1] = b[1].min(y);
                b[2] = b[2].max(x);
                b[3] = b[3].max(y);
            }
        };
        for shape in &port.shapes {
            match shape {
                PinShape::Rect { corners, .. } => {
                    for &(x, y) in corners {
                        include(x, y);
                    }
                }
                PinShape::Polygon { points, .. } => {
                    for &(x, y) in points {
                        include(x, y);
                    }
                }
            }
        }
        let b = port_box?;
        let (ax, ay) = rotate_i64(pos.orientation, b[0], b[1]);
        let (cx, cy) = rotate_i64(pos.orientation, b[2], b[3]);
        let moved = [
            ax.min(cx) + pos.location.0,
            ay.min(cy) + pos.location.1,
            ax.max(cx) + pos.location.0,
            ay.max(cy) + pos.location.1,
        ];
        union = Some(match union {
            None => moved,
            Some(u) => [
                u[0].min(moved[0]),
                u[1].min(moved[1]),
                u[2].max(moved[2]),
                u[3].max(moved[3]),
            ],
        });
    }
    union
}

fn rotate_f64(orientation: Orientation, x: f64, y: f64) -> (f64, f64) {
    match orientation {
        Orientation::N => (x, y),
        Orientation::S => (-x, -y),
        Orientation::W => (-y, x),
        Orientation::E => (y, -x),
        Orientation::FN => (-x, y),
        Orientation::FW => (y, x),
        Orientation::FS => (x, -y),
        Orientation::FE => (-y, -x),
    }
}

fn rotate_i64(orientation: Orientation, x: i64, y: i64) -> (i64, i64) {
    match orientation {
        Orientation::N => (x, y),
        Orientation::S => (-x, -y),
        Orientation::W => (-y, x),
        Orientation::E => (y, -x),
        Orientation::FN => (-x, y),
        Orientation::FW => (y, x),
        Orientation::FS => (x, -y),
        Orientation::FE => (-y, -x),
    }
}

fn swaps_axes(orientation: Orientation) -> bool {
    matches!(
        orientation,
        Orientation::W | Orientation::E | Orientation::FW | Orientation::FE
    )
}

fn anchor_f64(orientation: Orientation, (w, h): (f64, f64)) -> (f64, f64) {
    match orientation {
        Orientation::N | Orientation::FW => (0.0, 0.0),
        Orientation::S => (w, h),
        Orientation::W => (h, 0.0),
        Orientation::E => (0.0, w),
        Orientation::FN => (w, 0.0),
        Orientation::FS => (0.0, h),
        Orientation::FE => (h, w),
    }
}

fn orientation_str(orientation: Orientation) -> &'static str {
    match orientation {
        Orientation::N => "N",
        Orientation::S => "S",
        Orientation::W => "W",
        Orientation::E => "E",
        Orientation::FN => "FN",
        Orientation::FS => "FS",
        Orientation::FE => "FE",
        Orientation::FW => "FW",
    }
}

fn placement_info(placement: Placement) -> (&'static str, Option<Position>) {
    match placement {
        Placement::Unplaced => ("unplaced", None),
        Placement::Placed(p) => ("placed", Some(p)),
        Placement::Fixed(p) => ("fixed", Some(p)),
        Placement::Cover(p) => ("cover", Some(p)),
    }
}

fn macro_class_str(class: MacroClass) -> &'static str {
    match class {
        MacroClass::Core(_) => "core",
        MacroClass::Block => "block",
        MacroClass::Pad => "pad",
        MacroClass::Endcap(_) => "endcap",
        MacroClass::Cover => "cover",
        MacroClass::Ring => "ring",
    }
}

fn lef_direction_str(dir: LefDirection) -> &'static str {
    match dir {
        LefDirection::Horizontal => "horizontal",
        LefDirection::Vertical => "vertical",
        LefDirection::Diag45 => "diag45",
        LefDirection::Diag135 => "diag135",
    }
}

fn lef_pin_use_str(u: LefPinUse) -> &'static str {
    match u {
        LefPinUse::Signal => "signal",
        LefPinUse::Analog => "analog",
        LefPinUse::Power => "power",
        LefPinUse::Ground => "ground",
        LefPinUse::Clock => "clock",
    }
}

fn def_pin_dir_str(dir: DefPinDirection) -> &'static str {
    match dir {
        DefPinDirection::Input => "input",
        DefPinDirection::Output => "output",
        DefPinDirection::Inout => "inout",
        DefPinDirection::Feedthru => "feedthru",
    }
}

fn def_use_str(u: Use) -> &'static str {
    match u {
        Use::Signal => "signal",
        Use::Analog => "analog",
        Use::Power => "power",
        Use::Ground => "ground",
        Use::Clock => "clock",
        Use::Tieoff => "tieoff",
        Use::Reset => "reset",
        Use::Scan => "scan",
    }
}

fn route_status_str(status: RouteStatus) -> &'static str {
    match status {
        RouteStatus::Routed => "routed",
        RouteStatus::Fixed => "fixed",
        RouteStatus::Cover => "cover",
    }
}

// --- JSON Formatting ---

/// Writes a float with a negative zero printed as `0`, as the workbench has
/// always done; the engine's writer would print `-0`. Adding `0.0` turns
/// `-0.0` into `0.0` and leaves every other value unchanged.
fn float(w: &mut Writer<'_>, value: f64) {
    w.float(value + 0.0);
}

fn format_success(
    layout: &LayoutView,
    wa: Option<&WaSummary>,
    metrics_report_json: &str,
) -> String {
    let mut out = String::with_capacity(metrics_report_json.len() + 8192);
    let mut w = Writer::new(&mut out);
    w.begin_object();
    w.key("schema");
    w.string(WORKBENCH_SCHEMA);
    w.key("ok");
    w.boolean(true);
    w.key("stage");
    w.string("complete");
    w.key("diagnostics");
    w.begin_array();
    w.end_array();
    w.key("layout");
    write_layout(&mut w, layout);
    w.key("wa");
    write_wa(&mut w, wa);
    w.key("metrics_report");
    w.raw_json(metrics_report_json);
    w.end_object();
    out
}

fn format_failure(
    stage: &str,
    diagnostics: &[WorkbenchDiagnostic],
    layout: Option<&LayoutView>,
    wa: Option<&WaSummary>,
    metrics_error_json: Option<&str>,
) -> String {
    let mut out = String::with_capacity(4096);
    let mut w = Writer::new(&mut out);
    w.begin_object();
    w.key("schema");
    w.string(WORKBENCH_SCHEMA);
    w.key("ok");
    w.boolean(false);
    w.key("stage");
    w.string(stage);
    w.key("diagnostics");
    w.begin_array();
    for diag in diagnostics {
        w.begin_object();
        w.key("source");
        w.string(diag.source);
        w.key("code");
        w.string(&diag.code);
        w.key("subject");
        w.string(&diag.subject);
        w.key("message");
        w.string(&diag.message);
        w.key("span");
        match &diag.span {
            Some(sp) => {
                w.begin_object();
                w.key("start");
                w.usize(sp.start);
                w.key("end");
                w.usize(sp.end);
                w.key("line");
                w.usize(sp.line);
                w.key("column");
                w.usize(sp.column);
                w.key("end_line");
                w.usize(sp.end_line);
                w.key("end_column");
                w.usize(sp.end_column);
                w.key("token");
                w.string(&sp.token);
                w.key("snippet");
                w.string(&sp.snippet);
                w.end_object();
            }
            None => w.null(),
        }
        w.end_object();
    }
    w.end_array();
    w.key("layout");
    match layout {
        Some(l) => write_layout(&mut w, l),
        None => w.null(),
    }
    w.key("wa");
    write_wa(&mut w, wa);
    w.key("metrics_report");
    w.null();
    if let Some(err_json) = metrics_error_json {
        w.key("metrics_error");
        w.raw_json(err_json);
    }
    w.end_object();
    out
}

fn write_wa(w: &mut Writer<'_>, wa: Option<&WaSummary>) {
    match wa {
        Some(summary) => {
            w.begin_object();
            w.key("gamma");
            float(w, summary.gamma);
            w.key("objective");
            float(w, summary.objective);
            w.key("movable_cells");
            w.usize(summary.movable_cells);
            w.key("evaluated_nets");
            w.usize(summary.evaluated_nets);
            w.key("max_force");
            float(w, summary.max_force);
            w.end_object();
        }
        None => w.null(),
    }
}

fn write_layout(w: &mut Writer<'_>, layout: &LayoutView) {
    w.begin_object();
    w.key("design");
    w.string(&layout.design_name);
    w.key("def_dbu_per_micron");
    w.int(layout.def_dbu_per_micron);
    w.key("lef_dbu_per_micron");
    w.int(layout.lef_dbu_per_micron);

    w.key("die");
    match &layout.die {
        Some(die) => {
            w.begin_object();
            w.key("x0");
            w.int(die.x0);
            w.key("y0");
            w.int(die.y0);
            w.key("x1");
            w.int(die.x1);
            w.key("y1");
            w.int(die.y1);
            w.key("points");
            w.begin_array();
            for &(px, py) in &die.points {
                w.begin_array();
                w.int(px);
                w.int(py);
                w.end_array();
            }
            w.end_array();
            w.end_object();
        }
        None => w.null(),
    }

    w.key("rows");
    w.begin_array();
    for row in &layout.rows {
        w.begin_object();
        w.key("name");
        w.string(&row.name);
        w.key("site");
        w.string(&row.site);
        w.key("orientation");
        w.string(row.orientation);
        w.key("x0");
        w.int(row.x0);
        w.key("y0");
        w.int(row.y0);
        w.key("x1");
        w.int(row.x1);
        w.key("y1");
        w.int(row.y1);
        w.key("site_width");
        w.int(row.site_width);
        w.key("site_height");
        w.int(row.site_height);
        w.key("count_x");
        w.int(row.count_x);
        w.key("count_y");
        w.int(row.count_y);
        w.end_object();
    }
    w.end_array();

    w.key("layers");
    w.begin_array();
    for layer in &layout.layers {
        w.begin_object();
        w.key("name");
        w.string(&layer.name);
        w.key("index");
        w.usize(layer.index);
        w.key("direction");
        w.string(layer.direction);
        w.key("width_dbu");
        w.int(layer.width_dbu);
        w.key("pitch_dbu");
        w.int(layer.pitch_dbu);
        w.end_object();
    }
    w.end_array();

    w.key("components");
    w.begin_array();
    for comp in &layout.components {
        w.begin_object();
        w.key("name");
        w.string(&comp.name);
        w.key("model");
        w.string(&comp.model);
        w.key("macro_class");
        w.string(comp.macro_class);
        w.key("status");
        w.string(comp.status);
        w.key("orientation");
        w.string(comp.orientation);
        w.key("known_macro");
        w.boolean(comp.known_macro);
        w.key("placed");
        w.boolean(comp.placed);
        w.key("x");
        w.int(comp.x);
        w.key("y");
        w.int(comp.y);
        w.key("width");
        w.int(comp.width);
        w.key("height");
        w.int(comp.height);
        w.key("pins");
        w.begin_array();
        for p in &comp.pins {
            w.begin_object();
            w.key("name");
            w.string(&p.name);
            w.key("use");
            w.string(p.purpose);
            w.key("x");
            float(w, p.x);
            w.key("y");
            float(w, p.y);
            w.end_object();
        }
        w.end_array();
        w.key("wa_grad");
        match comp.wa_grad {
            Some((gx, gy)) => {
                w.begin_array();
                float(w, gx);
                float(w, gy);
                w.end_array();
            }
            None => w.null(),
        }
        w.key("wa_force");
        match comp.wa_force {
            Some((fx, fy)) => {
                w.begin_array();
                float(w, fx);
                float(w, fy);
                w.end_array();
            }
            None => w.null(),
        }
        w.end_object();
    }
    w.end_array();

    w.key("pins");
    w.begin_array();
    for pin in &layout.pins {
        w.begin_object();
        w.key("name");
        w.string(&pin.name);
        w.key("net");
        w.string(&pin.net);
        w.key("direction");
        w.optional_string(pin.direction);
        w.key("use");
        w.string(pin.purpose);
        w.key("special");
        w.boolean(pin.special);
        w.key("placed");
        w.boolean(pin.placed);
        w.key("x");
        float(w, pin.x);
        w.key("y");
        float(w, pin.y);
        w.key("bbox");
        match pin.bbox {
            Some([x0, y0, x1, y1]) => {
                w.begin_array();
                w.int(x0);
                w.int(y0);
                w.int(x1);
                w.int(y1);
                w.end_array();
            }
            None => w.null(),
        }
        w.end_object();
    }
    w.end_array();

    w.key("nets");
    w.begin_array();
    for net in &layout.nets {
        w.begin_object();
        w.key("name");
        w.string(&net.name);
        w.key("kind");
        w.string(net.kind);
        w.key("use");
        w.string(net.purpose);
        w.key("endpoints");
        w.begin_array();
        for ep in &net.endpoints {
            w.begin_object();
            w.key("label");
            w.string(&ep.label);
            w.key("x");
            float(w, ep.x);
            w.key("y");
            float(w, ep.y);
            w.end_object();
        }
        w.end_array();
        w.key("segments");
        w.begin_array();
        for seg in &net.segments {
            w.begin_object();
            w.key("layer");
            w.string(&seg.layer);
            w.key("layer_index");
            match seg.layer_index {
                Some(idx) => w.usize(idx),
                None => w.null(),
            }
            w.key("status");
            w.string(seg.status);
            w.key("width_dbu");
            w.int(seg.width_dbu);
            w.key("points");
            w.begin_array();
            for &(px, py) in &seg.points {
                w.begin_array();
                w.int(px);
                w.int(py);
                w.end_array();
            }
            w.end_array();
            w.end_object();
        }
        w.end_array();
        w.key("vias");
        w.begin_array();
        for via in &net.vias {
            w.begin_object();
            w.key("name");
            w.string(&via.name);
            w.key("x");
            w.int(via.x);
            w.key("y");
            w.int(via.y);
            w.end_object();
        }
        w.end_array();
        w.end_object();
    }
    w.end_array();

    w.end_object();
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_LEF: &str = "VERSION 5.8 ;
UNITS
  DATABASE MICRONS 1000 ;
END UNITS
SITE CoreSite
  CLASS CORE ;
  SYMMETRY X Y ;
  SIZE 0.400 BY 2.400 ;
END CoreSite
LAYER M1
  TYPE ROUTING ;
  DIRECTION HORIZONTAL ;
  PITCH 0.400 ;
  WIDTH 0.140 ;
  SPACING 0.140 ;
END M1
LAYER V12
  TYPE CUT ;
  WIDTH 0.140 ;
  SPACING 0.160 ;
END V12
LAYER M2
  TYPE ROUTING ;
  DIRECTION VERTICAL ;
  PITCH 0.400 ;
  WIDTH 0.140 ;
  SPACING 0.140 ;
END M2
VIA VIA12 DEFAULT
  LAYER M1 ;
    RECT -0.090 -0.090 0.090 0.090 ;
  LAYER V12 ;
    RECT -0.070 -0.070 0.070 0.070 ;
  LAYER M2 ;
    RECT -0.090 -0.090 0.090 0.090 ;
END VIA12
MACRO INV_X1
  CLASS CORE ;
  ORIGIN 0 0 ;
  SIZE 0.800 BY 2.400 ;
  SYMMETRY X Y ;
  SITE CoreSite ;
  PIN A
    DIRECTION INPUT ;
    USE SIGNAL ;
    PORT
      LAYER M1 ;
        RECT 0.100 1.000 0.300 1.400 ;
    END
  END A
  PIN Y
    DIRECTION OUTPUT ;
    USE SIGNAL ;
    PORT
      LAYER M1 ;
        RECT 0.500 1.000 0.700 1.400 ;
    END
  END Y
END INV_X1
END LIBRARY
";

    const SAMPLE_DEF: &str = "VERSION 5.8 ;
DIVIDERCHAR \"/\" ;
BUSBITCHARS \"[]\" ;
DESIGN sample_datapath ;
UNITS DISTANCE MICRONS 1000 ;
DIEAREA ( 0 0 ) ( 8000 4800 ) ;
ROW ROW_0 CoreSite 0 0 N DO 20 BY 1 STEP 400 0 ;
ROW ROW_1 CoreSite 0 2400 FS DO 20 BY 1 STEP 400 0 ;
TRACKS Y 200 DO 12 STEP 400 LAYER M1 ;
TRACKS X 200 DO 20 STEP 400 LAYER M2 ;
COMPONENTS 2 ;
  - u0 INV_X1 + PLACED ( 800 0 ) N ;
  - u1 INV_X1 + PLACED ( 5600 2400 ) FS ;
END COMPONENTS
PINS 2 ;
  - in0 + NET n_in + DIRECTION INPUT + USE SIGNAL
    + LAYER M1 ( -100 -100 ) ( 100 100 )
    + FIXED ( 100 1200 ) N ;
  - out0 + NET n_out + DIRECTION OUTPUT + USE SIGNAL
    + LAYER M1 ( -100 -100 ) ( 100 100 )
    + FIXED ( 7900 3600 ) N ;
END PINS
NETS 3 ;
  - n_in ( PIN in0 ) ( u0 A )
    + ROUTED M1 ( 100 1200 ) ( 1000 * ) ;
  - n_mid ( u0 Y ) ( u1 A )
    + ROUTED M1 ( 1400 1200 ) ( 3600 * ) VIA12
    NEW M2 ( 3600 1200 ) ( * 3600 ) VIA12
    NEW M1 ( 3600 3600 ) ( 5800 * ) ;
  - n_out ( u1 Y ) ( PIN out0 ) ;
END NETS
END DESIGN
";

    fn build_payload(grid: &str, gamma: &str, lef: &str, def: &str) -> String {
        format!(
            "===GRID_BINS===\n{grid}\n===WA_GAMMA===\n{gamma}\n===LEF===\n{lef}\n===DEF===\n{def}"
        )
    }

    #[test]
    fn request_parser_preserves_exact_lef_and_def_slices() {
        let lef_no_nl = SAMPLE_LEF.trim_end_matches('\n');
        let def_no_nl = SAMPLE_DEF.trim_end_matches('\n');
        let payload = build_payload("8", "500", lef_no_nl, def_no_nl);
        let parsed = parse_request(&payload).expect("valid payload");
        assert_eq!(parsed.grid_columns, 8);
        assert_eq!(parsed.grid_rows, 8);
        assert!((parsed.wa_gamma - 500.0).abs() < 1e-12);
        assert_eq!(parsed.lef, lef_no_nl);
        assert_eq!(parsed.def, def_no_nl);

        let payload_nl = build_payload("16x4", "250.5", SAMPLE_LEF, SAMPLE_DEF);
        let parsed_nl = parse_request(&payload_nl).expect("valid payload with trailing newlines");
        assert_eq!(parsed_nl.grid_columns, 16);
        assert_eq!(parsed_nl.grid_rows, 4);
        assert_eq!(parsed_nl.lef, SAMPLE_LEF);
        assert_eq!(parsed_nl.def, SAMPLE_DEF);
    }

    #[test]
    fn evaluates_valid_design_with_metrics_routes_and_wa_forces() {
        let payload = build_payload("4", "400", SAMPLE_LEF, SAMPLE_DEF);
        let json = evaluate_payload(&payload);
        assert!(json.contains("\"schema\":\"ariadne-pnr/workbench/1\""));
        assert!(json.contains("\"ok\":true"));
        assert!(json.contains("\"stage\":\"complete\""));
        assert!(json.contains("\"metrics_report\":{\"schema\":\"ariadne-pnr/metrics/2\""));
        assert!(json.contains("\"total_hpwl\":"));
        assert!(json.contains("\"total_steiner\":"));
        assert!(json.contains("\"wa_grad\":["));
        assert!(json.contains("\"wa_force\":["));
        assert!(json.contains("\"vias\":[{\"name\":\"VIA12\""));
    }

    #[test]
    fn reports_exact_source_span_for_lef_def_mismatch() {
        let bad_def = SAMPLE_DEF.replace("u1 INV_X1", "u1 MISSING_CELL_X9");
        let payload = build_payload("8", "500", SAMPLE_LEF, &bad_def);
        let json = evaluate_payload(&payload);
        assert!(json.contains("\"ok\":false"));
        assert!(json.contains("\"stage\":\"lef_def_validate\""));
        assert!(json.contains("\"code\":\"lef_def_mismatch\""));
        assert!(json.contains("\"token\":\"MISSING_CELL_X9\""));
        // Partial layout is still emitted so the viewport can highlight the offending instance.
        assert!(json.contains("\"known_macro\":false"));
    }

    #[test]
    fn writes_a_negative_zero_float_as_zero() {
        let wa = WaSummary {
            gamma: -0.0,
            objective: -0.0,
            movable_cells: 2,
            evaluated_nets: 3,
            max_force: -0.0,
        };
        let mut out = String::new();
        let mut w = Writer::new(&mut out);
        w.begin_object();
        w.key("wa");
        write_wa(&mut w, Some(&wa));
        w.end_object();
        assert_eq!(
            out,
            r#"{"wa":{"gamma":0,"objective":0,"movable_cells":2,"evaluated_nets":3,"max_force":0}}"#
        );
    }
}
