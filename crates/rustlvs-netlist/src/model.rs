use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::Path;

pub type Result<T> = std::result::Result<T, Error>;
pub type NetId = usize;

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Error {
    pub code: &'static str,
    pub message: String,
}

impl Error {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn limit(resource: &'static str) -> Self {
        Self::new(resource, format!("resource limit exceeded: {resource}"))
    }

    pub fn at(self, source: impl fmt::Display) -> Self {
        Self::new(self.code, format!("{source}: {}", self.message))
    }
}

impl fmt::Display for Error {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for Error {}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ResourceLimits {
    pub max_bytes: usize,
    pub max_lines: usize,
    pub max_line_bytes: usize,
    pub max_files: usize,
    pub max_devices: usize,
    pub max_nodes: usize,
    pub max_pins: usize,
    pub max_cells: usize,
    pub max_depth: usize,
    pub max_backtracks: usize,
    pub max_wl_iters: usize,
    pub max_wl_work: usize,
    pub max_pair_nodes: usize,
    pub max_pair_work: usize,
    pub max_hierarchy_pairs: usize,
    pub max_reduction_rounds: usize,
    pub max_diagnostics: usize,
    pub max_extraction_ms: u64,
}

impl Default for ResourceLimits {
    fn default() -> Self {
        Self {
            max_bytes: 128 * 1024 * 1024,
            max_lines: 4_000_000,
            max_line_bytes: 1024 * 1024,
            max_files: 512,
            max_devices: 2_000_000,
            max_nodes: 5_000_000,
            max_pins: 12_000_000,
            max_cells: 100_000,
            max_depth: 96,
            max_backtracks: 1_000_000,
            max_wl_iters: 96,
            max_wl_work: 150_000_000,
            max_pair_nodes: 40,
            max_pair_work: 25_000_000,
            max_hierarchy_pairs: 100_000,
            max_reduction_rounds: 64,
            max_diagnostics: 2_000,
            max_extraction_ms: 120_000,
        }
    }
}

impl ResourceLimits {
    pub(crate) fn depth(&self) -> usize {
        self.max_depth.min(96)
    }
}

pub fn read_bounded(path: &Path, max_bytes: usize) -> Result<String> {
    let source =
        File::open(path).map_err(|e| Error::new("input_io", e.to_string()).at(path.display()))?;
    let mut buffer = Vec::new();
    source
        .take((max_bytes as u64).saturating_add(1))
        .read_to_end(&mut buffer)
        .map_err(|e| Error::new("input_io", e.to_string()).at(path.display()))?;
    if buffer.len() > max_bytes {
        return Err(Error::limit("max_bytes").at(path.display()));
    }
    String::from_utf8(buffer)
        .map_err(|e| Error::new("input_encoding", e.to_string()).at(path.display()))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaseMode {
    #[default]
    Insensitive,
    Preserve,
}

impl CaseMode {
    pub fn identifier(self, name: &str) -> String {
        match self {
            Self::Insensitive => name.to_ascii_lowercase(),
            Self::Preserve => name.to_owned(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
pub enum DeviceKind {
    Mosfet,
    Resistor,
    Capacitor,
    Diode,
    Bjt,
    SubcktInst,
    BlackboxMacro,
}

impl DeviceKind {
    pub fn is_instance(self) -> bool {
        matches!(self, Self::SubcktInst | Self::BlackboxMacro)
    }

    pub fn terminals(self) -> &'static [&'static str] {
        match self {
            Self::Mosfet => &["D", "G", "S", "B"],
            Self::Resistor | Self::Capacitor => &["A", "B"],
            Self::Diode => &["A", "K"],
            Self::Bjt => &["C", "B", "E", "S"],
            Self::SubcktInst | Self::BlackboxMacro => &[],
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Location {
    pub x_dbu: i64,
    pub y_dbu: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Net {
    pub name: String,
    pub aliases: BTreeSet<String>,
    pub globals: BTreeSet<String>,
}

impl Net {
    pub fn names(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.name.as_str()).chain(self.aliases.iter().map(String::as_str))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Pin {
    pub role: String,
    pub net: NetId,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Port {
    pub name: String,
    pub net: NetId,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Origin {
    pub device: String,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub location: Option<Location>,
}

#[derive(Clone, Debug)]
pub struct Device {
    pub name: String,
    pub kind: DeviceKind,
    pub class: String,
    pub pins: Vec<Pin>,
    pub properties: BTreeMap<String, f64>,
    pub location: Option<Location>,
    pub origins: Vec<Origin>,
    pub length_range: Option<(f64, f64)>,
}

impl Device {
    pub fn new(name: String, kind: DeviceKind, class: String) -> Self {
        Self {
            name,
            kind,
            class,
            pins: Vec::new(),
            properties: BTreeMap::new(),
            location: None,
            origins: Vec::new(),
            length_range: None,
        }
    }

    pub fn sources(&self) -> impl Iterator<Item = Origin> + '_ {
        self.origins
            .is_empty()
            .then(|| Origin {
                device: self.name.clone(),
                location: self.location,
            })
            .into_iter()
            .chain(self.origins.iter().cloned())
    }

    pub fn pin(&self, role: &str) -> Option<NetId> {
        self.pins
            .iter()
            .find(|pin| pin.role == role)
            .map(|pin| pin.net)
    }
}

#[derive(Clone, Debug)]
pub struct Subckt {
    pub name: String,
    pub ports: Vec<Port>,
    pub nets: Vec<Net>,
    pub devices: Vec<Device>,
    net_index: BTreeMap<String, NetId>,
}

impl Subckt {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ports: Vec::new(),
            nets: Vec::new(),
            devices: Vec::new(),
            net_index: BTreeMap::new(),
        }
    }

    pub fn net(&mut self, name: impl Into<String>) -> NetId {
        let name = name.into();
        *self.net_index.entry(name.clone()).or_insert_with(|| {
            let id = self.nets.len();
            self.nets.push(Net {
                name,
                aliases: BTreeSet::new(),
                globals: BTreeSet::new(),
            });
            id
        })
    }

    pub fn net_id(&self, name: &str) -> Option<NetId> {
        self.net_index.get(name).copied()
    }

    pub fn add_alias(&mut self, net: NetId, name: String) {
        if self.nets[net].name != name {
            self.net_index.insert(name.clone(), net);
            self.nets[net].aliases.insert(name);
        }
    }

    pub fn retain_used_nets(&mut self, keep_globals: bool) {
        let mut used = vec![false; self.nets.len()];
        for pin in self.devices.iter().flat_map(|device| &device.pins) {
            used[pin.net] = true;
        }
        for port in &self.ports {
            used[port.net] = true;
        }
        let mut ids = vec![0; self.nets.len()];
        let mut nets = Vec::with_capacity(self.nets.len());
        self.net_index.clear();
        for (old, net) in std::mem::take(&mut self.nets).into_iter().enumerate() {
            if used[old] || (keep_globals && !net.globals.is_empty()) {
                let id = nets.len();
                ids[old] = id;
                for name in net.names() {
                    self.net_index.insert(name.to_owned(), id);
                }
                nets.push(net);
            }
        }
        for pin in self.devices.iter_mut().flat_map(|device| &mut device.pins) {
            pin.net = ids[pin.net];
        }
        for port in &mut self.ports {
            port.net = ids[port.net];
        }
        self.nets = nets;
    }
}

#[derive(Clone, Debug, Default)]
pub struct Circuit {
    pub cells: BTreeMap<String, Subckt>,
    pub tops: Vec<String>,
    pub dbu_per_micron: Option<f64>,
    pub case: CaseMode,
}

impl Circuit {
    pub fn select_top(&self, top: Option<&str>) -> Result<&str> {
        if let Some(top) = top {
            let name = self.case.identifier(top);
            return self
                .cells
                .get_key_value(&name)
                .map(|(key, _)| key.as_str())
                .ok_or_else(|| Error::new("unknown_top", format!("top cell {top} is undefined")));
        }
        match self.tops.as_slice() {
            [top] => Ok(top),
            [] => Err(Error::new(
                "missing_top",
                "input has no selectable top cell",
            )),
            tops => Err(Error::new(
                "ambiguous_top",
                format!("select a top cell from {}", tops.join(", ")),
            )),
        }
    }
}

#[derive(Default)]
pub(crate) struct ReadBudget {
    pub bytes: usize,
    pub lines: usize,
    pub files: usize,
    pub devices: usize,
    pub nodes: usize,
    pub pins: usize,
}

impl ReadBudget {
    pub fn input(&mut self, text: &str, limits: &ResourceLimits) -> Result<()> {
        debit(&mut self.files, 1, limits.max_files, "max_files")?;
        debit(&mut self.bytes, text.len(), limits.max_bytes, "max_bytes")?;
        for line in text.lines() {
            if line.len() > limits.max_line_bytes {
                return Err(Error::limit("max_line_bytes"));
            }
            debit(&mut self.lines, 1, limits.max_lines, "max_lines")?;
        }
        Ok(())
    }

    pub fn cell(&mut self, cell: &Subckt, limits: &ResourceLimits) -> Result<()> {
        debit(
            &mut self.devices,
            cell.devices.len(),
            limits.max_devices,
            "max_devices",
        )?;
        debit(
            &mut self.nodes,
            cell.nets.len(),
            limits.max_nodes,
            "max_nodes",
        )?;
        debit(
            &mut self.nodes,
            cell.devices.len(),
            limits.max_nodes,
            "max_nodes",
        )?;
        for device in &cell.devices {
            debit(
                &mut self.pins,
                device.pins.len(),
                limits.max_pins,
                "max_pins",
            )?;
        }
        Ok(())
    }
}

pub fn debit(used: &mut usize, amount: usize, max: usize, name: &'static str) -> Result<()> {
    *used = used
        .checked_add(amount)
        .filter(|total| *total <= max)
        .ok_or_else(|| Error::limit(name))?;
    Ok(())
}

pub struct DisjointSets(Vec<usize>);

impl DisjointSets {
    pub fn new(size: usize) -> Self {
        Self((0..size).collect())
    }

    pub fn find(&mut self, mut id: usize) -> usize {
        while self.0[id] != id {
            self.0[id] = self.0[self.0[id]];
            id = self.0[id];
        }
        id
    }

    pub fn join(&mut self, a: usize, b: usize) {
        let first = self.find(a);
        let second = self.find(b);
        self.0[first.max(second)] = first.min(second);
    }
}
