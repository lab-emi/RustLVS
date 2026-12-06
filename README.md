<p align="center">
  <img src="docs/assets/rustlvs-wordmark.svg" alt="RustLVS — Device-level LVS &amp; ERC" width="360">
</p>

<p align="center">
  <strong>Clean-room, pure-Rust hierarchical Layout-Versus-Schematic (LVS) and Electrical Rule Checking (ERC) verifier for GDSII, SPICE/CDL, and powered Verilog.</strong><br>
  4.38× faster than Netgen 1.5.330 · 30/30 Netgen parity across 3 open PDKs · 60/60 hostile mutants caught · Bit-exact 1T–4T<br><br>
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

- **4.38× Faster Than Netgen on 12,672-Device SRAM**: Verifies a full `64×32` 12,672-MOSFET SRAM macro in **18.55 ms** vs **81.19 ms** in Netgen 1.5.330, with deterministic parallel reading and cell reduction.
- **30/30 Netgen Agreement & 60/60 Hostile Mutants Caught**: Matches **Netgen 1.5.330** across `30/30` CDL and powered-Verilog benchmarks spanning IHP SG13G2, SKY130A, and GF180MCU D, and catches **60 / 60** planted shorts, opens, pin swaps, device-size errors, and missing-transistor mutants with exact mismatch witnesses and integer-DBU layout coordinates.
- **Direct GDSII LVS via In-Process `RustRCX`**: Accepts `--layout chip.gds` directly using in-process `rustrcx-gds` device extraction — eliminating Magic extraction scripts for native `rusteda flow run --verify native` signoff.
- **Built-In Electrical Rule Checking (ERC) & Visual Overlays**: Checks floating gates, missing/wrong well ties, supply shorts, and interface mismatches (`--erc` / `--erc-schematic`), emitting `rusteda.v1` JSON and `rustlayout.overlay.v1` violation coordinates for `RustLayout`.

---

## Verified Benchmarks & Oracle Parity

All measurements come from live black-box cross-checks against **Netgen 1.5.330** and **KLayout 0.30.13** (Phase 6B & Phase 10 receipts in [RustEDA Benchmarks](https://lab-emi.github.io/RustEDA/benchmarks/phase10-pure-rust-campaign/)):

| Benchmark / Verification Gate | RustLVS | External Oracle (`Netgen 1.5.330` / `KLayout 0.30.13`) | Result / Delta |
| --- | ---: | ---: | --- |
| **3-PDK LVS parity suite** (CDL + powered Verilog) | **30 / 30** | Netgen 1.5.330 | **100% agreement** |
| **Hostile mutant suite** (shorts, opens, swaps, W/L) | **60 / 60 caught** | Exact witnesses + DBU XY | **0 false passes** |
| **12,672-FET `64×32` SRAM LVS** | **18.55 ms** | Netgen 1.5.330 (`81.19 ms`) | **4.38× faster** |
| **Direct GDS LVS** (IHP inverter pass/fail) | **2 / 2** | KLayout 0.30.13 | **100% agreement** |
| **Phase 10 3-PDK live campaign** (`15` SV-2017 chips) | Native GDS LVS | KLayout (`6/6`) & Magic+Netgen (`9/9`) | **0 false negatives** |
| **Thread determinism** (`1T / 2T / 4T`) | Identical JSON & overlay | Exact SHA-256 hashes | **Bit-exact** |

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

# Compare extracted CDL against powered structural Verilog + cell CDL + ERC
rustlvs compare --layout extracted.cdl --schematic powered.v \
  --top chip --cell-cdl cells.cdl --pdk ihp-sg13g2 \
  --threads 4 --erc --json --out-overlay lvs-overlay.json

# Direct GDSII-to-SPICE device LVS (uses in-process RustRCX extraction)
rustlvs compare --layout chip.gds --schematic design.spice \
  --layout-top placed_chip --schematic-top design --pdk ihp-sg13g2 --json

# Standalone Electrical Rule Check (ERC)
rustlvs erc --netlist extracted.cdl --top chip --json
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

- **GDS extraction boundary**: Direct `--layout chip.gds` LVS depends on `RustRCX`'s label/device extraction. In Phase 10, `RustLVS` recorded **0 false negatives** across all 15 3-PDK layouts, while strictly flagging CTS-suffixed clock labels (`clk` vs `clk__NNN`) and unmerged parallel MOSFET fingers on SKY130A (`sky130_fd_sc_hd.spice`) where KLayout LVS and Netgen confirm equivalence.
- **Foundry tapeout signoff**: Embedded PDK presets cover IHP SG13G2, SKY130A, and GF180MCU D (including 5V/6V aliases and `res_metal*` short classes); full foundry signoff uses `--verify referee` in `rusteda flow`.

## License

Apache-2.0 — see [LICENSE](LICENSE). External reference tools (`Netgen`, `KLayout`, `Magic`) and PDK libraries retain their own licenses and are invoked strictly as black-box verification oracles.
