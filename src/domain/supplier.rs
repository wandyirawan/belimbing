//! Use-case supplier: identitas + status PKP + termin. Tidak ada data
//! transaksi atau stok di sini.

use sqlx::PgPool;

use crate::db::supplier::{self, Supplier};
use crate::domain::{DomainError, classify_db};

#[derive(Debug, Clone)]
pub struct NewSupplier {
    pub name: String,
    pub npwp: Option<String>,
    pub pkp: bool,
    pub term_days: i32,
}

pub async fn create(pool: &PgPool, input: NewSupplier) -> Result<Supplier, DomainError> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err(DomainError::InvalidInput("name wajib diisi".into()));
    }
    if input.term_days < 0 {
        return Err(DomainError::InvalidInput(
            "term_days tidak boleh negatif".into(),
        ));
    }
    let npwp = input
        .npwp
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    supplier::insert(pool, name, npwp, input.pkp, input.term_days)
        .await
        .map_err(classify_db)
}

pub async fn list(pool: &PgPool) -> Result<Vec<Supplier>, DomainError> {
    supplier::list(pool).await.map_err(DomainError::Database)
}
