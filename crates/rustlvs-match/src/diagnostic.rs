use crate::graph::{Color, GraphPair};
use rustlvs_netlist::{Device, DeviceKind, Error, Location, NetId, Origin, Result, Setup, Subckt};
use rustlvs_reduce::MULTIPLICITY;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub enum MismatchKind {
    UnmatchedLayoutDevice,
    UnmatchedSchematicDevice,
    UnmatchedLayoutNet,
    UnmatchedSchematicNet,
    PinSwap,
    PropertyMismatch,
    PortMismatch,
    MacroInterfaceMismatch,
    NetSplitOpen,
    NetMergedShort,
}

#[derive(Clone, Debug, Serialize)]
pub struct PropertyDelta {
    pub name: String,
    pub expected: Option<f64>,
    pub actual: Option<f64>,
    pub relative_tolerance: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Mismatch {
    pub kind: MismatchKind,
    pub message: String,
    pub layout_cell: String,
    pub schematic_cell: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub layout_path: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub schematic_path: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout_device: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schematic_device: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout_net: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schematic_net: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub related_nets: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pin: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub expected_ports: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub actual_ports: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub properties: Vec<PropertyDelta>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub location: Option<Location>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schematic_location: Option<Location>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub layout_origins: Vec<Origin>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub schematic_origins: Vec<Origin>,
}

impl Mismatch {
    pub(crate) fn new(
        kind: MismatchKind,
        layout: &str,
        schematic: &str,
        message: impl Into<String>,
    ) -> Self {
        Self {
            kind,
            message: message.into(),
            layout_cell: layout.into(),
            schematic_cell: schematic.into(),
            layout_path: Vec::new(),
            schematic_path: Vec::new(),
            layout_device: None,
            schematic_device: None,
            layout_net: None,
            schematic_net: None,
            related_nets: Vec::new(),
            pin: None,
            expected_ports: Vec::new(),
            actual_ports: Vec::new(),
            properties: Vec::new(),
            location: None,
            schematic_location: None,
            layout_origins: Vec::new(),
            schematic_origins: Vec::new(),
        }
    }

    fn cells(kind: MismatchKind, a: &Subckt, b: &Subckt, message: impl Into<String>) -> Self {
        Self::new(kind, &a.name, &b.name, message)
    }

    pub(crate) fn devices(&mut self, a: Option<&Device>, b: Option<&Device>) {
        if let Some(device) = a {
            self.layout_device = Some(device.name.clone());
            self.location = device.location;
            self.layout_origins = device.origins.clone();
        }
        if let Some(device) = b {
            self.schematic_device = Some(device.name.clone());
            self.schematic_location = device.location;
            self.schematic_origins = device.origins.clone();
        }
    }

    fn device_nets(
        &mut self,
        a: &Subckt,
        b: &Subckt,
        left: Option<&Device>,
        right: Option<&Device>,
    ) {
        self.layout_net = left
            .and_then(|dev| dev.pins.first())
            .map(|pin| a.nets[pin.net].name.clone());
        self.schematic_net = right
            .and_then(|dev| dev.pins.first())
            .map(|pin| b.nets[pin.net].name.clone());
        self.related_nets = [(left, a), (right, b)]
            .into_iter()
            .flat_map(|(device, cell)| {
                device.into_iter().flat_map(|device| {
                    device
                        .pins
                        .iter()
                        .map(|pin| cell.nets[pin.net].name.clone())
                })
            })
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
    }

    pub(crate) fn path(&mut self, a: &Device, b: &Device) {
        self.layout_path.insert(0, a.name.clone());
        self.schematic_path.insert(0, b.name.clone());
        self.location = self.location.or(a.location);
        self.schematic_location = self.schematic_location.or(b.location);
    }
}

pub(crate) fn push(out: &mut Vec<Mismatch>, mismatch: Mismatch, limit: usize) -> Result<()> {
    if out.len() >= limit {
        return Err(Error::limit("max_diagnostics"));
    }
    out.push(mismatch);
    Ok(())
}

pub(crate) fn ports(a: &Subckt, b: &Subckt, opaque: bool, limit: usize) -> Result<Vec<Mismatch>> {
    let labels = |cell: &Subckt| {
        cell.ports
            .iter()
            .map(|port| port.name.clone())
            .collect::<Vec<_>>()
    };
    let actual = labels(a);
    let expected = labels(b);
    if opaque && (actual != expected || a.name != b.name) {
        let mut diff = Mismatch::cells(
            MismatchKind::MacroInterfaceMismatch,
            a,
            b,
            "macro names or ordered ports differ",
        );
        diff.actual_ports = actual;
        diff.expected_ports = expected;
        let mut out = Vec::new();
        push(&mut out, diff, limit)?;
        return Ok(out);
    }
    let names = |names: Vec<String>| names.into_iter().collect::<BTreeSet<_>>();
    let actual = names(actual);
    let expected = names(expected);
    let mut out = Vec::new();
    for port in actual.symmetric_difference(&expected) {
        let mut diff = Mismatch::cells(
            MismatchKind::PortMismatch,
            a,
            b,
            format!("port {port} exists on only one side"),
        );
        diff.pin = Some(port.clone());
        let attached = |cell: &Subckt| cell.ports.iter().find(|p| &p.name == port).map(|p| p.net);
        let left = attached(a);
        let right = attached(b);
        diff.layout_net = left.map(|net| a.nets[net].name.clone());
        diff.schematic_net = right.map(|net| b.nets[net].name.clone());
        diff.devices(
            left.and_then(|net| first_at(a, net)),
            right.and_then(|net| first_at(b, net)),
        );
        push(&mut out, diff, limit)?;
    }
    Ok(out)
}

pub(crate) fn property_mismatches(
    graph: &GraphPair<'_>,
    map: &[usize],
    setup: &Setup,
    limit: usize,
) -> Result<Vec<Mismatch>> {
    let (a, b) = (graph.left.cell, graph.right.cell);
    let mut out = Vec::new();
    for (i, left) in a.devices.iter().enumerate() {
        let right = &b.devices[map[a.nets.len() + i] - b.nets.len()];
        let props = property_deltas(left, right, map, setup);
        if !props.is_empty() {
            let mut diff = Mismatch::cells(
                MismatchKind::PropertyMismatch,
                a,
                b,
                format!(
                    "{} differs from {} in {}",
                    left.name,
                    right.name,
                    props
                        .iter()
                        .map(|prop| prop.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", "),
                ),
            );
            diff.devices(Some(left), Some(right));
            diff.device_nets(a, b, Some(left), Some(right));
            diff.properties = props;
            push(&mut out, diff, limit)?;
        }
    }
    Ok(out)
}

pub(crate) fn property_deltas(
    left: &Device,
    right: &Device,
    mapping: &[usize],
    setup: &Setup,
) -> Vec<PropertyDelta> {
    let alternate = left.kind == DeviceKind::Mosfet
        && setup.compare_junction_geometry
        && setup.symmetric(left.kind, &left.class).is_some();
    let mut swapped = false;
    let mut either = false;
    if alternate
        && let (Some(d), Some(s), Some(other_d)) = (left.pin("D"), left.pin("S"), right.pin("D"))
    {
        swapped = mapping
            .get(d)
            .is_some_and(|&target| target != other_d && target != usize::MAX);
        either = d == s || mapping.get(d).is_none_or(|&target| target == usize::MAX);
    }
    let direct = deltas(left, right, swapped, setup);
    if either && !direct.is_empty() {
        let swapped = deltas(left, right, !swapped, setup);
        if swapped.len() < direct.len() {
            return swapped;
        }
    }
    direct
}

fn deltas(a: &Device, b: &Device, swapped: bool, setup: &Setup) -> Vec<PropertyDelta> {
    let mut names = BTreeSet::from(["w", "l", "r", "c", "area", "perim", MULTIPLICITY]);
    if setup.compare_junction_geometry {
        names.extend(["as", "ad", "ps", "pd"]);
    }
    if a.kind.is_instance() {
        names.extend(
            a.properties
                .keys()
                .chain(b.properties.keys())
                .map(String::as_str),
        );
    }
    if !a.origins.is_empty() || !b.origins.is_empty() {
        names.remove(MULTIPLICITY);
    }
    let mut differences = Vec::new();
    for name in names {
        let expected_key = if swapped {
            match name {
                "as" => "ad",
                "ad" => "as",
                "ps" => "pd",
                "pd" => "ps",
                _ => name,
            }
        } else {
            name
        };
        let mut actual = a.properties.get(name).copied();
        let mut expected = b.properties.get(expected_key).copied();
        let equivalent = match (actual, expected) {
            (Some(a_value), Some(b_value)) if name == "l" => {
                let (low_a, high_a) = a.length_range.unwrap_or((a_value, a_value));
                let (low_b, high_b) = b.length_range.unwrap_or((b_value, b_value));
                if !setup.tolerances.equivalent(name, low_a, high_b) {
                    actual = Some(low_a);
                    expected = Some(high_b);
                    false
                } else if !setup.tolerances.equivalent(name, high_a, low_b) {
                    actual = Some(high_a);
                    expected = Some(low_b);
                    false
                } else {
                    true
                }
            }
            (Some(a), Some(b)) => setup.tolerances.equivalent(name, a, b),
            (None, None) => true,
            _ => false,
        };
        if !equivalent {
            differences.push(PropertyDelta {
                name: name.to_owned(),
                expected,
                actual,
                relative_tolerance: setup.tolerances.for_property(name),
            });
        }
    }
    differences
}

#[derive(Clone, Copy)]
struct Observation<'a> {
    a: NetId,
    b: NetId,
    left: Option<&'a Device>,
    right: Option<&'a Device>,
    role: &'a str,
}

pub(crate) fn topology(
    graph: &GraphPair<'_>,
    setup: &Setup,
    limit: usize,
) -> Result<Vec<Mismatch>> {
    let (a, b) = (graph.left.cell, graph.right.cell);
    let mut out = Vec::new();
    let mut observations = Vec::new();
    let b_ports: BTreeMap<_, _> = b
        .ports
        .iter()
        .map(|port| (port.name.as_str(), port.net))
        .collect();
    let mut anchors = BTreeMap::new();
    for port in &a.ports {
        if let Some(&target) = b_ports.get(port.name.as_str()) {
            anchors.insert(port.net, target);
            observations.push(Observation {
                a: port.net,
                b: target,
                left: None,
                right: None,
                role: &port.name,
            });
        }
    }
    for (left, right) in pair_devices(graph, setup) {
        match (left, right) {
            (Some(left), Some(right)) if compatible_type(left, right) => {
                let connections = paired_pins(a, b, left, right, &anchors, setup);
                if connections.len() != left.pins.len() || connections.len() != right.pins.len() {
                    let kind = if left.kind == DeviceKind::BlackboxMacro {
                        MismatchKind::MacroInterfaceMismatch
                    } else {
                        MismatchKind::PortMismatch
                    };
                    let mut diff = Mismatch::cells(
                        kind,
                        a,
                        b,
                        format!("instance {} has differing connected pins", left.name),
                    );
                    diff.actual_ports = left.pins.iter().map(|pin| pin.role.clone()).collect();
                    diff.expected_ports = right.pins.iter().map(|pin| pin.role.clone()).collect();
                    diff.devices(Some(left), Some(right));
                    push(&mut out, diff, limit)?;
                } else if pin_swap(a, b, &connections, &anchors) {
                    let kind = if left.kind == DeviceKind::BlackboxMacro {
                        MismatchKind::MacroInterfaceMismatch
                    } else {
                        MismatchKind::PinSwap
                    };
                    for pin in &connections {
                        if !same_net(a, b, pin.a, pin.b, &anchors) {
                            let mut diff = connected(
                                kind,
                                a,
                                b,
                                *pin,
                                format!(
                                    "{} pin {} is connected to a different net",
                                    left.name, pin.role
                                ),
                            );
                            diff.related_nets =
                                vec![a.nets[pin.a].name.clone(), b.nets[pin.b].name.clone()];
                            push(&mut out, diff, limit)?;
                        }
                    }
                    continue;
                }
                observations.extend(connections);
            }
            (Some(left), right) => {
                push(&mut out, unmatched_device(a, b, Some(left), right), limit)?;
            }
            (None, Some(right)) => {
                push(&mut out, unmatched_device(a, b, None, Some(right)), limit)?;
            }
            (None, None) => {}
        }
    }
    net_disagreements(a, b, &observations, true, &mut out, limit)?;
    net_disagreements(a, b, &observations, false, &mut out, limit)?;
    if out.is_empty() {
        let unequal_color = |side: usize| {
            let [found, other] = [&graph.colors[side], &graph.colors[1 - side]];
            let other: BTreeSet<_> = other.iter().copied().collect();
            found.iter().position(|color| !other.contains(color))
        };
        for (side, cell) in [a, b].into_iter().enumerate() {
            if let Some(net) = unequal_color(side)
                .filter(|&at| at < cell.nets.len())
                .or_else(|| (!cell.nets.is_empty()).then_some(0))
            {
                let kind = if side == 0 {
                    MismatchKind::UnmatchedLayoutNet
                } else {
                    MismatchKind::UnmatchedSchematicNet
                };
                let name = &cell.nets[net].name;
                let mut diff = Mismatch::cells(
                    kind,
                    a,
                    b,
                    format!("net {name} has no consistent graph correspondence"),
                );
                if side == 0 {
                    diff.layout_net = Some(name.clone());
                    diff.devices(first_at(cell, net), None);
                } else {
                    diff.schematic_net = Some(name.clone());
                    diff.devices(None, first_at(cell, net));
                }
                push(&mut out, diff, limit)?;
            }
        }
        if out.is_empty() {
            push(
                &mut out,
                Mismatch::cells(
                    MismatchKind::UnmatchedLayoutDevice,
                    a,
                    b,
                    "the device graphs have no bijection",
                ),
                limit,
            )?;
        }
    }
    Ok(out)
}

fn compatible_type(a: &Device, b: &Device) -> bool {
    a.kind == b.kind && (a.class == b.class || a.kind == DeviceKind::SubcktInst)
}

fn unmatched_device(
    a: &Subckt,
    b: &Subckt,
    left: Option<&Device>,
    right: Option<&Device>,
) -> Mismatch {
    let macro_instance = left
        .into_iter()
        .chain(right)
        .any(|device| device.kind == DeviceKind::BlackboxMacro);
    let kind = if macro_instance {
        MismatchKind::MacroInterfaceMismatch
    } else if left.is_some() {
        MismatchKind::UnmatchedLayoutDevice
    } else {
        MismatchKind::UnmatchedSchematicDevice
    };
    let description = match (left, right) {
        (Some(left), Some(right)) => format!(
            "{} has class {} but {} expects {}",
            left.name, left.class, right.name, right.class
        ),
        (Some(device), None) => format!(
            "layout device {} ({}) has no schematic counterpart",
            device.name, device.class
        ),
        (None, Some(device)) => format!(
            "schematic device {} ({}) has no layout counterpart",
            device.name, device.class
        ),
        (None, None) => "device has no counterpart".into(),
    };
    let mut diff = Mismatch::cells(kind, a, b, description);
    diff.devices(left, right);
    diff.device_nets(a, b, left, right);
    diff
}

fn pair_devices<'a>(
    graph: &GraphPair<'a>,
    setup: &Setup,
) -> Vec<(Option<&'a Device>, Option<&'a Device>)> {
    let (a, b) = (graph.left.cell, graph.right.cell);
    let by_name: BTreeMap<_, _> = b
        .devices
        .iter()
        .enumerate()
        .map(|(i, dev)| (dev.name.as_str(), i))
        .collect();
    let mut used = vec![false; b.devices.len()];
    let mut matches = vec![None; a.devices.len()];
    for (i, device) in a.devices.iter().enumerate() {
        if let Some(&j) = by_name.get(device.name.as_str()).filter(|&&j| !used[j]) {
            matches[i] = Some(j);
            used[j] = true;
        }
    }
    pair_unique(
        &mut matches,
        &mut used,
        &a.devices,
        &b.devices,
        |side, _i, device| {
            let cell = if side == 0 { a } else { b };
            let mut pins: Vec<_> = device
                .pins
                .iter()
                .map(|pin| {
                    (
                        setup.role(device.kind, &device.class, &pin.role),
                        cell.nets[pin.net].name.as_str(),
                    )
                })
                .collect();
            pins.sort_unstable();
            (device.kind, device.class.as_str(), pins)
        },
    );
    let device_color = |side: usize, i: usize, _: &Device| -> Color {
        let net_count = if side == 0 {
            a.nets.len()
        } else {
            b.nets.len()
        };
        graph.colors[side][net_count + i]
    };
    pair_unique(
        &mut matches,
        &mut used,
        &a.devices,
        &b.devices,
        device_color,
    );
    let mut pairs: Vec<_> = a
        .devices
        .iter()
        .zip(matches)
        .map(|(dev, target)| (Some(dev), target.map(|i| &b.devices[i])))
        .collect();
    pairs.extend(
        b.devices
            .iter()
            .zip(used)
            .filter_map(|(dev, used)| (!used).then_some((None, Some(dev)))),
    );
    pairs
}

fn pair_unique<'a, K: Ord>(
    matches: &mut [Option<usize>],
    used: &mut [bool],
    a: &'a [Device],
    b: &'a [Device],
    key: impl Fn(usize, usize, &'a Device) -> K,
) {
    let mut left = BTreeMap::new();
    let mut right = BTreeMap::new();
    for (side, devices, map) in [(0, a, &mut left), (1, b, &mut right)] {
        for (i, device) in devices.iter().enumerate() {
            if if side == 0 {
                matches[i].is_none()
            } else {
                !used[i]
            } {
                let k = key(side, i, device);
                map.entry(k)
                    .and_modify(|value| *value = None)
                    .or_insert(Some(i));
            }
        }
    }
    for (key, from) in left {
        if let (Some(i), Some(Some(j))) = (from, right.get(&key)) {
            matches[i] = Some(*j);
            used[*j] = true;
        }
    }
}

fn paired_pins<'a>(
    a: &Subckt,
    b: &Subckt,
    left: &'a Device,
    right: &'a Device,
    anchors: &BTreeMap<NetId, NetId>,
    setup: &Setup,
) -> Vec<Observation<'a>> {
    let swap = setup.symmetric(left.kind, &left.class).filter(|[u, v]| {
        let score = |first: &str, second: &str| {
            left.pin(first)
                .zip(right.pin(second))
                .is_some_and(|(x, y)| same_net(a, b, x, y, anchors))
        };
        usize::from(score(u, v)) + usize::from(score(v, u))
            > usize::from(score(u, u)) + usize::from(score(v, v))
    });
    left.pins
        .iter()
        .filter_map(|pin| {
            let mut role = pin.role.as_str();
            if let Some([one, two]) = swap {
                if role == one {
                    role = two;
                } else if role == two {
                    role = one;
                }
            }
            let other = right.pin(role)?;
            Some(Observation {
                a: pin.net,
                b: other,
                left: Some(left),
                right: Some(right),
                role: &pin.role,
            })
        })
        .collect()
}

fn same_net(
    a: &Subckt,
    b: &Subckt,
    left: NetId,
    right: NetId,
    anchors: &BTreeMap<NetId, NetId>,
) -> bool {
    anchors.get(&left) == Some(&right)
        || a.nets[left]
            .names()
            .any(|name| b.net_id(name) == Some(right))
}

fn pin_swap(
    a: &Subckt,
    b: &Subckt,
    pins: &[Observation<'_>],
    anchors: &BTreeMap<NetId, NetId>,
) -> bool {
    if pins.iter().all(|pin| same_net(a, b, pin.a, pin.b, anchors)) {
        return false;
    }
    let mut left: Vec<_> = pins
        .iter()
        .filter_map(|pin| {
            anchors
                .get(&pin.a)
                .copied()
                .or_else(|| a.nets[pin.a].names().find_map(|name| b.net_id(name)))
        })
        .collect();
    if left.len() != pins.len() {
        return false;
    }
    let mut right: Vec<_> = pins.iter().map(|pin| pin.b).collect();
    left.sort_unstable();
    right.sort_unstable();
    left == right
}

fn net_disagreements(
    a: &Subckt,
    b: &Subckt,
    observations: &[Observation<'_>],
    split: bool,
    out: &mut Vec<Mismatch>,
    limit: usize,
) -> Result<()> {
    let mut groups = BTreeMap::<NetId, BTreeMap<NetId, Vec<Observation<'_>>>>::new();
    for &pin in observations {
        let (target, observed) = if split {
            (pin.b, pin.a)
        } else {
            (pin.a, pin.b)
        };
        groups
            .entry(target)
            .or_default()
            .entry(observed)
            .or_default()
            .push(pin);
    }
    for alternatives in groups.into_values().filter(|group| group.len() > 1) {
        let retained = alternatives
            .iter()
            .max_by_key(|(_, pins)| {
                let pin = pins[0];
                (
                    pins.iter().any(|pin| pin.left.is_none()),
                    a.nets[pin.a].name == b.nets[pin.b].name,
                    pins.len(),
                )
            })
            .map(|(&net, _)| net);
        let retained = retained.unwrap_or(usize::MAX);
        let related: Vec<_> = alternatives
            .keys()
            .map(|&net| {
                if split {
                    a.nets[net].name.clone()
                } else {
                    b.nets[net].name.clone()
                }
            })
            .collect();
        for (net, alternatives) in alternatives {
            if net == retained {
                continue;
            }
            let pin = alternatives
                .iter()
                .find(|pin| pin.left.is_some_and(|dev| dev.location.is_some()))
                .or_else(|| alternatives.iter().find(|pin| pin.left.is_some()))
                .copied()
                .unwrap_or(alternatives[0]);
            let kind = if pin
                .left
                .is_some_and(|dev| dev.kind == DeviceKind::BlackboxMacro)
            {
                MismatchKind::MacroInterfaceMismatch
            } else if split {
                MismatchKind::NetSplitOpen
            } else {
                MismatchKind::NetMergedShort
            };
            let message = if split {
                format!(
                    "schematic net {} is split across {}",
                    b.nets[pin.b].name,
                    related.join(", ")
                )
            } else {
                format!(
                    "layout net {} joins schematic nets {}",
                    a.nets[pin.a].name,
                    related.join(", ")
                )
            };
            let mut diff = connected(kind, a, b, pin, message);
            diff.related_nets.clone_from(&related);
            push(out, diff, limit)?;
        }
    }
    Ok(())
}

fn connected(
    kind: MismatchKind,
    a: &Subckt,
    b: &Subckt,
    pin: Observation<'_>,
    message: String,
) -> Mismatch {
    let mut diff = Mismatch::cells(kind, a, b, message);
    diff.layout_net = Some(a.nets[pin.a].name.clone());
    diff.schematic_net = Some(b.nets[pin.b].name.clone());
    diff.pin = Some(pin.role.to_owned());
    diff.devices(
        pin.left.or_else(|| first_at(a, pin.a)),
        pin.right.or_else(|| first_at(b, pin.b)),
    );
    diff
}

fn first_at(cell: &Subckt, net: NetId) -> Option<&Device> {
    cell.devices
        .iter()
        .find(|device| device.location.is_some() && device.pins.iter().any(|pin| pin.net == net))
        .or_else(|| {
            cell.devices
                .iter()
                .find(|device| device.pins.iter().any(|pin| pin.net == net))
        })
}
