//! The track-assigned detailed routing kernel on hand-solved and small
//! random graphs.

use std::collections::HashMap;

use ariadne_pnr::route::detailed::{
    route, Candidate, DetailedError, Direction, Finding, Graph, Layer, Move, Net, Node, Options,
    Rect, Routing, Via, MAX_CANDIDATES, MAX_COORDINATE, MAX_EXPANSIONS, MAX_FACTOR, MAX_FINDINGS,
    MAX_GROWTH, MAX_GUIDE_CHECKS, MAX_ITERATIONS, MAX_LAYERS, MAX_NETS, MAX_TERMINALS, MAX_VIAS,
};

fn node(layer: usize, x: i64, y: i64) -> Node {
    Node { layer, x, y }
}

/// A wire of the horizontal layer 0.
fn wire(x0: i64, y: i64, x1: i64) -> Move {
    Move::Wire {
        from: node(0, x0, y),
        to: node(0, x1, y),
    }
}

/// A wire of the vertical layer 1.
fn vwire(x: i64, y0: i64, y1: i64) -> Move {
    Move::Wire {
        from: node(1, x, y0),
        to: node(1, x, y1),
    }
}

/// A wire of the horizontal layer 2.
fn top_wire(x0: i64, y: i64, x1: i64) -> Move {
    Move::Wire {
        from: node(2, x0, y),
        to: node(2, x1, y),
    }
}

/// A via of definition 0.
fn via(x: i64, y: i64) -> Move {
    Move::Via { via: 0, x, y }
}

fn horizontal(tracks: &[i64], stops: &[i64], wire_cost: u32) -> Layer {
    Layer {
        direction: Direction::Horizontal,
        tracks: tracks.to_vec(),
        stops: stops.to_vec(),
        wire_cost,
    }
}

fn vertical(tracks: &[i64], stops: &[i64], wire_cost: u32) -> Layer {
    Layer {
        direction: Direction::Vertical,
        tracks: tracks.to_vec(),
        stops: stops.to_vec(),
        wire_cost,
    }
}

fn via_def(name: &str, bottom: usize, top: usize, cost: u32) -> Via {
    Via {
        name: name.to_string(),
        bottom,
        top,
        cost,
    }
}

fn at(x: i64, y: i64) -> Vec<Candidate> {
    vec![Candidate {
        node: node(0, x, y),
        cost: 0,
    }]
}

fn net(terminals: &[(i64, i64)]) -> Net {
    Net::new(terminals.iter().map(|&(x, y)| at(x, y)).collect())
}

/// The graph as it was specified, kept apart from the router's [`Graph`] so
/// that the checker derives every move and node itself.
#[derive(Clone, Debug)]
struct Spec {
    layers: Vec<Layer>,
    vias: Vec<Via>,
    blocked: Vec<Move>,
    conflicts: Vec<[Move; 2]>,
}

impl Spec {
    fn build(&self) -> Graph {
        Graph::new(&self.layers, &self.vias, &self.blocked, &self.conflicts).unwrap()
    }

    fn run(&self, nets: &[Net], options: &Options) -> Routing {
        route(&self.build(), nets, options).unwrap()
    }
}

/// A horizontal layer 0 with tracks 0 to 2 and stops 0 to 3 over a vertical
/// layer 1 with tracks 0 to 3 and stops 0 to 2, joined by `V1`.
fn two_layer(via_cost: u32) -> Spec {
    Spec {
        layers: vec![
            horizontal(&[0, 1, 2], &[0, 1, 2, 3], 1),
            vertical(&[0, 1, 2, 3], &[0, 1, 2], 1),
        ],
        vias: vec![via_def("V1", 0, 1, via_cost)],
        blocked: vec![],
        conflicts: vec![],
    }
}

fn has_node(spec: &Spec, n: Node) -> bool {
    let Some(layer) = spec.layers.get(n.layer) else {
        return false;
    };
    match layer.direction {
        Direction::Horizontal => layer.tracks.contains(&n.y) && layer.stops.contains(&n.x),
        Direction::Vertical => layer.tracks.contains(&n.x) && layer.stops.contains(&n.y),
    }
}

/// The nodes a move occupies, or `None` if the graph has no such move.
fn nodes_of(spec: &Spec, m: &Move) -> Option<Vec<Node>> {
    match *m {
        Move::Access(_) => None,
        Move::Wire { from, to } => {
            let layer = spec.layers.get(from.layer)?;
            if from.layer != to.layer || !has_node(spec, from) || !has_node(spec, to) {
                return None;
            }
            let along = |n: Node| match layer.direction {
                Direction::Horizontal => (n.y, n.x),
                Direction::Vertical => (n.x, n.y),
            };
            let ((t0, s0), (t1, s1)) = (along(from), along(to));
            let stop = |s| layer.stops.iter().position(|&x| x == s);
            let consecutive = stop(s0)?.abs_diff(stop(s1)?) == 1;
            (t0 == t1 && consecutive).then(|| vec![from, to])
        }
        Move::Via { via, x, y } => {
            let def = spec.vias.get(via)?;
            let stack: Vec<Node> = (def.bottom..=def.top)
                .map(|layer| node(layer, x, y))
                .collect();
            stack.iter().all(|&n| has_node(spec, n)).then_some(stack)
        }
    }
}

/// The nodes through which a move conducts: both ends of a wire, the
/// bottom and top of a via stack. The layers between a stack's ends are
/// occupied, not reached.
fn ends_of(spec: &Spec, m: &Move) -> Vec<Node> {
    match *m {
        Move::Access(_) => unreachable!("abstract fixture"),
        Move::Wire { from, to } => vec![from, to],
        Move::Via { via, x, y } => {
            let def = &spec.vias[via];
            vec![node(def.bottom, x, y), node(def.top, x, y)]
        }
    }
}

fn find(parent: &[usize], mut at: usize) -> usize {
    while parent[at] != at {
        at = parent[at];
    }
    at
}

/// Add `end` to the union-find sets, joined to `first` when given, and
/// return its index.
fn join(nodes: &mut Vec<Node>, parent: &mut Vec<usize>, end: Node, first: Option<usize>) -> usize {
    let index = match nodes.iter().position(|n| *n == end) {
        Some(index) => index,
        None => {
            parent.push(nodes.len());
            nodes.push(end);
            nodes.len() - 1
        }
    };
    if let Some(first) = first {
        let (mine, theirs) = (find(parent, index), find(parent, first));
        parent[mine] = theirs;
    }
    index
}

/// Check, from the specification alone, that each route joins its net's
/// terminals with moves of the graph that no net shares a node with and no
/// conflicting pair crosses. A terminal is one electrical node, so its
/// candidates are joined. Nothing of the router's bookkeeping is read.
fn check(spec: &Spec, nets: &[Net], routes: &[Vec<Move>]) -> Result<(), String> {
    if routes.len() != nets.len() {
        return Err("route count".into());
    }
    let mut owner: HashMap<Node, usize> = HashMap::new();
    for (net, (net_spec, moves)) in nets.iter().zip(routes).enumerate() {
        let terminals = &net_spec.terminals;
        if terminals.is_empty() {
            return Err(format!("net {net} has no terminal"));
        }
        let mut nodes: Vec<Node> = Vec::new();
        let mut parent: Vec<usize> = Vec::new();
        for candidates in terminals {
            let mut first = None;
            for candidate in candidates {
                let index = join(&mut nodes, &mut parent, candidate.node, first);
                first = Some(first.unwrap_or(index));
            }
        }
        let candidates = nodes.len();
        for m in moves {
            let occupied =
                nodes_of(spec, m).ok_or(format!("net {net} uses a move not in the graph"))?;
            if spec.blocked.contains(m) {
                return Err(format!("net {net} uses a blocked move"));
            }
            if moves.iter().filter(|other| *other == m).count() > 1 {
                return Err(format!("net {net} uses a move twice"));
            }
            for end in occupied {
                if let Some(&other) = owner.get(&end) {
                    if other != net {
                        return Err(format!("nets {other} and {net} share node {end:?}"));
                    }
                }
                owner.insert(end, net);
            }
            let mut first = None;
            for end in ends_of(spec, m) {
                let index = join(&mut nodes, &mut parent, end, first);
                first = Some(first.unwrap_or(index));
            }
        }
        // Every terminal, and every move, must be in one set.
        let root = find(&parent, 0);
        let index = |n: Node| {
            nodes
                .iter()
                .position(|m| *m == n)
                .expect("a candidate is a node")
        };
        for (terminal, candidates) in terminals.iter().enumerate() {
            if candidates
                .iter()
                .any(|c| find(&parent, index(c.node)) != root)
            {
                return Err(format!("terminal {terminal} of net {net} is not connected"));
            }
        }
        if (candidates..nodes.len()).any(|i| find(&parent, i) != root) {
            return Err(format!("net {net} has a dangling branch"));
        }
    }
    for pair in &spec.conflicts {
        let users: Vec<Option<usize>> = pair
            .iter()
            .map(|m| routes.iter().position(|moves| moves.contains(m)))
            .collect();
        if let [Some(a), Some(b)] = users.as_slice() {
            if a != b {
                return Err(format!("nets {a} and {b} use conflicting moves"));
            }
        }
    }
    Ok(())
}

/// Every node of the graph.
fn every_node(spec: &Spec) -> Vec<Node> {
    spec.layers
        .iter()
        .enumerate()
        .flat_map(|(layer, spec)| {
            spec.tracks.iter().flat_map(move |&t| {
                spec.stops.iter().map(move |&s| match spec.direction {
                    Direction::Horizontal => node(layer, s, t),
                    Direction::Vertical => node(layer, t, s),
                })
            })
        })
        .collect()
}

/// The cheapest cost of joining the two terminals, by relaxing every move
/// until nothing changes. A via is one edge of cost `cost` from the bottom
/// of its stack to its top.
fn min_cost(spec: &Spec, terminals: &[Vec<Candidate>]) -> Option<u128> {
    let nodes = every_node(spec);
    let index: HashMap<Node, usize> = nodes.iter().enumerate().map(|(i, &n)| (n, i)).collect();
    let mut edges = Vec::new();
    for &n in &nodes {
        let layer = &spec.layers[n.layer];
        let next = match layer.direction {
            Direction::Horizontal => layer
                .stops
                .iter()
                .position(|&s| s == n.x)
                .filter(|&p| p + 1 < layer.stops.len())
                .map(|p| {
                    (
                        node(n.layer, layer.stops[p + 1], n.y),
                        layer.stops[p + 1] - n.x,
                    )
                }),
            Direction::Vertical => layer
                .stops
                .iter()
                .position(|&s| s == n.y)
                .filter(|&p| p + 1 < layer.stops.len())
                .map(|p| {
                    (
                        node(n.layer, n.x, layer.stops[p + 1]),
                        layer.stops[p + 1] - n.y,
                    )
                }),
        };
        if let Some((to, length)) = next {
            let m = Move::Wire { from: n, to };
            if !spec.blocked.contains(&m) {
                let cost = length as u128 * u128::from(layer.wire_cost);
                edges.push((index[&n], index[&to], cost));
            }
        }
        for (v, def) in spec.vias.iter().enumerate() {
            if n.layer != def.bottom {
                continue;
            }
            let stack: Vec<Node> = (def.bottom..=def.top).map(|l| node(l, n.x, n.y)).collect();
            let m = Move::Via {
                via: v,
                x: n.x,
                y: n.y,
            };
            if !spec.blocked.contains(&m) && stack.iter().all(|s| index.contains_key(s)) {
                let top = stack.len() - 1;
                edges.push((index[&stack[0]], index[&stack[top]], u128::from(def.cost)));
            }
        }
    }
    let mut best: HashMap<usize, u128> = HashMap::new();
    for candidate in &terminals[0] {
        best.entry(index[&candidate.node])
            .or_insert(u128::from(candidate.cost));
    }
    loop {
        let mut changed = false;
        for &(a, b, cost) in &edges {
            for (from, to) in [(a, b), (b, a)] {
                if let Some(&start) = best.get(&from) {
                    let through = start + cost;
                    if best.get(&to).is_none_or(|&old| through < old) {
                        best.insert(to, through);
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            return terminals[1]
                .iter()
                .filter_map(|c| best.get(&index[&c.node]).map(|&d| d + u128::from(c.cost)))
                .min();
        }
    }
}

/// The cost of a two-pin route whose first terminal has one candidate: its
/// moves, the access cost of that candidate and the cheapest access of the
/// second terminal on the route.
fn route_cost(spec: &Spec, terminals: &[Vec<Candidate>], moves: &[Move]) -> u128 {
    let mut on_route = vec![terminals[0][0].node];
    on_route.extend(moves.iter().flat_map(|m| ends_of(spec, m)));
    let mut cost = u128::from(terminals[0][0].cost);
    for m in moves {
        cost += match *m {
            Move::Access(_) => unreachable!("abstract fixture"),
            Move::Wire { from, to } => {
                let layer = &spec.layers[from.layer];
                let length = match layer.direction {
                    Direction::Horizontal => to.x - from.x,
                    Direction::Vertical => to.y - from.y,
                };
                length as u128 * u128::from(layer.wire_cost)
            }
            Move::Via { via, .. } => u128::from(spec.vias[via].cost),
        };
    }
    cost + terminals[1]
        .iter()
        .filter(|c| on_route.contains(&c.node))
        .map(|c| u128::from(c.cost))
        .min()
        .unwrap()
}

#[test]
fn three_pin_net_shares_a_trunk() {
    let spec = two_layer(1);
    let nets = [net(&[(0, 0), (3, 0), (3, 2)])];
    let routing = spec.run(&nets, &Options::default());
    check(&spec, &nets, &routing.routes).unwrap();
    assert!(routing.success && routing.findings.is_empty());
    // The second branch leaves the first at the third stop: 5 wires and
    // 2 vias, where two separate paths from the first pin would take 8
    // wires and 4 vias.
    assert_eq!(
        routing.routes,
        [[
            wire(0, 0, 1),
            wire(1, 0, 2),
            wire(2, 0, 3),
            vwire(3, 0, 1),
            vwire(3, 1, 2),
            via(3, 0),
            via(3, 2),
        ]]
    );
    assert_eq!((routing.wirelength, routing.vias), (5, 2));
    assert_eq!(routing.iterations, 1);
}

#[test]
fn a_branch_may_leave_from_any_candidate_of_a_joined_terminal() {
    // The first terminal is a long pin: one branch attaches at its left
    // candidate, another at its right one, and no move joins the two.
    let spec = two_layer(1);
    let at_node = |n: Node| vec![Candidate { node: n, cost: 0 }];
    let nets = [Net::new(vec![
        vec![
            Candidate {
                node: node(0, 0, 0),
                cost: 0,
            },
            Candidate {
                node: node(0, 3, 2),
                cost: 2,
            },
        ],
        at_node(node(0, 1, 0)),
        at_node(node(0, 2, 2)),
    ])];
    let routing = spec.run(&nets, &Options::default());
    check(&spec, &nets, &routing.routes).unwrap();
    assert!(routing.success && routing.findings.is_empty());
    assert_eq!(routing.routes[0], [wire(0, 0, 1), wire(2, 2, 3)]);
    assert_eq!((routing.wirelength, routing.vias), (2, 0));
}

#[test]
fn a_failed_terminal_is_tried_again_after_another_joins() {
    // The right end of track 1 is an island, reachable only through the
    // second candidate of terminal 2. Terminal 1 is on the island.
    let spec = Spec {
        layers: vec![
            horizontal(&[0, 1], &[0, 1, 2, 3], 1),
            vertical(&[0], &[0, 1], 1),
        ],
        vias: vec![via_def("V1", 0, 1, 1)],
        blocked: vec![wire(1, 1, 2)],
        conflicts: vec![],
    };
    let at_node = |n: Node, cost: u32| vec![Candidate { node: n, cost }];
    let nets = [Net::new(vec![
        at_node(node(0, 1, 0), 0),
        at_node(node(0, 3, 1), 0),
        vec![
            Candidate {
                node: node(0, 0, 0),
                cost: 0,
            },
            Candidate {
                node: node(0, 2, 1),
                cost: 5,
            },
        ],
    ])];
    let routing = spec.run(&nets, &Options::default());
    check(&spec, &nets, &routing.routes).unwrap();
    assert!(routing.success && routing.findings.is_empty());
    // Terminal 1 costs 1 from the island candidate and 5 is paid once.
    assert_eq!(routing.routes[0], [wire(0, 0, 1), wire(2, 1, 3)]);
    assert_eq!(routing.iterations, 1);
}

#[test]
fn two_pin_net_takes_a_named_via_at_the_least_cost() {
    let spec = two_layer(2);
    let nets = [net(&[(0, 0), (2, 1)])];
    let routing = spec.run(&nets, &Options::default());
    check(&spec, &nets, &routing.routes).unwrap();
    assert!(routing.success);
    assert_eq!(
        routing.routes,
        [[
            wire(0, 0, 1),
            wire(1, 0, 2),
            vwire(2, 0, 1),
            via(2, 0),
            via(2, 1),
        ]]
    );
    let used: Vec<&str> = routing.routes[0]
        .iter()
        .filter_map(|m| match m {
            Move::Via { via, .. } => Some(spec.vias[*via].name.as_str()),
            Move::Wire { .. } | Move::Access(_) => None,
        })
        .collect();
    assert_eq!(used, ["V1", "V1"]);
    assert_eq!(route_cost(&spec, &nets[0].terminals, &routing.routes[0]), 7);
    assert_eq!(min_cost(&spec, &nets[0].terminals), Some(7));
}

#[test]
fn access_candidates_pick_the_cheapest() {
    let spec = two_layer(1);
    let far = Candidate {
        node: node(1, 0, 0),
        cost: 5,
    };
    let near = Candidate {
        node: node(0, 1, 0),
        cost: 3,
    };
    let nets = [Net::new(vec![at(0, 0), vec![far, near]])];
    // One wire and the near access cost 4; a via and the far access cost 6.
    let routing = spec.run(&nets, &Options::default());
    assert_eq!(routing.routes, [[wire(0, 0, 1)]]);
    let nets = [Net::new(vec![
        at(0, 0),
        vec![Candidate { cost: 7, ..far }, Candidate { cost: 9, ..near }],
    ])];
    let routing = spec.run(&nets, &Options::default());
    assert_eq!(routing.routes, [[via(0, 0)]]);
    assert_eq!(min_cost(&spec, &nets[0].terminals), Some(8));
}

#[test]
fn single_and_coincident_terminals_need_no_move() {
    let spec = two_layer(1);
    let same = Net::new(vec![at(1, 1), at(1, 1)]);
    let split = Net::new(vec![
        at(2, 1),
        vec![Candidate {
            node: node(1, 2, 1),
            cost: 0,
        }],
    ]);
    let nets = [
        Net::new(vec![at(0, 0)]),
        same,
        split,
        net(&[(0, 2), (1, 2)]),
    ];
    let routing = spec.run(&nets, &Options::default());
    check(&spec, &nets, &routing.routes).unwrap();
    assert!(routing.success);
    assert_eq!(routing.routes[0], []);
    assert_eq!(routing.routes[1], []);
    assert_eq!(routing.routes[2], [via(2, 1)]);
    assert_eq!(routing.routes[3], [wire(0, 2, 1)]);
    // One settled node for the coincident terminals, two for each via or wire.
    assert_eq!(routing.expansions, 5);
}

/// Nets A and B, where B has one path, through the wire that A's short path
/// takes. A's guide lets it leave its track for the one above, at 5 wires and
/// 4 vias against 3 wires. A routes first and keeps its short path in the
/// first iteration; only the penalties of the second make it move.
fn contested_move() -> (Spec, [Net; 2]) {
    let spec = Spec {
        layers: vec![
            horizontal(&[0, 1], &[0, 1, 2, 3], 1),
            vertical(&[0, 1, 2, 3], &[0, 1], 1),
        ],
        vias: vec![via_def("V1", 0, 1, 1)],
        blocked: vec![],
        conflicts: vec![],
    };
    let mut a = net(&[(0, 0), (3, 0)]);
    a.guide = vec![Rect {
        x0: 0,
        y0: 0,
        x1: 3,
        y1: 1,
    }];
    let b = Net::new(vec![
        vec![Candidate {
            node: node(1, 1, 0),
            cost: 0,
        }],
        vec![Candidate {
            node: node(1, 2, 0),
            cost: 0,
        }],
    ]);
    (spec, [a, b])
}

#[test]
fn negotiation_moves_a_net_off_a_contested_move() {
    let (spec, nets) = contested_move();
    let routing = spec.run(&nets, &Options::default());
    check(&spec, &nets, &routing.routes).unwrap();
    assert!(routing.success && routing.findings.is_empty());
    assert_eq!(routing.iterations, 2);
    // A left the wire to B: 5 wires and 4 vias for A, 1 wire and 2 for B.
    assert_eq!(
        routing.routes[0],
        [
            wire(0, 1, 1),
            wire(1, 1, 2),
            wire(2, 1, 3),
            vwire(0, 0, 1),
            vwire(3, 0, 1),
            via(0, 0),
            via(0, 1),
            via(3, 0),
            via(3, 1),
        ]
    );
    assert_eq!(routing.routes[1], [wire(1, 0, 2), via(1, 0), via(2, 0)]);
    assert_eq!((routing.wirelength, routing.vias), (6, 6));
}

#[test]
fn without_penalties_the_contested_move_is_never_left() {
    let (spec, nets) = contested_move();
    let options = Options {
        present_factor: 0,
        history_increment: 0,
        node_history_increment: 0,
        max_iterations: 7,
        ..Options::default()
    };
    let routing = spec.run(&nets, &options);
    assert!(!routing.success);
    assert_eq!(routing.iterations, 7);
    assert!(routing.findings.contains(&Finding::Contested {
        nets: [0, 1],
        m: wire(1, 0, 2),
    }));
    assert!(routing.findings.iter().all(|finding| match finding {
        Finding::Inaccessible { net, .. }
        | Finding::SearchExhausted { net, .. }
        | Finding::SameNetSpacingUnverified { net, .. } => *net < 2,
        Finding::Contested { nets, .. }
        | Finding::SharedNode { nets, .. }
        | Finding::Conflict { nets, .. } => *nets == [0, 1],
    }));
}

/// Nets A and B on the neighbouring tracks 0 and 1. Their shortest wires
/// are disjoint but the middle pair is too close: it conflicts. B has one
/// path. A's guide lets it leave its track for the track below, at 5 wires
/// and 4 vias against 3 wires.
fn spacing_conflict() -> (Spec, [Net; 2]) {
    let spec = Spec {
        layers: vec![
            horizontal(&[-1, 0, 1], &[0, 1, 2, 3], 1),
            vertical(&[0, 1, 2, 3], &[-1, 0, 1], 1),
        ],
        vias: vec![via_def("V1", 0, 1, 1)],
        blocked: vec![],
        conflicts: vec![[wire(1, 0, 2), wire(1, 1, 2)]],
    };
    let mut a = net(&[(0, 0), (3, 0)]);
    a.guide = vec![Rect {
        x0: 0,
        y0: -1,
        x1: 3,
        y1: 0,
    }];
    (spec, [a, net(&[(0, 1), (3, 1)])])
}

#[test]
fn a_spacing_conflict_is_avoided() {
    let (spec, nets) = spacing_conflict();
    let routing = spec.run(&nets, &Options::default());
    check(&spec, &nets, &routing.routes).unwrap();
    assert!(routing.success && routing.findings.is_empty());
    assert_eq!(routing.iterations, 2);
    // The straight path costs A 3 at first. With B's wire in conflict and
    // history on the nodes of both wires it then costs far more than the 9
    // of every way around, and among equal costs the search settles the
    // lowest node index first.
    assert_eq!(
        routing.routes[0],
        [
            wire(0, -1, 1),
            wire(1, -1, 2),
            wire(2, -1, 3),
            vwire(0, -1, 0),
            vwire(3, -1, 0),
            via(0, -1),
            via(0, 0),
            via(3, -1),
            via(3, 0),
        ]
    );
    assert_eq!(
        routing.routes[1],
        [wire(0, 1, 1), wire(1, 1, 2), wire(2, 1, 3)]
    );
    assert_eq!((routing.wirelength, routing.vias), (8, 4));
}

/// Nets A and B as in [`spacing_conflict`], on a graph where the only vias
/// are at `x` 0 and the bounding boxes hold each net on its track: neither
/// can leave the conflicting wire.
fn conflict_without_an_alternative() -> (Spec, [Net; 2]) {
    let spec = Spec {
        layers: vec![
            horizontal(&[0, 1, 2], &[0, 1, 2, 3], 1),
            vertical(&[0], &[0, 1], 1),
        ],
        vias: vec![via_def("V1", 0, 1, 1)],
        blocked: vec![],
        conflicts: vec![[wire(1, 0, 2), wire(1, 1, 2)]],
    };
    (spec, [net(&[(0, 0), (3, 0)]), net(&[(0, 1), (3, 1)])])
}

#[test]
fn a_conflict_without_an_alternative_is_reported() {
    let (spec, nets) = conflict_without_an_alternative();
    let routing = spec.run(&nets, &Options::default());
    assert!(!routing.success);
    assert_eq!(routing.iterations, Options::default().max_iterations);
    assert_eq!(
        routing.findings,
        [Finding::Conflict {
            nets: [0, 1],
            moves: [wire(1, 0, 2), wire(1, 1, 2)],
        }]
    );
}

/// A net along the first track of a three-track layer, with the first two
/// tracks blocked: it can pass only on the third, two units off its
/// bounding box.
fn detour() -> (Spec, [Net; 1]) {
    let mut spec = Spec {
        layers: vec![
            horizontal(&[0, 1, 2], &[0, 1, 2, 3, 4], 1),
            vertical(&[0, 1, 2, 3, 4], &[0, 1, 2], 1),
        ],
        vias: vec![via_def("V1", 0, 1, 1)],
        blocked: vec![],
        conflicts: vec![],
    };
    for x in 0..4 {
        for y in [0, 1] {
            spec.blocked.push(wire(x, y, x + 1));
        }
    }
    (spec, [net(&[(0, 0), (4, 0)])])
}

#[test]
fn guide_expansion_lets_a_net_leave_its_corridor() {
    let (spec, nets) = detour();
    let inside = spec.run(&nets, &Options::default());
    assert_eq!(
        inside.findings,
        [Finding::Inaccessible {
            net: 0,
            terminal: 1
        }]
    );
    assert!(!inside.success && inside.routes[0].is_empty());

    let short = Options {
        expansion: 1,
        ..Options::default()
    };
    let short = spec.run(&nets, &short);
    assert_eq!(short.findings, inside.findings);
    assert!(!short.success);

    let enough = Options {
        expansion: 2,
        ..Options::default()
    };
    let enough = spec.run(&nets, &enough);
    check(&spec, &nets, &enough.routes).unwrap();
    assert!(enough.success && enough.findings.is_empty());
    assert_eq!((enough.wirelength, enough.vias), (8, 4));
    assert_eq!(enough.routes[0].len(), 12);
    // The searches of the failed runs settle every node of their guide.
    assert!(inside.expansions < short.expansions && short.expansions < enough.expansions);
}

#[test]
fn an_explicit_guide_holds_the_net() {
    let (spec, nets) = detour();
    let mut nets = nets;
    nets[0].guide = vec![Rect {
        x0: 0,
        y0: 2,
        x1: 4,
        y1: 2,
    }];
    assert_eq!(
        route(&spec.build(), &nets, &Options::default()),
        Err(DetailedError::CandidateOutsideGuide {
            net: 0,
            terminal: 0
        })
    );
    nets[0].guide = vec![
        Rect {
            x0: 0,
            y0: 0,
            x1: 4,
            y1: 2,
        },
        Rect {
            x0: 1,
            y0: 4,
            x1: 1,
            y1: 4,
        },
    ];
    let routing = spec.run(&nets, &Options::default());
    check(&spec, &nets, &routing.routes).unwrap();
    assert!(routing.success);
    assert_eq!((routing.wirelength, routing.vias), (8, 4));
}

#[test]
fn an_inaccessible_terminal_is_named_and_the_other_nets_route() {
    let mut spec = two_layer(1);
    spec.layers = vec![
        horizontal(&[0, 1], &[0, 1, 2, 3], 1),
        vertical(&[0, 1, 2, 3], &[0, 1], 1),
    ];
    // Every move at (1, 1) and at (2, 1) is blocked: both are terminals.
    spec.blocked = vec![
        wire(0, 1, 1),
        wire(1, 1, 2),
        wire(2, 1, 3),
        via(1, 1),
        via(2, 1),
    ];
    let nets = [
        Net::new(vec![
            at(1, 1),
            at(3, 1),
            vec![Candidate {
                node: node(1, 2, 1),
                cost: 0,
            }],
        ]),
        net(&[(0, 0), (3, 0)]),
        net(&[(0, 1), (2, 1)]),
    ];
    let routing = spec.run(&nets, &Options::default());
    assert!(!routing.success);
    assert_eq!(routing.iterations, 1);
    assert_eq!(
        routing.findings,
        [
            Finding::Inaccessible {
                net: 0,
                terminal: 1
            },
            Finding::Inaccessible {
                net: 0,
                terminal: 2
            },
            Finding::Inaccessible {
                net: 2,
                terminal: 1
            },
        ]
    );
    assert_eq!(routing.routes[0], []);
    assert_eq!(routing.routes[1].len(), 3);
    assert_eq!(routing.routes[2], []);
    assert_eq!((routing.wirelength, routing.vias), (3, 0));
}

#[test]
fn the_search_budget_is_counted_in_settled_nodes() {
    let (mut spec, _) = contested_move();
    spec.layers[0].stops = vec![0, 1, 2, 3, 4];
    spec.layers[1].tracks = vec![0, 1, 2, 3, 4];
    let nets = [net(&[(0, 0), (4, 0)]), net(&[(0, 1), (1, 1)])];
    // Net 0 settles five nodes on its way and net 1 two.
    for (budget, success) in [(4, false), (5, true)] {
        let options = Options {
            max_expansions: budget,
            ..Options::default()
        };
        let routing = spec.run(&nets, &options);
        assert_eq!(routing.success, success);
        assert_eq!(routing.routes[1], [wire(0, 1, 1)]);
        assert_eq!(routing.expansions, u64::from(budget) + 2);
        match success {
            true => assert_eq!(routing.routes[0].len(), 4),
            false => {
                assert_eq!(routing.routes[0], []);
                assert_eq!(
                    routing.findings,
                    [Finding::SearchExhausted {
                        net: 0,
                        terminal: 1
                    }]
                );
            }
        }
    }
}

/// Net A along track 1 and net B from below it to above it, one stop left.
/// B's short way changes layers on A's track and uses A's middle wire; with
/// three tracks it has a free way around on track 2.
fn crossing(tracks: &[i64]) -> (Spec, [Net; 2]) {
    let spec = Spec {
        layers: vec![
            horizontal(tracks, &[0, 1, 2, 3], 1),
            vertical(&[0, 1, 2, 3], &[0, 1, 2], 1),
        ],
        vias: vec![via_def("V1", 0, 1, 1)],
        blocked: vec![],
        conflicts: vec![],
    };
    let nets = [
        net(&[(0, 1), (3, 1)]),
        Net::new(vec![
            vec![Candidate {
                node: node(1, 2, 0),
                cost: 0,
            }],
            vec![Candidate {
                node: node(1, 1, 2),
                cost: 0,
            }],
        ]),
    ];
    (spec, nets)
}

#[test]
fn a_crossing_is_avoided_where_an_alternative_exists() {
    let (spec, nets) = crossing(&[0, 1, 2]);
    let routing = spec.run(&nets, &Options::default());
    check(&spec, &nets, &routing.routes).unwrap();
    assert!(routing.success && routing.findings.is_empty());
    // A's wires already cost B double, so B goes around at once.
    assert_eq!(routing.iterations, 1);
    assert_eq!(
        routing.routes[0],
        [wire(0, 1, 1), wire(1, 1, 2), wire(2, 1, 3)]
    );
    assert_eq!(
        routing.routes[1],
        [
            wire(1, 2, 2),
            vwire(2, 0, 1),
            vwire(2, 1, 2),
            via(1, 2),
            via(2, 2),
        ]
    );
    assert_eq!((routing.wirelength, routing.vias), (6, 2));
}

#[test]
fn a_crossing_makes_the_first_net_move() {
    let (mut spec, mut nets) = crossing(&[0, 1, 2]);
    spec.layers = vec![
        horizontal(&[0, 1, 2], &[0, 1, 2, 3], 1),
        vertical(&[0, 1, 2, 3], &[0, 1, 2], 1),
    ];
    // B may cross A only on A's track, and A may leave it upwards or
    // downwards, at 5 wires and 4 vias against 3 wires.
    nets[0].guide = vec![Rect {
        x0: 0,
        y0: 0,
        x1: 3,
        y1: 2,
    }];
    nets[1].guide = vec![
        Rect {
            x0: 2,
            y0: 0,
            x1: 2,
            y1: 1,
        },
        // The horizontal move between B's two vertical runs.
        Rect {
            x0: 1,
            y0: 1,
            x1: 2,
            y1: 1,
        },
        Rect {
            x0: 1,
            y0: 1,
            x1: 1,
            y1: 2,
        },
    ];
    let routing = spec.run(&nets, &Options::default());
    check(&spec, &nets, &routing.routes).unwrap();
    assert!(routing.success && routing.findings.is_empty());
    assert_eq!(routing.iterations, 2);
    // Of the two ways out, both at 9, the search takes the lower track.
    assert_eq!(
        routing.routes[0],
        [
            wire(0, 0, 1),
            wire(1, 0, 2),
            wire(2, 0, 3),
            vwire(0, 0, 1),
            vwire(3, 0, 1),
            via(0, 0),
            via(0, 1),
            via(3, 0),
            via(3, 1),
        ]
    );
    assert_eq!(
        routing.routes[1],
        [
            wire(1, 1, 2),
            vwire(1, 1, 2),
            vwire(2, 0, 1),
            via(1, 1),
            via(2, 1),
        ]
    );
    assert_eq!((routing.wirelength, routing.vias), (8, 6));
}

#[test]
fn a_crossing_without_an_alternative_ends_at_the_iteration_limit() {
    let (spec, nets) = crossing(&[1]);
    let routing = spec.run(&nets, &Options::default());
    assert!(!routing.success);
    assert_eq!(routing.iterations, Options::default().max_iterations);
    assert_eq!(routing.dropped_findings, 0);
    // B's wire is A's, and it touches A's other two wires at its ends.
    let (a, b, c) = (wire(0, 1, 1), wire(1, 1, 2), wire(2, 1, 3));
    let (p, q) = (via(1, 1), via(2, 1));
    let shared = |node: Node, moves: [Move; 2]| Finding::SharedNode {
        nets: [0, 1],
        node,
        moves,
    };
    assert_eq!(
        routing.findings,
        [
            shared(node(0, 1, 1), [a, b]),
            shared(node(0, 1, 1), [a, p]),
            Finding::Contested { nets: [0, 1], m: b },
            shared(node(0, 2, 1), [b, c]),
            shared(node(0, 1, 1), [b, p]),
            shared(node(0, 2, 1), [b, q]),
            shared(node(0, 2, 1), [c, q]),
        ]
    );
    let nets_of = |finding: &Finding| match finding {
        Finding::Inaccessible { net, .. }
        | Finding::SearchExhausted { net, .. }
        | Finding::SameNetSpacingUnverified { net, .. } => vec![*net],
        Finding::Contested { nets, .. }
        | Finding::SharedNode { nets, .. }
        | Finding::Conflict { nets, .. } => nets.to_vec(),
    };
    assert!(routing.findings.iter().all(|f| nets_of(f) == [0, 1]));
}

#[test]
fn findings_are_bounded_and_name_the_nets() {
    // On each of fifty tracks, net 2t runs from stop 0 to 2 and net 2t + 1
    // from stop 1 to 3: one wire too few. Nothing can move, so every track
    // keeps a shared node, a contested wire and another shared node.
    let tracks: Vec<i64> = (0..50).collect();
    let spec = Spec {
        layers: vec![horizontal(&tracks, &[0, 1, 2, 3], 1)],
        vias: vec![],
        blocked: vec![],
        conflicts: vec![],
    };
    let nets: Vec<Net> = tracks
        .iter()
        .flat_map(|&t| [net(&[(0, t), (2, t)]), net(&[(1, t), (3, t)])])
        .collect();
    let options = Options {
        max_iterations: 1,
        ..Options::default()
    };
    let routing = spec.run(&nets, &options);
    assert!(!routing.success);
    assert_eq!(
        (routing.findings.len(), routing.dropped_findings),
        (MAX_FINDINGS, 50)
    );
    assert_eq!(
        routing.findings[0],
        Finding::SharedNode {
            nets: [0, 1],
            node: node(0, 1, 0),
            moves: [wire(0, 0, 1), wire(1, 0, 2)],
        }
    );
    assert_eq!(
        routing.findings[1],
        Finding::Contested {
            nets: [0, 1],
            m: wire(1, 0, 2)
        }
    );
    // The last kept finding is the first of track 33.
    assert_eq!(
        routing.findings[MAX_FINDINGS - 1],
        Finding::SharedNode {
            nets: [66, 67],
            node: node(0, 1, 33),
            moves: [wire(0, 33, 1), wire(1, 33, 2)],
        }
    );
}

#[test]
fn a_search_failure_outranks_violations_in_the_findings() {
    let (mut spec, nets) = conflict_without_an_alternative();
    // Net C along track 2, cut off from its second terminal by a blocked
    // wire: its bounding box holds it on the track.
    let mut nets = nets.to_vec();
    nets.push(net(&[(0, 2), (3, 2)]));
    spec.blocked.push(wire(1, 2, 2));
    let routing = spec.run(&nets, &Options::default());
    assert!(!routing.success);
    assert_eq!(routing.iterations, Options::default().max_iterations);
    assert_eq!(
        routing.findings,
        [
            Finding::Inaccessible {
                net: 2,
                terminal: 1
            },
            Finding::Conflict {
                nets: [0, 1],
                moves: [wire(1, 0, 2), wire(1, 1, 2)],
            },
        ]
    );
    // C keeps nothing: its one connection failed.
    assert_eq!(routing.routes[2], []);
    assert_eq!((routing.wirelength, routing.vias), (6, 0));
}

/// A three-layer graph: horizontal layers 0 and 2 with tracks 0 and 1 and
/// stops 0 to 2, over a vertical layer 1 with tracks 0 to 2 and stops at 0
/// and 1. `V01` and `V12` join neighbouring layers; `V02` is a stack through
/// layer 1.
fn three_layer(stack: u32) -> Spec {
    Spec {
        layers: vec![
            horizontal(&[0, 1], &[0, 1, 2], 1),
            vertical(&[0, 1, 2], &[0, 1], 1),
            horizontal(&[0, 1], &[0, 1, 2], 1),
        ],
        vias: vec![
            via_def("V01", 0, 1, 1),
            via_def("V12", 1, 2, 1),
            via_def("V02", 0, 2, stack),
        ],
        blocked: vec![],
        conflicts: vec![],
    }
}

fn stack(x: i64, y: i64) -> Move {
    Move::Via { via: 2, x, y }
}

#[test]
fn a_via_stack_joins_its_outer_layers() {
    let on = |layer: usize| {
        vec![Candidate {
            node: node(layer, 1, 0),
            cost: 0,
        }]
    };
    let nets = [Net::new(vec![on(0), on(2)])];
    let spec = three_layer(1);
    let routing = spec.run(&nets, &Options::default());
    check(&spec, &nets, &routing.routes).unwrap();
    assert!(routing.success);
    assert_eq!(routing.routes, [[stack(1, 0)]]);
    assert_eq!(min_cost(&spec, &nets[0].terminals), Some(1));

    // At 3 the stack loses to its two halves in series, at 2. A route
    // cannot enter `V12` from layer 0.
    let spec = three_layer(3);
    let routing = spec.run(&nets, &Options::default());
    check(&spec, &nets, &routing.routes).unwrap();
    assert!(routing.success);
    assert_eq!(
        routing.routes,
        [[
            Move::Via { via: 0, x: 1, y: 0 },
            Move::Via { via: 1, x: 1, y: 0 },
        ]]
    );
    assert_eq!(min_cost(&spec, &nets[0].terminals), Some(2));
}

#[test]
fn a_via_stack_blocks_its_middle_layer() {
    let on = |layer: usize, x: i64, y: i64| {
        vec![Candidate {
            node: node(layer, x, y),
            cost: 0,
        }]
    };
    let mut a = Net::new(vec![on(0, 1, 0), on(2, 1, 0)]);
    a.guide = vec![Rect {
        x0: 0,
        y0: 0,
        x1: 2,
        y1: 0,
    }];
    // B's wire on layer 1 passes the position of A's stack.
    let b = Net::new(vec![on(1, 1, 0), on(1, 1, 1)]);
    let nets = [a, b];
    let spec = three_layer(1);
    let short = Options {
        max_iterations: 1,
        ..Options::default()
    };
    let routing = spec.run(&nets, &short);
    assert!(!routing.success);
    assert_eq!(routing.routes[0], [stack(1, 0)]);
    assert_eq!(
        routing.findings,
        [Finding::SharedNode {
            nets: [0, 1],
            node: node(1, 1, 0),
            moves: [vwire(1, 0, 1), stack(1, 0)],
        }]
    );

    // A may move along its guide: it stacks at x 0 and B keeps its wire.
    let routing = spec.run(&nets, &Options::default());
    check(&spec, &nets, &routing.routes).unwrap();
    assert!(routing.success && routing.findings.is_empty());
    assert_eq!(routing.iterations, 2);
    assert_eq!(
        routing.routes[0],
        [wire(0, 0, 1), top_wire(0, 0, 1), stack(0, 0)]
    );
    assert_eq!(routing.routes[1], [vwire(1, 0, 1)]);
    assert_eq!((routing.wirelength, routing.vias), (3, 1));
}

#[test]
fn the_same_input_gives_the_same_routing() {
    let options = Options::default();
    let (spec, nets) = crossing(&[0, 1, 2]);
    let first = spec.run(&nets, &options);
    assert_eq!(spec.run(&nets, &options), first);
    assert!(first.success && first.findings.is_empty());
    let (spec, nets) = crossing(&[1]);
    let first = spec.run(&nets, &options);
    assert_eq!(spec.run(&nets, &options), first);
    assert!(!first.success);
    assert!(first.findings.len() <= MAX_FINDINGS && first.dropped_findings == 0);
}

#[test]
fn graph_accessors_agree_with_the_specification() {
    let spec = three_layer(2);
    let graph = spec.build();
    let nodes = every_node(&spec);
    assert_eq!(graph.node_count(), nodes.len());
    for (index, &n) in nodes.iter().enumerate() {
        assert_eq!(graph.place(index), Some(n));
        assert_eq!(graph.index(n), Some(index));
    }
    assert_eq!(graph.place(nodes.len()), None);
    assert_eq!(graph.index(node(3, 0, 0)), None);
    assert_eq!(graph.index(node(0, 9, 0)), None);

    let moves = every_move(&spec);
    assert_eq!(graph.move_count(), moves.len());
    let mut seen = vec![false; moves.len()];
    let count = moves.len();
    for m in moves {
        let index = graph.move_index(m).unwrap();
        assert!(!seen[index], "{m:?} twice");
        seen[index] = true;
        assert_eq!(graph.get(index), Some(m));
        let ends = graph.ends_of(index);
        let occupied = graph.nodes_of(index);
        assert_eq!(
            occupied.len(),
            2 + usize::from(matches!(m, Move::Via { via: 2, .. }))
        );
        assert!(occupied.starts_with(&ends[..1]) && occupied.ends_with(&ends[1..]));
    }
    assert_eq!(graph.get(count), None);
    assert_eq!(graph.move_index(Move::Via { via: 3, x: 0, y: 0 }), None);
    assert_eq!(graph.move_index(Move::Via { via: 0, x: 9, y: 0 }), None);
    // A stack needs a node on every one of its layers.
    let mut partial = three_layer(2);
    partial.layers[2].tracks = vec![0];
    let graph = partial.build();
    assert_eq!(graph.move_index(stack(1, 1)), None);
    assert_eq!(graph.move_index(Move::Via { via: 1, x: 1, y: 1 }), None);
    assert!(graph.move_index(Move::Via { via: 0, x: 1, y: 1 }).is_some());

    // A wire is named by either end first, but only along its track.
    let reversed = Move::Wire {
        from: node(0, 1, 0),
        to: node(0, 0, 0),
    };
    assert_eq!(graph.move_index(reversed), graph.move_index(wire(0, 0, 1)));
    let next_track = Move::Wire {
        from: node(0, 2, 0),
        to: node(0, 0, 1),
    };
    assert_eq!(graph.move_index(next_track), None);
    assert_eq!(
        Graph::new(&spec.layers, &spec.vias, &[next_track], &[]).map(|_| ()),
        Err(DetailedError::NoSuchMove(next_track))
    );
    let (index, end) = (
        graph.move_index(stack(1, 0)).unwrap(),
        graph.index(node(2, 1, 0)).unwrap(),
    );
    assert_eq!(
        graph.ends_of(index),
        [graph.index(node(0, 1, 0)).unwrap(), end]
    );
    assert_eq!(graph.cost(index), 2);
    assert!(!graph.is_blocked(index));
}

#[test]
fn the_checker_rejects_a_broken_routing() {
    let spec = two_layer(1);
    let nets = [net(&[(0, 0), (3, 0)]), net(&[(0, 1), (3, 1)])];
    let routing = spec.run(&nets, &Options::default());
    check(&spec, &nets, &routing.routes).unwrap();
    let other = routing.routes[1].clone();
    let trunk = [wire(0, 0, 1), wire(1, 0, 2), wire(2, 0, 3)];
    let cases = [
        (
            vec![trunk[..2].to_vec(), other.clone()],
            "terminal 1 of net 0 is not connected",
        ),
        (
            vec![trunk.to_vec(), trunk.to_vec()],
            "nets 0 and 1 share node",
        ),
        (
            vec![vec![wire(0, 0, 2)], other.clone()],
            "net 0 uses a move not in the graph",
        ),
        (
            vec![
                vec![Move::Wire {
                    from: node(0, 3, 0),
                    to: node(0, 0, 1),
                }],
                other.clone(),
            ],
            "net 0 uses a move not in the graph",
        ),
        (
            vec![
                vec![wire(0, 0, 1), wire(0, 0, 1), wire(1, 0, 2), wire(2, 0, 3)],
                other.clone(),
            ],
            "net 0 uses a move twice",
        ),
        (
            vec![vec![], other.clone()],
            "terminal 1 of net 0 is not connected",
        ),
        (
            vec![[trunk.to_vec(), vec![wire(0, 2, 1)]].concat(), other],
            "net 0 has a dangling branch",
        ),
    ];
    for (routes, expected) in cases {
        let error = check(&spec, &nets, &routes).unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
    assert_eq!(
        check(&spec, &nets, &[trunk.to_vec()]).unwrap_err(),
        "route count"
    );

    // A terminal is one electrical node: its candidates are joined, so two
    // terminals at different candidates of the first need no move, while
    // two terminals apart are not connected by an empty route.
    let at_node = |n: Node| vec![Candidate { node: n, cost: 0 }];
    let both = |a: Node, b: Node| {
        vec![
            Candidate { node: a, cost: 0 },
            Candidate { node: b, cost: 0 },
        ]
    };
    let nets = [Net::new(vec![
        both(node(0, 0, 0), node(0, 3, 0)),
        at_node(node(0, 0, 0)),
        at_node(node(0, 3, 0)),
    ])];
    check(&spec, &nets, &[vec![]]).unwrap();
    check(&spec, &nets, &[trunk.to_vec()]).unwrap();
    let nets = [net(&[(0, 0), (3, 0)])];
    assert_eq!(
        check(&spec, &nets, &[vec![]]).unwrap_err(),
        "terminal 1 of net 0 is not connected"
    );

    // A third terminal reached by a branch of its own is not connected.
    let nets = [Net::new(vec![at(0, 0), at(3, 0), at(0, 2)])];
    let routes = vec![[trunk.to_vec(), vec![wire(0, 2, 1)]].concat()];
    assert_eq!(
        check(&spec, &nets, &routes).unwrap_err(),
        "terminal 2 of net 0 is not connected"
    );

    // A blocked move, and a conflicting pair of moves.
    let (mut spec, nets) = conflict_without_an_alternative();
    let straight = |y: i64| vec![wire(0, y, 1), wire(1, y, 2), wire(2, y, 3)];
    assert_eq!(
        check(&spec, &nets, &[straight(0), straight(1)]).unwrap_err(),
        "nets 0 and 1 use conflicting moves"
    );
    spec.conflicts = vec![];
    check(&spec, &nets, &[straight(0), straight(1)]).unwrap();
    spec.blocked = vec![wire(1, 0, 2)];
    assert_eq!(
        check(&spec, &nets, &[straight(0), straight(1)]).unwrap_err(),
        "net 0 uses a blocked move"
    );
}

/// Every move of the graph: a wire from its lower stop, and a via at every
/// position where its stack has a node.
fn every_move(spec: &Spec) -> Vec<Move> {
    let mut moves = Vec::new();
    for (l, layer) in spec.layers.iter().enumerate() {
        for (t, _) in layer.tracks.iter().enumerate() {
            for s in 0..layer.stops.len() - 1 {
                let end = |stop: i64| match layer.direction {
                    Direction::Horizontal => node(l, stop, layer.tracks[t]),
                    Direction::Vertical => node(l, layer.tracks[t], stop),
                };
                moves.push(Move::Wire {
                    from: end(layer.stops[s]),
                    to: end(layer.stops[s + 1]),
                });
            }
        }
    }
    for (v, def) in spec.vias.iter().enumerate() {
        for n in every_node(spec)
            .into_iter()
            .filter(|n| n.layer == def.bottom)
        {
            let m = Move::Via {
                via: v,
                x: n.x,
                y: n.y,
            };
            if nodes_of(spec, &m).is_some() {
                moves.push(m);
            }
        }
    }
    moves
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

    /// `least` to `most` distinct coordinates of `0..span`, ascending.
    fn coordinates(&mut self, span: usize, least: usize, most: usize) -> Vec<i64> {
        let mut all: Vec<i64> = (0..span as i64).collect();
        for at in (1..all.len()).rev() {
            all.swap(at, self.below(at + 1));
        }
        all.truncate(least + self.below(most - least + 1));
        all.sort_unstable();
        all
    }

    fn candidate(&mut self, spec: &Spec) -> Candidate {
        let layer = self.below(spec.layers.len());
        let tracks = &spec.layers[layer].tracks;
        let stops = &spec.layers[layer].stops;
        let (track, stop) = (
            tracks[self.below(tracks.len())],
            stops[self.below(stops.len())],
        );
        Candidate {
            node: match spec.layers[layer].direction {
                Direction::Horizontal => node(layer, stop, track),
                Direction::Vertical => node(layer, track, stop),
            },
            cost: self.below(4) as u32,
        }
    }
}

/// A small graph of two or three layers, joined by one or two via
/// definitions, where one move in `blocked_in` is blocked.
fn random_graph(random: &mut Random, blocked_in: usize) -> Spec {
    let count = 2 + random.below(2);
    let layers: Vec<Layer> = (0..count)
        .map(|l| {
            let tracks = random.coordinates(4, 1, 3);
            let stops = random.coordinates(5, 2, 4);
            let wire_cost = 1 + random.below(3) as u32;
            if l % 2 == 0 {
                horizontal(&tracks, &stops, wire_cost)
            } else {
                vertical(&tracks, &stops, wire_cost)
            }
        })
        .collect();
    let vias: Vec<Via> = (0..1 + random.below(2))
        .map(|v| {
            let bottom = random.below(count - 1);
            let top = bottom + 1 + random.below(count - bottom - 1);
            via_def(&format!("V{v}"), bottom, top, 1 + random.below(4) as u32)
        })
        .collect();
    let mut spec = Spec {
        layers,
        vias,
        blocked: vec![],
        conflicts: vec![],
    };
    spec.blocked = every_move(&spec)
        .into_iter()
        .filter(|_| random.below(blocked_in) == 0)
        .collect();
    spec
}

#[test]
fn two_pin_cost_matches_an_independent_shortest_path() {
    let mut random = Random(194);
    let (mut routed, mut unreachable) = (0, 0);
    for _ in 0..300 {
        let spec = random_graph(&mut random, 6);
        let second: Vec<Candidate> = (0..1 + random.below(3))
            .map(|_| random.candidate(&spec))
            .collect();
        let net = Net::new(vec![vec![random.candidate(&spec)], second]);
        // An expansion past every coordinate opens the whole graph.
        let options = Options {
            expansion: 8,
            ..Options::default()
        };
        let routing = spec.run(std::slice::from_ref(&net), &options);
        match min_cost(&spec, &net.terminals) {
            Some(cost) => {
                assert!(routing.success, "{:?}", routing.findings);
                check(&spec, std::slice::from_ref(&net), &routing.routes).unwrap();
                assert_eq!(
                    route_cost(&spec, &net.terminals, &routing.routes[0]),
                    cost,
                    "{spec:?} {:?}",
                    net.terminals
                );
                routed += 1;
            }
            None => {
                assert_eq!(
                    routing.findings,
                    [Finding::Inaccessible {
                        net: 0,
                        terminal: 1
                    }]
                );
                unreachable += 1;
            }
        }
    }
    assert!(routed > 0 && unreachable > 0, "{routed} {unreachable}");
}

/// The random nets of one case: one to six nets of one to four terminals
/// with up to two candidates each, and up to four conflicting pairs.
fn random_nets(random: &mut Random, spec: &mut Spec) -> Vec<Net> {
    let moves = every_move(spec);
    for _ in 0..random.below(5).min(moves.len()) {
        let (a, b) = (
            moves[random.below(moves.len())],
            moves[random.below(moves.len())],
        );
        if a != b {
            spec.conflicts.push([a, b]);
        }
    }
    (0..1 + random.below(6))
        .map(|_| {
            Net::new(
                (0..1 + random.below(4))
                    .map(|_| {
                        (0..1 + random.below(2))
                            .map(|_| random.candidate(spec))
                            .collect()
                    })
                    .collect(),
            )
        })
        .collect()
}

fn kinds(routing: &Routing) -> Vec<char> {
    routing
        .findings
        .iter()
        .map(|finding| match finding {
            Finding::Inaccessible { .. } => 'i',
            Finding::SearchExhausted { .. } => 'e',
            Finding::Contested { .. } => 'c',
            Finding::SharedNode { .. } => 's',
            Finding::Conflict { .. } => 'x',
            Finding::SameNetSpacingUnverified { .. } => 'u',
        })
        .collect()
}

#[test]
fn random_nets_succeed_exactly_when_the_checker_passes() {
    let mut random = Random(241);
    let (mut successes, mut failures) = (0, 0);
    let mut seen = [false; 5];
    for _ in 0..200 {
        let mut spec = random_graph(&mut random, 8);
        let nets = random_nets(&mut random, &mut spec);
        let options = Options {
            expansion: 3,
            max_iterations: 12,
            ..Options::default()
        };
        let routing = spec.run(&nets, &options);
        assert_eq!(spec.run(&nets, &options), routing);
        assert_eq!(
            routing.success,
            check(&spec, &nets, &routing.routes).is_ok(),
            "{spec:?} {nets:?} {:?}",
            routing.findings
        );
        assert!(routing.findings.len() <= MAX_FINDINGS);
        let graph = spec.build();
        for route in &routing.routes {
            let indices: Vec<usize> = route
                .iter()
                .map(|&m| graph.move_index(m).unwrap())
                .collect();
            assert!(indices.windows(2).all(|w| w[0] < w[1]), "{route:?}");
        }
        if routing.success {
            successes += 1;
        } else {
            failures += 1;
        }
        for kind in kinds(&routing) {
            seen["iecsx".find(kind).expect("a kind")] = true;
        }
    }
    // Every kind of finding but a spent budget, which the next test hits.
    assert_eq!(seen, [true, false, true, true, true]);
    assert!(successes > 20 && failures > 0, "{successes} {failures}");
}

#[test]
fn a_spent_search_budget_is_a_reported_failure() {
    let mut random = Random(7);
    let mut exhausted = 0;
    for _ in 0..200 {
        let mut spec = random_graph(&mut random, 8);
        let nets = random_nets(&mut random, &mut spec);
        let options = Options {
            max_expansions: 1 + random.below(4) as u32,
            max_iterations: 4,
            expansion: 3,
            ..Options::default()
        };
        let routing = spec.run(&nets, &options);
        assert_eq!(spec.run(&nets, &options), routing);
        if routing.success {
            check(&spec, &nets, &routing.routes).unwrap();
        } else {
            assert!(!routing.findings.is_empty() || routing.dropped_findings > 0);
        }
        for finding in &routing.findings {
            if let Finding::SearchExhausted { net, terminal } = finding {
                assert!(*net < nets.len() && *terminal < nets[*net].terminals.len());
                exhausted += 1;
            }
        }
    }
    assert!(exhausted > 0);
}

#[test]
fn bad_graphs_are_typed_errors() {
    let good = two_layer(1);
    let new = |layers: &[Layer], vias: &[Via]| Graph::new(layers, vias, &[], &[]).map(|_| ());
    assert_eq!(new(&[], &[]), Err(DetailedError::EmptyGraph));
    let many = vec![horizontal(&[0], &[0, 1], 1); MAX_LAYERS + 1];
    assert_eq!(new(&many, &[]), Err(DetailedError::TooManyLayers));
    for layer in [horizontal(&[], &[0, 1], 1), horizontal(&[0], &[], 1)] {
        assert_eq!(
            new(&[layer], &[]),
            Err(DetailedError::EmptyLayer { layer: 0 })
        );
    }
    for layer in [
        horizontal(&[0, 0], &[0, 1], 1),
        horizontal(&[0, 1], &[1, 0], 1),
    ] {
        assert_eq!(
            new(&[layer], &[]),
            Err(DetailedError::UnsortedLayer { layer: 0 })
        );
    }
    let far = MAX_COORDINATE + 1;
    assert_eq!(
        new(&[horizontal(&[0], &[0, far], 1)], &[]),
        Err(DetailedError::CoordinateOutOfRange { layer: 0 })
    );
    for cost in [0, MAX_FACTOR + 1] {
        assert_eq!(
            new(&[horizontal(&[0], &[0, 1], cost)], &[]),
            Err(DetailedError::WireCostOutOfRange { layer: 0 })
        );
    }
    let vias = vec![via_def("V", 0, 1, 1); MAX_VIAS + 1];
    assert_eq!(new(&good.layers, &vias), Err(DetailedError::TooManyVias));
    assert_eq!(
        new(&good.layers, &[via_def("", 0, 1, 1)]),
        Err(DetailedError::EmptyViaName { via: 0 })
    );
    for (bottom, top) in [(0, 0), (1, 0), (0, 2), (2, 3)] {
        assert_eq!(
            new(&good.layers, &[via_def("V", bottom, top, 1)]),
            Err(DetailedError::ViaLayers { via: 0 })
        );
    }
    assert_eq!(
        new(&good.layers, &[via_def("V", 0, 1, MAX_FACTOR + 1)]),
        Err(DetailedError::ViaCostOutOfRange { via: 0 })
    );

    let range = |n: i64| (0..n).collect::<Vec<i64>>();
    let wide = horizontal(&range(1025), &range(1025), 1);
    assert_eq!(new(&[wide], &[]), Err(DetailedError::TooManyNodes));
    // 1024 by 512 nodes on each layer fill the node budget, and the three via
    // definitions stack a move on every one of the lower layer's nodes.
    let (low, high) = (
        horizontal(&range(1024), &range(512), 1),
        vertical(&range(512), &range(1024), 1),
    );
    let vias = ["A", "B", "C"].map(|name| via_def(name, 0, 1, 1));
    assert_eq!(new(&[low, high], &vias), Err(DetailedError::TooManyMoves));
}

#[test]
fn bad_nets_and_options_are_typed_errors() {
    let graph = two_layer(1).build();
    let run = |nets: &[Net], options: &Options| route(&graph, nets, options).map(|_| ());
    let options = Options::default();
    assert_eq!(
        run(&[Net::new(vec![])], &options),
        Err(DetailedError::EmptyNet { net: 0 })
    );
    let bare = || Net::new(vec![at(0, 0)]);
    assert_eq!(
        run(&[bare(), Net::new(vec![vec![]])], &options),
        Err(DetailedError::EmptyTerminal {
            net: 1,
            terminal: 0
        })
    );
    let many = vec![
        Candidate {
            node: node(0, 0, 0),
            cost: 0,
        };
        MAX_CANDIDATES + 1
    ];
    assert_eq!(
        run(&[Net::new(vec![at(0, 0), many])], &options),
        Err(DetailedError::TooManyCandidates {
            net: 0,
            terminal: 1
        })
    );
    let candidate = |n: Node, cost: u32| Candidate { node: n, cost };
    assert_eq!(
        run(
            &[Net::new(vec![
                at(0, 0),
                vec![candidate(node(0, 3, 0), MAX_FACTOR + 1)]
            ])],
            &options
        ),
        Err(DetailedError::CandidateCostOutOfRange {
            net: 0,
            terminal: 1
        })
    );
    assert_eq!(
        run(
            &[Net::new(vec![at(0, 0), vec![candidate(node(0, 9, 9), 0)]])],
            &options
        ),
        Err(DetailedError::NoSuchNode {
            net: 0,
            terminal: 1
        })
    );
    for rect in [
        Rect {
            x0: 3,
            y0: 0,
            x1: 0,
            y1: 0,
        },
        Rect {
            x0: -MAX_COORDINATE - 1,
            y0: 0,
            x1: 0,
            y1: 0,
        },
    ] {
        let mut net = net(&[(0, 0), (3, 0)]);
        net.guide = vec![rect];
        assert_eq!(
            run(&[net], &options),
            Err(DetailedError::BadRect { net: 0, rect: 0 })
        );
    }
    let mut net = net(&[(0, 0), (3, 0)]);
    net.guide = vec![Rect {
        x0: 0,
        y0: 0,
        x1: 1,
        y1: 0,
    }];
    assert_eq!(
        run(&[net], &options),
        Err(DetailedError::CandidateOutsideGuide {
            net: 0,
            terminal: 1
        })
    );

    let nets = vec![bare(); MAX_NETS + 1];
    assert_eq!(run(&nets, &options), Err(DetailedError::TooManyNets));
    let terminals = vec![at(0, 0); MAX_TERMINALS + 1];
    assert_eq!(
        run(&[Net::new(terminals)], &options),
        Err(DetailedError::TooManyTerminals)
    );

    let out_of_range = [
        (
            Options {
                max_iterations: 0,
                ..options
            },
            "max_iterations",
        ),
        (
            Options {
                max_iterations: MAX_ITERATIONS + 1,
                ..options
            },
            "max_iterations",
        ),
        (
            Options {
                max_expansions: 0,
                ..options
            },
            "max_expansions",
        ),
        (
            Options {
                max_expansions: MAX_EXPANSIONS + 1,
                ..options
            },
            "max_expansions",
        ),
        (
            Options {
                expansion: -1,
                ..options
            },
            "expansion",
        ),
        (
            Options {
                expansion: MAX_COORDINATE + 1,
                ..options
            },
            "expansion",
        ),
        (
            Options {
                present_factor: 1,
                present_max: 0,
                ..options
            },
            "present_factor",
        ),
        (
            Options {
                present_growth: 0,
                ..options
            },
            "present_growth",
        ),
        (
            Options {
                present_growth: MAX_GROWTH + 1,
                ..options
            },
            "present_growth",
        ),
        (
            Options {
                present_max: MAX_FACTOR + 1,
                ..options
            },
            "present_max",
        ),
        (
            Options {
                history_increment: MAX_FACTOR + 1,
                ..options
            },
            "history_increment",
        ),
        (
            Options {
                node_history_increment: MAX_FACTOR + 1,
                ..options
            },
            "node_history_increment",
        ),
    ];
    for (bad, name) in out_of_range {
        assert_eq!(
            run(&[], &bad),
            Err(DetailedError::ParameterOutOfRange(name))
        );
    }
    assert!(run(&[], &options).is_ok());
}

#[test]
fn a_sparse_wire_needs_continuous_guide_coverage_on_its_layer() {
    let graph = Graph::new(&[horizontal(&[500], &[200, 6200], 1)], &[], &[], &[]).unwrap();
    let mut signal = net(&[(200, 500), (6200, 500)]);
    let span = |x0, x1| {
        (
            0,
            Rect {
                x0,
                y0: 400,
                x1,
                y1: 600,
            },
        )
    };
    signal.layer_guide = vec![span(5600, 6400), span(0, 800)];
    let run = |signal| route(&graph, &[signal], &Options::default()).unwrap();
    assert!(!run(signal.clone()).success);
    signal.layer_guide.push(span(800, 5600));
    assert_eq!(run(signal).routes[0], [wire(200, 500, 6200)]);
}

/// A net on one long track, under a guide of `copies` identical rectangles:
/// every coverage check of a wire costs `copies` rectangle comparisons.
fn under_repeated_guide(stops: i64, y: i64, copies: usize) -> (Layer, Net) {
    let layer = horizontal(&[y], &(0..stops).collect::<Vec<_>>(), 1);
    let mut signal = net(&[(0, y), (stops - 1, y)]);
    let cover = Rect {
        x0: -1,
        y0: y - 1,
        x1: stops,
        y1: y + 1,
    };
    signal.layer_guide = vec![(0, cover); copies];
    (layer, signal)
}

#[test]
fn guide_comparisons_do_not_grow_with_negotiation_iterations() {
    // Two nets that must both cross the same eight wires never stop
    // negotiating. Each checks fewer than 20 moves against 2^16 rectangles,
    // far below the limit once and far above it over 1,000 iterations.
    let (layer, signal) = under_repeated_guide(9, 0, 1 << 16);
    let graph = Graph::new(&[layer], &[], &[], &[]).unwrap();
    let options = Options {
        max_iterations: MAX_ITERATIONS,
        ..Options::default()
    };
    let routing = route(&graph, &[signal.clone(), signal], &options).unwrap();
    assert_eq!(routing.iterations, MAX_ITERATIONS);
    assert!(!routing.success);
}

#[test]
fn more_distinct_guide_comparisons_than_the_limit_are_a_typed_error() {
    let copies = 1 << 16;
    let moves = MAX_GUIDE_CHECKS / copies + 1;
    let (layer, signal) = under_repeated_guide(moves as i64 + 1, 0, copies);
    let graph = Graph::new(&[layer], &[], &[], &[]).unwrap();
    assert_eq!(
        route(&graph, &[signal], &Options::default()).unwrap_err(),
        DetailedError::TooManyGuideChecks
    );
}

/// The middle net has a cheap wire in conflict with a net that cannot move,
/// and a dear one in conflict with a net that can. Only history moves it off
/// the cheap one. The fixed net gives the first route no detour of its own.
fn forced_detour(dear_cost: u32) -> (Graph, Vec<Net>, Move, Move) {
    let horizontal = |wire_cost| Layer {
        direction: Direction::Horizontal,
        tracks: vec![0, 1, 2],
        stops: vec![0, 1],
        wire_cost,
    };
    let layers = [horizontal(100), horizontal(dear_cost)];
    let on = |layer, y| Move::Wire {
        from: node(layer, 0, y),
        to: node(layer, 1, y),
    };
    let graph = Graph::new(
        &layers,
        &[],
        &[],
        &[[on(0, 0), on(0, 1)], [on(1, 0), on(1, 1)]],
    )
    .unwrap();
    let net = |tracks: &[(usize, i64)]| {
        let tip = |x| {
            tracks
                .iter()
                .map(|&(layer, y)| Candidate {
                    node: node(layer, x, y),
                    cost: 0,
                })
                .collect::<Vec<_>>()
        };
        Net::new(vec![tip(0), tip(1)])
    };
    // The first net has one wire. The second has the wire beside it, or one
    // on the dear layer beside the third net's first choice.
    let nets = vec![
        net(&[(0, 0)]),
        net(&[(0, 1), (1, 0)]),
        net(&[(1, 1), (1, 2)]),
    ];
    (graph, nets, on(1, 0), on(1, 2))
}

/// An increment measured in move costs pays for the detour even when the
/// node term is disabled. One DBU per violation cannot do so in three passes.
#[test]
fn different_net_move_history_pays_for_the_detour() {
    let (graph, nets, detour, clear) = forced_detour(200);
    let options = Options {
        node_history_increment: 0,
        max_iterations: 3,
        ..Options::default()
    };
    let routed = route(&graph, &nets, &options).unwrap();
    assert!(routed.history[0].violations > 0);
    assert!(routed.success, "{:?}", routed.findings);
    assert_eq!(routed.routes[1], [detour]);
    assert_eq!(routed.routes[2], [clear]);
}

#[test]
fn node_history_moves_a_net_off_a_resource_another_cannot_leave() {
    // At this price the move history alone still cannot pay for the detour
    // within the same iteration limit. The two endpoint increments can.
    let (graph, nets, detour, clear) = forced_detour(6_000);
    let with = route(&graph, &nets, &Options::default()).unwrap();
    assert!(with.success, "{:?}", with.findings);
    assert_eq!(with.routes[1], [detour]);
    assert_eq!(with.routes[2], [clear]);
    assert_eq!(with, route(&graph, &nets, &Options::default()).unwrap());
    let without = Options {
        node_history_increment: 0,
        ..Options::default()
    };
    assert!(!route(&graph, &nets, &without).unwrap().success);
}

#[test]
fn the_flow_budget_allows_history_to_overtake_an_expensive_detour() {
    let (graph, nets, detour, clear) = forced_detour(9_000);
    let options = ariadne_pnr::route::flow::Options::default().detailed;
    let routed = route(&graph, &nets, &options).unwrap();
    assert!(routed.success, "{:?}", routed.findings);
    assert_eq!(routed.routes[1], [detour]);
    assert_eq!(routed.routes[2], [clear]);
}

#[test]
fn a_negotiated_path_cost_out_of_range_is_reported() {
    // All wires are legal graph moves at the coordinate and cost limits.
    // The first wire conflicts with every other net. Its history and its
    // present-use multiplier both grow with that contention.
    let tracks: Vec<i64> = (0..=1024).collect();
    let ends = [-MAX_COORDINATE, MAX_COORDINATE];
    let layer = horizontal(&tracks, &ends, MAX_FACTOR);
    let path = |y| wire(ends[0], y, ends[1]);
    let conflicts: Vec<_> = tracks[1..].iter().map(|&y| [path(0), path(y)]).collect();
    let graph = Graph::new(&[layer], &[], &[], &conflicts).unwrap();
    let nets: Vec<_> = tracks
        .iter()
        .map(|&y| net(&[(ends[0], y), (ends[1], y)]))
        .collect();
    let options = Options {
        max_iterations: 200,
        present_factor: MAX_FACTOR,
        present_max: MAX_FACTOR,
        history_increment: MAX_FACTOR,
        ..Options::default()
    };
    assert_eq!(
        route(&graph, &nets, &options),
        Err(DetailedError::CostOverflow)
    );
}
