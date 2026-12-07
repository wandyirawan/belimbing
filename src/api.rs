//! Transport JSON — parse request, validasi bentuk, encode respons.
//!
//! Route baca terbuka (dev/duwet), route mutasi dijaga JWT sanca lewat
//! `pomace::auth::jwt_middleware` bila env IAM_* diset. Semua error
//! berbadan `{"detail": "..."}` (bentuk yang dipakai service saudara).
//!
//! Aturan dependency: `api` hanya memanggil `domain/` — tidak ada SQL di
//! sini (AGENTS.md §4).

use std::sync::Arc;

use axum::Extension;
use axum::http::StatusCode;
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use pomace::auth::{AuthState, Claims};
use serde_json::json;

use crate::domain::DomainError;
use crate::state::AppState;

pub mod goods_receipts;
pub mod purchase_orders;
pub mod suppliers;

/// Aktor cadangan saat middleware auth tidak terpasang (dev tanpa IAM_*).
/// Dengan token valid, `created_by` = klaim `sub`.
pub(crate) const FALLBACK_ACTOR: &str = "system:belimbing";

pub(crate) fn actor(claims: Option<&Claims>) -> String {
    claims
        .and_then(|c| (!c.sub.is_empty()).then(|| c.sub.clone()))
        .unwrap_or_else(|| FALLBACK_ACTOR.to_string())
}

/// Router api belimbing. `auth` = `None` berarti env IAM_* tidak diset
/// (dev) — route mutasi terbuka; `Some` = route mutasi dijaga JWT RS256.
pub fn routes(auth: Option<Arc<AuthState>>) -> Router<AppState> {
    let read = suppliers::read_routes()
        .merge(purchase_orders::read_routes())
        .merge(goods_receipts::read_routes());

    let mutating = suppliers::mutating_routes()
        .merge(purchase_orders::mutating_routes())
        .merge(goods_receipts::mutating_routes());

    match auth {
        Some(auth_state) => {
            let protected = mutating
                .layer(middleware::from_fn(pomace::auth::jwt_middleware))
                .layer(Extension(auth_state));
            read.merge(protected)
        }
        None => read.merge(mutating),
    }
}

/// Error api → JSON `{"detail": "..."}`.
pub(crate) struct ApiError(pub StatusCode, pub String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "detail": self.1 }))).into_response()
    }
}

impl From<DomainError> for ApiError {
    fn from(e: DomainError) -> Self {
        let (status, detail) = match &e {
            DomainError::InvalidInput(msg) => (StatusCode::BAD_REQUEST, msg.clone()),
            DomainError::NotFound { entity, id } => (
                StatusCode::NOT_FOUND,
                format!("{entity} {id} tidak ditemukan"),
            ),
            DomainError::Conflict(msg) => (StatusCode::CONFLICT, msg.clone()),
            DomainError::OverReceipt {
                sku,
                requested,
                remaining,
            } => (
                StatusCode::BAD_REQUEST,
                format!(
                    "qty melebihi sisa PO untuk sku {sku}: minta {requested}, sisa {remaining}"
                ),
            ),
            // Jangan bocorkan detail DB ke klien; biarkan tracing yang bicara.
            DomainError::Database(err) => {
                tracing::error!(error = %err, "db error pada route procurement");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Internal server error".to_string(),
                )
            }
        };
        Self(status, detail)
    }
}
