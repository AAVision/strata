//! Layers 2 and 3 of read-only enforcement: session startup parameters and
//! explicit `READ ONLY` transactions with `SET LOCAL` timeouts.

use secrecy::{ExposeSecret, SecretString};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions, PgRow, PgSslMode};
use sqlx::{AssertSqlSafe, Connection, PgPool, Postgres, Transaction};
use tracing::debug;

use crate::ConnectorError;
use crate::config::{ConnectionConfig, SessionLimits, SslMode};
use crate::query::{Bind, GuardedQuery};

/// Statement used to open every transaction. Fixed text, never built from input.
pub const BEGIN_READ_ONLY: &str = "BEGIN TRANSACTION ISOLATION LEVEL READ COMMITTED READ ONLY";

const APPLICATION_NAME: &str = "strata";

/// A connection pool whose sessions are read-only. The only way to run a query
/// is [`ReadOnlyPool::begin`] → [`ReadOnlyTxn`] with a [`GuardedQuery`].
#[derive(Debug, Clone)]
pub struct ReadOnlyPool {
    pool: PgPool,
    limits: SessionLimits,
}

fn ssl_mode(m: SslMode) -> PgSslMode {
    match m {
        SslMode::Disable => PgSslMode::Disable,
        SslMode::Allow => PgSslMode::Allow,
        SslMode::Prefer => PgSslMode::Prefer,
        SslMode::Require => PgSslMode::Require,
        SslMode::VerifyCa => PgSslMode::VerifyCa,
        SslMode::VerifyFull => PgSslMode::VerifyFull,
    }
}

/// Build base connection options from a config. Without a password, libpq's
/// `PGPASSWORD` and `~/.pgpass` / `PGPASSFILE` are honoured by SQLx.
pub fn base_options(cfg: &ConnectionConfig, password: Option<&SecretString>) -> PgConnectOptions {
    let mut o = PgConnectOptions::new()
        .host(&cfg.host)
        .port(cfg.port)
        .database(&cfg.dbname)
        .username(&cfg.user)
        .ssl_mode(ssl_mode(cfg.sslmode));
    if let Some(cert) = &cfg.ssl_root_cert {
        o = o.ssl_root_cert(cert);
    }
    if let Some(p) = password {
        o = o.password(p.expose_secret());
    }
    o
}

/// Apply Strata's hardening to any base options (layer 2).
pub fn harden(base: PgConnectOptions, limits: &SessionLimits) -> PgConnectOptions {
    base.application_name(APPLICATION_NAME).options([
        ("default_transaction_read_only", "on".to_string()),
        (
            "statement_timeout",
            format!("{}ms", limits.statement_timeout_ms()),
        ),
        ("lock_timeout", format!("{}ms", limits.lock_timeout_ms())),
        (
            "idle_in_transaction_session_timeout",
            format!("{}ms", limits.idle_timeout_ms()),
        ),
    ])
}

async fn verify_session(conn: &mut sqlx::PgConnection) -> Result<(), sqlx::Error> {
    let v: String = sqlx::query_scalar("SHOW default_transaction_read_only")
        .fetch_one(&mut *conn)
        .await?;
    if v != "on" {
        return Err(sqlx::Error::Configuration(
            format!("default_transaction_read_only is '{v}' after connect; refusing session")
                .into(),
        ));
    }
    Ok(())
}

impl ReadOnlyPool {
    pub async fn connect(
        cfg: &ConnectionConfig,
        password: Option<&SecretString>,
        limits: SessionLimits,
    ) -> Result<Self, ConnectorError> {
        Self::connect_with(base_options(cfg, password), limits).await
    }

    pub async fn connect_with(
        base: PgConnectOptions,
        limits: SessionLimits,
    ) -> Result<Self, ConnectorError> {
        limits.validate()?;
        let options = harden(base, &limits);
        let pool = PgPoolOptions::new()
            .max_connections(limits.max_connections)
            .min_connections(0)
            .acquire_timeout(limits.acquire_timeout)
            .test_before_acquire(true)
            .after_connect(|conn, _meta| Box::pin(async move { verify_session(conn).await }))
            .connect_with(options)
            .await?;
        Ok(Self { pool, limits })
    }

    pub fn limits(&self) -> &SessionLimits {
        &self.limits
    }

    /// Open a short read-only transaction (layer 3).
    pub async fn begin(&self) -> Result<ReadOnlyTxn, ConnectorError> {
        self.begin_inner(self.limits.statement_timeout_ms()).await
    }

    /// A read-only transaction whose statements may run longer than the
    /// session default, for deliberate full scans the user asked for (the
    /// column spider). Clamped to 1 s – 60 min; every other layer is unchanged.
    pub async fn begin_long(
        &self,
        statement_timeout: std::time::Duration,
    ) -> Result<ReadOnlyTxn, ConnectorError> {
        let ms = statement_timeout.as_millis().clamp(1_000, 3_600_000);
        self.begin_inner(ms).await
    }

    async fn begin_inner(&self, statement_timeout_ms: u128) -> Result<ReadOnlyTxn, ConnectorError> {
        let mut tx = self.pool.begin_with(BEGIN_READ_ONLY).await?;
        let set_local = format!(
            "SET LOCAL statement_timeout = '{}ms'; SET LOCAL lock_timeout = '{}ms'",
            statement_timeout_ms,
            self.limits.lock_timeout_ms()
        );
        sqlx::raw_sql(AssertSqlSafe(set_local))
            .execute(&mut *tx)
            .await?;
        let ro: String = sqlx::query_scalar("SELECT current_setting('transaction_read_only')")
            .fetch_one(&mut *tx)
            .await?;
        if ro != "on" {
            return Err(ConnectorError::NotReadOnly {
                setting: "transaction_read_only",
                value: ro,
            });
        }
        Ok(ReadOnlyTxn { tx })
    }

    pub async fn close(&self) {
        self.pool.close().await;
    }
}

/// A read-only transaction. Always ends in `ROLLBACK` (explicitly via
/// [`ReadOnlyTxn::finish`], or on drop).
#[derive(Debug)]
pub struct ReadOnlyTxn {
    tx: Transaction<'static, Postgres>,
}

fn build<'q>(q: &'q GuardedQuery) -> sqlx::query::Query<'q, Postgres, sqlx::postgres::PgArguments> {
    let mut qq = sqlx::query(AssertSqlSafe(q.sql().to_owned()));
    for b in q.binds() {
        qq = match b {
            Bind::Text(v) => qq.bind(v.clone()),
            Bind::I64(v) => qq.bind(*v),
            Bind::I32(v) => qq.bind(*v),
            Bind::F64(v) => qq.bind(*v),
            Bind::Bool(v) => qq.bind(*v),
            Bind::TextArray(v) => qq.bind(v.clone()),
        };
    }
    qq
}

impl ReadOnlyTxn {
    pub async fn fetch_all(&mut self, q: &GuardedQuery) -> Result<Vec<PgRow>, ConnectorError> {
        debug!(query_id = q.id(), "fetch_all");
        Ok(build(q).fetch_all(&mut *self.tx).await?)
    }

    pub async fn fetch_optional(
        &mut self,
        q: &GuardedQuery,
    ) -> Result<Option<PgRow>, ConnectorError> {
        debug!(query_id = q.id(), "fetch_optional");
        Ok(build(q).fetch_optional(&mut *self.tx).await?)
    }

    pub async fn fetch_one(&mut self, q: &GuardedQuery) -> Result<PgRow, ConnectorError> {
        debug!(query_id = q.id(), "fetch_one");
        Ok(build(q).fetch_one(&mut *self.tx).await?)
    }

    /// End the transaction. Always a rollback: there is never anything to commit.
    pub async fn finish(self) -> Result<(), ConnectorError> {
        self.tx.rollback().await?;
        Ok(())
    }

    /// Test-only: run SQL that bypasses the guard, to prove the server-side layers hold.
    #[cfg(test)]
    pub(crate) async fn execute_unguarded_for_test(
        &mut self,
        sql: &str,
    ) -> Result<(), ConnectorError> {
        sqlx::raw_sql(AssertSqlSafe(sql.to_owned()))
            .execute(&mut *self.tx)
            .await?;
        Ok(())
    }

    /// Ping on the underlying connection (cheap health check).
    pub async fn ping(&mut self) -> Result<(), ConnectorError> {
        self.tx.ping().await?;
        Ok(())
    }
}

/// Integration tests: need a live PostgreSQL. Run manually (see TESTING.md):
/// `STRATA_TEST_PG_URL=postgres://... cargo test -p strata-pg-connector -- --ignored`
#[cfg(test)]
mod integration {
    use std::str::FromStr;

    use sqlx::Row;

    use super::*;

    fn url() -> String {
        strata_core::env::var("TEST_PG_URL")
            .ok_or(())
            .expect("set STRATA_TEST_PG_URL to run integration tests (see TESTING.md)")
    }

    async fn pool() -> ReadOnlyPool {
        let base = PgConnectOptions::from_str(&url()).expect("valid URL");
        ReadOnlyPool::connect_with(base, SessionLimits::default())
            .await
            .expect("connect")
    }

    #[tokio::test]
    #[ignore = "needs PostgreSQL: set STRATA_TEST_PG_URL"]
    async fn session_is_read_only_with_timeouts() {
        let p = pool().await;
        let mut tx = p.begin().await.expect("begin");
        let q = GuardedQuery::new(
            "it.settings",
            "SELECT current_setting('transaction_read_only') AS tro, \
             current_setting('default_transaction_read_only') AS dtro, \
             current_setting('statement_timeout') AS st, current_setting('lock_timeout') AS lt, \
             current_setting('application_name') AS app",
        )
        .expect("guard");
        let row = tx.fetch_one(&q).await.expect("query");
        assert_eq!(row.get::<String, _>("tro"), "on");
        assert_eq!(row.get::<String, _>("dtro"), "on");
        assert_eq!(row.get::<String, _>("st"), "30s");
        assert_eq!(row.get::<String, _>("lt"), "2s");
        assert_eq!(row.get::<String, _>("app"), "strata");
        tx.finish().await.expect("rollback");
    }

    #[tokio::test]
    #[ignore = "needs PostgreSQL: set STRATA_TEST_PG_URL"]
    async fn server_rejects_writes_even_without_the_guard() {
        let p = pool().await;
        for sql in [
            "CREATE TEMP TABLE strata_should_fail (a int)",
            "CREATE TABLE strata_should_fail (a int)",
            "CREATE SEQUENCE strata_should_fail_seq",
        ] {
            let mut tx = p.begin().await.expect("begin");
            let err = tx.execute_unguarded_for_test(sql).await.expect_err(sql);
            assert!(
                matches!(err, ConnectorError::WriteRejectedByServer(_)),
                "{sql}: expected SQLSTATE 25006, got {err}"
            );
        }
    }

    #[tokio::test]
    #[ignore = "needs PostgreSQL: set STRATA_TEST_PG_URL"]
    async fn cannot_switch_transaction_to_read_write() {
        let p = pool().await;
        let mut tx = p.begin().await.expect("begin");
        let err = tx
            .execute_unguarded_for_test("SET LOCAL transaction_read_only = off")
            .await;
        assert!(
            err.is_err(),
            "switching a started read-only transaction to read-write must fail"
        );
    }

    #[tokio::test]
    #[ignore = "needs PostgreSQL: set STRATA_TEST_PG_URL"]
    async fn statement_timeout_is_enforced() {
        let base = PgConnectOptions::from_str(&url()).expect("valid URL");
        let limits = SessionLimits {
            statement_timeout: std::time::Duration::from_millis(200),
            ..SessionLimits::default()
        };
        let p = ReadOnlyPool::connect_with(base, limits)
            .await
            .expect("connect");
        let mut tx = p.begin().await.expect("begin");
        let err = tx
            .execute_unguarded_for_test("SELECT pg_sleep(2)")
            .await
            .expect_err("timeout");
        assert!(matches!(err, ConnectorError::Timeout), "got {err}");
    }
}
