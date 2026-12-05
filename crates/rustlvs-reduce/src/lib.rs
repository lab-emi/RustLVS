//! Deterministic electrical normalization and series/parallel reduction.
#![deny(unsafe_code)]

use rustlvs_netlist::{
    Device, DeviceKind, Error, NetId, Pin, ResourceLimits, Result, Setup, Subckt,
};
use std::collections::{BTreeMap, BTreeSet};

pub const MULTIPLICITY: &str = "m*nf";
const JUNCTION: [&str; 4] = ["as", "ad", "ps", "pd"];
const ADDITIVE: [&str; 6] = ["area", "perim", "as", "ad", "ps", "pd"];

pub fn reduce(mut cell: Subckt, setup: &Setup, limits: &ResourceLimits) -> Result<Subckt> {
    if !setup.short_classes.is_empty() {
        let mut parent: Vec<usize> = (0..cell.nets.len()).collect();
        let find = |parent: &mut [usize], mut x: usize| -> usize {
            while parent[x] != x {
                parent[x] = parent[parent[x]];
                x = parent[x];
            }
            x
        };
        let mut kept = Vec::with_capacity(cell.devices.len());
        let mut merged = false;
        for device in cell.devices {
            if !device.kind.is_instance()
                && device.pins.len() == 2
                && (setup.shorted(&device.class)
                    || setup.shorted(setup.canonical_class(&device.class)))
            {
                let a = find(&mut parent, device.pins[0].net);
                let b = find(&mut parent, device.pins[1].net);
                if a != b {
                    let (root, child) = if a < b { (a, b) } else { (b, a) };
                    parent[child] = root;
                    merged = true;
                }
                continue;
            }
            kept.push(device);
        }
        cell.devices = kept;
        if merged {
            let roots: Vec<usize> = (0..parent.len()).map(|i| find(&mut parent, i)).collect();
            for (old, &root) in roots.iter().enumerate() {
                if old != root {
                    let globals = std::mem::take(&mut cell.nets[old].globals);
                    cell.nets[root].globals.extend(globals);
                    let names: Vec<String> = cell.nets[old].names().map(str::to_owned).collect();
                    for name in names {
                        cell.add_alias(root, name);
                    }
                }
            }
            for pin in cell.devices.iter_mut().flat_map(|device| &mut device.pins) {
                pin.net = roots[pin.net];
            }
            for port in &mut cell.ports {
                port.net = roots[port.net];
            }
        }
    }
    let protected: BTreeSet<_> = cell
        .ports
        .iter()
        .map(|port| port.net)
        .chain(
            cell.nets
                .iter()
                .enumerate()
                .filter(|(_, net)| !net.globals.is_empty())
                .map(|(id, _)| id),
        )
        .collect();
    let mut degree = vec![0usize; cell.nets.len()];
    for (device_id, device) in cell.devices.iter().enumerate() {
        for pin in &device.pins {
            let owner = &mut degree[pin.net];
            if *owner == 0 {
                *owner = device_id + 1;
            } else if *owner != device_id + 1 {
                *owner = usize::MAX;
            }
        }
    }
    let mut devices = Vec::new();
    for mut device in cell.devices {
        if setup.ignored(&device.class)
            || setup.ignored(setup.canonical_class(&device.class))
            || (device
                .properties
                .get("dummy")
                .is_some_and(|&dummy| dummy != 0.0)
                && device
                    .pins
                    .iter()
                    .all(|pin| degree[pin.net] != usize::MAX && !protected.contains(&pin.net)))
        {
            continue;
        }
        if !device.kind.is_instance() {
            device.class = setup.canonical_class(&device.class).to_owned();
            normalize(&mut device, &cell.nets, setup)?;
        }
        devices.push(device);
    }
    let mut devices = parallel_mos(devices, setup)?;
    let mut rounds = 0;
    while devices
        .iter()
        .any(|device| passive_value(device, setup).is_some())
    {
        if rounds == limits.max_reduction_rounds {
            return Err(Error::limit("max_reduction_rounds").at(&cell.name));
        }
        rounds += 1;
        let before = devices.len();
        devices = parallel_passives(devices, setup)?;
        devices = series_passives(devices, cell.nets.len(), &protected, setup)?;
        if before == devices.len() {
            break;
        }
    }
    cell.devices = devices;
    cell.retain_used_nets(true);
    Ok(cell)
}

fn normalize(device: &mut Device, nets: &[rustlvs_netlist::Net], setup: &Setup) -> Result<()> {
    let m = device.properties.remove("m").unwrap_or(1.0);
    let nf = device.properties.remove("nf").unwrap_or(1.0);
    let count = finite(m * nf, device)?;
    if count <= 0.0 {
        return Err(Error::new(
            "invalid_multiplicity",
            format!("invalid effective multiplicity on {}", device.name),
        ));
    }
    device.properties.insert(MULTIPLICITY.into(), count);
    if device.kind == DeviceKind::Mosfet {
        if let Some(&width) = device.properties.get("w") {
            let effective = finite(width * count, device)?;
            if width != 0.0 && effective == 0.0 {
                return Err(Error::new(
                    "invalid_reduction",
                    format!("effective width underflow on {}", device.name),
                ));
            }
            device.properties.insert("w".into(), effective);
        }
        if let Some(&length) = device.properties.get("l") {
            device.length_range = Some((length, length));
        }
        if !setup.compare_junction_geometry {
            for property in JUNCTION {
                device.properties.remove(property);
            }
        }
        if let Some([a, b]) = setup.symmetric(device.kind, &device.class)
            && let (Some(a), Some(b)) = (device.pin(a), device.pin(b))
            && nets[a].name > nets[b].name
        {
            for pin in &mut device.pins {
                pin.net = if pin.role == "D" {
                    b
                } else if pin.role == "S" {
                    a
                } else {
                    pin.net
                };
            }
            swap_properties(device, "as", "ad");
            swap_properties(device, "ps", "pd");
        }
    }
    if let Some((key, value)) = passive_value(device, setup) {
        let effective = if device.kind == DeviceKind::Resistor {
            value / count
        } else {
            value * count
        };
        let effective = finite(effective, device)?;
        if effective <= 0.0 {
            return Err(Error::new(
                "invalid_reduction",
                format!("passive value underflow on {}", device.name),
            ));
        }
        device.properties.insert(key.into(), effective);
    }
    Ok(())
}

fn swap_properties(device: &mut Device, a: &str, b: &str) {
    let values = [device.properties.remove(a), device.properties.remove(b)];
    for (name, value) in [(b, values[0]), (a, values[1])] {
        if let Some(value) = value {
            device.properties.insert(name.into(), value);
        }
    }
}

fn finite(value: f64, device: &Device) -> Result<f64> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(Error::new(
            "invalid_reduction",
            format!("nonfinite effective value on {}", device.name),
        ))
    }
}

fn passive_value(device: &Device, setup: &Setup) -> Option<(&'static str, f64)> {
    let key = match device.kind {
        DeviceKind::Resistor => "r",
        DeviceKind::Capacitor => "c",
        _ => return None,
    };
    (device.pins.len() == 2
        && setup.symmetric(device.kind, &device.class).is_some()
        && device
            .properties
            .keys()
            .all(|name| name == key || name == MULTIPLICITY))
    .then(|| {
        device
            .properties
            .get(key)
            .copied()
            .filter(|&value| value > 0.0)
            .map(|value| (key, value))
    })
    .flatten()
}

type MosKey = (String, NetId, NetId, NetId, NetId, u8);

fn parallel_mos(devices: Vec<Device>, setup: &Setup) -> Result<Vec<Device>> {
    let mut others = Vec::new();
    let mut groups = BTreeMap::<MosKey, Vec<Device>>::new();
    for device in devices {
        if device.kind == DeviceKind::Mosfet
            && let (Some(d), Some(g), Some(s), Some(b)) = (
                device.pin("D"),
                device.pin("G"),
                device.pin("S"),
                device.pin("B"),
            )
            && device.properties.contains_key("w")
            && device.properties.contains_key("l")
        {
            let (d, s) = if setup.symmetric(device.kind, &device.class).is_some() {
                (d.min(s), d.max(s))
            } else {
                (d, s)
            };
            let mask = ADDITIVE.iter().enumerate().fold(0, |mask, (bit, &name)| {
                mask | (u8::from(device.properties.contains_key(name)) << bit)
            });
            groups
                .entry((device.class.clone(), g, b, d, s, mask))
                .or_default()
                .push(device);
        } else {
            others.push(device);
        }
    }
    for mut group in groups.into_values() {
        group.sort_by(|a, b| {
            a.properties["l"]
                .total_cmp(&b.properties["l"])
                .then_with(|| a.properties["w"].total_cmp(&b.properties["w"]))
                .then_with(|| a.name.cmp(&b.name))
        });
        let mut group = group.into_iter().peekable();
        while let Some(mut head) = group.next() {
            let low = head.properties["l"];
            while let Some(next) =
                group.next_if(|next| setup.tolerances.equivalent("l", low, next.properties["l"]))
            {
                let high = next.properties["l"];
                for prop in ["w", MULTIPLICITY].into_iter().chain(ADDITIVE) {
                    if let (Some(&a), Some(&b)) =
                        (head.properties.get(prop), next.properties.get(prop))
                    {
                        let value = finite(a + b, &head)?;
                        head.properties.insert(prop.into(), value);
                    }
                }
                remember(&mut head, next);
                head.length_range = Some((low, high));
            }
            others.push(head);
        }
    }
    Ok(others)
}

type PassiveKey = (DeviceKind, String, NetId, NetId);

fn parallel_passives(devices: Vec<Device>, setup: &Setup) -> Result<Vec<Device>> {
    let mut others = Vec::new();
    let mut groups = BTreeMap::<PassiveKey, Vec<Device>>::new();
    for device in devices {
        if passive_value(&device, setup).is_some() {
            let a = device.pins[0].net;
            let b = device.pins[1].net;
            groups
                .entry((device.kind, device.class.clone(), a.min(b), a.max(b)))
                .or_default()
                .push(device);
        } else {
            others.push(device);
        }
    }
    for ((kind, _, _, _), mut group) in groups {
        let key = if kind == DeviceKind::Resistor {
            "r"
        } else {
            "c"
        };
        group.sort_by(|a, b| {
            a.properties[key]
                .total_cmp(&b.properties[key])
                .then_with(|| a.name.cmp(&b.name))
        });
        let mut group = group.into_iter();
        if let Some(mut left) = group.next() {
            for right in group {
                combine(&mut left, right, key, kind == DeviceKind::Resistor)?;
            }
            others.push(left);
        }
    }
    Ok(others)
}

fn series_passives(
    devices: Vec<Device>,
    nets: usize,
    protected: &BTreeSet<NetId>,
    setup: &Setup,
) -> Result<Vec<Device>> {
    let mut incidence = vec![Vec::<usize>::new(); nets];
    for (index, device) in devices.iter().enumerate() {
        for pin in &device.pins {
            incidence[pin.net].push(index);
        }
    }
    let mut ready: BTreeSet<_> = (0..nets)
        .filter(|net| incidence[*net].len() == 2 && !protected.contains(net))
        .collect();
    let mut devices: Vec<_> = devices.into_iter().map(Some).collect();
    while let Some(net) = ready.pop_first() {
        let [a, b] = incidence[net].as_slice() else {
            continue;
        };
        let (a, b) = (*a, *b);
        if a == b {
            continue;
        }
        let (Some(left), Some(right)) = (&devices[a], &devices[b]) else {
            continue;
        };
        if left.kind != right.kind || left.class != right.class {
            continue;
        }
        let Some((key, _)) = passive_value(left, setup) else {
            continue;
        };
        if passive_value(right, setup).is_none() {
            continue;
        }
        let endpoints = [left, right].map(|device| {
            device
                .pins
                .iter()
                .find(|pin| pin.net != net)
                .map(|pin| pin.net)
        });
        let [Some(first), Some(last)] = endpoints else {
            continue;
        };
        if first == last {
            continue;
        }
        let (Some(mut left), Some(right)) = (devices[a].take(), devices[b].take()) else {
            continue;
        };
        let harmonic = left.kind == DeviceKind::Capacitor;
        // Keep the longer provenance buffer when contracting long chains.
        if right.origins.len() > left.origins.len() {
            let mut largest = right;
            combine(&mut largest, left, key, harmonic)?;
            left = largest;
        } else {
            combine(&mut left, right, key, harmonic)?;
        }
        left.pins = vec![
            Pin {
                role: "A".into(),
                net: first,
            },
            Pin {
                role: "B".into(),
                net: last,
            },
        ];
        devices[a] = Some(left);
        incidence[net].clear();
        // Map old representatives lazily so high-fanout rails are never rescanned.
        if incidence[last].len() == 2 {
            for index in &mut incidence[last] {
                if *index == b {
                    *index = a;
                }
            }
        }
    }
    Ok(devices.into_iter().flatten().collect())
}

fn combine(left: &mut Device, right: Device, key: &str, harmonic: bool) -> Result<()> {
    let a = left.properties[key];
    let b = right.properties[key];
    let value = if harmonic {
        a.min(b) / (1.0 + a.min(b) / a.max(b))
    } else {
        a + b
    };
    let value = finite(value, left)?;
    if value <= 0.0 {
        return Err(Error::new(
            "invalid_reduction",
            format!("passive value underflow on {}", left.name),
        ));
    }
    left.properties.insert(key.into(), value);
    remember(left, right);
    Ok(())
}

fn remember(left: &mut Device, mut right: Device) {
    if left.origins.is_empty() {
        let source = left.sources().next();
        left.origins.extend(source);
    }
    if right.origins.is_empty() {
        left.origins.extend(right.sources());
    } else {
        left.origins.append(&mut right.origins);
    }
    left.location = left.location.or(right.location);
}
