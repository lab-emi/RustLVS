//! Electrical rule checks over the reachable layout or schematic graph.
#![deny(unsafe_code)]

use rustlvs_netlist::{
    Circuit, Device, DeviceKind, DisjointSets, Error, Hierarchy, Location, Polarity,
    ResourceLimits, Result, Setup, Subckt, flatten,
};
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub enum IssueKind {
    FloatingMosGate,
    PowerGroundShort,
    WrongBulkRail,
    FloatingBulk,
    DanglingPin,
    DanglingPort,
    UnmatchedPort,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Clone, Debug, Serialize)]
pub struct Issue {
    pub kind: IssueKind,
    pub severity: Severity,
    pub cell: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub net: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rails: Vec<String>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub location: Option<Location>,
}

#[derive(Debug)]
pub struct Check {
    pub issues: Vec<Issue>,
    pub devices: usize,
    pub nets: usize,
}

#[derive(Default)]
struct Connectivity<'a> {
    terminals: usize,
    first: Option<(&'a Device, &'a str)>,
    located: Option<(&'a Device, &'a str)>,
    strap: Option<(&'a Device, &'a str)>,
    ports: Vec<&'a str>,
    drive: bool,
    power: BTreeSet<&'a str>,
    ground: BTreeSet<&'a str>,
}

pub fn check(
    circuit: &Circuit,
    top: Option<&str>,
    setup: &Setup,
    limits: &ResourceLimits,
) -> Result<Check> {
    let top = circuit.select_top(top)?;
    let hierarchy = Hierarchy::new(circuit, top, setup, limits)?;
    let cell = flatten(&hierarchy, top, limits)?;
    let mut issues = Vec::new();
    for incomplete in &hierarchy.connections {
        for pin in incomplete.missing.iter().chain(&incomplete.unexpected) {
            add(
                &mut issues,
                limits,
                Issue {
                    kind: IssueKind::UnmatchedPort,
                    severity: Severity::Error,
                    cell: incomplete.cell.clone(),
                    message: format!(
                        "{} has an unmatched connection for port {pin}",
                        incomplete.device
                    ),
                    device: Some(incomplete.device.clone()),
                    pin: Some(pin.clone()),
                    net: None,
                    rails: Vec::new(),
                    location: incomplete.location,
                },
            )?;
        }
    }

    let mut groups = DisjointSets::new(cell.nets.len());
    for device in &cell.devices {
        if device.kind == DeviceKind::Resistor
            && device.properties.get("r") == Some(&0.0)
            && let (Some(a), Some(b)) = (device.pin("A"), device.pin("B"))
        {
            groups.join(a, b);
        }
    }
    let representatives: Vec<_> = (0..cell.nets.len()).map(|net| groups.find(net)).collect();
    let mut connectivity: Vec<_> = representatives
        .iter()
        .map(|_| Connectivity::default())
        .collect();
    for (id, net) in cell.nets.iter().enumerate() {
        let group = &mut connectivity[representatives[id]];
        for name in net.names() {
            if setup.power_nets.iter().any(|entry| entry == name) {
                group.power.insert(name);
            }
            if setup.ground_nets.iter().any(|entry| entry == name) {
                group.ground.insert(name);
            }
        }
        group.drive |= !net.globals.is_empty();
    }
    for port in &cell.ports {
        let group = &mut connectivity[representatives[port.net]];
        group.ports.push(&port.name);
        group.drive = true;
    }
    for device in &cell.devices {
        for pin in &device.pins {
            let group = &mut connectivity[representatives[pin.net]];
            group.terminals += 1;
            group.first.get_or_insert((device, &pin.role));
            if device.location.is_some() {
                group.located.get_or_insert((device, &pin.role));
                if device.kind == DeviceKind::Resistor && device.properties.get("r") == Some(&0.0) {
                    group.strap.get_or_insert((device, &pin.role));
                }
            }
            group.drive |= match device.kind {
                DeviceKind::Mosfet => matches!(pin.role.as_str(), "D" | "S"),
                DeviceKind::Resistor => device.properties.get("r") != Some(&0.0),
                DeviceKind::Bjt => matches!(pin.role.as_str(), "C" | "E"),
                DeviceKind::BlackboxMacro => true,
                _ => false,
            };
        }
    }

    for (id, group) in connectivity.iter().enumerate() {
        if representatives[id] != id {
            continue;
        }
        let net = &cell.nets[id].name;
        if !group.power.is_empty() && !group.ground.is_empty() {
            let rails: Vec<_> = group
                .power
                .iter()
                .chain(&group.ground)
                .map(|name| (*name).to_owned())
                .collect();
            let witness = group.strap.or(group.located).or(group.first);
            let mut issue = issue(
                IssueKind::PowerGroundShort,
                &cell.name,
                net,
                witness,
                format!("power and ground share net {net} ({})", rails.join(", ")),
            );
            issue.rails = rails;
            add(&mut issues, limits, issue)?;
        }
        if group.ports.is_empty()
            && group.terminals == 1
            && group.power.is_empty()
            && group.ground.is_empty()
        {
            add(
                &mut issues,
                limits,
                issue(
                    IssueKind::DanglingPin,
                    &cell.name,
                    net,
                    group.located.or(group.first),
                    format!("internal net {net} terminates on only one pin"),
                ),
            )?;
        }
        if let [port] = group.ports.as_slice()
            && group.terminals == 0
        {
            let mut issue = issue(
                IssueKind::DanglingPort,
                &cell.name,
                net,
                None,
                format!("top port {port} has no attached terminal"),
            );
            issue.pin = Some((*port).to_owned());
            add(&mut issues, limits, issue)?;
        }
    }

    for device in cell
        .devices
        .iter()
        .filter(|device| device.kind == DeviceKind::Mosfet)
    {
        if let Some(net) = device.pin("G")
            && !connectivity[representatives[net]].drive
        {
            let net = &cell.nets[net].name;
            add(
                &mut issues,
                limits,
                issue(
                    IssueKind::FloatingMosGate,
                    &cell.name,
                    net,
                    Some((device, "G")),
                    format!("{} gate on {net} has no driver", device.name),
                ),
            )?;
        }
        if let Some(net) = device.pin("B") {
            let group = &connectivity[representatives[net]];
            let wrong = match setup.polarity(&device.class) {
                Some(Polarity::Nmos) => &group.power,
                Some(Polarity::Pmos) => &group.ground,
                None => continue,
            };
            let net = &cell.nets[net].name;
            if !wrong.is_empty() {
                let mut issue = issue(
                    IssueKind::WrongBulkRail,
                    &cell.name,
                    net,
                    Some((device, "B")),
                    format!("{} bulk is tied to the opposite rail on {net}", device.name),
                );
                issue.rails = wrong.iter().map(|name| (*name).to_owned()).collect();
                add(&mut issues, limits, issue)?;
            } else if !group.drive && group.power.is_empty() && group.ground.is_empty() {
                add(
                    &mut issues,
                    limits,
                    issue(
                        IssueKind::FloatingBulk,
                        &cell.name,
                        net,
                        Some((device, "B")),
                        format!("{} bulk on {net} has no well tie", device.name),
                    ),
                )?;
            }
        }
    }
    Ok(Check {
        issues,
        devices: cell.devices.len(),
        nets: cell.nets.len(),
    })
}

/// Compares the declared top-level interface against the other side of a verification run.
pub fn unmatched_ports(
    actual: &Subckt,
    expected: &Subckt,
    limits: &ResourceLimits,
) -> Result<Vec<Issue>> {
    let a: BTreeSet<_> = actual.ports.iter().map(|port| &port.name).collect();
    let b: BTreeSet<_> = expected.ports.iter().map(|port| &port.name).collect();
    let mut issues = Vec::new();
    for port in a.symmetric_difference(&b) {
        let local = actual.ports.iter().find(|p| &p.name == *port);
        let terminal = local.and_then(|port| {
            actual.devices.iter().find_map(|device| {
                device
                    .location
                    .and_then(|_| device.pins.iter().find(|pin| pin.net == port.net))
                    .map(|pin| (device, pin.role.as_str()))
            })
        });
        let net = local.map_or(port.as_str(), |port| actual.nets[port.net].name.as_str());
        let message = if local.is_some() {
            format!("top port {port} is absent from the reference interface")
        } else {
            format!("top port {port} required by the reference interface is missing")
        };
        let mut missing = issue(
            IssueKind::UnmatchedPort,
            &actual.name,
            net,
            terminal,
            message,
        );
        missing.pin = Some((*port).clone());
        add(&mut issues, limits, missing)?;
    }
    Ok(issues)
}

fn issue(
    kind: IssueKind,
    cell: &str,
    net: &str,
    terminal: Option<(&Device, &str)>,
    message: String,
) -> Issue {
    Issue {
        kind,
        severity: Severity::Error,
        cell: cell.into(),
        message,
        device: terminal.map(|(device, _)| device.name.clone()),
        pin: terminal.map(|(_, pin)| pin.to_owned()),
        net: Some(net.into()),
        rails: Vec::new(),
        location: terminal.and_then(|(device, _)| device.location),
    }
}

fn add(issues: &mut Vec<Issue>, limits: &ResourceLimits, issue: Issue) -> Result<()> {
    if issues.len() >= limits.max_diagnostics {
        return Err(Error::limit("max_diagnostics"));
    }
    issues.push(issue);
    Ok(())
}
