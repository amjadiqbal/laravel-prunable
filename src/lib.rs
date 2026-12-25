//! Laravel's `Prunable` and `MassPrunable` models for
//! [Laravel Rust](https://github.com/laravel/rust-framework).
//!
//! Say on the model which rows are stale, register the model once, and `model:prune` deletes them
//! in chunks, from the command line or the scheduler:
//!
//! ```ignore
//! use laravel::db::Builder;
//! use laravel::prelude::*;
//! use laravel_prunable::{MassPrunable, Prunable};
//!
//! impl Prunable for Post {
//!     fn prunable() -> Builder<Self> {
//!         Post::query().filter(Post::archived_at.lt(laravel::now() - (30 * 24).hours()))
//!     }
//!
//!     // Runs before each post is deleted: remove its files, say.
//!     async fn pruning(&self) -> laravel::Result<()> {
//!         Ok(())
//!     }
//! }
//!
//! impl MassPrunable for LoginAttempt {
//!     fn prunable() -> Builder<Self> {
//!         LoginAttempt::query().filter(LoginAttempt::created_at.lt(laravel::now() - 24.hours()))
//!     }
//! }
//!
//! // src/app.rs
//! providers.add(PrunableServiceProvider::new(
//!     Pruner::new().model::<Post>().mass::<LoginAttempt>(),
//! ));
//!
//! // src/console/mod.rs
//! schedule.command("model:prune").daily();
//! ```
//!
//! - [`Prunable`] loads each stale row and deletes it as `post.delete()` does, so the model's
//!   `deleting` hook and core's `Deleted<Post>` event run, after [`Prunable::pruning`].
//! - [`MassPrunable`] deletes stale rows with one `DELETE ... LIMIT chunk` query at a time: much
//!   faster, but no hooks or events per row.
//! - Both dispatch [`ModelsPruned`] with the total per model.
//! - A soft-deletable model is deleted for good: Laravel Rust has no global scope, so
//!   `Model::query()` already includes trashed rows (`laravel-soft-deletes`' `only_trashed()`
//!   narrows it to them).
//!
//! `model:prune --pretend` counts what would go, and `--model`, `--except` and `--chunk` work as
//! in Laravel PHP. Without the command, call [`prune`] or [`mass_prune`] yourself.

#![cfg_attr(docsrs, feature(doc_cfg))]

mod command;
mod pruner;

use std::future::Future;

use laravel::db::Builder;
use laravel::model::Model;

pub use command::PruneCommand;
pub use pruner::{PrunableServiceProvider, Pruner, Report};

/// The chunk size `model:prune` uses unless `--chunk` says otherwise (Laravel's default).
pub const DEFAULT_CHUNK: u64 = 1000;

/// A model whose stale rows are deleted one by one, with the model's hooks and events, like
/// Laravel's `Prunable` trait.
pub trait Prunable: Model + Send + Sync + 'static {
    /// The query of rows to delete.
    fn prunable() -> Builder<Self>;

    /// Runs before each row is deleted. An error stops the prune.
    fn pruning(&self) -> impl Future<Output = laravel::Result<()>> + Send {
        async { Ok(()) }
    }
}

/// A model whose stale rows are deleted with bulk `DELETE` queries, without loading them and
/// without hooks or events, like Laravel's `MassPrunable` trait.
pub trait MassPrunable: Model + Send + Sync + 'static {
    /// The query of rows to delete.
    fn prunable() -> Builder<Self>;
}

/// Dispatched once per model after a prune that deleted rows. Listen with
/// `Event<ModelsPruned>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelsPruned {
    /// The model's name, such as `Post`.
    pub model: &'static str,
    /// The model's table, such as `posts`.
    pub table: &'static str,
    /// How many rows were deleted.
    pub count: u64,
}

/// Deletes `M`'s stale rows, `chunk` at a time, each through `pruning` and the model's own
/// delete (hooks and `Deleted` event). Returns how many rows were deleted.
///
/// # Errors
///
/// A database error, or the error of a `pruning` or `deleting` hook (the prune stops there).
///
/// # Panics
///
/// Panics when `chunk` is zero.
pub async fn prune<M: Prunable>(chunk: u64) -> laravel::Result<u64> {
    assert!(chunk > 0, "the chunk size must be at least 1");
    let mut total = 0;
    loop {
        let rows: Vec<M> = M::prunable().oldest(M::META.key).limit(chunk).get().await?;
        if rows.is_empty() {
            break;
        }
        for row in rows {
            row.pruning().await?;
            laravel::model::__delete(row).await?;
            total += 1;
        }
    }
    finish::<M>(total).await
}

/// Deletes `M`'s stale rows with `DELETE` queries of at most `chunk` rows each. Returns how many
/// rows were deleted.
///
/// # Errors
///
/// A database error.
///
/// # Panics
///
/// Panics when `chunk` is zero.
pub async fn mass_prune<M: MassPrunable>(chunk: u64) -> laravel::Result<u64> {
    assert!(chunk > 0, "the chunk size must be at least 1");
    let mut total = 0;
    loop {
        let deleted = M::prunable()
            .oldest(M::META.key)
            .limit(chunk)
            .delete()
            .await?;
        total += deleted;
        if deleted < chunk {
            break;
        }
    }
    finish::<M>(total).await
}

async fn finish<M: Model>(total: u64) -> laravel::Result<u64> {
    if total > 0 {
        laravel::event::dispatch(ModelsPruned {
            model: M::META.name,
            table: M::META.table,
            count: total,
        })
        .await?;
    }
    Ok(total)
}
