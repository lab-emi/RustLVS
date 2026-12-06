use rustlvs_netlist::{
    Circuit, Error, Pdk, ResourceLimits, Result, Setup, parse_spice, read_bounded, read_spice,
};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

pub(crate) struct Extraction<'a> {
    pub pdk: Pdk,
    pub setup: &'a Setup,
    pub limits: &'a ResourceLimits,
    pub top: Option<&'a str>,
    pub threads: usize,
}

pub(crate) struct LoadedLayout {
    pub circuit: Circuit,
    pub requires_flat_comparison: bool,
}

pub(crate) trait LayoutSource {
    fn load(&self, options: &Extraction<'_>) -> Result<LoadedLayout>;
}

pub(crate) fn load(path: &Path, options: &Extraction<'_>) -> Result<LoadedLayout> {
    if path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("gds"))
    {
        GdsLayout(path).load(options)
    } else {
        SpiceLayout(path).load(options)
    }
}

struct SpiceLayout<'a>(&'a Path);

impl LayoutSource for SpiceLayout<'_> {
    fn load(&self, options: &Extraction<'_>) -> Result<LoadedLayout> {
        Ok(LoadedLayout {
            circuit: read_spice(self.0, &[], options.setup, options.limits)?,
            requires_flat_comparison: false,
        })
    }
}

struct GdsLayout<'a>(&'a Path);

impl LayoutSource for GdsLayout<'_> {
    fn load(&self, options: &Extraction<'_>) -> Result<LoadedLayout> {
        let scale = gds_units(self.0, options.limits)?;
        if std::env::var_os("RUSTLVS_RUSTRCX").is_none() {
            return self.load_in_process(options, scale);
        }
        self.load_via_subprocess(options, scale)
    }
}

impl GdsLayout<'_> {
    fn load_in_process(&self, options: &Extraction<'_>, scale: f64) -> Result<LoadedLayout> {
        let pdk = match options.pdk {
            Pdk::IhpSg13g2 => rustrcx_profile::PdkKind::IhpSg13g2,
            Pdk::Sky130A => rustrcx_profile::PdkKind::Sky130A,
            Pdk::Gf180mcuD => rustrcx_profile::PdkKind::Gf180McuD,
        };
        let stack = rustrcx_profile::builtin_stack(pdk, rustrcx_profile::Corner::Nom);
        let mut config = rustrcx_gds::HierarchicalConfig::default();
        config.extraction.cell = options.top.map(str::to_owned);
        config.extraction.port_labels = rustrcx_gds::PortLabelMode::Top;
        config.limits.max_input_bytes = options.limits.max_bytes.min(256 << 20);
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(options.threads.max(1))
            .thread_name(|worker| format!("rustlvs-extract-{worker}"))
            .build()
            .map_err(|err| Error::new("worker_start", err.to_string()))?;
        let extracted = pool
            .install(|| rustrcx_gds::extract_gds_file_hierarchical(self.0, &stack, &config))
            .map_err(|err| Error::new("layout_extraction", format!("rustrcx-gds: {err}")))?;
        let mut spice = Vec::new();
        extracted.write_spice(&mut spice).map_err(extraction_io)?;
        if spice.len() > options.limits.max_bytes {
            return Err(Error::limit("max_bytes"));
        }
        let body = String::from_utf8(spice).map_err(|err| {
            Error::new(
                "layout_extraction",
                format!("non-utf8 extracted SPICE: {err}"),
            )
        })?;
        let mut circuit = parse_spice(&body, options.setup, options.limits)?;
        circuit.dbu_per_micron = Some(scale);
        Ok(LoadedLayout {
            circuit,
            requires_flat_comparison: true,
        })
    }

    fn load_via_subprocess(&self, options: &Extraction<'_>, scale: f64) -> Result<LoadedLayout> {
        let binary = extractor();
        let scratch = tempfile::tempdir().map_err(extraction_io)?;
        let output = scratch.path().join("layout.spice");
        let log = scratch.path().join("extract.log");
        let help = scratch.path().join("help.txt");
        let started = Instant::now();
        let timeout = Duration::from_millis(options.limits.max_extraction_ms);
        let mut probe = Command::new(&binary);
        probe
            .args(["extract-gds", "--help"])
            .stdout(File::create(&help).map_err(extraction_io)?)
            .stderr(Stdio::null());
        let status = wait(
            probe.spawn().map_err(extraction_io)?,
            started,
            timeout,
            &help,
            options.limits,
        )?;
        if !status.success() {
            return Err(Error::new(
                "layout_extraction",
                "rustrcx extract-gds --help failed",
            ));
        }
        let help = read_bounded(&help, options.limits.max_bytes)?;
        let devices = help.contains("`devices`");
        let mut command = Command::new(binary);
        command
            .arg("extract-gds")
            .arg(self.0)
            .args([
                "--pdk",
                options.pdk.name(),
                "--port-labels",
                "top",
                "--mode",
            ])
            .arg(if devices { "devices" } else { "c" })
            .arg("--out-spice")
            .arg(&output)
            .arg("--threads")
            .arg(options.threads.to_string())
            .stdout(Stdio::null())
            .stderr(File::create(&log).map_err(extraction_io)?);
        if devices && help.contains("--hierarchical") {
            command.arg("--hierarchical");
        }
        if let Some(top) = options.top {
            command.arg("--cell").arg(top);
        }
        let status = wait(
            command.spawn().map_err(extraction_io)?,
            started,
            timeout,
            &output,
            options.limits,
        )?;
        if !status.success() {
            let message =
                read_bounded(&log, options.limits.max_bytes.min(64 * 1024)).unwrap_or_default();
            return Err(Error::new(
                "layout_extraction",
                format!("rustrcx exited {status}: {}", message.trim()),
            ));
        }
        let text = read_bounded(&output, options.limits.max_bytes)?;
        let body = if devices { text } else { without_pex(&text)? };
        let mut circuit = parse_spice(&body, options.setup, options.limits)?;
        circuit.dbu_per_micron = Some(scale);
        Ok(LoadedLayout {
            circuit,
            requires_flat_comparison: true,
        })
    }
}

fn extraction_io(error: std::io::Error) -> Error {
    Error::new("layout_extraction", error.to_string())
}

fn extractor() -> PathBuf {
    if let Some(binary) = std::env::var_os("RUSTLVS_RUSTRCX") {
        return binary.into();
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(sibling) = exe
            .ancestors()
            .nth(3)
            .map(|path| path.join("RustRCX/release/rustrcx"))
        && sibling.is_file()
    {
        return sibling;
    }
    PathBuf::from("rustrcx")
}

fn wait(
    mut child: Child,
    started: Instant,
    timeout: Duration,
    artifact: &Path,
    limits: &ResourceLimits,
) -> Result<ExitStatus> {
    loop {
        if let Some(status) = child.try_wait().map_err(extraction_io)? {
            return Ok(status);
        }
        let budget = if started.elapsed() >= timeout {
            Some("max_extraction_ms")
        } else if artifact
            .metadata()
            .is_ok_and(|info| info.len() > limits.max_bytes as u64)
        {
            Some("max_bytes")
        } else {
            None
        };
        if let Some(budget) = budget {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::limit(budget));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn without_pex(text: &str) -> Result<String> {
    if !text.starts_with("* RustRCX Parasitic Extraction SPICE Netlist\n") {
        return Err(Error::new(
            "layout_extraction",
            "the legacy rustrcx output has no recognized device/parasitic sections",
        ));
    }
    let mut intrinsic = String::new();
    let mut parasitics = false;
    for line in text.lines() {
        if matches!(line, "* Parasitic Resistors" | "* Parasitic Capacitors") {
            parasitics = true;
        } else {
            if line.starts_with(".ends") {
                parasitics = false;
            }
            if !parasitics {
                intrinsic.push_str(line);
                intrinsic.push('\n');
            }
        }
    }
    Ok(intrinsic)
}

fn gds_units(path: &Path, limits: &ResourceLimits) -> Result<f64> {
    let mut file = File::open(path)
        .map_err(|error| Error::new("input_io", error.to_string()).at(path.display()))?;
    if file.metadata().map_err(extraction_io)?.len() > limits.max_bytes as u64 {
        return Err(Error::limit("max_bytes").at(path.display()));
    }
    let invalid =
        || Error::new("invalid_gds", "missing or invalid GDSII UNITS record").at(path.display());
    let mut scanned = 0;
    while scanned < limits.max_bytes.min(1024 * 1024) {
        let mut header = [0; 4];
        file.read_exact(&mut header).map_err(|_| invalid())?;
        let length = usize::from(u16::from_be_bytes([header[0], header[1]]));
        if length < 4 || !length.is_multiple_of(2) {
            return Err(invalid());
        }
        if header[2..] == [3, 5] && length == 20 {
            let mut units = [0; 16];
            file.read_exact(&mut units).map_err(|_| invalid())?;
            let exponent = i32::from(units[8] & 0x7f) - 64 - 14;
            let mantissa = units[9..]
                .iter()
                .fold(0u64, |sum, &byte| (sum << 8) | u64::from(byte));
            let meters = mantissa as f64 * 16.0_f64.powi(exponent);
            let scale = 1e-6 / meters;
            return if units[8] & 0x80 == 0 && scale.is_finite() && scale > 0.0 {
                Ok(scale)
            } else {
                Err(invalid())
            };
        }
        if header[2] == 5 {
            break;
        }
        file.seek(SeekFrom::Current((length - 4) as i64))
            .map_err(|_| invalid())?;
        scanned += length;
    }
    Err(invalid())
}
