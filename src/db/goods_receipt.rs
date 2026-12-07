//! Query goods receipt + barisnya. GR adalah dokumen append-only:
//! penerimaan aktual (partial boleh) yang menyalin SKU + harga beli saat
//! diterima. Belimbing TIDAK menulis stok — salak yang mencatat movement
//! dari event `rumman.procurement.goods_received`.

use serde::Serialize;
use sqlx::{PgExecutor, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize)]
pub struct GrHeader {
    pub id: Uuid,
    pub number: String,
    pub po_id: Uuid,
    pub supplier_id: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub received_at: OffsetDateTime,
    pub notes: Option<String>,
    pub created_by: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, Serialize)]
pub struct GrLine {
    pub id: Uuid,
    pub po_line_id: Uuid,
    pub sku: String,
    pub qty: i32,
    /// NUMERIC dikirim sebagai string (uang bukan float).
    pub unit_cost: String,
    pub location: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct GoodsReceipt {
    #[serde(flatten)]
    pub header: GrHeader,
    pub lines: Vec<GrLine>,
}

pub async fn insert_header(
    exec: impl PgExecutor<'_>,
    number: &str,
    po_id: Uuid,
    supplier_id: Uuid,
    received_at: OffsetDateTime,
    notes: Option<&str>,
    created_by: &str,
) -> Result<GrHeader, sqlx::Error> {
    sqlx::query_as!(
        GrHeader,
        r#"
        INSERT INTO goods_receipt
            (number, po_id, supplier_id, received_at, notes, created_by)
        VALUES ($1, $2, $3, $4, $5, $6)
        RETURNING id, number, po_id, supplier_id, received_at, notes,
                  created_by, created_at
        "#,
        number,
        po_id,
        supplier_id,
        received_at,
        notes,
        created_by,
    )
    .fetch_one(exec)
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_line(
    exec: impl PgExecutor<'_>,
    gr_id: Uuid,
    po_line_id: Uuid,
    sku: &str,
    qty: i32,
    unit_cost: &str,
    location: &str,
) -> Result<Uuid, sqlx::Error> {
    let row = sqlx::query!(
        r#"
        INSERT INTO goods_receipt_line
            (gr_id, po_line_id, sku, qty, unit_cost, location)
        VALUES ($1, $2, $3, $4, $5::TEXT::NUMERIC, $6)
        RETURNING id
        "#,
        gr_id,
        po_line_id,
        sku,
        qty,
        unit_cost,
        location,
    )
    .fetch_one(exec)
    .await?;
    Ok(row.id)
}

pub async fn by_id(exec: impl PgExecutor<'_>, id: Uuid) -> Result<Option<GrHeader>, sqlx::Error> {
    sqlx::query_as!(
        GrHeader,
        r#"
        SELECT id, number, po_id, supplier_id, received_at, notes,
               created_by, created_at
        FROM goods_receipt
        WHERE id = $1
        "#,
        id,
    )
    .fetch_optional(exec)
    .await
}

pub async fn lines(exec: impl PgExecutor<'_>, gr_id: Uuid) -> Result<Vec<GrLine>, sqlx::Error> {
    sqlx::query_as!(
        GrLine,
        r#"
        SELECT id, po_line_id, sku, qty, unit_cost::TEXT AS "unit_cost!", location
        FROM goods_receipt_line
        WHERE gr_id = $1
        ORDER BY sku, id
        "#,
        gr_id,
    )
    .fetch_all(exec)
    .await
}

/// Daftar GR, terbaru dulu, dengan barisnya. Filter `po_id` opsional.
pub async fn list(
    pool: &PgPool,
    po_id: Option<Uuid>,
    limit: i64,
) -> Result<Vec<GoodsReceipt>, sqlx::Error> {
    let headers = sqlx::query_as!(
        GrHeader,
        r#"
        SELECT id, number, po_id, supplier_id, received_at, notes,
               created_by, created_at
        FROM goods_receipt
        WHERE ($1::UUID IS NULL OR po_id = $1)
        ORDER BY received_at DESC, created_at DESC, id DESC
        LIMIT $2
        "#,
        po_id,
        limit,
    )
    .fetch_all(pool)
    .await?;

    let mut out = Vec::with_capacity(headers.len());
    for header in headers {
        let lines = lines(pool, header.id).await?;
        out.push(GoodsReceipt { header, lines });
    }
    Ok(out)
}

pub async fn load(pool: &PgPool, id: Uuid) -> Result<Option<GoodsReceipt>, sqlx::Error> {
    let Some(header) = by_id(pool, id).await? else {
        return Ok(None);
    };
    let lines = lines(pool, id).await?;
    Ok(Some(GoodsReceipt { header, lines }))
}
