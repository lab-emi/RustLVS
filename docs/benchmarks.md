---
title: RustLVS Benchmarks & Oracle Parity
description: Receipt-backed RustLVS speedup vs Netgen 1.5.330, 30/30 cross-PDK parity, 60/60 hostile mutant detection, and Phase 10 external LVS verification.
---

# Benchmarks & Oracle Parity

All measurements come from live black-box cross-checks against **Netgen 1.5.330**, **KLayout 0.30.13**, and **Magic 8.3.703** on the same Apple M6 host, recorded in the RustEDA Phase 6B, Phase 10, and 2026-12-07 multi-design oracle receipts ([Multi-Design 100×+ Campaign](https://lab-emi.github.io/RustEDA/benchmarks/multi-design/) · [Phase 10 Campaign](https://lab-emi.github.io/RustEDA/benchmarks/phase10-pure-rust-campaign/)).

## 0. Full-Chip Routed GDSII LVS (Same-Host Apple M6, 12T)

Using in-process `rustrcx-gds` extraction (spanning-rect `RectIndex`, parallel BVH, parallel Y-strip `union_rects`) and SKY130A parallel-finger reduction, `RustLVS` verifies complete 88k–190k-transistor routed GDSII chips directly against powered Verilog **12.7×–14.2× faster** than KLayout 0.30.13 extraction + Netgen 1.5.330:

| Full-Chip GDSII | PDK | Devices / Nets Matched | RustLVS Total | External Oracle (Same M6 Host) | Speedup / Verdict |
| --- | --- | ---: | ---: | ---: | --- |
| **`ihp_sha256_core`** | `ihp-sg13g2` | 87,760 / 44,414 | **2.39 s** (`0` mism.) | KLayout ext `26.61 s` + Netgen `7.42 s` (`34.03 s`) | **14.2× faster**, exact match |
| **`ihp_picorv32_top`** | `ihp-sg13g2` | 152,770 / 76,988 | **5.05 s** (`0` mism.) | KLayout ext `49.53 s` + Netgen `14.56 s` (`64.09 s`) | **12.7× faster**, exact match |
| **`ihp_aes_core`** | `ihp-sg13g2` | 190,032 / 95,377 | **5.83 s** (`0` mism.) | KLayout ext `60.93 s` + Netgen `21.25 s` (`82.18 s`) | **14.1× faster**, exact match |
| **`sky130_sha256_core`** | `sky130A` | 89,043 / 40,070 | **2.58 s** (`0` mism.) | Magic ext + Netgen (`4.64 s` Netgen compare alone) | **1.8× vs Netgen alone**, `Circuits match uniquely.` |

## 1. Speed & Accuracy vs. Netgen 1.5.330 & KLayout 0.30.13

| Suite / Benchmark | RustLVS | External Reference | Verdict / Speedup |
| --- | ---: | ---: | --- |
| **12,672-FET `64×32` SRAM LVS** | **18.55 ms** | Netgen 1.5.330 (`81.19 ms`) | **4.38× faster** |
| **3-PDK CDL & Powered-Verilog Parity** | **30 / 30** | Netgen 1.5.330 | **100% agreement** |
| **Hostile Mutant Detection** (shorts, opens, swaps, W/L, missing FETs) | **60 / 60 caught** | Exact witnesses + DBU XY | **0 false passes** |
| **Direct GDSII LVS** (IHP inverter pass/fail) | **2 / 2** | KLayout 0.30.13 | **100% agreement** |
| **Phase 10 3-PDK Live Campaign** (`15` SV-2017 chips) | Native in-process `RustRCX` | KLayout (`6/6`) + Magic/Netgen (`9/9`) | **0 false negatives** |
| **Determinism** (`1T / 2T / 4T`) | Identical report & overlay | Exact SHA-256 | **Bit-exact** |
