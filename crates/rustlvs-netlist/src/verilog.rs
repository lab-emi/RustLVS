use crate::elaborate::alias_nets;
use crate::model::{ReadBudget, debit};
use crate::{
    Circuit, Device, DeviceKind, Error, Pin, Port, ResourceLimits, Result, Setup, Subckt,
    read_bounded, read_spice,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub fn read_verilog(
    path: &Path,
    libraries: &[PathBuf],
    setup: &Setup,
    limits: &ResourceLimits,
) -> Result<Circuit> {
    let source = read_bounded(path, limits.max_bytes)?;
    let circuit = match libraries.split_first() {
        Some((primary, included)) => {
            let mut remaining = limits.clone();
            remaining.max_bytes -= source.len();
            remaining.max_lines = remaining.max_lines.saturating_sub(source.lines().count());
            remaining.max_files = remaining.max_files.saturating_sub(1);
            read_spice(primary, included, setup, &remaining)?
        }
        None => Circuit::default(),
    };
    parse_verilog(&source, circuit, setup, limits).map_err(|error| error.at(path.display()))
}

pub fn parse_verilog(
    source: &str,
    mut library: Circuit,
    setup: &Setup,
    limits: &ResourceLimits,
) -> Result<Circuit> {
    let mut budget = ReadBudget::default();
    budget.input(source, limits)?;
    for cell in library.cells.values() {
        budget.cell(cell, limits)?;
    }
    let tokens = tokenize(source)?;
    let mut parser = Parser {
        tokens: &tokens,
        index: 0,
        setup,
        limits,
        instances: 0,
        bits: 0,
    };
    let mut modules = BTreeMap::new();
    while parser.peek().is_some() {
        if library.cells.len() + modules.len() >= limits.max_cells {
            return Err(Error::limit("max_cells"));
        }
        let (name, module) = parser.module()?;
        if library.cells.contains_key(&name) || modules.insert(name.clone(), module).is_some() {
            return Err(Error::new(
                "duplicate_cell",
                format!("duplicate Verilog module {name}"),
            ));
        }
    }
    let interfaces: BTreeMap<_, _> = library
        .cells
        .iter()
        .map(|(name, cell)| {
            let ports = cell.ports.iter().map(|port| port.name.clone()).collect();
            let vectors = BTreeMap::new();
            (name.clone(), Interface { ports, vectors })
        })
        .chain(
            modules
                .iter()
                .map(|(name, module)| (name.clone(), module.interface())),
        )
        .collect();
    let referenced: BTreeSet<_> = modules
        .values()
        .flat_map(|module| &module.instances)
        .filter(|instance| !setup.ignored(&instance.class))
        .map(|instance| instance.class.clone())
        .collect();
    library.tops = modules
        .keys()
        .filter(|name| !referenced.contains(*name))
        .cloned()
        .collect();
    library.case = setup.case;
    for (name, module) in modules {
        let cell = module.compile(&name, &interfaces, setup, limits)?;
        budget.cell(&cell, limits)?;
        library.cells.insert(name, cell);
    }
    Ok(library)
}

#[derive(Default)]
struct Module {
    ports: Vec<String>,
    signals: BTreeMap<String, Option<Vec<String>>>,
    aliases: Vec<(Vec<String>, Vec<String>)>,
    instances: Vec<Instance>,
}

struct Instance {
    class: String,
    name: String,
    connections: BTreeMap<String, Vec<String>>,
}

/// The ports that a Verilog instance of a cell connects to by name.
struct Interface {
    ports: Vec<String>,
    /// Bits of each vector port with a Verilog range, leftmost first.
    vectors: BTreeMap<String, Vec<String>>,
}

impl Interface {
    /// Bits of vector port `role`, leftmost first, in the order a Verilog expression pairs with.
    ///
    /// A SPICE or CDL pin list states no range, and its order is only the author's choice. Its
    /// bits are taken as `[msb:lsb]`, so the highest index is leftmost. A lone `role_3` is an
    /// ordinary port, so only a vector connection reads sanitized names.
    fn bits(&self, role: &str, width: usize) -> Result<Vec<String>> {
        if let Some(bits) = self.vectors.get(role) {
            return Ok(bits.clone());
        }
        let bus = |index: fn(&str) -> Option<Vec<i64>>| -> Vec<_> {
            self.ports
                .iter()
                .filter_map(|port| Some((index(port.strip_prefix(role)?)?, port)))
                .collect()
        };
        let mut bits = bus(bracketed);
        if bits.is_empty() && width > 1 {
            bits = bus(sanitized);
        }
        bits.sort_by(|(a, _), (b, _)| b.cmp(a));
        for pair in bits.windows(2) {
            let [(a, first), (b, second)] = pair else {
                continue;
            };
            if a == b || a.len() != b.len() {
                return Err(Error::new(
                    "verilog_bus_order",
                    format!("ports {first} and {second} give vector port {role} no single order"),
                ));
            }
        }
        Ok(bits.into_iter().map(|(_, port)| port.clone()).collect())
    }
}

/// Index of a bus bit suffix such as `[3]`, `<3>` or `[1][3]`.
fn bracketed(mut suffix: &str) -> Option<Vec<i64>> {
    let mut index = Vec::new();
    while !suffix.is_empty() {
        let (digits, rest) = match suffix.strip_prefix('[') {
            Some(rest) => rest.split_once(']')?,
            None => suffix.strip_prefix('<')?.split_once('>')?,
        };
        index.push(digits.parse().ok()?);
        suffix = rest;
    }
    (!index.is_empty()).then_some(index)
}

/// Index of a bus bit suffix that a SPICE writer sanitized to `_3`.
fn sanitized(suffix: &str) -> Option<Vec<i64>> {
    let digits = suffix.strip_prefix('_')?;
    if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some(vec![digits.parse().ok()?])
}

impl Module {
    fn interface(&self) -> Interface {
        Interface {
            ports: self.port_bits(),
            vectors: self
                .ports
                .iter()
                .filter_map(|name| Some((name.clone(), self.signals.get(name)?.clone()?)))
                .collect(),
        }
    }

    fn port_bits(&self) -> Vec<String> {
        self.ports.iter().flat_map(|name| self.bits(name)).collect()
    }

    fn bits(&self, name: &str) -> Vec<String> {
        self.signals
            .get(name)
            .and_then(|bits| bits.clone())
            .unwrap_or_else(|| vec![name.to_owned()])
    }

    fn compile(
        self,
        name: &str,
        interfaces: &BTreeMap<String, Interface>,
        setup: &Setup,
        limits: &ResourceLimits,
    ) -> Result<Subckt> {
        let mut cell = Subckt::new(name);
        for name in self.port_bits() {
            let net = cell.net(&name);
            cell.ports.push(Port { name, net });
        }
        for signal in self.signals.keys() {
            for bit in self.bits(signal) {
                cell.net(bit);
            }
        }
        for name in self
            .aliases
            .iter()
            .flat_map(|(lhs, rhs)| lhs.iter().chain(rhs))
            .chain(
                self.instances
                    .iter()
                    .flat_map(|instance| instance.connections.values().flatten()),
            )
        {
            if !name.starts_with('\0') {
                cell.net(name);
            }
        }
        let declared: BTreeSet<_> = cell.nets.iter().map(|net| net.name.clone()).collect();
        let mut aliases = Vec::new();
        for (lhs, rhs) in self.aliases {
            if lhs.len() != rhs.len() {
                return Err(Error::new(
                    "verilog_width",
                    "assign operands must have equal structural widths",
                )
                .at(name));
            }
            for (lhs, rhs) in lhs.iter().zip(&rhs) {
                let left = wire(&mut cell, lhs, &declared, setup)?;
                let right = wire(&mut cell, rhs, &declared, setup)?;
                aliases.push((left, right));
            }
        }
        let mut names = BTreeSet::new();
        let mut pins = 0;
        for instance in self.instances {
            if !names.insert(instance.name.clone()) {
                return Err(Error::new(
                    "duplicate_device",
                    format!("duplicate Verilog instance {}", instance.name),
                )
                .at(name));
            }
            let kind = if setup.blackboxed(&instance.class) {
                DeviceKind::BlackboxMacro
            } else {
                DeviceKind::SubcktInst
            };
            let mut device = Device::new(instance.name, kind, instance.class);
            if setup.ignored(&device.class) {
                continue;
            }
            let interface = interfaces.get(&device.class);
            let mut connected = BTreeSet::new();
            for (role, nets) in instance.connections {
                let bits = port_roles(interface, &role, nets.len())?;
                connected.insert(role.clone());
                for (role, net) in bits.into_iter().zip(&nets) {
                    connected.insert(role.clone());
                    if device.pin(&role).is_some() {
                        return Err(Error::new(
                            "duplicate_port",
                            format!("port {role} is connected twice"),
                        )
                        .at(&device.name));
                    }
                    debit(&mut pins, 1, limits.max_pins, "max_pins")?;
                    let net = wire(&mut cell, net, &declared, setup)?;
                    device.pins.push(Pin { role, net });
                }
            }
            if let Some(interface) = interface {
                for role in &interface.ports {
                    if !connected.contains(role)
                        && let Some(group) = setup.implicit_rail(role)
                    {
                        let net = rail(&mut cell, role, group, &declared)?;
                        debit(&mut pins, 1, limits.max_pins, "max_pins")?;
                        device.pins.push(Pin {
                            role: role.clone(),
                            net,
                        });
                    }
                }
            }
            cell.devices.push(device);
        }
        alias_nets(&mut cell, aliases);
        Ok(cell)
    }
}

fn wire(
    cell: &mut Subckt,
    name: &str,
    declared: &BTreeSet<String>,
    setup: &Setup,
) -> Result<usize> {
    match name {
        "\0zero" => rail(cell, "0", &setup.ground_nets, declared),
        "\0one" => rail(cell, "", &setup.power_nets, declared),
        _ => Ok(cell.net(name)),
    }
}

fn rail(
    cell: &mut Subckt,
    port: &str,
    group: &[String],
    declared: &BTreeSet<String>,
) -> Result<usize> {
    if declared.contains(port) {
        return Ok(cell.net(port));
    }
    let mut explicit = group.iter().filter(|rail| declared.contains(*rail));
    if let Some(name) = explicit.next() {
        if explicit.next().is_some() {
            return Err(Error::new(
                "ambiguous_power_rail",
                format!("multiple nets can supply implicit port {port}"),
            )
            .at(&cell.name));
        }
        return Ok(cell.net(name));
    }
    let name = group.first().ok_or_else(|| {
        Error::new(
            "missing_power_rail",
            format!("no rail configured for {port}"),
        )
    })?;
    let id = cell.net(name);
    cell.nets[id].globals.insert(name.clone());
    Ok(id)
}

fn port_roles(interface: Option<&Interface>, role: &str, width: usize) -> Result<Vec<String>> {
    if width == 0 {
        return Ok(Vec::new());
    }
    if let Some(interface) = interface
        && !interface.ports.iter().any(|port| port == role)
    {
        let bits = interface.bits(role, width)?;
        if bits.len() == width {
            return Ok(bits);
        }
        if !bits.is_empty() {
            return Err(Error::new(
                "verilog_width",
                format!(
                    "port {role} has {} bits, instance supplies {width}",
                    bits.len()
                ),
            ));
        }
    }
    if width != 1 {
        return Err(Error::new(
            "verilog_width",
            format!("no {width}-bit declaration for port {role}"),
        ));
    }
    Ok(vec![role.to_owned()])
}

enum Deferred {
    Assign(usize),
    Instance(usize),
    Initialize {
        name: String,
        start: usize,
        end: usize,
    },
}

struct Parser<'a> {
    tokens: &'a [&'a str],
    index: usize,
    setup: &'a Setup,
    limits: &'a ResourceLimits,
    instances: usize,
    bits: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&str> {
        self.tokens.get(self.index).copied()
    }

    fn next(&mut self) -> Option<&str> {
        let token = self.tokens.get(self.index).copied();
        self.index += usize::from(token.is_some());
        token
    }

    fn eat(&mut self, token: &str) -> bool {
        if self.peek() == Some(token) {
            self.index += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, token: &str) -> Result<()> {
        if self.eat(token) {
            Ok(())
        } else {
            Err(self.syntax(format!("expected {token:?}")))
        }
    }

    fn syntax(&self, message: impl AsRef<str>) -> Error {
        Error::new(
            "verilog_syntax",
            format!(
                "{} at token {} ({:?})",
                message.as_ref(),
                self.index + 1,
                self.peek()
            ),
        )
    }

    fn identifier(&mut self) -> Result<String> {
        let case = self.setup.case;
        let token = self
            .next()
            .ok_or_else(|| Error::new("verilog_syntax", "expected identifier at end of input"))?;
        if let Some(escaped) = token.strip_prefix('\\') {
            if !escaped.is_empty() {
                return Ok(case.identifier(escaped));
            }
        } else if token
            .as_bytes()
            .first()
            .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
            && token
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'$'))
        {
            return Ok(case.identifier(token));
        }
        Err(Error::new(
            "verilog_syntax",
            format!("invalid identifier {token:?}"),
        ))
    }

    fn module(&mut self) -> Result<(String, Module)> {
        self.expect("module")?;
        let name = self.identifier()?;
        let module = self.module_body().map_err(|error| error.at(&name))?;
        Ok((name, module))
    }

    fn module_body(&mut self) -> Result<Module> {
        let mut module = Module::default();
        if self.eat("(") && !self.eat(")") {
            let mut ansi = false;
            let mut range = None;
            loop {
                if self.direction() {
                    ansi = true;
                    self.qualifiers();
                    range = self.range()?;
                }
                let name = self.identifier()?;
                if module.signals.contains_key(&name) {
                    return Err(self.syntax(format!("duplicate port {name}")));
                }
                self.declare(&mut module, &name, range)?;
                module.ports.push(name);
                if self.eat(")") {
                    break;
                }
                self.expect(",")?;
                if !ansi {
                    range = None;
                }
            }
        }
        self.expect(";")?;
        let mut deferred = Vec::new();
        while !self.eat("endmodule") {
            match self.peek() {
                Some("wire" | "tri" | "logic" | "input" | "output" | "inout") => {
                    self.next();
                    self.declaration(&mut module, &mut deferred)?;
                }
                Some("assign") => {
                    deferred.push(Deferred::Assign(self.index));
                    self.skip_statement()?;
                }
                Some("supply0" | "supply1") => {
                    let one = self.eat("supply1");
                    if !one {
                        self.expect("supply0")?;
                    }
                    loop {
                        let name = self.identifier()?;
                        self.declare(&mut module, &name, None)?;
                        module.aliases.push((
                            vec![name],
                            vec![if one { "\0one" } else { "\0zero" }.into()],
                        ));
                        if !self.eat(",") {
                            break;
                        }
                    }
                    self.expect(";")?;
                }
                Some(_) => {
                    deferred.push(Deferred::Instance(self.index));
                    self.skip_statement()?;
                }
                None => return Err(self.syntax("missing endmodule")),
            }
        }
        let end = self.index;
        // A structural expression can use a wire declared later in the module.
        for statement in deferred {
            match statement {
                Deferred::Assign(start) => {
                    self.index = start;
                    self.assignment(&mut module)?;
                }
                Deferred::Instance(start) => {
                    self.index = start;
                    self.instances(&mut module)?;
                }
                Deferred::Initialize { name, start, end } => {
                    self.index = start;
                    let rhs = self.signal(&module, 0)?;
                    if self.index != end {
                        return Err(self.syntax("invalid net declaration initializer"));
                    }
                    module.aliases.push((module.bits(&name), rhs));
                }
            }
        }
        self.index = end;
        Ok(module)
    }

    fn skip_statement(&mut self) -> Result<()> {
        loop {
            match self.next() {
                Some(";") => return Ok(()),
                Some("endmodule") | None => return Err(self.syntax("missing statement terminator")),
                Some(_) => {}
            }
        }
    }

    fn assignment(&mut self, module: &mut Module) -> Result<()> {
        self.expect("assign")?;
        loop {
            let lhs = self.signal(module, 0)?;
            self.expect("=")?;
            let rhs = self.signal(module, 0)?;
            if lhs.iter().any(|name| name.starts_with('\0')) {
                return Err(self.syntax("assign destination cannot be a constant"));
            }
            module.aliases.push((lhs, rhs));
            if !self.eat(",") {
                break;
            }
        }
        self.expect(";")
    }

    fn direction(&mut self) -> bool {
        if matches!(self.peek(), Some("input" | "output" | "inout")) {
            self.next();
            true
        } else {
            false
        }
    }

    fn qualifiers(&mut self) {
        while matches!(
            self.peek(),
            Some("wire" | "tri" | "logic" | "reg" | "signed" | "unsigned")
        ) {
            self.next();
        }
    }

    fn declaration(&mut self, module: &mut Module, deferred: &mut Vec<Deferred>) -> Result<()> {
        self.qualifiers();
        let range = self.range()?;
        loop {
            let name = self.identifier()?;
            self.declare(module, &name, range)?;
            if self.eat("=") {
                let start = self.index;
                let mut braces = 0usize;
                loop {
                    match self.peek() {
                        Some("," | ";") if braces == 0 => break,
                        Some("{") => braces += 1,
                        Some("}") => {
                            braces = braces
                                .checked_sub(1)
                                .ok_or_else(|| self.syntax("unexpected closing brace"))?;
                        }
                        Some(";" | "endmodule") | None => {
                            return Err(self.syntax("unterminated net initializer"));
                        }
                        Some(_) => {}
                    }
                    self.next();
                }
                deferred.push(Deferred::Initialize {
                    name,
                    start,
                    end: self.index,
                });
            }
            if !self.eat(",") {
                break;
            }
        }
        self.expect(";")
    }

    fn declare(
        &mut self,
        module: &mut Module,
        name: &str,
        range: Option<(i64, i64)>,
    ) -> Result<()> {
        let bits = range
            .map(|(first, last)| self.make_bits(name, first, last))
            .transpose()?;
        match module.signals.get(name) {
            Some(Some(prior)) if bits.as_ref().is_some_and(|bits| bits != prior) => {
                return Err(self.syntax(format!("conflicting ranges for {name}")));
            }
            Some(Some(_)) => return Ok(()),
            _ => {}
        }
        module.signals.insert(name.to_owned(), bits);
        Ok(())
    }

    fn make_bits(&mut self, name: &str, first: i64, last: i64) -> Result<Vec<String>> {
        let count = usize::try_from(first.abs_diff(last))
            .ok()
            .and_then(|count| count.checked_add(1))
            .ok_or_else(|| Error::limit("max_nodes"))?;
        debit(&mut self.bits, count, self.limits.max_nodes, "max_nodes")?;
        let mut range = (first.min(last)..=first.max(last))
            .map(|bit| format!("{name}[{bit}]"))
            .collect::<Vec<_>>();
        if first > last {
            range.reverse();
        }
        Ok(range)
    }

    fn index(&mut self) -> Result<i64> {
        self.next()
            .and_then(|token| token.parse::<i64>().ok())
            .ok_or_else(|| self.syntax("expected an integer bus index"))
    }

    fn range(&mut self) -> Result<Option<(i64, i64)>> {
        if !self.eat("[") {
            return Ok(None);
        }
        let first = self.index()?;
        self.expect(":")?;
        let last = self.index()?;
        self.expect("]")?;
        Ok(Some((first, last)))
    }

    fn signal(&mut self, module: &Module, depth: usize) -> Result<Vec<String>> {
        if depth > self.limits.depth() {
            return Err(Error::limit("max_depth"));
        }
        if self.eat("{") {
            let mut bits = Vec::new();
            loop {
                let next = self.signal(module, depth + 1)?;
                if bits.len().saturating_add(next.len()) > self.limits.max_nodes {
                    return Err(Error::limit("max_nodes"));
                }
                bits.extend(next);
                if !self.eat(",") {
                    break;
                }
            }
            self.expect("}")?;
            return Ok(bits);
        }
        if let Some(token) = self.peek().filter(|token| {
            token.starts_with('\'') || token.as_bytes().first().is_some_and(u8::is_ascii_digit)
        }) {
            let bits = literal(token, self.limits.max_nodes)?;
            debit(
                &mut self.bits,
                bits.len(),
                self.limits.max_nodes,
                "max_nodes",
            )?;
            self.next();
            return Ok(bits);
        }
        let name = self.identifier()?;
        if !self.eat("[") {
            return Ok(module.bits(&name));
        }
        let first = self.index()?;
        let last = if self.eat(":") { self.index()? } else { first };
        self.expect("]")?;
        let bits = self.make_bits(&name, first, last)?;
        if let Some(Some(declared)) = module.signals.get(&name) {
            let declared: BTreeSet<_> = declared.iter().collect();
            if bits.iter().any(|bit| !declared.contains(bit)) {
                return Err(self.syntax(format!("out-of-range selection of {name}")));
            }
        } else {
            return Err(self.syntax(format!("selection of undeclared bus {name}")));
        }
        Ok(bits)
    }

    fn instances(&mut self, module: &mut Module) -> Result<()> {
        let class = self.identifier()?;
        if self.eat("#") {
            return Err(Error::new(
                "unsupported_verilog",
                format!("parameterized Verilog instance of {class}"),
            ));
        }
        loop {
            debit(
                &mut self.instances,
                1,
                self.limits.max_devices,
                "max_devices",
            )?;
            let name = self.identifier()?;
            self.expect("(")?;
            let mut connections = BTreeMap::new();
            if !self.eat(")") {
                loop {
                    self.expect(".")?;
                    let port = self.identifier()?;
                    self.expect("(")?;
                    let wires = if self.eat(")") {
                        Vec::new()
                    } else {
                        let wires = self.signal(module, 0)?;
                        self.expect(")")?;
                        wires
                    };
                    if connections.insert(port.clone(), wires).is_some() {
                        return Err(self.syntax(format!("duplicate connection of port {port}")));
                    }
                    if self.eat(")") {
                        break;
                    }
                    self.expect(",")?;
                }
            }
            module.instances.push(Instance {
                class: class.clone(),
                name,
                connections,
            });
            if !self.eat(",") {
                break;
            }
        }
        self.expect(";")
    }
}

fn literal(token: &str, max_bits: usize) -> Result<Vec<String>> {
    let fail = || {
        Error::new(
            "unsupported_verilog",
            format!("unsupported structural literal {token}"),
        )
    };
    let token = token.to_ascii_lowercase();
    let (width, value) = match token.as_str() {
        "0" | "'0" => (1, 0),
        "1" | "'1" => (1, 1),
        _ => {
            let (width, digits) = token.split_once('\'').ok_or_else(fail)?;
            let width = width
                .parse::<usize>()
                .ok()
                .filter(|&width| width > 0)
                .ok_or_else(fail)?;
            let (radix, digits) = match digits.as_bytes().first() {
                Some(b'b') => (2, &digits[1..]),
                Some(b'o') => (8, &digits[1..]),
                Some(b'd') => (10, &digits[1..]),
                Some(b'h') => (16, &digits[1..]),
                _ => return Err(fail()),
            };
            let value =
                u128::from_str_radix(&digits.replace('_', ""), radix).map_err(|_| fail())?;
            (width, value)
        }
    };
    if width > max_bits {
        return Err(Error::limit("max_nodes"));
    }
    Ok((0..width)
        .rev()
        .map(|index| {
            if index < u128::BITS as usize && (value >> index) & 1 == 1 {
                "\0one"
            } else {
                "\0zero"
            }
            .into()
        })
        .collect())
}

fn tokenize(source: &str) -> Result<Vec<&str>> {
    let mut tokens = Vec::new();
    let bytes = source.as_bytes();
    let mut pos = 0;
    while let Some(&c) = bytes.get(pos) {
        if c.is_ascii_whitespace() {
            pos += 1;
            continue;
        }
        let remaining = &source[pos..];
        if remaining.starts_with("//") {
            pos += remaining.find('\n').unwrap_or(remaining.len());
        } else if remaining.starts_with("/*") || remaining.starts_with("(*") {
            let end = if remaining.starts_with("/*") {
                "*/"
            } else {
                "*)"
            };
            let length = remaining[2..]
                .find(end)
                .ok_or_else(|| Error::new("verilog_syntax", "unterminated comment or attribute"))?;
            pos += length + 4;
        } else if c == b'`' {
            let line = remaining.lines().next().unwrap_or("");
            if !matches!(
                line.split_whitespace().next(),
                Some("`timescale" | "`default_nettype" | "`celldefine" | "`endcelldefine")
            ) {
                return Err(Error::new(
                    "unsupported_verilog",
                    format!("unsupported preprocessor directive {line}"),
                ));
            }
            pos += line.len();
        } else if b"()[]{}.,:;=#".contains(&c) {
            tokens.push(&source[pos..pos + 1]);
            pos += 1;
        } else {
            let start = pos;
            pos += 1;
            while let Some(&next) = bytes.get(pos) {
                if next.is_ascii_whitespace() || (c != b'\\' && b"()[]{}.,:;=#/".contains(&next)) {
                    break;
                }
                pos += 1;
            }
            tokens.push(&source[start..pos]);
        }
    }
    Ok(tokens)
}
