# RustLVS

Clean-room layout-versus-schematic and electrical rule verification for RustEDA. RustLVS reads extracted SPICE or CDL, links powered structural Verilog to transistor-level cell libraries, and compares reachable device connectivity and properties. The PDK presets cover IHP SG13G2, SKY130A, and GF180MCU D.

| Crate | Responsibility |
| --- | --- |
| [rustlvs-netlist](crates/rustlvs-netlist) | Bipartite net-device IR, bounded readers, elaboration, and PDK rules |
| [rustlvs-reduce](crates/rustlvs-reduce) | Compatible parallel MOS fingers and series/parallel numeric R/C reduction with origin tracking |
| [rustlvs-match](crates/rustlvs-match) | Bottom-up hierarchy proofs, graph refinement, exact topology and property matching, and diagnostics |
| [rustlvs-erc](crates/rustlvs-erc) | Gate, well, supply, and interface checks on elaborated connectivity |
| [rustlvs-cli](crates/rustlvs-cli) | CLI, RustRCX subprocess adapter, JSON reports, and RustLayout overlays |

## Compare and inspect

Build with Rust 1.100.0 and invoke the binary from the Cargo target directory.

```sh
cargo build --release -p rustlvs-cli

rustlvs compare --layout extracted.cdl --schematic powered.v \
  --top chip --cell-cdl cells.cdl --pdk ihp-sg13g2 \
  --threads 4 --erc --json --out-overlay lvs-overlay.json

rustlvs compare --layout chip.gds --schematic design.spice \
  --layout-top placed_chip --schematic-top design --pdk ihp-sg13g2 --json

rustlvs erc --netlist extracted.cdl --top chip --json
```

A unique top is inferred for either side when possible. Use `--flat` if electrically identical netlists have different hierarchy boundaries. SPICE and CDL use verified master pairs in hierarchical mode. Powered Verilog supports named scalar and bus pin connections, aliases, and implicit supply and well pins from the setup. Ambiguous implicit rail connections produce a coded error. `--erc` checks the layout alongside LVS, and `--erc-schematic` checks the reference.

JSON uses `rusteda.v1`. Exit status is **0** for pass, **1** for fail, or **2** for an input failure or an unverified result. `--limits limits.json` overrides fields of [ResourceLimits](crates/rustlvs-netlist/src/model.rs). An exhausted budget reports the limit name in `error.code`. JSON defaults to `"wall_ms":null` for byte-for-byte reproducibility across thread counts. `--timing` adds the measured wall time. Parallel reading and independent cell reduction preserve input-side, cell, and diagnostic ordering.

The overlay uses `rustlayout.overlay.v1`. Layout device annotations such as `* xy=(140,-35)` and `$X=140 $Y=-35` supply integer DBU coordinates. Use `* dbu_per_micron=1000` to specify the units in a text netlist. GDS uses its UNITS record. A missing layout device can have a schematic witness in the report. Overlay markers use layout coordinates.

## Rules and extraction

The [JSON presets](fixtures/pdk) define class aliases, primitive model names, symmetric pins, directional model exceptions, tolerances, ignored cell patterns, opaque macros, and rail names. `--setup` selects a complete custom `rustlvs.setup.v1` document. The shared schema defaults include a 1% relative tolerance for W, L, R, C, area, and perimeter. MOS multiplicity is checked exactly for individual devices. When compatible fingers are grouped, the reducer compares their total effective width and retains the original device names and coordinates. Enable `compare_junction_geometry` to also compare MOS junction areas and perimeters. An opaque macro requires a declared ordered interface on both sides.

For GDS, the CLI locates RustRCX using `RUSTLVS_RUSTRCX`, a sibling release build in the RustEDA target directory, or `PATH`. It requests device extraction and uses hierarchical geometry extraction when supported. RustRCX currently emits synthetic child port names, so the GDS adapter compares the expanded device graph against the schematic. Device locations are available to the overlay when the extractor includes them in its SPICE output. GDS results depend on the extractor's labels and device recognition. The installed extractor preserves the IHP inverter interface, while its SKY130A and GF180MCU D inverter exports omit the schematic's named well ports.

## Verification

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release -p rustlvs-cli
cargo test --workspace --release
```

The live tests require Netgen 1.5.330, KLayout 0.30.13, the three PDK installations, and an available RustRCX binary for the GDS case. Supported test path overrides are `RUSTLVS_NETGEN`, `RUSTLVS_KLAYOUT`, `RUSTLVS_IHP_PDK`, `RUSTLVS_SKY130_PDK`, and `RUSTLVS_GF180_PDK`. Use `-- --nocapture` with Cargo to show verdict counts, SRAM timings, and deterministic report and overlay hashes.

Licensed under [Apache-2.0](LICENSE).
