//! Route purchase order: create draft + approve (mutasi), list/get (baca).

use axum::Extension;
use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use pomace::auth::Claims;
use serde::Deserialize;
use uuid::Uuid;

use crate::api::{ApiError, actor};
use crate::db::purchase_order::PurchaseOrder;
use crate::domain::purchase_order::{self, NewLine, NewPurchaseOrder};
use crate::state::AppState;

pub fn mutating_routes() -> Router<AppState> {
    Router::new()
        .route("/purchase-orders", post(create))
        .route("/purchase-orders/{id}/approve", post(approve))
}

pub fn read_routes() -> Router<AppState> {
    Router::new()
        .route("/purchase-orders", get(list))
        .route("/purchase-orders/{id}", get(get_one))
}

/// Uang masuk boleh string (`"12500.00"`, disarankan) atau angka JSON.
/// Angka diubah ke string tanpa lewat float di sisi kita.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum MoneyIn {
    Text(String),
    Number(serde_json::Number),
}

impl MoneyIn {
    fn into_string(self) -> String {
        match self {
            Self::Text(s) => s,
            Self::Number(n) => n.to_string(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct CreateLine {
    sku: String,
    qty: i32,
    unit_cost: MoneyIn,
    #[serde(default)]
    location: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CreatePo {
    supplier_id: Uuid,
    #[serde(default)]
    number: Option<String>,
    #[serde(default)]
    notes: Option<String>,
    lines: Vec<CreateLine>,
}

async fn create(
    State(state): State<AppState>,
    claims: Option<Extension<Claims>>,
    Json(body): Json<CreatePo>,
) -> Result<Json<PurchaseOrder>, ApiError> {
    let po = purchase_order::create(
        &state.pool,
        NewPurchaseOrder {
            supplier_id: body.supplier_id,
            number: body.number,
            notes: body.notes,
            created_by: actor(claims.as_ref().map(|c| &c.0)),
            lines: body
                .lines
                .into_iter()
                .map(|l| NewLine {
                    sku: l.sku,
                    qty: l.qty,
                    unit_cost: l.unit_cost.into_string(),
                    location: l.location,
                })
                .collect(),
        },
    )
    .await?;
    Ok(Json(po))
}

async fn approve(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<PurchaseOrder>, ApiError> {
    Ok(Json(purchase_order::approve(&state.pool, id).await?))
}

#[derive(Debug, Deserialize)]
struct ListQuery {
    #[serde(default)]
    status: Option<String>,
}

async fn list(
    State(state): State<AppState>,
    Query(q): Query<ListQuery>,
) -> Result<Json<Vec<PurchaseOrder>>, ApiError> {
    let status = q.status.as_deref().map(str::trim).filter(|s| !s.is_empty());
    Ok(Json(purchase_order::list(&state.pool, status).await?))
}

async fn get_one(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<PurchaseOrder>, ApiError> {
    Ok(Json(purchase_order::get(&state.pool, id).await?))
}
