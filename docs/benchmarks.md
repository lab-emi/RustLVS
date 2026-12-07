---
title: RustLVS Benchmarks & Oracle Parity
description: Same-host Apple M6 RustLVS full-chip GDS LVS speedups vs KLayout deep+Netgen, 4.38x SRAM speedup vs Netgen 1.5.330, 30/30 cross-PDK parity, 60/60 mutant detection, and explicit CPU vs Metal GPU disclosure.
---

# Benchmarks & Oracle Parity

All measurements come from live same-host black-box cross-checks against **Netgen 1.5.330**, **KLayout 0.30.13** (`run_mode=deep`), and **Magic 8.3.703** on **Apple M6** (`12` logical cores, `32 GiB` UMA, `macOS 27.2.1 arm64`), recorded in the [Apple M6 Same-Host Multi-Design Benchmark](https://lab-emi.github.io/RustEDA/benchmarks/multi-design/) and [Phase 10 Campaign](https://lab-emi.github.io/RustEDA/benchmarks/phase10-pure-rust-campaign/).

**GPU disclosure**: All hierarchical full-chip E2E LVS runs execute **100% on CPU (`0% GPU`)**. Large flat graphs (`V ≥ 4,096`) engage Apple M6 Metal GPU 1-WL color refinement under `--device auto` / `--device metal`.

## 0. Full-Chip Routed GDSII LVS (Same-Host Apple M6, 12T, 0% GPU)

Using in-process `rustrcx-gds` extraction (spanning-rect `RectIndex`, parallel BVH, parallel Y-strip `union_rects`) and SKY130A parallel-finger reduction, `RustLVS` verifies complete 88k–190k-transistor routed GDSII chips directly against powered Verilog **6.6×–9.9× faster** than KLayout 0.30.13 `run_mode=deep` extraction + Netgen 1.5.330 on IHP SG13G2 (and **1.26× faster** than Netgen compare alone on SKY130A):

| Full-Chip GDSII | PDK | Compute / GPU | Devices Matched | RustLVS Total | External Oracle (Same M6 Host) | Speedup / Verdict |
| --- | --- | --- | ---: | ---: | ---: | --- |
| **`ihp_sha256_core`** | `ihp-sg13g2` | **CPU (0% GPU)** | 87,760 | **2.44 s** (`0` mism.) | KLayout deep ext + Netgen: `24.09 s` | **9.9× faster**, exact match |
| **`ihp_picorv32_top`** | `ihp-sg13g2` | **CPU (0% GPU)** | 152,770 | **5.33 s** (`0` mism.) | KLayout deep ext + Netgen: `35.01 s` | **6.6× faster**, exact match |
| **`ihp_aes_core`** | `ihp-sg13g2` | **CPU (0% GPU)** | 190,032 | **6.72 s** (`0` mism.) | KLayout deep ext + Netgen: `54.55 s` | **8.1× faster**, exact match |
| **`sky130_sha256_core`** | `sky130A` | **CPU (0% GPU)** | 89,051 | **2.89 s** (`0` mism.) | Netgen compare alone: `3.63 s` (Magic ext in DRC step) | **1.26× vs Netgen alone**, `Circuits match uniquely.` |

## 1. Speed, Accuracy & Metal GPU Flat 1-WL Refinement

| Suite / Benchmark | Compute / GPU | RustLVS | External Reference | Verdict / Speedup |
| --- | --- | ---: | ---: | --- |
| **12,672-FET `64×32` SRAM LVS** | **CPU (0% GPU)** | **18.55 ms** | Netgen 1.5.330 (`81.19 ms`) | **4.38× faster** |
| **3-PDK CDL & Powered-Verilog Parity** | **CPU (0% GPU)** | **30 / 30** | Netgen 1.5.330 | **100% agreement** |
| **Hostile Mutant Detection** (shorts, opens, swaps, W/L, missing FETs) | **CPU (0% GPU)** | **60 / 60 caught** | Exact witnesses + DBU XY | **0 false passes** |
| **Direct GDSII LVS** (IHP inverter pass/fail) | **CPU (0% GPU)** | **2 / 2** | KLayout 0.30.13 | **100% agreement** |
| **Phase 10 3-PDK Live Campaign** (`15` SV-2017 chips) | **CPU (0% GPU)** | Native in-process `RustRCX` | KLayout (`6/6`) + Magic/Netgen (`9/9`) | **0 false negatives** |
| **36k-MOSFET flat LVS (`108.6k` vertices, M6)** | **Apple M6 Metal GPU** | **622.4 ms** (Metal WL1) | `878.6 ms` (1T) / `676.3 ms` (12T) | **1.41× vs 1T · 1.09× vs 12T** (**>2×** WL1 stage) |
| **Determinism** (`1T / 2T / 4T`) | **CPU / Metal GPU** | Identical report & overlay | Exact SHA-256 | **Bit-exact** |
