#![allow(dead_code)]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::TempDir;

pub fn scratch() -> TempDir {
    tempfile::Builder::new()
        .prefix("rustlvs-")
        .tempdir_in(env!("CARGO_TARGET_TMPDIR"))
        .unwrap()
}

pub fn write(dir: &Path, name: &str, text: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, text).unwrap();
    path
}

pub fn cli(dir: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rustlvs"));
    command.env("TMPDIR", dir).current_dir(dir);
    command
}

pub fn report(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "{error}: stdout={}, stderr={}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

pub fn command(dir: &Path, layout: &Path, schematic: &Path) -> Command {
    let mut command = cli(dir);
    command
        .arg("compare")
        .arg("--json")
        .arg("--layout")
        .arg(layout)
        .arg("--schematic")
        .arg(schematic);
    command
}

pub fn pdk_root(name: &str) -> PathBuf {
    let (env, path) = match name {
        "ihp-sg13g2" => (
            "RUSTLVS_IHP_PDK",
            "ihp-open-pdk/0fb193056ce47b8dcc2d6634037123ff14fc49e5e65948bd024a630380e08842/root/ihp-sg13g2",
        ),
        "sky130A" => (
            "RUSTLVS_SKY130_PDK",
            "sky130/3f30905e77ada11356a5098441448049bb2084ef83d9dcb23642006b5acd1ec2/root/ciel/sky130/versions/e7a6777d157a9d94c7ac757457b9e4309e9e9000/sky130A",
        ),
        "gf180mcuD" => (
            "RUSTLVS_GF180_PDK",
            "gf180mcu/ed7228f6a47790ce8d9f717d59513a0ae86a2c4e5d35bf605875e4b799dc0c09/root/share/pdk/gf180mcuD",
        ),
        _ => panic!("unknown test PDK {name}"),
    };
    if let Some(value) = std::env::var_os(env) {
        PathBuf::from(value)
    } else {
        let home = std::env::var_os("HOME").expect("HOME is required to locate the host PDKs");
        PathBuf::from(home).join("pdks").join(path)
    }
}

pub fn tool(name: &str, env: &str) -> PathBuf {
    if let Some(path) = std::env::var_os(env) {
        return PathBuf::from(path);
    }
    if let Some(home) = std::env::var_os("HOME") {
        let path = PathBuf::from(home).join("bin").join(name);
        if path.is_file() {
            return path;
        }
    }
    PathBuf::from(name)
}
