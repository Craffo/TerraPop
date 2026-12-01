# Contributing to TerraPop

Start with the [harvest example](README.md#quick-start). Run the tests and the example that best matches the model you are changing.

```sh
cargo test --locked --offline --all-targets
cargo run --locked --offline --example settlement
```

- State the inputs, units, ownership and output of a new calculation.
- Include a boundary case and verify the corresponding mass, energy or population account.
- Describe the evidence and its limits for changes to model assumptions. Keep supplied observations, derived values and synthetic examples identifiable.
- Include the revision, toolchain and exact command when reporting a result. Use synthetic data or redistributable fixtures with clear attribution.

The [project readme](README.md) lists the available examples and model scope.
