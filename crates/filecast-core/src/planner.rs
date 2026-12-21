use bitflags::bitflags;
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};

/// Maximum hops allowed in a planned conversion route. Longer chains are slow and lossy.
pub const MAX_STEPS: usize = 3;

bitflags! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
    pub struct EdgeFlags: u16 {
        /// Edge may only be taken as a standalone 1-hop conversion.
        const DIRECT_ONLY        = 1 << 0;
        /// Source of the overall route must be a raster image (e.g., tracing).
        const IMAGE_SOURCES_ONLY = 1 << 1;
        /// Extracts every frame of a video/animation.
        const FRAME_SEQUENCE     = 1 << 2;
        /// Writes metadata changes only (self-edge `fmt -> fmt`).
        const METADATA_ONLY      = 1 << 3;
        /// Optical character recognition step.
        const OCR                = 1 << 4;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversionEdge {
    pub from: &'static str,
    pub to: &'static str,
    pub cost: u16,
    pub flags: EdgeFlags,
}

impl ConversionEdge {
    pub const fn new(from: &'static str, to: &'static str, cost: u16) -> Self {
        Self {
            from,
            to,
            cost,
            flags: EdgeFlags::empty(),
        }
    }

    pub const fn with_flags(
        from: &'static str,
        to: &'static str,
        cost: u16,
        flags: EdgeFlags,
    ) -> Self {
        Self {
            from,
            to,
            cost,
            flags,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteStep {
    pub engine_id: String,
    pub from: String,
    pub to: String,
    pub edge_cost: u16,
    pub total_step_cost: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    pub steps: Vec<RouteStep>,
    pub total_cost: u32,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct PlanRequest {
    pub source_is_image: bool,
    pub metadata_only: bool,
    pub frame_sequence: bool,
}

#[derive(Debug, Clone)]
struct GraphEdge {
    engine_id: String,
    from: String,
    to: String,
    base_cost: u16,
    step_cost: u32,
    flags: EdgeFlags,
}

#[derive(Debug, Clone, Eq, PartialEq)]
struct HeapState {
    cost: u32,
    steps: usize,
    node: String,
    path: Vec<RouteStep>,
}

impl Ord for HeapState {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .cost
            .cmp(&self.cost)
            .then_with(|| other.steps.cmp(&self.steps))
    }
}

impl PartialOrd for HeapState {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Weighted graph route planner over available converters using bounded Dijkstra search.
pub struct RoutePlanner {
    edges_from: HashMap<String, Vec<GraphEdge>>,
}

impl RoutePlanner {
    /// Builds a planner from `(engine_id, edges)` pairs and a user engine priority order.
    ///
    /// Priority adds a small tie-breaker penalty (`0..=9`) so preferred engines win ties
    /// without forcing longer multi-hop routes.
    pub fn new<'a, I>(engines: I, priority: &[String]) -> Self
    where
        I: IntoIterator<Item = (&'a str, &'a [ConversionEdge])>,
    {
        let rank: HashMap<&str, u32> = priority
            .iter()
            .enumerate()
            .map(|(i, id)| (id.as_str(), (i as u32).min(9)))
            .collect();

        let mut edges_from: HashMap<String, Vec<GraphEdge>> = HashMap::new();
        for (engine_id, edges) in engines {
            let penalty = rank.get(engine_id).copied().unwrap_or(9);
            for edge in edges {
                let from = edge.from.to_ascii_lowercase();
                let to = edge.to.to_ascii_lowercase();
                edges_from
                    .entry(from.clone())
                    .or_default()
                    .push(GraphEdge {
                        engine_id: engine_id.to_string(),
                        from,
                        to,
                        base_cost: edge.cost,
                        step_cost: u32::from(edge.cost) + penalty,
                        flags: edge.flags,
                    });
            }
        }

        Self { edges_from }
    }

    pub fn plan(&self, from: &str, to: &str, req: PlanRequest) -> Option<Route> {
        let from = from.to_ascii_lowercase();
        let to = to.to_ascii_lowercase();

        if req.metadata_only {
            if from != to {
                return None;
            }
            let best = self
                .edges_from
                .get(&from)?
                .iter()
                .filter(|e| e.to == to && e.flags.contains(EdgeFlags::METADATA_ONLY))
                .min_by_key(|e| e.step_cost)?;
            return Some(Route {
                steps: vec![RouteStep {
                    engine_id: best.engine_id.clone(),
                    from: best.from.clone(),
                    to: best.to.clone(),
                    edge_cost: best.base_cost,
                    total_step_cost: best.step_cost,
                }],
                total_cost: best.step_cost,
            });
        }

        if req.frame_sequence {
            let best = self
                .edges_from
                .get(&from)?
                .iter()
                .filter(|e| e.to == to && e.flags.contains(EdgeFlags::FRAME_SEQUENCE))
                .min_by_key(|e| e.step_cost)?;
            return Some(Route {
                steps: vec![RouteStep {
                    engine_id: best.engine_id.clone(),
                    from: best.from.clone(),
                    to: best.to.clone(),
                    edge_cost: best.base_cost,
                    total_step_cost: best.step_cost,
                }],
                total_cost: best.step_cost,
            });
        }

        let mut heap = BinaryHeap::new();
        // Best cost seen per (format, hop_count) so a slightly pricier shorter path can still
        // unlock a route within MAX_STEPS.
        let mut best_cost: HashMap<(String, usize), u32> = HashMap::new();

        heap.push(HeapState {
            cost: 0,
            steps: 0,
            node: from.clone(),
            path: Vec::new(),
        });
        best_cost.insert((from.clone(), 0), 0);

        while let Some(state) = heap.pop() {
            if state.steps > 0 && state.node == to {
                return Some(Route {
                    steps: state.path,
                    total_cost: state.cost,
                });
            }
            if state.steps >= MAX_STEPS {
                continue;
            }
            if let Some(&seen) = best_cost.get(&(state.node.clone(), state.steps))
                && state.cost > seen
            {
                continue;
            }

            let Some(outgoing) = self.edges_from.get(&state.node) else {
                continue;
            };

            for edge in outgoing {
                // Skip special opt-in edges during normal planning.
                if edge.flags.intersects(
                    EdgeFlags::METADATA_ONLY | EdgeFlags::FRAME_SEQUENCE | EdgeFlags::OCR,
                ) {
                    continue;
                }
                if edge.flags.contains(EdgeFlags::IMAGE_SOURCES_ONLY) && !req.source_is_image {
                    continue;
                }
                if edge.flags.contains(EdgeFlags::DIRECT_ONLY)
                    && (state.steps != 0 || edge.to != to)
                {
                    continue;
                }
                // Allow explicit 1-hop self-edges (e.g., `pdf -> pdf` compression), while preventing
                // loops through already-visited formats on multi-hop routes.
                let is_requested_self_edge = state.steps == 0 && from == to && edge.to == to;
                if !is_requested_self_edge
                    && (edge.to == from
                        || state.path.iter().any(|s| s.from == edge.to || s.to == edge.to))
                {
                    continue;
                }

                let next_steps = state.steps + 1;
                let next_cost = state.cost + edge.step_cost;
                let key = (edge.to.clone(), next_steps);
                if best_cost.get(&key).is_some_and(|&prev| prev <= next_cost) {
                    continue;
                }
                best_cost.insert(key, next_cost);

                let mut next_path = state.path.clone();
                next_path.push(RouteStep {
                    engine_id: edge.engine_id.clone(),
                    from: edge.from.clone(),
                    to: edge.to.clone(),
                    edge_cost: edge.base_cost,
                    total_step_cost: edge.step_cost,
                });

                heap.push(HeapState {
                    cost: next_cost,
                    steps: next_steps,
                    node: edge.to.clone(),
                    path: next_path,
                });
            }
        }

        None
    }

    /// Returns all directly or indirectly reachable target formats from `from` (up to `MAX_STEPS`).
    pub fn reachable_targets(&self, from: &str, req: PlanRequest) -> Vec<String> {
        let mut seen = std::collections::BTreeSet::new();
        let all_targets: std::collections::BTreeSet<&str> = self
            .edges_from
            .values()
            .flat_map(|edges| edges.iter().map(|e| e.to.as_str()))
            .collect();

        for target in all_targets {
            if target != from && self.plan(from, target, req).is_some() {
                seen.insert(target.to_string());
            }
        }
        seen.into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_multi_hop_route_and_enforces_max_steps() {
        let a_edges = [ConversionEdge::new("a", "b", 10)];
        let b_edges = [ConversionEdge::new("b", "c", 10)];
        let c_edges = [ConversionEdge::new("c", "d", 10)];
        let d_edges = [ConversionEdge::new("d", "e", 10)];

        let planner = RoutePlanner::new(
            [
                ("e1", &a_edges[..]),
                ("e2", &b_edges[..]),
                ("e3", &c_edges[..]),
                ("e4", &d_edges[..]),
            ],
            &[],
        );

        let three_hop = planner.plan("a", "d", PlanRequest::default()).unwrap();
        assert_eq!(three_hop.steps.len(), 3);
        assert!(planner.plan("a", "e", PlanRequest::default()).is_none());
    }

    #[test]
    fn priority_breaks_ties_without_picking_longer_route() {
        let fast = [ConversionEdge::new("png", "webp", 10)];
        let slow = [ConversionEdge::new("png", "webp", 10)];
        let planner = RoutePlanner::new(
            [("magick", &fast[..]), ("image-rs", &slow[..])],
            &["image-rs".into(), "magick".into()],
        );

        let route = planner.plan("png", "webp", PlanRequest::default()).unwrap();
        assert_eq!(route.steps[0].engine_id, "image-rs");
    }

    #[test]
    fn direct_only_and_image_sources_only_are_enforced() {
        let direct = [ConversionEdge::with_flags(
            "pdf",
            "pptx",
            10,
            EdgeFlags::DIRECT_ONLY,
        )];
        let next = [ConversionEdge::new("pptx", "png", 10)];
        let trace = [ConversionEdge::with_flags(
            "png",
            "svg",
            10,
            EdgeFlags::IMAGE_SOURCES_ONLY,
        )];

        let planner = RoutePlanner::new(
            [
                ("slides", &direct[..]),
                ("office", &next[..]),
                ("tracer", &trace[..]),
            ],
            &[],
        );

        assert!(planner.plan("pdf", "pptx", PlanRequest::default()).is_some());
        assert!(planner.plan("pdf", "png", PlanRequest::default()).is_none());
        assert!(planner.plan("png", "svg", PlanRequest::default()).is_none());
        assert!(
            planner
                .plan(
                    "png",
                    "svg",
                    PlanRequest {
                        source_is_image: true,
                        ..Default::default()
                    }
                )
                .is_some()
        );
    }

    #[test]
    fn metadata_edge_requires_opt_in_and_same_format() {
        let edges = [ConversionEdge::with_flags(
            "jpg",
            "jpg",
            1,
            EdgeFlags::METADATA_ONLY,
        )];
        let planner = RoutePlanner::new([("meta", &edges[..])], &[]);

        assert!(planner.plan("jpg", "jpg", PlanRequest::default()).is_none());
        assert!(
            planner
                .plan(
                    "jpg",
                    "jpg",
                    PlanRequest {
                        metadata_only: true,
                        ..Default::default()
                    }
                )
                .is_some()
        );
    }
}
