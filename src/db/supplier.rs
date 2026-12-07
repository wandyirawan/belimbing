//! Query supplier. Identitas + status PKP + termin; tidak ada data
//! transaksi di sini.

use serde::Serialize;
use sqlx::PgExecutor;
use time::OffsetDateTime;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize)]
pub struct Supplier {
    pub id: Uuid,
    pub name: String,
    pub npwp: Option<String>,
    pub pkp: bool,
    pub term_days: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

pub async fn insert(
    exec: impl PgExecutor<'_>,
    name: &str,
    npwp: Option<&str>,
    pkp: bool,
    term_days: i32,
) -> Result<Supplier, sqlx::Error> {
    sqlx::query_as!(
        Supplier,
        r#"
        INSERT INTO supplier (name, npwp, pkp, term_days)
        VALUES ($1, $2, $3, $4)
        RETURNING id, name, npwp, pkp, term_days, created_at
        "#,
        name,
        npwp,
        pkp,
        term_days,
    )
    .fetch_one(exec)
    .await
}

pub async fn list(exec: impl PgExecutor<'_>) -> Result<Vec<Supplier>, sqlx::Error> {
    sqlx::query_as!(
        Supplier,
        r#"
        SELECT id, name, npwp, pkp, term_days, created_at
        FROM supplier
        ORDER BY lower(name)
        "#,
    )
    .fetch_all(exec)
    .await
}

pub async fn by_id(exec: impl PgExecutor<'_>, id: Uuid) -> Result<Option<Supplier>, sqlx::Error> {
    sqlx::query_as!(
        Supplier,
        r#"
        SELECT id, name, npwp, pkp, term_days, created_at
        FROM supplier
        WHERE id = $1
        "#,
        id,
    )
    .fetch_optional(exec)
    .await
}
