# Telcore

Integrated **BSS (Business Support System)**, **OSS (Operations Support System)**, dan **Back-Office ERP** untuk operasional perusahaan ISP Residensial (FTTH/Broadband) maupun Korporat (Dedicated/B2B).

## Arsitektur Target

- **Backend**: Modular Monolith + Event-Driven Workers berbasis Rust (`Axum`, `SQLx`, `rust_decimal`, `tracing`)
- **Database**: PostgreSQL (dengan dukungan tipe native `NUMERIC(18,4)` dan `INET`/`CIDR`)
- **Event Bus**: NATS JetStream dengan pola Transactional Outbox
- **AAA / Network Provisioning**: FreeRADIUS + isolated `network-worker` (RADIUS CoA / Disconnect RFC 5176 untuk BRAS seperti `accel-ppp` dan MikroTik RouterOS)
- **Frontend**: Vite + React SPA (termasuk Mobile PWA untuk teknisi lapangan)

## Dokumentasi

- [Product Requirements Document (PRD) v1.0](docs/PRD.md)

## Pemetaan Rilis Bertahap

1. **Fase 1 — Fondasi & Core BSS**: Auth/RBAC, Audit Trail, Multi-Branch, Outbox, Master Pelanggan, Katalog Paket, Billing Engine, Payment Gateway (VA/QRIS), Pajak/Coretax, dan Accounting Sub-Ledger.
2. **Fase 2 — Otomasi OSS Dasar**: Sinkronisasi FreeRADIUS, IPAM, Topologi Jaringan, Dunning Engine, dan Auto-Isolir / Auto-Resume via RADIUS CoA.
3. **Fase 3 — Operasional Lapangan & Aset**: Lead Pipeline, Cek ODP, Ticketing ITSM/ITIL + SLA, Mobile PWA Teknisi, Inventori Multi-Gudang, Pelacakan CPE (SN/MAC), dan PR/PO dasar.
4. **Fase 4 — Otomasi Jaringan & Skala Bisnis**: Auto-Provisioning OLT, Alert Bridge (Zabbix/Prometheus), Parent-Child Mass Outage, Portal Self-Service Pelanggan, dan 3-Way Matching.
5. **Fase 5 — Ekspansi Enterprise & Korporat**: Multi-Currency, Consolidated Billing, B2B/Carrier (ASN/BGP/Metro-E), GL Penuh, Aset Tetap, dan HR/Shift NOC.
