---
title: RustLVS
description: "Compare extracted devices with schematic connectivity."
---

# RustLVS

Compare extracted devices with schematic connectivity. Inspect device normalization, graph refinement and backtracking results before accepting a match.

## Scope

<!-- facts:RustLVS -->
The original SKY130A SHA-256 layout matched 89,043 devices per side. The recheck used a different layout and matched 89,053 per side. CPU and automatic selection agreed within each batch.
<!-- /facts:RustLVS -->

## Read the guides

- [CLI guide](cli.md)
- [Architecture](architecture.md)
- [Benchmarks](benchmarks.md)

## Acknowledgments

The matcher uses one-dimensional Weisfeiler–Leman (1-WL) refinement and backtracking. Netgen and KLayout are external references. See the [per-layout counts and report hashes](../benchmarks/sky130-history.json).
