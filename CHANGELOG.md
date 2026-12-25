# Changelog

## 0.1.0 — 2026-12-25

First release, for Laravel Rust 0.5.

- `Prunable` (row by row: `pruning()` hook, the model's `deleting` hook and `Deleted<M>` event) and `MassPrunable` (bulk `DELETE ... LIMIT chunk`).
- `prune::<M>(chunk)` and `mass_prune::<M>(chunk)`; `ModelsPruned` event per model.
- `Pruner` registry and `PrunableServiceProvider`.
- `model:prune` with `--model`, `--except`, `--chunk` and `--pretend`, with Laravel's output.
