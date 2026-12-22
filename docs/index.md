---
title: RustLVS — Pure-Rust Hierarchical Device-Level LVS & ERC
description: Clean-room pure-Rust Layout-Versus-Schematic (LVS) and Electrical Rule Checking (ERC) engine for GDSII, SPICE/CDL, and powered Verilog across IHP SG13G2, SKY130A, and GF180MCU D — 8.6x–10.7x faster full-chip IHP GDS LVS on identical GDS than official KLayout full LVS on Apple M6 (100% CPU hier. + Metal GPU flat 1-WL).
---

# RustLVS

Clean-room, 100% pure-Rust hierarchical device-level Layout-Versus-Schematic (LVS) and Electrical Rule Checking (ERC) verifier for GDSII, SPICE/CDL, and powered Verilog across **IHP SG13G2**, **SKY130A**, and **GF180MCU D**.

[All RustEDA modules](https://lab-emi.github.io/RustEDA/) · [Phase 10 Campaign](https://lab-emi.github.io/RustEDA/benchmarks/phase10-pure-rust-campaign/) · [Architecture](architecture.md) · [CLI Reference](cli.md) · [Benchmarks](benchmarks.md)

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="assets/rustlvs-banner.svg">
  <img src="assets/rustlvs-banner.gif" alt="RustLVS pipeline: extracted layouts and powered Verilog schematics undergo parallel finger reduction, hierarchical graph isomorphism, property comparison, and electrical rule checks to emit deterministic JSON reports and RustLayout overlays" width="1200">
</picture>

## Highlights (Apple M6, 12 Cores, Same-Host, 2026-12-22)

| Verification Metric | Compute / GPU | RustLVS | External Oracle | Result |
| --- | --- | ---: | ---: | --- |
| **Full-chip IHP GDS LVS** (`sha256` / `picorv32` / `aes`, `88k–190k` devs) | **CPU (0% GPU)** | **2.55 / 5.11 / 6.38 s** | Official KLayout `sg13g2.lvs` same GDS (`27.3 / 46.1 / 55.0 s`) | **8.6×–10.7× faster** (`6.8×–8.7×` vs OSS GDS), `0` mism. |
| **Full-chip SKY130A GDS LVS** (`sha256_core`, `89.0k` devs) | **CPU (0% GPU)** | **2.51 s** | Netgen compare alone same GDS (`4.49 s`) | **1.79× vs Netgen alone**, PASS |
| **3-PDK LVS parity** (CDL + powered Verilog) | **CPU (0% GPU)** | **30 / 30** | Netgen 1.5.330 | **100% agreement** |
| **Hostile mutant detection** | **CPU (0% GPU)** | **60 / 60 caught** | Exact witnesses + DBU XY | **0 false passes** |
| **12,672-FET SRAM LVS** | **CPU (0% GPU)** | Beats Netgen 1.5.330 | `large_hierarchical_sram_beats_netgen` | **PASS** (bus-bit order enforced) |
| **36k-FET flat 1-WL refinement** (`108.6k` vertices) | **Apple M6 Metal GPU** | Optional Metal 1-WL | CPU 1T / 12T baseline | **Bit-exact** |
| **Determinism** (`1T / 2T / 4T`) | **CPU / Metal GPU** | Identical JSON & overlay | Exact SHA-256 | **Bit-exact** |

## When to Use RustLVS

- **Zero-Python native RTL-to-GDS signoff**: Runs directly inside `rusteda flow run --verify native` without spawning Magic or Netgen.
- **Fast SRAM & custom-cell LVS/ERC**: Sub-20 ms verification on multi-ten-thousand-transistor macros with exact mismatch witnesses and `rustlayout.overlay.v1` DBU markers.
