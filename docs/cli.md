---
title: RustLVS CLI Reference
description: Command-line usage, GDS/CDL/Verilog flags, ERC checks, resource limits, exit codes, and overlay formats for rustlvs.
---

# CLI Reference

## Global Options

Accepted before or after any subcommand:

- `--device <auto|cpu|gpu|metal|cuda>` (default: `auto`, honoring `$RUSTEDA_DEVICE`): dispatches 1-WL color refinement on large flat graphs (`V ≥ 4,096`) to Apple Metal GPU (**>2×** WL1 speedup; **1.41×** vs 1T / **1.09×** vs 12T end-to-end on 36k MOSFETs), and always falls back cleanly to exact CPU 1-WL refinement under `auto` when no GPU is available.
- `--threads <N>` (default: `0` = all logical CPUs; propagated to in-process `rustrcx-gds` extraction as well as LVS reduction/matching).
- `--format <text|json>` (`--json` alias), `-q`/`--quiet`, `-v`/`--verbose`, `-V`/`--version`.

## `rustlvs compare`

```sh
rustlvs [--device auto|cpu|gpu|metal|cuda] [--threads 0] [--format text|json] compare \
  --layout <chip.gds|extracted.cdl|extracted.spice> \
  --schematic <powered.v|design.spice|design.cdl> \
  [--cell-cdl <cells.cdl>] \
  [--pdk <ihp-sg13g2|sky130A|gf180mcuD>] \
  [--setup <custom-setup.json>] \
  [--top <CELL> | --layout-top <L> --schematic-top <S>] \
  [--flat] [--erc] [--erc-schematic] \
  [--limits <limits.json>] \
  [--out-overlay <lvs-overlay.json>] \
  [--json] [--timing]
```

(`--pdk` accepts case-insensitive short aliases `ihp`/`sg13g2`, `sky130`, `gf180`.)

## `rustlvs erc`

```sh
rustlvs erc --netlist <extracted.cdl> --top <CELL> [--pdk <PDK>] [--json]
```

## Exit Codes & Determinism

- **`0`**: LVS match (and ERC clean if `--erc` enabled).
- **`1`**: Netlist mismatch or ERC violation; report includes exact witnesses and layout DBU coordinates.
- **`2`**: Input parse error, ambiguous implicit rail, resource-limit exhaustion (`error.code`), or unverified result.
- JSON output omits wall-clock timing (`"wall_ms": null`) by default for bit-exact reproducibility across thread counts (`1T / 2T / 4T`). Pass `--timing` to record elapsed time.
