# TerraPop

**From seed to settlement.**

TerraPop is a dependency-free Rust library for simulating agriculture, food systems and population. It connects decisions in fields, pantries and households through explicit inputs and outputs.

**Research preview** · Rust 2024 · Offline examples

[Quick start](#quick-start) · [Examples](#examples) · [Model boundaries](#model-boundaries) · [Scientific references](docs/references.md) · [Contributing](CONTRIBUTING.md)

## Follow the food

```mermaid
flowchart LR
    A["Seed reserve"] --> B["Sow and grow"]
    B --> C["Harvest"]
    C --> D["Store and process"]
    D --> E["Serve meals"]
    E --> F["Close household accounts"]
    C --> A
```

A harvested kilogram can become next season’s seed, a meal or a loss. TerraPop exposes those outcomes so a simulation can account for each one. The host supplies the stocks, time boundaries and parameters, then applies the returned decisions.

## Quick start

```sh
git clone https://github.com/Craffo/TerraPop.git
cd TerraPop
cargo run --locked --offline --example harvest
```

The example splits a synthetic 96 kg batch. It records **12 kg** of handling loss, reserves **12 kg** of seed, stores **64 kg** of food and reports **8 kg** of overflow.

```rust
use terrapop::{HarvestInput, allocate_harvest};

let allocation = allocate_harvest(HarvestInput {
    cleaned_kg: 96.0,
    loss_fraction: 0.125,
    seed_needed_kg: 12.0,
    food_room_kg: 64.0,
})
.expect("valid harvest inputs");

assert_eq!(allocation.reserved_seed_kg, 12.0);
assert_eq!(allocation.stored_food_kg, 64.0);
```

## Examples

| Example | What it shows |
| --- | --- |
| [`settlement`](examples/settlement.rs) | Compare a normal season, a seed shortage and an interruption to harvest labour from the same opening inventory. |
| [`canopy_season`](examples/canopy_season.rs) | Follow two synthetic harvests through dated seed, crop growth, irrigation, storage and household meals. |
| [`seed_to_canopy`](examples/seed_to_canopy.rs) | Trace a seed debit into crop establishment and early canopy growth. |
| [`carrying_capacity`](examples/carrying_capacity.rs) | Compare household supply across local production, opening reserves and delivered imports. |
| [`demography`](examples/demography.rs) | Advance a population by age using supplied mortality, fertility and migration assumptions. |

Run any example with `cargo run --locked --offline --example NAME`.

## Model boundaries

| Area | In the core |
| --- | --- |
| Fields | Sowing, establishment, phenology, canopy, soil and water, reaping and seed retention |
| Food | Milling, baking, storage, spoilage, freight, rations and household coverage |
| Population | Age-structured demography, transfers and supply-dependent capacity comparisons |
| Supporting systems | Labour, energy, irrigation, livestock, manure and trade |

Examples use synthetic inputs to demonstrate accounting and model behavior. Real-world applications need a documented parameter set and evaluation for the intended crop, region and management conditions. This preview distributes the Rust core and selected examples.

## Verify locally

```sh
cargo test --locked --offline --all-targets
cargo doc --locked --offline --no-deps
```

Verified with Rust 1.100.1. Cargo registry publication is disabled. A project reuse license has yet to be selected.
