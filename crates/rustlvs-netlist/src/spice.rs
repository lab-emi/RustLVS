use crate::expr::{evaluate, parameters};
use crate::model::{ReadBudget, debit};
use crate::{
    Circuit, Device, DeviceKind, Error, Location, Pin, Port, ResourceLimits, Result, Setup, Subckt,
    number, read_bounded,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const ROOT: &str = "$spice_top";

pub fn parse_spice(text: &str, setup: &Setup, limits: &ResourceLimits) -> Result<Circuit> {
    let mut parser = Reader::new(setup, limits);
    parser.source(Path::new("<spice>"), text, true, 0)?;
    parser.finish()
}

/// Reads a primary netlist, its includes, and optional schematic library files.
pub fn read_spice(
    path: &Path,
    libraries: &[PathBuf],
    setup: &Setup,
    limits: &ResourceLimits,
) -> Result<Circuit> {
    let mut parser = Reader::new(setup, limits);
    parser.file(path, true, 0)?;
    for library in libraries {
        parser.file(library, false, 0)?;
    }
    parser.finish()
}

#[derive(Default)]
struct RawCell {
    ports: Vec<String>,
    parameters: BTreeMap<String, String>,
    body: Vec<Line>,
    aliases: Vec<Vec<String>>,
}

struct Line {
    code: String,
    location: Option<Location>,
    source: String,
}

struct Reader<'a> {
    setup: &'a Setup,
    limits: &'a ResourceLimits,
    budget: ReadBudget,
    physical_devices: usize,
    cells: BTreeMap<String, RawCell>,
    primary_cells: BTreeSet<String>,
    active: Option<String>,
    root: RawCell,
    globals: BTreeSet<String>,
    parameters: BTreeMap<String, String>,
    models: BTreeMap<String, DeviceKind>,
    files: BTreeSet<PathBuf>,
    include_stack: BTreeSet<PathBuf>,
    dbu: Option<f64>,
}

impl<'a> Reader<'a> {
    fn new(setup: &'a Setup, limits: &'a ResourceLimits) -> Self {
        Self {
            setup,
            limits,
            budget: ReadBudget::default(),
            physical_devices: 0,
            cells: BTreeMap::new(),
            primary_cells: BTreeSet::new(),
            active: None,
            root: RawCell::default(),
            globals: BTreeSet::from(["0".into()]),
            parameters: BTreeMap::new(),
            models: BTreeMap::new(),
            files: BTreeSet::new(),
            include_stack: BTreeSet::new(),
            dbu: None,
        }
    }

    fn file(&mut self, path: &Path, primary: bool, depth: usize) -> Result<()> {
        if depth > self.limits.depth() {
            return Err(Error::limit("max_depth").at(path.display()));
        }
        let canonical = path
            .canonicalize()
            .map_err(|error| Error::new("input_io", error.to_string()).at(path.display()))?;
        if self.include_stack.contains(&canonical) {
            return Err(Error::new("include_cycle", "cyclic SPICE include").at(path.display()));
        }
        if !self.files.insert(canonical.clone()) {
            return Ok(());
        }
        self.include_stack.insert(canonical.clone());
        let source = read_bounded(
            &canonical,
            self.limits.max_bytes.saturating_sub(self.budget.bytes),
        )?;
        let result = self.source(&canonical, &source, primary, depth);
        self.include_stack.remove(&canonical);
        result
    }

    fn source(&mut self, path: &Path, text: &str, primary: bool, depth: usize) -> Result<()> {
        self.budget
            .input(text, self.limits)
            .map_err(|error| error.at(path.display()))?;
        let mut pending = None::<Line>;
        let mut next_location = None;
        let mut leading_locations = None;
        for (index, line) in text.lines().enumerate() {
            let line = line.trim();
            let origin = || format!("{}:{}", path.display(), index + 1);
            let (code, comment) = split_comment(line);
            let location = coordinates(comment).map_err(|error| error.at(origin()))?;
            if code.is_empty() {
                if let Some(value) = comment
                    .trim_start_matches(['*', '$', ';', ' '])
                    .strip_prefix("dbu_per_micron=")
                {
                    let scale = number(value)?;
                    if scale <= 0.0 || self.dbu.is_some_and(|dbu| dbu != scale) {
                        return Err(
                            Error::new("invalid_dbu", "invalid or conflicting DBU scale")
                                .at(origin()),
                        );
                    }
                    self.dbu = Some(scale);
                }
                if let Some(location) = location {
                    let previous = pending
                        .as_mut()
                        .filter(|previous| !previous.code.starts_with('.'));
                    let leading = *leading_locations.get_or_insert(previous.is_none());
                    if !leading
                        && let Some(previous) = previous
                        && previous.location.is_none()
                    {
                        previous.location = Some(location);
                    } else {
                        next_location = Some(location);
                    }
                }
                continue;
            }
            if let Some(continuation) = code.strip_prefix('+') {
                let previous = pending.as_mut().ok_or_else(|| {
                    Error::new("spice_syntax", "continuation has no preceding statement")
                        .at(origin())
                })?;
                if previous
                    .code
                    .len()
                    .saturating_add(continuation.len())
                    .saturating_add(1)
                    > self.limits.max_line_bytes
                {
                    return Err(Error::limit("max_line_bytes").at(origin()));
                }
                previous.code.push(' ');
                previous.code.push_str(continuation.trim());
                previous.location = location.or(previous.location);
            } else {
                if let Some(previous) = pending.take()
                    && !self.statement(previous, path, primary, depth)?
                {
                    return Ok(());
                }
                pending = Some(Line {
                    code: code.to_owned(),
                    location: location.or(next_location.take()),
                    source: origin(),
                });
            }
        }
        if let Some(previous) = pending {
            self.statement(previous, path, primary, depth)?;
        }
        Ok(())
    }

    fn statement(&mut self, line: Line, path: &Path, primary: bool, depth: usize) -> Result<bool> {
        let source = line.source.clone();
        self.parse_statement(line, path, primary, depth)
            .map_err(|error| error.at(source))
    }

    fn parse_statement(
        &mut self,
        line: Line,
        path: &Path,
        primary: bool,
        depth: usize,
    ) -> Result<bool> {
        let norm = |name: &str| self.setup.case.identifier(name);
        let tokens = tokens(&line.code)?;
        let Some((head, tail)) = tokens.split_first() else {
            return Ok(true);
        };
        if !head.starts_with('.') {
            debit(
                &mut self.physical_devices,
                1,
                self.limits.max_devices,
                "max_devices",
            )?;
            self.current().body.push(line);
            return Ok(true);
        }
        match head.to_ascii_lowercase().as_str() {
            ".subckt" => {
                if self.active.is_some() || tail.is_empty() {
                    return Err(Error::new("spice_syntax", "nested or unnamed .subckt"));
                }
                let name = norm(&tail[0]);
                if self.cells.contains_key(&name) || name == ROOT {
                    return Err(Error::new(
                        "duplicate_cell",
                        format!("duplicate cell {name}"),
                    ));
                }
                if self.cells.len() == self.limits.max_cells {
                    return Err(Error::limit("max_cells"));
                }
                let (positional, parameters) = assignments(&tail[1..])?;
                let ports: Vec<_> = positional.into_iter().map(|name| norm(&name)).collect();
                if ports.iter().collect::<BTreeSet<_>>().len() != ports.len() {
                    return Err(Error::new(
                        "duplicate_port",
                        format!("duplicate ports in {name}"),
                    ));
                }
                self.cells.insert(
                    name.clone(),
                    RawCell {
                        ports,
                        parameters,
                        ..RawCell::default()
                    },
                );
                if primary {
                    self.primary_cells.insert(name.clone());
                }
                self.active = Some(name);
            }
            ".ends" => {
                let active = self
                    .active
                    .take()
                    .ok_or_else(|| Error::new("spice_syntax", ".ends outside a subcircuit"))?;
                if tail.len() > 1 || tail.first().is_some_and(|name| norm(name) != active) {
                    return Err(Error::new(
                        "spice_syntax",
                        format!(".ends does not name {active}"),
                    ));
                }
            }
            ".include" | ".inc" => {
                if tail.len() != 1 {
                    return Err(Error::new("spice_syntax", ".include requires one path"));
                }
                let include = tail[0].trim_matches(['\'', '"']);
                self.file(
                    &path
                        .parent()
                        .unwrap_or_else(|| Path::new("."))
                        .join(include),
                    false,
                    depth + 1,
                )?;
            }
            ".global" => {
                self.globals.extend(tail.iter().map(|name| norm(name)));
            }
            ".param" => {
                let (positional, assignments) = assignments(tail)?;
                if !positional.is_empty() || assignments.is_empty() {
                    return Err(Error::new("spice_syntax", ".param requires assignments"));
                }
                if self.active.is_some() {
                    self.current().parameters.extend(assignments);
                } else {
                    self.parameters.extend(assignments);
                }
            }
            ".connect" => {
                if tail.len() < 2 {
                    return Err(Error::new(
                        "spice_syntax",
                        ".connect requires at least two nets",
                    ));
                }
                self.current()
                    .aliases
                    .push(tail.iter().map(|name| norm(name)).collect());
            }
            ".model" => {
                if tail.len() < 2 {
                    return Err(Error::new(
                        "spice_syntax",
                        ".model requires a name and a type",
                    ));
                }
                let kind = match tail[1]
                    .split('(')
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .as_str()
                {
                    "nmos" | "pmos" | "nch" | "pch" => Some(DeviceKind::Mosfet),
                    "npn" | "pnp" => Some(DeviceKind::Bjt),
                    "d" | "diode" => Some(DeviceKind::Diode),
                    "r" | "res" => Some(DeviceKind::Resistor),
                    "c" | "cap" => Some(DeviceKind::Capacitor),
                    _ => None,
                };
                if let Some(kind) = kind {
                    self.models.insert(norm(&tail[0]), kind);
                }
            }
            ".end" => {
                if self.active.is_some() {
                    return Err(Error::new("spice_syntax", ".end inside a subcircuit"));
                }
                return Ok(false);
            }
            ".title" | ".temp" | ".op" | ".ac" | ".dc" | ".tran" | ".save" | ".print"
            | ".probe" => {}
            _ => {
                return Err(Error::new(
                    "unsupported_spice_directive",
                    format!("unsupported directive {head}"),
                ));
            }
        }
        Ok(true)
    }

    fn current(&mut self) -> &mut RawCell {
        self.active
            .as_ref()
            .and_then(|name| self.cells.get_mut(name))
            .unwrap_or(&mut self.root)
    }

    fn finish(mut self) -> Result<Circuit> {
        if let Some(cell) = self.active {
            return Err(Error::new(
                "spice_syntax",
                format!("missing .ends for {cell}"),
            ));
        }
        let root = !self.root.body.is_empty() || !self.root.aliases.is_empty();
        if root {
            if self.cells.len() == self.limits.max_cells {
                return Err(Error::limit("max_cells"));
            }
            self.cells.insert(ROOT.to_owned(), self.root);
        }
        let mut compiler = Compiler {
            setup: self.setup,
            limits: self.limits,
            budget: self.budget,
            raw: &self.cells,
            models: &self.models,
            globals: &self.globals,
            parameters: parameters(&BTreeMap::new(), &self.parameters, &BTreeMap::new())?,
            active: BTreeSet::new(),
            variants: BTreeMap::new(),
            cells: BTreeMap::new(),
        };
        for name in self.cells.keys() {
            compiler.compile(name, &BTreeMap::new())?;
        }
        let base: BTreeMap<_, _> = compiler
            .variants
            .iter()
            .map(|((name, _), variant)| (variant.as_str(), name.as_str()))
            .collect();
        let referenced: BTreeSet<_> = compiler
            .cells
            .values()
            .flat_map(|cell| &cell.devices)
            .filter(|device| device.kind.is_instance())
            .map(|device| {
                base.get(device.class.as_str())
                    .copied()
                    .unwrap_or(&device.class)
            })
            .collect();
        let tops = if root {
            vec![ROOT.to_owned()]
        } else {
            self.primary_cells
                .into_iter()
                .filter(|cell| !referenced.contains(cell.as_str()))
                .collect()
        };
        Ok(Circuit {
            cells: compiler.cells,
            tops,
            dbu_per_micron: self.dbu,
            case: self.setup.case,
        })
    }
}

type Variant = (String, Vec<(String, u64)>);

struct Compiler<'a> {
    setup: &'a Setup,
    limits: &'a ResourceLimits,
    budget: ReadBudget,
    raw: &'a BTreeMap<String, RawCell>,
    models: &'a BTreeMap<String, DeviceKind>,
    globals: &'a BTreeSet<String>,
    parameters: BTreeMap<String, f64>,
    active: BTreeSet<String>,
    variants: BTreeMap<Variant, String>,
    cells: BTreeMap<String, Subckt>,
}

impl Compiler<'_> {
    fn compile(&mut self, name: &str, overrides: &BTreeMap<String, f64>) -> Result<String> {
        let variant = (
            name.to_owned(),
            overrides
                .iter()
                .map(|(key, value)| (key.clone(), value.to_bits()))
                .collect(),
        );
        if let Some(compiled) = self.variants.get(&variant) {
            return Ok(compiled.clone());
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
        let raw = &self.raw[name];
        if overrides
            .keys()
            .any(|key| !raw.parameters.contains_key(key))
        {
            return Err(Error::new(
                "undefined_parameter",
                format!("unknown parameter override for {name}"),
            ));
        }
        if self.variants.len() + self.active.len() > self.limits.max_cells {
            return Err(Error::limit("max_cells"));
        }
        let env = parameters(&self.parameters, &raw.parameters, overrides)
            .map_err(|error| error.at(name))?;
        let compiled = if overrides.is_empty() {
            name.to_owned()
        } else {
            let mut candidate = format!("{name}$lvs_variant_{}", self.variants.len());
            while self.raw.contains_key(&candidate) || self.cells.contains_key(&candidate) {
                candidate.push('_');
            }
            candidate
        };
        let mut cell = Subckt::new(&compiled);
        for port in &raw.ports {
            let net = cell.net(port);
            cell.ports.push(Port {
                name: port.clone(),
                net,
            });
        }
        let mut names = BTreeSet::new();
        for line in &raw.body {
            let mut device = self
                .device(&mut cell, line, &env)
                .map_err(|error| error.at(&line.source))?;
            if !names.insert(device.name.clone()) {
                return Err(Error::new(
                    "duplicate_device",
                    format!("duplicate device {}", device.name),
                )
                .at(&line.source));
            }
            if device.kind == DeviceKind::SubcktInst
                && self.raw.contains_key(&device.class)
                && !self.setup.ignored(&device.class)
                && !self.setup.blackboxed(&device.class)
            {
                device.class = self.compile(&device.class, &device.properties)?;
                device.properties.clear();
            }
            cell.devices.push(device);
        }
        for net in &mut cell.nets {
            if self.globals.contains(&net.name) {
                net.globals.insert(net.name.clone());
            }
        }
        let aliases: Vec<_> = raw
            .aliases
            .iter()
            .map(|group| {
                group
                    .iter()
                    .map(|name| {
                        let id = cell.net(name);
                        if self.globals.contains(name) {
                            cell.nets[id].globals.insert(name.clone());
                        }
                        id
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        let pairs = aliases
            .iter()
            .flat_map(|group| group[1..].iter().map(|&other| (group[0], other)));
        crate::elaborate::alias_nets(&mut cell, pairs);
        self.budget.cell(&cell, self.limits)?;
        self.active.remove(name);
        self.cells.insert(compiled.clone(), cell);
        self.variants.insert(variant, compiled.clone());
        Ok(compiled)
    }

    fn device(
        &self,
        cell: &mut Subckt,
        line: &Line,
        env: &BTreeMap<String, f64>,
    ) -> Result<Device> {
        let words = tokens(&line.code)?;
        let (head, tail) = words
            .split_first()
            .ok_or_else(|| Error::new("spice_syntax", "empty device statement"))?;
        let (mut fields, expressions) = assignments(tail)?;
        let norm = |name: &str| self.setup.case.identifier(name);
        let mut props = BTreeMap::new();
        let mut substrate = None;
        for (key, value) in expressions {
            let key = match key.as_str() {
                "$sub" => {
                    substrate = Some(value);
                    continue;
                }
                "topography" => continue,
                "$ea" => "area",
                "$m" => "m",
                _ => &key,
            };
            let numeric = evaluate(&value, env)?;
            if props.insert(key.to_owned(), numeric).is_some() {
                return Err(Error::new(
                    "spice_syntax",
                    format!("repeated property {key} on {head}"),
                ));
            }
        }
        let initial = match head.as_bytes().first().map(u8::to_ascii_uppercase) {
            Some(b'M') => DeviceKind::Mosfet,
            Some(b'R') => DeviceKind::Resistor,
            Some(b'C') => DeviceKind::Capacitor,
            Some(b'D') => DeviceKind::Diode,
            Some(b'Q') => DeviceKind::Bjt,
            Some(b'X') => DeviceKind::SubcktInst,
            _ => {
                return Err(Error::new(
                    "unsupported_spice_device",
                    format!("unsupported device {head}"),
                ));
            }
        };
        let mut kind = initial;
        let mut class = String::new();
        let mut named = false;
        match initial {
            DeviceKind::SubcktInst => {
                let model = fields.pop().ok_or_else(|| missing(head))?;
                if fields.last().is_some_and(|separator| separator == "/") {
                    fields.pop();
                }
                class = norm(&model);
                if self.setup.blackboxed(&class) {
                    kind = DeviceKind::BlackboxMacro;
                } else if !self.raw.contains_key(&class) {
                    kind = self
                        .setup
                        .primitive(&class)
                        .or_else(|| self.models.get(&class).copied())
                        .unwrap_or(initial);
                }
            }
            DeviceKind::Resistor | DeviceKind::Capacitor => {
                if fields.len() < 2 || fields.len() > 4 {
                    return Err(missing(head));
                }
                let key = if kind == DeviceKind::Resistor {
                    "r"
                } else {
                    "c"
                };
                let extra = fields.split_off(2);
                for value in extra {
                    if let Ok(value) = evaluate(&value, env) {
                        if props.insert(key.into(), value).is_some() {
                            return Err(Error::new(
                                "spice_syntax",
                                format!("repeated {key} value on {head}"),
                            ));
                        }
                    } else if class.is_empty() && looks_like_model(&value) {
                        class = norm(model_name(&value));
                    } else {
                        return Err(Error::new(
                            "spice_syntax",
                            format!("invalid {key} value {value} on {head}"),
                        ));
                    }
                }
                if class.is_empty() {
                    if !props.contains_key(key) {
                        return Err(missing(head));
                    }
                    class = key.into();
                }
                if let Some(sub) = substrate {
                    fields.push(sub);
                }
            }
            DeviceKind::Mosfet | DeviceKind::Diode | DeviceKind::Bjt => {
                let minimum = kind.terminals().len() - usize::from(kind == DeviceKind::Bjt);
                if fields.len() <= minimum {
                    return Err(missing(head));
                }
                let mut extra = fields.split_off(minimum);
                if kind == DeviceKind::Bjt && extra.len() >= 2 {
                    let first = norm(&extra[0]);
                    let second = norm(&extra[1]);
                    if extra.len() == 3
                        || (!self.models.contains_key(&first)
                            && self.setup.primitive(&first).is_none()
                            && (self.models.contains_key(&second)
                                || self.setup.primitive(&second).is_some()
                                || evaluate(&extra[1], env).is_err()))
                    {
                        fields.push(extra.remove(0));
                    }
                }
                if let Some(sub) = substrate {
                    if kind != DeviceKind::Bjt || fields.len() != 3 {
                        return Err(missing(head));
                    }
                    fields.push(sub);
                }
                class = norm(model_name(&extra.remove(0)));
                match extra.as_slice() {
                    [] => {}
                    [area] if matches!(kind, DeviceKind::Diode | DeviceKind::Bjt) => {
                        props.insert("area".into(), evaluate(area, env)?);
                    }
                    [area, perim] if kind == DeviceKind::Diode => {
                        props.insert("area".into(), evaluate(area, env)?);
                        props.insert("perim".into(), evaluate(perim, env)?);
                    }
                    _ => return Err(missing(head)),
                }
            }
            DeviceKind::BlackboxMacro => unreachable!(),
        }
        if !kind.is_instance() {
            named = true;
            let valid = match kind {
                DeviceKind::Bjt => (3..=4).contains(&fields.len()),
                DeviceKind::Resistor | DeviceKind::Capacitor => (2..=3).contains(&fields.len()),
                _ => fields.len() == kind.terminals().len(),
            };
            if !valid {
                return Err(missing(head));
            }
            if matches!(kind, DeviceKind::Diode | DeviceKind::Bjt) {
                if let Some(value) = props.remove("a") {
                    props.entry("area".into()).or_insert(value);
                }
                props.entry("area".into()).or_insert(1.0);
                if let Some(value) = props.remove("p").or_else(|| props.remove("pj")) {
                    props.entry("perim".into()).or_insert(value);
                }
            }
            if ["m", "nf"]
                .into_iter()
                .any(|key| props.get(key).is_some_and(|&value| value <= 0.0))
            {
                return Err(Error::new(
                    "invalid_multiplicity",
                    format!("nonpositive multiplicity on {head}"),
                ));
            }
        }
        let mut device = Device::new(norm(head), kind, class);
        device.location = line.location;
        device.properties = props;
        for (index, name) in fields.into_iter().enumerate() {
            let role = if named {
                kind.terminals()
                    .get(index)
                    .copied()
                    .unwrap_or("SUB")
                    .to_owned()
            } else {
                format!("#{index}")
            };
            let net = cell.net(norm(&name));
            device.pins.push(Pin { role, net });
        }
        Ok(device)
    }
}

fn missing(name: &str) -> Error {
    Error::new(
        "spice_syntax",
        format!("invalid terminals, class, or value on {name}"),
    )
}

fn looks_like_model(value: &str) -> bool {
    value.starts_with("$[")
        || value
            .as_bytes()
            .first()
            .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
}

fn model_name(value: &str) -> &str {
    value
        .strip_prefix("$[")
        .and_then(|value| value.strip_suffix(']'))
        .unwrap_or(value)
}

fn split_comment(line: &str) -> (&str, &str) {
    let mut quote = None;
    let mut depth = 0usize;
    for (index, c) in line.char_indices() {
        if let Some(closer) = quote {
            if c == closer {
                quote = None;
            }
        } else {
            match c {
                '"' | '\'' => quote = Some(c),
                '{' => depth += 1,
                '}' => depth = depth.saturating_sub(1),
                '*' | ';' | '$'
                    if depth == 0
                        && (index == 0 || line.as_bytes()[index - 1].is_ascii_whitespace()) =>
                {
                    let rest = &line[index..];
                    let cdl_parameter = ["$sub=", "$ea=", "$m="].into_iter().any(|parameter| {
                        rest.get(..parameter.len())
                            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(parameter))
                    });
                    if !rest.starts_with("$[") && !cdl_parameter {
                        return (line[..index].trim_end(), rest);
                    }
                }
                _ => {}
            }
        }
    }
    (line, "")
}

fn coordinates(comment: &str) -> Result<Option<Location>> {
    let text = comment.to_ascii_lowercase();
    let invalid = || {
        Error::new(
            "invalid_location",
            format!("invalid DBU coordinates {comment:?}"),
        )
    };
    if let Some((_, rest)) = text.split_once("xy=") {
        let tuple = rest
            .trim_start()
            .strip_prefix('(')
            .and_then(|value| value.split_once(')'))
            .map(|(value, _)| value);
        let (x, y) = tuple
            .and_then(|value| value.split_once(','))
            .ok_or_else(invalid)?;
        return Ok(Some(Location {
            x_dbu: x.trim().parse().map_err(|_| invalid())?,
            y_dbu: y.trim().parse().map_err(|_| invalid())?,
        }));
    }
    let field = |key| {
        text.split_once(key)
            .and_then(|(_, tail)| tail.split_whitespace().next())
    };
    match (field("$x="), field("$y=")) {
        (Some(x), Some(y)) => Ok(Some(Location {
            x_dbu: x.parse().map_err(|_| invalid())?,
            y_dbu: y.parse().map_err(|_| invalid())?,
        })),
        (None, None) => Ok(None),
        _ => Err(invalid()),
    }
}

fn tokens(code: &str) -> Result<Vec<String>> {
    let mut tokens = Vec::new();
    let mut start = None;
    let mut braces = 0;
    let mut quote = None;
    for (index, c) in code.char_indices() {
        if let Some(closer) = quote {
            if c == closer {
                quote = None;
            }
        } else {
            match c {
                '"' | '\'' => quote = Some(c),
                '{' => braces += 1,
                '}' => {
                    if braces == 0 {
                        return Err(Error::new("spice_syntax", "unexpected closing brace"));
                    }
                    braces -= 1;
                }
                '=' if braces == 0 => {
                    if let Some(start) = start.take() {
                        tokens.push(code[start..index].to_owned());
                    }
                    tokens.push("=".into());
                    continue;
                }
                _ if c.is_whitespace() && braces == 0 => {
                    if let Some(start) = start.take() {
                        tokens.push(code[start..index].to_owned());
                    }
                    continue;
                }
                _ => {}
            }
        }
        start.get_or_insert(index);
    }
    if braces != 0 || quote.is_some() {
        return Err(Error::new(
            "spice_syntax",
            "unterminated expression or quoted token",
        ));
    }
    if let Some(start) = start {
        tokens.push(code[start..].to_owned());
    }
    Ok(tokens)
}

type Assignments = (Vec<String>, BTreeMap<String, String>);

fn assignments(tokens: &[String]) -> Result<Assignments> {
    let mut positional = Vec::new();
    let mut assignments = BTreeMap::new();
    let mut at = 0;
    while let Some(token) = tokens.get(at) {
        if tokens.get(at + 1).is_some_and(|next| next == "=") {
            let value = tokens
                .get(at + 2)
                .filter(|value| *value != "=")
                .ok_or_else(|| Error::new("spice_syntax", format!("missing value for {token}")))?;
            if token == "="
                || assignments
                    .insert(token.to_ascii_lowercase(), value.clone())
                    .is_some()
            {
                return Err(Error::new(
                    "spice_syntax",
                    format!("repeated or invalid assignment {token}"),
                ));
            }
            at += 3;
        } else if token.eq_ignore_ascii_case("params:") {
            at += 1;
        } else if !assignments.is_empty() || token == "=" {
            return Err(Error::new(
                "spice_syntax",
                format!("unexpected token {token} after assignments"),
            ));
        } else {
            positional.push(token.clone());
            at += 1;
        }
    }
    Ok((positional, assignments))
}
