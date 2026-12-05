#![deny(unsafe_code)]

mod common;

use common::{command, report, scratch, write};
use std::fmt::Write as _;

#[test]
fn spice_includes_parameters_globals_continuations_and_coordinates() {
    let dir = scratch();
    let cell = "\
.subckt physical A Y params: width=1u
.param cl={100n + 50n}
Mphysical Y A VSS VSS nmos W={2 * width}
+ L={cl} $X=48 $Y=-26
.ends physical
";
    write(dir.path(), "physical cells.cdl", cell);
    let layout = write(
        dir.path(),
        "layout.cir",
        "\
.global VSS
.include \"physical cells.cdl\"
.param u_half=750n u_middle={2*u_half}
.subckt Chip A Y VSS
XU A Y physical width={u_middle}
.ends Chip
",
    );
    let source = "\
.global vss
.subckt reference a y
M0 y a vss vss nmos w=3u l=0.15u
.ends
.subckt chip a y vss
Xrenamed a y reference
.ends
";
    let schematic = write(dir.path(), "schematic.spi", source);
    for mode in [false, true] {
        let mut compare = command(dir.path(), &layout, &schematic);
        if mode {
            compare.arg("--flat");
        }
        let output = compare.output().unwrap();
        assert_eq!(output.status.code(), Some(0), "{}", report(&output));
    }
    write(
        dir.path(),
        "schematic.spi",
        &source.replace("w=3u", "w=3.2u"),
    );
    let output = command(dir.path(), &layout, &schematic).output().unwrap();
    let data = report(&output);
    assert_eq!(output.status.code(), Some(1), "{data}");
    let finding = &data["mismatches"][0];
    assert_eq!(finding["kind"], "PropertyMismatch");
    assert_eq!(finding["layout_path"][0], "xu");
    assert_eq!(finding["layout_device"], "mphysical");
    assert_eq!(finding["x_dbu"], 48);
    assert_eq!(finding["y_dbu"], -26);
    assert_eq!(finding["properties"][0]["name"], "w");
}

#[test]
fn powered_verilog_aliases_preserve_bus_order_and_pin_names() {
    let dir = scratch();
    let macro_body = ".subckt mem A[3] A[4] Q VPWR VGND\n.ends mem\n";
    let library = write(dir.path(), "cells.cdl", macro_body);
    let layout = write(
        dir.path(),
        "layout.spice",
        &format!(
            "{macro_body}.subckt top a[4] a[3] vpwr vgnd q\nXmemory a[4] a[3] q vpwr vgnd mem\n.ends\n"
        ),
    );
    let schematic = write(
        dir.path(),
        "powered.v",
        "\
module top(a, q, vpwr, vgnd);
input [4:3] a;
output q;
inout vpwr, vgnd;
assign reversed = {a[4], a[3]};
mem Xmemory(.A(reversed), .Q(q));
wire [3:4] reversed;
endmodule
",
    );
    let setup = write(
        dir.path(),
        "setup.json",
        r#"{"schema":"rustlvs.setup.v1","blackbox_macros":["mem"]}"#,
    );
    let output = command(dir.path(), &layout, &schematic)
        .arg("--cell-cdl")
        .arg(library)
        .arg("--setup")
        .arg(setup)
        .args(["--threads", "4", "--erc", "--erc-schematic"])
        .output()
        .unwrap();
    let data = report(&output);
    assert_eq!(output.status.code(), Some(0), "{data}");
    assert_eq!(data["subcircuits_matched"], 2);
}

#[test]
fn explicit_case_preservation_requires_matching_port_spellings() {
    let dir = scratch();
    let a = write(
        dir.path(),
        "layout.cdl",
        ".subckt Chip A Y\nR1 A Y 10k\n.ends\n",
    );
    let b = write(
        dir.path(),
        "reference.spice",
        ".subckt chip a y\nr2 a y 10k\n.ends\n",
    );
    let output = command(dir.path(), &a, &b).output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", report(&output));
    let setup = write(
        dir.path(),
        "case.json",
        r#"{"schema":"rustlvs.setup.v1","case":"preserve"}"#,
    );
    let output = command(dir.path(), &a, &b)
        .arg("--setup")
        .arg(setup)
        .output()
        .unwrap();
    let data = report(&output);
    assert_eq!(output.status.code(), Some(1), "{data}");
    assert_eq!(data["mismatches"][0]["kind"], "PortMismatch");
}

fn cycles(lengths: &[usize]) -> String {
    let mut source = String::from(".subckt top\n");
    let mut offset = 0;
    for &length in lengths {
        for node in 0..length {
            writeln!(
                source,
                "D{} q{} q{} diode",
                node + offset,
                node + offset,
                (node + 1) % length + offset,
            )
            .unwrap();
        }
        offset += length;
    }
    source.push_str(".ends top\n");
    source
}

#[test]
fn pair_refinement_separates_two_regular_graphs_before_backtracking() {
    let dir = scratch();
    let a = write(dir.path(), "cycle.cdl", &cycles(&[8]));
    let b = write(dir.path(), "split.cdl", &cycles(&[4, 4]));
    let limit = write(dir.path(), "limits.json", r#"{"max_backtracks":0}"#);
    let output = command(dir.path(), &a, &b)
        .arg("--limits")
        .arg(limit)
        .output()
        .unwrap();
    let data = report(&output);
    assert_eq!(output.status.code(), Some(1), "{data}");
    assert_eq!(data["verdict"], "fail");
}

#[test]
fn exhausted_budgets_are_coded_unverified_in_both_serial_and_parallel_modes() {
    let dir = scratch();
    let a = write(dir.path(), "cycle.spice", &cycles(&[8]));
    for (field, limits) in [
        ("max_bytes", r#"{"max_bytes":1}"#),
        ("max_lines", r#"{"max_lines":1}"#),
        ("max_devices", r#"{"max_devices":1}"#),
        ("max_nodes", r#"{"max_nodes":1}"#),
        ("max_depth", r#"{"max_depth":0}"#),
        (
            "max_backtracks",
            r#"{"max_pair_nodes":0,"max_backtracks":0}"#,
        ),
        ("max_wl_iters", r#"{"max_wl_iters":0}"#),
        ("max_wl_work", r#"{"max_wl_work":0}"#),
        ("max_pair_work", r#"{"max_pair_work":0}"#),
        ("max_hierarchy_pairs", r#"{"max_hierarchy_pairs":0}"#),
    ] {
        let file = write(dir.path(), "limits.json", limits);
        let mut modes = Vec::new();
        for threads in ["1", "4"] {
            let output = command(dir.path(), &a, &a)
                .arg("--limits")
                .arg(&file)
                .args(["--threads", threads])
                .output()
                .unwrap();
            let data = report(&output);
            assert_eq!(output.status.code(), Some(2), "{field}: {data}");
            assert_eq!(data["verdict"], "unverified");
            assert_eq!(data["error"]["code"], field);
            modes.push(output.stdout);
        }
        assert_eq!(modes[0], modes[1], "{field}");
    }
}

#[test]
fn many_identical_candidates_do_not_exhaust_the_backtracking_budget() {
    let dir = scratch();
    let mut layout = String::from(".subckt top c b e\n");
    let mut reference = layout.clone();
    for index in 0..1024 {
        writeln!(layout, "Qphysical{index} c b e bjt area=1").unwrap();
        writeln!(reference, "Qdesign{index} c b e bjt area=1").unwrap();
    }
    layout.push_str(".ends\n");
    reference.push_str(".ends\n");
    let a = write(dir.path(), "layout.spice", &layout);
    let b = write(dir.path(), "reference.spice", &reference);
    let limit = write(dir.path(), "limits.json", r#"{"max_backtracks":1100}"#);
    let output = command(dir.path(), &a, &b)
        .arg("--limits")
        .arg(limit)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", report(&output));
}
