//! Cross-checks of a DEF design against the LEF library it belongs to.
use super::parser::{self, NetSpans, Reference, ReferenceKind, SourceIndex, ViaSpans};
use super::{Design, Net, Via, ViaDefinition};
use crate::diagnostic::Diagnostic;
use crate::lef::{Layer, LayerKind, Technology};
use std::collections::HashSet;

type Result<T> = std::result::Result<T, Diagnostic>;

/// Read a design file and check it against `library`. DEF and LEF must use
/// the same database units per micron, and every component model, via layer
/// and via rule must be declared. A wire runs only on a routing or
/// masterslice layer, and a via named in a route is either a DEF `VIAS`
/// entry or a library via. The layers of a blockage or `ROUTEHALO` must be
/// declared, an `EEQMASTER` must be a library macro, a component that a
/// blockage or group names must be in `COMPONENTS`, and a `REGION` in
/// `REGIONS`; a group member holding `*` or `%` is a pattern and is not looked
/// up. Names compare case-sensitively, as in the LEF
/// reader. The first mismatch is reported at its DEF token.
pub fn validate(source: &str, library: &Technology) -> Result<Design> {
    let (design, index) = parser::read(source)?;
    check(&design, &index, library)?;
    Ok(design)
}

fn check(design: &Design, index: &SourceIndex, library: &Technology) -> Result<()> {
    if let (Some(scale), Some(span)) = (design.scale, index.units) {
        let lef = library.scale.dbu_per_micron();
        if scale.dbu_per_micron() != lef {
            return Err(span.error(format_args!(
                "DEF UNITS DISTANCE MICRONS {} differs from the LEF database of {lef} units per micron",
                scale.dbu_per_micron()
            )));
        }
    }
    for (component, span) in design.components.iter().zip(&index.component_models) {
        if library.macro_by_name(&component.model).is_none() {
            return Err(span.error(format_args!(
                "component {} uses unknown macro {}",
                component.name, component.model
            )));
        }
    }
    for (via, spans) in design.vias.iter().zip(&index.vias) {
        check_via(via, spans, library)?;
    }
    for (nets, spans, kind) in [
        (&design.nets, &index.nets[0], "net"),
        (&design.special_nets, &index.nets[1], "special net"),
    ] {
        for (net, spans) in nets.iter().zip(spans) {
            check_net(net, spans, design.vias.as_slice(), library, kind)?;
        }
    }
    check_references(design, &index.references, library)?;
    Ok(())
}

fn check_references(design: &Design, references: &[Reference], library: &Technology) -> Result<()> {
    let components: HashSet<&str> = design.components.iter().map(|c| c.name.as_str()).collect();
    let regions: HashSet<&str> = design.regions.iter().map(|r| r.name.as_str()).collect();
    for reference in references {
        let name = reference.name.as_str();
        let (noun, known) = match reference.kind {
            ReferenceKind::Macro => ("macro", library.macro_by_name(name).is_some()),
            ReferenceKind::Layer => ("layer", library_layer(library, name).is_some()),
            ReferenceKind::Component => ("component", components.contains(name)),
            ReferenceKind::Region => ("region", regions.contains(name)),
        };
        if !known {
            return Err(reference.span.error(format_args!(
                "{} uses unknown {noun} {name}",
                reference.owner
            )));
        }
    }
    Ok(())
}

fn check_via(via: &Via, spans: &ViaSpans, library: &Technology) -> Result<()> {
    match &via.definition {
        ViaDefinition::Fixed(shapes) => {
            for (shape, span) in shapes.iter().zip(&spans.layers) {
                if library_layer(library, &shape.layer).is_none() {
                    return Err(span.error(format_args!(
                        "via {} uses unknown layer {}",
                        via.name, shape.layer
                    )));
                }
            }
        }
        ViaDefinition::Generated(rule) => {
            if let Some(span) = spans.rule {
                if !library
                    .via_rules
                    .iter()
                    .any(|candidate| candidate.name == rule.rule)
                {
                    return Err(span.error(format_args!(
                        "via {} uses unknown via rule {}",
                        via.name, rule.rule
                    )));
                }
            }
            for (layer, span) in rule.layers.iter().zip(&spans.layers) {
                if library_layer(library, layer).is_none() {
                    return Err(span.error(format_args!(
                        "via {} generates cuts on unknown layer {layer}",
                        via.name
                    )));
                }
            }
        }
    }
    Ok(())
}

fn check_net(
    net: &Net,
    spans: &NetSpans,
    def_vias: &[Via],
    library: &Technology,
    kind: &str,
) -> Result<()> {
    let segments = || net.routes.iter().flat_map(|route| &route.segments);
    for (segment, span) in segments().zip(&spans.layers) {
        match library_layer(library, &segment.layer) {
            None => {
                return Err(span.error(format_args!(
                    "{kind} {} routes on unknown layer {}",
                    net.name, segment.layer
                )))
            }
            Some(layer) if !routable(layer) => {
                return Err(span.error(format_args!(
                    "{kind} {} routes on {}, which is not a routing layer",
                    net.name, segment.layer
                )))
            }
            Some(_) => {}
        }
    }
    let declared = |name: &str| {
        def_vias.iter().any(|via| via.name == name)
            || library.vias.iter().any(|via| via.name == name)
    };
    for (via, span) in segments()
        .flat_map(|segment| &segment.points)
        .flat_map(|point| &point.vias)
        .zip(&spans.vias)
    {
        if !declared(&via.name) {
            return Err(span.error(format_args!(
                "{kind} {} uses unknown via {}",
                net.name, via.name
            )));
        }
    }
    Ok(())
}

fn library_layer<'a>(library: &'a Technology, name: &str) -> Option<&'a Layer> {
    library.layers.iter().find(|layer| layer.name == name)
}

fn routable(layer: &Layer) -> bool {
    matches!(layer.kind, LayerKind::Routing(_) | LayerKind::Masterslice)
}
