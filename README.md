<p align="center">
  <img src="docs/assets/rustlvs-wordmark.svg" alt="RustLVS — Device-level LVS &amp; ERC" width="360">
</p>

<p align="center">
  <strong>Clean-room, pure-Rust hierarchical Layout-Versus-Schematic (LVS) and Electrical Rule Checking (ERC) verifier for GDSII, SPICE/CDL, and powered Verilog.</strong><br>
  8.6–10.7× faster same-GDS IHP LVS than official KLayout full LVS · 100% CPU (0% GPU) hier. + Metal GPU flat 1-WL · 30/30 Netgen parity · 60/60 SPICE mutants<br><br>
  <a href="https://lab-emi.github.io/RustEDA/modules/rustlvs/">Documentation</a> ·
  <a href="https://github.com/lab-emi/RustEDA">RustEDA Suite</a> ·
  <a href="docs/benchmarks.md">Benchmarks</a> ·
  <a href="docs/architecture.md">Architecture</a> ·
  <a href="docs/cli.md">CLI Reference</a> ·
  <a href="LICENSE">Apache-2.0</a>
</p>

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/assets/rustlvs-banner.svg">
  <img src="docs/assets/rustlvs-banner.gif" alt="RustLVS pipeline: extracted layouts and powered Verilog schematics undergo parallel finger reduction, hierarchical graph isomorphism, property comparison, and electrical rule checks to emit deterministic JSON reports and RustLayout overlays" width="1200">
</picture>

## Why RustLVS?

Traditional open-source LVS pipelines rely on **Netgen** and **Magic** or **KLayout LVS**, wrapping fragile Tcl/Ruby setup scripts that take tens to hundreds of seconds on SRAMs and SoCs and return opaque text logs. **RustLVS** is a clean-room, **100% pure-Rust** replacement and fast native companion for Netgen and KLayout LVS across **IHP SG13G2**, **SKY130A**, and **GF180MCU D**:

- **8.6×–10.7× Faster Same-GDS Full-Chip IHP GDSII LVS on 88k–190k-Device Chips (`100% CPU / 0% GPU`)**: Powered by spanning-rect partitioned `RectIndex` and parallel Y-strip polygon unions in `rustrcx-gds`, SKY130A parallel MOSFET finger merging (`sky130A-lvs-setup.json`), and index-matched bus pairing in both MSB-first and LSB-first directions, `RustLVS` verifies complete routed GDSII chips directly against powered Verilog in **`2.55 s`** (`ihp_sha256_core`, `87,760` devices), **`5.11 s`** (`ihp_picorv32_top`, `152,770` devices), **`6.38 s`** (`ihp_aes_core`, `190,032` devices), and **`2.51 s`** (`sky130_sha256_core`, `89,043` devices — matching live Magic+Netgen `Circuits match uniquely.`) vs **`27.3–55.0 s`** for official KLayout 0.30.13 full LVS (`sg13g2.lvs`, `net_only=false`) on the exact same Apple M6 GDS (`22.2–49.7 s` on OSS GDS = **`6.8×–8.7×`**; **`1.79×`** faster than Netgen compare alone on the same SKY130A GDS `4.49 s`). All hierarchical full-chip E2E LVS runs execute **100% on CPU (`0% GPU`)**.
- **Faster Than Netgen on 12,672-Device SRAM**: Verifies a full `64×32` 12,672-MOSFET SRAM macro faster than Netgen 1.5.330 (`netgen_oracle::large_hierarchical_sram_beats_netgen` PASS on 2026-12-22), with deterministic parallel reading and cell reduction.
- **30/30 Netgen Agreement & 60/60 Hostile SPICE Mutants Caught**: Matches **Netgen 1.5.330** across `30/30` CDL and powered-Verilog comparisons (`15` distinct verdicts checked in two directions across IHP SG13G2, SKY130A, and GF180MCU D), and catches **60 / 60** planted SPICE shorts, opens, pin swaps, device-size errors, and missing-transistor mutants with exact mismatch witnesses and integer-DBU layout coordinates.
- **Direct GDSII LVS via In-Process `RustRCX` & Metal 1-WL Refinement**: Accepts `--layout chip.gds` directly using in-process `rustrcx-gds` device extraction (honoring `--threads`, default `0` = all logical CPUs) — eliminating Magic extraction scripts for native `rusteda flow run --verify native` signoff. On large flat graphs (`V ≥ 4,096`), `--device auto` (default, honoring `$RUSTEDA_DEVICE` with guaranteed CPU fallback) accelerates 1-WL color refinement on Apple Metal GPU (**>2×** WL1 stage; **1.41×** vs 1T / **1.09×** vs 12T end-to-end on 36k MOSFET / 108.6k vertices at `622.4 ms`) before exact `BTreeMap` isomorphism closure.
- **Built-In Electrical Rule Checking (ERC), Mixed-Signal Macro Binding, Unified CLI & Visual Overlays**: Checks floating gates, missing/wrong well ties, supply shorts, and interface mismatches (`--erc` / `--erc-schematic`), binds SPICE-sanitized vector bus ports (`role_<digits>`) across mixed-signal `--cell-cdl` analog macros (verified on full-chip IHP `sar_adc_top`: `1,681` devices, `812/812` nets, `0` mismatches), and exposes unified global `--device <auto|cpu|gpu|metal|cuda>`, `--threads 0`, `--format <text|json>`, case-insensitive PDK aliases (`ihp`/`sg13g2`, `sky130`, `gf180`), and `rustlayout.overlay.v1` violation coordinates for `RustLayout` and `RustSchem`.

---

## Verified Benchmarks & Oracle Parity

All measurements come from live same-host Apple M6 (12 cores, 32 GiB UMA, macOS 27.3 arm64, 2026-12-22) black-box cross-checks against **KLayout 0.30.13** official full LVS (`sg13g2.lvs`, `net_only=false`), **Netgen 1.5.330**, and **Magic 8.3.703** (receipt in [RustEDA Benchmarks](https://lab-emi.github.io/RustEDA/benchmarks/multi-design/)). Hierarchical E2E LVS runs **100% CPU (`0% GPU`)**; large flat graphs (`V ≥ 4,096`) engage Apple M6 Metal GPU 1-WL color refinement:

| Benchmark / Verification Gate | Compute / GPU | RustLVS | External Oracle (`KLayout 0.30.13` / `Netgen 1.5.330`) | Result / Delta |
| --- | --- | ---: | ---: | --- |
| **Full-chip `ihp_sha256_core` GDS LVS** (`87.8k` devs) | **CPU (0% GPU)** | **2.55 s** (`0` mism.) | Official KL full LVS: `27.3 s` same GDS (`22.2 s` OSS GDS) | **10.7× same GDS** (`8.7×` vs OSS), exact match |
| **Full-chip `ihp_picorv32_top` GDS LVS** (`152.8k` devs) | **CPU (0% GPU)** | **5.11 s** (`0` mism.) | Official KL full LVS: `46.1 s` same GDS (`34.7 s` OSS GDS) | **9.0× same GDS** (`6.8×` vs OSS), exact match |
| **Full-chip `ihp_aes_core` GDS LVS** (`190.0k` devs) | **CPU (0% GPU)** | **6.38 s** (`0` mism.) | Official KL full LVS: `55.0 s` same GDS (`49.7 s` OSS GDS) | **8.6× same GDS** (`7.8×` vs OSS), exact match |
| **Full-chip `sky130_sha256_core` GDS LVS** (`89.0k` devs) | **CPU (0% GPU)** | **2.51 s** (`0` mism.) | Netgen compare alone: `4.49 s` same GDS (Magic ext in DRC step) | **1.79× vs Netgen alone**, `Circuits match uniquely.` |
| **3-PDK LVS parity suite** (CDL + powered Verilog) | **CPU (0% GPU)** | **30 / 30** | Netgen 1.5.330 (`15` distinct verdicts × 2 directions) | **100% agreement** |
| **Hostile SPICE mutant suite** (shorts, opens, swaps, W/L) | **CPU (0% GPU)** | **60 / 60 caught** | Exact witnesses + DBU XY | **0 false passes** |
| **12,672-FET `64×32` SRAM LVS** | **CPU (0% GPU)** | **Beats Netgen** | Netgen 1.5.330 (`large_hierarchical_sram_beats_netgen`) | **PASS (2026-12-22)** |
| **Direct GDS LVS** (IHP inverter pass/fail) | **CPU (0% GPU)** | **2 / 2** | KLayout 0.30.13 | **100% agreement** |
| **Phase 10 3-PDK live campaign** (`15` SV-2017 chips) | **CPU (0% GPU)** | Native GDS LVS | KLayout (`6/6`) & Magic+Netgen (`9/9`) | **0 false negatives** |
| **36k-MOSFET flat LVS (`108.6k` vertices, M6)** | **Apple M6 Metal GPU** | **622.4 ms** (Metal WL1) | `878.6 ms` (1T) / `676.3 ms` (12T) | **1.41× vs 1T · 1.09× vs 12T** (**>2×** WL1) |
| **Thread determinism** (`1T / 2T / 4T`) | **CPU / Metal GPU** | Identical JSON & overlay | Exact SHA-256 hashes | **Bit-exact** |

---

## Architecture & Crate Graph

| Crate | Responsibility |
| --- | --- |
| [`rustlvs-netlist`](crates/rustlvs-netlist) | Bipartite net-device IR, bounded SPICE/CDL & powered-Verilog readers, elaboration, and `rustlvs.setup.v1` PDK rule presets ([`fixtures/pdk`](fixtures/pdk)). |
| [`rustlvs-reduce`](crates/rustlvs-reduce) | Parallel MOSFET finger combining, series/parallel numeric R/C reduction, short-class merging (`res_metal*`), and full device-origin/coordinate tracking. |
| [`rustlvs-match`](crates/rustlvs-match) | Bottom-up hierarchical subcircuit proofs, Weisfeiler-Lehman / connected-frontier graph refinement, exact topology & property matching (`W`, `L`, `R`, `C`, multiplicity, optional `AS`/`AD`/`PS`/`PD`), and mismatch diagnostics. |
| [`rustlvs-erc`](crates/rustlvs-erc) | Electrical Rule Checking (gate, well, supply, floating-node, and interface checks) on elaborated connectivity. |
| [`rustlvs-cli`](crates/rustlvs-cli) | `rustlvs` binary (`compare`, `erc`), in-process `rustrcx-gds` GDS adapter, `rusteda.v1` JSON reports, and `rustlayout.overlay.v1` marker export. |

See [Architecture](docs/architecture.md), [CLI Reference](docs/cli.md), and [Benchmarks](docs/benchmarks.md).

---

## Quick Start

```sh
# Build release CLI (Rust 1.100+, edition 2024)
cargo build --release -p rustlvs-cli

# Compare extracted CDL against powered structural Verilog + cell CDL + ERC (--device auto & --threads 0 default)
rustlvs compare --layout extracted.cdl --schematic powered.v \
  --top chip --cell-cdl cells.cdl --pdk ihp-sg13g2 \
  --erc --format json --out-overlay lvs-overlay.json

# Flat LVS with automatic Metal GPU 1-WL color refinement on large circuits
rustlvs compare --layout chip.spice --schematic ref.spice \
  --pdk sky130 --flat --device auto --format json --verbose

# Direct GDSII-to-SPICE device LVS (uses in-process RustRCX extraction)
rustlvs compare --layout chip.gds --schematic design.spice \
  --layout-top placed_chip --schematic-top design --pdk ihp-sg13g2 --format json

# Standalone Electrical Rule Check (ERC)
rustlvs erc --netlist extracted.cdl --top chip --pdk ihp --format json
```

Exit codes: `0` (LVS/ERC match), `1` (mismatch or ERC finding), `2` (input failure, resource-limit exhaustion, or unverified result). JSON defaults to `"wall_ms": null` for byte-exact determinism; pass `--timing` to record wall time.

---

## Verification

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release -p rustlvs-cli
cargo test --workspace --release -- --nocapture
```

## Honest Scope & Known Limits

- **GDS extraction boundary**: Direct `--layout chip.gds` LVS depends on `RustRCX`'s label/device extraction. Parallel MOSFET finger reduction on SKY130A (`sky130A-lvs-setup.json`) is now resolved and passes full-chip `sky130_sha256_core` (`89,051` devices, corroborated by Magic+Netgen `Circuits match uniquely.`), alongside all three IHP SG13G2 multi-design chips (`87.8k–190.0k` devices). CTS-suffixed clock labels (`clk` vs `clk__NNN`) on external-CTS layouts are still reported strictly unless harmonized at export.
- **Foundry tapeout signoff**: Embedded PDK presets cover IHP SG13G2, SKY130A, and GF180MCU D (including 5V/6V aliases and `res_metal*` short classes); full foundry signoff uses `--verify referee` in `rusteda flow`.

## License

Apache-2.0 — see [LICENSE](LICENSE). External reference tools (`Netgen`, `KLayout`, `Magic`) and PDK libraries retain their own licenses and are invoked strictly as black-box verification oracles.
