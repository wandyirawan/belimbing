//! Route goods receipt: create dari PO (mutasi), list/get (baca).

use axum::Extension;
use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use pomace::auth::Claims;
use serde::Deserialize;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

use crate::api::{ApiError, actor};
use crate::db::goods_receipt::GoodsReceipt;
use crate::domain::goods_receipt::{self, NewGoodsReceipt, NewGrLine};
use crate::state::AppState;

pub fn mutating_routes() -> Router<AppState> {
    Router::new().route("/goods-receipts", post(create))
}

pub fn read_routes() -> Router<AppState> {
    Router::new()
        .route("/goods-receipts", get(list))
        .route("/goods-receipts/{id}", get(get_one))
}

#[derive(Debug, Deserialize)]
struct CreateGrLine {
    po_line_id: Uuid,
    qty: i32,
    #[serde(default)]
    location: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CreateGr {
    po_id: Uuid,
    #[serde(default)]
    number: Option<String>,
    /// RFC3339; kosong = now().
    #[serde(default)]
    received_at: Option<String>,
    #[serde(default)]
    notes: Option<String>,
    lines: Vec<CreateGrLine>,
}

async fn create(
    State(state): State<AppState>,
    claims: Option<Extension<Claims>>,
    Json(body): Json<CreateGr>,
) -> Result<Json<GoodsReceipt>, ApiError> {
    let received_at = match body.received_at.as_deref().map(str::trim) {
        Some(s) if !s.is_empty() => Some(OffsetDateTime::parse(s, &Rfc3339).map_err(|_| {
            ApiError(
                axum::http::StatusCode::BAD_REQUEST,
                "received_at bukan RFC3339".into(),
            )
        })?),
        _ => None,
    };

    let gr = goods_receipt::create(
        &state.pool,
        NewGoodsReceipt {
            po_id: body.po_id,
            number: body.number,
            received_at,
            notes: body.notes,
            created_by: actor(claims.as_ref().map(|c| &c.0)),
            lines: body
                .lines
                .into_iter()
                .map(|l| NewGrLine {
                    po_line_id: l.po_line_id,
                    qty: l.qty,
                    location: l.location,
                })
                .collect(),
        },
    )
    .await?;
    Ok(Json(gr))
}

#[derive(Debug, Deserialize)]
struct ListQuery {
    #[serde(default)]
    po_id: Option<Uuid>,
    #[serde(default)]
    limit: Option<i64>,
}

async fn list(
    State(state): State<AppState>,
    Query(q): Query<ListQuery>,
) -> Result<Json<Vec<GoodsReceipt>>, ApiError> {
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    Ok(Json(
        goods_receipt::list(&state.pool, q.po_id, limit).await?,
    ))
}

async fn get_one(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<GoodsReceipt>, ApiError> {
    Ok(Json(goods_receipt::get(&state.pool, id).await?))
}
