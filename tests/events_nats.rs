//! Test worker outbox → NATS terhadap server nyata.
//!
//! Gate: `NATS_TEST_URL` diset = jalan; tidak diset = skip (dev tanpa NATS
//! tetap hijau). CI memasang service nats dan set `NATS_TEST_URL`.

use futures_util::StreamExt;
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

use belimbing::db::outbox;
use belimbing::domain::purchase_order::{self as po, NewLine, NewPurchaseOrder};
use belimbing::domain::supplier::{self as sup, NewSupplier};
use belimbing::events::{self, PRODUCER, TOPIC_PO_APPROVED};
use pomace::events::MSG_ID_HEADER;

fn nats_url() -> Option<String> {
    match std::env::var("NATS_TEST_URL") {
        Ok(u) if !u.trim().is_empty() => Some(u),
        _ => None,
    }
}

async fn tunggu_event(sub: &mut async_nats::Subscriber, event_id: Uuid) -> async_nats::Message {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let sisa = deadline
            .checked_duration_since(tokio::time::Instant::now())
            .unwrap_or_default();
        assert!(
            sisa > std::time::Duration::ZERO,
            "event {event_id} tidak tiba dalam 10 detik"
        );
        let msg = tokio::time::timeout(sisa, sub.next())
            .await
            .expect("event harus tiba")
            .expect("subscription hidup");
        let payload: Value = serde_json::from_slice(&msg.payload).expect("payload JSON");
        if payload["event_id"] == event_id.to_string() {
            return msg;
        }
    }
}

#[sqlx::test]
async fn worker_publish_envelope_dengan_msg_id(pool: PgPool) {
    let Some(url) = nats_url() else {
        eprintln!("skip: NATS_TEST_URL tidak diset");
        return;
    };
    let client = async_nats::connect(&url).await.expect("konek nats");
    let mut sub = client
        .subscribe("rumman.procurement.>")
        .await
        .expect("subscribe");

    let supplier = sup::create(
        &pool,
        NewSupplier {
            name: "PT Uji Event".into(),
            npwp: None,
            pkp: false,
            term_days: 7,
        },
    )
    .await
    .expect("supplier");

    let po = po::create(
        &pool,
        NewPurchaseOrder {
            supplier_id: supplier.id,
            number: None,
            notes: None,
            created_by: "user:test".into(),
            lines: vec![NewLine {
                sku: "kain-uji".into(),
                qty: 3,
                unit_cost: "9000".into(),
                location: Some("gudang-jkt".into()),
            }],
        },
    )
    .await
    .expect("po");

    po::approve(&pool, po.header.id).await.expect("approve");

    // Worker mem-publish baris outbox dan menandainya published.
    let published = events::publish_pending(&pool, &client)
        .await
        .expect("publish");
    assert!(published >= 1);
    assert_eq!(outbox::count_unpublished(&pool).await.unwrap(), 0);

    let msg = tunggu_event(&mut sub, po.header.id).await;
    assert_eq!(msg.subject.as_str(), TOPIC_PO_APPROVED);

    let header = msg
        .headers
        .as_ref()
        .and_then(|h| h.get(MSG_ID_HEADER))
        .map(|v| v.as_str().to_string())
        .expect("header Nats-Msg-Id wajib ada");
    assert_eq!(header, po.header.id.to_string());

    let payload: Value = serde_json::from_slice(&msg.payload).unwrap();
    assert_eq!(payload["producer"], PRODUCER);
    assert_eq!(payload["data"]["number"], po.header.number);
    assert_eq!(payload["data"]["lines"][0]["qty"], 3);
}
