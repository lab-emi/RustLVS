---
title: RustLVS — Pure-Rust Hierarchical Device-Level LVS & ERC
description: Clean-room pure-Rust Layout-Versus-Schematic (LVS) and Electrical Rule Checking (ERC) engine for GDSII, SPICE/CDL, and powered Verilog across IHP SG13G2, SKY130A, and GF180MCU D. 4.38x faster than Netgen.
---

# RustLVS

Clean-room, 100% pure-Rust hierarchical device-level Layout-Versus-Schematic (LVS) and Electrical Rule Checking (ERC) verifier for GDSII, SPICE/CDL, and powered Verilog across **IHP SG13G2**, **SKY130A**, and **GF180MCU D**.

[All RustEDA modules](https://lab-emi.github.io/RustEDA/) · [Phase 10 Campaign](https://lab-emi.github.io/RustEDA/benchmarks/phase10-pure-rust-campaign/) · [Architecture](architecture.md) · [CLI Reference](cli.md) · [Benchmarks](benchmarks.md)

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="assets/rustlvs-banner.svg">
  <img src="assets/rustlvs-banner.gif" alt="RustLVS pipeline: extracted layouts and powered Verilog schematics undergo parallel finger reduction, hierarchical graph isomorphism, property comparison, and electrical rule checks to emit deterministic JSON reports and RustLayout overlays" width="1200">
</picture>

## Highlights

| Verification Metric | RustLVS | External Oracle | Result |
| --- | ---: | ---: | --- |
| **3-PDK LVS parity** (CDL + powered Verilog) | **30 / 30** | Netgen 1.5.330 | **100% agreement** |
| **Hostile mutant detection** | **60 / 60 caught** | Exact witnesses + DBU XY | **0 false passes** |
| **12,672-FET SRAM LVS** | **18.55 ms** | Netgen 1.5.330 (`81.19 ms`) | **4.38× faster** |
| **Phase 10 3-PDK GDS LVS** (`15` chips) | Native in-process `RustRCX` | KLayout (`6/6`) + Netgen (`9/9`) | **0 false negatives** |
| **Determinism** (`1T / 2T / 4T`) | Identical JSON & overlay | Exact SHA-256 | **Bit-exact** |

## When to Use RustLVS

- **Zero-Python native RTL-to-GDS signoff**: Runs directly inside `rusteda flow run --verify native` without spawning Magic or Netgen.
- **Fast SRAM & custom-cell LVS/ERC**: Sub-20 ms verification on multi-ten-thousand-transistor macros with exact mismatch witnesses and `rustlayout.overlay.v1` DBU markers.
