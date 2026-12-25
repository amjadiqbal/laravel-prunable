//! The list of prunable models, and the provider that registers it with `model:prune`.

use std::fmt;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;

use crate::{MassPrunable, Prunable, PruneCommand, mass_prune, prune};

type PruneFn = fn(u64) -> BoxFuture<'static, laravel::Result<u64>>;
type CountFn = fn() -> BoxFuture<'static, laravel::Result<u64>>;

#[derive(Clone)]
struct Entry {
    name: &'static str,
    table: &'static str,
    mass: bool,
    prune: PruneFn,
    count: CountFn,
}

/// The models `model:prune` prunes, in the order they were added.
///
/// ```ignore
/// let pruner = Pruner::new().model::<Post>().mass::<LoginAttempt>();
/// ```
#[derive(Clone, Default)]
#[must_use]
pub struct Pruner {
    entries: Arc<Vec<Entry>>,
}

/// What one model's prune did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    /// The model's name, such as `Post`.
    pub model: &'static str,
    /// The model's table.
    pub table: &'static str,
    /// Whether it was pruned with bulk deletes.
    pub mass: bool,
    /// Rows deleted, or with `pretend`, rows that would be deleted.
    pub count: u64,
}

impl Pruner {
    /// An empty list.
    pub fn new() -> Self {
        Self::default()
    }

    /// Prune `M` row by row ([`Prunable`]).
    pub fn model<M: Prunable>(self) -> Self {
        self.push(Entry {
            name: M::META.name,
            table: M::META.table,
            mass: false,
            prune: |chunk| Box::pin(prune::<M>(chunk)),
            count: || Box::pin(M::prunable().count()),
        })
    }

    /// Prune `M` with bulk deletes ([`MassPrunable`]).
    pub fn mass<M: MassPrunable>(self) -> Self {
        self.push(Entry {
            name: M::META.name,
            table: M::META.table,
            mass: true,
            prune: |chunk| Box::pin(mass_prune::<M>(chunk)),
            count: || Box::pin(M::prunable().count()),
        })
    }

    fn push(mut self, entry: Entry) -> Self {
        let entries = Arc::make_mut(&mut self.entries);
        entries.retain(|e| e.name != entry.name || e.table != entry.table);
        entries.push(entry);
        self
    }

    /// The registered models' names.
    #[must_use]
    pub fn models(&self) -> Vec<&'static str> {
        self.entries.iter().map(|e| e.name).collect()
    }

    /// Prune the models `only` names (all when empty), minus those `except` names. Names match a
    /// model's name or its table, ignoring case. With `pretend`, nothing is deleted and each
    /// report counts the rows that would be.
    ///
    /// # Errors
    ///
    /// A name in `only` or `except` that no registered model has, a database error, or a hook's.
    pub async fn run(
        &self,
        only: &[String],
        except: &[String],
        chunk: u64,
        pretend: bool,
    ) -> laravel::Result<Vec<Report>> {
        for name in only.iter().chain(except) {
            if !self.entries.iter().any(|e| matches(e, name)) {
                return Err(laravel::Error::msg(format!(
                    "no prunable model is named `{name}` (registered: {})",
                    self.models().join(", ")
                )));
            }
        }
        let mut reports = Vec::new();
        for entry in self.entries.iter() {
            if !only.is_empty() && !only.iter().any(|n| matches(entry, n)) {
                continue;
            }
            if except.iter().any(|n| matches(entry, n)) {
                continue;
            }
            let count = if pretend {
                (entry.count)().await?
            } else {
                (entry.prune)(chunk).await?
            };
            reports.push(Report {
                model: entry.name,
                table: entry.table,
                mass: entry.mass,
                count,
            });
        }
        Ok(reports)
    }
}

fn matches(entry: &Entry, name: &str) -> bool {
    let name = name.trim();
    let short = name.rsplit("::").next().unwrap_or(name);
    entry.name.eq_ignore_ascii_case(short) || entry.table.eq_ignore_ascii_case(name)
}

impl fmt::Debug for Pruner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.models()).finish()
    }
}

/// Registers a [`Pruner`] and the `model:prune` command.
///
/// ```ignore
/// providers.add(PrunableServiceProvider::new(Pruner::new().model::<Post>()));
/// ```
#[derive(Clone, Debug)]
pub struct PrunableServiceProvider {
    pruner: Pruner,
}

impl PrunableServiceProvider {
    /// A provider for these models.
    #[must_use]
    pub fn new(pruner: Pruner) -> Self {
        Self { pruner }
    }
}

impl ServiceProvider for PrunableServiceProvider {
    fn register(&self, app: &mut Registrar) {
        app.instance(self.pruner.clone());
        app.commands().add::<PruneCommand>();
    }
}
