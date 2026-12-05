//! Bottom-up hierarchical graph isomorphism with exact connectivity and property verification.
#![deny(unsafe_code)]

mod diagnostic;
mod graph;

pub use diagnostic::{Mismatch, MismatchKind, PropertyDelta};
use graph::GraphPair;
use rayon::prelude::*;
use rustlvs_netlist::{
    Circuit, ConnectionIssue, Device, DeviceKind, Error, Hierarchy, ResourceLimits, Result, Setup,
    Subckt, debit, flatten,
};
use rustlvs_reduce::reduce;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Pass,
    Fail,
    Unverified,
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct Statistics {
    pub devices: usize,
    pub nets: usize,
}

#[derive(Debug)]
pub struct Comparison {
    pub verdict: Verdict,
    pub layout: Statistics,
    pub schematic: Statistics,
    pub subcircuits_matched: usize,
    pub mismatches: Vec<Mismatch>,
    pub error: Option<Error>,
}

pub struct Options<'a> {
    pub layout_top: Option<&'a str>,
    pub schematic_top: Option<&'a str>,
    pub flat: bool,
    pub threads: usize,
    pub setup: &'a Setup,
    pub limits: &'a ResourceLimits,
}

pub fn compare(layout: &Circuit, schematic: &Circuit, options: &Options<'_>) -> Comparison {
    let mut result = Comparison {
        verdict: Verdict::Unverified,
        layout: Statistics::default(),
        schematic: Statistics::default(),
        subcircuits_matched: 0,
        mismatches: Vec::new(),
        error: None,
    };
    if let Err(error) = run(layout, schematic, options, &mut result) {
        result.error = Some(error);
    }
    result
}

fn run(
    layout: &Circuit,
    schematic: &Circuit,
    options: &Options<'_>,
    result: &mut Comparison,
) -> Result<()> {
    let (setup, limits) = (options.setup, options.limits);
    let lt = layout.select_top(options.layout_top)?;
    let st = schematic.select_top(options.schematic_top)?;
    if !(1..=256).contains(&options.threads) {
        return Err(Error::new(
            "invalid_threads",
            "thread count must be between 1 and 256",
        ));
    }
    let pool = if options.threads > 1 {
        Some(
            rayon::ThreadPoolBuilder::new()
                .num_threads(options.threads)
                .thread_name(|worker| format!("rustlvs-{worker}"))
                .build()
                .map_err(|error| Error::new("worker_start", error.to_string()))?,
        )
    } else {
        None
    };
    let load_left = || Hierarchy::new(layout, lt, setup, limits);
    let load_right = || Hierarchy::new(schematic, st, setup, limits);
    let (left, right) = if let Some(pool) = &pool {
        let (left, right) = pool.install(|| rayon::join(load_left, load_right));
        (left?, right?)
    } else {
        (load_left()?, load_right()?)
    };
    result.layout = expanded_stats(&left, lt, limits)?;
    result.schematic = expanded_stats(&right, st, limits)?;
    if !left.connections.is_empty() || !right.connections.is_empty() {
        for (side, hierarchy) in [(0, &left), (1, &right)] {
            for connection in &hierarchy.connections {
                let (a, b) = if side == 0 {
                    (connection.cell.as_str(), st)
                } else {
                    (lt, connection.cell.as_str())
                };
                diagnostic::push(
                    &mut result.mismatches,
                    bad_connection(a, b, side, connection),
                    limits.max_diagnostics,
                )?;
            }
        }
        result.verdict = Verdict::Fail;
        return Ok(());
    }

    let (left, right) = if let Some(pool) = &pool {
        let (left, right) = pool.install(|| {
            rayon::join(
                || normalize(left, lt, options),
                || normalize(right, st, options),
            )
        });
        (left?, right?)
    } else {
        (
            normalize(left, lt, options)?,
            normalize(right, st, options)?,
        )
    };
    let mut shapes = BTreeMap::new();
    let left = Prepared::new(left, &mut shapes);
    let right = Prepared::new(right, &mut shapes);
    let mut engine = Engine {
        layout: &left,
        schematic: &right,
        setup,
        budget: Budget {
            limits,
            backtracks: 0,
            wl_work: 0,
            pair_work: 0,
            pairs: 0,
        },
        cache: BTreeMap::new(),
    };
    engine.prove(lt, st)?;
    match &engine.cache[&(lt, st)] {
        Proof::Equivalent(_) => {
            result.subcircuits_matched = engine.matched(lt, st);
            result.verdict = Verdict::Pass;
        }
        Proof::Different(mismatches) => {
            result.subcircuits_matched = engine
                .cache
                .values()
                .filter(|proof| matches!(proof, Proof::Equivalent(_)))
                .count();
            result.mismatches.clone_from(mismatches);
            result.verdict = Verdict::Fail;
        }
    }
    Ok(())
}

fn bad_connection(a: &str, b: &str, side: usize, issue: &ConnectionIssue) -> Mismatch {
    let kind = if issue.macro_instance {
        MismatchKind::MacroInterfaceMismatch
    } else {
        MismatchKind::PortMismatch
    };
    let mut mismatch = Mismatch::new(
        kind,
        a,
        b,
        format!(
            "instance {} of {} has missing ports [{}] and unexpected ports [{}]",
            issue.device,
            issue.class,
            issue.missing.join(", "),
            issue.unexpected.join(", "),
        ),
    );
    mismatch.expected_ports.clone_from(&issue.missing);
    mismatch.actual_ports.clone_from(&issue.unexpected);
    mismatch.pin = issue
        .missing
        .first()
        .or_else(|| issue.unexpected.first())
        .cloned();
    if side == 0 {
        mismatch.layout_device = Some(issue.device.clone());
        mismatch.location = issue.location;
    } else {
        mismatch.schematic_device = Some(issue.device.clone());
        mismatch.schematic_location = issue.location;
    }
    mismatch
}

fn expanded_stats(hierarchy: &Hierarchy, top: &str, limits: &ResourceLimits) -> Result<Statistics> {
    let mut memo: BTreeMap<&str, Statistics> = BTreeMap::new();
    let mut internal = BTreeMap::new();
    for name in &hierarchy.order {
        let cell = &hierarchy.cells[name];
        let mut stats = Statistics {
            devices: 0,
            nets: cell.nets.len(),
        };
        for device in &cell.devices {
            let count = if device.kind == DeviceKind::SubcktInst {
                memo[device.class.as_str()].devices
            } else {
                1
            };
            debit(&mut stats.devices, count, limits.max_devices, "max_devices")?;
            if device.kind == DeviceKind::SubcktInst {
                debit(
                    &mut stats.nets,
                    internal[device.class.as_str()],
                    limits.max_nodes,
                    "max_nodes",
                )?;
            }
        }
        let external: BTreeSet<_> = cell
            .ports
            .iter()
            .map(|port| port.net)
            .chain(
                cell.nets
                    .iter()
                    .enumerate()
                    .filter(|(_, net)| !net.globals.is_empty())
                    .map(|(i, _)| i),
            )
            .collect();
        internal.insert(name.as_str(), stats.nets - external.len());
        memo.insert(name, stats);
    }
    Ok(memo[top])
}

pub(crate) struct Budget<'a> {
    pub limits: &'a ResourceLimits,
    pub backtracks: usize,
    pub wl_work: usize,
    pub pair_work: usize,
    pairs: usize,
}

#[derive(Eq, Ord, PartialEq, PartialOrd)]
struct Shape {
    ports: Vec<String>,
    nets: usize,
    devices: BTreeMap<(DeviceKind, String, Option<usize>, usize), usize>,
}

pub(crate) struct Prepared {
    cells: BTreeMap<String, Subckt>,
    pub shapes: BTreeMap<String, usize>,
    opaque: BTreeSet<String>,
}

struct Normalized {
    cells: Vec<Subckt>,
    opaque: BTreeSet<String>,
}

fn normalize(mut hierarchy: Hierarchy, top: &str, options: &Options<'_>) -> Result<Normalized> {
    if options.flat {
        let flat = flatten(&hierarchy, top, options.limits)?;
        hierarchy
            .cells
            .retain(|name, _| hierarchy.opaque.contains(name));
        hierarchy
            .order
            .retain(|name| hierarchy.opaque.contains(name) && name != top);
        hierarchy.cells.insert(top.to_owned(), flat);
        hierarchy.order.push(top.to_owned());
    }
    let cells: Vec<_> = hierarchy
        .order
        .into_iter()
        .filter_map(|cell| hierarchy.cells.remove(&cell))
        .collect();
    let reduce_cell = |cell: Subckt| reduce(cell, options.setup, options.limits);
    let cells = if options.threads > 1 {
        let ordered: Vec<_> = cells.into_par_iter().map(reduce_cell).collect();
        ordered.into_iter().collect::<Result<_>>()?
    } else {
        cells.into_iter().map(reduce_cell).collect::<Result<_>>()?
    };
    Ok(Normalized {
        cells,
        opaque: hierarchy.opaque,
    })
}

impl Prepared {
    fn new(normalized: Normalized, palette: &mut BTreeMap<Shape, usize>) -> Self {
        let mut prepared = Self {
            cells: BTreeMap::new(),
            shapes: BTreeMap::new(),
            opaque: normalized.opaque,
        };
        for cell in normalized.cells {
            let name = cell.name.clone();
            let mut ports: Vec<_> = cell.ports.iter().map(|port| port.name.clone()).collect();
            if !prepared.opaque.contains(&name) {
                ports.sort_unstable();
            }
            let mut devices = BTreeMap::new();
            for device in &cell.devices {
                let (class, child) = if device.kind == DeviceKind::SubcktInst {
                    (String::new(), prepared.shapes.get(&device.class).copied())
                } else {
                    (device.class.clone(), None)
                };
                *devices
                    .entry((device.kind, class, child, device.pins.len()))
                    .or_insert(0) += 1;
            }
            let next = palette.len();
            let shape = *palette
                .entry(Shape {
                    ports,
                    nets: cell.nets.len(),
                    devices,
                })
                .or_insert(next);
            prepared.shapes.insert(name.clone(), shape);
            prepared.cells.insert(name, cell);
        }
        prepared
    }
}

type CellPair<'a> = (&'a str, &'a str);

enum Proof<'a> {
    Equivalent(BTreeSet<CellPair<'a>>),
    Different(Vec<Mismatch>),
}

struct Engine<'a> {
    layout: &'a Prepared,
    schematic: &'a Prepared,
    setup: &'a Setup,
    budget: Budget<'a>,
    cache: BTreeMap<CellPair<'a>, Proof<'a>>,
}

impl<'a> Engine<'a> {
    fn prove(&mut self, an: &'a str, bn: &'a str) -> Result<()> {
        let pair = (an, bn);
        if self.cache.contains_key(&pair) {
            return Ok(());
        }
        debit(
            &mut self.budget.pairs,
            1,
            self.budget.limits.max_hierarchy_pairs,
            "max_hierarchy_pairs",
        )?;
        let (a, b) = (&self.layout.cells[an], &self.schematic.cells[bn]);
        let limit = self.budget.limits.max_diagnostics;
        let opaque = self.layout.opaque.contains(an) || self.schematic.opaque.contains(bn);
        let ports = diagnostic::ports(a, b, opaque, limit)?;
        if !ports.is_empty() {
            self.cache.insert(pair, Proof::Different(ports));
            return Ok(());
        }
        if self.layout.opaque.contains(an) != self.schematic.opaque.contains(bn) {
            let mut out = Vec::new();
            diagnostic::push(
                &mut out,
                Mismatch::new(
                    MismatchKind::MacroInterfaceMismatch,
                    an,
                    bn,
                    "only one cell is declared opaque",
                ),
                limit,
            )?;
            self.cache.insert(pair, Proof::Different(out));
            return Ok(());
        }

        self.children(a, b)?;
        graph::check_initial_size(a, b, self.budget.limits)?;
        let mut graph = GraphPair::new(self.layout, self.schematic, a, b, self.setup);
        let na = a.nets.len();
        let nb = b.nets.len();
        let allowed = |x: usize, y: usize| {
            if x < na {
                return true;
            }
            let (left, right) = (&a.devices[x - na], &b.devices[y - nb]);
            !left.kind.is_instance()
                || matches!(
                    self.cache.get(&(left.class.as_str(), right.class.as_str())),
                    Some(Proof::Equivalent(_))
                )
        };
        let balanced = graph.refine(self.setup, &mut self.budget)?;
        let mapped = if balanced {
            graph.solve(&mut self.budget, allowed, |_| true)?
        } else {
            None
        };
        if let Some(map) = mapped {
            let exact = |map: &[usize]| {
                a.devices.iter().enumerate().all(|(index, left)| {
                    diagnostic::property_deltas(
                        left,
                        &b.devices[map[na + index] - nb],
                        map,
                        self.setup,
                    )
                    .is_empty()
                })
            };
            let verified_map = if exact(&map) {
                Some(map.clone())
            } else {
                graph.solve(
                    &mut self.budget,
                    |x, y| {
                        allowed(x, y)
                            && (x < na
                                || diagnostic::property_deltas(
                                    &a.devices[x - na],
                                    &b.devices[y - nb],
                                    &[],
                                    self.setup,
                                )
                                .is_empty())
                    },
                    exact,
                )?
            };
            if let Some(map) = verified_map {
                let children = a
                    .devices
                    .iter()
                    .enumerate()
                    .filter(|(_, dev)| dev.kind.is_instance())
                    .map(|(i, dev)| {
                        (
                            dev.class.as_str(),
                            b.devices[map[na + i] - nb].class.as_str(),
                        )
                    })
                    .collect();
                self.cache.insert(pair, Proof::Equivalent(children));
            } else {
                let out = diagnostic::property_mismatches(&graph, &map, self.setup, limit)?;
                self.cache.insert(pair, Proof::Different(out));
            }
        } else {
            let topology_map = if balanced && a.devices.iter().any(|dev| dev.kind.is_instance()) {
                graph.solve(&mut self.budget, |_, _| true, |_| true)?
            } else {
                None
            };
            let mut out = self.explain_children(a, b, topology_map.as_deref())?;
            if out.is_empty() {
                out = diagnostic::topology(&graph, self.setup, limit)?;
            }
            self.cache.insert(pair, Proof::Different(out));
        }
        Ok(())
    }

    fn children(&mut self, a: &'a Subckt, b: &'a Subckt) -> Result<()> {
        let unique = |cell: &'a Subckt| {
            cell.devices
                .iter()
                .filter(|dev| dev.kind.is_instance())
                .map(|dev| (dev.kind, dev.class.as_str()))
                .collect::<BTreeSet<_>>()
        };
        let mut shapes = BTreeMap::<usize, Vec<&str>>::new();
        let right = unique(b);
        for &(kind, name) in &right {
            if kind == DeviceKind::SubcktInst {
                shapes
                    .entry(self.schematic.shapes[name])
                    .or_default()
                    .push(name);
            }
        }
        for (kind, name) in unique(a) {
            if right.contains(&(kind, name)) {
                self.prove(name, self.schematic.cells[name].name.as_str())?;
            }
            if kind == DeviceKind::SubcktInst
                && let Some(candidates) = shapes.get(&self.layout.shapes[name])
            {
                for &candidate in candidates.iter().filter(|&&candidate| candidate != name) {
                    self.prove(name, candidate)?;
                }
            }
        }
        Ok(())
    }

    fn explain_children(
        &mut self,
        a: &'a Subckt,
        b: &'a Subckt,
        mapping: Option<&[usize]>,
    ) -> Result<Vec<Mismatch>> {
        let by_name: BTreeMap<_, _> = b
            .devices
            .iter()
            .filter(|dev| dev.kind.is_instance())
            .map(|dev| (dev.name.as_str(), dev))
            .collect();
        let mut by_class = BTreeMap::new();
        for device in by_name.values() {
            by_class.entry(device.class.as_str()).or_insert(*device);
        }
        let mut done = BTreeSet::new();
        let mut out = Vec::new();
        for (index, left) in a
            .devices
            .iter()
            .enumerate()
            .filter(|(_, dev)| dev.kind.is_instance())
        {
            let mapped =
                mapping.map(|nodes| &b.devices[nodes[a.nets.len() + index] - b.nets.len()]);
            let Some(right) = mapped
                .or_else(|| by_name.get(left.name.as_str()).copied())
                .or_else(|| by_class.get(left.class.as_str()).copied())
            else {
                continue;
            };
            if left.kind != right.kind
                || (left.kind == DeviceKind::BlackboxMacro && left.class != right.class)
            {
                continue;
            }
            let pair = (left.class.as_str(), right.class.as_str());
            if done.insert(pair) {
                self.prove(pair.0, pair.1)?;
                if let Proof::Different(mismatches) = &self.cache[&pair] {
                    add_at_instance(
                        &mut out,
                        mismatches,
                        left,
                        right,
                        self.budget.limits.max_diagnostics,
                    )?;
                }
            }
        }
        Ok(out)
    }

    fn matched(&self, a: &'a str, b: &'a str) -> usize {
        let mut paths = vec![(a, b)];
        let mut unique = BTreeSet::new();
        while let Some(pair) = paths.pop() {
            if unique.insert(pair)
                && let Some(Proof::Equivalent(children)) = self.cache.get(&pair)
            {
                paths.extend(children);
            }
        }
        unique.len()
    }
}

fn add_at_instance(
    out: &mut Vec<Mismatch>,
    mismatches: &[Mismatch],
    a: &Device,
    b: &Device,
    limit: usize,
) -> Result<()> {
    for mismatch in mismatches {
        let mut mismatch = mismatch.clone();
        mismatch.path(a, b);
        if mismatch.kind == MismatchKind::MacroInterfaceMismatch && mismatch.layout_device.is_none()
        {
            mismatch.layout_device = Some(a.name.clone());
            mismatch.schematic_device = Some(b.name.clone());
        }
        diagnostic::push(out, mismatch, limit)?;
    }
    Ok(())
}
