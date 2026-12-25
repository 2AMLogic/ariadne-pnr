//! The negotiated-congestion global routing kernel on hand-solved and small
//! random grids.

use ariadne_pnr::route::global::{
    route, Direction, Edge, EdgeKind, Grid, Node, RouteError, Routing, Schedule, MAX_CELLS,
    MAX_ITERATIONS, MAX_WORST_EDGES,
};

const HV: [Direction; 2] = [Direction::Horizontal, Direction::Vertical];

fn node(x: usize, y: usize, layer: usize) -> Node {
    Node { x, y, layer }
}

fn wire(x: usize, y: usize, layer: usize) -> Edge {
    Edge {
        from: node(x, y, layer),
        kind: EdgeKind::Wire,
    }
}

/// The far end of an edge, computed independently of the router.
fn upper(layers: &[Direction], edge: Edge) -> Node {
    let Node { x, y, layer } = edge.from;
    match (edge.kind, layers[layer]) {
        (EdgeKind::Via, _) => node(x, y, layer + 1),
        (EdgeKind::Wire, Direction::Horizontal) => node(x + 1, y, layer),
        (EdgeKind::Wire, Direction::Vertical) => node(x, y + 1, layer),
    }
}

/// Check that each route joins its pins over edges of the grid that have
/// capacity, and that the reported use and totals equal the sums over routes.
fn check(
    grid: &Grid,
    layers: &[Direction],
    nets: &[Vec<Node>],
    routing: &Routing,
) -> Result<(), String> {
    if routing.routes.len() != nets.len() {
        return Err("route count".into());
    }
    let mut used: Vec<(Edge, u32)> = Vec::new();
    let (mut wires, mut vias) = (0, 0);
    for (net, (pins, edges)) in nets.iter().zip(&routing.routes).enumerate() {
        let mut reached = vec![pins[0]];
        let mut left = edges.clone();
        while let Some(at) = left.iter().position(|&edge| {
            reached.contains(&edge.from) || reached.contains(&upper(layers, edge))
        }) {
            let edge = left.swap_remove(at);
            if grid.capacity(edge).unwrap_or(0) == 0 {
                return Err(format!("net {net} uses a missing or blocked edge"));
            }
            let ends = [edge.from, upper(layers, edge)];
            let new: Vec<Node> = ends
                .into_iter()
                .filter(|end| !reached.contains(end))
                .collect();
            if new.len() != 1 {
                return Err(format!("net {net} has a cycle"));
            }
            reached.extend(new);
        }
        if !left.is_empty() || pins.iter().any(|pin| !reached.contains(pin)) {
            return Err(format!("net {net} is not connected"));
        }
        for &edge in edges {
            match edge.kind {
                EdgeKind::Wire => wires += 1,
                EdgeKind::Via => vias += 1,
            }
            match used.iter_mut().find(|(other, _)| *other == edge) {
                Some((_, count)) => *count += 1,
                None => used.push((edge, 1)),
            }
        }
    }
    if used.len() != routing.edge_use.len()
        || !routing.edge_use.iter().all(|reported| {
            used.contains(&(reported.edge, reported.usage))
                && grid.capacity(reported.edge) == Some(reported.capacity)
        })
    {
        return Err("edge use".into());
    }
    let over: u64 = routing
        .edge_use
        .iter()
        .map(|edge| u64::from(edge.usage.saturating_sub(edge.capacity)))
        .sum();
    if (over, wires, vias) != (routing.total_overuse, routing.wirelength, routing.vias)
        || routing.converged != (over == 0)
    {
        return Err("totals".into());
    }
    Ok(())
}

fn routed(grid: &Grid, layers: &[Direction], nets: &[Vec<Node>]) -> Routing {
    let routing = route(grid, nets, &Schedule::default()).unwrap();
    check(grid, layers, nets, &routing).unwrap();
    routing
}

fn lengths(routing: &Routing) -> (u64, u64) {
    (routing.wirelength, routing.vias)
}

#[test]
fn straight_two_pin_net() {
    let grid = Grid::new(4, 3, &HV, 1, 1).unwrap();
    let routing = routed(&grid, &HV, &[vec![node(0, 1, 0), node(3, 1, 0)]]);
    assert_eq!(
        routing.routes,
        [[wire(0, 1, 0), wire(1, 1, 0), wire(2, 1, 0)]]
    );
    assert_eq!(lengths(&routing), (3, 0));
    assert!(routing.converged);
    assert_eq!(routing.iterations, 1);
}

#[test]
fn l_shaped_net_needs_one_via_pair() {
    let grid = Grid::new(3, 3, &HV, 1, 1).unwrap();
    let routing = routed(&grid, &HV, &[vec![node(0, 0, 0), node(2, 2, 0)]]);
    assert_eq!(lengths(&routing), (4, 2));
}

#[test]
fn three_pin_net_shares_a_trunk() {
    let grid = Grid::new(4, 3, &HV, 1, 1).unwrap();
    let pins = vec![node(0, 0, 0), node(3, 0, 0), node(3, 2, 0)];
    let routing = routed(&grid, &HV, &[pins]);
    // Two separate paths from the first pin would take 8 wire edges.
    assert_eq!(lengths(&routing), (5, 2));
}

#[test]
fn detours_around_a_zero_capacity_cell() {
    let mut grid = Grid::new(5, 2, &HV, 1, 1).unwrap();
    for edge in [wire(1, 0, 0), wire(2, 0, 0), wire(2, 0, 1)] {
        grid.set_capacity(edge, 0).unwrap();
    }
    let routing = routed(&grid, &HV, &[vec![node(0, 0, 0), node(4, 0, 0)]]);
    assert_eq!(lengths(&routing), (6, 4));
    assert!(routing.converged);
}

#[test]
fn pins_in_one_cell() {
    let grid = Grid::new(2, 2, &HV, 3, 1).unwrap();
    let nets = [
        vec![node(1, 1, 0), node(1, 1, 0)],
        vec![node(0, 0, 0)],
        vec![node(0, 1, 0), node(0, 1, 1)],
    ];
    let routing = routed(&grid, &HV, &nets);
    assert!(routing.routes[0].is_empty() && routing.routes[1].is_empty());
    assert_eq!(lengths(&routing), (0, 1));
}

/// Nets A, B and C, where C has one path, through edge E. B's short path also
/// uses E and its long one uses edge F. A's short path uses F and it has a
/// longer one that B cannot take without sharing A's short path. So A must
/// move for B to leave E, although A shares nothing while B stays on E: only
/// the history of E makes B move.
fn second_order_congestion() -> (Grid, Vec<Vec<Node>>) {
    let mut grid = Grid::new(4, 4, &HV, 1, 0).unwrap();
    let horizontal = [
        (0, 3),
        (1, 3), // E
        (2, 3),
        (0, 2),
        (1, 2), // F
        (2, 2),
        (0, 1),
        (2, 1),
        (0, 0),
        (1, 0),
        (2, 0),
    ];
    let vertical = [(0, 2), (3, 2), (1, 1), (2, 1), (0, 0), (3, 0)];
    for (x, y) in horizontal {
        grid.set_capacity(wire(x, y, 0), 1).unwrap();
    }
    for (x, y) in vertical {
        grid.set_capacity(wire(x, y, 1), 1).unwrap();
    }
    let nets = vec![
        vec![node(1, 1, 0), node(2, 1, 0)],
        vec![node(0, 3, 0), node(3, 3, 0)],
        vec![node(1, 3, 0), node(2, 3, 0)],
    ];
    (grid, nets)
}

#[test]
fn negotiation_resolves_overuse_and_needs_history() {
    let (grid, nets) = second_order_congestion();
    // Each net alone is legal, and two of them then want edge E.
    let on_e = nets
        .iter()
        .filter(|net| {
            routed(&grid, &HV, std::slice::from_ref(net)).routes[0].contains(&wire(1, 3, 0))
        })
        .count();
    assert_eq!(on_e, 2);

    let routing = routed(&grid, &HV, &nets);
    assert!(routing.converged);
    assert_eq!((routing.total_overuse, routing.overused_edges), (0, 0));
    assert!(routing.iterations > 1);

    let without_history = Schedule {
        history_increment: 0,
        ..Schedule::default()
    };
    let stuck = route(&grid, &nets, &without_history).unwrap();
    check(&grid, &HV, &nets, &stuck).unwrap();
    assert!(!stuck.converged);
    assert_eq!(stuck.iterations, without_history.max_iterations);
    assert_eq!(stuck.worst_edges.len(), 1);
    assert_eq!(stuck.worst_edges[0].edge, wire(1, 3, 0));
}

#[test]
fn an_overfull_cut_does_not_converge() {
    // Three nets cross between x = 1 and x = 2, where one edge of capacity 1
    // is left: the excess is at least 2.
    let mut grid = Grid::new(4, 3, &HV, 1, 3).unwrap();
    grid.set_capacity(wire(1, 0, 0), 0).unwrap();
    grid.set_capacity(wire(1, 1, 0), 1).unwrap();
    grid.set_capacity(wire(1, 2, 0), 0).unwrap();
    let nets: Vec<Vec<Node>> = (0..3).map(|y| vec![node(0, y, 0), node(3, y, 0)]).collect();
    let routing = routed(&grid, &HV, &nets);
    assert!(!routing.converged);
    assert_eq!(routing.iterations, Schedule::default().max_iterations);
    assert!(routing.total_overuse >= 2);
}

#[test]
fn worst_edges_are_bounded_and_ordered() {
    let layers = [Direction::Horizontal];
    let length = MAX_WORST_EDGES + 5;
    let mut grid = Grid::new(length + 1, 1, &layers, 1, 1).unwrap();
    grid.set_capacity(wire(length - 1, 0, 0), 2).unwrap();
    let net = vec![node(0, 0, 0), node(length, 0, 0)];
    let routing = routed(&grid, &layers, &vec![net; 3]);
    assert_eq!(routing.overused_edges, length);
    assert_eq!(routing.worst_edges.len(), MAX_WORST_EDGES);
    // The one edge with less overuse sorts last and is truncated.
    for (x, edge) in routing.worst_edges.iter().enumerate() {
        assert_eq!((edge.edge, edge.overuse()), (wire(x, 0, 0), 2));
    }
}

/// A linear congruential generator, so that the random cases are fixed.
struct Random(u64);

impl Random {
    fn below(&mut self, bound: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.0 >> 33) as usize % bound
    }

    fn node(&mut self, width: usize, height: usize, layers: usize) -> Node {
        node(self.below(width), self.below(height), self.below(layers))
    }
}

#[test]
fn random_grids_give_connected_routes_and_consistent_use() {
    let layers = [
        Direction::Horizontal,
        Direction::Vertical,
        Direction::Horizontal,
    ];
    let mut random = Random(177);
    let (mut converged, mut unconverged, mut unreachable) = (0, 0, 0);
    for _ in 0..200 {
        let (width, height) = (2 + random.below(5), 2 + random.below(5));
        let mut grid = Grid::new(width, height, &layers, 2, 1).unwrap();
        for layer in 0..layers.len() {
            for y in 0..height {
                for x in 0..width {
                    let edge = wire(x, y, layer);
                    if grid.capacity(edge).is_some() {
                        let capacity = [0, 1, 1, 2, 3][random.below(5)];
                        grid.set_capacity(edge, capacity).unwrap();
                    }
                }
            }
        }
        let nets: Vec<Vec<Node>> = (0..1 + random.below(8))
            .map(|_| {
                (0..1 + random.below(4))
                    .map(|_| random.node(width, height, layers.len()))
                    .collect()
            })
            .collect();
        match route(&grid, &nets, &Schedule::default()) {
            Ok(routing) => {
                check(&grid, &layers, &nets, &routing).unwrap();
                assert_eq!(
                    route(&grid, &nets, &Schedule::default()),
                    Ok(routing.clone())
                );
                if routing.converged {
                    converged += 1;
                } else {
                    unconverged += 1;
                }
            }
            Err(RouteError::UnreachablePin { .. }) => unreachable += 1,
            Err(error) => panic!("{error}"),
        }
    }
    assert!(converged > 0 && unconverged > 0 && unreachable > 0);
}

/// The cheapest path cost by relaxing every edge until nothing changes.
fn exhaustive(layers: &[Direction], width: usize, height: usize, via: u64, pins: &[Node]) -> u64 {
    let mut edges = Vec::new();
    for (layer, &direction) in layers.iter().enumerate() {
        for y in 0..height {
            for x in 0..width {
                let from = node(x, y, layer);
                let wired = match direction {
                    Direction::Horizontal => x + 1 < width,
                    Direction::Vertical => y + 1 < height,
                };
                if wired {
                    edges.push((from, upper(layers, wire(x, y, layer)), 1));
                }
                if layer + 1 < layers.len() {
                    edges.push((from, node(x, y, layer + 1), via));
                }
            }
        }
    }
    let mut best = std::collections::HashMap::from([(pins[0], 0u64)]);
    loop {
        let mut changed = false;
        for &(a, b, cost) in &edges {
            for (from, to) in [(a, b), (b, a)] {
                if let Some(&start) = best.get(&from) {
                    if best.get(&to).is_none_or(|&old| start + cost < old) {
                        best.insert(to, start + cost);
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            return best[&pins[1]];
        }
    }
}

#[test]
fn two_pin_cost_matches_an_exhaustive_search() {
    let mut random = Random(54);
    for _ in 0..200 {
        let (width, height) = (2 + random.below(5), 2 + random.below(5));
        let via = 1 + random.below(4) as u32;
        let grid = Grid::new(width, height, &HV, via, 1).unwrap();
        let pins = vec![random.node(width, height, 2), random.node(width, height, 2)];
        let routing = routed(&grid, &HV, std::slice::from_ref(&pins));
        assert_eq!(
            routing.wirelength + u64::from(via) * routing.vias,
            exhaustive(&HV, width, height, via.into(), &pins),
            "{pins:?}, via cost {via}"
        );
    }
}

#[test]
fn the_checker_rejects_a_removed_segment() {
    let grid = Grid::new(4, 3, &HV, 1, 1).unwrap();
    let nets = [vec![node(0, 0, 0), node(3, 2, 0)]];
    let routing = routed(&grid, &HV, &nets);
    for segment in 0..routing.routes[0].len() {
        let mut broken = routing.clone();
        broken.routes[0].remove(segment);
        let error = check(&grid, &HV, &nets, &broken).unwrap_err();
        assert_eq!(error, "net 0 is not connected");
    }
}

#[test]
fn bad_inputs_are_typed_errors() {
    let new = |width, height, via| Grid::new(width, height, &HV, via, 1).map(|_| ());
    assert_eq!(new(0, 1, 1), Err(RouteError::EmptyGrid));
    assert_eq!(new(MAX_CELLS, 1, 1), Err(RouteError::GridTooLarge));
    assert_eq!(new(usize::MAX, 2, 1), Err(RouteError::GridTooLarge));
    assert_eq!(
        new(2, 2, 0),
        Err(RouteError::ParameterOutOfRange("via_cost"))
    );

    let mut grid = Grid::new(3, 1, &HV, 1, 1).unwrap();
    assert_eq!(
        grid.set_capacity(wire(2, 0, 0), 1),
        Err(RouteError::NoSuchEdge(wire(2, 0, 0)))
    );
    let run = |grid: &Grid, nets: &[Vec<Node>]| route(grid, nets, &Schedule::default());
    assert_eq!(run(&grid, &[vec![]]), Err(RouteError::EmptyNet { net: 0 }));
    assert_eq!(
        run(&grid, &[vec![node(0, 0, 0), node(0, 1, 0)]]),
        Err(RouteError::PinOutsideGrid { net: 0, pin: 1 })
    );
    let too_long = Schedule {
        max_iterations: MAX_ITERATIONS + 1,
        ..Schedule::default()
    };
    assert_eq!(
        route(&grid, &[], &too_long),
        Err(RouteError::ParameterOutOfRange("max_iterations"))
    );
    grid.set_capacity(wire(1, 0, 0), 0).unwrap();
    let pins = vec![node(0, 0, 0), node(1, 0, 0), node(2, 0, 0)];
    assert_eq!(
        run(&grid, &[pins]),
        Err(RouteError::UnreachablePin { net: 0, pin: 2 })
    );
}
