use crate::{CaseMode, DeviceKind, Error, ResourceLimits, Result, read_bounded};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::str::FromStr;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pdk {
    #[default]
    IhpSg13g2,
    Sky130A,
    Gf180mcuD,
}

impl Pdk {
    pub fn name(self) -> &'static str {
        match self {
            Self::IhpSg13g2 => "ihp-sg13g2",
            Self::Sky130A => "sky130A",
            Self::Gf180mcuD => "gf180mcuD",
        }
    }

    pub fn setup(self) -> Result<Setup> {
        let json = match self {
            Self::IhpSg13g2 => include_str!("../../../fixtures/pdk/ihp-sg13g2-lvs-setup.json"),
            Self::Sky130A => include_str!("../../../fixtures/pdk/sky130A-lvs-setup.json"),
            Self::Gf180mcuD => include_str!("../../../fixtures/pdk/gf180mcuD-lvs-setup.json"),
        };
        Setup::from_json(json)
    }
}

impl FromStr for Pdk {
    type Err = Error;

    fn from_str(name: &str) -> Result<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "ihp" | "ihp-sg13g2" | "ihp_sg13g2" | "sg13g2" => Ok(Self::IhpSg13g2),
            "sky130" | "sky130a" => Ok(Self::Sky130A),
            "gf180" | "gf180mcu" | "gf180mcud" | "gf180mcu-d" => Ok(Self::Gf180mcuD),
            _ => Err(Error::new("unknown_pdk", format!("unknown PDK {name}"))),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tolerances {
    pub w_rel_tol: f64,
    pub l_rel_tol: f64,
    pub r_rel_tol: f64,
    pub c_rel_tol: f64,
    pub area_rel_tol: f64,
    pub perim_rel_tol: f64,
}

impl Default for Tolerances {
    fn default() -> Self {
        Self {
            w_rel_tol: 0.01,
            l_rel_tol: 0.01,
            r_rel_tol: 0.01,
            c_rel_tol: 0.01,
            area_rel_tol: 0.01,
            perim_rel_tol: 0.01,
        }
    }
}

impl Tolerances {
    pub fn for_property(&self, name: &str) -> f64 {
        match name {
            "w" => self.w_rel_tol,
            "l" => self.l_rel_tol,
            "r" => self.r_rel_tol,
            "c" => self.c_rel_tol,
            "area" | "as" | "ad" => self.area_rel_tol,
            "perim" | "ps" | "pd" => self.perim_rel_tol,
            _ => 0.0,
        }
    }

    pub fn equivalent(&self, name: &str, a: f64, b: f64) -> bool {
        if a == b {
            return a.is_finite();
        }
        let scale = a.abs().max(b.abs());
        scale.is_finite() && scale > 0.0 && ((a - b) / scale).abs() <= self.for_property(name)
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SymmetricPins {
    pub kind: DeviceKind,
    pub pins: [String; 2],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Polarity {
    Nmos,
    Pmos,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Setup {
    pub schema: String,
    pub case: CaseMode,
    pub device_aliases: BTreeMap<String, String>,
    pub primitive_models: BTreeMap<String, DeviceKind>,
    pub mos_polarities: BTreeMap<String, Polarity>,
    pub symmetric_pins: Vec<SymmetricPins>,
    pub directional_classes: Vec<String>,
    pub tolerances: Tolerances,
    pub ignore_classes: Vec<String>,
    pub short_classes: Vec<String>,
    pub blackbox_macros: Vec<String>,
    pub power_nets: Vec<String>,
    pub ground_nets: Vec<String>,
    pub implicit_power_pins: Vec<String>,
    pub implicit_ground_pins: Vec<String>,
    pub compare_junction_geometry: bool,
    pub dbu_per_micron: f64,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            schema: "rustlvs.setup.v1".into(),
            case: CaseMode::Insensitive,
            device_aliases: BTreeMap::new(),
            primitive_models: [("nmos", DeviceKind::Mosfet), ("pmos", DeviceKind::Mosfet)]
                .into_iter()
                .map(|(model, kind)| (model.into(), kind))
                .collect(),
            mos_polarities: BTreeMap::new(),
            symmetric_pins: [
                (DeviceKind::Mosfet, ["D", "S"]),
                (DeviceKind::Resistor, ["A", "B"]),
                (DeviceKind::Capacitor, ["A", "B"]),
            ]
            .into_iter()
            .map(|(kind, pins)| SymmetricPins {
                kind,
                pins: pins.map(str::to_owned),
            })
            .collect(),
            directional_classes: Vec::new(),
            tolerances: Tolerances::default(),
            ignore_classes: Vec::new(),
            short_classes: Vec::new(),
            blackbox_macros: Vec::new(),
            power_nets: ["vdd", "vpwr", "vcc"].map(str::to_owned).into(),
            ground_nets: ["vss", "vgnd", "gnd", "0"].map(str::to_owned).into(),
            implicit_power_pins: ["vdd", "vpwr", "vcc", "vpb", "vnw"]
                .map(str::to_owned)
                .into(),
            implicit_ground_pins: ["vss", "vgnd", "gnd", "vnb", "vpw", "0"]
                .map(str::to_owned)
                .into(),
            compare_junction_geometry: false,
            dbu_per_micron: 1000.0,
        }
    }
}

impl Setup {
    pub fn from_file(path: &Path, limits: &ResourceLimits) -> Result<Self> {
        Self::from_json(&read_bounded(path, limits.max_bytes)?)
            .map_err(|error| error.at(path.display()))
    }

    pub fn from_json(json: &str) -> Result<Self> {
        let mut setup: Self = serde_json::from_str(json)
            .map_err(|error| Error::new("invalid_setup", error.to_string()))?;
        if setup.schema != "rustlvs.setup.v1" {
            return Err(Error::new(
                "invalid_setup",
                format!("unsupported setup schema {}", setup.schema),
            ));
        }
        let norm = |name: String| setup.case.identifier(&name);
        setup.device_aliases = setup
            .device_aliases
            .into_iter()
            .map(|(a, b)| (norm(a), norm(b)))
            .collect();
        setup.primitive_models = setup
            .primitive_models
            .into_iter()
            .map(|(a, b)| (norm(a), b))
            .collect();
        setup.mos_polarities = setup
            .mos_polarities
            .into_iter()
            .map(|(a, b)| (norm(a), b))
            .collect();
        for names in [
            &mut setup.power_nets,
            &mut setup.ground_nets,
            &mut setup.implicit_power_pins,
            &mut setup.implicit_ground_pins,
            &mut setup.ignore_classes,
            &mut setup.short_classes,
            &mut setup.blackbox_macros,
            &mut setup.directional_classes,
        ] {
            for name in names {
                *name = setup.case.identifier(name);
            }
        }
        for alias in setup.device_aliases.keys() {
            let mut seen = BTreeSet::new();
            let mut name = alias;
            while let Some(next) = setup.device_aliases.get(name) {
                if !seen.insert(name) || next.is_empty() {
                    return Err(Error::new(
                        "invalid_setup",
                        format!("invalid device alias chain for {alias}"),
                    ));
                }
                name = next;
            }
        }
        if ["w", "l", "r", "c", "area", "perim"]
            .into_iter()
            .any(|name| !(0.0..1.0).contains(&setup.tolerances.for_property(name)))
            || !setup.dbu_per_micron.is_finite()
            || setup.dbu_per_micron <= 0.0
            || setup
                .power_nets
                .iter()
                .any(|power| setup.ground_nets.contains(power))
            || setup
                .implicit_power_pins
                .iter()
                .any(|power| setup.implicit_ground_pins.contains(power))
        {
            return Err(Error::new(
                "invalid_setup",
                "invalid tolerance, DBU scale, or rail groups",
            ));
        }
        let mut kinds = BTreeSet::new();
        for group in &mut setup.symmetric_pins {
            group
                .pins
                .iter_mut()
                .for_each(|pin| pin.make_ascii_uppercase());
            group.pins.sort();
            let expected = match group.kind {
                DeviceKind::Mosfet => ["D", "S"],
                DeviceKind::Resistor | DeviceKind::Capacitor => ["A", "B"],
                _ => {
                    return Err(Error::new(
                        "invalid_setup",
                        "unsupported symmetric device pins",
                    ));
                }
            };
            if group.pins != expected || !kinds.insert(group.kind) {
                return Err(Error::new(
                    "invalid_setup",
                    "invalid or repeated symmetric pin group",
                ));
            }
        }
        if setup
            .primitive_models
            .values()
            .any(|kind| kind.is_instance())
        {
            return Err(Error::new(
                "invalid_setup",
                "primitive models must denote primitive devices",
            ));
        }
        Ok(setup)
    }

    pub fn canonical_class<'a>(&'a self, raw: &'a str) -> &'a str {
        let mut class = raw;
        for _ in 0..self.device_aliases.len() {
            match self.device_aliases.get(class) {
                Some(next) => class = next,
                None => break,
            }
        }
        class
    }

    pub fn primitive(&self, model: &str) -> Option<DeviceKind> {
        self.primitive_models
            .get(model)
            .or_else(|| self.primitive_models.get(self.canonical_class(model)))
            .copied()
    }

    pub fn ignored(&self, class: &str) -> bool {
        self.ignore_classes
            .iter()
            .any(|pattern| glob(pattern, class))
    }

    pub fn shorted(&self, class: &str) -> bool {
        self.short_classes
            .iter()
            .any(|pattern| glob(pattern, class))
    }

    pub fn blackboxed(&self, class: &str) -> bool {
        self.blackbox_macros
            .iter()
            .any(|pattern| glob(pattern, class))
    }

    pub fn symmetric(&self, kind: DeviceKind, class: &str) -> Option<&[String; 2]> {
        if self
            .directional_classes
            .iter()
            .any(|pattern| glob(pattern, class))
        {
            return None;
        }
        self.symmetric_pins
            .iter()
            .find(|group| group.kind == kind)
            .map(|group| &group.pins)
    }

    pub fn role<'a>(&'a self, kind: DeviceKind, class: &str, pin: &'a str) -> &'a str {
        match self.symmetric(kind, class) {
            Some([first, second]) if pin == second => first,
            _ => pin,
        }
    }

    pub fn polarity(&self, name: &str) -> Option<Polarity> {
        let class = self.canonical_class(name);
        self.mos_polarities.get(class).copied().or_else(|| {
            let name = class.to_ascii_lowercase();
            if name.contains("nmos") || name.contains("nfet") {
                Some(Polarity::Nmos)
            } else if name.contains("pmos") || name.contains("pfet") {
                Some(Polarity::Pmos)
            } else {
                None
            }
        })
    }

    /// The rail group to use for a cell port omitted by powered Verilog.
    pub fn implicit_rail(&self, port: &str) -> Option<&[String]> {
        if self.implicit_power_pins.iter().any(|name| name == port) {
            Some(&self.power_nets)
        } else if self.implicit_ground_pins.iter().any(|name| name == port) {
            Some(&self.ground_nets)
        } else {
            None
        }
    }
}

pub fn glob(pattern: &str, value: &str) -> bool {
    let (pattern, value) = (pattern.as_bytes(), value.as_bytes());
    let (mut p, mut v) = (0, 0);
    let mut star = None;
    while v < value.len() {
        match pattern.get(p) {
            Some(&b'*') => {
                star = Some((p, v));
                p += 1;
            }
            Some(&c) if c == b'?' || c == value[v] => {
                p += 1;
                v += 1;
            }
            _ => match star.as_mut() {
                Some((at, end)) => {
                    *end += 1;
                    v = *end;
                    p = *at + 1;
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|&c| c == b'*')
}
