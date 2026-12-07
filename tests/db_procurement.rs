//! Test domain procurement terhadap Postgres nyata (`#[sqlx::test]`).
//!
//! Acceptance belimbing#1:
//! * approve PO → 1 event `po.approved` (idempotent);
//! * 1 PO → 2 GR parsial → 2 event `goods_received`, total qty benar;
//! * GR melebihi sisa PO → ditolak, tidak ada event/GR;
//! * dua GR bersamaan tidak bisa menerima qty dobel (`FOR UPDATE`);
//! * rollback tidak menyisakan event di outbox.

use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

use belimbing::db::outbox;
use belimbing::db::purchase_order::PurchaseOrder;
use belimbing::domain::DomainError;
use belimbing::domain::goods_receipt::{self as gr, NewGoodsReceipt, NewGrLine};
use belimbing::domain::purchase_order::{self as po, NewLine, NewPurchaseOrder};
use belimbing::domain::supplier::{self as sup, NewSupplier};
use belimbing::events::{PRODUCER, TOPIC_GOODS_RECEIVED, TOPIC_PO_APPROVED};

const ACTOR: &str = "user:test";

async fn buat_supplier(pool: &PgPool) -> Uuid {
    sup::create(
        pool,
        NewSupplier {
            name: "PT Sumber Kain".into(),
            npwp: Some("01.234.567.8-901.000".into()),
            pkp: true,
            term_days: 14,
        },
    )
    .await
    .expect("supplier")
    .id
}

async fn buat_po(pool: &PgPool, supplier_id: Uuid, qty: i32) -> PurchaseOrder {
    po::create(
        pool,
        NewPurchaseOrder {
            supplier_id,
            number: None,
            notes: Some("PO test".into()),
            created_by: ACTOR.into(),
            lines: vec![NewLine {
                sku: "kaos-polo".into(),
                qty,
                unit_cost: "12500.00".into(),
                location: Some("gudang-jkt".into()),
            }],
        },
    )
    .await
    .expect("po")
}

fn new_gr(po_id: Uuid, po_line_id: Uuid, qty: i32) -> NewGoodsReceipt {
    NewGoodsReceipt {
        po_id,
        number: None,
        received_at: None,
        notes: None,
        created_by: ACTOR.into(),
        lines: vec![NewGrLine {
            po_line_id,
            qty,
            location: None,
        }],
    }
}

/// (topic, payload) semua baris outbox, urut waktu.
async fn outbox_rows(pool: &PgPool) -> Vec<(String, Value)> {
    sqlx::query_as::<_, (String, Value)>(
        "SELECT topic, payload FROM event_outbox ORDER BY created_at, id",
    )
    .fetch_all(pool)
    .await
    .expect("query outbox")
}

#[sqlx::test]
async fn approve_menulis_satu_event_envelope_v0(pool: PgPool) {
    let supplier_id = buat_supplier(&pool).await;
    let draft = buat_po(&pool, supplier_id, 10).await;
    assert_eq!(draft.header.status, "draft");
    assert_eq!(outbox::count_unpublished(&pool).await.unwrap(), 0);

    let approved = po::approve(&pool, draft.header.id).await.expect("approve");
    assert_eq!(approved.header.status, "approved");
    assert!(approved.header.approved_at.is_some());

    let rows = outbox_rows(&pool).await;
    assert_eq!(rows.len(), 1, "approve = tepat satu event");
    let (topic, payload) = &rows[0];
    assert_eq!(topic, TOPIC_PO_APPROVED);
    assert_eq!(payload["event_id"], draft.header.id.to_string());
    assert_eq!(payload["producer"], PRODUCER);
    assert!(payload["occurred_at"].is_string());
    assert_eq!(payload["data"]["id"], draft.header.id.to_string());
    assert_eq!(payload["data"]["number"], draft.header.number);
    assert_eq!(payload["data"]["supplier"]["id"], supplier_id.to_string());
    assert_eq!(payload["data"]["supplier"]["name"], "PT Sumber Kain");
    assert_eq!(payload["data"]["lines"][0]["sku"], "kaos-polo");
    assert_eq!(payload["data"]["lines"][0]["qty"], 10);
    assert_eq!(payload["data"]["lines"][0]["unit_cost"], "12500.00");
    assert_eq!(payload["data"]["lines"][0]["location"], "gudang-jkt");
}

#[sqlx::test]
async fn approve_dua_kali_idempotent_tanpa_event_kedua(pool: PgPool) {
    let supplier_id = buat_supplier(&pool).await;
    let draft = buat_po(&pool, supplier_id, 5).await;

    po::approve(&pool, draft.header.id)
        .await
        .expect("approve 1");
    let second = po::approve(&pool, draft.header.id)
        .await
        .expect("approve 2 idempotent");
    assert_eq!(second.header.status, "approved");
    assert_eq!(
        outbox::count_unpublished(&pool).await.unwrap(),
        1,
        "approve kedua tidak boleh menambah event"
    );
}

#[sqlx::test]
async fn dua_gr_parsial_dua_event_total_qty_benar(pool: PgPool) {
    let supplier_id = buat_supplier(&pool).await;
    let po = buat_po(&pool, supplier_id, 10).await;
    po::approve(&pool, po.header.id).await.expect("approve");
    let line_id = po.lines[0].id;

    let first = gr::create(&pool, new_gr(po.header.id, line_id, 4))
        .await
        .expect("GR 4");
    assert_eq!(first.lines[0].qty, 4);
    assert_eq!(first.lines[0].sku, "kaos-polo");
    // Lokasi jatuh ke tujuan PO bila GR tidak menyebut lokasi.
    assert_eq!(first.lines[0].location, "gudang-jkt");

    let after_first = po::get(&pool, po.header.id).await.expect("po");
    assert_eq!(after_first.lines[0].received_qty, 4);
    assert_eq!(after_first.lines[0].remaining_qty, 6);

    gr::create(&pool, new_gr(po.header.id, line_id, 6))
        .await
        .expect("GR 6");

    let after_all = po::get(&pool, po.header.id).await.expect("po");
    assert_eq!(after_all.lines[0].received_qty, 10);
    assert_eq!(after_all.lines[0].remaining_qty, 0);

    let rows = outbox_rows(&pool).await;
    // 1 po.approved + 2 goods_received.
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].0, TOPIC_PO_APPROVED);
    let gr_events: Vec<&(String, Value)> = rows
        .iter()
        .filter(|(t, _)| t == TOPIC_GOODS_RECEIVED)
        .collect();
    assert_eq!(gr_events.len(), 2);
    assert_eq!(gr_events[0].1["data"]["lines"][0]["qty"], 4);
    assert_eq!(gr_events[1].1["data"]["lines"][0]["qty"], 6);
    // event_id GR = id dokumen, supplier ikut di payload.
    assert_eq!(gr_events[0].1["data"]["id"], gr_events[0].1["event_id"]);
    assert_eq!(
        gr_events[1].1["data"]["supplier"]["id"],
        supplier_id.to_string()
    );
    // Aktor ikut di payload — dipakai salak sebagai `who` movement.
    assert_eq!(gr_events[0].1["data"]["received_by"], ACTOR);
}

#[sqlx::test]
async fn over_receipt_ditolak_tanpa_gr_dan_tanpa_event(pool: PgPool) {
    let supplier_id = buat_supplier(&pool).await;
    let po = buat_po(&pool, supplier_id, 10).await;
    po::approve(&pool, po.header.id).await.expect("approve");

    let err = gr::create(&pool, new_gr(po.header.id, po.lines[0].id, 11))
        .await
        .expect_err("qty 11 > sisa 10 harus ditolak");
    match err {
        DomainError::OverReceipt {
            sku,
            requested,
            remaining,
        } => {
            assert_eq!(sku, "kaos-polo");
            assert_eq!(requested, 11);
            assert_eq!(remaining, 10);
        }
        lain => panic!("error salah: {lain:?}"),
    }

    // Rollback: tidak ada GR, dan outbox hanya berisi po.approved.
    assert!(
        gr::list(&pool, Some(po.header.id), 50)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(outbox::count_unpublished(&pool).await.unwrap(), 1);
}

#[sqlx::test]
async fn double_receive_bersamaan_qty_terkunci_for_update(pool: PgPool) {
    let supplier_id = buat_supplier(&pool).await;
    let po = buat_po(&pool, supplier_id, 10).await;
    po::approve(&pool, po.header.id).await.expect("approve");
    let line_id = po.lines[0].id;

    // Dua GR penuh pada saat bersamaan. Kunci baris PO membuat salah satu
    // menunggu, lalu melihat sisa 0 → ditolak.
    let (a, b) = tokio::join!(
        gr::create(&pool, new_gr(po.header.id, line_id, 10)),
        gr::create(&pool, new_gr(po.header.id, line_id, 10)),
    );

    let sukses = [&a, &b].iter().filter(|r| r.is_ok()).count();
    assert_eq!(sukses, 1, "tepat satu GR boleh sukses: {a:?} / {b:?}");
    let gagal = [&a, &b].into_iter().find(|r| r.is_err()).unwrap();
    assert!(
        matches!(gagal, Err(DomainError::OverReceipt { .. })),
        "yang kalah harus OverReceipt, bukan error lain: {gagal:?}"
    );

    let after = po::get(&pool, po.header.id).await.expect("po");
    assert_eq!(after.lines[0].received_qty, 10);
    assert_eq!(after.lines[0].remaining_qty, 0);

    // Hanya satu goods_received (plus po.approved).
    let rows = outbox_rows(&pool).await;
    assert_eq!(
        rows.iter()
            .filter(|(t, _)| t == TOPIC_GOODS_RECEIVED)
            .count(),
        1
    );
}

#[sqlx::test]
async fn gr_dari_po_draft_ditolak_tanpa_event(pool: PgPool) {
    let supplier_id = buat_supplier(&pool).await;
    let po = buat_po(&pool, supplier_id, 5).await;

    let err = gr::create(&pool, new_gr(po.header.id, po.lines[0].id, 1))
        .await
        .expect_err("PO draft belum bisa diterima");
    assert!(matches!(err, DomainError::Conflict(_)));
    assert_eq!(outbox::count_unpublished(&pool).await.unwrap(), 0);
}

#[sqlx::test]
async fn gr_baris_bukan_milik_po_ditolak_tanpa_event(pool: PgPool) {
    let supplier_id = buat_supplier(&pool).await;
    let po_a = buat_po(&pool, supplier_id, 5).await;
    let po_b = buat_po(&pool, supplier_id, 5).await;
    po::approve(&pool, po_a.header.id).await.expect("approve a");

    let err = gr::create(&pool, new_gr(po_a.header.id, po_b.lines[0].id, 1))
        .await
        .expect_err("baris PO lain harus ditolak");
    assert!(matches!(err, DomainError::InvalidInput(_)));
    // Hanya po.approved milik po_a.
    assert_eq!(outbox::count_unpublished(&pool).await.unwrap(), 1);
}
