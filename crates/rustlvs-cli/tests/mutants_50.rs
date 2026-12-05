#![deny(unsafe_code)]

mod common;

use common::{command, report, scratch, write};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

const MACRO_SETUP: &str = r#"{"schema":"rustlvs.setup.v1","blackbox_macros":["memory"]}"#;
const LOGIC: &str = "\
.subckt logic a b y vdd vss
Mn0 y a internal vss nmos W=1u L=0.15u * xy=(91,-91)
Mn1 internal b vss vss nmos W=1u L=0.15u * xy=(92,-92)
Mp0 y a vdd vdd pmos W=1u L=0.15u * xy=(93,-93)
Mp1 y b vdd vdd pmos W=1u L=0.15u * xy=(94,-94)
.ends logic
";
const TOPOLOGY: &str = "\
.subckt memory a[4] a[3] z vpwr vgnd
.ends memory
.subckt top a b c clk reset vdd vss b[1] b[0] a[4] a[3]
+ out clkout resetout outbulk pout outsrc outmid prot qc qb qe rv1 rv2 cv1 cv2 rs1 rs2 zout logicout
Mmain out a mid vss nmos W=1u L=0.15u * xy=(1,-1)
Mclk clkout clk vss vss nmos W=1u L=0.15u * xy=(2,-2)
Mreset resetout reset vss vss nmos W=1u L=0.15u * xy=(3,-3)
Mbulk outbulk c vss vss nmos W=1u L=0.15u * xy=(4,-4)
Mpbulk pout b vdd vdd pmos W=2u L=0.15u * xy=(5,-5)
Msrc outsrc b[0] vdd vdd pmos W=2u L=0.15u * xy=(6,-6)
Rmid mid outmid 1k * xy=(7,-7)
Dprot vss prot diode AREA=2 * xy=(8,-8)
Qmon qc qb qe bipolar AREA=1 * xy=(9,-9)
Rvalue rv1 rv2 10k * xy=(10,-10)
Cvalue cv1 cv2 20f * xy=(11,-11)
Rseries1 rs1 rmid 1k * xy=(12,-12)
Rseries2 rmid rs2 2k * xy=(13,-13)
Xlogic a b[1] logicout vdd vss logic * xy=(14,-14)
Xmem a[4] a[3] zout vdd vss memory * xy=(15,-15)
.ends top
";

#[derive(Clone, Copy)]
enum Side {
    Layout,
    Schematic,
}

struct Witness {
    device: &'static str,
    x: i64,
    side: Side,
}

const fn at(device: &'static str, x: i64) -> Witness {
    Witness {
        device,
        x,
        side: Side::Layout,
    }
}

const fn absent(device: &'static str, x: i64) -> Witness {
    Witness {
        device,
        x,
        side: Side::Schematic,
    }
}

struct Case {
    name: &'static str,
    from: &'static str,
    to: &'static str,
    kind: &'static str,
    witness: Option<Witness>,
    nets: &'static [&'static str],
    property: Option<&'static str>,
    erc: Option<(&'static str, &'static str)>,
}

const fn edit(
    name: &'static str,
    from: &'static str,
    to: &'static str,
    kind: &'static str,
    witness: Witness,
    nets: &'static [&'static str],
) -> Case {
    Case {
        name,
        from,
        to,
        kind,
        witness: Some(witness),
        nets,
        property: None,
        erc: None,
    }
}

const fn property(
    name: &'static str,
    from: &'static str,
    to: &'static str,
    witness: Witness,
    property: &'static str,
) -> Case {
    let mut result = edit(name, from, to, "PropertyMismatch", witness, &[]);
    result.property = Some(property);
    result
}

const fn electrical(mut case: Case, kind: &'static str, net: &'static str) -> Case {
    case.erc = Some((kind, net));
    case
}

const OPEN: &str = "NetSplitOpen";
const SHORT: &str = "NetMergedShort";
const SWAP: &str = "PinSwap";
const MACRO: &str = "MacroInterfaceMismatch";
const EXTRA: &str = "UnmatchedLayoutDevice";
const MISSING: &str = "UnmatchedSchematicDevice";

const CASES: &[Case] = &[
    edit(
        "open_stdcell_input",
        "Xlogic a b[1]",
        "Xlogic cell_cut b[1]",
        OPEN,
        at("xlogic", 14),
        &["cell_cut", "a"],
    ),
    edit(
        "open_bus_bit",
        "Xlogic a b[1]",
        "Xlogic a bus_cut",
        OPEN,
        at("xlogic", 14),
        &["bus_cut", "b[1]"],
    ),
    edit(
        "open_clock",
        "Mclk clkout clk",
        "Mclk clkout clk_cut",
        OPEN,
        at("mclk", 2),
        &["clk_cut", "clk"],
    ),
    edit(
        "open_reset",
        "Mreset resetout reset",
        "Mreset resetout reset_cut",
        OPEN,
        at("mreset", 3),
        &["reset_cut", "reset"],
    ),
    edit(
        "open_ground_rail",
        "Mbulk outbulk c vss vss",
        "Mbulk outbulk c vss rail_cut",
        OPEN,
        at("mbulk", 4),
        &["rail_cut", "vss"],
    ),
    edit(
        "open_macro_pin",
        "Xmem a[4] a[3]",
        "Xmem a[4] macro_cut",
        MACRO,
        at("xmem", 15),
        &["macro_cut", "a[3]"],
    ),
    edit(
        "open_internal_node",
        "Rmid mid outmid",
        "Rmid mid_cut outmid",
        OPEN,
        at("rmid", 7),
        &["mid_cut", "mid"],
    ),
    edit(
        "open_power_rail",
        "Msrc outsrc b[0] vdd vdd",
        "Msrc outsrc b[0] power_cut vdd",
        OPEN,
        at("msrc", 6),
        &["power_cut", "vdd"],
    ),
    edit(
        "open_diode_output",
        "Dprot vss prot",
        "Dprot vss prot_cut",
        OPEN,
        at("dprot", 8),
        &["prot_cut", "prot"],
    ),
    edit(
        "short_adjacent_signal",
        "Mbulk outbulk c",
        "Mbulk outbulk b",
        SHORT,
        at("mbulk", 4),
        &["b", "c"],
    ),
    edit(
        "short_signal_power",
        "Mclk clkout clk",
        "Mclk clkout vdd",
        SHORT,
        at("mclk", 2),
        &["vdd", "clk"],
    ),
    edit(
        "short_signal_ground",
        "Mreset resetout reset",
        "Mreset resetout vss",
        SHORT,
        at("mreset", 3),
        &["vss", "reset"],
    ),
    edit(
        "short_power_ground",
        "Mpbulk pout b vdd vdd",
        "Mpbulk pout b vss vdd",
        SHORT,
        at("mpbulk", 5),
        &["vss", "vdd"],
    ),
    edit(
        "short_adjacent_bus",
        "Msrc outsrc b[0]",
        "Msrc outsrc b[1]",
        SHORT,
        at("msrc", 6),
        &["b[1]", "b[0]"],
    ),
    edit(
        "short_outputs",
        "Rmid mid outmid",
        "Rmid mid clkout",
        SHORT,
        at("rmid", 7),
        &["clkout", "outmid"],
    ),
    edit(
        "short_clock_to_reset",
        "Mclk clkout clk",
        "Mclk clkout reset",
        SHORT,
        at("mclk", 2),
        &["reset", "clk"],
    ),
    edit(
        "short_macro_data_to_power",
        "Xmem a[4] a[3]",
        "Xmem vdd a[3]",
        MACRO,
        at("xmem", 15),
        &["vdd", "a[4]"],
    ),
    edit(
        "short_internal_to_input",
        "Rmid mid outmid",
        "Rmid a outmid",
        SHORT,
        at("rmid", 7),
        &["a", "mid"],
    ),
    edit(
        "swap_mos_gate_source",
        "Mmain out a mid vss",
        "Mmain out mid a vss",
        SWAP,
        at("mmain", 1),
        &["a", "mid"],
    ),
    edit(
        "swap_mos_gate_drain",
        "Mmain out a mid vss",
        "Mmain a out mid vss",
        SWAP,
        at("mmain", 1),
        &["a", "out"],
    ),
    edit(
        "swap_mos_gate_bulk",
        "Mmain out a mid vss",
        "Mmain out vss mid a",
        SWAP,
        at("mmain", 1),
        &["vss", "a"],
    ),
    edit(
        "swap_mos_source_bulk",
        "Mmain out a mid vss",
        "Mmain out a vss mid",
        SWAP,
        at("mmain", 1),
        &["mid", "vss"],
    ),
    edit(
        "swap_asymmetric_cell_inputs",
        "Xlogic a b[1] logicout",
        "Xlogic b[1] a logicout",
        SWAP,
        at("xlogic", 14),
        &["b[1]", "a"],
    ),
    edit(
        "swap_cell_output_input",
        "Xlogic a b[1] logicout",
        "Xlogic logicout b[1] a",
        SWAP,
        at("xlogic", 14),
        &["a", "logicout"],
    ),
    edit(
        "swap_bjt_collector_base",
        "Qmon qc qb qe",
        "Qmon qb qc qe",
        SWAP,
        at("qmon", 9),
        &["qb", "qc"],
    ),
    edit(
        "reverse_diode",
        "Dprot vss prot",
        "Dprot prot vss",
        SWAP,
        at("dprot", 8),
        &["vss", "prot"],
    ),
    property(
        "mos_width_plus_5_percent",
        "Mmain out a mid vss nmos W=1u",
        "Mmain out a mid vss nmos W=1.05u",
        at("mmain", 1),
        "w",
    ),
    property(
        "mos_width_minus_5_percent",
        "Mmain out a mid vss nmos W=1u",
        "Mmain out a mid vss nmos W=0.95u",
        at("mmain", 1),
        "w",
    ),
    property(
        "mos_length_plus_5_percent",
        "L=0.15u * xy=(1,",
        "L=0.1575u * xy=(1,",
        at("mmain", 1),
        "l",
    ),
    property(
        "mos_length_minus_5_percent",
        "L=0.15u * xy=(1,",
        "L=0.1425u * xy=(1,",
        at("mmain", 1),
        "l",
    ),
    property(
        "mos_multiplier",
        "L=0.15u * xy=(1,",
        "L=0.15u M=2 * xy=(1,",
        at("mmain", 1),
        "m*nf",
    ),
    property(
        "mos_fingers",
        "L=0.15u * xy=(1,",
        "L=0.15u NF=3 * xy=(1,",
        at("mmain", 1),
        "m*nf",
    ),
    property(
        "resistor_plus_10_percent",
        "Rvalue rv1 rv2 10k",
        "Rvalue rv1 rv2 11k",
        at("rvalue", 10),
        "r",
    ),
    property(
        "capacitor_plus_10_percent",
        "Cvalue cv1 cv2 20f",
        "Cvalue cv1 cv2 22f",
        at("cvalue", 11),
        "c",
    ),
    property(
        "diode_area",
        "Dprot vss prot diode AREA=2",
        "Dprot vss prot diode AREA=3",
        at("dprot", 8),
        "area",
    ),
    property(
        "series_resistor_sum",
        "Rseries2 rmid rs2 2k",
        "Rseries2 rmid rs2 2.4k",
        at("rseries2", 13),
        "r",
    ),
    property(
        "bjt_area",
        "Qmon qc qb qe bipolar AREA=1",
        "Qmon qc qb qe bipolar AREA=1.2",
        at("qmon", 9),
        "area",
    ),
    edit(
        "nmos_replaced_with_pmos",
        "Mmain out a mid vss nmos",
        "Mmain out a mid vss pmos",
        EXTRA,
        at("mmain", 1),
        &["mid", "out"],
    ),
    edit(
        "missing_transistor",
        "Mmain out a mid vss nmos W=1u L=0.15u * xy=(1,-1)\n",
        "",
        MISSING,
        absent("mmain", 1),
        &[],
    ),
    edit(
        "extra_transistor",
        ".ends top",
        "Mextra out a vss vss nmos W=1u L=0.15u * xy=(31,-31)\n.ends top",
        EXTRA,
        at("mextra", 31),
        &["out"],
    ),
    edit(
        "wrong_hv_device_flavor",
        "Mmain out a mid vss nmos",
        "Mmain out a mid vss sg13_hv_nmos",
        EXTRA,
        at("mmain", 1),
        &[],
    ),
    edit(
        "missing_resistor",
        "Rvalue rv1 rv2 10k * xy=(10,-10)\n",
        "",
        MISSING,
        absent("rvalue", 10),
        &["rv1"],
    ),
    edit(
        "extra_diode",
        ".ends top",
        "Dextra clk prot diode * xy=(32,-32)\n.ends top",
        EXTRA,
        at("dextra", 32),
        &["clk"],
    ),
    edit(
        "wrong_bjt_class",
        "Qmon qc qb qe bipolar",
        "Qmon qc qb qe pnp_alt",
        EXTRA,
        at("qmon", 9),
        &["qc"],
    ),
    edit(
        "missing_capacitor",
        "Cvalue cv1 cv2 20f * xy=(11,-11)\n",
        "",
        MISSING,
        absent("cvalue", 11),
        &["cv1"],
    ),
    electrical(
        edit(
            "nmos_bulk_on_vdd",
            "Mbulk outbulk c vss vss",
            "Mbulk outbulk c vss vdd",
            SHORT,
            at("mbulk", 4),
            &["vdd", "vss"],
        ),
        "WrongBulkRail",
        "vdd",
    ),
    electrical(
        edit(
            "pmos_bulk_on_vss",
            "Mpbulk pout b vdd vdd",
            "Mpbulk pout b vdd vss",
            SHORT,
            at("mpbulk", 5),
            &["vss", "vdd"],
        ),
        "WrongBulkRail",
        "vss",
    ),
    electrical(
        edit(
            "floating_gate",
            "Mclk clkout clk",
            "Mclk clkout floating_gate",
            OPEN,
            at("mclk", 2),
            &["floating_gate", "clk"],
        ),
        "FloatingMosGate",
        "floating_gate",
    ),
    electrical(
        edit(
            "floating_well",
            "Mbulk outbulk c vss vss",
            "Mbulk outbulk c vss floating_well",
            OPEN,
            at("mbulk", 4),
            &["floating_well", "vss"],
        ),
        "FloatingBulk",
        "floating_well",
    ),
    Case {
        name: "dangling_top_port",
        from: "zout logicout\n",
        to: "zout logicout spare\n",
        kind: "PortMismatch",
        witness: None,
        nets: &["spare"],
        property: None,
        erc: Some(("DanglingPort", "spare")),
    },
    electrical(
        edit(
            "rail_strap_short",
            ".ends top",
            "Rstrap vdd vss 0 * xy=(33,-33)\n.ends top",
            EXTRA,
            at("rstrap", 33),
            &["vdd"],
        ),
        "PowerGroundShort",
        "vdd",
    ),
    electrical(
        edit(
            "dangling_capacitor_pin",
            "Cvalue cv1 cv2",
            "Cvalue cv1 dangling",
            OPEN,
            at("cvalue", 11),
            &["dangling", "cv2"],
        ),
        "DanglingPin",
        "dangling",
    ),
    edit(
        "macro_bus_pin_swap",
        "Xmem a[4] a[3]",
        "Xmem a[3] a[4]",
        MACRO,
        at("xmem", 15),
        &["a[3]", "a[4]"],
    ),
    edit(
        "macro_missing_pin",
        "Xmem a[4] a[3] zout vdd vss memory",
        "Xmem a[4] a[3] zout vdd memory",
        MACRO,
        at("xmem", 15),
        &[],
    ),
    edit(
        "macro_extra_instance",
        ".ends top",
        "Xmem2 a[4] a[3] zout vdd vss memory * xy=(34,-34)\n.ends top",
        MACRO,
        at("xmem2", 34),
        &["a[4]"],
    ),
    edit(
        "macro_missing_instance",
        "Xmem a[4] a[3] zout vdd vss memory * xy=(15,-15)\n",
        "",
        MACRO,
        absent("xmem", 15),
        &["a[4]"],
    ),
    edit(
        "macro_port_name",
        ".subckt memory a[4] a[3]",
        ".subckt memory a[4] c[3]",
        MACRO,
        at("xmem", 15),
        &[],
    ),
    edit(
        "macro_bus_declaration_order",
        ".subckt memory a[4] a[3]",
        ".subckt memory a[3] a[4]",
        MACRO,
        at("xmem", 15),
        &[],
    ),
];

fn includes_net(value: &Value, name: &str) -> bool {
    ["layout_net", "schematic_net"]
        .into_iter()
        .any(|key| value[key] == name)
        || value["related_nets"]
            .as_array()
            .is_some_and(|nets| nets.iter().any(|net| net == name))
}

fn coordinates(value: &Value, x: i64) -> bool {
    value["x_dbu"] == x && value["y_dbu"] == -x
}

fn witness(value: &Value, expected: &Witness) -> bool {
    let (device, location, origins) = match expected.side {
        Side::Layout => ("layout_device", value, "layout_origins"),
        Side::Schematic => (
            "schematic_device",
            &value["schematic_location"],
            "schematic_origins",
        ),
    };
    (value[device] == expected.device && coordinates(location, expected.x))
        || value[origins].as_array().is_some_and(|items| {
            items.iter().any(|origin| {
                origin["device"] == expected.device && coordinates(origin, expected.x)
            })
        })
}

fn baseline(dir: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    (
        write(dir, "reference.spice", &format!("{LOGIC}{TOPOLOGY}")),
        write(dir, "setup.json", MACRO_SETUP),
    )
}

#[test]
fn planted_defects_report_the_exact_witness() {
    let dir = scratch();
    let (reference, setup) = baseline(dir.path());
    let mut caught = std::collections::BTreeSet::new();
    for case in CASES {
        assert_eq!(
            TOPOLOGY.matches(case.from).count(),
            1,
            "fixture edit for {}",
            case.name
        );
        let source = TOPOLOGY.replacen(case.from, case.to, 1);
        let layout = write(dir.path(), "layout.spice", &format!("{LOGIC}{source}"));
        let mut cli = command(dir.path(), &layout, &reference);
        cli.args(["--top", "top", "--setup"]).arg(&setup);
        if case.erc.is_some() {
            cli.arg("--erc");
        }
        let output = cli.output().unwrap();
        let data = report(&output);
        assert_eq!(output.status.code(), Some(1), "{} {data}", case.name);
        assert_eq!(data["verdict"], "fail", "{} {data}", case.name);
        assert!(
            data["mismatches"]
                .as_array()
                .unwrap()
                .iter()
                .any(|mismatch| {
                    mismatch["kind"] == case.kind
                        && case
                            .witness
                            .as_ref()
                            .is_none_or(|expected| witness(mismatch, expected))
                        && case.nets.iter().all(|net| includes_net(mismatch, net))
                        && case.property.is_none_or(|key| {
                            mismatch["properties"].as_array().is_some_and(|properties| {
                                properties.iter().any(|property| {
                                    property["name"] == key
                                        && property["actual"] != property["expected"]
                                })
                            })
                        })
                }),
            "{} did not report its exact witness: {data}",
            case.name
        );
        if let Some((kind, net)) = case.erc {
            assert!(
                data["erc_issues"].as_array().unwrap().iter().any(|issue| {
                    issue["kind"] == kind
                        && issue["net"] == net
                        && issue["severity"] == "error"
                        && case
                            .witness
                            .as_ref()
                            .is_none_or(|w| issue["device"] == w.device && coordinates(issue, w.x))
                }),
                "{} ERC did not locate {kind} on {net}: {data}",
                case.name
            );
        }
        assert!(caught.insert(case.name));
    }
    hidden_bitcell_defect(dir.path());
    swapped_powered_verilog(dir.path());
    let total = caught.len() + 2;
    eprintln!("{total}/{total} hostile LVS mutants caught, with exact witnesses");
    assert!(total >= 55);
}

const BITCELL: &str = "\
.subckt bitcell access bl blb vdd vss
Mn0 q qb vss vss nmos W=1u L=0.15u * xy=(81,-81)
Mn1 qb q vss vss nmos W=1u L=0.15u * xy=(82,-82)
Mp0 q qb vdd vdd pmos W=1u L=0.15u * xy=(83,-83)
Mp1 qb q vdd vdd pmos W=1u L=0.15u * xy=(84,-84)
Ma0 bl access q vss nmos W=1u L=0.15u * xy=(85,-85)
Ma1 blb access qb vss nmos W=1u L=0.15u * xy=(86,-86)
.ends bitcell
";

fn hidden_bitcell_defect(dir: &Path) {
    let mut top = String::from(".subckt top bl blb vdd vss");
    for i in 0..64 {
        write!(top, " word[{i}]").unwrap();
    }
    top.push('\n');
    for i in 0..64 {
        writeln!(
            top,
            "Xbit{i} word[{i}] bl blb vdd vss bitcell * xy=({},{})",
            100 + i,
            -(100 + i)
        )
        .unwrap();
    }
    top.push_str(".ends top\n");
    let reference = write(dir, "array-reference.spice", &format!("{BITCELL}{top}"));
    let variant = BITCELL
        .replace("bitcell", "bitcell_bad")
        .replace("W=1u L=0.15u * xy=(85,-85)", "W=1.4u L=0.15u * xy=(95,-95)");
    let defective = top.replace(
        "Xbit42 word[42] bl blb vdd vss bitcell",
        "Xbit42 word[42] bl blb vdd vss bitcell_bad",
    );
    let layout = write(
        dir,
        "array-layout.spice",
        &format!("{BITCELL}{variant}{defective}"),
    );
    let output = command(dir, &layout, &reference)
        .args(["--top", "top"])
        .output()
        .unwrap();
    let data = report(&output);
    assert_eq!(output.status.code(), Some(1), "{data}");
    assert!(
        data["mismatches"]
            .as_array()
            .unwrap()
            .iter()
            .any(|mismatch| {
                mismatch["kind"] == "PropertyMismatch"
                    && mismatch["layout_path"][0] == "xbit42"
                    && witness(mismatch, &at("ma0", 95))
            }),
        "hidden leaf defect: {data}"
    );
}

fn swapped_powered_verilog(dir: &Path) {
    let master = LOGIC.replace("logic", "gate_nand");
    let library = write(dir, "logic.cdl", &master);
    let layout = write(
        dir,
        "hdl-layout.spice",
        &format!(
            "{master}.subckt top a b y vdd vss\nXlogic a b y vdd vss gate_nand * xy=(110,-110)\n.ends top\n"
        ),
    );
    let schematic = write(
        dir,
        "swapped.v",
        "module top(input a,b,vdd,vss,output y); gate_nand Xlogic(.a(b),.b(a),.y(y)); endmodule\n",
    );
    let output = command(dir, &layout, &schematic)
        .arg("--cell-cdl")
        .arg(library)
        .output()
        .unwrap();
    let data = report(&output);
    assert_eq!(output.status.code(), Some(1), "{data}");
    assert!(
        data["mismatches"]
            .as_array()
            .unwrap()
            .iter()
            .any(|mismatch| {
                mismatch["kind"] == SWAP
                    && witness(mismatch, &at("xlogic", 110))
                    && includes_net(mismatch, "a")
                    && includes_net(mismatch, "b")
            }),
        "swapped named HDL ports: {data}"
    );
}

#[test]
fn equivalent_fingers_passives_ignored_cells_and_renamed_hierarchy() {
    let dir = scratch();
    let reference = write(
        dir.path(),
        "reference.spice",
        "\
.subckt leaf D G S B
Mref D G S B sg13_lv_nmos W=2u L=0.15u
.ends
.subckt top a b c d body
Xu a b c body leaf
Rref a d 1k
Cref c d 20f
.ends
",
    );
    for split in [1, 2, 4] {
        let mut layout = String::from(".subckt physically_renamed D G S B\n");
        for i in 0..split {
            writeln!(
                layout,
                "Mphysical_{i} S G D B nmos_lv W={}u L=0.15u",
                2.0 / f64::from(split)
            )
            .unwrap();
        }
        layout.push_str(
            "\
.ends
.subckt chip d b c body a
Xrenamed a b c body physically_renamed
Rxyz leaf_wire a 500
Rzxy d leaf_wire 1k
Ryxz leaf_wire d 1k
Cx d other_wire 40f
Cy other_wire c 20f
Cz c other_wire 20f
Xfill a body sg13g2_fill_1
Xdecap a body sg13g2_decap_3
Xtap a body sg13g2_tap_1
.ends
",
        );
        let layout = write(dir.path(), "layout.cdl", &layout);
        for flat in [false, true] {
            let mut cli = command(dir.path(), &layout, &reference);
            cli.args(["--layout-top", "chip", "--schematic-top", "top"]);
            if flat {
                cli.arg("--flat");
            }
            let output = cli.output().unwrap();
            let data = report(&output);
            assert_eq!(
                output.status.code(),
                Some(0),
                "split={split} flat={flat}: {data}"
            );
            assert_eq!(data["verdict"], "pass");
            assert_eq!(data["subcircuits_matched"], if flat { 1 } else { 2 });
        }
    }

    let path_a = write(
        dir.path(),
        "renamed-a.spice",
        "\
.subckt top a b c vdd vss
Mone outer a inner vss nmos W=1u L=0.15u
Mtwo inner b vss vss nmos W=1u L=0.15u
Mthree c outer vdd vdd pmos W=1u L=0.15u
.ends
",
    );
    let path_b = write(
        dir.path(),
        "renamed-b.spice",
        "\
.subckt top a b c vdd vss
Mm3 c z vdd vdd pmos W=1.009u L=0.15u
Mm2 vss b k vss nmos W=1u L=0.15u
Mm1 k a z vss nmos W=1u L=0.15u
.ends
",
    );
    let output = command(dir.path(), &path_b, &path_a).output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", report(&output));
}

#[test]
fn deterministic_report_and_rustlayout_overlay() {
    let dir = scratch();
    let (reference, setup) = baseline(dir.path());
    let layout = write(
        dir.path(),
        "layout.spice",
        &format!(
            "{LOGIC}{}",
            TOPOLOGY.replace("Mclk clkout clk", "Mclk clkout clk_cut")
        ),
    );
    let mut results = Vec::new();
    for threads in ["1", "2", "4"] {
        let overlay = dir.path().join(format!("overlay-{threads}.json"));
        let output = command(dir.path(), &layout, &reference)
            .args(["--top", "top", "--threads", threads, "--setup"])
            .arg(&setup)
            .arg("--out-overlay")
            .arg(&overlay)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        let data = report(&output);
        assert_eq!(data["schema"], "rusteda.v1");
        assert!(data["wall_ms"].is_null());
        let bytes = fs::read(overlay).unwrap();
        let overlay: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(overlay["schema"], "rustlayout.overlay.v1");
        assert_eq!(overlay["kind"], "lvs");
        assert_eq!(overlay["dbu_per_micron"], 1000.0);
        assert!(
            overlay["markers"].as_array().unwrap().iter().any(|marker| {
                marker["bbox_dbu"] == serde_json::json!([2, -2, 2, -2])
                    && marker["category"] == OPEN
            }),
            "{overlay}"
        );
        eprintln!(
            "{threads}T report SHA-256 {}; overlay SHA-256 {}",
            sha256(&output.stdout),
            sha256(&bytes)
        );
        results.push((output.stdout, bytes));
    }
    assert!(results.windows(2).all(|pair| pair[0] == pair[1]));
}

fn sha256(bytes: &[u8]) -> String {
    let mut hex = String::new();
    for byte in Sha256::digest(bytes) {
        write!(hex, "{byte:02x}").unwrap();
    }
    hex
}
