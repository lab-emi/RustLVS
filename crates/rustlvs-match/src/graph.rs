use crate::{Budget, Prepared};
use rusteda_compute::device::{
    DeviceChoice, DeviceDecision, PrecisionClass, TaskKind, WorkloadProfile, select_device,
};
use rusteda_compute::linalg::wl1_color_refinement;
use rustlvs_netlist::{DeviceKind, Error, ResourceLimits, Result, Setup, Subckt, debit};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

/// Minimum graph vertex count (per side) before attempting GPU-assisted CSR 1-WL shattering.
pub(crate) const GPU_WL1_MIN_VERTS: usize = 4096;

pub(crate) type Color = usize;
type Edge = (usize, usize);

#[derive(Eq, Ord, PartialEq, PartialOrd)]
enum Label<'a> {
    Net(Vec<&'a str>, Vec<&'a str>),
    Device(DeviceKind, &'a str, Option<usize>),
}

struct Palette<K>(BTreeMap<K, usize>);

impl<K: Ord> Palette<K> {
    fn new() -> Self {
        Self(BTreeMap::new())
    }

    fn color(&mut self, value: K) -> Color {
        let next = self.0.len();
        *self.0.entry(value).or_insert(next)
    }
}

pub(crate) struct Graph<'a> {
    pub cell: &'a Subckt,
    pub edges: Vec<Vec<Edge>>,
}

impl<'a> Graph<'a> {
    fn new(cell: &'a Subckt, setup: &'a Setup, roles: &mut Palette<&'a str>) -> Self {
        let mut edges = vec![Vec::new(); cell.nets.len() + cell.devices.len()];
        for (index, device) in cell.devices.iter().enumerate() {
            let from = cell.nets.len() + index;
            for pin in &device.pins {
                let role = roles.color(setup.role(device.kind, &device.class, &pin.role));
                edges[from].push((pin.net, role));
                edges[pin.net].push((from, role));
            }
        }
        for adjacency in &mut edges {
            adjacency.sort_unstable();
        }
        Self { cell, edges }
    }

    fn labels(&self, shapes: &BTreeMap<String, usize>) -> Vec<Label<'_>> {
        let mut ports = vec![Vec::new(); self.cell.nets.len()];
        for port in &self.cell.ports {
            ports[port.net].push(port.name.as_str());
        }
        let mut labels: Vec<_> = ports
            .into_iter()
            .zip(&self.cell.nets)
            .map(|(mut ports, net)| {
                ports.sort_unstable();
                let globals = net
                    .globals
                    .iter()
                    .map(String::as_str)
                    .filter(|name| !ports.contains(name))
                    .collect();
                Label::Net(ports, globals)
            })
            .collect();
        labels.extend(self.cell.devices.iter().map(|device| {
            if device.kind == DeviceKind::SubcktInst {
                Label::Device(device.kind, "", shapes.get(&device.class).copied())
            } else {
                Label::Device(device.kind, &device.class, None)
            }
        }));
        labels
    }

    fn roles(&self, at: usize, neighbor: usize) -> impl Iterator<Item = usize> + '_ {
        let edges = &self.edges[at];
        let first = edges.partition_point(|edge| edge.0 < neighbor);
        edges[first..]
            .iter()
            .take_while(move |edge| edge.0 == neighbor)
            .map(|edge| edge.1)
    }
}

pub(crate) struct GraphPair<'a> {
    pub left: Graph<'a>,
    pub right: Graph<'a>,
    pub colors: [Vec<Color>; 2],
    hints: [Vec<Color>; 2],
    work: usize,
}

impl<'a> GraphPair<'a> {
    pub fn new(
        layout: &'a Prepared,
        schematic: &'a Prepared,
        a: &'a Subckt,
        b: &'a Subckt,
        setup: &'a Setup,
    ) -> Self {
        let mut roles = Palette::new();
        let left = Graph::new(a, setup, &mut roles);
        let right = Graph::new(b, setup, &mut roles);
        let mut labels = Palette::new();
        let colors = [left.labels(&layout.shapes), right.labels(&schematic.shapes)]
            .map(|side| side.into_iter().map(|label| labels.color(label)).collect());
        let work = left
            .edges
            .iter()
            .chain(&right.edges)
            .map(|edges| 1 + edges.len())
            .sum();
        Self {
            left,
            right,
            colors,
            hints: Default::default(),
            work,
        }
    }

    /// The topology colors are strict invariants. Geometry colors order candidates because a valid
    /// toleranced match can straddle a bucket boundary.
    pub fn refine(
        &mut self,
        setup: &Setup,
        budget: &mut Budget<'_>,
        device: DeviceChoice,
        cpu_threads: usize,
    ) -> Result<(bool, Option<DeviceDecision>)> {
        if !balanced(&self.colors) {
            return Ok((false, None));
        }
        let mut stable = self.singleton();
        let mut gpu_decision: Option<DeviceDecision> = None;
        let mut iters_used = 0usize;
        let mut gpu_stabilized = false;

        let n_verts = self.left.edges.len();
        if !stable
            && n_verts >= GPU_WL1_MIN_VERTS
            && n_verts == self.right.edges.len()
            && budget.limits.max_wl_iters > 0
        {
            let total_edges: usize = self
                .left
                .edges
                .iter()
                .chain(&self.right.edges)
                .map(Vec::len)
                .sum();
            let profile = wl1_workload_profile(
                n_verts,
                total_edges,
                budget.limits.max_wl_iters.min(8),
                cpu_threads,
            );
            let decision = select_device(device, &profile)
                .map_err(|err| Error::new("compute_device", err.to_string()))?;
            let use_gpu = decision.uses_gpu();
            gpu_decision = Some(decision);

            if use_gpu
                && n_verts.saturating_mul(2) <= u32::MAX as usize
                && total_edges <= u32::MAX as usize
            {
                let (adj_ptr, adj_nbr, adj_role) = self.build_union_csr(total_edges);
                let mut init_colors = vec![0u64; n_verts * 2];
                while !stable && iters_used < budget.limits.max_wl_iters {
                    debit(
                        &mut budget.wl_work,
                        self.work,
                        budget.limits.max_wl_work,
                        "max_wl_work",
                    )?;
                    let batch_rounds = (budget.limits.max_wl_iters - iters_used).min(16);
                    for (i, &c) in self.colors[0].iter().enumerate() {
                        init_colors[i] = c as u64 + 1;
                    }
                    for (i, &c) in self.colors[1].iter().enumerate() {
                        init_colors[n_verts + i] = c as u64 + 1;
                    }
                    let hashed = match wl1_color_refinement(
                        &adj_ptr,
                        &adj_nbr,
                        &adj_role,
                        &init_colors,
                        batch_rounds,
                        true,
                    ) {
                        Ok(h) => h,
                        Err(_) if device.allows_cpu_fallback() => {
                            if let Some(ref mut dec) = gpu_decision {
                                dec.selected = rusteda_compute::BackendKind::Cpu;
                                dec.reason = "gpu_runtime_fallback_to_cpu".into();
                            }
                            break;
                        }
                        Err(err) => return Err(Error::new("compute_gpu", err.to_string())),
                    };
                    let old_count = count_colors(&self.colors);
                    let mut keyed: Vec<(Color, u64, usize)> = Vec::with_capacity(n_verts * 2);
                    for (i, &c) in self.colors[0].iter().enumerate() {
                        keyed.push((c, hashed[i], i));
                    }
                    for (i, &c) in self.colors[1].iter().enumerate() {
                        keyed.push((c, hashed[n_verts + i], n_verts + i));
                    }
                    keyed.sort_unstable_by_key(|&(c, h, _)| (c, h));
                    let mut next_left = vec![0usize; n_verts];
                    let mut next_right = vec![0usize; n_verts];
                    let mut color_id = 0usize;
                    let mut prev_key = (keyed[0].0, keyed[0].1);
                    for &(c, h, idx) in &keyed {
                        if (c, h) != prev_key {
                            color_id += 1;
                            prev_key = (c, h);
                        }
                        if idx < n_verts {
                            next_left[idx] = color_id;
                        } else {
                            next_right[idx - n_verts] = color_id;
                        }
                    }
                    let next = [next_left, next_right];
                    let new_count = color_id + 1;
                    self.colors = next;
                    iters_used += batch_rounds;
                    if !balanced(&self.colors) {
                        return Ok((false, gpu_decision));
                    }
                    if self.singleton() {
                        stable = true;
                        break;
                    }
                    if new_count == old_count {
                        gpu_stabilized = true;
                        break;
                    }
                }
            }
        }

        let remaining_iters = if !stable && gpu_stabilized {
            budget.limits.max_wl_iters.saturating_sub(iters_used).max(1)
        } else {
            budget.limits.max_wl_iters.saturating_sub(iters_used)
        };
        for _ in 0..remaining_iters {
            if stable {
                break;
            }
            debit(
                &mut budget.wl_work,
                self.work,
                budget.limits.max_wl_work,
                "max_wl_work",
            )?;
            let next = self.step(&self.colors);
            stable = count_colors(&next) == count_colors(&self.colors);
            self.colors = next;
            if !balanced(&self.colors) {
                return Ok((false, gpu_decision));
            }
            stable |= self.singleton();
        }
        if !stable {
            return Err(Error::limit("max_wl_iters"));
        }
        if !self.singleton() {
            self.pair_refinement(budget)?;
            if !balanced(&self.colors) {
                return Ok((false, gpu_decision));
            }
            if !self.singleton() {
                let mut palette = Palette::new();
                let left = geometry_seeds(&self.left, &self.colors[0], setup, &mut palette);
                let right = geometry_seeds(&self.right, &self.colors[1], setup, &mut palette);
                self.hints = [left, right];
                // Iterate the numeric hint partition without rejecting any tolerance-overlapping
                // class. The exact proof still considers every admissible topology candidate.
                for _ in 0..budget.limits.max_wl_iters.min(8) {
                    debit(
                        &mut budget.wl_work,
                        self.work,
                        budget.limits.max_wl_work,
                        "max_wl_work",
                    )?;
                    let next = self.step(&self.hints);
                    let stable = count_colors(&next) == count_colors(&self.hints);
                    self.hints = next;
                    if stable {
                        break;
                    }
                }
            }
        }
        Ok((true, gpu_decision))
    }

    fn build_union_csr(&self, total_edges: usize) -> (Vec<u32>, Vec<u32>, Vec<u32>) {
        let n = self.left.edges.len();
        let mut adj_ptr = Vec::with_capacity(2 * n + 1);
        let mut adj_nbr = Vec::with_capacity(total_edges);
        let mut adj_role = Vec::with_capacity(total_edges);
        adj_ptr.push(0u32);
        for edges in &self.left.edges {
            for &(nb, role) in edges {
                adj_nbr.push(nb as u32);
                adj_role.push(role as u32);
            }
            adj_ptr.push(adj_nbr.len() as u32);
        }
        let offset = n as u32;
        for edges in &self.right.edges {
            for &(nb, role) in edges {
                adj_nbr.push(offset + nb as u32);
                adj_role.push(role as u32);
            }
            adj_ptr.push(adj_nbr.len() as u32);
        }
        (adj_ptr, adj_nbr, adj_role)
    }

    fn singleton(&self) -> bool {
        count_colors(&self.colors) == self.left.edges.len()
    }

    fn step(&self, colors: &[Vec<Color>; 2]) -> [Vec<Color>; 2] {
        let mut palette = Palette::new();
        let [a, b] = colors;
        [(&self.left, a), (&self.right, b)].map(|(graph, colors)| {
            graph
                .edges
                .iter()
                .enumerate()
                .map(|(at, edges)| {
                    let mut neighborhood: Vec<_> = edges
                        .iter()
                        .map(|&(neighbor, role)| (role, colors[neighbor]))
                        .collect();
                    neighborhood.sort_unstable();
                    palette.color((colors[at], neighborhood))
                })
                .collect()
        })
    }

    fn pair_refinement(&mut self, budget: &mut Budget<'_>) -> Result<()> {
        let counts = counts(&self.colors[0], count_colors(&self.colors));
        let active = self.colors.each_ref().map(|colors| {
            colors
                .iter()
                .enumerate()
                .filter(|&(_, color)| counts[*color] > 1)
                .map(|(at, _)| at)
                .collect::<Vec<_>>()
        });
        let n = active[0].len();
        if n == 0 || n > budget.limits.max_pair_nodes.min(96) {
            return Ok(());
        }
        // Fixed vertices contribute their role and color to each active vertex. The full ordered
        // pair refinement uses the remaining subgraph, with these fixed boundary labels.
        let mut boundary_palette = Palette::new();
        let graph = [&self.left, &self.right];
        let boundaries: [Vec<_>; 2] = std::array::from_fn(|side| {
            active[side]
                .iter()
                .map(|&at| {
                    let colors = &self.colors[side];
                    let mut neighborhood: Vec<_> = graph[side].edges[at]
                        .iter()
                        .filter(|&&(to, _)| counts[colors[to]] == 1)
                        .map(|&(to, role)| (colors[to], role))
                        .collect();
                    neighborhood.sort_unstable();
                    boundary_palette.color((colors[at], neighborhood))
                })
                .collect()
        });
        let mut palette = Palette::new();
        let mut pairs: [Vec<Color>; 2] = std::array::from_fn(|side| {
            let mut matrix = Vec::with_capacity(n * n);
            for (i, &a) in active[side].iter().enumerate() {
                for (j, &b) in active[side].iter().enumerate() {
                    matrix.push(palette.color((
                        boundaries[side][i],
                        boundaries[side][j],
                        i == j,
                        graph[side].roles(a, b).collect::<Vec<_>>(),
                    )));
                }
            }
            matrix
        });
        let mut stable = false;
        for _ in 0..budget.limits.max_wl_iters {
            debit(
                &mut budget.pair_work,
                2 * n * n * n,
                budget.limits.max_pair_work,
                "max_pair_work",
            )?;
            let mut palette = Palette::new();
            let next = pairs.each_ref().map(|old| {
                let mut matrix = Vec::with_capacity(n * n);
                let mut neighbors = Vec::with_capacity(n);
                for i in 0..n {
                    for j in 0..n {
                        neighbors.extend((0..n).map(|k| (old[i * n + k], old[k * n + j])));
                        neighbors.sort_unstable();
                        matrix.push(palette.color((old[i * n + j], neighbors.clone())));
                        neighbors.clear();
                    }
                }
                matrix
            });
            stable = count_colors(&pairs) == count_colors(&next);
            pairs = next;
            if stable {
                break;
            }
        }
        if !stable {
            return Err(Error::limit("max_wl_iters"));
        }
        let mut palette = Palette::new();
        for (side, colors) in self.colors.iter_mut().enumerate() {
            let mut diagonal = active[side].iter().enumerate().peekable();
            for (at, color) in colors.iter_mut().enumerate() {
                let pair = diagonal
                    .next_if(|&(_, candidate)| *candidate == at)
                    .map(|(index, _)| pairs[side][index * n + index]);
                *color = palette.color((*color, pair));
            }
        }
        Ok(())
    }

    pub fn solve(
        &self,
        budget: &mut Budget<'_>,
        admissible: impl Fn(usize, usize) -> bool,
        complete: impl Fn(&[usize]) -> bool,
    ) -> Result<Option<Vec<usize>>> {
        let n = self.left.edges.len();
        let colors = count_colors(&self.colors);
        let mut domains = vec![Vec::new(); colors];
        for (at, &color) in self.colors[1].iter().enumerate() {
            domains[color].push(at);
        }
        let [left_hints, right_hints] = &self.hints;
        if !right_hints.is_empty() {
            for domain in &mut domains {
                domain.sort_by_key(|&at| (right_hints[at], at));
            }
        }
        let mut available = Vec::with_capacity(domains.len());
        let mut rank = vec![0; n];
        for domain in &domains {
            available.push(if domain.len() > 1 {
                (0..domain.len()).collect()
            } else {
                BTreeSet::new()
            });
            for (index, &vertex) in domain.iter().enumerate() {
                rank[vertex] = index;
            }
        }
        let mut map = vec![usize::MAX; n];
        let mut inverse = map.clone();
        let mut free = Vec::new();
        for (from, &color) in self.colors[0].iter().enumerate() {
            if let [to] = domains[color].as_slice() {
                if !admissible(from, *to) {
                    return Ok(None);
                }
                map[from] = *to;
                inverse[*to] = from;
            } else {
                free.push(from);
            }
        }
        if free.is_empty() {
            return Ok((self.exact(&map) && complete(&map)).then_some(map));
        }
        // Check the forced part once and prefer low-cardinality vertices near fixed boundaries.
        for (from, &to) in map.iter().enumerate() {
            if to != usize::MAX && !self.compatible(from, to, &map, &inverse, budget)? {
                return Ok(None);
            }
        }
        // Build a deterministic connected-frontier search order so short cycles
        // (such as symmetric multi-transistor replica stacks and SRAM bitcells)
        // propagate immediately after their first free endpoint is assigned.
        let mut ordered = vec![false; n];
        let mut adj_ordered = vec![0usize; n];
        for (from, &to) in map.iter().enumerate() {
            if to != usize::MAX {
                ordered[from] = true;
                for &(nb, _) in &self.left.edges[from] {
                    adj_ordered[nb] += 1;
                }
            }
        }
        let mut remaining = std::mem::take(&mut free);
        let mut last_picked = None::<usize>;
        while !remaining.is_empty() {
            let best_idx = (0..remaining.len())
                .min_by_key(|&idx| {
                    let at = remaining[idx];
                    let dom = domains[self.colors[0][at]].len();
                    let touches_last = last_picked
                        .is_some_and(|prev| self.left.edges[prev].iter().any(|&(nb, _)| nb == at));
                    let has_adj = adj_ordered[at] > 0;
                    let unord_deg = self.left.edges[at]
                        .iter()
                        .filter(|&&(nb, _)| !ordered[nb])
                        .count();
                    (
                        !touches_last,
                        !has_adj,
                        if touches_last || has_adj {
                            std::cmp::min(unord_deg, 1)
                        } else {
                            1
                        },
                        dom,
                        std::cmp::Reverse(adj_ordered[at]),
                        std::cmp::Reverse(self.left.edges[at].len()),
                        at,
                    )
                })
                .unwrap_or(0);
            let picked = remaining.swap_remove(best_idx);
            ordered[picked] = true;
            for &(nb, _) in &self.left.edges[picked] {
                adj_ordered[nb] += 1;
            }
            free.push(picked);
            last_picked = Some(picked);
        }
        let choices = |from: usize| {
            let domain = &domains[self.colors[0][from]];
            let preferred = left_hints.get(from).map_or(0..0, |hint| {
                let lo = domain.partition_point(|&to| right_hints[to] < *hint);
                let hi = domain.partition_point(|&to| right_hints[to] <= *hint);
                lo..hi
            });
            Candidate {
                ranges: [
                    preferred.clone(),
                    0..preferred.start,
                    preferred.end..domain.len(),
                ],
            }
        };
        let mut stack = vec![choices(free[0])];
        while !stack.is_empty() {
            let depth = stack.len() - 1;
            let frame = &mut stack[depth];
            let from = free[depth];
            let color = self.colors[0][from];
            let domain = &domains[color];
            let unused = &mut available[color];
            if map[from] != usize::MAX {
                inverse[map[from]] = usize::MAX;
                unused.insert(rank[map[from]]);
                map[from] = usize::MAX;
            }
            let mut matched = None;
            while let Some(index) = frame.next(unused) {
                debit(
                    &mut budget.backtracks,
                    1,
                    budget.limits.max_backtracks,
                    "max_backtracks",
                )?;
                let to = domain[index];
                if admissible(from, to) && self.compatible(from, to, &map, &inverse, budget)? {
                    unused.remove(&index);
                    matched = Some(to);
                    break;
                }
            }
            if let Some(to) = matched {
                map[from] = to;
                inverse[to] = from;
                if depth + 1 == free.len() {
                    if self.exact(&map) && complete(&map) {
                        return Ok(Some(map));
                    }
                } else {
                    stack.push(choices(free[depth + 1]));
                }
            } else {
                stack.pop();
            }
        }
        Ok(None)
    }

    fn exact(&self, map: &[usize]) -> bool {
        self.left.edges.iter().enumerate().all(|(from, edges)| {
            let other = &self.right.edges[map[from]];
            if edges.len() != other.len() {
                return false;
            }
            if edges
                .iter()
                .zip(other)
                .all(|(&(to, role), &actual)| (map[to], role) == actual)
            {
                return true;
            }
            let mut mapped: Vec<_> = edges.iter().map(|&(to, role)| (map[to], role)).collect();
            mapped.sort_unstable();
            mapped == *other
        })
    }

    fn compatible(
        &self,
        a: usize,
        b: usize,
        map: &[usize],
        inverse: &[usize],
        budget: &mut Budget<'_>,
    ) -> Result<bool> {
        let left = &self.left.edges[a];
        let right = &self.right.edges[b];
        if left.len() != right.len() {
            return Ok(false);
        }
        debit(
            &mut budget.wl_work,
            left.len() + right.len(),
            budget.limits.max_wl_work,
            "max_wl_work",
        )?;
        Ok(mapped_edges(&self.left, a, &self.right, b, map)
            && mapped_edges(&self.right, b, &self.left, a, inverse))
    }
}

fn mapped_edges(from: &Graph<'_>, a: usize, to: &Graph<'_>, b: usize, map: &[usize]) -> bool {
    from.edges[a].chunk_by(|a, b| a.0 == b.0).all(|chunk| {
        let neighbor = map[chunk[0].0];
        neighbor == usize::MAX || chunk.iter().map(|edge| edge.1).eq(to.roles(b, neighbor))
    })
}

struct Candidate {
    ranges: [Range<usize>; 3],
}

impl Candidate {
    fn next(&mut self, available: &BTreeSet<usize>) -> Option<usize> {
        for range in &mut self.ranges {
            if let Some(&next) = available.range(range.clone()).next() {
                range.start = next + 1;
                return Some(next);
            }
        }
        None
    }
}

fn count_colors(colors: &[Vec<Color>; 2]) -> usize {
    colors
        .iter()
        .flatten()
        .copied()
        .max()
        .map_or(0, |color| color + 1)
}

fn counts(colors: &[Color], n: usize) -> Vec<usize> {
    let mut counts = vec![0; n];
    for &color in colors {
        counts[color] += 1;
    }
    counts
}

fn balanced(colors: &[Vec<Color>; 2]) -> bool {
    let n = count_colors(colors);
    counts(&colors[0], n) == counts(&colors[1], n)
}

type GeometryKey = (Color, Vec<(&'static str, i64)>);

fn geometry_seeds(
    graph: &Graph<'_>,
    colors: &[Color],
    setup: &Setup,
    palette: &mut Palette<GeometryKey>,
) -> Vec<Color> {
    let net_count = graph.cell.nets.len();
    colors
        .iter()
        .enumerate()
        .map(|(at, &color)| {
            let mut properties = Vec::new();
            if let Some(device) = at
                .checked_sub(net_count)
                .and_then(|id| graph.cell.devices.get(id))
            {
                for key in ["w", "l", "r", "c", "area", "m*nf"] {
                    if let Some(&value) = device.properties.get(key) {
                        let tolerance = setup.tolerances.for_property(key);
                        let bucket = if tolerance == 0.0 || value <= 0.0 {
                            value.to_bits() as i64
                        } else {
                            (value.ln() / tolerance.ln_1p()).round() as i64
                        };
                        properties.push((key, bucket));
                    }
                }
            }
            palette.color((color, properties))
        })
        .collect()
}

pub(crate) fn wl1_workload_profile(
    verts_per_side: usize,
    total_edges: usize,
    rounds: usize,
    cpu_threads: usize,
) -> WorkloadProfile {
    let total_verts = verts_per_side.saturating_mul(2).max(1) as u64;
    let avg_deg = (total_edges as f64) / (total_verts as f64);
    let ws = total_verts
        .saturating_mul(24)
        .saturating_add((total_edges as u64).saturating_mul(8));
    WorkloadProfile {
        task: TaskKind::LvsWl1,
        elements: total_verts,
        parallel_width: total_verts,
        sync_barriers: rounds.max(1) as u64,
        ops_per_elem_barrier: avg_deg * 140.0 + 120.0,
        bytes_per_elem_barrier: avg_deg * 48.0 + 64.0,
        transfer_bytes: ws,
        working_set_bytes: ws,
        precision: PrecisionClass::Int32,
        gpu_kernel_available: cfg!(target_os = "macos"),
        cpu_threads,
        gpu_warm: false,
    }
}

pub(crate) fn check_initial_size(a: &Subckt, b: &Subckt, limits: &ResourceLimits) -> Result<()> {
    for cell in [a, b] {
        if cell.nets.len().saturating_add(cell.devices.len()) > limits.max_nodes {
            return Err(Error::limit("max_nodes").at(&cell.name));
        }
    }
    Ok(())
}
