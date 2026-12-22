//! Rectilinear Steiner tree estimates of a net's wirelength.
//!
//! [`tree`] takes the points a net connects, in any one integer unit, and
//! returns a [`Tree`]: the distinct points, the Steiner points added to
//! them, the edges and the total rectilinear length. Arithmetic is exact
//! 128-bit integer arithmetic throughout, so points given in half DEF DBU
//! keep half-DBU lengths. Repeated points count once, and no points or one
//! point give a tree of length zero without edges.
//!
//! # Methods
//!
//! The number `n` of distinct points selects the method ([`Limits`]):
//!
//! - **`n <= 3`, exact.** The points meet at the median of each axis, so
//!   the length is the half perimeter of their bounding box.
//! - **`n <=` [`EXACT_POINTS`] (9), exact.** A minimum tree, by the dynamic
//!   program of Dreyfus and Wagner over subsets of the points, run on the
//!   Hanan grid: the lines through every point, on which Hanan showed some
//!   minimum tree lies. A subset's tree rooted at a grid cell either joins
//!   the trees of two parts of the subset at that cell or reaches the cell
//!   from another one. Since the grid is complete, the second case is a
//!   rectilinear distance transform, taken in four sweeps over the cells
//!   rather than by a shortest-path search.
//! - **`n <=` [`HEURISTIC_POINTS`] (64), heuristic.** The iterated 1-Steiner
//!   method of Kahng and Robins, in batches. Starting from the minimum
//!   spanning tree of the points, a round prices every free Hanan grid point
//!   by how much adding it shortens the minimum spanning tree. It then takes
//!   them best first, adding a point if those added before it in the round
//!   took none of its gain, and after each addition drops every added point
//!   left with fewer than three branches. Rounds repeat until no grid point
//!   shortens the tree. A point is priced without rebuilding the tree, by
//!   the vertex insertion of Chin and Houck: one pass from the leaves to the
//!   root keeps or discards one edge per node. A round adds at most `n`
//!   points, and the rounds are capped at `2 n`.
//! - **larger `n`, the fallback.** A rectilinear minimum spanning tree with
//!   no Steiner point, which is at most 3/2 of the minimum Steiner length
//!   (Hwang). It joins each point to its nearest neighbour in each of eight
//!   45-degree wedges, a graph that holds a minimum spanning tree (Yao), and
//!   picks the tree from those edges in order of length (Kruskal). Each
//!   wedge owns one of its two bounding rays, so the wedges partition the
//!   plane and two points in one wedge of a third are strictly nearer each
//!   other than the farther is to the third.
//!
//! Every length is at least the half perimeter and at most the minimum
//! spanning tree length, and is unchanged by the order of the points, by
//! translation, by swapping the axes and by reflection: the exact lengths
//! and the spanning tree length are properties of the point set, and the
//! heuristic runs on a canonical image of it, the least of its eight
//! symmetric images after translation to the origin.
//!
//! # Sources
//!
//! M. Hanan, "On Steiner's problem with rectilinear distance", SIAM Journal
//! on Applied Mathematics, 1966. S. E. Dreyfus and R. A. Wagner, "The Steiner
//! problem in graphs", Networks, 1971. A. B. Kahng and G. Robins, "A new
//! class of iterative Steiner tree heuristics with good performance", IEEE
//! Transactions on Computer-Aided Design, 1992. F. Chin and D. Houck,
//! "Algorithms for updating minimal spanning trees", Journal of Computer and
//! System Sciences, 1978. F. K. Hwang, "On Steiner minimal trees with
//! rectilinear distance", SIAM Journal on Applied Mathematics, 1976.
//! A. C. Yao, "On constructing minimum spanning trees in k-dimensional
//! spaces and related problems", SIAM Journal on Computing, 1982.
//! J. B. Kruskal, "On the shortest spanning subtree of a graph and the
//! traveling salesman problem", Proceedings of the American Mathematical
//! Society, 1956. R. C. Prim, "Shortest connection networks and some
//! generalizations", Bell System Technical Journal, 1957. P. M. Fenwick, "A
//! new data structure for cumulative frequency tables", Software: Practice
//! and Experience, 1994. No lookup table is used.
//!
//! # Complexity
//!
//! [`tree_with`] first prepares its input, at a cost in the number `m` of
//! points given, however few of them are distinct. It checks the range of
//! every coordinate, copies the points, sorts the copy and drops the
//! repeats: `O(m log m)` time in the worst case, the bound the standard
//! library documents for [`slice::sort_unstable`], and `O(m)` storage for
//! the copy, which that sort orders in place.
//!
//! The methods then run on the `n <= m` distinct points. With `k` points on
//! a grid of `g <= k^2` cells, the exact method visits each cell once per
//! split of a subset of `k - 1` points into two parts and four times per
//! subset: `O(3^k g)` time and `O(2^k g)` storage. A round of the heuristic
//! prices at most `n^2` grid points twice, in `O(n)` time each, and rebuilds
//! a spanning tree in `O(n^2)` time once per point it adds or drops, of
//! which there are `O(n)`. So `2 n` rounds take `O(n^4)` time, in `O(n^2)`
//! storage. The fallback takes `O(n log n)` time and `O(n)` storage.
//!
//! [`Tree::steps`] is `n` plus the visits the method made: the cells the
//! exact method visits, the nodes the heuristic visits to build a spanning
//! tree and to price a grid point, and the slots and candidate edges the
//! fallback visits. It counts none of the preparation, so repeating a point
//! leaves it unchanged, and none of the sorting done afterwards: of the
//! canonical image, inside a method or of the finished tree.
use std::cmp::Reverse;
use std::fmt;

/// A point in any one integer unit, such as half DEF DBU.
pub type Point = (i128, i128);

/// The largest magnitude a coordinate may have, so that no length overflows.
pub const MAX_COORDINATE: i128 = 1 << 96;
/// The most distinct points the exact method takes by default.
pub const EXACT_POINTS: usize = 9;
/// The most distinct points the iterated 1-Steiner heuristic takes by default.
pub const HEURISTIC_POINTS: usize = 64;
/// The largest exact limit [`Limits`] accepts: the exact method stores
/// `2^(k - 1)` rows of up to `k^2` cells for `k` points.
pub const MAX_EXACT_POINTS: usize = 12;

/// How a tree was built; see the module documentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Method {
    /// A minimum rectilinear Steiner tree.
    Exact,
    /// The iterated 1-Steiner heuristic.
    IteratedOneSteiner,
    /// A rectilinear minimum spanning tree, without Steiner points.
    SpanningTree,
}

impl Method {
    /// The stable spelling of the method.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::IteratedOneSteiner => "iterated_1_steiner",
            Self::SpanningTree => "spanning_tree",
        }
    }
}

/// The most distinct points each method takes. Up to three points are always
/// exact, and more points than both limits fall back to a spanning tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// For the exact method, at most [`MAX_EXACT_POINTS`].
    pub exact: usize,
    /// For the heuristic, which takes the nets above `exact`.
    pub heuristic: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            exact: EXACT_POINTS,
            heuristic: HEURISTIC_POINTS,
        }
    }
}

/// Why no tree was built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SteinerError {
    /// A coordinate exceeds [`MAX_COORDINATE`] in magnitude.
    CoordinateOutOfRange { point: Point },
    /// [`Limits::exact`] exceeds [`MAX_EXACT_POINTS`].
    ExactLimitOutOfRange { limit: usize },
}

impl fmt::Display for SteinerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CoordinateOutOfRange { point: (x, y) } => write!(
                f,
                "the point ({x}, {y}) has a coordinate beyond 2^96 in magnitude"
            ),
            Self::ExactLimitOutOfRange { limit } => write!(
                f,
                "the exact method takes at most {MAX_EXACT_POINTS} points, not {limit}"
            ),
        }
    }
}

impl std::error::Error for SteinerError {}

/// A tree over the distinct points of a net.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tree {
    /// The distinct points given, ascending by `x` then `y`, followed by the
    /// Steiner points, ascending likewise.
    pub points: Vec<Point>,
    /// How many of `points` were given; the rest are Steiner points.
    pub pins: usize,
    /// Pairs of indices into `points`, the lower first, in ascending order.
    /// An edge is as long as the rectilinear distance between its ends, and
    /// any monotone staircase between them realizes it.
    pub edges: Vec<(usize, usize)>,
    /// The sum of the edges' lengths.
    pub length: i128,
    pub method: Method,
    /// The number of distinct points, plus the cell, node, slot and candidate
    /// edge visits the method made. It counts neither the preparation of the
    /// points given, which costs in their number, nor any sorting; see the
    /// module's complexity.
    pub steps: u64,
}

impl Tree {
    /// Orders the nodes, of which the first `pins` were given, and the edges.
    fn assemble(
        nodes: Vec<Point>,
        pins: usize,
        edges: Vec<(usize, usize)>,
        method: Method,
        steps: u64,
    ) -> Self {
        let mut order: Vec<usize> = (0..nodes.len()).collect();
        order[..pins].sort_unstable_by_key(|&node| nodes[node]);
        order[pins..].sort_unstable_by_key(|&node| nodes[node]);
        let mut place = vec![0; nodes.len()];
        for (index, &node) in order.iter().enumerate() {
            place[node] = index;
        }
        let points: Vec<Point> = order.iter().map(|&node| nodes[node]).collect();
        let mut edges: Vec<(usize, usize)> = edges
            .into_iter()
            .map(|(a, b)| (place[a].min(place[b]), place[a].max(place[b])))
            .collect();
        edges.sort_unstable();
        let length = edges
            .iter()
            .map(|&(a, b)| distance(points[a], points[b]))
            .sum();
        Self {
            points,
            pins,
            edges,
            length,
            method,
            steps,
        }
    }
}

/// The tree of `pins` under the default [`Limits`].
pub fn tree(pins: &[Point]) -> Result<Tree, SteinerError> {
    tree_with(pins, Limits::default())
}

/// The tree of `pins`, by the method `limits` selects for their number.
pub fn tree_with(pins: &[Point], limits: Limits) -> Result<Tree, SteinerError> {
    if limits.exact > MAX_EXACT_POINTS {
        return Err(SteinerError::ExactLimitOutOfRange {
            limit: limits.exact,
        });
    }
    let reach = MAX_COORDINATE.unsigned_abs();
    if let Some(&point) = pins
        .iter()
        .find(|(x, y)| x.unsigned_abs() > reach || y.unsigned_abs() > reach)
    {
        return Err(SteinerError::CoordinateOutOfRange { point });
    }
    let mut distinct = pins.to_vec();
    distinct.sort_unstable();
    distinct.dedup();
    let count = distinct.len();
    let mut steps = count as u64;
    let (method, nodes, edges) = if count <= 3 {
        let (nodes, edges) = median_tree(&distinct);
        (Method::Exact, nodes, edges)
    } else if count <= limits.exact.max(limits.heuristic) {
        let (frame, image) = Frame::canonical(&distinct);
        let (method, (nodes, edges)) = if count <= limits.exact {
            (Method::Exact, dreyfus_wagner(&image, &mut steps))
        } else {
            let found = iterated_one_steiner(&image, &mut steps);
            (Method::IteratedOneSteiner, found)
        };
        let nodes = nodes.into_iter().map(|node| frame.leave(node)).collect();
        (method, nodes, edges)
    } else {
        let edges = spanning_tree(&distinct, &mut steps);
        (Method::SpanningTree, distinct, edges)
    };
    Ok(Tree::assemble(nodes, count, edges, method, steps))
}

fn distance(a: Point, b: Point) -> i128 {
    (a.0 - b.0).abs() + (a.1 - b.1).abs()
}

/// A method's result: the points given, in the order given, then the points
/// added, and the edges between them.
type Found = (Vec<Point>, Vec<(usize, usize)>);

/// Up to three ascending points, joined at the median of each axis.
fn median_tree(points: &[Point]) -> Found {
    let mut nodes = points.to_vec();
    let edges = match *points {
        [a, b, c] => {
            let mut ys = [a.1, b.1, c.1];
            ys.sort_unstable();
            let median = (b.0, ys[1]);
            match points.iter().position(|&point| point == median) {
                Some(hub) => (0..3)
                    .filter(|&other| other != hub)
                    .map(|other| (hub, other))
                    .collect(),
                None => {
                    nodes.push(median);
                    vec![(0, 3), (1, 3), (2, 3)]
                }
            }
        }
        [_, _] => vec![(0, 1)],
        _ => Vec::new(),
    };
    (nodes, edges)
}

/// A symmetry of the grid followed by a translation: the map from a point
/// set to its canonical image.
#[derive(Debug, Clone, Copy)]
struct Frame {
    swap: bool,
    flip_x: bool,
    flip_y: bool,
    /// The least coordinates of the turned points.
    origin: Point,
}

impl Frame {
    fn turn(self, (x, y): Point) -> Point {
        let (x, y) = if self.swap { (y, x) } else { (x, y) };
        (
            if self.flip_x { -x } else { x },
            if self.flip_y { -y } else { y },
        )
    }

    /// The point whose image is `image`.
    fn leave(self, image: Point) -> Point {
        let (x, y) = (image.0 + self.origin.0, image.1 + self.origin.1);
        let (x, y) = (
            if self.flip_x { -x } else { x },
            if self.flip_y { -y } else { y },
        );
        if self.swap {
            (y, x)
        } else {
            (x, y)
        }
    }

    /// The least, as an ascending list, of the eight symmetric images of
    /// `points` moved to the origin, and the frame that produces it. Every
    /// symmetric or translated copy of `points` has the same image.
    fn canonical(points: &[Point]) -> (Self, Vec<Point>) {
        let mut least: Option<(Vec<Point>, Self)> = None;
        for symmetry in 0..8_u8 {
            let mut frame = Self {
                swap: symmetry & 1 != 0,
                flip_x: symmetry & 2 != 0,
                flip_y: symmetry & 4 != 0,
                origin: (0, 0),
            };
            let mut image: Vec<Point> = points.iter().map(|&point| frame.turn(point)).collect();
            let low = |select: fn(&Point) -> i128| image.iter().map(select).min().unwrap_or(0);
            frame.origin = (low(|point| point.0), low(|point| point.1));
            for point in &mut image {
                *point = (point.0 - frame.origin.0, point.1 - frame.origin.1);
            }
            image.sort_unstable();
            if least.as_ref().is_none_or(|(held, _)| image < *held) {
                least = Some((image, frame));
            }
        }
        let (image, frame) = least.expect("eight images");
        (frame, image)
    }
}

/// The Hanan grid of a point set: its distinct coordinates on each axis.
/// Cells are numbered row by row.
struct Hanan {
    xs: Vec<i128>,
    ys: Vec<i128>,
}

impl Hanan {
    fn new(points: &[Point]) -> Self {
        let axis = |select: fn(&Point) -> i128| {
            let mut values: Vec<i128> = points.iter().map(select).collect();
            values.sort_unstable();
            values.dedup();
            values
        };
        Self {
            xs: axis(|point| point.0),
            ys: axis(|point| point.1),
        }
    }

    fn cells(&self) -> usize {
        self.xs.len() * self.ys.len()
    }

    /// The cell of a point on the grid.
    fn cell(&self, (x, y): Point) -> usize {
        let column = self.xs.binary_search(&x).expect("a grid column");
        let row = self.ys.binary_search(&y).expect("a grid row");
        row * self.xs.len() + column
    }

    fn point(&self, cell: usize) -> Point {
        (self.xs[cell % self.xs.len()], self.ys[cell / self.xs.len()])
    }
}

/// How the cheapest tree of a subset rooted at a cell was found.
#[derive(Debug, Clone, Copy)]
enum Trail {
    /// The cell holds the subset's only point.
    Pin,
    /// The tree rooted at the neighbouring cell, and the segment from it.
    Step(u32),
    /// The trees of this part of the subset and of the rest, both rooted here.
    Join(u32),
}

/// A minimum rectilinear Steiner tree of four or more distinct points.
///
/// `cost[subset][cell]` is the least length of a tree that connects the
/// subset's points and the cell. The last point is left out of every subset
/// and roots the whole tree.
fn dreyfus_wagner(pins: &[Point], steps: &mut u64) -> Found {
    /// More than any length, and small enough to add a length to.
    const FAR: i128 = i128::MAX / 2;
    let grid = Hanan::new(pins);
    let (columns, rows) = (grid.xs.len(), grid.ys.len());
    let cells = grid.cells();
    let home: Vec<usize> = pins.iter().map(|&pin| grid.cell(pin)).collect();
    let root = home[pins.len() - 1];
    let subsets = 1_usize << (pins.len() - 1);
    let mut cost = vec![FAR; subsets * cells];
    let mut trail = vec![Trail::Pin; subsets * cells];
    for subset in 1..subsets {
        let (parts, rest) = cost.split_at_mut(subset * cells);
        let cost = &mut rest[..cells];
        let trail = &mut trail[subset * cells..][..cells];
        if subset.is_power_of_two() {
            cost[home[subset.trailing_zeros() as usize]] = 0;
        } else {
            // Each split once: the part that holds the subset's lowest point.
            let lowest = 1 << subset.trailing_zeros();
            let mut part = (subset - 1) & subset;
            while part != 0 {
                if part & lowest != 0 {
                    let one = &parts[part * cells..][..cells];
                    let other = &parts[(subset ^ part) * cells..][..cells];
                    for cell in 0..cells {
                        let joined = one[cell] + other[cell];
                        if joined < cost[cell] {
                            cost[cell] = joined;
                            trail[cell] = Trail::Join(part as u32);
                        }
                    }
                    *steps += cells as u64;
                }
                part = (part - 1) & subset;
            }
        }
        // The distance transform: along each row both ways, then each column.
        let mut step = |from: usize, to: usize, gap: i128| {
            let reached = cost[from] + gap;
            if reached < cost[to] {
                cost[to] = reached;
                trail[to] = Trail::Step(from as u32);
            }
        };
        for row in 0..rows {
            let first = row * columns;
            for column in 1..columns {
                let gap = grid.xs[column] - grid.xs[column - 1];
                step(first + column - 1, first + column, gap);
            }
            for column in (1..columns).rev() {
                let gap = grid.xs[column] - grid.xs[column - 1];
                step(first + column, first + column - 1, gap);
            }
        }
        for column in 0..columns {
            for row in 1..rows {
                let gap = grid.ys[row] - grid.ys[row - 1];
                step((row - 1) * columns + column, row * columns + column, gap);
            }
            for row in (1..rows).rev() {
                let gap = grid.ys[row] - grid.ys[row - 1];
                step(row * columns + column, (row - 1) * columns + column, gap);
            }
        }
        *steps += 4 * cells as u64;
    }

    // Walk the trails back from the root. A run of steps is a shortest path,
    // or the tree could be shortened, so it is one edge between its ends.
    let mut links: Vec<(usize, usize)> = Vec::new();
    let mut pending = vec![(subsets - 1, root)];
    while let Some((subset, from)) = pending.pop() {
        let mut cell = from;
        let end = loop {
            match trail[subset * cells + cell] {
                Trail::Step(previous) => cell = previous as usize,
                end => break end,
            }
        };
        if cell != from {
            links.push((from, cell));
        }
        if let Trail::Join(part) = end {
            pending.push((part as usize, cell));
            pending.push((subset ^ part as usize, cell));
        }
    }
    let mut nodes = pins.to_vec();
    let mut node_of = vec![usize::MAX; cells];
    for (node, &cell) in home.iter().enumerate() {
        node_of[cell] = node;
    }
    let mut node = |cell: usize| {
        if node_of[cell] == usize::MAX {
            node_of[cell] = nodes.len();
            nodes.push(grid.point(cell));
        }
        node_of[cell]
    };
    let edges: Vec<(usize, usize)> = links.iter().map(|&(a, b)| (node(a), node(b))).collect();
    debug_assert_eq!(
        edges
            .iter()
            .map(|&(a, b)| distance(nodes[a], nodes[b]))
            .sum::<i128>(),
        cost[(subsets - 1) * cells + root],
        "the edges of a minimum tree add up to its cost"
    );
    (nodes, edges)
}

/// A minimum spanning tree over all pairs of nodes, by Prim's method.
struct Spanning {
    /// The nodes as they joined the tree, each after its parent.
    order: Vec<usize>,
    parent: Vec<usize>,
    /// The length of the edge to the parent.
    link: Vec<i128>,
    length: i128,
}

impl Spanning {
    fn new(nodes: &[Point], steps: &mut u64) -> Self {
        let count = nodes.len();
        let mut link = vec![i128::MAX; count];
        let mut parent = vec![0; count];
        let mut joined = vec![false; count];
        let mut order = Vec::with_capacity(count);
        let mut length = 0;
        let mut current = 0;
        loop {
            joined[current] = true;
            order.push(current);
            let mut next: Option<usize> = None;
            for other in 0..count {
                if joined[other] {
                    continue;
                }
                let gap = distance(nodes[current], nodes[other]);
                if gap < link[other] {
                    link[other] = gap;
                    parent[other] = current;
                }
                if next.is_none_or(|nearest| link[other] < link[nearest]) {
                    next = Some(other);
                }
            }
            *steps += count as u64;
            let Some(nearest) = next else { break };
            length += link[nearest];
            current = nearest;
        }
        Self {
            order,
            parent,
            link,
            length,
        }
    }

    /// The length of a minimum spanning tree over the nodes and `extra`.
    ///
    /// Such a tree lies within this tree and the edges from `extra` to each
    /// node. Each node, from the leaves up, closes one cycle through `extra`:
    /// its edge to its parent, and `reach`, the longest edge on its path to
    /// `extra` so far. The shorter of the two stays in the tree, and the
    /// longer competes for the parent's path.
    fn length_with(&self, nodes: &[Point], extra: Point, reach: &mut [i128]) -> i128 {
        for (reach, &node) in reach.iter_mut().zip(nodes) {
            *reach = distance(node, extra);
        }
        let mut length = 0;
        for &node in self.order[1..].iter().rev() {
            let (own, up) = (reach[node], self.link[node]);
            length += own.min(up);
            let parent = self.parent[node];
            reach[parent] = reach[parent].min(own.max(up));
        }
        length + reach[self.order[0]]
    }
}

/// The iterated 1-Steiner tree of four or more distinct points, in batches.
fn iterated_one_steiner(pins: &[Point], steps: &mut u64) -> Found {
    let grid = Hanan::new(pins);
    let mut nodes = pins.to_vec();
    let mut tree = Spanning::new(&nodes, steps);
    let mut taken = vec![false; grid.cells()];
    let mut reach = Vec::new();
    let mut gains: Vec<(Reverse<i128>, usize)> = Vec::new();
    for _ in 0..2 * pins.len() {
        taken.fill(false);
        for &node in &nodes {
            taken[grid.cell(node)] = true;
        }
        // Every free grid point that shortens the tree, the best first and
        // row by row among equals.
        gains.clear();
        reach.resize(nodes.len(), 0);
        for cell in (0..grid.cells()).filter(|&cell| !taken[cell]) {
            let gain = tree.length - tree.length_with(&nodes, grid.point(cell), &mut reach);
            *steps += nodes.len() as u64;
            if gain > 0 {
                gains.push((Reverse(gain), cell));
            }
        }
        if gains.is_empty() {
            break;
        }
        gains.sort_unstable();
        let mut added = 0;
        for &(Reverse(gain), cell) in &gains {
            // A point joins the batch if those before it took none of its gain.
            let candidate = grid.point(cell);
            reach.resize(nodes.len(), 0);
            *steps += nodes.len() as u64;
            if tree.length - tree.length_with(&nodes, candidate, &mut reach) < gain {
                continue;
            }
            nodes.push(candidate);
            // An added point with fewer than three branches shortens nothing.
            loop {
                tree = Spanning::new(&nodes, steps);
                let mut degree = vec![0_usize; nodes.len()];
                for &node in &tree.order[1..] {
                    degree[node] += 1;
                    degree[tree.parent[node]] += 1;
                }
                let before = nodes.len();
                let mut node = 0;
                nodes.retain(|_| {
                    node += 1;
                    node <= pins.len() || degree[node - 1] >= 3
                });
                if nodes.len() == before {
                    break;
                }
            }
            added += 1;
            if added == pins.len() {
                break;
            }
        }
    }
    let edges = tree.order[1..]
        .iter()
        .map(|&node| (node, tree.parent[node]))
        .collect();
    (nodes, edges)
}

/// The least entry among the leading slots of a row, as a Fenwick tree.
struct Nearest {
    slots: Vec<Option<(i128, usize)>>,
}

impl Nearest {
    fn offer(&mut self, slot: usize, entry: (i128, usize), steps: &mut u64) {
        let mut at = slot + 1;
        while at <= self.slots.len() {
            let held = &mut self.slots[at - 1];
            if held.is_none_or(|held| entry < held) {
                *held = Some(entry);
            }
            at += 1 << at.trailing_zeros();
            *steps += 1;
        }
    }

    /// The least entry offered to the first `count` slots.
    fn least(&self, count: usize, steps: &mut u64) -> Option<(i128, usize)> {
        let mut least: Option<(i128, usize)> = None;
        let mut at = count;
        while at > 0 {
            if let Some(held) = self.slots[at - 1] {
                if least.is_none_or(|least| held < least) {
                    least = Some(held);
                }
            }
            at -= 1 << at.trailing_zeros();
            *steps += 1;
        }
        least
    }
}

/// The edges of a rectilinear minimum spanning tree of distinct points.
///
/// Four sweeps find each point's nearest neighbour in the four wedges to its
/// right; the wedges to its left are those of its neighbours. A sweep turns
/// the plane so that its wedge is `dx >= 0, dy >= dx`, where the distance is
/// the difference of `x + y`. It visits the points by descending `x` and asks
/// for the least `x + y` among the points already seen whose `y - x` is no
/// less. So that the eight wedges partition the plane, the wedges of the even
/// sweeps leave out the ray `dx = 0` and those of the odd sweeps the ray
/// `dy = dx`.
fn spanning_tree(points: &[Point], steps: &mut u64) -> Vec<(usize, usize)> {
    let count = points.len();
    let mut candidates: Vec<(i128, usize, usize)> = Vec::with_capacity(4 * count);
    let mut order: Vec<usize> = (0..count).collect();
    let mut ranks: Vec<i128> = Vec::with_capacity(count);
    let mut nearest = Nearest { slots: Vec::new() };
    for sweep in 0..4 {
        let turn = |(x, y): Point| match sweep {
            0 => (x, y),
            1 => (y, x),
            2 => (-y, x),
            _ => (x, -y),
        };
        let open_x = sweep % 2 == 0;
        order.sort_unstable_by_key(|&index| Reverse(turn(points[index])));
        ranks.clear();
        ranks.extend(points.iter().map(|&point| {
            let (x, y) = turn(point);
            y - x
        }));
        ranks.sort_unstable();
        ranks.dedup();
        // Slot zero holds the highest `y - x`, so a query is a leading run.
        let slot = |(x, y): Point| {
            ranks.len() - 1 - ranks.binary_search(&(y - x)).expect("a point's rank")
        };
        nearest.slots.clear();
        nearest.slots.resize(ranks.len(), None);
        let mut waiting = 0;
        for &index in &order {
            let (x, y) = turn(points[index]);
            if open_x {
                // Only points strictly to the right are seen.
                while turn(points[order[waiting]]).0 > x {
                    let (seen_x, seen_y) = turn(points[order[waiting]]);
                    let entry = (seen_x + seen_y, order[waiting]);
                    nearest.offer(slot((seen_x, seen_y)), entry, steps);
                    waiting += 1;
                }
            }
            let slots = slot((x, y)) + usize::from(open_x);
            if let Some((sum, other)) = nearest.least(slots, steps) {
                candidates.push((sum - (x + y), index.min(other), index.max(other)));
            }
            if !open_x {
                nearest.offer(slot((x, y)), (x + y, index), steps);
            }
        }
    }
    candidates.sort_unstable();
    candidates.dedup();
    // Kruskal: the shortest edge between two groups joins them.
    let mut group: Vec<usize> = (0..count).collect();
    fn find(group: &mut [usize], mut node: usize) -> usize {
        while group[node] != node {
            group[node] = group[group[node]];
            node = group[node];
        }
        node
    }
    let mut edges = Vec::with_capacity(count.saturating_sub(1));
    for &(_, a, b) in &candidates {
        let (group_a, group_b) = (find(&mut group, a), find(&mut group, b));
        if group_a != group_b {
            group[group_a] = group_b;
            edges.push((a, b));
        }
        *steps += 1;
    }
    debug_assert_eq!(edges.len() + 1, count, "the wedge graph is connected");
    edges
}
