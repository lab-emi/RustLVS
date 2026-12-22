<p align="center">
  <img src="docs/assets/rustlvs-wordmark.svg" alt="RustLVS" width="360">
</p>

# RustLVS

Layout comparison, implemented in Rust. Compare extracted devices with schematic connectivity.

[Documentation](docs/index.md) · [RustEDA](https://github.com/lab-emi/RustEDA) · [License](LICENSE)

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/assets/rustlvs-banner.svg">
  <img src="docs/assets/rustlvs-banner.gif" alt="RustLVS workflow for layout comparison" width="1200">
</picture>

## What it does

A layout can satisfy spacing rules while implementing the wrong circuit. RustLVS
compares the devices and connections extracted from a layout with a schematic or
reference netlist. Use it to investigate missing devices, incorrect port ordering
and nets that were accidentally joined or left open.

## Try it

This workspace needs RustRCX in the same parent directory. Use a recursive [RustEDA
checkout](https://github.com/lab-emi/RustEDA) for matching revisions and enter
`modules/RustLVS`. This command builds the CLI and shows the available inputs
without installing a PDK.

```console
$ cargo run --locked --release --bin rustlvs -- compare --help
```

Inspect the options for selecting a top circuit, process and schematic. Begin with a
small circuit where the intended connections are easy to trace. Swap a pair of
distinguishable connections in a copy and check that the comparison reports a
mismatch.

## Use it with other tools

Supply GDS and a compatible process description, or start with an extracted netlist.
The reference can come from a SPICE or CDL export. Check the names of supply nets
and the pin order of subcircuits. When using a digital reference, preserve the
corresponding cell definitions and power connections.

## How it is checked

The matcher uses one-dimensional Weisfeiler–Leman refinement and backtracking.
Compare the normalized devices and terminal connectivity before interpreting the
final match. Tests exercise clean and deliberately modified hierarchies. For an
independent check, run Netgen or KLayout on the same input and reconcile any
normalization differences.

See the [CLI guide](docs/cli.md) for details.

## Results

<!-- facts:RustLVS -->
The original SKY130A SHA-256 layout matched 89,043 devices per side. The recheck used a different layout and matched 89,053 per side. CPU and automatic selection agreed within each batch.
<!-- /facts:RustLVS -->

## Limits

Device counts alone cannot prove connectivity. A match depends on the selected
extraction rules, device parameters, reduction settings and treatment of black
boxes. A search that stops at a resource limit leaves the comparison open. Matching
the netlist does not establish timing or process-rule coverage.

## Acknowledgements

Netgen and KLayout are external references. See the [per-layout counts and report hashes](benchmarks/sky130-history.json).

## Contribute and license

Include the smallest mismatching pair of circuits, top names, device model mapping
and reduction options. Sign off contributions with `git commit -s`. See the [Apache
license](LICENSE), [project notice](NOTICE) and [third-party
notices](THIRD_PARTY_NOTICES.md).
