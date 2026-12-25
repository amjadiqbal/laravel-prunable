#![allow(missing_docs)]
//! Integration tests. SQLite in memory by default; set DATABASE_URL to run on PostgreSQL or MySQL
//! (then run with `--test-threads=1`, since the tests share one database).

use std::sync::atomic::{AtomicU32, Ordering};

use laravel::config::database::ConnectionConfig;
use laravel::db::{self, Builder, Values};
use laravel::event;
use laravel::model::{Deleted, Hooks, model};
use laravel::testing::prelude::*;
use laravel_prunable::{
    MassPrunable, ModelsPruned, Prunable, PrunableServiceProvider, Pruner, mass_prune, prune,
};

static PRUNING_CALLS: AtomicU32 = AtomicU32::new(0);

fn pruner() -> Pruner {
    Pruner::new().model::<Post>().mass::<LoginAttempt>()
}

fn app() -> Application {
    let url = std::env::var("DATABASE_URL").unwrap_or_else(|_| "sqlite::memory:".into());
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_config(move |config, _| {
            config.database.default = "app".into();
            config
                .database
                .add_connection("app", ConnectionConfig::new(url.clone()));
        })
        .with_providers(|providers| {
            providers.add(PrunableServiceProvider::new(pruner()));
        })
        .create()
}

#[model(hooks)]
pub struct Post {
    pub id: i64,
    pub archived: bool,
    pub locked: bool,
}

impl Hooks for Post {
    async fn deleting(&self) -> laravel::Result<()> {
        laravel::abort_if(self.locked, 409)
    }
}

impl Prunable for Post {
    fn prunable() -> Builder<Self> {
        Post::query().filter(Post::archived.eq(true))
    }

    async fn pruning(&self) -> laravel::Result<()> {
        PRUNING_CALLS.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

#[model]
pub struct LoginAttempt {
    pub id: i64,
    pub stale: bool,
}

impl MassPrunable for LoginAttempt {
    fn prunable() -> Builder<Self> {
        LoginAttempt::query().filter(LoginAttempt::stale.eq(true))
    }
}

/// `posts`: ids 1..=7, 1..=5 archived, none locked unless `locked` is set.
/// `login_attempts`: ids 1..=25, the first 23 stale.
async fn seed(locked: Option<i64>) -> laravel::Result<()> {
    let connection = db::default_connection()?;
    for table in ["posts", "login_attempts"] {
        connection.schema().drop_if_exists(table).await?;
    }
    connection
        .schema()
        .create("posts", |t| {
            t.id();
            t.boolean("archived").default(false);
            t.boolean("locked").default(false);
        })
        .await?;
    connection
        .schema()
        .create("login_attempts", |t| {
            t.id();
            t.boolean("stale").default(false);
        })
        .await?;
    let posts = (1..=7_i64)
        .map(|id| {
            Values::new()
                .set("id", id)
                .set("archived", id <= 5)
                .set("locked", Some(id) == locked)
        })
        .collect::<Vec<_>>();
    db::table("posts").insert(posts).await?;
    let attempts = (1..=25_i64)
        .map(|id| Values::new().set("id", id).set("stale", id <= 23))
        .collect::<Vec<_>>();
    db::table("login_attempts").insert(attempts).await?;
    Ok(())
}

#[laravel::test(app = app)]
async fn prune_deletes_row_by_row_with_hooks_and_events(app: Application) -> laravel::Result<()> {
    app.scope(async || {
        seed(None).await?;
        let events = event::fake();
        let before = PRUNING_CALLS.load(Ordering::SeqCst);

        assert_eq!(prune::<Post>(2).await?, 5);
        // Other tests prune posts in parallel, so the shared counter only has a floor.
        assert!(PRUNING_CALLS.load(Ordering::SeqCst) - before >= 5);
        assert_eq!(Post::query().count().await?, 2);
        events.assert_dispatched_times::<Deleted<Post>>(5);
        events.assert_dispatched_where::<ModelsPruned>(|e| {
            e.model == "Post" && e.table == "posts" && e.count == 5
        });

        // Nothing left: no event.
        assert_eq!(prune::<Post>(2).await?, 0);
        events.assert_dispatched_times::<ModelsPruned>(1);
        Ok(())
    })
    .await
}

#[laravel::test(app = app)]
async fn a_hook_error_stops_the_prune(app: Application) -> laravel::Result<()> {
    app.scope(async || {
        seed(Some(3)).await?;
        assert!(prune::<Post>(10).await.is_err());
        // Ids 1 and 2 went first (oldest key first), then 3 refused.
        assert_eq!(Post::query().count().await?, 5);
        Ok(())
    })
    .await
}

#[laravel::test(app = app)]
async fn mass_prune_deletes_in_bounded_chunks(app: Application) -> laravel::Result<()> {
    app.scope(async || {
        seed(None).await?;
        let events = event::fake();
        assert_eq!(mass_prune::<LoginAttempt>(10).await?, 23);
        assert_eq!(LoginAttempt::query().count().await?, 2);
        events.assert_dispatched_where::<ModelsPruned>(|e| {
            e.model == "LoginAttempt" && e.count == 23
        });
        // Exactly a multiple of the chunk.
        seed(None).await?;
        assert_eq!(mass_prune::<LoginAttempt>(23).await?, 23);
        Ok(())
    })
    .await
}

#[laravel::test(app = app)]
async fn pruner_filters_by_model_or_table(app: Application) -> laravel::Result<()> {
    app.scope(async || {
        seed(None).await?;
        let pruner = pruner();
        assert_eq!(pruner.models(), ["Post", "LoginAttempt"]);

        let pretend = pruner.run(&[], &[], 1000, true).await?;
        assert_eq!(pretend.iter().map(|r| r.count).collect::<Vec<_>>(), [5, 23]);
        assert_eq!(Post::query().count().await?, 7, "pretend deletes nothing");

        let only = pruner
            .run(&["login_attempts".into()], &[], 1000, false)
            .await?;
        assert_eq!(only.len(), 1);
        assert!(only[0].mass);
        assert_eq!(Post::query().count().await?, 7);

        let except = pruner
            .run(&[], &["app::models::LoginAttempt".into()], 1000, false)
            .await?;
        assert_eq!(except.len(), 1);
        assert_eq!(except[0].model, "Post");
        assert_eq!(Post::query().count().await?, 2);

        assert!(
            pruner
                .run(&["Comment".into()], &[], 1000, false)
                .await
                .is_err()
        );
        Ok(())
    })
    .await
}

#[laravel::test(app = app)]
async fn model_prune_command(app: Application) -> laravel::Result<()> {
    app.scope(async || seed(None).await).await?;

    app.command("model:prune --pretend")
        .await
        .assert_successful()
        .assert_output_contains("5 [Post] records will be pruned.")
        .assert_output_contains("23 [LoginAttempt] records will be pruned.");

    app.command("model:prune --model=Post --chunk=2")
        .await
        .assert_successful()
        .assert_output_contains("5 [Post] records have been pruned.")
        .assert_output_missing("LoginAttempt");

    app.command("model:prune")
        .await
        .assert_successful()
        .assert_output_contains("No prunable [Post] records found.")
        .assert_output_contains("23 [LoginAttempt] records have been pruned.");

    app.command("model:prune --model=Post --except=LoginAttempt")
        .await
        .assert_exit_code(2);
    app.command("model:prune --model=Nope")
        .await
        .assert_failed();

    app.scope(async || {
        assert_eq!(Post::query().count().await?, 2);
        assert_eq!(LoginAttempt::query().count().await?, 2);
        Ok(())
    })
    .await
}
