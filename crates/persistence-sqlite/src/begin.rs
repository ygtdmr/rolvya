//! Cancellation-safe start of a writer transaction.
use sqlx::{Sqlite, SqlitePool, Transaction};

pub(crate) trait BeginImmediate {
    /// `BEGIN IMMEDIATE` that a dropped caller cannot leave open.
    ///
    /// SQLx 0.8.6 awaits once more after SQLite has started a custom `BEGIN` and
    /// before a [`Transaction`] exists. A future dropped there (a disconnected
    /// browser, a request timeout) would return its pooled connection with the
    /// writer lock held, and no rollback would ever be queued. The begin therefore
    /// runs in its own task: if the caller is gone, the finished transaction is
    /// dropped, which rolls it back.
    async fn begin_immediate(&self) -> Result<Transaction<'static, Sqlite>, sqlx::Error>;
}

impl BeginImmediate for SqlitePool {
    #[allow(clippy::disallowed_methods)] // The only permitted direct use.
    async fn begin_immediate(&self) -> Result<Transaction<'static, Sqlite>, sqlx::Error> {
        let pool = self.clone();
        tokio::spawn(async move { pool.begin_with("BEGIN IMMEDIATE").await })
            .await
            // Only a panic or runtime shutdown: no transaction was handed out.
            .map_err(|_| sqlx::Error::WorkerCrashed)?
    }
}
