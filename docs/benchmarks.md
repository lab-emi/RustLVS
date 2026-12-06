---
title: RustLVS Benchmarks & Oracle Parity
description: Receipt-backed RustLVS speedup vs Netgen 1.5.330, 30/30 cross-PDK parity, 60/60 hostile mutant detection, and Phase 10 external LVS verification.
---

# Benchmarks & Oracle Parity

All measurements come from live black-box cross-checks against **Netgen 1.5.330** and **KLayout 0.30.13** recorded in the RustEDA Phase 6B & Phase 10 oracle receipts ([Phase 10 Campaign](https://lab-emi.github.io/RustEDA/benchmarks/phase10-pure-rust-campaign/)).

## 1. Speed & Accuracy vs. Netgen 1.5.330 & KLayout 0.30.13

| Suite / Benchmark | RustLVS | External Reference | Verdict / Speedup |
| --- | ---: | ---: | --- |
| **12,672-FET `64×32` SRAM LVS** | **18.55 ms** | Netgen 1.5.330 (`81.19 ms`) | **4.38× faster** |
| **3-PDK CDL & Powered-Verilog Parity** | **30 / 30** | Netgen 1.5.330 | **100% agreement** |
| **Hostile Mutant Detection** (shorts, opens, swaps, W/L, missing FETs) | **60 / 60 caught** | Exact witnesses + DBU XY | **0 false passes** |
| **Direct GDSII LVS** (IHP inverter pass/fail) | **2 / 2** | KLayout 0.30.13 | **100% agreement** |
| **Phase 10 3-PDK Live Campaign** (`15` SV-2017 chips) | Native in-process `RustRCX` | KLayout (`6/6`) + Magic/Netgen (`9/9`) | **0 false negatives** |
| **Determinism** (`1T / 2T / 4T`) | Identical report & overlay | Exact SHA-256 | **Bit-exact** |
