---
title: RustLVS Architecture
description: Five-crate pure-Rust LVS and ERC architecture covering bipartite net-device IR, parallel MOS finger reduction, hierarchical isomorphism, and RustRCX GDS integration.
---

# Architecture

`RustLVS` is structured as five clean-room Rust crates (Rust 1.100+, edition 2024, Apache-2.0):

| Crate | Core Responsibility |
| --- | --- |
| **`rustlvs-netlist`** | Bipartite net-device graph IR, bounded SPICE/CDL and powered structural Verilog parsers (scalar/bus connections, aliases, implicit supply/well pins), elaboration, and `rustlvs.setup.v1` PDK presets (`ihp-sg13g2`, `sky130A`, `gf180mcuD`). |
| **`rustlvs-reduce`** | Combines compatible parallel MOSFET fingers (preserving total effective width, original device names, and DBU coordinates), reduces series/parallel numeric R/C elements, and handles PDK short classes (`res_metal*`). |
| **`rustlvs-match`** | Bottom-up hierarchical subcircuit proofs, Weisfeiler-Lehman & connected-frontier graph partition refinement, exact topology and device-property checks (`W`, `L`, `R`, `C`, `M`, optional `AS`/`AD`/`PS`/`PD` via `compare_junction_geometry`), and diagnostic witnesses. |
| **`rustlvs-erc`** | Electrical Rule Checking over elaborated connectivity: floating gates, missing well ties, wrong-rail substrate ties, supply shorts, and interface errors. |
| **`rustlvs-cli`** | CLI (`compare`, `erc`), direct GDSII extraction via in-process `rustrcx-gds`, deterministic `rusteda.v1` JSON output, and `rustlayout.overlay.v1` marker export. |

## PDK Setup Schema (`rustlvs.setup.v1`)

Built-in presets in [`fixtures/pdk`](../fixtures/pdk) configure class aliases (including GF180 5V/6V aliases), primitive model names, symmetric pins, directional exceptions, `1%` default relative tolerances for `W`/`L`/`R`/`C`/area/perimeter, ignored cell patterns, opaque macros, and power/ground rail names.
