//! `model:prune`.

use laravel::console::{Console, clap};
use laravel::container::Inject;

use crate::{DEFAULT_CHUNK, Pruner};

/// Prune stale rows of the registered prunable models.
#[derive(Debug, clap::Parser)]
#[command(name = "model:prune")]
pub struct PruneCommand {
    /// Only these models (name or table; repeat or separate with commas).
    #[arg(long, value_delimiter = ',')]
    pub model: Vec<String>,
    /// Every model except these.
    #[arg(long, value_delimiter = ',')]
    pub except: Vec<String>,
    /// Rows per chunk.
    #[arg(long, default_value_t = DEFAULT_CHUNK)]
    pub chunk: u64,
    /// Count the rows that would be pruned, without deleting them.
    #[arg(long)]
    pub pretend: bool,
}

#[laravel::console::command]
impl PruneCommand {
    async fn handle(self, pruner: Inject<Pruner>, console: &mut Console) -> laravel::Result<u8> {
        if !self.model.is_empty() && !self.except.is_empty() {
            console.error("The --model and --except options cannot be combined.");
            return Ok(2);
        }
        if self.chunk == 0 {
            console.error("--chunk must be at least 1.");
            return Ok(2);
        }
        if pruner.models().is_empty() {
            console.info("No prunable models found.");
            return Ok(0);
        }
        let reports = match pruner
            .run(&self.model, &self.except, self.chunk, self.pretend)
            .await
        {
            Ok(reports) => reports,
            Err(error) => {
                console.error(error.to_string());
                return Ok(1);
            }
        };
        for report in &reports {
            let rows = if report.count == 1 {
                "record"
            } else {
                "records"
            };
            if self.pretend {
                console.line(format!(
                    "{} [{}] {rows} will be pruned.",
                    report.count, report.model
                ));
            } else if report.count == 0 {
                console.line(format!("No prunable [{}] records found.", report.model));
            } else {
                console.line(format!(
                    "{} [{}] {rows} have been pruned.",
                    report.count, report.model
                ));
            }
        }
        Ok(0)
    }
}
