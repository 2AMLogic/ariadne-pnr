use ariadne_pnr::def::{self, Connection, Net, Orientation, Placement, RouteStatus, ViaDefinition};
use ariadne_pnr::geometry::Dbu;
use ariadne_pnr::lef::{self, LayerKind, MacroClass};
use std::process::Command;

/// One original, synthetic technology, macro and design set.
struct Set {
    name: &'static str,
    technology: &'static str,
    macros: &'static str,
    design: &'static str,
    /// Database units per micron, the site size in DBUs, the sites per row,
    /// the row count and the component count.
    shape: (i64, (i64, i64), i64, usize, usize),
    /// The half-width of the first DEF via's cut, the generated via's cut size,
    /// and the wiring groups of the regular and the special nets.
    counts: (i64, i64, usize, usize),
    /// An instance, a wire and a via reference to break: the anchor that
    /// occurs once, the token inside it, and the expected message.
    probes: [(&'static str, &'static str, &'static str); 3],
}

const SETS: [Set; 3] = [
    Set {
        name: "sky130_like",
        technology: include_str!("fixtures/sky130_like/technology.lef"),
        macros: include_str!("fixtures/sky130_like/macros.lef"),
        design: include_str!("fixtures/sky130_like/design.def"),
        shape: (1000, (420, 2800), 16, 4, 10),
        counts: (11, 26, 5, 2),
        probes: [
            (
                "- u_bank0 BankA + FIXED",
                "BankA",
                "component u_bank0 uses unknown macro BankAX",
            ),
            (
                "+ ROUTED S1 ( 130 1320 )",
                "S1",
                "net n_in routes on unknown layer S1X",
            ),
            (
                "( 110 * ) Gen_S1_Cut1_S2",
                "Gen_S1_Cut1_S2",
                "net n_in uses unknown via Gen_S1_Cut1_S2X",
            ),
        ],
    },
    Set {
        name: "gf180_like",
        technology: include_str!("fixtures/gf180_like/technology.lef"),
        macros: include_str!("fixtures/gf180_like/macros.lef"),
        design: include_str!("fixtures/gf180_like/design.def"),
        shape: (2000, (1200, 6400), 40, 4, 9),
        counts: (130, 260, 5, 3),
        probes: [
            (
                "- u_rom0 RomG + FIXED",
                "RomG",
                "component u_rom0 uses unknown macro RomGX",
            ),
            (
                "+ ROUTED Mtl1 ( 730 1535 )",
                "Mtl1",
                "net n_data routes on unknown layer Mtl1X",
            ),
            (
                "( 4370 * ) Mtl1_Cut1_Mtl2",
                "Mtl1_Cut1_Mtl2",
                "net n_data uses unknown via Mtl1_Cut1_Mtl2X",
            ),
        ],
    },
    Set {
        name: "asap7_like",
        technology: include_str!("fixtures/asap7_like/technology.lef"),
        macros: include_str!("fixtures/asap7_like/macros.lef"),
        design: include_str!("fixtures/asap7_like/design.def"),
        shape: (1000, (54, 540), 200, 10, 9),
        counts: (5, 9, 5, 3),
        probes: [
            (
                "- u_sram0 SramF + FIXED",
                "SramF",
                "component u_sram0 uses unknown macro SramFX",
            ),
            (
                "+ ROUTED W1 ( 29 493 )",
                "W1",
                "net n_a routes on unknown layer W1X",
            ),
            (
                "( 29 * ) W1_C1_W2",
                "W1_C1_W2",
                "net n_a uses unknown via W1_C1_W2X",
            ),
        ],
    },
];

/// The library a design is checked against: the technology file with the
/// abstracts of the macro file appended. Both files must agree on the
/// scale and the site.
fn library(set: &Set) -> lef::Technology {
    let mut library = lef::parse(set.technology).unwrap();
    let abstracts = lef::parse(set.macros).unwrap();
    assert_eq!(library.scale, abstracts.scale, "{}", set.name);
    assert_eq!(library.sites, abstracts.sites, "{}", set.name);
    library.macros.extend(abstracts.macros);
    library
}

/// Replace the `token` inside the single occurrence of `anchor`, and locate
/// the replacement.
fn replace_token(
    source: &str,
    anchor: &str,
    token: &str,
    replacement: &str,
) -> (String, std::ops::Range<usize>) {
    assert_eq!(source.matches(anchor).count(), 1, "{anchor}");
    let start = source.find(anchor).unwrap() + anchor.find(token).unwrap();
    let mut text = String::from(&source[..start]);
    text.push_str(replacement);
    text.push_str(&source[start + token.len()..]);
    (text, start..start + replacement.len())
}

#[test]
fn fixture_sets_round_trip_in_exact_dbus() {
    for set in &SETS {
        let (scale, site, sites_per_row, rows, components) = set.shape;
        let (stack_cut, generated_cut, wired_nets, wired_special) = set.counts;
        let library = library(set);
        assert_eq!(library.scale.dbu_per_micron(), scale, "{}", set.name);
        assert_eq!(library.sites[0].size, site, "{}", set.name);
        let core = library.macro_by_name(&library.macros[0].name).unwrap();
        assert_eq!(core.class, MacroClass::Core(None), "{}", set.name);
        let (width, height) = core.size.unwrap();
        assert_eq!((height, width % site.0), (site.1, 0), "{}", set.name);
        assert!(library
            .layers
            .iter()
            .any(|layer| { matches!(layer.kind, lef::LayerKind::Routing(_)) }));
        assert_eq!(library.vias.len(), 3, "{}", set.name);
        assert_eq!(library.via_rules.len(), 1, "{}", set.name);

        let design = def::parse(set.design).unwrap();
        assert_eq!(def::validate(set.design, &library).unwrap(), design);
        assert_eq!(design.scale.unwrap().dbu_per_micron(), scale);
        assert_eq!(design.rows.len(), rows);
        for row in &design.rows {
            let count = row.repeat.map(|repeat| repeat.count);
            assert_eq!(count, Some((sites_per_row, 1)), "{}", set.name);
            assert_eq!((row.origin.0, row.origin.1 % site.1), (0, 0));
        }
        assert_eq!(design.components.len(), components);
        assert!(design
            .components
            .iter()
            .any(|c| c.placement == Placement::Unplaced));
        let orientations: Vec<_> = design
            .components
            .iter()
            .filter_map(|component| match component.placement {
                Placement::Unplaced => None,
                Placement::Placed(position)
                | Placement::Fixed(position)
                | Placement::Cover(position) => Some(position.orientation),
            })
            .collect();
        for orientation in [Orientation::N, Orientation::FS, Orientation::FN] {
            assert!(orientations.contains(&orientation), "{}", set.name);
        }

        assert_eq!(design.vias.len(), 3, "{}", set.name);
        let def::ViaDefinition::Fixed(shapes) = &design.vias[0].definition else {
            panic!("expected a fixed via in {}", set.name);
        };
        assert_eq!(shapes.len(), 3);
        let cut = [(-stack_cut, -stack_cut), (stack_cut, stack_cut)];
        assert_eq!(
            shapes[1].geometry,
            def::ViaGeometry::Rect(cut),
            "{}",
            set.name
        );
        let def::ViaDefinition::Generated(rule) = &design.vias[2].definition else {
            panic!("expected a generated via in {}", set.name);
        };
        assert!(
            library
                .layers
                .iter()
                .any(|layer| layer.name == rule.layers[1]
                    && matches!(layer.kind, lef::LayerKind::Cut(_))),
            "{}: the generated cut layer is declared",
            set.name
        );
        assert_eq!(rule.cut_size, (generated_cut, generated_cut));

        assert_eq!(design.nets.len(), 4, "{}", set.name);
        assert_eq!(design.special_nets.len(), 2, "{}", set.name);
        assert!(design.nets[3].routes.is_empty());
        for (nets, wide) in [(&design.nets, false), (&design.special_nets, true)] {
            assert_eq!(
                nets.iter().map(|net| net.routes.len()).sum::<usize>(),
                if wide { wired_special } else { wired_nets },
                "{}",
                set.name
            );
            let widths: Vec<_> = nets
                .iter()
                .flat_map(|net| &net.routes)
                .flat_map(|route| &route.segments)
                .map(|segment| segment.width.is_some())
                .collect();
            assert!(
                if wide {
                    widths.iter().any(|width| *width)
                } else {
                    widths.iter().all(|width| !*width)
                },
                "{}",
                set.name
            );
            for net in nets {
                for route in &net.routes {
                    assert!(!route.segments.is_empty());
                    for segment in &route.segments {
                        assert!(!segment.points.is_empty());
                        for via in segment.points.iter().flat_map(|point| &point.vias) {
                            assert!(
                                design.vias.iter().any(|v| v.name == via.name)
                                    || library.vias.iter().any(|v| v.name == via.name),
                                "{}: {} names a declared via",
                                set.name,
                                via.name
                            );
                        }
                    }
                }
            }
        }
        let statuses = |nets: &[def::Net]| {
            nets.iter()
                .flat_map(|net| &net.routes)
                .map(|route| route.status)
                .collect::<Vec<_>>()
        };
        assert_eq!(design.nets[0].routes[0].status, RouteStatus::Routed);
        let regular = statuses(&design.nets);
        for status in [RouteStatus::Routed, RouteStatus::Fixed, RouteStatus::Cover] {
            assert!(regular.contains(&status), "{}: {status:?}", set.name);
        }
        let special = statuses(&design.special_nets);
        assert_eq!(special[0], RouteStatus::Routed, "{}", set.name);
        assert!(special.contains(&RouteStatus::Fixed), "{}", set.name);

        let emitted = def::write(&design).unwrap();
        let reparsed = def::parse(&emitted).unwrap();
        assert_eq!(reparsed, design, "{}", set.name);
        assert_eq!(def::write(&reparsed).unwrap(), emitted, "{}", set.name);
        assert_eq!(def::validate(&emitted, &library).unwrap(), design);

        let technology = lef::parse(set.technology).unwrap();
        let text = lef::write(&technology).unwrap();
        assert_eq!(lef::parse(&text).unwrap(), technology);
        assert_eq!(lef::write(&lef::parse(&text).unwrap()).unwrap(), text);
        let abstracts = lef::parse(set.macros).unwrap();
        let text = lef::write(&abstracts).unwrap();
        assert_eq!(lef::parse(&text).unwrap(), abstracts);
        assert_eq!(lef::write(&lef::parse(&text).unwrap()).unwrap(), text);
        let text = lef::write(&library).unwrap();
        assert_eq!(lef::parse(&text).unwrap(), library, "{}", set.name);
        assert_eq!(lef::write(&lef::parse(&text).unwrap()).unwrap(), text);
    }
}

#[test]
fn validation_reports_each_mismatch_at_its_def_token() {
    let library = library(&SETS[0]);
    let design = SETS[0].design;
    for (anchor, token, replacement, message) in [
        // An unknown component macro; names compare case-sensitively.
        (
            "- u_inv1 InvA + PLACED",
            "InvA",
            "InvB",
            "component u_inv1 uses unknown macro InvB",
        ),
        (
            "- u_inv2 InvA + FIXED",
            "InvA",
            "inva",
            "component u_inv2 uses unknown macro inva",
        ),
        // A layer the library does not declare, and a declared cut layer.
        (
            "NEW S2 ( 2940 5880 ) ( 1260 5880 )",
            "S2",
            "S9",
            "net n_bank routes on unknown layer S9",
        ),
        (
            "NEW S2 ( 2940 5880 ) ( 1260 5880 )",
            "S2",
            "Cut2",
            "net n_bank routes on Cut2, which is not a routing layer",
        ),
        // A via that neither the DEF VIAS section nor the library declares.
        (
            "( 460 * ) Gen_S1_Cut1_S2 N",
            "Gen_S1_Cut1_S2",
            "Gen_S1_Cut1_S3",
            "net n_in uses unknown via Gen_S1_Cut1_S3",
        ),
        (
            "S3 300 ( 210 2730 ) S2_Cut2_S3",
            "S2_Cut2_S3",
            "S2_Cut2_S9",
            "special net vdd uses unknown via S2_Cut2_S9",
        ),
        // A DEF via with an undeclared geometry layer.
        (
            "+ RECT Kontakt ( -11 -11 ) ( 11 11 )",
            "Kontakt",
            "KontaktX",
            "via Stack_Lok_S1 uses unknown layer KontaktX",
        ),
        // A DEF via generated by an undeclared rule, or on an undeclared layer.
        (
            "+ VIARULE S1_Cut1_S2",
            "S1_Cut1_S2",
            "S1_Cut1_S9",
            "via Gen_S1_Cut1_S2 uses unknown via rule S1_Cut1_S9",
        ),
        (
            "+ LAYERS S1 Cut1 S2",
            "S2",
            "S9",
            "via Gen_S1_Cut1_S2 generates cuts on unknown layer S9",
        ),
        // A DEF scale that differs from the LEF database.
        (
            "UNITS DISTANCE MICRONS 1000 ;",
            "1000",
            "2000",
            "DEF UNITS DISTANCE MICRONS 2000 differs from the LEF database of 1000 units per micron",
        ),
    ] {
        let (source, span) = replace_token(design, anchor, token, replacement);
        let error = def::validate(&source, &library).unwrap_err();
        assert_eq!(error.message, message, "{replacement}");
        assert_eq!(error.span.start..error.span.end, span, "{message}");
        assert_eq!(&source[span], replacement, "{message}");
    }
}

#[test]
fn every_set_locates_its_macros_layers_and_vias() {
    for set in &SETS {
        let library = library(set);
        for (anchor, token, message) in set.probes {
            let (source, span) = replace_token(set.design, anchor, token, &format!("{token}X"));
            let error = def::validate(&source, &library).unwrap_err();
            assert_eq!(error.message, message, "{}", set.name);
            assert_eq!(error.span.start..error.span.end, span, "{}", set.name);
            assert_eq!(&source[span], format!("{token}X"));
        }
    }
}

#[test]
fn validation_accepts_a_design_without_units_and_reports_malformed_input() {
    let library = library(&SETS[1]);
    let design = def::validate("DESIGN bare ; END DESIGN", &library).unwrap();
    assert_eq!(design.scale, None);
    def::validate(&format!("\n{}", SETS[1].design), &library).unwrap();

    for (source, context, message) in [
        (
            "DESIGN d ; UNITS DISTANCE MICRONS 2000 ; NETS 1 ; - n + ROUTED ( 0 0 ) ; END NETS END DESIGN",
            "NETS 1 ; - n + ROUTED ",
            "expected a routing layer name",
        ),
        (
            "DESIGN d ; UNITS DISTANCE MICRONS 2000 ; NETS 1 ; - n + ROUTED m ( 0 0 ) NEW ; END NETS END DESIGN",
            "NETS 1 ; - n + ROUTED m ( 0 0 ) NEW ",
            "NEW needs a layer and a point",
        ),
        (
            "DESIGN d ; UNITS DISTANCE MICRONS 2000 ; NETS 1 ; - n + ROUTED m ( 0 x ) ; END NETS END DESIGN",
            "NETS 1 ; - n + ROUTED m ( 0 ",
            "expected a 64-bit integer",
        ),
        (
            "DESIGN d ; UNITS DISTANCE MICRONS 2000 ; VIAS 1 ; - v + POLYGON m ( 0 0 ) ( 1 1 ) ; END VIAS END DESIGN",
            "VIAS 1 ; - v + ",
            "a via POLYGON needs at least three points",
        ),
        (
            "DESIGN d ; UNITS DISTANCE MICRONS 2000 ; COMPONENTS 1 ; - u ; END COMPONENTS END DESIGN",
            "COMPONENTS 1 ; - u ",
            "expected a LEF/DEF identifier",
        ),
    ] {
        let error = def::validate(source, &library).unwrap_err();
        assert_eq!(error.message, message);
        let start = source.find(context).unwrap() + context.len();
        let end = source[start..]
            .find(char::is_whitespace)
            .map_or(source.len(), |len| start + len);
        assert_eq!(error.span.start..error.span.end, start..end, "{error}");
    }
    let truncated = &SETS[1].design[..SETS[1].design.len() - 4];
    let error = def::validate(truncated, &library).unwrap_err();
    assert_eq!(error.message, "expected DESIGN");
    let error = def::validate("", &library).unwrap_err();
    assert_eq!(
        (error.message.as_str(), error.span.start..error.span.end),
        ("expected END DESIGN", 0..0)
    );
}

#[test]
fn repeated_net_sections_keep_each_layer_and_via_span() {
    let library = library(&SETS[2]);
    for (section, width) in [("NETS", ""), ("SPECIALNETS", " 10")] {
        let good = format!("W2{width} ( 0 0 ) W2_C2_W3");
        for bad in [
            good.replace("W2_C2_W3", "BAD_VIA"),
            good.replacen("W2", "BAD_LAYER", 1),
        ] {
            for (first, second) in [(&good, &bad), (&bad, &good)] {
                let source = format!(
                    "DESIGN d ; UNITS DISTANCE MICRONS 1000 ; \
                     {section} 1 ; - a + ROUTED {first} ; END {section} \
                     {section} 1 ; - b + ROUTED {second} ; END {section} END DESIGN"
                );
                let error = def::validate(&source, &library).unwrap_err();
                let token = if bad.contains("BAD_VIA") {
                    "BAD_VIA"
                } else {
                    "BAD_LAYER"
                };
                let start = source.find(token).unwrap();
                assert_eq!(
                    error.span.start..error.span.end,
                    start..start + token.len(),
                    "{source}"
                );
                assert!(error.message.ends_with(token), "{error}");
            }
        }
    }
}

#[test]
fn both_net_kinds_continue_on_the_same_path_after_a_via() {
    let library = library(&SETS[2]);
    for (section, width) in [("NETS", ""), ("SPECIALNETS", " 10")] {
        let source = format!(
            "DESIGN d ; UNITS DISTANCE MICRONS 1000 ; {section} 1 ; \
            - n + ROUTED W2{width} ( 0 0 ) W2_C2_W3 N ( 5 * ) W2_C2_W3 ( 9 * ) ; \
            END {section} END DESIGN"
        );
        let design = def::validate(&source, &library).unwrap();
        let emitted = def::write(&design).unwrap();
        assert!(emitted.contains(&format!(
            "+ ROUTED W2{width} ( 0 0 ) W2_C2_W3 N ( 5 0 ) W2_C2_W3 ( 9 0 ) ;"
        )));
        assert_eq!(def::validate(&emitted, &library).unwrap(), design);
    }
}

fn routing_layer_index(library: &lef::Technology, name: &str) -> Option<usize> {
    library
        .layers
        .iter()
        .position(|layer| layer.name == name)
        .filter(|&index| matches!(library.layers[index].kind, LayerKind::Routing(_)))
}

fn via_span<'a>(
    design: &'a def::Design,
    library: &'a lef::Technology,
    name: &str,
) -> Option<(&'a str, &'a str)> {
    let names: Vec<&str> = if let Some(via) = design.vias.iter().find(|via| via.name == name) {
        match &via.definition {
            ViaDefinition::Fixed(shapes) => {
                shapes.iter().map(|shape| shape.layer.as_str()).collect()
            }
            ViaDefinition::Generated(rule) => rule.layers.iter().map(String::as_str).collect(),
        }
    } else {
        library
            .vias
            .iter()
            .find(|via| via.name == name)?
            .layers
            .iter()
            .map(|layer| layer.name.as_str())
            .collect()
    };
    let mut routing = names
        .into_iter()
        .filter_map(|name| Some((routing_layer_index(library, name)?, name)))
        .collect::<Vec<_>>();
    routing.sort_by_key(|&(index, _)| index);
    Some((routing.first()?.1, routing.last()?.1))
}

// A route can change layers at any point, so coverage belongs to an edge's
// active layer. A single-point wire is represented by equal endpoints.
struct WireEdge<'a> {
    layer: &'a str,
    endpoints: [(Dbu, Dbu); 2],
}

fn wire_covers(edge: &WireEdge, location: (Dbu, Dbu)) -> bool {
    let between = |a: Dbu, b: Dbu, value: Dbu| (a.min(b)..=a.max(b)).contains(&value);
    let [a, b] = edge.endpoints;
    edge.endpoints.contains(&location)
        || (a.0 == b.0 && location.0 == a.0 && between(a.1, b.1, location.1))
        || (a.1 == b.1 && location.1 == a.1 && between(a.0, b.0, location.0))
}

fn check_component_pins(set: &Set, design: &def::Design, library: &lef::Technology) {
    for net in design.nets.iter().chain(&design.special_nets) {
        for connection in &net.connections {
            let Connection::Component {
                component: name,
                pin,
            } = connection
            else {
                continue;
            };
            let instance = design
                .components
                .iter()
                .find(|component| component.name == *name)
                .unwrap();
            let model = library.macro_by_name(&instance.model).unwrap();
            assert!(
                model.pins.iter().any(|candidate| candidate.name == *pin),
                "{}: net {} connects {}.{}, which {} does not declare",
                set.name,
                net.name,
                instance.name,
                pin,
                model.name
            );
        }
    }
}

fn check_net_wiring(set: &Set, design: &def::Design, library: &lef::Technology, net: &Net) {
    let label = format!("{}: net {}", set.name, net.name);
    let wires: Vec<_> = net
        .routes
        .iter()
        .flat_map(|route| &route.segments)
        .collect();
    let vias_at = |location| {
        wires
            .iter()
            .flat_map(|wire| &wire.points)
            .filter(move |point| point.location == location)
            .flat_map(|point| &point.vias)
    };
    let mut edges = Vec::new();
    let mut via_exits = Vec::new();
    for wire in &wires {
        let mut layer = wire.layer.as_str();
        let mut depth = routing_layer_index(library, layer).unwrap();
        let mut previous = wire.points[0].location;
        for point in &wire.points {
            // The incoming edge is on the layer reached at the previous point.
            // Include the starting point even for a via-only segment.
            edges.push(WireEdge {
                layer,
                endpoints: [previous, point.location],
            });
            previous = point.location;
            let mut direction = 0;
            for via in &point.vias {
                let (bottom, top) = via_span(design, library, &via.name).unwrap();
                assert!(
                    layer == bottom || layer == top,
                    "{label}: a wire on {layer} lists via {}, which joins {bottom} and {top}",
                    via.name
                );
                let next = if layer == bottom { top } else { bottom };
                let next_depth = routing_layer_index(library, next).unwrap();
                let next_direction = i32::from(next_depth > depth) - i32::from(next_depth < depth);
                assert!(
                    direction == 0 || direction == next_direction,
                    "{label}: via {} stacked at {:?} returns from {layer} to {next}",
                    via.name,
                    point.location
                );
                direction = next_direction;
                depth = next_depth;
                layer = next;
            }
            if !point.vias.is_empty() {
                via_exits.push((point.location, layer));
            }
        }
    }
    // The landing wire may be an outgoing edge or another route segment.
    for (location, layer) in via_exits {
        assert!(
            edges
                .iter()
                .any(|edge| edge.layer == layer && wire_covers(edge, location)),
            "{label}: the via stack at {location:?} ends on {layer}, where the net has no wire",
        );
    }
    for (index, first) in edges.iter().enumerate() {
        for second in &edges[index + 1..] {
            if first.layer == second.layer {
                continue;
            }
            for location in first.endpoints {
                if !second.endpoints.contains(&location) {
                    continue;
                }
                let spans: Vec<(&str, &str)> = vias_at(location)
                    .filter_map(|via| via_span(design, library, &via.name))
                    .collect();
                let mut reached: Vec<&str> = vec![first.layer];
                let mut grew = true;
                while grew {
                    grew = false;
                    for &(bottom, top) in &spans {
                        let outside = if reached.contains(&bottom) {
                            top
                        } else if reached.contains(&top) {
                            bottom
                        } else {
                            continue;
                        };
                        if !reached.contains(&outside) {
                            reached.push(outside);
                            grew = true;
                        }
                    }
                }
                assert!(
                    reached.contains(&second.layer),
                    "{label}: wires on {} and {} meet at {:?} without a via",
                    first.layer,
                    second.layer,
                    location
                );
            }
        }
    }
}

#[test]
fn orientation_is_one_type_across_both_front_ends() {
    let foreign: lef::Orientation = ariadne_pnr::geometry::Orientation::FS;
    let component: def::Orientation = foreign;
    assert_eq!(component, Orientation::FS);
}

#[test]
fn sky130_like_connections_name_pins_their_macros_declare() {
    let set = &SETS[0];
    let library = library(set);
    let design = def::validate(set.design, &library).unwrap();
    check_component_pins(set, &design, &library);
}

#[test]
fn sky130_like_via_transitions_join_the_wires_they_sit_between() {
    let set = &SETS[0];
    let library = library(set);
    let design = def::validate(set.design, &library).unwrap();
    for net in design.nets.iter().chain(&design.special_nets) {
        check_net_wiring(set, &design, &library, net);
    }
}

// The same n_in wires can be expressed as one path instead of three NEW segments.
const N_IN_ROUTE: &str = "\
+ ROUTED S1 ( 130 1320 ) ( 110 * ) Gen_S1_Cut1_S2
      NEW S2 ( 110 1320 ) ( 460 * ) Gen_S1_Cut1_S2 N
      NEW S1 ( 460 1320 ) ( * 1260 ) ;";

#[test]
fn sky130_like_via_continuations_change_the_active_wire_layer() {
    let set = &SETS[0];
    let library = library(set);
    let (source, _) = replace_token(
        set.design,
        N_IN_ROUTE,
        N_IN_ROUTE,
        "+ ROUTED S1 ( 130 1320 ) ( 110 * ) Gen_S1_Cut1_S2 ( 460 * ) Gen_S1_Cut1_S2 N ( * 1260 ) ;",
    );
    let design = def::validate(&source, &library).unwrap();
    let net = design.nets.iter().find(|net| net.name == "n_in").unwrap();
    check_net_wiring(set, &design, &library, net);
}

#[test]
#[should_panic(expected = "a wire on S2 lists via Stack_Lok_S1, which joins Lok and S1")]
fn sky130_like_subsequent_via_must_touch_the_active_wire_layer() {
    let set = &SETS[0];
    let library = library(set);
    // The extra NEW segments cover the apparent via exits if both vias
    // are incorrectly evaluated from the starting layer S1.
    let (source, _) = replace_token(
        set.design,
        N_IN_ROUTE,
        N_IN_ROUTE,
        "+ ROUTED S1 ( 130 1320 ) ( 110 * ) Gen_S1_Cut1_S2 ( 460 * ) Stack_Lok_S1
      NEW S2 ( 110 1320 ) ( 300 * )
      NEW Lok ( 460 1320 ) ( * 1260 ) ;",
    );
    let design = def::validate(&source, &library).unwrap();
    let net = design.nets.iter().find(|net| net.name == "n_in").unwrap();
    check_net_wiring(set, &design, &library, net);
}

#[test]
fn openroad_imports_the_sky130_like_set_end_to_end() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let run = Command::new("openroad")
        .current_dir(root)
        .args(["-no_init", "-exit", "tests/openroad-import.tcl"])
        .output();
    let output = match run {
        Ok(output) => output,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("openroad is not installed; the import check is skipped");
            return;
        }
        Err(error) => panic!("cannot run openroad: {error}"),
    };
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{text}");
    assert!(
        text.contains("ARIADNE IMPORT OK regular_nets=4 special_nets=2"),
        "{text}"
    );
    assert!(
        !text
            .lines()
            .any(|line| line.contains("[WARNING") || line.contains("[ERROR")),
        "{text}"
    );
}
