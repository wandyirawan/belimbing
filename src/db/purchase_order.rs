//! Query purchase order + barisnya. Dokumen append-only: satu-satunya
//! UPDATE adalah transisi status draft → approved. Harga beli hidup di
//! baris PO (`unit_cost`), bukan master produk.

use serde::Serialize;
use sqlx::{PgExecutor, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize)]
pub struct PoHeader {
    pub id: Uuid,
    pub number: String,
    pub supplier_id: Uuid,
    pub status: String,
    pub notes: Option<String>,
    pub created_by: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub approved_at: Option<OffsetDateTime>,
}

/// Baris PO + akumulasi penerimaan (dihitung dari `goods_receipt_line`).
/// `remaining_qty` adalah sumber validasi GR — bukan kolom tersimpan.
#[derive(Debug, Clone, Serialize)]
pub struct PoLine {
    pub id: Uuid,
    pub line_no: i32,
    pub sku: String,
    pub qty: i32,
    /// NUMERIC dikirim sebagai string (uang bukan float).
    pub unit_cost: String,
    pub location: Option<String>,
    pub received_qty: i64,
    pub remaining_qty: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PurchaseOrder {
    #[serde(flatten)]
    pub header: PoHeader,
    pub lines: Vec<PoLine>,
}

pub async fn insert_header(
    exec: impl PgExecutor<'_>,
    number: &str,
    supplier_id: Uuid,
    notes: Option<&str>,
    created_by: &str,
) -> Result<PoHeader, sqlx::Error> {
    sqlx::query_as!(
        PoHeader,
        r#"
        INSERT INTO purchase_order (number, supplier_id, notes, created_by)
        VALUES ($1, $2, $3, $4)
        RETURNING id, number, supplier_id, status, notes, created_by,
                  created_at, approved_at
        "#,
        number,
        supplier_id,
        notes,
        created_by,
    )
    .fetch_one(exec)
    .await
}

pub async fn insert_line(
    exec: impl PgExecutor<'_>,
    po_id: Uuid,
    line_no: i32,
    sku: &str,
    qty: i32,
    unit_cost: &str,
    location: Option<&str>,
) -> Result<Uuid, sqlx::Error> {
    let row = sqlx::query!(
        r#"
        INSERT INTO purchase_order_line (po_id, line_no, sku, qty, unit_cost, location)
        VALUES ($1, $2, $3, $4, $5::TEXT::NUMERIC, $6)
        RETURNING id
        "#,
        po_id,
        line_no,
        sku,
        qty,
        unit_cost,
        location,
    )
    .fetch_one(exec)
    .await?;
    Ok(row.id)
}

/// Kunci baris PO untuk validasi penerimaan (anti double-receive).
/// `FOR UPDATE` menahan GR lain pada PO yang sama sampai tx selesai.
pub async fn lock_by_id(
    exec: impl PgExecutor<'_>,
    id: Uuid,
) -> Result<Option<PoHeader>, sqlx::Error> {
    sqlx::query_as!(
        PoHeader,
        r#"
        SELECT id, number, supplier_id, status, notes, created_by,
               created_at, approved_at
        FROM purchase_order
        WHERE id = $1
        FOR UPDATE
        "#,
        id,
    )
    .fetch_optional(exec)
    .await
}

pub async fn by_id(exec: impl PgExecutor<'_>, id: Uuid) -> Result<Option<PoHeader>, sqlx::Error> {
    sqlx::query_as!(
        PoHeader,
        r#"
        SELECT id, number, supplier_id, status, notes, created_by,
               created_at, approved_at
        FROM purchase_order
        WHERE id = $1
        "#,
        id,
    )
    .fetch_optional(exec)
    .await
}

/// Transisi draft → approved. `WHERE status = 'draft'` membuat approve
/// kedua kali tidak menghasilkan baris (idempotent di domain).
pub async fn approve(exec: impl PgExecutor<'_>, id: Uuid) -> Result<Option<PoHeader>, sqlx::Error> {
    sqlx::query_as!(
        PoHeader,
        r#"
        UPDATE purchase_order
        SET status = 'approved', approved_at = now()
        WHERE id = $1 AND status = 'draft'
        RETURNING id, number, supplier_id, status, notes, created_by,
                  created_at, approved_at
        "#,
        id,
    )
    .fetch_optional(exec)
    .await
}

pub async fn lines(exec: impl PgExecutor<'_>, po_id: Uuid) -> Result<Vec<PoLine>, sqlx::Error> {
    sqlx::query_as!(
        PoLine,
        r#"
        SELECT l.id,
               l.line_no,
               l.sku,
               l.qty,
               l.unit_cost::TEXT AS "unit_cost!",
               l.location,
               COALESCE(r.received, 0)::BIGINT AS "received_qty!",
               (l.qty - COALESCE(r.received, 0))::BIGINT AS "remaining_qty!"
        FROM purchase_order_line l
        LEFT JOIN (
            SELECT po_line_id, SUM(qty) AS received
            FROM goods_receipt_line
            GROUP BY po_line_id
        ) r ON r.po_line_id = l.id
        WHERE l.po_id = $1
        ORDER BY l.line_no
        "#,
        po_id,
    )
    .fetch_all(exec)
    .await
}

/// Daftar PO (opsional filter status), terbaru dulu, dengan barisnya.
pub async fn list(pool: &PgPool, status: Option<&str>) -> Result<Vec<PurchaseOrder>, sqlx::Error> {
    let headers = sqlx::query_as!(
        PoHeader,
        r#"
        SELECT id, number, supplier_id, status, notes, created_by,
               created_at, approved_at
        FROM purchase_order
        WHERE ($1::TEXT IS NULL OR status = $1)
        ORDER BY created_at DESC, id DESC
        "#,
        status,
    )
    .fetch_all(pool)
    .await?;

    let mut out = Vec::with_capacity(headers.len());
    for header in headers {
        let lines = lines(pool, header.id).await?;
        out.push(PurchaseOrder { header, lines });
    }
    Ok(out)
}

/// Muat satu PO + barisnya (dipakai response API).
pub async fn load(pool: &PgPool, id: Uuid) -> Result<Option<PurchaseOrder>, sqlx::Error> {
    let Some(header) = by_id(pool, id).await? else {
        return Ok(None);
    };
    let lines = lines(pool, id).await?;
    Ok(Some(PurchaseOrder { header, lines }))
}
