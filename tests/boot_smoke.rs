//! Smoke test wiring boot: router yang di-test = router yang di-serve
//! (`startup::build_app`), di atas pomace `boot()` — telemetry + health.
//! Tanpa DB nyata: pool lazy tidak membuka koneksi sampai query pertama.

use axum::body::Body;
use axum::http::Request;
use tower::ServiceExt;

use belimbing::startup::build_app;

async fn status(path: &str) -> u16 {
    let state = belimbing::state::AppState::for_test(
        "postgres://belimbing:belimbing@localhost:5439/belimbing_test",
    )
    .expect("state test");
    let app = build_app(state);
    let response = app
        .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    response.status().as_u16()
}

#[tokio::test]
async fn healthz_ok_lewat_pomace_boot() {
    assert_eq!(status("/healthz").await, 200);
}

#[tokio::test]
async fn readyz_fail_closed_sebelum_set_ready() {
    // Scaffold belum pernah memanggil set_ready dalam proses test → 503.
    assert_eq!(status("/readyz").await, 503);
}
