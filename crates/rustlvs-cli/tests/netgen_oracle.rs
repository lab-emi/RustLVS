#![deny(unsafe_code)]

mod common;

use common::{command, pdk_root, report, scratch, tool, write};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

struct Profile {
    pdk: &'static str,
    library: &'static str,
    inv: &'static str,
    nand: &'static str,
    inv_ports: &'static [&'static str],
    nand_ports: &'static [&'static str],
    nmos: &'static str,
    pmos: &'static str,
    power: &'static str,
    ground: &'static str,
}

const PROFILES: [Profile; 3] = [
    Profile {
        pdk: "ihp-sg13g2",
        library: "libs.ref/sg13g2_stdcell/cdl/sg13g2_stdcell.cdl",
        inv: "sg13g2_inv_1",
        nand: "sg13g2_nand2_1",
        inv_ports: &["Y", "A", "VDD", "VSS"],
        nand_ports: &["Y", "A", "B", "VDD", "VSS"],
        nmos: "sg13_lv_nmos",
        pmos: "sg13_lv_pmos",
        power: "VDD",
        ground: "VSS",
    },
    Profile {
        pdk: "sky130A",
        library: "libs.ref/sky130_fd_sc_hd/spice/sky130_fd_sc_hd.spice",
        inv: "sky130_fd_sc_hd__inv_1",
        nand: "sky130_fd_sc_hd__nand2_1",
        inv_ports: &["A", "VGND", "VNB", "VPB", "VPWR", "Y"],
        nand_ports: &["A", "B", "VGND", "VNB", "VPB", "VPWR", "Y"],
        nmos: "sky130_fd_pr__nfet_01v8",
        pmos: "sky130_fd_pr__pfet_01v8_hvt",
        power: "VPWR",
        ground: "VGND",
    },
    Profile {
        pdk: "gf180mcuD",
        library: "libs.ref/gf180mcu_fd_sc_mcu7t5v0/spice/gf180mcu_fd_sc_mcu7t5v0.spice",
        inv: "gf180mcu_fd_sc_mcu7t5v0__inv_1",
        nand: "gf180mcu_fd_sc_mcu7t5v0__nand2_1",
        inv_ports: &["I", "ZN", "VDD", "VNW", "VPW", "VSS"],
        nand_ports: &["A1", "A2", "ZN", "VDD", "VNW", "VPW", "VSS"],
        nmos: "nfet_05v0",
        pmos: "pfet_05v0",
        power: "VDD",
        ground: "VSS",
    },
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Mutation {
    Clean,
    Open,
    Short,
    MissingFet,
    WrongWidth,
}

struct Instance {
    name: String,
    master: String,
    pins: Vec<(String, String)>,
}

struct Array {
    rows: usize,
    cols: usize,
    power: &'static str,
    ground: &'static str,
    instances: Vec<Instance>,
}

impl Array {
    fn new(profile: &Profile, rows: usize, cols: usize) -> Self {
        let mut instances = Vec::new();
        for row in 0..rows {
            let wl = format!("wl_{row}");
            instances.push(instance(
                format!("DEC_{row}"),
                "row_decode",
                &[
                    ("ROW", &format!("row[{row}]")),
                    ("EN", "en"),
                    ("WL", &wl),
                    (profile.power, profile.power),
                    (profile.ground, profile.ground),
                ],
            ));
            for col in 0..cols {
                instances.push(instance(
                    format!("BIT_{row}_{col}"),
                    "sram6t",
                    &[
                        ("WL", &wl),
                        ("BL", &format!("bl[{col}]")),
                        ("BLB", &format!("blb[{col}]")),
                        (profile.power, profile.power),
                        (profile.ground, profile.ground),
                    ],
                ));
            }
        }
        Self {
            rows,
            cols,
            instances,
            power: profile.power,
            ground: profile.ground,
        }
    }

    fn spice(&self, mutation: Mutation) -> String {
        let mut top = format!(".subckt top en {} {}", self.power, self.ground);
        for row in (0..self.rows).rev() {
            write!(top, " row[{row}]").unwrap();
        }
        for bus in ["bl", "blb"] {
            for col in (0..self.cols).rev() {
                write!(top, " {bus}[{col}]").unwrap();
            }
        }
        top.push('\n');
        for instance in &self.instances {
            write!(top, "X{}", instance.name).unwrap();
            for (pin, net) in &instance.pins {
                let net = match (instance.name.as_str(), mutation, pin.as_str()) {
                    ("BIT_1_1", Mutation::Open, "WL") => "cut_wordline",
                    ("BIT_1_1", Mutation::Short, "BLB") => "bl[1]",
                    _ => net,
                };
                write!(top, " {net}").unwrap();
            }
            writeln!(top, " {}", instance.master).unwrap();
        }
        top.push_str(".ends top\n");
        top
    }

    fn verilog(&self, explicit_power: bool) -> String {
        let mut top = format!(
            "module top(en, {}, {}, row, bl, blb);\ninput en, {}, {};\ninput [{}:0] row;\ninout [{}:0] bl;\ninout [{}:0] blb;\n",
            self.power,
            self.ground,
            self.power,
            self.ground,
            self.rows - 1,
            self.cols - 1,
            self.cols - 1,
        );
        for row in 0..self.rows {
            writeln!(top, "wire wl_{row};").unwrap();
        }
        for instance in &self.instances {
            write!(top, "{} X{}(", instance.master, instance.name).unwrap();
            let ports: Vec<_> = instance
                .pins
                .iter()
                .filter(|(pin, _)| explicit_power || (pin != self.power && pin != self.ground))
                .map(|(pin, net)| format!(".{pin}({net})"))
                .collect();
            writeln!(top, "{});", ports.join(",")).unwrap();
        }
        top.push_str("endmodule\n");
        top
    }
}

fn instance(name: String, master: &str, pins: &[(&str, &str)]) -> Instance {
    Instance {
        name,
        master: master.into(),
        pins: pins
            .iter()
            .map(|(a, b)| ((*a).into(), (*b).into()))
            .collect(),
    }
}

fn standard_cell(ports: &[&str], name: &str, inputs: &[&str], output: &str, p: &Profile) -> String {
    let mut input = inputs.iter();
    let mut result = String::new();
    for port in ports {
        let net = match *port {
            "Y" | "ZN" => output,
            "VDD" | "VPWR" | "VPB" | "VNW" => p.power,
            "VSS" | "VGND" | "VNB" | "VPW" => p.ground,
            _ => input.next().expect("check installed standard-cell pinout"),
        };
        write!(result, " {net}").unwrap();
    }
    format!("X{name}{result}")
}

fn hierarchy(p: &Profile, mutation: Mutation) -> String {
    let inv = standard_cell(p.inv_ports, "INV", &["nbar"], "WL", p);
    let nand = standard_cell(p.nand_ports, "NAND", &["ROW", "EN"], "nbar", p);
    let (power, ground, nmos, pmos) = (p.power, p.ground, p.nmos, p.pmos);
    let mut result = format!(
        ".subckt row_decode ROW EN WL {power} {ground}\n{nand} {}\n{inv} {}\n.ends row_decode\n\
         .subckt sram6t WL BL BLB {power} {ground}\n",
        p.nand, p.inv,
    );
    let n_width = if mutation == Mutation::WrongWidth {
        "1.25u"
    } else {
        "1u"
    };
    writeln!(
        result,
        "MN0 Q QB {ground} {ground} {nmos} W={n_width} L=0.15u"
    )
    .unwrap();
    writeln!(result, "MN1 QB Q {ground} {ground} {nmos} W=1u L=0.15u").unwrap();
    writeln!(result, "MP0 Q QB {power} {power} {pmos} W=0.5u L=0.15u").unwrap();
    writeln!(result, "MP1 QB Q {power} {power} {pmos} W=0.5u L=0.15u").unwrap();
    writeln!(result, "MA0 BL WL Q {ground} {nmos} W=0.7u L=0.15u").unwrap();
    if mutation != Mutation::MissingFet {
        writeln!(result, "MA1 BLB WL QB {ground} {nmos} W=0.7u L=0.15u").unwrap();
    }
    result.push_str(".ends sram6t\n");
    result
}

fn oracle(dir: &Path, layout: &Path, schematic: &Path, setup: &Path) -> (bool, Duration) {
    let destination = dir.join("netgen-report.txt");
    if destination.exists() {
        fs::remove_file(&destination).unwrap();
    }
    let with_top = |path: &Path| format!("{} top", path.display());
    let start = Instant::now();
    let output = Command::new(tool("netgen", "RUSTLVS_NETGEN"))
        .current_dir(dir)
        .env("TMPDIR", dir)
        .arg("-batch")
        .arg("lvs")
        .arg(with_top(layout))
        .arg(with_top(schematic))
        .arg(setup)
        .arg(&destination)
        .output()
        .expect("Netgen 1.5.330 is required");
    let elapsed = start.elapsed();
    (oracle_verdict(&destination, &output), elapsed)
}

fn powered_oracle(
    dir: &Path,
    layout: &Path,
    verilog: &Path,
    library: &Path,
    cells: &Path,
    setup: &Path,
) -> bool {
    let report = dir.join("netgen-hdl-report.txt");
    if report.exists() {
        fs::remove_file(&report).unwrap();
    }
    let script = write(
        dir,
        "netgen-hdl.tcl",
        r#"
set layout [readnet spice $env(RUSTLVS_TEST_LAYOUT)]
set schematic [readnet spice $env(RUSTLVS_TEST_LIBRARY)]
readnet spice $env(RUSTLVS_TEST_CELLS) $schematic
readnet verilog $env(RUSTLVS_TEST_VERILOG) $schematic
lvs [list top $layout] [list top $schematic] $env(RUSTLVS_TEST_SETUP) $env(RUSTLVS_TEST_REPORT)
"#,
    );
    let output = Command::new(tool("netgen", "RUSTLVS_NETGEN"))
        .current_dir(dir)
        .env("TMPDIR", dir)
        .env("RUSTLVS_TEST_LAYOUT", layout)
        .env("RUSTLVS_TEST_LIBRARY", library)
        .env("RUSTLVS_TEST_CELLS", cells)
        .env("RUSTLVS_TEST_VERILOG", verilog)
        .env("RUSTLVS_TEST_SETUP", setup)
        .env("RUSTLVS_TEST_REPORT", &report)
        .args(["-batch", "source"])
        .arg(script)
        .output()
        .expect("Netgen 1.5.330 is required");
    oracle_verdict(&report, &output)
}

fn oracle_verdict(destination: &Path, output: &std::process::Output) -> bool {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() && stdout.contains("Netgen 1.5.330"),
        "{stdout}\n{stderr}"
    );
    let result = fs::read_to_string(destination)
        .unwrap_or_else(|error| panic!("{error}\n{stdout}\n{stderr}"));
    let (_, summary) = result
        .rsplit_once("Final result:")
        .unwrap_or_else(|| panic!("no final Netgen result:\n{result}\n{stdout}\n{stderr}"));
    let yes = summary.contains("Circuits match uniquely")
        || summary.contains("Netlists match uniquely")
        || summary.contains("Circuits match correctly")
        || summary.contains("Netlists match correctly");
    let report_lower = summary.to_ascii_lowercase();
    let no = report_lower.contains("do not match")
        || report_lower.contains("failed pin matching")
        || report_lower.contains("property errors were found")
        || report_lower.contains("the following cells had property errors:");
    assert!(
        yes || no,
        "unrecognized Netgen verdict: {summary}\n{stdout}\n{stderr}"
    );
    yes && !no
}

fn library(profile: &Profile) -> (PathBuf, String, PathBuf) {
    let root = pdk_root(profile.pdk);
    let lib = root.join(profile.library);
    let source =
        fs::read_to_string(&lib).unwrap_or_else(|error| panic!("{}: {error}", lib.display()));
    let setup = root.join(format!("libs.tech/netgen/{}_setup.tcl", profile.pdk));
    assert!(setup.is_file(), "missing foundry setup {}", setup.display());
    (lib, source, setup)
}

#[test]
fn three_real_pdks_agree_on_clean_and_mutated_powered_hierarchies() {
    let dir = scratch();
    let mut compared = 0;
    for profile in &PROFILES {
        let (library, source, setup) = library(profile);
        let array = Array::new(profile, 4, 4);
        let reference = hierarchy(profile, Mutation::Clean);
        let cells = write(dir.path(), "memory.spice", &reference);
        let verilog = write(dir.path(), "powered.v", &array.verilog(true));
        let oracle_reference = write(
            dir.path(),
            "reference.spice",
            &format!("{source}\n{reference}\n{}", array.spice(Mutation::Clean)),
        );
        for mutation in [
            Mutation::Clean,
            Mutation::Open,
            Mutation::Short,
            Mutation::MissingFet,
            Mutation::WrongWidth,
        ] {
            let layout = write(
                dir.path(),
                "layout.spice",
                &format!(
                    "{source}\n{}\n{}",
                    hierarchy(profile, mutation),
                    array.spice(mutation)
                ),
            );
            let output = command(dir.path(), &layout, &verilog)
                .args(["--pdk", profile.pdk, "--top", "top", "--cell-cdl"])
                .arg(&library)
                .arg("--cell-cdl")
                .arg(&cells)
                .output()
                .unwrap();
            let result = report(&output);
            let (netgen, _) = oracle(dir.path(), &layout, &oracle_reference, &setup);
            let native = powered_oracle(dir.path(), &layout, &verilog, &library, &cells, &setup);
            assert_eq!(
                native, netgen,
                "{} {mutation:?} Netgen CDL and powered Verilog differ",
                profile.pdk
            );
            let expected = mutation == Mutation::Clean;
            assert_eq!(
                netgen, expected,
                "{} {mutation:?} Netgen verdict",
                profile.pdk
            );
            assert_eq!(
                output.status.code(),
                Some(i32::from(!netgen)),
                "{} {mutation:?} {result}",
                profile.pdk
            );
            assert_eq!(
                result["verdict"],
                if netgen { "pass" } else { "fail" },
                "{} {mutation:?} {result}",
                profile.pdk
            );
            if netgen {
                assert_eq!(result["subcircuits_matched"], 5);
            }
            compared += 2;
            eprintln!(
                "Netgen 1.5.330 {} {mutation:?} RustLVS={} Netgen (CDL and powered Verilog)={}",
                profile.pdk,
                result["verdict"],
                if netgen { "pass" } else { "fail" }
            );
        }
    }
    assert_eq!(compared, 30);
}

#[test]
fn large_hierarchical_sram_beats_netgen() {
    let dir = scratch();
    let profile = &PROFILES[0];
    let (library, source, setup) = library(profile);
    let array = Array::new(profile, 64, 32);
    let hierarchy = hierarchy(profile, Mutation::Clean);
    let cells = write(dir.path(), "memory.spice", &hierarchy);
    let verilog = write(dir.path(), "powered.v", &array.verilog(false));
    let reference_text = format!("{source}\n{hierarchy}\n{}", array.spice(Mutation::Clean));
    let schematic = write(dir.path(), "reference.spice", &reference_text);
    let layout = write(
        dir.path(),
        "layout.spice",
        &reference_text.replace("wl_", "physical_wl_"),
    );
    let mut rust_time = Vec::new();
    let mut oracle_time = Vec::new();
    let mut devices = 0;
    for _ in 0..3 {
        let start = Instant::now();
        let output = command(dir.path(), &layout, &verilog)
            .args(["--top", "top", "--cell-cdl"])
            .arg(&library)
            .arg("--cell-cdl")
            .arg(&cells)
            .output()
            .unwrap();
        rust_time.push(start.elapsed());
        let result = report(&output);
        assert!(output.status.success(), "{result}");
        devices = result["devices_layout"].as_u64().unwrap();
        assert_eq!(devices, 12_672);
        assert_eq!(result["subcircuits_matched"], 5);
        let (netgen, elapsed) = oracle(dir.path(), &layout, &schematic, &setup);
        oracle_time.push(elapsed);
        assert!(netgen);
    }
    rust_time.sort_unstable();
    oracle_time.sort_unstable();
    let (rust, netgen) = (rust_time[1], oracle_time[1]);
    eprintln!(
        "SRAM 64x32: {devices} devices, median RustLVS {:.3} ms, Netgen 1.5.330 {:.3} ms",
        rust.as_secs_f64() * 1000.0,
        netgen.as_secs_f64() * 1000.0
    );
    assert!(
        rust < Duration::from_secs(2) && rust < netgen,
        "RustLVS {rust:?}, Netgen {netgen:?}"
    );
}
