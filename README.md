# Belimbing — Procurement (P2P) · Rumman

[![Powered by Rust](https://img.shields.io/badge/powered%20by-Rust-000000?logo=rust&logoColor=white)](https://www.rust-lang.org/)

Service **Procure-to-Pay**: dari kebutuhan beli sampai uang keluar. Bagian dari ekosistem [Rumman](https://github.com/wandyirawan/rumman).

**Status: 🚧 fase 1 — PO + GR** ([belimbing#1](https://github.com/wandyirawan/belimbing/issues/1)). Sudah ada: supplier, PO (draft → approved), GR (partial, qty ≤ sisa PO, anti double-receive), outbox `rumman.procurement.*`, auth sanca, test DB + NATS. Invoice/payment/retur menyusul.

**Konteks & keputusan:**
- [Procurement wajib, bukan opsional (rumman#5)](https://github.com/wandyirawan/rumman/issues/5)
- [Premis ekosistem (rumman#7)](https://github.com/wandyirawan/rumman/issues/7)
- [Peta kerja (rumman#8)](https://github.com/wandyirawan/rumman/issues/8)

---

## Domain

| Dokumen | Isi | Event |
| :--- | :--- | :--- |
| Supplier | identitas, NPWP/PKP, termin | — |
| PO (purchase order) | supplier, line (sku, qty, harga), status | `rumman.procurement.po.approved` |
| GR (goods receipt) | penerimaan aktual, partial, referensi PO | `rumman.procurement.goods_received` |
| Supplier invoice | DPP, PPN, jatuh tempo, referensi GR | `rumman.procurement.invoice.received` |
| Payment | pembayaran ke supplier | `rumman.procurement.payment.made` |
| Retur pembelian | balik GR | `rumman.procurement.goods_returned` |

## Batas (jangan dilanggar)

- **Tidak menyimpan stok.** GR dikirim sebagai event; `salak` yang mencatat movement.
- **Tidak menulis jurnal.** `lime` yang posting AP/kas/persediaan.
- **Tidak menyimpan harga jual.** Itu milik `orange`.
- **Tidak menyimpan master produk.** Itu milik `granate`; belimbing hanya menyimpan `sku` + harga beli per dokumen.
- Validasi qty penerimaan (≤ sisa PO) **di sini**, bukan di salak.

## Alur

```
PO (draft → approved) → GR (partial boleh) → supplier invoice → payment
                             │                      │              │
                             ▼                      ▼              ▼
                       salak: stok in         lime: GR-IR/AP   lime: AP/kas
```

## Stack

Pola sanca: Rust edition 2024, axum 0.8.9, tokio 1.54.1, sqlx 0.9.0, PostgreSQL 18, kit [pomace](https://github.com/wandyirawan/pomace) (rev pin), auth JWT dari sanca (`aud = belimbing`), event lewat NATS JetStream (`rumman.procurement.*`, outbox transaksional).

Versi mengikuti sanca/pomace — jangan menebak versi baru.
