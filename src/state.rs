//! State aplikasi yang dibagi ke semua handler (`Router::with_state`).
//! Pipih: config + pool + auth. `AuthState` terisi bila env IAM_* diset —
//! `api::routes` memasang `jwt_middleware` pada route mutasi bila terisi.

use std::sync::Arc;

use sqlx::PgPool;

use crate::config::{Config, auth_config};

#[derive(Clone)]
pub struct AppState {
    pub cfg: Config,
    pub pool: PgPool,
    /// Terisi hanya kalau `IAM_URL` + `IAM_JWKS_URL` diset.
    pub auth: Option<Arc<pomace::auth::AuthState>>,
}

impl AppState {
    /// State untuk test wiring: pool lazy, tanpa IAM.
    pub fn for_test(database_url: &str) -> anyhow::Result<Self> {
        let cfg = Config::from_reader(|key| match key {
            "DATABASE_URL" => Some(database_url.to_string()),
            _ => None,
        })?;
        Ok(Self {
            cfg,
            pool: crate::db::connect_lazy(database_url)?,
            auth: None,
        })
    }

    /// State dengan pool yang sudah ada (dipakai `#[sqlx::test]`).
    pub fn with_pool(pool: PgPool) -> anyhow::Result<Self> {
        let cfg = Config::from_reader(|key| match key {
            "DATABASE_URL" => Some("postgres://test/test".to_string()),
            "BELIMBING_BIND" => Some("127.0.0.1:0".to_string()),
            _ => None,
        })?;
        Ok(Self {
            cfg,
            pool,
            auth: None,
        })
    }

    /// Rakit state utuh: config → pool (eager) → IAM (bila diset).
    pub async fn from_config(cfg: &Config) -> anyhow::Result<Self> {
        let pool = crate::db::connect(&cfg.database_url).await?;

        let auth = match &cfg.iam {
            Some(iam) => {
                let state = pomace::auth::AuthState::from_config(auth_config(iam)).await?;
                Some(Arc::new(state))
            }
            None => None,
        };

        Ok(Self {
            cfg: cfg.clone(),
            pool,
            auth,
        })
    }
}
