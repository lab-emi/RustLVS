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

## Scope

<!-- facts:RustLVS -->
The original SKY130A SHA-256 layout matched 89,043 devices per side. The recheck used a different layout and matched 89,053 per side. CPU and automatic selection agreed within each batch.
<!-- /facts:RustLVS -->

Inspect device normalization, graph refinement and backtracking results before accepting a match.

## Quick start

Build the command-line tool from a recursive checkout and inspect its
supported options before selecting a backend or process.

```sh
cargo build --locked --release --bin rustlvs
target/release/rustlvs --help
```

## Documentation

- [CLI guide](docs/cli.md)
- [Architecture](docs/architecture.md)
- [Benchmarks](docs/benchmarks.md)

## Acknowledgments

The matcher uses one-dimensional Weisfeiler–Leman (1-WL) refinement and backtracking. Netgen and KLayout are external references. See the [per-layout counts and report hashes](benchmarks/sky130-history.json).

## License

See the [Apache license](LICENSE), [project notice](NOTICE) and
[third-party notices](THIRD_PARTY_NOTICES.md).
