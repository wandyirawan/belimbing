//! Wiring boot belimbing — urutan mengikuti pomace AGENTS.md §4:
//! config → telemetry (di dalam `boot`) → health → (auth di sini bila diset).
//!
//! `build_app` dipisah dari `run` supaya test integrasi menyusun router yang
//! sama persis dengan yang diserve.

use axum::Router;

use crate::config::Config;
use crate::{api, state::AppState};

/// Router utama belimbing: health pomace + route api. Auth gate mutasi ikut
/// `state.auth` (None = env IAM_* tidak diset, dev terbuka). Test memakai
/// fungsi ini, jadi apa yang di-test = apa yang di-serve.
pub fn build_app(state: AppState) -> Router {
    let auth = state.auth.clone();
    pomace::boot(pomace::Boot::new("belimbing")).merge(api::routes(auth).with_state(state))
}

/// Jalankan server: config fail-fast, pool, IAM opsional, worker event
/// opsional, ready, serve. Shutdown: server turun dulu (pomace `serve`
/// menangani sinyal), lalu worker outbox dihentikan dan di-join.
pub async fn run() -> anyhow::Result<()> {
    let cfg = Config::from_env()?;
    let iam_missing = cfg.iam.is_none();

    let state = AppState::from_config(&cfg).await?;
    tracing::info!(bind = %cfg.bind, "pool siap, menandai ready");
    pomace::health::set_ready();

    // Worker outbox → NATS: NATS_URL diset = spawn setelah pool siap;
    // tidak diset = worker mati + warning, event menunggu di tabel
    // event_outbox (dev tanpa NATS tetap jalan).
    let worker = match &cfg.nats_url {
        Some(url) => {
            let handle = crate::events::spawn(state.pool.clone(), url.clone());
            tracing::info!(nats_url = %url, "outbox worker menyala");
            Some(handle)
        }
        None => {
            tracing::warn!(
                "NATS_URL tidak diset — outbox worker tidak dijalankan; \
                 event menumpuk di tabel event_outbox (dev only)"
            );
            None
        }
    };

    let app = build_app(state);

    if iam_missing {
        tracing::warn!(
            "IAM_URL/IAM_JWKS_URL tidak diset — middleware auth tidak \
             dipasang; route mutasi procurement TERBUKA tanpa token \
             (dev only, jangan expose ke publik)"
        );
    }

    let result = pomace::serve(&cfg.bind, app).await;

    if let Some(worker) = worker {
        worker.stop();
        worker.join().await;
    }
    result
}
