# AGENTS.md — Belimbing (Procurement Core Rumman · Rust + PostgreSQL)

Dokumen ini **sumber kebenaran** belimbing. Baca utuh sebelum menulis kode.

---

## 1. Apa yang dibangun

Belimbing = **Procure-to-Pay**: dokumen dari kebutuhan beli sampai barang diterima. Fase 1 (tiket #1) baru **supplier + PO + GR**; invoice supplier, payment, retur, dan PPN menyusul.

- **Dokumen → event.** PO approved dan GR emit event; stok dicatat `salak`, jurnal dicatat `lime`.
- **Belimbing tidak menyimpan stok, tidak menulis jurnal, tidak menyimpan master produk, tidak menyimpan harga jual.**
- Harga beli hidup **per dokumen** (baris PO/GR), bukan di katalog.

### Status saat ini (tiket #1)

Crate Rust (edition 2024), wiring `pomace::boot()`, config fail-fast, pool sqlx, CLI `serve`/`migrate`, compose dev (postgres 5439 + nats 4225), migrasi `0001_procurement.sql`, domain supplier/PO/GR, route JSON, auth sanca (JWKS, gate role mutasi), outbox transaksional + worker NATS (`rumman.procurement.*`), test config/boot/DB/event.

**Belum ada:** supplier invoice, payment, retur pembelian, PPN, laporan pembelian, validasi SKU ke katalog granate.

## 2. Invariant yang tidak boleh dilanggar

1. **Qty GR ≤ sisa PO**, divalidasi di dalam transaksi dengan `SELECT ... FOR UPDATE` atas baris PO. Over-receipt ditolak (`400`), bukan dikoreksi diam-diam. Partial receipt sah.
2. **Append-only.** Dokumen tidak diedit setelah approved/received. Koreksi = dokumen baru (retur/void), bukan update in-place.
3. **Event + dokumen satu transaksi.** Baris `event_outbox` ditulis di TX yang sama dengan dokumen; worker mem-poll dan publish. Publish at-least-once, dedupe `Nats-Msg-Id = event_id`.
4. **Fail-closed.** Env wajib kosong = mati di boot. Auth tidak dipasang setengah-setengah.
5. **Uang = NUMERIC**, tidak pernah float. Di API diterima/dikirim sebagai string desimal.
6. **SKU = slug lowercase** (`[a-z0-9]` + `-`), immutable. Validasi bentuk di domain + CHECK di DB.
7. **SQL tangan + `sqlx` macro.** Tanpa ORM. Cache `.sqlx/` di-commit supaya build hijau tanpa DB.
8. **Migrasi hanya lewat `sqlx migrate`.**

## 3. Struktur + arah dependency

```
api/     transport JSON, error {"detail": "..."}
  ↓
domain/  use-case: validasi qty, transaksi, outbox
  ↓
db/      SQL bertipe (query!/query_as!)
  ↓
config.rs  state.rs  startup.rs  events.rs
```

- `db/` tidak boleh `use crate::api` atau `crate::domain`.
- `api/` hanya memanggil `domain/`.
- `events.rs` = infrastruktur (envelope pomace + worker NATS).
- Tanpa `mod.rs`.

## 4. Stack

| Layer | Pilihan | Versi |
|---|---|---|
| Rust | edition 2024, rustc | 1.99.1 (pinned) |
| Kit | pomace (git, rev pin) | `ddc1cde` |
| HTTP | axum | 0.8.9 |
| Async | tokio | 1.54.1 |
| DB | sqlx (postgres, macros, migrate) | 0.9.0 |
| Event | async-nats | 0.53.0 |
| Serialisasi | serde + serde_json | 1.0.229 |
| CLI | clap | 4.6.7 |
| ID | uuid v7 | 1.29.0 |
| DB | PostgreSQL | 18 |

Versi mengikuti sanca/pomace — jangan menebak versi baru.

## 5. Konfigurasi env

| Env | Wajib | Default | Isi |
|---|---|---|---|
| `DATABASE_URL` | ✅ | — | `postgres://belimbing:belimbing@localhost:5439/belimbing_dev` |
| `BELIMBING_BIND` | — | `127.0.0.1:4006` | alamat listen |
| `LOG_FORMAT` | — | `pretty` | `pretty` / `json` |
| `RUST_LOG` | — | `info` | filter tracing |
| `IAM_URL` | — | — | base URL sanca; dengan `IAM_JWKS_URL` → auth dipasang |
| `IAM_JWKS_URL` | — | — | fetch sekali di boot |
| `IAM_JWT_ISSUER` | — | — | opsional |
| `IAM_JWT_AUDIENCE` | — | `belimbing` | aud token |
| `MUTATING_ROLES` | — | `admin,superadmin` | role boleh mutasi |
| `NATS_URL` | — | — | worker outbox; unset = worker mati + warning, event tertahan |

Aturan IAM_*: keduanya kosong atau keduanya terisi.

## 6. Alur kerja dev

```bash
make db        # postgres 18 :5439
make nats      # nats :4225 (test event)
make migrate   # sqlx migrate run
make dev       # cargo watch
make test      # cargo test
make clippy    # clippy -D warnings
make prepare   # refresh .sqlx setelah query/migrasi baru
```

Catatan mesin ini: `sqlx` CLI bisa tertutup shim mise — jalankan dengan
`PATH="$HOME/.cargo/bin:$PATH"`.

## 7. Kontrak event

Kontrak v0 `pomace/AGENTS.md §3`, envelope dari `pomace::events`:

- `rumman.procurement.po.approved` — `{id, number, supplier, approved_by, lines[{sku, qty, unit_cost, location}]}`
- `rumman.procurement.goods_received` — `{id, number, po_id, po_number, supplier, received_by, received_at, lines[{sku, qty, unit_cost, location}]}`

`event_id` = id dokumen. Producer = `belimbing`. Konsumen: `salak` (movement `in`), `lime` (Dr Persediaan / Cr GR-IR).

## 8. Keputusan terbuka

1. **Validasi SKU ke katalog** — fase ini hanya bentuk slug; cache `rumman.catalog.*` menyusul.
2. **PPN masukan** — invoice supplier (fase berikutnya): DPP/PPN, supplier non-PKP.
3. **Invoice + payment + retur** — tiket lanjutan; jangan tambah kolom harga jual/jurnal di sini.
4. **Penomoran dokumen** — `<PREFIX>-<YYYYMMDD>-<6 hex acak>`; kalau butuh urut per tahun, ganti ke sequence.
