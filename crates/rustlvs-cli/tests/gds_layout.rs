#![deny(unsafe_code)]

mod common;

use common::{command, pdk_root, report, scratch, tool, write};
use std::fs;
use std::process::Command;

#[test]
fn ihp_gds_device_extraction_agrees_with_klayout() {
    let root = pdk_root("ihp-sg13g2").join("libs.tech/klayout/tech/lvs");
    let cell = "sg13g2_inv_1";
    let fixture = root.join("testing/testcases/sg13g2_cells").join(cell);
    let source_gds = fixture.join("layout/sg13g2_inv_1.gds");
    let original = fixture.join("netlist/sg13g2_inv_1.cdl");
    let dir = scratch();
    let gds = dir.path().join("sg13g2_inv_1.gds");
    fs::copy(source_gds, &gds).unwrap();
    let source = fs::read_to_string(original).unwrap();
    assert!(source.contains("w=740.00n"));
    let binary = tool("klayout", "RUSTLVS_KLAYOUT");
    let version = Command::new(&binary)
        .arg("-v")
        .output()
        .expect("KLayout 0.30.13 is required");
    assert!(
        version.status.success()
            && String::from_utf8_lossy(&version.stdout).contains("KLayout 0.30.13")
    );

    for (good, cdl) in [
        (true, source.clone()),
        (false, source.replacen("w=740.00n", "w=1.3u", 1)),
    ] {
        let cdl = write(dir.path(), "inverter.cdl", &cdl);
        let overlay = dir.path().join("lvs.json");
        let output = command(dir.path(), &gds, &cdl)
            .args(["--top", cell, "--out-overlay"])
            .arg(&overlay)
            .output()
            .unwrap();
        let data = report(&output);
        assert_eq!(output.status.code(), Some(i32::from(!good)), "{data}");
        assert_eq!(data["devices_layout"], 2);
        if !good {
            assert!(
                data["mismatches"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|mismatch| {
                        mismatch["kind"] == "PropertyMismatch"
                            && mismatch["properties"][0]["name"] == "w"
                    }),
                "{data}"
            );
        }
        let overlay: serde_json::Value =
            serde_json::from_slice(&fs::read(overlay).unwrap()).unwrap();
        assert_eq!(overlay["schema"], "rustlayout.overlay.v1");
        assert!(
            (overlay["dbu_per_micron"].as_f64().unwrap() - 1000.0).abs() < 1e-9,
            "{overlay}"
        );

        let deck = Command::new(&binary)
            .current_dir(dir.path())
            .env("TMPDIR", dir.path())
            .args(["-b", "-r"])
            .arg(root.join("sg13g2.lvs"))
            .args([
                "-rd",
                &format!("input={}", gds.display()),
                "-rd",
                &format!("schematic={}", cdl.display()),
            ])
            .args(["-rd", &format!("topcell={cell}")])
            .args([
                "-rd",
                &format!("report={}", dir.path().join("result.lvsdb").display()),
            ])
            .args([
                "-rd",
                &format!("log={}", dir.path().join("deck.log").display()),
            ])
            .args([
                "-rd",
                &format!(
                    "target_netlist={}",
                    dir.path().join("extracted.cir").display()
                ),
            ])
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&deck.stdout);
        let err = String::from_utf8_lossy(&deck.stderr);
        assert!(deck.status.success(), "{out}\n{err}");
        let equivalent = out.contains("Congratulations! Netlists match.");
        let different = out.contains("Netlists don't match");
        assert_ne!(equivalent, different, "{out}\n{err}");
        assert_eq!(equivalent, good, "{out}\n{err}\nRustLVS: {data}");
        eprintln!(
            "KLayout 0.30.13 IHP inverter GDS: RustLVS and KLayout {}",
            if good { "pass" } else { "fail" }
        );
    }
}
