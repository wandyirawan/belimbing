//! Use-case procurement. Aturan dependency: `api/` → `domain/` → `db/`.
//!
//! Semua perubahan dokumen yang memicu event menulis dokumen + baris
//! `event_outbox` di SATU transaksi. Validasi qty penerimaan dilakukan di
//! sini, di dalam transaksi yang mengunci baris PO (`SELECT ... FOR UPDATE`).

pub mod goods_receipt;
pub mod purchase_order;
pub mod supplier;

use time::OffsetDateTime;
use time::macros::format_description;
use uuid::Uuid;

/// Error domain → diterjemahkan `api::ApiError` jadi `{"detail": ...}`.
#[derive(Debug)]
pub enum DomainError {
    /// Input tidak valid (qty ≤ 0, sku bukan slug, uang bukan desimal…).
    InvalidInput(String),
    /// Dokumen tidak ditemukan.
    NotFound { entity: &'static str, id: Uuid },
    /// Transisi status tidak sah (mis. approve PO yang sudah cancelled).
    Conflict(String),
    /// Qty penerimaan melebihi sisa PO — DITOLAK, bukan dikoreksi diam-diam.
    OverReceipt {
        sku: String,
        requested: i32,
        remaining: i64,
    },
    /// Error DB lain diteruskan apa adanya.
    Database(sqlx::Error),
}

impl std::fmt::Display for DomainError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidInput(msg) => write!(f, "input tidak valid: {msg}"),
            Self::NotFound { entity, id } => write!(f, "{entity} {id} tidak ditemukan"),
            Self::Conflict(msg) => write!(f, "konflik: {msg}"),
            Self::OverReceipt {
                sku,
                requested,
                remaining,
            } => write!(
                f,
                "qty melebihi sisa PO untuk sku {sku}: minta {requested}, sisa {remaining}"
            ),
            Self::Database(e) => write!(f, "db: {e}"),
        }
    }
}

impl std::error::Error for DomainError {}

impl From<sqlx::Error> for DomainError {
    fn from(e: sqlx::Error) -> Self {
        Self::Database(e)
    }
}

/// Terjemahkan pelanggaran unique (23505) jadi 409 yang jelas; sisanya
/// diteruskan supaya tidak membocorkan detail DB ke klien.
pub fn classify_db(err: sqlx::Error) -> DomainError {
    if err
        .as_database_error()
        .is_some_and(|db| db.code().is_some_and(|c| c == "23505"))
    {
        return DomainError::Conflict("nama supplier atau nomor dokumen sudah dipakai".into());
    }
    DomainError::Database(err)
}

/// Normalisasi + validasi SKU: trim, lowercase, slug `[a-z0-9]` dengan
/// pemisah `-` tunggal. CHECK tabel DB menegakkan yang sama; domain menolak
/// lebih dulu supaya pesan errornya enak dibaca.
///
/// Keberadaan SKU di katalog granate TIDAK divalidasi di fase ini — belum
/// ada cache katalog (lihat AGENTS.md keputusan terbuka).
pub fn normalize_sku(sku: &str) -> Result<String, DomainError> {
    let sku = sku.trim().to_lowercase();
    let sah = !sku.is_empty()
        && !sku.starts_with('-')
        && !sku.ends_with('-')
        && sku
            .split('-')
            .all(|segmen| !segmen.is_empty() && segmen.bytes().all(|b| b.is_ascii_alphanumeric()));
    if sah {
        Ok(sku)
    } else {
        Err(DomainError::InvalidInput(format!(
            "sku bukan slug lowercase valid: {sku:?}"
        )))
    }
}

/// Validasi harga beli: desimal non-negatif, maksimal 2 angka di belakang
/// koma. Dikembalikan sebagai string supaya DB yang menormalkan NUMERIC —
/// uang tidak pernah melewati float.
pub fn validate_money(raw: &str) -> Result<String, DomainError> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err(DomainError::InvalidInput("unit_cost wajib diisi".into()));
    }
    let mut parts = raw.split('.');
    let int = parts.next().unwrap_or_default();
    let frac = parts.next();
    if parts.next().is_some() {
        return Err(DomainError::InvalidInput(format!(
            "unit_cost bukan desimal valid: {raw:?}"
        )));
    }
    let int_ok = !int.is_empty() && int.bytes().all(|b| b.is_ascii_digit());
    let frac_ok = match frac {
        None => true,
        Some(f) => !f.is_empty() && f.len() <= 2 && f.bytes().all(|b| b.is_ascii_digit()),
    };
    if int_ok && frac_ok {
        Ok(raw.to_string())
    } else {
        Err(DomainError::InvalidInput(format!(
            "unit_cost bukan desimal non-negatif maks 2 desimal: {raw:?}"
        )))
    }
}

/// Nomor dokumen otomatis: `<PREFIX>-<YYYYMMDD>-<6 hex>`.
pub fn generate_number(prefix: &str) -> String {
    let date = OffsetDateTime::now_utc()
        .format(format_description!("[year][month][day]"))
        .unwrap_or_default();
    // Ambil 6 hex TERAKHIR: pada uuid v7, 48 bit pertama adalah timestamp
    // (konstan selama ~4,6 jam), jadi prefix akan kembar untuk dokumen yang
    // dibuat berdekatan. Bagian akhir berisi bit acak.
    let id = Uuid::now_v7().simple().to_string();
    let suffix = &id[id.len() - 6..];
    format!("{prefix}-{date}-{}", suffix.to_uppercase())
}

/// Nomor dari klien (opsional): trim, kosong = generate.
pub fn resolve_number(prefix: &str, raw: Option<&str>) -> String {
    match raw.map(str::trim) {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => generate_number(prefix),
    }
}

/// Status PO yang sah (harus sama dengan CHECK di migrasi).
pub const PO_STATUSES: [&str; 4] = ["draft", "approved", "closed", "cancelled"];

pub fn validate_po_status(status: &str) -> Result<(), DomainError> {
    if PO_STATUSES.contains(&status) {
        Ok(())
    } else {
        Err(DomainError::InvalidInput(format!(
            "status tidak dikenal: {status:?} (pilih: {})",
            PO_STATUSES.join(", ")
        )))
    }
}
