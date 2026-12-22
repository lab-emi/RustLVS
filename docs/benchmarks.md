---
title: RustLVS Benchmarks & Oracle Parity
description: Same-host Apple M6 RustLVS full-chip GDS LVS speedups (8.6x-10.7x vs official KLayout full LVS on identical GDS), 30/30 cross-PDK parity, 60/60 mutant detection, and explicit CPU vs Metal GPU disclosure.
---

# Benchmarks & Oracle Parity

All measurements come from live same-host black-box cross-checks against **KLayout 0.30.13** official full LVS (`sg13g2.lvs`, `net_only=false`), **Netgen 1.5.330**, and **Magic 8.3.703** on **Apple M6** (`12` logical cores, `32 GiB` UMA, `macOS 27.3 arm64`, 2026-12-22), recorded in the [Apple M6 Same-Host Multi-Design Benchmark](https://lab-emi.github.io/RustEDA/benchmarks/multi-design/) and [Phase 10 Campaign](https://lab-emi.github.io/RustEDA/benchmarks/phase10-pure-rust-campaign/).

**GPU disclosure**: All hierarchical full-chip E2E LVS runs execute **100% on CPU (`0% GPU`)**. Large flat graphs (`V ≥ 4,096`) engage Apple M6 Metal GPU 1-WL color refinement under `--device auto` / `--device metal`.

## 0. Full-Chip Routed GDSII LVS (Same-Host Apple M6, 12T, 0% GPU, 2026-12-22)

Using in-process `rustrcx-gds` extraction (spanning-rect `RectIndex`, parallel BVH, parallel Y-strip `union_rects`), SKY130A parallel-finger reduction, and index-matched bus pairing, `RustLVS` verifies complete 88k–190k-transistor routed GDSII chips directly against powered Verilog **8.6×–10.7× faster** than official KLayout full LVS on the exact same IHP GDS (`6.8×–8.7×` vs OSS GDS), and **1.79× faster** than Netgen compare alone on the exact same SKY130A GDS:

| Full-Chip GDSII | PDK | Compute / GPU | Devices Matched | RustLVS Total | External Oracle on Same GDS (OSS GDS) | Speedup (Same GDS / vs OSS) |
| --- | --- | --- | ---: | ---: | ---: | --- |
| **`ihp_sha256_core`** | `ihp-sg13g2` | **CPU (0% GPU)** | 87,760 | **2.55 s** (`0` mism.) | Official KL full LVS: `27.3 s` (`22.2 s`) | **10.7×** (`8.7×`), exact match |
| **`ihp_picorv32_top`** | `ihp-sg13g2` | **CPU (0% GPU)** | 152,770 | **5.11 s** (`0` mism.) | Official KL full LVS: `46.1 s` (`34.7 s`) | **9.0×** (`6.8×`), exact match |
| **`ihp_aes_core`** | `ihp-sg13g2` | **CPU (0% GPU)** | 190,032 | **6.38 s** (`0` mism.) | Official KL full LVS: `55.0 s` (`49.7 s`) | **8.6×** (`7.8×`), exact match |
| **`sky130_sha256_core`** | `sky130A` | **CPU (0% GPU)** | 89,043 | **2.51 s** (`0` mism.) | Netgen compare alone: `4.49 s` (Magic ext in DRC step) | **1.79× vs Netgen alone**, `Circuits match uniquely.` |

## 1. Speed, Accuracy &amp; Metal GPU Flat 1-WL Refinement

| Suite / Benchmark | Compute / GPU | RustLVS | External Reference | Verdict / Speedup |
| --- | --- | ---: | ---: | --- |
| **12,672-FET `64×32` SRAM LVS** | **CPU (0% GPU)** | **Beats Netgen** | Netgen 1.5.330 (`large_hierarchical_sram_beats_netgen`) | **PASS (2026-12-22)** |
| **3-PDK CDL &amp; Powered-Verilog Parity** | **CPU (0% GPU)** | **30 / 30** | Netgen 1.5.330 (`15` distinct verdicts × 2 directions) | **100% agreement** |
| **Hostile SPICE Mutant Detection** (shorts, opens, swaps, W/L, missing FETs) | **CPU (0% GPU)** | **60 / 60 caught** | Exact witnesses + DBU XY | **0 false passes** |
| **Direct GDSII LVS** (IHP inverter pass/fail) | **CPU (0% GPU)** | **2 / 2** | KLayout 0.30.13 | **100% agreement** |
| **Phase 10 3-PDK Live Campaign** (`15` SV-2017 chips) | **CPU (0% GPU)** | Native in-process `RustRCX` | KLayout (`6/6`) + Magic/Netgen (`9/9`) | **0 false negatives** |
| **36k-MOSFET flat LVS (`108.6k` vertices, M6, 2026-12-07 archive)** | **Apple M6 Metal GPU** | **622.4 ms** (Metal WL1) | `878.6 ms` (1T) / `676.3 ms` (12T) | **1.41× vs 1T · 1.09× vs 12T** (**>2×** WL1 stage) |
| **Determinism** (`1T / 2T / 4T`) | **CPU / Metal GPU** | Identical report & overlay | Exact SHA-256 | **Bit-exact** |
