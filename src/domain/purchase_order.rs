//! Use-case purchase order: create (draft) dan approve.
//!
//! Approve adalah satu-satunya transisi status di fase ini, dan idempotent:
//! approve kedua kali tidak menulis event baru. Event `po.approved` ditulis
//! di transaksi yang sama dengan perubahan status (transactional outbox).

use sqlx::PgPool;
use uuid::Uuid;

use crate::db::purchase_order::{self as po, PurchaseOrder};
use crate::db::supplier;
use crate::domain::{
    DomainError, classify_db, normalize_sku, resolve_number, validate_money, validate_po_status,
};
use crate::events::{self, PoApproved, PoApprovedLine, SupplierRef};

/// Satu baris input PO; harga beli per dokumen.
#[derive(Debug, Clone)]
pub struct NewLine {
    pub sku: String,
    pub qty: i32,
    pub unit_cost: String,
    pub location: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NewPurchaseOrder {
    pub supplier_id: Uuid,
    pub number: Option<String>,
    pub notes: Option<String>,
    pub lines: Vec<NewLine>,
    pub created_by: String,
}

/// Baris yang sudah divalidasi + dinormalisasi.
struct PreparedLine {
    sku: String,
    qty: i32,
    unit_cost: String,
    location: Option<String>,
}

fn prepare_line(line: &NewLine) -> Result<PreparedLine, DomainError> {
    let sku = normalize_sku(&line.sku)?;
    if line.qty <= 0 {
        return Err(DomainError::InvalidInput(
            "qty PO harus bilangan bulat > 0".into(),
        ));
    }
    let unit_cost = validate_money(&line.unit_cost)?;
    let location = line
        .location
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Ok(PreparedLine {
        sku,
        qty: line.qty,
        unit_cost,
        location,
    })
}

pub async fn create(pool: &PgPool, input: NewPurchaseOrder) -> Result<PurchaseOrder, DomainError> {
    let created_by = input.created_by.trim();
    if created_by.is_empty() {
        return Err(DomainError::InvalidInput("created_by wajib diisi".into()));
    }
    if input.lines.is_empty() {
        return Err(DomainError::InvalidInput(
            "PO minimal punya satu baris".into(),
        ));
    }
    let lines = input
        .lines
        .iter()
        .map(prepare_line)
        .collect::<Result<Vec<_>, _>>()?;
    let number = resolve_number("PO", input.number.as_deref());
    let notes = input
        .notes
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let mut tx = pool.begin().await?;

    // Supplier harus ada — PO tanpa supplier tidak bermakna.
    if supplier::by_id(&mut *tx, input.supplier_id)
        .await?
        .is_none()
    {
        return Err(DomainError::NotFound {
            entity: "supplier",
            id: input.supplier_id,
        });
    }

    let header = po::insert_header(&mut *tx, &number, input.supplier_id, notes, created_by)
        .await
        .map_err(classify_db)?;

    for (i, line) in lines.iter().enumerate() {
        po::insert_line(
            &mut *tx,
            header.id,
            i as i32 + 1,
            &line.sku,
            line.qty,
            &line.unit_cost,
            line.location.as_deref(),
        )
        .await?;
    }

    tx.commit().await?;
    load(pool, header.id).await
}

/// Approve PO draft → approved. Idempotent: status sudah `approved` =
/// tidak ada perubahan dan tidak ada event baru. Status lain = 409.
pub async fn approve(pool: &PgPool, id: Uuid) -> Result<PurchaseOrder, DomainError> {
    let mut tx = pool.begin().await?;

    let Some(header) = po::lock_by_id(&mut *tx, id).await? else {
        return Err(DomainError::NotFound {
            entity: "purchase_order",
            id,
        });
    };

    if header.status == "approved" {
        // Idempotent: sudah approved = sukses tanpa event kedua.
        tx.commit().await?;
        return load(pool, id).await;
    }
    if header.status != "draft" {
        return Err(DomainError::Conflict(format!(
            "PO berstatus {} tidak bisa di-approve",
            header.status
        )));
    }

    let Some(approved) = po::approve(&mut *tx, id).await? else {
        return Err(DomainError::Conflict(
            "PO berubah status saat approve, coba lagi".into(),
        ));
    };
    let approved_at = approved
        .approved_at
        .ok_or_else(|| DomainError::Conflict("approved_at kosong setelah approve".into()))?;

    let lines = po::lines(&mut *tx, id).await?;
    let Some(sup) = supplier::by_id(&mut *tx, approved.supplier_id).await? else {
        return Err(DomainError::NotFound {
            entity: "supplier",
            id: approved.supplier_id,
        });
    };

    let data = PoApproved {
        id: approved.id,
        number: approved.number.clone(),
        supplier: SupplierRef {
            id: sup.id,
            name: sup.name,
        },
        approved_at,
        lines: lines.iter().map(PoApprovedLine::from_row).collect(),
    };
    events::enqueue(
        &mut *tx,
        events::TOPIC_PO_APPROVED,
        approved.id,
        approved_at,
        data,
    )
    .await?;

    tx.commit().await?;
    load(pool, id).await
}

/// Daftar PO, opsional filter status (divalidasi sebelum query).
pub async fn list(pool: &PgPool, status: Option<&str>) -> Result<Vec<PurchaseOrder>, DomainError> {
    if let Some(status) = status {
        validate_po_status(status)?;
    }
    po::list(pool, status).await.map_err(DomainError::Database)
}

pub async fn get(pool: &PgPool, id: Uuid) -> Result<PurchaseOrder, DomainError> {
    load(pool, id).await
}

async fn load(pool: &PgPool, id: Uuid) -> Result<PurchaseOrder, DomainError> {
    po::load(pool, id).await?.ok_or(DomainError::NotFound {
        entity: "purchase_order",
        id,
    })
}
