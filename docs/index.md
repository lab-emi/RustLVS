---
title: RustLVS — Pure-Rust Hierarchical Device-Level LVS & ERC
description: Clean-room pure-Rust Layout-Versus-Schematic (LVS) and Electrical Rule Checking (ERC) engine for GDSII, SPICE/CDL, and powered Verilog across IHP SG13G2, SKY130A, and GF180MCU D — 6.6x–9.9x faster full-chip IHP GDS LVS than KLayout deep+Netgen on Apple M6 (100% CPU hier. + Metal GPU flat 1-WL).
---

# RustLVS

Clean-room, 100% pure-Rust hierarchical device-level Layout-Versus-Schematic (LVS) and Electrical Rule Checking (ERC) verifier for GDSII, SPICE/CDL, and powered Verilog across **IHP SG13G2**, **SKY130A**, and **GF180MCU D**.

[All RustEDA modules](https://lab-emi.github.io/RustEDA/) · [Phase 10 Campaign](https://lab-emi.github.io/RustEDA/benchmarks/phase10-pure-rust-campaign/) · [Architecture](architecture.md) · [CLI Reference](cli.md) · [Benchmarks](benchmarks.md)

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="assets/rustlvs-banner.svg">
  <img src="assets/rustlvs-banner.gif" alt="RustLVS pipeline: extracted layouts and powered Verilog schematics undergo parallel finger reduction, hierarchical graph isomorphism, property comparison, and electrical rule checks to emit deterministic JSON reports and RustLayout overlays" width="1200">
</picture>

## Highlights (Apple M6, 12 Cores, Same-Host)

| Verification Metric | Compute / GPU | RustLVS | External Oracle | Result |
| --- | --- | ---: | ---: | --- |
| **Full-chip IHP GDS LVS** (`sha256` / `picorv32` / `aes`, `88k–190k` devs) | **CPU (0% GPU)** | **2.44 / 5.33 / 6.72 s** | KLayout deep ext + Netgen (`24.1 / 35.0 / 54.6 s`) | **6.6×–9.9× faster**, `0` mism. |
| **Full-chip SKY130A GDS LVS** (`sha256_core`, `89.1k` devs) | **CPU (0% GPU)** | **2.89 s** | Netgen compare alone (`3.63 s`) | **1.26× vs Netgen alone**, PASS |
| **3-PDK LVS parity** (CDL + powered Verilog) | **CPU (0% GPU)** | **30 / 30** | Netgen 1.5.330 | **100% agreement** |
| **Hostile mutant detection** | **CPU (0% GPU)** | **60 / 60 caught** | Exact witnesses + DBU XY | **0 false passes** |
| **12,672-FET SRAM LVS** | **CPU (0% GPU)** | **18.55 ms** | Netgen 1.5.330 (`81.19 ms`) | **4.38× faster** |
| **36k-FET flat 1-WL refinement** (`108.6k` vertices) | **Apple M6 Metal GPU** | **622.4 ms** | `878.6 ms` (1T) / `676.3 ms` (12T) | **1.41× vs 1T · 1.09× vs 12T** |
| **Determinism** (`1T / 2T / 4T`) | **CPU / Metal GPU** | Identical JSON & overlay | Exact SHA-256 | **Bit-exact** |

## When to Use RustLVS

- **Zero-Python native RTL-to-GDS signoff**: Runs directly inside `rusteda flow run --verify native` without spawning Magic or Netgen.
- **Fast SRAM & custom-cell LVS/ERC**: Sub-20 ms verification on multi-ten-thousand-transistor macros with exact mismatch witnesses and `rustlayout.overlay.v1` DBU markers.
