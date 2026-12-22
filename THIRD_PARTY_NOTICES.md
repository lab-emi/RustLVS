# RustLVS third-party notices

Project code is covered by the [Apache License 2.0](LICENSES/Apache-2.0.txt).
Retain [NOTICE](NOTICE) and all applicable upstream notices with copies.
Dependencies and external inputs keep their own terms.

## Comparison settings

The [three setup files](fixtures/pdk) define project matching policy for
IHP SG13G2, SKY130A and GF180MCU D. Their model names and aliases describe
interoperability with the respective process libraries. The [input register](third-party/inputs.csv)
pins these tables separately from the external extraction technology.
Confirm the origin and license of device parameters before distributing
a technology package.

KLayout and Netgen are external reference programs. A match depends on
extraction, device normalization, port and net mapping, and tolerances.
An inconclusive comparison supplies no equivalence claim.
