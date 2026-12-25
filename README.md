# laravel-prunable

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/amjadiqbal/laravel-prunable/main/art/banner-dark.png">
  <img alt="laravel-prunable: a herbarium sheet where stale leaves fall below the prunable() cut line" src="https://raw.githubusercontent.com/amjadiqbal/laravel-prunable/main/art/banner-light.png">
</picture>

Laravel's **Prunable** and **MassPrunable** models, and `model:prune`, for
[Laravel Rust](https://github.com/laravel/rust-framework).

[![crates.io](https://img.shields.io/crates/v/laravel-prunable.svg)](https://crates.io/crates/laravel-prunable)
[![docs.rs](https://docs.rs/laravel-prunable/badge.svg)](https://docs.rs/laravel-prunable)

Every app collects rows that should expire: login attempts, old notifications, archived drafts,
audit entries past their retention. Laravel PHP lets the model say which rows are stale and runs
one `model:prune` command for all of them. Laravel Rust 0.5 has no equivalent
([#705](https://github.com/laravel/rust-framework/issues/705) asked; the PR, #726, was closed
unmerged), so each project hand-writes its own cleanup command. This crate is that feature.

## Install

```sh
cargo add laravel-prunable
```

## Use

Say which rows are stale:

```rust
use laravel::db::Builder;
use laravel::prelude::*;
use laravel_prunable::{MassPrunable, Prunable};

impl Prunable for Post {
    fn prunable() -> Builder<Self> {
        Post::query().filter(Post::archived_at.lt(laravel::now() - (30 * 24).hours()))
    }

    // Optional: runs before each post is deleted (remove its files, say).
    async fn pruning(&self) -> laravel::Result<()> {
        Ok(())
    }
}

impl MassPrunable for LoginAttempt {
    fn prunable() -> Builder<Self> {
        LoginAttempt::query().filter(LoginAttempt::created_at.lt(laravel::now() - 24.hours()))
    }
}
```

Register the models once (Rust has no class discovery, so the list is explicit):

```rust
// src/app.rs
use laravel_prunable::{PrunableServiceProvider, Pruner};

.with_providers(|providers| {
    providers.add(PrunableServiceProvider::new(
        Pruner::new().model::<Post>().mass::<LoginAttempt>(),
    ));
})
```

Schedule it:

```rust
// src/console/mod.rs
schedule.command("model:prune").daily();
```

## `Prunable` or `MassPrunable`?

| | `Prunable` | `MassPrunable` |
|---|---|---|
| How | Loads each stale row, runs `pruning()`, then deletes it as `post.delete()` does | `DELETE ... ORDER BY id LIMIT chunk`, repeated until nothing is left |
| Model hooks (`deleting`) and `Deleted<M>` | Yes | No |
| Speed | One query per row | One query per chunk |
| Use for | Rows with files, side effects or a veto | Logs, attempts, tokens |

Both dispatch `ModelsPruned { model, table, count }` once per model when rows were deleted. A hook
error stops the prune and is returned.

Soft-deletable models (with [`laravel-soft-deletes`](https://crates.io/crates/laravel-soft-deletes))
are deleted for good, as in Laravel PHP. To prune only trashed rows, start from
`Post::only_trashed()`.

## The command

```sh
laravel model:prune                       # every registered model
laravel model:prune --model=Post,posts    # by name or table
laravel model:prune --except=LoginAttempt
laravel model:prune --chunk=500           # rows per chunk (default 1000)
laravel model:prune --pretend             # count, delete nothing
```

```
5 [Post] records have been pruned.
No prunable [LoginAttempt] records found.
```

`--model` and `--except` can't be combined; an unknown name fails with exit code 1.

Without the command, call `laravel_prunable::prune::<Post>(1000)` or
`mass_prune::<LoginAttempt>(1000)`, or `Pruner::run(..)` for the whole list.

## Compatibility

| laravel-prunable | Laravel Rust | MSRV | Databases |
|---|---|---|---|
| 0.1 | 0.5 | 1.99 | PostgreSQL, MySQL, MariaDB, SQLite |

Not affiliated with Laravel. MIT licence.
