# Joint limits HIR emission experiment

This example uses Nitride to compile two ordered files, with nominal `Angle`
and `Duration` types. The declaration supplies an angular limit and the
second file clamps a requested target.

```sh
cargo run --locked -p nitride-joint-limits
cargo test --locked -p nitride-joint-limits
cargo run --locked -p nitride-cli --no-default-features --bin nitride -- test examples/joint-limits/language/tests.ntest
```

The example binds the clamp contract to a Rust host for interpreted execution.
Its independent evaluator consumes a deterministic list of typed instructions
with argument references, declaration identities, and file-local origins.
It supports scalar constants, references, angular construction and clamping.
The contract uses degrees and a one-sided upper bound for this experiment.
It is intentionally local to the example. There is no serialized format
or stable backend API yet.

The test compares both results and invocation order, changes the upper limit
from 90 to 80 degrees, and verifies that a duration or unknown joint causes
a source-local compile error before host execution. The native language suite
checks the semantic contract without requiring an external host binding.
