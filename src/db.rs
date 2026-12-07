//! DB primitif: pool sqlx + modul query bertipe. Aturan dependency:
//! `db` tidak boleh `use crate::api`/`crate::domain` (AGENTS.md §4); SQL
//! lewat macro `query!`/`query_as!`, cache `.sqlx/` di-commit.

pub mod goods_receipt;
pub mod outbox;
pub mod purchase_order;
pub mod supplier;

use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;

/// Pool yang langsung mencoba koneksi — dipakai startup dan `migrate`:
/// DATABASE_URL salah = mati di boot dengan pesan jelas.
pub async fn connect(url: &str) -> anyhow::Result<PgPool> {
    let pool = PgPoolOptions::new().max_connections(5).connect(url).await?;
    Ok(pool)
}

/// Pool lazy — tidak membuka koneksi sampai query pertama. Dipakai test
/// wiring (boot smoke test tanpa DB nyata). sqlx 0.9 `connect_lazy` tetap
/// bisa gagal (mis. URL tak ter-parse) — error ditegaskan di sini.
pub fn connect_lazy(url: &str) -> anyhow::Result<PgPool> {
    let pool = PgPoolOptions::new().max_connections(5).connect_lazy(url)?;
    Ok(pool)
}
