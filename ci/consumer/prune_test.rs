// A fresh laravel/rust app's test of the packaged crate: a model of its own, the provider, and
// `model:prune` run as a command.
use laravel::db::{self, Builder, Values};
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel_prunable::{MassPrunable, Prunable, PrunableServiceProvider, Pruner};

#[model]
pub struct AuditEntry {
    pub id: i64,
    pub expired: bool,
}

impl Prunable for AuditEntry {
    fn prunable() -> Builder<Self> {
        AuditEntry::query().filter(AuditEntry::expired.eq(true))
    }
}

#[model]
pub struct PageView {
    pub id: i64,
    pub expired: bool,
}

impl MassPrunable for PageView {
    fn prunable() -> Builder<Self> {
        PageView::query().filter(PageView::expired.eq(true))
    }
}

#[tokio::test]
async fn a_fresh_app_prunes_with_the_command() -> laravel::Result<()> {
    let app = app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(PrunableServiceProvider::new(
                Pruner::new().model::<AuditEntry>().mass::<PageView>(),
            ));
        })
        .create();
    app.scope(async || {
        let connection = db::default_connection()?;
        for table in ["audit_entries", "page_views"] {
            connection.schema().drop_if_exists(table).await?;
            connection
                .schema()
                .create(table, |t| {
                    t.id();
                    t.boolean("expired").default(false);
                })
                .await?;
            let rows = (1..=12_i64)
                .map(|id| Values::new().set("id", id).set("expired", id % 3 != 0))
                .collect::<Vec<_>>();
            db::table(table).insert(rows).await?;
        }
        Ok::<_, laravel::Error>(())
    })
    .await?;

    app.command("model:prune --pretend")
        .await
        .assert_successful()
        .assert_output_contains("8 [AuditEntry] records will be pruned.");
    app.command("model:prune --chunk=3")
        .await
        .assert_successful()
        .assert_output_contains("8 [AuditEntry] records have been pruned.")
        .assert_output_contains("8 [PageView] records have been pruned.");

    app.scope(async || {
        assert_eq!(AuditEntry::query().count().await?, 4);
        assert_eq!(PageView::query().count().await?, 4);
        Ok(())
    })
    .await
}
