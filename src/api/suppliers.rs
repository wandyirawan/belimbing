//! Route supplier: create (mutasi) + list (baca).

use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;

use crate::api::ApiError;
use crate::db::supplier::Supplier;
use crate::domain::supplier::{self, NewSupplier};
use crate::state::AppState;

pub fn mutating_routes() -> Router<AppState> {
    Router::new().route("/suppliers", post(create))
}

pub fn read_routes() -> Router<AppState> {
    Router::new().route("/suppliers", get(list))
}

#[derive(Debug, Deserialize)]
struct CreateSupplier {
    name: String,
    #[serde(default)]
    npwp: Option<String>,
    #[serde(default)]
    pkp: bool,
    #[serde(default)]
    term_days: i32,
}

async fn create(
    State(state): State<AppState>,
    Json(body): Json<CreateSupplier>,
) -> Result<Json<Supplier>, ApiError> {
    let supplier = supplier::create(
        &state.pool,
        NewSupplier {
            name: body.name,
            npwp: body.npwp,
            pkp: body.pkp,
            term_days: body.term_days,
        },
    )
    .await?;
    Ok(Json(supplier))
}

async fn list(State(state): State<AppState>) -> Result<Json<Vec<Supplier>>, ApiError> {
    let rows = supplier::list(&state.pool).await?;
    Ok(Json(rows))
}
