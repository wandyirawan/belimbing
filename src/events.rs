//! Event emission belimbing — kontrak v0 `pomace/AGENTS.md §3`:
//! topik `rumman.<domain>.<event>`, envelope
//! `{event_id, occurred_at, producer, data}` memakai `pomace::events::Envelope`.
//!
//! Mekanisme **transactional outbox**: baris `event_outbox` ditulis di
//! TRANSAKSI YANG SAMA dengan dokumen (approve PO / create GR). Worker di
//! modul ini mem-poll baris unpublished, publish ke NATS dengan header
//! `Nats-Msg-Id: <event_id>`, lalu menandai `published_at`. NATS mati berapa
//! lama pun event tertahan di tabel; pengiriman at-least-once, konsumen
//! wajib idempotent berdasarkan `event_id`.
//!
//! `event_id` sengaja = id dokumen (PO id / GR id) supaya dedupe stabil:
//! approve idempotent / retry publish tidak menghasilkan dua event logis.

use serde::Serialize;
use sqlx::PgExecutor;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::db::{goods_receipt::GrLine, outbox, purchase_order::PoLine};

/// Topik PO disetujui.
pub const TOPIC_PO_APPROVED: &str = "rumman.procurement.po.approved";
/// Topik barang diterima (partial boleh, satu event per GR).
pub const TOPIC_GOODS_RECEIVED: &str = "rumman.procurement.goods_received";

/// Producer = app slug belimbing (kontrak v0).
pub const PRODUCER: &str = "belimbing";

/// Referensi ringkas supplier di payload event.
#[derive(Debug, Clone, Serialize)]
pub struct SupplierRef {
    pub id: Uuid,
    pub name: String,
}

/// Satu baris PO di payload `po.approved`.
#[derive(Debug, Clone, Serialize)]
pub struct PoApprovedLine {
    pub sku: String,
    pub qty: i32,
    /// String desimal — uang bukan float.
    pub unit_cost: String,
    /// Tujuan pengiriman opsional (teks bebas, bukan stok).
    pub location: Option<String>,
}

/// `data` event `rumman.procurement.po.approved`.
#[derive(Debug, Clone, Serialize)]
pub struct PoApproved {
    pub id: Uuid,
    pub number: String,
    pub supplier: SupplierRef,
    #[serde(with = "time::serde::rfc3339")]
    pub approved_at: OffsetDateTime,
    pub lines: Vec<PoApprovedLine>,
}

/// Satu baris GR di payload `goods_received` — cukup untuk salak membuat
/// movement dan lime menghitung cost.
#[derive(Debug, Clone, Serialize)]
pub struct GoodsReceivedLine {
    pub sku: String,
    pub qty: i32,
    pub unit_cost: String,
    pub location: String,
}

/// `data` event `rumman.procurement.goods_received`.
#[derive(Debug, Clone, Serialize)]
pub struct GoodsReceived {
    pub id: Uuid,
    pub number: String,
    pub po_id: Uuid,
    pub po_number: String,
    pub supplier: SupplierRef,
    #[serde(with = "time::serde::rfc3339")]
    pub received_at: OffsetDateTime,
    /// Aktor yang mencatat penerimaan (klaim `sub` / `system:belimbing`).
    /// Dipakai salak sebagai `who` movement.
    pub received_by: String,
    pub lines: Vec<GoodsReceivedLine>,
}

impl PoApprovedLine {
    pub fn from_row(line: &PoLine) -> Self {
        Self {
            sku: line.sku.clone(),
            qty: line.qty,
            unit_cost: line.unit_cost.clone(),
            location: line.location.clone(),
        }
    }
}

impl GoodsReceivedLine {
    pub fn from_row(line: &GrLine) -> Self {
        Self {
            sku: line.sku.clone(),
            qty: line.qty,
            unit_cost: line.unit_cost.clone(),
            location: line.location.clone(),
        }
    }
}

/// Sisipkan satu event ke outbox dengan envelope kontrak v0. Wajib dipanggil
/// dengan executor transaksi yang sama dengan dokumen.
pub async fn enqueue<T: Serialize>(
    exec: impl PgExecutor<'_>,
    topic: &str,
    event_id: Uuid,
    occurred_at: OffsetDateTime,
    data: T,
) -> Result<Uuid, sqlx::Error> {
    let envelope = pomace::events::Envelope {
        event_id,
        occurred_at,
        producer: PRODUCER.to_string(),
        data,
    };
    let payload = serde_json::to_value(&envelope).expect("envelope belimbing selalu serialize");
    outbox::enqueue(exec, topic, event_id, &payload).await
}

// ---------------------------------------------------------------- worker

use async_nats::client::Client;

/// Ambil batch outbox unpublished (tertua dulu) lalu publish satu per satu
/// ke NATS dengan header `Nats-Msg-Id: <event_id>`; kalau semua publish
/// sukses, tandai baris published. Publish sukses + crash sebelum mark =
/// terbit ulang dengan msg-id sama (dedupe JetStream).
pub async fn publish_pending(pool: &sqlx::PgPool, client: &Client) -> anyhow::Result<usize> {
    let rows = outbox::poll(pool, 100).await?;
    if rows.is_empty() {
        return Ok(0);
    }
    let mut done = Vec::with_capacity(rows.len());
    for row in &rows {
        let mut headers = async_nats::HeaderMap::new();
        let (name, value) = pomace::events::msg_id_header(row.event_id);
        headers.insert(name, value);
        let bytes = serde_json::to_vec(&row.payload)?;
        let topic = row.topic.clone();
        client
            .publish_with_headers(topic, headers, bytes.into())
            .await?;
        done.push(row.id);
    }
    // Flush dulu supaya payload benar-benar keluar sebelum baris ditandai
    // published — tidak ada event yang hilang di buffer saat crash.
    client.flush().await?;
    outbox::mark_published(pool, &done).await?;
    Ok(rows.len())
}

/// Tidur `dur`, tapi bangun lebih awal (kembalian `false`) kalau shutdown
/// diterima — stop tidak menunggu sisa interval.
async fn sleep_or_shutdown(
    shutdown: &mut tokio::sync::watch::Receiver<bool>,
    dur: std::time::Duration,
) -> bool {
    tokio::select! {
        _ = tokio::time::sleep(dur) => true,
        _ = shutdown.changed() => false,
    }
}

fn is_shutdown(shutdown: &tokio::sync::watch::Receiver<bool>) -> bool {
    *shutdown.borrow()
}

/// Satu koneksi NATS: poll terus sampai publish gagal (koneksi putus) atau
/// shutdown. Client async-nats auto-reconnect, jadi error publish = sinyal
/// untuk mundur dulu, bukan mati.
async fn connected_loop(
    pool: &sqlx::PgPool,
    client: &Client,
    shutdown: &mut tokio::sync::watch::Receiver<bool>,
) {
    let interval = std::time::Duration::from_secs(1);
    loop {
        if is_shutdown(shutdown) {
            return;
        }
        match publish_pending(pool, client).await {
            Ok(n) => {
                if n > 0 {
                    tracing::debug!(terkirim = n, "event outbox terpublish");
                    continue;
                }
            }
            Err(e) => {
                tracing::warn!(error = %e, "publish outbox gagal, event tetap di outbox");
            }
        }
        if !sleep_or_shutdown(shutdown, interval).await {
            return;
        }
    }
}

/// Loop utama worker: konek → poll → publish, sampai shutdown. Gagal konek
/// saat NATS belum hidup bukan fatal — ulang tiap 2 detik; event aman di
/// outbox.
pub async fn run_worker(
    pool: sqlx::PgPool,
    nats_url: String,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) {
    let reconnect = std::time::Duration::from_secs(2);
    loop {
        if is_shutdown(&shutdown) {
            break;
        }
        match async_nats::connect(&nats_url).await {
            Ok(client) => {
                tracing::info!(nats_url = %nats_url, "outbox worker terhubung ke NATS");
                connected_loop(&pool, &client, &mut shutdown).await;
                tracing::warn!("koneksi NATS hilang, outbox worker reconnect");
            }
            Err(e) => {
                tracing::warn!(error = %e, %nats_url, "gagal konek NATS, ulang nanti");
            }
        }
        if !sleep_or_shutdown(&mut shutdown, reconnect).await {
            break;
        }
    }
    tracing::info!("outbox worker berhenti");
}

/// Handle worker yang di-spawn startup — `stop()` + `join()` untuk graceful
/// shutdown setelah server turun.
pub struct WorkerHandle {
    shutdown: tokio::sync::watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
}

impl WorkerHandle {
    pub fn stop(&self) {
        let _ = self.shutdown.send(true);
    }

    pub async fn join(self) {
        let _ = self.task.await;
    }
}

/// Spawn worker outbox → NATS. Hanya dipanggil startup kalau `NATS_URL`
/// diset (tidak diset = worker mati + warn boot).
pub fn spawn(pool: sqlx::PgPool, nats_url: String) -> WorkerHandle {
    let (tx, rx) = tokio::sync::watch::channel(false);
    let task = tokio::spawn(run_worker(pool, nats_url, rx));
    WorkerHandle { shutdown: tx, task }
}
