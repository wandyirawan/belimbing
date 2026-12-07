//! Belimbing — procurement core Rumman.
//!
//! Service Procure-to-Pay fase 1: supplier, purchase order (PO), dan goods
//! receipt (GR). Dibangun di atas kit [pomace](https://github.com/wandyirawan/pomace)
//! mengikuti pola sanca: `api/` → `domain/` → `db/`, config fail-fast,
//! migrasi lewat `sqlx migrate`.
//!
//! Batas keras: belimbing TIDAK menyimpan stok (salak), TIDAK menulis
//! jurnal (lime), TIDAK menyimpan master produk/harga jual (granate/orange).
//! Kontrak lengkap ada di `AGENTS.md`.

pub mod api;
pub mod cli;
pub mod config;
pub mod db;
pub mod domain;
pub mod events;
pub mod startup;
pub mod state;
