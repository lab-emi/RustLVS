use crate::model::{DisjointSets, ReadBudget, debit};
use crate::{
    Circuit, Device, DeviceKind, Error, Location, NetId, Pin, ResourceLimits, Result, Setup, Subckt,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

const GLOBAL_PREFIX: &str = "@global:";

/// A reachable, bottom-up library with resolved instance pin names and global bindings.
#[derive(Debug)]
pub struct Hierarchy {
    pub cells: BTreeMap<String, Subckt>,
    pub order: Vec<String>,
    pub opaque: BTreeSet<String>,
    pub connections: Vec<ConnectionIssue>,
}

#[derive(Clone, Debug)]
pub struct ConnectionIssue {
    pub cell: String,
    pub device: String,
    pub class: String,
    pub macro_instance: bool,
    pub missing: Vec<String>,
    pub unexpected: Vec<String>,
    pub location: Option<Location>,
}

impl Hierarchy {
    pub fn new(
        circuit: &Circuit,
        top: &str,
        setup: &Setup,
        limits: &ResourceLimits,
    ) -> Result<Self> {
        let mut builder = Builder {
            circuit,
            setup,
            limits,
            active: BTreeSet::new(),
            budget: ReadBudget::default(),
            hierarchy: Hierarchy {
                cells: BTreeMap::new(),
                order: Vec::new(),
                opaque: BTreeSet::new(),
                connections: Vec::new(),
            },
        };
        builder.visit(top)?;
        Ok(builder.hierarchy)
    }
}

struct Builder<'a> {
    circuit: &'a Circuit,
    setup: &'a Setup,
    limits: &'a ResourceLimits,
    active: BTreeSet<String>,
    budget: ReadBudget,
    hierarchy: Hierarchy,
}

impl Builder<'_> {
    fn visit(&mut self, name: &str) -> Result<()> {
        if self.hierarchy.cells.contains_key(name) {
            return Ok(());
        }
        if self.active.len() >= self.limits.depth() {
            return Err(Error::limit("max_depth").at(name));
        }
        if !self.active.insert(name.to_owned()) {
            return Err(Error::new(
                "recursive_hierarchy",
                format!("recursive subcircuit {name}"),
            ));
        }
        if self.hierarchy.cells.len() + self.active.len() > self.limits.max_cells {
            return Err(Error::limit("max_cells"));
        }
        let source = self.circuit.cells.get(name).ok_or_else(|| {
            Error::new(
                "undefined_subcircuit",
                format!("missing definition or interface for {name}"),
            )
        })?;
        validate(source)?;
        let mut cell = source.clone();
        let opaque = self.setup.blackboxed(name);
        let mut aliases = Vec::new();
        let mut linked = Vec::new();
        if opaque {
            self.hierarchy.opaque.insert(name.to_owned());
        } else {
            for mut device in std::mem::take(&mut cell.devices) {
                if self.setup.ignored(&device.class)
                    || self
                        .setup
                        .ignored(self.setup.canonical_class(&device.class))
                {
                    continue;
                }
                if device.kind.is_instance() {
                    self.visit(&device.class)
                        .map_err(|error| error.at(format!("{name}/{}", device.name)))?;
                    let child = &self.hierarchy.cells[&device.class];
                    let macro_instance = self.hierarchy.opaque.contains(&device.class);
                    if device.kind == DeviceKind::BlackboxMacro && !macro_instance {
                        return Err(Error::new(
                            "invalid_macro",
                            format!("{} requires a blackbox declaration", device.class),
                        ));
                    }
                    if macro_instance {
                        device.kind = DeviceKind::BlackboxMacro;
                    }
                    let (missing, unexpected) =
                        link_ports(child, &mut device, &mut cell, &mut aliases);
                    if !missing.is_empty() || !unexpected.is_empty() {
                        if self.hierarchy.connections.len() >= self.limits.max_diagnostics {
                            return Err(Error::limit("max_diagnostics"));
                        }
                        self.hierarchy.connections.push(ConnectionIssue {
                            cell: name.to_owned(),
                            device: device.name.clone(),
                            class: device.class.clone(),
                            macro_instance,
                            missing,
                            unexpected,
                            location: device.location,
                        });
                    }
                }
                linked.push(device);
            }
        }
        cell.devices = linked;
        alias_nets(&mut cell, aliases);
        cell.retain_used_nets(true);
        self.budget.cell(&cell, self.limits)?;
        self.active.remove(name);
        self.hierarchy.order.push(name.to_owned());
        self.hierarchy.cells.insert(name.to_owned(), cell);
        Ok(())
    }
}

fn validate(cell: &Subckt) -> Result<()> {
    let bad_port = cell
        .ports
        .iter()
        .any(|port| port.net >= cell.nets.len() || port.name.starts_with(GLOBAL_PREFIX))
        || cell
            .ports
            .iter()
            .map(|port| &port.name)
            .collect::<BTreeSet<_>>()
            .len()
            != cell.ports.len();
    let bad_pin = cell.devices.iter().any(|device| {
        device
            .pins
            .iter()
            .any(|pin| pin.net >= cell.nets.len() || pin.role.starts_with(GLOBAL_PREFIX))
            || device.properties.values().any(|value| !value.is_finite())
            || device
                .pins
                .iter()
                .map(|pin| &pin.role)
                .collect::<BTreeSet<_>>()
                .len()
                != device.pins.len()
            || (!device.kind.is_instance()
                && ["m", "nf"]
                    .into_iter()
                    .any(|name| device.properties.get(name).is_some_and(|&n| n <= 0.0)))
    });
    if bad_port || bad_pin {
        return Err(Error::new(
            "invalid_graph",
            format!("invalid ports, pins, or properties in {}", cell.name),
        ));
    }
    Ok(())
}

fn link_ports(
    child: &Subckt,
    device: &mut Device,
    parent: &mut Subckt,
    aliases: &mut Vec<(NetId, NetId)>,
) -> (Vec<String>, Vec<String>) {
    let roles: BTreeMap<_, _> = child
        .ports
        .iter()
        .map(|port| (port.name.as_str(), port.net))
        .collect();
    let mut bound = BTreeSet::new();
    let mut groups = BTreeMap::new();
    let mut unexpected = Vec::new();
    for pin in &mut device.pins {
        if let Some(port) = pin
            .role
            .strip_prefix('#')
            .and_then(|position| position.parse::<usize>().ok())
            .and_then(|position| child.ports.get(position))
        {
            pin.role.clone_from(&port.name);
        }
        match roles.get(pin.role.as_str()) {
            Some(&local) if bound.insert(pin.role.clone()) => {
                tie(&mut groups, local, pin.net, aliases)
            }
            _ => unexpected.push(pin.role.clone()),
        }
    }
    for (local, net) in child.nets.iter().enumerate() {
        for global in &net.globals {
            let outer = parent.net(global);
            parent.nets[outer].globals.insert(global.clone());
            let already_bound = groups.get(&local) == Some(&outer)
                && child
                    .ports
                    .iter()
                    .any(|port| port.net == local && port.name == *global);
            tie(&mut groups, local, outer, aliases);
            if !already_bound {
                device.pins.push(Pin {
                    role: format!("{GLOBAL_PREFIX}{global}"),
                    net: outer,
                });
            }
        }
    }
    let missing = child
        .ports
        .iter()
        .filter(|port| !bound.contains(&port.name))
        .map(|port| port.name.clone())
        .collect();
    (missing, unexpected)
}

fn tie(
    groups: &mut BTreeMap<NetId, NetId>,
    local: NetId,
    outer: NetId,
    aliases: &mut Vec<(NetId, NetId)>,
) {
    if let Some(&first) = groups.get(&local) {
        if first != outer {
            aliases.push((first, outer));
        }
    } else {
        groups.insert(local, outer);
    }
}

pub(crate) fn alias_nets(cell: &mut Subckt, aliases: impl IntoIterator<Item = (NetId, NetId)>) {
    let mut pairs = aliases.into_iter().peekable();
    if pairs.peek().is_none() {
        return;
    }
    let mut groups = DisjointSets::new(cell.nets.len());
    for (a, b) in pairs {
        groups.join(a, b);
    }
    let mut compact = Subckt::new(&cell.name);
    let mut ids = Vec::with_capacity(cell.nets.len());
    for (index, net) in cell.nets.iter().enumerate() {
        let root = groups.find(index);
        let id = compact.net(&cell.nets[root].name);
        for name in net.names() {
            compact.add_alias(id, name.to_owned());
        }
        compact.nets[id].globals.extend(net.globals.iter().cloned());
        ids.push(id);
    }
    compact.ports = std::mem::take(&mut cell.ports);
    for port in &mut compact.ports {
        port.net = ids[port.net];
    }
    compact.devices = std::mem::take(&mut cell.devices);
    for pin in compact
        .devices
        .iter_mut()
        .flat_map(|device| &mut device.pins)
    {
        pin.net = ids[pin.net];
    }
    *cell = compact;
}

/// Expands reachable, verified interfaces into one graph. Explicit blackboxes remain instances.
pub fn flatten(hierarchy: &Hierarchy, top: &str, limits: &ResourceLimits) -> Result<Subckt> {
    let Some(source) = hierarchy.cells.get(top) else {
        return Err(Error::new(
            "unknown_top",
            format!("top cell {top} is undefined"),
        ));
    };
    let mut output = Subckt::new(top);
    let root_ids: Vec<_> = source
        .nets
        .iter()
        .map(|net| {
            let id = output.net(&net.name);
            for alias in &net.aliases {
                output.add_alias(id, alias.clone());
            }
            output.nets[id].globals.clone_from(&net.globals);
            id
        })
        .collect();
    output.ports = source.ports.clone();
    if root_ids.len() > limits.max_nodes {
        return Err(Error::limit("max_nodes"));
    }
    let mut builder = Flattener {
        hierarchy,
        limits,
        nodes: root_ids.len(),
        devices: 0,
        pins: 0,
        output,
    };
    builder.expand(source, &root_ids, &mut String::new(), 0)?;
    builder.output.retain_used_nets(true);
    Ok(builder.output)
}

struct Flattener<'a> {
    hierarchy: &'a Hierarchy,
    limits: &'a ResourceLimits,
    nodes: usize,
    devices: usize,
    pins: usize,
    output: Subckt,
}

impl Flattener<'_> {
    fn expand(
        &mut self,
        source: &Subckt,
        ids: &[NetId],
        path: &mut String,
        depth: usize,
    ) -> Result<()> {
        if depth >= self.limits.depth() {
            return Err(Error::limit("max_depth"));
        }
        for device in &source.devices {
            debit(&mut self.devices, 1, self.limits.max_devices, "max_devices")?;
            debit(&mut self.nodes, 1, self.limits.max_nodes, "max_nodes")?;
            debit(
                &mut self.pins,
                device.pins.len(),
                self.limits.max_pins,
                "max_pins",
            )?;
            let start = path.len();
            append_path(path, &device.name);
            if device.kind == DeviceKind::SubcktInst {
                let child = &self.hierarchy.cells[&device.class];
                let pins: BTreeMap<_, _> = device
                    .pins
                    .iter()
                    .map(|pin| (pin.role.as_str(), ids[pin.net]))
                    .collect();
                let mut local = vec![None; child.nets.len()];
                for port in &child.ports {
                    if let Some(&net) = pins.get(port.name.as_str()) {
                        local[port.net] = Some(net);
                    }
                }
                for (id, net) in child.nets.iter().enumerate() {
                    for global in &net.globals {
                        if let Some(outer) = pins.get(format!("{GLOBAL_PREFIX}{global}").as_str()) {
                            local[id] = Some(*outer);
                        }
                    }
                    if local[id].is_none() {
                        debit(&mut self.nodes, 1, self.limits.max_nodes, "max_nodes")?;
                        let mut name = path.clone();
                        append_path(&mut name, &net.name);
                        while self.output.net_id(&name).is_some() {
                            name.push('#');
                        }
                        local[id] = Some(self.output.net(name));
                    }
                }
                let local: Vec<_> = local.into_iter().flatten().collect();
                self.expand(child, &local, path, depth + 1)?;
            } else {
                let mut flat = device.clone();
                if depth > 0 {
                    flat.name.clone_from(path);
                    for origin in &mut flat.origins {
                        let mut qualified = path[..start].to_owned();
                        append_path(&mut qualified, &origin.device);
                        origin.device = qualified;
                    }
                }
                for pin in &mut flat.pins {
                    pin.net = ids[pin.net];
                }
                self.output.devices.push(flat);
            }
            path.truncate(start);
        }
        Ok(())
    }
}

fn append_path(path: &mut String, name: &str) {
    if !path.is_empty() {
        path.push('/');
    }
    for c in name.chars() {
        match c {
            '/' | '%' => {
                let _ = write!(path, "%{:02X}", c as u32);
            }
            _ => path.push(c),
        }
    }
}
