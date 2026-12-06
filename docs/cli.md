---
title: RustLVS CLI Reference
description: Command-line usage, GDS/CDL/Verilog flags, ERC checks, resource limits, exit codes, and overlay formats for rustlvs.
---

# CLI Reference

## `rustlvs compare`

```sh
rustlvs compare \
  --layout <chip.gds|extracted.cdl|extracted.spice> \
  --schematic <powered.v|design.spice|design.cdl> \
  [--cell-cdl <cells.cdl>] \
  [--pdk <ihp-sg13g2|sky130A|gf180mcuD>] \
  [--setup <custom-setup.json>] \
  [--top <CELL> | --layout-top <L> --schematic-top <S>] \
  [--flat] [--erc] [--erc-schematic] \
  [--threads <N>] [--limits <limits.json>] \
  [--out-overlay <lvs-overlay.json>] \
  [--json] [--timing]
```

## `rustlvs erc`

```sh
rustlvs erc --netlist <extracted.cdl> --top <CELL> [--pdk <PDK>] [--json]
```

## Exit Codes & Determinism

- **`0`**: LVS match (and ERC clean if `--erc` enabled).
- **`1`**: Netlist mismatch or ERC violation; report includes exact witnesses and layout DBU coordinates.
- **`2`**: Input parse error, ambiguous implicit rail, resource-limit exhaustion (`error.code`), or unverified result.
- JSON output omits wall-clock timing (`"wall_ms": null`) by default for bit-exact reproducibility across thread counts (`1T / 2T / 4T`). Pass `--timing` to record elapsed time.
