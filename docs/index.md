---
title: RustLVS — Pure-Rust Hierarchical Device-Level LVS & ERC
description: Clean-room pure-Rust Layout-Versus-Schematic (LVS) and Electrical Rule Checking (ERC) engine for GDSII, SPICE/CDL, and powered Verilog across IHP SG13G2, SKY130A, and GF180MCU D — 12.7x–14.2x faster full-chip GDS LVS than KLayout+Netgen.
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
| **Full-chip IHP GDS LVS** (`sha256` / `picorv32` / `aes`, `88k–190k` devs) | **2.39 / 5.05 / 5.83 s** | KLayout ext + Netgen (`34.0 / 64.1 / 82.2 s`) | **12.7×–14.2× faster**, `0` mism. |
| **Full-chip SKY130A GDS LVS** (`sha256_core`, `89.0k` devs) | **2.58 s** | Magic + Netgen (`4.64 s` compare alone) | **PASS** (`Circuits match uniquely.`) |
| **3-PDK LVS parity** (CDL + powered Verilog) | **30 / 30** | Netgen 1.5.330 | **100% agreement** |
| **Hostile mutant detection** | **60 / 60 caught** | Exact witnesses + DBU XY | **0 false passes** |
| **12,672-FET SRAM LVS** | **18.55 ms** | Netgen 1.5.330 (`81.19 ms`) | **4.38× faster** |
| **Determinism** (`1T / 2T / 4T`) | Identical JSON & overlay | Exact SHA-256 | **Bit-exact** |

## When to Use RustLVS

- **Zero-Python native RTL-to-GDS signoff**: Runs directly inside `rusteda flow run --verify native` without spawning Magic or Netgen.
- **Fast SRAM & custom-cell LVS/ERC**: Sub-20 ms verification on multi-ten-thousand-transistor macros with exact mismatch witnesses and `rustlayout.overlay.v1` DBU markers.
