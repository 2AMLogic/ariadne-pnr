use ariadne_pnr::def;
use ariadne_pnr::gds::{self, LayerMap};
use ariadne_pnr::lef;
use ariadne_pnr::route::{flow::Routed, inputs, supply};

/// Stream the emitted DEF and check every routing-layer rectangle against
/// the guide returned for its net, including the cells between track stops.
pub fn check(routed: &Routed, design: &def::Design, library: &lef::Technology) {
    let supply = supply::supply(design, library, 1, supply::PlacedObstructions::Included).unwrap();
    let inputs = inputs::derive(design, library).unwrap();
    let guides = routed.guides.layered(&inputs, &supply).unwrap();
    let map = LayerMap::new(
        library
            .layers
            .iter()
            .enumerate()
            .map(|(i, layer)| (layer.name.clone(), i as i16, 0))
            .collect(),
    )
    .unwrap();
    let emitted = def::parse(&def::write(&routed.design).unwrap()).unwrap();
    let geometry = gds::route_geometry(&emitted, library, &map).unwrap();
    let xs = supply.x_lines();
    let ys = supply.y_lines();
    for (net, guide) in inputs.nets.iter().zip(&guides) {
        for shape in geometry.of_net(&net.name) {
            let layer = &library.layers[shape.layer as usize];
            if !matches!(layer.kind, lef::LayerKind::Routing(_)) {
                continue;
            }
            let layer = layer.name.as_str();
            let [x0, y0, x1, y1] = shape.rect;
            assert!(xs[0] <= x0 && x1 <= xs[xs.len() - 1]);
            assert!(ys[0] <= y0 && y1 <= ys[ys.len() - 1]);
            // Guides follow grid lines. Every GCell whose interior meets
            // this metal must be open on this layer, even between stops.
            for x in xs.windows(2).filter(|x| x[0] < x1 && x0 < x[1]) {
                for y in ys.windows(2).filter(|y| y[0] < y1 && y0 < y[1]) {
                    assert!(
                        guide
                            .iter()
                            .any(|(on, rect)| inputs.layer_name(*on) == layer
                                && rect.contains(x[0], y[0])
                                && rect.contains(x[1], y[1])),
                        "net {}: {shape:?} outside the {layer} guide in {x:?} x {y:?}",
                        net.name
                    );
                }
            }
        }
    }
}
