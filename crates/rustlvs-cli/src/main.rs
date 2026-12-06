#![deny(unsafe_code)]

mod layout;

use clap::{Args, Parser, Subcommand, ValueEnum};
use layout::Extraction;
use rusteda_compute::device::{DeviceChoice, DeviceDecision, WorkloadProfile, select_device};
use rustlvs_erc::{Issue, Severity};
use rustlvs_match::{Mismatch, Options, Verdict, compare};
use rustlvs_netlist::{
    Circuit, Error, Location, Pdk, ResourceLimits, Result, Setup, read_bounded, read_spice,
    read_verilog,
};
use serde::Serialize;
use std::collections::BTreeSet;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

const AFTER_HELP: &str = "\
Getting Started:
  # Compare a GDSII layout against a SPICE/CDL schematic:
  rustlvs compare --layout chip.gds --schematic chip.spice --pdk ihp-sg13g2 --threads 0

  # Flat LVS with Apple Metal GPU 1-WL color refinement (or auto) and JSON report:
  rustlvs compare --layout chip.spice --schematic ref.spice --pdk sky130 --flat --device auto --format json --verbose

  # Compare with electrical rule checks (ERC) and RustLayout overlay output:
  rustlvs compare --layout chip.gds --schematic chip.v --pdk gf180 --cell-cdl stdcells.cdl --erc --out-overlay lvs.overlay.json

  # Run standalone ERC on a SPICE or Verilog netlist:
  rustlvs erc --netlist chip.spice --pdk ihp --format json";

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum CliDevice {
    Cpu,
    Gpu,
    Auto,
    Metal,
    Cuda,
}

impl From<CliDevice> for DeviceChoice {
    fn from(value: CliDevice) -> Self {
        match value {
            CliDevice::Cpu => Self::Cpu,
            CliDevice::Gpu => Self::Gpu,
            CliDevice::Auto => Self::Auto,
            CliDevice::Metal => Self::Metal,
            CliDevice::Cuda => Self::Cuda,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
enum OutputFormat {
    #[default]
    Text,
    Json,
}

#[derive(Parser)]
#[command(
    name = "rustlvs",
    version,
    about = "Full-device layout vs. schematic and electrical rule verification",
    after_help = AFTER_HELP
)]
struct Application {
    /// Compute accelerator (`auto`, `cpu`, `gpu`, `metal`, `cuda`; default: `auto`, reads `$RUSTEDA_DEVICE`).
    #[arg(long, value_enum, global = true)]
    device: Option<CliDevice>,

    /// Output format (`text` or `json`).
    #[arg(long, value_enum, default_value_t = OutputFormat::Text, global = true)]
    format: OutputFormat,

    /// Emit structured JSON output (alias for `--format json`).
    #[arg(long, global = true)]
    json: bool,

    /// Worker thread budget (`0` = all logical CPUs, default: 0).
    #[arg(long, global = true, default_value_t = 0, value_parser = clap::value_parser!(u32).range(0..=256))]
    threads: u32,

    /// Suppress non-essential status output.
    #[arg(short, long, global = true)]
    quiet: bool,

    /// Print verbose diagnostics (including accelerator selection) to stderr.
    #[arg(short, long, global = true)]
    verbose: bool,

    #[command(subcommand)]
    command: Operation,
}

#[derive(Subcommand)]
enum Operation {
    /// Compare extracted layout with a SPICE, CDL, or powered Verilog schematic.
    Compare(CompareArgs),
    /// Check electrical rules on a netlist.
    Erc(ErcArgs),
}

#[derive(Args)]
struct Common {
    /// Target PDK (`ihp-sg13g2`, `sky130A`, `gf180mcuD`; accepts aliases such as `ihp`, `sky130`, `gf180`).
    #[arg(long, default_value = "ihp-sg13g2")]
    pdk: Pdk,
    #[arg(long)]
    setup: Option<PathBuf>,
    /// JSON overrides for verification resource limits.
    #[arg(long)]
    limits: Option<PathBuf>,
    #[arg(long)]
    top: Option<String>,
    /// Include observed elapsed time in JSON.
    #[arg(long)]
    timing: bool,
    #[arg(long, value_name = "FILE")]
    cell_cdl: Vec<PathBuf>,
}

#[derive(Args)]
struct CompareArgs {
    #[command(flatten)]
    common: Common,
    #[arg(long)]
    layout: PathBuf,
    #[arg(long)]
    schematic: PathBuf,
    #[arg(long)]
    layout_top: Option<String>,
    #[arg(long)]
    schematic_top: Option<String>,
    #[arg(long)]
    flat: bool,
    #[arg(long)]
    erc: bool,
    #[arg(long)]
    erc_schematic: bool,
    #[arg(long)]
    out_overlay: Option<PathBuf>,
}

#[derive(Args)]
struct ErcArgs {
    #[command(flatten)]
    common: Common,
    #[arg(long)]
    netlist: PathBuf,
}

impl Operation {
    fn common(&self) -> &Common {
        match self {
            Self::Compare(args) => &args.common,
            Self::Erc(args) => &args.common,
        }
    }
}

struct GlobalOpts {
    device: DeviceChoice,
    json: bool,
    threads: usize,
    quiet: bool,
    verbose: bool,
}

fn resolve_threads(raw: u32) -> usize {
    if raw == 0 {
        std::thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(1)
            .clamp(1, 256)
    } else {
        raw as usize
    }
}

#[derive(Serialize)]
struct Report {
    schema: &'static str,
    ok: bool,
    verdict: Verdict,
    subcircuits_matched: usize,
    devices_layout: usize,
    devices_schematic: usize,
    nets_layout: usize,
    nets_schematic: usize,
    mismatches: Vec<Mismatch>,
    erc_issues: Vec<ReportIssue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    device: Option<&'static str>,
    wall_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<Error>,
}

#[derive(Serialize)]
struct ReportIssue {
    side: &'static str,
    #[serde(flatten)]
    issue: Issue,
}

impl Report {
    fn new() -> Self {
        Self {
            schema: "rusteda.v1",
            ok: false,
            verdict: Verdict::Unverified,
            subcircuits_matched: 0,
            devices_layout: 0,
            devices_schematic: 0,
            nets_layout: 0,
            nets_schematic: 0,
            mismatches: Vec::new(),
            erc_issues: Vec::new(),
            device: None,
            wall_ms: None,
            error: None,
        }
    }

    fn set_issues(&mut self, side: &'static str, issues: Vec<Issue>) {
        if self.verdict == Verdict::Pass
            && issues.iter().any(|issue| issue.severity == Severity::Error)
        {
            self.verdict = Verdict::Fail;
        }
        self.erc_issues
            .extend(issues.into_iter().map(|issue| ReportIssue { side, issue }));
    }
}

fn main() -> ExitCode {
    let app = Application::parse();
    let opts = GlobalOpts {
        device: DeviceChoice::resolve_cli(app.device.map(DeviceChoice::from)),
        json: app.json || app.format == OutputFormat::Json,
        threads: resolve_threads(app.threads),
        quiet: app.quiet,
        verbose: app.verbose && !app.quiet,
    };
    let common = app.command.common();
    let started = Instant::now();
    let mut report = Report::new();
    match run(&app.command, &opts, &mut report) {
        Ok(decision) => {
            if let Some(decision) = decision {
                report.device = Some(decision.selected.name());
                if opts.verbose {
                    eprintln!("[rustlvs] {}", decision.summary_line());
                }
            }
        }
        Err(error) => {
            report.verdict = Verdict::Unverified;
            report.error = Some(error);
        }
    }
    report.ok = report.verdict == Verdict::Pass;
    if common.timing || !opts.json {
        report.wall_ms = Some(started.elapsed().as_secs_f64() * 1000.0);
    }
    let mut stdout = io::stdout().lock();
    let output = if opts.json {
        serde_json::to_writer(&mut stdout, &report)
            .map_err(io::Error::other)
            .and_then(|()| writeln!(stdout))
    } else if opts.quiet {
        if let Some(error) = &report.error {
            writeln!(io::stderr().lock(), "{error}")
        } else {
            Ok(())
        }
    } else {
        write_human(&mut stdout, &report)
    };
    if let Err(error) = output {
        eprintln!("report_io: {error}");
        return ExitCode::from(2);
    }
    ExitCode::from(match report.verdict {
        Verdict::Pass => 0,
        Verdict::Fail => 1,
        Verdict::Unverified => 2,
    })
}

fn run(
    operation: &Operation,
    opts: &GlobalOpts,
    report: &mut Report,
) -> Result<Option<DeviceDecision>> {
    let common = operation.common();
    let limits = match &common.limits {
        Some(path) => {
            let text = read_bounded(path, ResourceLimits::default().max_bytes)?;
            serde_json::from_str(&text).map_err(|error| {
                Error::new("invalid_limits", error.to_string()).at(path.display())
            })?
        }
        None => ResourceLimits::default(),
    };
    let setup = match &common.setup {
        Some(path) => Setup::from_file(path, &limits)?,
        None => common.pdk.setup()?,
    };
    match operation {
        Operation::Compare(args) => run_compare(args, opts, &setup, &limits, report),
        Operation::Erc(args) => {
            let decision = select_device(opts.device, &WorkloadProfile::serial_or_io(opts.threads))
                .map_err(|err| Error::new("compute_device", err.to_string()))?;
            let circuit = schematic(&args.netlist, &args.common.cell_cdl, &setup, &limits)?;
            let result = rustlvs_erc::check(&circuit, args.common.top.as_deref(), &setup, &limits)?;
            report.devices_layout = result.devices;
            report.nets_layout = result.nets;
            report.verdict = Verdict::Pass;
            report.set_issues("layout", result.issues);
            Ok(Some(decision))
        }
    }
}

fn run_compare(
    args: &CompareArgs,
    opts: &GlobalOpts,
    setup: &Setup,
    limits: &ResourceLimits,
    report: &mut Report,
) -> Result<Option<DeviceDecision>> {
    if let Some(path) = &args.out_overlay {
        guard_output(path, args)?;
    }
    let layout_top = args.layout_top.as_deref().or(args.common.top.as_deref());
    let schematic_top = args.schematic_top.as_deref().or(args.common.top.as_deref());
    let extraction = Extraction {
        pdk: args.common.pdk,
        setup,
        limits,
        top: layout_top,
        threads: opts.threads,
    };
    let left = || layout::load(&args.layout, &extraction);
    let right = || schematic(&args.schematic, &args.common.cell_cdl, setup, limits);
    let (layout, schematic) = if opts.threads == 1 {
        (left()?, right()?)
    } else {
        std::thread::scope(|scope| {
            let reader = std::thread::Builder::new()
                .name("rustlvs-layout".into())
                .spawn_scoped(scope, left)
                .map_err(|error| Error::new("worker_start", error.to_string()))?;
            let schematic = right();
            let layout = reader
                .join()
                .map_err(|_| Error::new("worker_error", "layout reader terminated unexpectedly"))?;
            Ok((layout?, schematic?))
        })?
    };
    let options = Options {
        layout_top: if layout.requires_flat_comparison {
            None
        } else {
            layout_top
        },
        schematic_top,
        setup,
        limits,
        flat: args.flat || layout.requires_flat_comparison,
        threads: opts.threads,
        device: opts.device,
    };
    let outcome = compare(&layout.circuit, &schematic, &options);
    report.verdict = outcome.verdict;
    report.subcircuits_matched = outcome.subcircuits_matched;
    report.devices_layout = outcome.layout.devices;
    report.devices_schematic = outcome.schematic.devices;
    report.nets_layout = outcome.layout.nets;
    report.nets_schematic = outcome.schematic.nets;
    report.mismatches = outcome.mismatches;
    report.error = outcome.error;

    if report.verdict != Verdict::Unverified && (args.erc || args.erc_schematic) {
        let lt = layout.circuit.select_top(options.layout_top)?;
        let st = schematic.select_top(options.schematic_top)?;
        if args.erc {
            let check = rustlvs_erc::check(&layout.circuit, Some(lt), setup, limits)?;
            let ports = rustlvs_erc::unmatched_ports(
                &layout.circuit.cells[lt],
                &schematic.cells[st],
                limits,
            )?;
            report.set_issues("layout", check.issues);
            report.set_issues("layout", ports);
        }
        if args.erc_schematic {
            let check = rustlvs_erc::check(&schematic, Some(st), setup, limits)?;
            let ports = rustlvs_erc::unmatched_ports(
                &schematic.cells[st],
                &layout.circuit.cells[lt],
                limits,
            )?;
            report.set_issues("schematic", check.issues);
            report.set_issues("schematic", ports);
        }
    }
    if let Some(path) = &args.out_overlay {
        write_overlay(
            path,
            report,
            layout
                .circuit
                .dbu_per_micron
                .unwrap_or(setup.dbu_per_micron),
        )?;
    }
    Ok(outcome.device_decision)
}

fn schematic(
    path: &Path,
    libraries: &[PathBuf],
    setup: &Setup,
    limits: &ResourceLimits,
) -> Result<Circuit> {
    match path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("v") => read_verilog(path, libraries, setup, limits),
        Some("spice" | "spi" | "cdl" | "cir" | "sp") => read_spice(path, libraries, setup, limits),
        _ => Err(Error::new(
            "unsupported_netlist",
            format!("unsupported schematic format {}", path.display()),
        )),
    }
}

#[derive(Ord, PartialOrd, PartialEq, Eq, Serialize)]
struct Marker {
    bbox_dbu: [i64; 4],
    severity: &'static str,
    category: String,
    label: String,
}

#[derive(Serialize)]
struct Overlay {
    schema: &'static str,
    kind: &'static str,
    title: &'static str,
    dbu_per_micron: f64,
    markers: BTreeSet<Marker>,
}

fn write_overlay(path: &Path, report: &Report, scale: f64) -> Result<()> {
    let mut overlay = Overlay {
        schema: "rustlayout.overlay.v1",
        kind: "lvs",
        title: "LVS and ERC",
        dbu_per_micron: scale,
        markers: BTreeSet::new(),
    };
    let mut marker = |location: Location, severity, category, label: &str| -> Result<()> {
        let Location { x_dbu: x, y_dbu: y } = location;
        overlay.markers.insert(Marker {
            bbox_dbu: [x, y, x, y],
            severity,
            category,
            label: label.to_owned(),
        });
        if overlay.markers.len() > 100_000 {
            return Err(Error::limit("overlay_markers"));
        }
        Ok(())
    };
    for diff in &report.mismatches {
        let category = format!("{:?}", diff.kind);
        if let Some(location) = diff.location {
            marker(location, "error", category.clone(), &diff.message)?;
        }
        for source in &diff.layout_origins {
            if let Some(location) = source.location {
                marker(location, "error", category.clone(), &diff.message)?;
            }
        }
    }
    for result in report
        .erc_issues
        .iter()
        .filter(|result| result.side == "layout")
    {
        let issue = &result.issue;
        if let Some(location) = issue.location {
            let severity = if issue.severity == Severity::Error {
                "error"
            } else {
                "warning"
            };
            marker(
                location,
                severity,
                format!("{:?}", issue.kind),
                &issue.message,
            )?;
        }
    }
    let parent = path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let io_error =
        |error: io::Error| Error::new("overlay_io", error.to_string()).at(path.display());
    let mut output = tempfile::NamedTempFile::new_in(parent).map_err(io_error)?;
    serde_json::to_writer(output.as_file_mut(), &overlay)
        .map_err(|error| Error::new("overlay_io", error.to_string()).at(path.display()))?;
    writeln!(output.as_file_mut()).map_err(io_error)?;
    output
        .persist(path)
        .map_err(|error| io_error(error.error))?;
    Ok(())
}

fn guard_output(path: &Path, args: &CompareArgs) -> Result<()> {
    let Some(output) = path.canonicalize().ok() else {
        return Ok(());
    };
    let source = [&args.layout, &args.schematic]
        .into_iter()
        .chain(&args.common.cell_cdl)
        .chain(args.common.setup.as_ref())
        .chain(args.common.limits.as_ref());
    if source
        .filter_map(|path| path.canonicalize().ok())
        .any(|path| path == output)
    {
        return Err(
            Error::new("overlay_io", "overlay path would overwrite an input").at(path.display()),
        );
    }
    Ok(())
}

fn write_human(out: &mut impl Write, report: &Report) -> io::Result<()> {
    writeln!(
        out,
        "{:?} — {} matched subcircuits, {} layout devices / {} schematic devices ({:.2} ms)",
        report.verdict,
        report.subcircuits_matched,
        report.devices_layout,
        report.devices_schematic,
        report.wall_ms.unwrap_or_default()
    )?;
    if let Some(error) = &report.error {
        writeln!(out, "{error}")?;
    }
    for mismatch in &report.mismatches {
        writeln!(
            out,
            "{:?} [{}] {}",
            mismatch.kind, mismatch.layout_cell, mismatch.message
        )?;
    }
    for issue in &report.erc_issues {
        writeln!(
            out,
            "{:?} [{}] {}",
            issue.issue.kind, issue.side, issue.issue.message
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn binary_name_in_version_is_rustlvs() {
        let cmd = Application::command();
        assert_eq!(cmd.get_name(), "rustlvs");
        assert!(cmd.render_version().starts_with("rustlvs "));
    }

    #[test]
    fn parses_pdk_aliases_and_global_flags_for_compare_and_erc() {
        for (raw, expected) in [
            ("ihp", Pdk::IhpSg13g2),
            ("IHP-SG13G2", Pdk::IhpSg13g2),
            ("sky130", Pdk::Sky130A),
            ("sky130a", Pdk::Sky130A),
            ("sky130A", Pdk::Sky130A),
            ("gf180", Pdk::Gf180mcuD),
            ("gf180mcu", Pdk::Gf180mcuD),
            ("gf180mcuD", Pdk::Gf180mcuD),
            ("gf180mcu-d", Pdk::Gf180mcuD),
        ] {
            let parsed: Pdk = raw.parse().unwrap_or_else(|e| panic!("{raw}: {e}"));
            assert_eq!(parsed, expected);
        }

        let cmp = Application::try_parse_from([
            "rustlvs",
            "compare",
            "--layout",
            "a.gds",
            "--schematic",
            "a.spice",
            "--pdk",
            "gf180mcu-d",
            "--device",
            "auto",
            "--format",
            "json",
            "--threads",
            "0",
            "-v",
        ])
        .expect("compare flags should parse");
        assert_eq!(cmp.device, Some(CliDevice::Auto));
        assert_eq!(cmp.format, OutputFormat::Json);
        assert_eq!(cmp.threads, 0);
        assert!(resolve_threads(cmp.threads) >= 1);
        assert!(cmp.verbose);

        let erc = Application::try_parse_from([
            "rustlvs",
            "erc",
            "--netlist",
            "a.spice",
            "--pdk",
            "sky130",
            "--threads",
            "0",
            "--device",
            "cpu",
            "--json",
            "-q",
        ])
        .expect("erc global flags should parse");
        assert_eq!(erc.threads, 0);
        assert!(erc.json);
        assert!(erc.quiet);
    }
}
