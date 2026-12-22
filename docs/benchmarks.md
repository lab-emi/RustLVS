# Device matching and coverage

The original SKY130A SHA-256 layout matched 89,043 devices per side. The recheck used a different layout and matched 89,053 per side. CPU and automatic selection agreed within each batch. Compare layout hashes before combining rows.

The [projection](../benchmarks/sky130-history.json) binds each count to
the GDS, step and report hashes. The December summary uses the recheck.
The input labels alone cannot distinguish the two layouts.

A comparison first reduces devices and refines the partition using
1-WL. Ambiguous classes can require backtracking. Hold extraction rules,
normalization and model tolerances fixed when comparing two matchers.
A clean control and a planted error exercise different failure modes.
