//! Use-case goods receipt: terima barang dari PO yang sudah approved.
//!
//! Partial receipt boleh. Validasi qty ≤ sisa PO dilakukan DI DALAM
//! transaksi setelah `SELECT ... FOR UPDATE` pada baris PO — dua GR
//! bersamaan pada PO yang sama diserialisasi, jadi qty tidak bisa
//! diterima dobel. Qty lebih = ditolak 400, bukan dikoreksi diam-diam.

use std::collections::HashMap;

use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::db::goods_receipt::{self as gr, GoodsReceipt};
use crate::db::purchase_order::{self as po, PoLine};
use crate::db::supplier;
use crate::domain::{DomainError, classify_db, resolve_number};
use crate::events::{self, GoodsReceived, GoodsReceivedLine, SupplierRef};

#[derive(Debug, Clone)]
pub struct NewGrLine {
    /// Baris PO yang diterima — sumber sku + harga beli.
    pub po_line_id: Uuid,
    pub qty: i32,
    /// Lokasi terima; kosong = pakai `location` baris PO (kalau ada).
    pub location: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NewGoodsReceipt {
    pub po_id: Uuid,
    pub number: Option<String>,
    pub received_at: Option<OffsetDateTime>,
    pub notes: Option<String>,
    pub lines: Vec<NewGrLine>,
    pub created_by: String,
}

pub async fn create(pool: &PgPool, input: NewGoodsReceipt) -> Result<GoodsReceipt, DomainError> {
    let created_by = input.created_by.trim();
    if created_by.is_empty() {
        return Err(DomainError::InvalidInput("created_by wajib diisi".into()));
    }
    if input.lines.is_empty() {
        return Err(DomainError::InvalidInput(
            "GR minimal punya satu baris".into(),
        ));
    }

    // Tolak baris ganda untuk PO line yang sama: kalau dibiarkan, validasi
    // sisa per baris jadi ambigu.
    let mut seen = std::collections::HashSet::new();
    for line in &input.lines {
        if !seen.insert(line.po_line_id) {
            return Err(DomainError::InvalidInput(format!(
                "po_line_id {} muncul lebih dari sekali di GR",
                line.po_line_id
            )));
        }
    }

    let number = resolve_number("GR", input.number.as_deref());
    let received_at = input.received_at.unwrap_or_else(OffsetDateTime::now_utc);
    let notes = input
        .notes
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let mut tx = pool.begin().await?;

    // Kunci PO: GR lain pada PO yang sama menunggu di sini sampai commit,
    // sehingga `remaining_qty` yang dibaca di bawah adalah angka terbaru.
    let Some(header) = po::lock_by_id(&mut *tx, input.po_id).await? else {
        return Err(DomainError::NotFound {
            entity: "purchase_order",
            id: input.po_id,
        });
    };
    if header.status != "approved" {
        return Err(DomainError::Conflict(format!(
            "PO berstatus {} belum bisa diterima; approve dulu",
            header.status
        )));
    }

    let po_lines = po::lines(&mut *tx, input.po_id).await?;
    let by_id: HashMap<Uuid, &PoLine> = po_lines.iter().map(|l| (l.id, l)).collect();

    // Validasi seluruh baris SEBELUM menulis apa pun.
    let mut prepared = Vec::with_capacity(input.lines.len());
    for line in &input.lines {
        let Some(po_line) = by_id.get(&line.po_line_id) else {
            return Err(DomainError::InvalidInput(format!(
                "po_line_id {} bukan milik PO {}",
                line.po_line_id, input.po_id
            )));
        };
        if line.qty <= 0 {
            return Err(DomainError::InvalidInput(
                "qty GR harus bilangan bulat > 0".into(),
            ));
        }
        if i64::from(line.qty) > po_line.remaining_qty {
            return Err(DomainError::OverReceipt {
                sku: po_line.sku.clone(),
                requested: line.qty,
                remaining: po_line.remaining_qty,
            });
        }
        let location = line
            .location
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| po_line.location.clone());
        let Some(location) = location else {
            return Err(DomainError::InvalidInput(format!(
                "location wajib diisi untuk sku {} (baris PO tidak punya tujuan)",
                po_line.sku
            )));
        };
        prepared.push((po_line, line.qty, location));
    }

    let receipt = gr::insert_header(
        &mut *tx,
        &number,
        input.po_id,
        header.supplier_id,
        received_at,
        notes,
        created_by,
    )
    .await
    .map_err(classify_db)?;

    for (po_line, qty, location) in &prepared {
        gr::insert_line(
            &mut *tx,
            receipt.id,
            po_line.id,
            &po_line.sku,
            *qty,
            &po_line.unit_cost,
            location,
        )
        .await?;
    }

    // Baca balik baris tersimpan supaya payload memakai nilai NUMERIC yang
    // sudah dinormalkan DB, bukan tebakan input.
    let stored_lines = gr::lines(&mut *tx, receipt.id).await?;
    let Some(sup) = supplier::by_id(&mut *tx, header.supplier_id).await? else {
        return Err(DomainError::NotFound {
            entity: "supplier",
            id: header.supplier_id,
        });
    };

    let data = GoodsReceived {
        id: receipt.id,
        number: receipt.number.clone(),
        po_id: header.id,
        po_number: header.number.clone(),
        supplier: SupplierRef {
            id: sup.id,
            name: sup.name,
        },
        received_at: receipt.received_at,
        received_by: created_by.to_string(),
        lines: stored_lines
            .iter()
            .map(GoodsReceivedLine::from_row)
            .collect(),
    };
    events::enqueue(
        &mut *tx,
        events::TOPIC_GOODS_RECEIVED,
        receipt.id,
        receipt.received_at,
        data,
    )
    .await?;

    tx.commit().await?;
    load(pool, receipt.id).await
}

/// Daftar GR, opsional filter `po_id`.
pub async fn list(
    pool: &PgPool,
    po_id: Option<Uuid>,
    limit: i64,
) -> Result<Vec<GoodsReceipt>, DomainError> {
    gr::list(pool, po_id, limit)
        .await
        .map_err(DomainError::Database)
}

pub async fn get(pool: &PgPool, id: Uuid) -> Result<GoodsReceipt, DomainError> {
    load(pool, id).await
}

async fn load(pool: &PgPool, id: Uuid) -> Result<GoodsReceipt, DomainError> {
    gr::load(pool, id).await?.ok_or(DomainError::NotFound {
        entity: "goods_receipt",
        id,
    })
}
