-- 0001_procurement.sql (belimbing#1)
-- Skema fase 1 P2P: supplier, PO, GR + transactional outbox.
--
-- Batas keras (AGENTS.md §2): tidak ada kolom stok, jurnal, harga jual,
-- atau master produk. `sku` hanyalah string join key yang diberikan
-- pemanggil; `unit_cost` adalah harga beli PER DOKUMEN, bukan harga master.
-- Lokasi hanya teks tujuan pengiriman — bukan saldo stok (itu milik salak).

-- ---------------------------------------------------------------------------
-- Supplier
-- ---------------------------------------------------------------------------
CREATE TABLE supplier (
    id         UUID PRIMARY KEY DEFAULT uuidv7(),
    name       TEXT NOT NULL CHECK (btrim(name) <> ''),
    -- NPWP opsional (belum tentu PKP). Tidak divalidasi format di sini;
    -- validasi pajak masuk fase invoice/PPN.
    npwp       TEXT,
    pkp        BOOLEAN NOT NULL DEFAULT FALSE,
    -- Termin pembayaran (hari). 0 = tunai/COD.
    term_days  INTEGER NOT NULL DEFAULT 0 CHECK (term_days >= 0),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Nama supplier unik case-insensitive supaya tidak ada dua entitas sama.
CREATE UNIQUE INDEX supplier_name_unique ON supplier (lower(name));

-- ---------------------------------------------------------------------------
-- Purchase order
-- ---------------------------------------------------------------------------
CREATE TABLE purchase_order (
    id          UUID PRIMARY KEY DEFAULT uuidv7(),
    number      TEXT NOT NULL UNIQUE CHECK (btrim(number) <> ''),
    supplier_id UUID NOT NULL REFERENCES supplier (id),
    status      TEXT NOT NULL DEFAULT 'draft'
                CHECK (status IN ('draft', 'approved', 'closed', 'cancelled')),
    notes       TEXT,
    created_by  TEXT NOT NULL CHECK (btrim(created_by) <> ''),
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    approved_at TIMESTAMPTZ,
    -- PO approved wajib punya waktu approve. Status lain bebas (cancelled
    -- boleh dari draft maupun approved; endpoint cancel belum ada).
    CONSTRAINT purchase_order_approved_at
        CHECK (status <> 'approved' OR approved_at IS NOT NULL)
);

CREATE INDEX purchase_order_status_idx ON purchase_order (status, created_at DESC);
CREATE INDEX purchase_order_supplier_idx ON purchase_order (supplier_id);

CREATE TABLE purchase_order_line (
    id        UUID PRIMARY KEY DEFAULT uuidv7(),
    po_id     UUID NOT NULL REFERENCES purchase_order (id) ON DELETE CASCADE,
    line_no   INTEGER NOT NULL CHECK (line_no > 0),
    -- Join key ekosistem: lowercase slug, immutable. Keberadaan SKU di
    -- katalog granate belum divalidasi (tidak ada cache katalog di sini).
    sku       TEXT NOT NULL CHECK (sku ~ '^[a-z0-9]+(-[a-z0-9]+)*$'),
    qty       INTEGER NOT NULL CHECK (qty > 0),
    -- Harga beli per dokumen (NUMERIC, bukan float). Rupiah 2 desimal.
    unit_cost NUMERIC(18, 2) NOT NULL CHECK (unit_cost >= 0),
    -- Tujuan pengiriman opsional; teks bebas, BUKAN saldo stok.
    location  TEXT CHECK (location IS NULL OR btrim(location) <> ''),
    UNIQUE (po_id, line_no)
);

CREATE INDEX purchase_order_line_po_idx ON purchase_order_line (po_id);

-- ---------------------------------------------------------------------------
-- Goods receipt (penerimaan aktual, partial boleh)
-- ---------------------------------------------------------------------------
CREATE TABLE goods_receipt (
    id          UUID PRIMARY KEY DEFAULT uuidv7(),
    number      TEXT NOT NULL UNIQUE CHECK (btrim(number) <> ''),
    po_id       UUID NOT NULL REFERENCES purchase_order (id),
    supplier_id UUID NOT NULL REFERENCES supplier (id),
    -- Tanggal dokumen penerimaan; boleh diisi klien, default now().
    received_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    notes       TEXT,
    created_by  TEXT NOT NULL CHECK (btrim(created_by) <> ''),
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX goods_receipt_po_idx ON goods_receipt (po_id, received_at DESC);
CREATE INDEX goods_receipt_supplier_idx ON goods_receipt (supplier_id);

CREATE TABLE goods_receipt_line (
    id         UUID PRIMARY KEY DEFAULT uuidv7(),
    gr_id      UUID NOT NULL REFERENCES goods_receipt (id) ON DELETE CASCADE,
    po_line_id UUID NOT NULL REFERENCES purchase_order_line (id),
    -- Snapshot SKU + harga beli saat diterima (dokumen append-only).
    sku        TEXT NOT NULL CHECK (sku ~ '^[a-z0-9]+(-[a-z0-9]+)*$'),
    qty        INTEGER NOT NULL CHECK (qty > 0),
    unit_cost  NUMERIC(18, 2) NOT NULL CHECK (unit_cost >= 0),
    -- Tujuan/lokasi terima aktual: teks bebas milik salak saat movement.
    location   TEXT NOT NULL CHECK (btrim(location) <> ''),
    -- Satu baris GR per baris PO; split lokasi = GR terpisah.
    UNIQUE (gr_id, po_line_id)
);

CREATE INDEX goods_receipt_line_gr_idx ON goods_receipt_line (gr_id);
CREATE INDEX goods_receipt_line_po_line_idx ON goods_receipt_line (po_line_id);

-- ---------------------------------------------------------------------------
-- Transactional outbox
-- ---------------------------------------------------------------------------
-- Baris ditulis DI TRANSAKSI YANG SAMA dengan dokumen (approve PO / create
-- GR). Worker (src/events.rs) mem-poll baris unpublished, publish ke NATS
-- dengan header `Nats-Msg-Id: <event_id>`, lalu menandai published_at.
-- At-least-once; konsumen wajib idempotent (dedupe event_id).
CREATE TABLE event_outbox (
    id           UUID PRIMARY KEY DEFAULT uuidv7(),
    -- event_id envelope + header Nats-Msg-Id. Untuk PO = id PO (stabil,
    -- approve idempotent); untuk GR = id GR.
    event_id     UUID NOT NULL,
    topic        TEXT NOT NULL
                 CHECK (topic ~ '^rumman\.procurement\.[a-z0-9_]+(\.[a-z0-9_]+)*$'),
    payload      JSONB NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    published_at TIMESTAMPTZ
);

CREATE INDEX idx_event_outbox_unpublished
    ON event_outbox (created_at, id)
    WHERE published_at IS NULL;
