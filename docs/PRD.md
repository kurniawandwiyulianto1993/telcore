# Product Requirements Document (PRD): Sistem ERP Perusahaan ISP

| Atribut | Detail |
|---|---|
| **Nama Produk** | Telcore (Integrated BSS, OSS & Back-Office System) |
| **Versi Dokumen** | 1.0 (Master Specification) |
| **Target Arsitektur** | Modular Monolith + Event-Driven Workers (Ekosistem Rust: Axum, SQLx, PostgreSQL, NATS JetStream, Vite + React SPA) |
| **Target Pengguna** | Operasional ISP Residensial (FTTH/Broadband) dan Korporat (Dedicated/B2B) |
| **Klasifikasi Prioritas** | **Must Have (P0/P1):** Wajib ada untuk operasional harian yang aman dan terintegrasi. **Nice to Have (P2/P3):** Akselerator efisiensi, otomasi lanjut, dan skalabilitas jangka panjang. |

---

## 1. Tujuan Produk & Kriteria Keberhasilan

Sistem ini menyatukan seluruh siklus hidup layanan ISP—dari akuisisi pelanggan, instalasi lapangan, aktivasi jaringan, penagihan, rekonsiliasi pembayaran, hingga pengelolaan stok perangkat CPE dan pencatatan keuangan—dalam satu sumber kebenaran (*single source of truth*).

| Sasaran | Target Terukur (KPI) |
|---|---|
| **Sinkronisasi Billing–Jaringan** | 100% aksi isolir dan aktivasi ulang tereksekusi otomatis dalam waktu kurang dari 60 detik sejak jatuh tempo atau konfirmasi pembayaran. |
| **Akurasi Keuangan & Pajak** | Selisih pencatatan invoice, pembayaran, dan jurnal AR bernilai 0 (*zero-discrepancy*) menggunakan aritmetika desimal eksak. |
| **Ketertelusuran Aset CPE** | 100% perangkat bernomor seri (ONT/router) terlacak posisinya dari gudang, teknisi, lokasi pelanggan, hingga ditarik kembali. |
| **Kepatuhan SLA Operasional** | 100% tiket gangguan dan instalasi memiliki pelacakan SLA otomatis lengkap dengan peringatan sebelum pelanggaran (*breach*). |
| **Isolasi Kegagalan** | Downtime aplikasi ERP selama pemeliharaan mengakibatkan 0% pemutusan sesi internet pelanggan aktif. |

---

## 2. Peran Pengguna (Persona) & Kontrol Akses

| Peran | Tanggung Jawab Utama | Batasan Akses Kritis |
|---|---|---|
| **Super Admin** | Konfigurasi sistem, peran RBAC, integrasi global, pengelolaan area/cabang. | Tidak dapat menghapus atau memodifikasi *immutable audit log*. |
| **Sales & Customer Service (CS)** | Cek jangkauan ODP, registrasi prospek/pelanggan, ubah paket, pembuatan tiket gangguan dan permintaan layanan. | Tidak dapat mengedit harga paket secara bebas tanpa persetujuan diskon; tidak dapat menjalankan perintah langsung ke OLT/BRAS. |
| **Finance & Billing** | Memantau *billing run*, verifikasi pembayaran manual, penerbitan nota kredit/debit, rekonsiliasi piutang, ekspor pajak. | Nota kredit/penghapusan denda di atas ambang batas wajib melalui alur persetujuan (*approval*) manajer. |
| **NOC & Network Engineer** | Mengelola IPAM, profil RADIUS, integrasi BRAS/OLT, penanganan eskalasi tiket jaringan, manajemen *mass outage*. | Tidak memiliki akses ubah data finansial/invoice. |
| **Teknisi Lapangan (*Field Engineer*)** | Mengerjakan *Work Order* instalasi/perbaikan, memindai SN perangkat CPE, mengunggah bukti foto redaman/instalasi, menutup pekerjaan via mobile PWA. | Hanya dapat melihat *Work Order* dan stok perangkat yang ditugaskan kepadanya atau timnya. |
| **Warehouse & Procurement** | Pengadaan (PR/PO), penerimaan barang, mutasi stok ke cabang/teknisi, pengelolaan barang rusak (RMA). | Tidak dapat mengubah status layanan pelanggan atau tagihan. |
| **Auditor / Manajemen** | Akses baca (*read-only*) terhadap seluruh laporan finansial, KPI operasional, dan *audit trail*. | Nol hak tulis (*strictly read-only*). |
| **Pelanggan (*End Customer*)** | Melihat tagihan, melakukan pembayaran, melacak tiket, dan memperbarui kontak via portal mandiri. | Terisolasi ketat hanya pada data akun miliknya sendiri. |

---

## 3. Spesifikasi Fitur Lengkap (Must Have vs. Nice to Have)

### Domain A: Platform Inti, Keamanan & Tata Kelola

| ID | Fitur | Prioritas | Deskripsi & Kriteria Penerimaan |
|---|---|---|---|
| **PLT-01** | **Autentikasi & Manajemen Sesi** | **Must Have** | Login berbasis email/username dengan hashing password Argon2id, manajemen sesi/JWT dengan *refresh token rotation*, proteksi *rate-limiting*, dan pencabutan sesi paksa (*force logout*). |
| **PLT-02** | **RBAC Granular** | **Must Have** | Kontrol izin berbasis peran hingga tingkat aksi (`resource:action`, misalnya `invoice:void`, `network:coa_execute`, `cpe:transfer`) dengan dukungan batasan lingkup cabang/area. |
| **PLT-03** | **Immutable Audit Trail** | **Must Have** | Log *append-only* untuk seluruh aksi sensitif (perubahan harga/diskon, pembatalan invoice, *override* isolir manual, perintah jaringan) yang mencatat aktor, waktu, IP, *before/after payload*, dan `request_id`. |
| **PLT-04** | **Manajemen Cabang / Area (Multi-Branch)** | **Must Have** | Pemisahan operasional berdasarkan wilayah/POP/cabang untuk pelaporan pendapatan, penugasan teknisi, dan segregasi gudang. |
| **PLT-05** | **Encrypted Secret Store** | **Must Have** | Enkripsi tingkat aplikasi (AES-256-GCM) untuk kredensial sensitif (secret RADIUS, kunci SSH/API BRAS dan OLT, API key *payment gateway*) sehingga tidak pernah tersimpan *plaintext* di database atau muncul di log. |
| **PLT-06** | **Transactional Outbox & Event Dispatcher** | **Must Have** | Mekanisme penerbitan *domain event* ke NATS JetStream secara atomik bersama transaksi database, lengkap dengan *exponential backoff retry* dan tampilan *Dead Letter Queue* (DLQ) untuk admin. |
| **PLT-07** | **Autentikasi 2FA & SSO (OIDC/Google)** | **Nice to Have** | Dukungan TOTP (Authenticator App) dan Single Sign-On perusahaan (Google Workspace / OIDC) untuk karyawan internal. |
| **PLT-08** | **Multi-Entity / Multi-Company** | **Nice to Have** | Dukungan beberapa entitas legal/NPWP terpisah (misalnya perusahaan induk dan anak usaha/reseller) dalam satu instans aplikasi. |
| **PLT-09** | **Custom Approval Workflow Builder** | **Nice to Have** | Konfigurasi aturan persetujuan berjenjang dinamis (misalnya diskon lebih dari 15% atau PO di atas nominal tertentu otomatis meminta persetujuan direksi). |
| **PLT-10** | **Public REST API & Webhook Outbound** | **Nice to Have** | Manajemen API Key terkelola dan dokumentasi OpenAPI bagi mitra atau sistem internal lain untuk berlangganan event (misalnya `customer.activated`, `invoice.paid`). |

---

### Domain B: BSS — CRM, Produk & Manajemen Pelanggan

| ID | Fitur | Prioritas | Deskripsi & Kriteria Penerimaan |
|---|---|---|---|
| **CRM-01** | **Manajemen Prospek (*Lead Pipeline*)** | **Must Have** | Pencatatan prospek dari berbagai kanal, status tahapan (*New → Survey → Qualified → Converted/Lost*), alasan pembatalan, dan pengaitan ke *sales person*. |
| **CRM-02** | **Cek Jangkauan & Ketersediaan Port ODP** | **Must Have** | Pencarian titik ODP terdekat berdasarkan koordinat GPS alamat calon pelanggan, menampilkan estimasi jarak tarik kabel dan jumlah port ODP yang tersedia. |
| **CRM-03** | **Master Data Pelanggan** | **Must Have** | Profil pelanggan residensial dan korporat (NIK/NPWP, alamat penagihan vs. alamat instalasi, kontak teknis dan keuangan terpisah, lampiran dokumen identitas), mendukung satu pelanggan memiliki banyak titik layanan (*multi-service*). |
| **CRM-04** | **Katalog Produk & Paket Layanan** | **Must Have** | Definisi paket internet (kecepatan *download/upload*, rasio *burst*, batas FUP jika ada, biaya instalasi/OTC, biaya bulanan/MRC, tier SLA, profil RADIUS terkait) serta layanan *add-on* (IP publik statis, sewa router). |
| **CRM-05** | **Siklus Hidup Langganan (*Subscription State Machine*)** | **Must Have** | Transisi status ketat: `Draft → Survey → Pending Install → Active → Suspended (Isolir) → Terminated`. Mencegah transisi ilegal dan mencatat tanggal efektif di setiap perubahan status. |
| **CRM-06** | **Perubahan Layanan (Upgrade, Downgrade, Relokasi, Cuti)** | **Must Have** | Pengajuan perubahan paket (efektif instan dengan prorata atau efektif siklus tagihan berikutnya), pemindahan alamat instalasi (*relocation* memicu Work Order), dan fitur *temporary suspend* atas permintaan pelanggan. |
| **CRM-07** | **Kontrak Layanan & Berita Acara Aktivasi (BAA)** | **Must Have** | Pencatatan masa kontrak minimum (*lock-in period*), perhitungan penalti terminasi dini, serta pembuatan dokumen BAA digital yang ditandatangani saat instalasi selesai. |
| **CRM-08** | **Portal Self-Service Pelanggan** | **Nice to Have** | Aplikasi web/PWA bagi pelanggan untuk melihat riwayat tagihan, membayar via VA/QRIS, melihat status koneksi, membuka tiket gangguan, dan mengajukan *upgrade* paket secara mandiri. |
| **CRM-09** | **Quotation & Proposal Builder (B2B)** | **Nice to Have** | Pembuatan surat penawaran harga PDF otomatis untuk segmen korporat/dedicated lengkap dengan versi revisi dan konversi satu-klik menjadi kontrak. |
| **CRM-10** | **Manajemen Reseller, Mitra & Komisi Sales** | **Nice to Have** | Perhitungan otomatis komisi sales atau bagi hasil mitra/agen berdasarkan aktivasi baru dan pembayaran lunas pelanggan yang direferensikan. |
| **CRM-11** | **Indikator Risiko Churn** | **Nice to Have** | Penandaan otomatis pelanggan berisiko berhenti berdasarkan frekuensi tiket gangguan dalam 30 hari terakhir atau pola keterlambatan pembayaran berulang. |

---

### Domain C: BSS — Billing, Pembayaran, Pajak & Dunning

| ID | Fitur | Prioritas | Deskripsi & Kriteria Penerimaan |
|---|---|---|---|
| **BIL-01** | **Billing Engine Otomatis (Recurring & Prorata)** | **Must Have** | Generasi invoice massal terjadwal (*batch*) untuk model *prepaid* maupun *postpaid*, mendukung siklus penagihan fleksibel (tanggal 1 serentak atau *anniversary date*), serta kalkulasi prorata harian akurat berbasis desimal eksak (`rust_decimal`). |
| **BIL-02** | **Generasi PDF Invoice & Distribusi Otomatis** | **Must Have** | Pembuatan berkas PDF invoice bernomor urut konsisten yang disimpan ke Object Storage dan dikirim otomatis via Email dan WhatsApp Gateway. |
| **BIL-03** | **Integrasi Payment Gateway (VA & QRIS)** | **Must Have** | Pembuatan nomor Virtual Account (statis/dinamis) dan kode QRIS per invoice, serta endpoint *webhook* dengan verifikasi *signature* dan *idempotency key* untuk rekonsiliasi pembayaran *real-time*. |
| **BIL-04** | **Pembayaran Manual, Parsial & Deposit** | **Must Have** | Pencatatan pembayaran transfer bank manual (dengan unggah bukti transfer dan verifikasi finance), dukungan pembayaran sebagian (*partial payment*), serta saldo deposit pelanggan untuk kelebihan bayar (*overpayment*) yang otomatis memotong tagihan berikutnya. |
| **BIL-05** | **Credit Note, Debit Note & Restitusi SLA** | **Must Have** | Penyesuaian tagihan tanpa menghapus histori invoice yang sudah terbit (prinsip akuntansi immutabel), termasuk perhitungan kredit restitusi saat SLA tidak terpenuhi dengan alur persetujuan. |
| **BIL-06** | **Kalkulasi PPN & Ekspor Faktur Pajak** | **Must Have** | Perhitungan PPN yang dapat dikonfigurasi tarifnya (inklusif maupun eksklusif), pemisahan pelanggan ber-NPWP dan non-NPWP (digunggung), serta ekspor data transaksi siap unggah ke sistem pelaporan pajak (Coretax / e-Faktur). |
| **BIL-07** | **Dunning Engine & Auto-Isolir / Auto-Resume** | **Must Have** | Pengingat tagihan bertahap (misalnya H-5, H-1, H+1), perhitungan denda keterlambatan, pengelolaan *grace period* dan *Promise-to-Pay* (penundaan isolir sementara berbatas waktu dengan *audit log*), serta pemicu otomatis event isolir saat jatuh tempo dan buka isolir saat lunas. |
| **BIL-08** | **Multi-Currency Billing** | **Nice to Have** | Penagihan dalam mata uang asing (misalnya USD untuk layanan IP Transit/Cross-Connect/B2B) lengkap dengan pencatatan kurs transaksi dan kurs pajak. |
| **BIL-09** | **Split & Consolidated Billing (Korporat)** | **Nice to Have** | Kemampuan menggabungkan banyak cabang/titik layanan korporat ke dalam satu invoice konsolidasi, atau memecah satu kontrak menjadi beberapa tagihan sesuai pusat biaya (*cost center*). |
| **BIL-10** | **Mesin Promosi, Voucher & Diskon Bertingkat** | **Nice to Have** | Pengaturan promo terbatas (misalnya gratis biaya instalasi, diskon 50% selama 3 bulan pertama, atau skema bayar 10 bulan gratis 2 bulan) yang berhenti otomatis saat masa promo berakhir. |
| **BIL-11** | **Auto-Debit & Rekonsiliasi Mutasi Bank** | **Nice to Have** | Dukungan pembayaran berulang otomatis (kartu kredit/direct debit) serta impor/parsing file mutasi rekening koran bank (CSV/MT940) untuk pencocokan transfer manual secara semi-otomatis. |

---

### Domain D: OSS — Provisioning, Jaringan & IPAM

| ID | Fitur | Prioritas | Deskripsi & Kriteria Penerimaan |
|---|---|---|---|
| **OSS-01** | **Sinkronisasi FreeRADIUS (AAA)** | **Must Have** | Pengelolaan kredensial PPPoE/IPoE, atribut batas bandwidth, IP statis, dan grup isolir pada tabel RADIUS (`radcheck`, `radreply`, `radusergroup`) serta pembacaan log sesi aktif dan pemakaian kuota dari `radacct`. |
| **OSS-02** | **Network Provisioning Worker (RADIUS CoA / Disconnect)** | **Must Have** | Worker Rust terisolasi yang mengonsumsi event NATS JetStream dan mengirim paket RADIUS CoA (RFC 5176) atau *Disconnect-Request* ke BRAS (accel-ppp, MikroTik RouterOS, atau vendor standar lainnya) saat terjadi perubahan kecepatan, isolir, aktivasi ulang, atau terminasi. |
| **OSS-03** | **IPAM (IPv4 & IPv6 Address Management)** | **Must Have** | Pengelolaan hierarki prefix/subnet menggunakan tipe data native `INET`/`CIDR` PostgreSQL, manajemen pool dinamis, alokasi IP statis dan prefix IPv6 PD per layanan, serta pencegahan konflik IP ganda. |
| **OSS-04** | **Inventori Topologi Jaringan (POP, OLT, ODC, ODP)** | **Must Have** | Pendataan infrastruktur jaringan aktif dan pasif: lokasi POP, perangkat BRAS/OLT, slot/port PON, ODC, ODP (koordinat, kapasitas port, rasio splitter), serta pemetaan layanan pelanggan ke port ODP tertentu. |
| **OSS-05** | **Antrean & Log Eksekusi Perintah Jaringan** | **Must Have** | Dasbor pemantauan status seluruh pekerjaan provisioning (*Queued, Running, Succeeded, Failed/Retrying*) beserta detail respons perangkat dan tombol eksekusi ulang (*manual retry*) bagi NOC. |
| **OSS-06** | **Auto-Provisioning OLT Multi-Vendor** | **Nice to Have** | Adapter pluggable untuk mendeteksi ONT baru (*unconfigured ONT*) dan mendorong konfigurasi VLAN, T-CONT/GEM port, serta profil layanan langsung ke OLT (seperti ZTE, C-Data, Huawei) saat teknisi menyelesaikan instalasi. |
| **OSS-07** | **Diagnostik Pelanggan Satu-Klik (NOC/CS Tool)** | **Nice to Have** | Panel diagnostik pada halaman profil layanan yang menampilkan status sesi PPPoE terkini, *uptime*, grafik trafik *real-time*, serta status dan redaman optik (Rx/Tx dBm) ONT dari OLT tanpa perlu login CLI perangkat. |
| **OSS-08** | **Monitoring & Outage Alert Bridge** | **Nice to Have** | Penerimaan webhook dari sistem pemantauan (Zabbix, Prometheus/Alertmanager) untuk membuat tiket gangguan jaringan secara proaktif serta melakukan *impact analysis* guna mendaftar seluruh pelanggan yang terhubung ke OLT/PON/ODP yang padam. |
| **OSS-09** | **Manajemen Layanan B2B / Carrier** | **Nice to Have** | Pencatatan atribut teknis khusus korporat/ISP: nomor ASN, sesi BGP, alokasi VLAN Layer-2/Metro-E, sirkuit *leased line*, dan pelacakan dokumen/order *cross-connect* di data center. |

---

### Domain E: OSS — Ticketing (ITSM/ITIL) & Field Service

| ID | Fitur | Prioritas | Deskripsi & Kriteria Penerimaan |
|---|---|---|---|
| **TKT-01** | **Pemisahan Tiket Insiden & Permintaan Layanan** | **Must Have** | Klasifikasi ketat antara **Insiden** (gangguan koneksi, putus kabel, redaman tinggi) dan **Permintaan Layanan** (pasang baru/PSB, relokasi, ubah perangkat, dismantle) dengan alur status dan formulir masing-masing. |
| **TKT-02** | **Matriks Prioritas Otomatis (Dampak × Urgensi)** | **Must Have** | Penentuan prioritas tiket (P1 Kritis, P2 Tinggi, P3 Sedang, P4 Rendah) secara otomatis berdasarkan kombinasi tingkat dampak (individu vs. korporat VIP vs. massal) dan urgensi. |
| **TKT-03** | **SLA Engine & Peringatan Ambang Batas** | **Must Have** | Perhitungan otomatis *Response Time* dan *Resolution Time* sesuai paket layanan dan kalender operasional (24/7 vs. jam kerja), fitur *SLA Pause* saat status `Pending Customer`, serta notifikasi eskalasi otomatis pada ambang batas 75% dan 90% waktu SLA. |
| **TKT-04** | **Kolaborasi Tiket & Komunikasi** | **Must Have** | Pemisahan tegas antara komentar publik (terkirim ke pelanggan via Email/WA) dan catatan internal (*internal notes* antar CS, NOC, dan teknisi), lampiran berkas, serta tautan ke profil layanan dan perangkat CPE. |
| **TKT-05** | **Work Order & Aplikasi Teknisi (Mobile PWA)** | **Must Have** | Penugasan teknisi lapangan dengan jadwal kunjungan, antarmuka web responsif (PWA) untuk menerima tugas, *check-in* lokasi, memindai *barcode* SN perangkat yang dipasang/diganti, menginput nilai redaman optik, mengunggah foto instalasi, dan mengambil tanda tangan digital pelanggan. |
| **TKT-06** | **Parent-Child Ticketing (*Mass Outage*)** | **Nice to Have** | Pengelompokan puluhan/ratusan tiket keluhan pelanggan ke satu tiket induk (*Parent Incident*) saat terjadi gangguan backbone/OLT; menutup tiket induk otomatis memperbarui dan mengirim notifikasi penyelesaian ke seluruh tiket anak. |
| **TKT-07** | **Auto-Dispatch & Optimasi Rute Teknisi** | **Nice to Have** | Rekomendasi atau penugasan otomatis Work Order berdasarkan kedekatan geografis teknisi, keahlian (*skillset*), dan jumlah beban tugas hari itu. |
| **TKT-08** | **Knowledge Base (KB) & Runbook Terintegrasi** | **Nice to Have** | Basis pengetahuan internal dengan panduan troubleshooting terstruktur yang disarankan otomatis berdasarkan kategori tiket untuk mempercepat penyelesaian di tingkat CS (*First Contact Resolution*). |
| **TKT-09** | **Mode Offline-First pada PWA Teknisi** | **Nice to Have** | Penyimpanan lokal (*IndexedDB*) pada PWA agar teknisi tetap bisa mengisi formulir dan mengambil foto di area tanpa sinyal seluler, lalu melakukan sinkronisasi otomatis saat koneksi kembali. |
| **TKT-10** | **Survei Kepuasan Pelanggan (CSAT/NPS)** | **Nice to Have** | Pengiriman tautan penilaian singkat otomatis via WhatsApp/Email setelah tiket gangguan atau instalasi selesai untuk mengukur performa layanan dan teknisi. |

---

### Domain F: Back-Office — Inventori, CPE Tracking & Procurement

| ID | Fitur | Prioritas | Deskripsi & Kriteria Penerimaan |
|---|---|---|---|
| **INV-01** | **Manajemen Multi-Gudang & Stok Teknisi** | **Must Have** | Pelacakan stok di Gudang Pusat, Gudang Cabang/POP, dan stok berjalan yang dibawa teknisi (*Van Stock*) dengan pencatatan setiap pergerakan masuk/keluar (*stock ledger*). |
| **INV-02** | **Pelacakan CPE Berbasis Serial Number & MAC** | **Must Have** | Pelacakan perangkat aktif (ONT, Router, Switch, OLT card) secara individual per SN/MAC dengan *state machine*: `In Warehouse → Reserved → With Technician → Installed (terikat ke Service ID) → Pulled/Returned → RMA/Scrap`. |
| **INV-03** | **Pelacakan Material Berbasis Kuantitas** | **Must Have** | Pencatatan stok barang habis pakai (*consumables* seperti kabel dropcore per meter, fast connector, patch cord, clamp) yang otomatis terpotong saat teknisi melaporkan pemakaian material pada Work Order. |
| **INV-04** | **Alur Pengadaan Dasar (PR → PO → Goods Receipt)** | **Must Have** | Pembuatan *Purchase Request* (PR) oleh tim operasional/gudang, persetujuan pembelian, penerbitan *Purchase Order* (PO) ke vendor, hingga pencatatan *Goods Receipt* (penerimaan barang + input massal SN) yang otomatis menambah stok gudang. |
| **INV-05** | **Integrasi Dismantle & Penarikan CPE** | **Must Have** | Saat layanan diterminasi, sistem otomatis membuat Work Order penarikan perangkat dan memantau status apakah CPE milik perusahaan sudah dikembalikan ke gudang atau dikenakan denda penggantian. |
| **INV-06** | **3-Way Matching & Manajemen Vendor** | **Nice to Have** | Pencocokan otomatis antara PO, *Goods Receipt*, dan tagihan vendor (*Vendor Bill*) sebelum disetujui untuk dibayar, disertai data harga histori dan evaluasi waktu pengiriman vendor. |
| **INV-07** | **Pelacakan Garansi & Alur RMA** | **Nice to Have** | Pencatatan masa garansi pabrikan per nomor seri perangkat, pembuatan tiket RMA ke distributor, dan pelacakan barang pengganti. |
| **INV-08** | **Reorder Point & Alert Stok Minimum** | **Nice to Have** | Peringatan otomatis ke tim pengadaan apabila stok ONT atau material kritis di gudang tertentu turun di bawah ambang batas minimum. |
| **INV-09** | **Stock Opname Berbasis Barcode** | **Nice to Have** | Modul audit stok berkala dengan pemindaian cepat untuk membandingkan stok fisik dengan catatan sistem beserta jurnal penyesuaian selisih stok. |

---

### Domain G: Back-Office — Akuntansi Sub-Ledger & Pelaporan

| ID | Fitur | Prioritas | Deskripsi & Kriteria Penerimaan |
|---|---|---|---|
| **ACC-01** | **Automated Accounting Sub-Ledger (Double-Entry)** | **Must Have** | Pencatatan jurnal otomatis seimbang (Debit = Kredit) untuk pengakuan piutang (AR), pendapatan (*accrual / deferred revenue*), PPN keluaran, penerimaan kas/bank, nota kredit, serta mutasi nilai persediaan. |
| **ACC-02** | **Laporan Aging Piutang (*Account Receivable Aging*)** | **Must Have** | Pengelompokan piutang belum tertagih berdasarkan umur keterlambatan (0–30, 31–60, 61–90, lebih dari 90 hari) dapat difilter per segmen pelanggan, cabang, dan sales. |
| **ACC-03** | **Dasbor Eksekutif & KPI ISP** | **Must Have** | Visualisasi metrik inti: *Monthly Recurring Revenue* (MRR), *Average Revenue Per User* (ARPU), pertumbuhan pelanggan baru vs. *churn*, rasio kolektibilitas pembayaran, dan tingkat kepatuhan SLA tiket. |
| **ACC-04** | **Ekspor Data Jurnal & Laporan** | **Must Have** | Ekspor data jurnal akuntansi, daftar tagihan, dan laporan stok ke format CSV/XLSX dengan pemetaan *Chart of Accounts* (CoA) agar siap diimpor ke perangkat akuntansi korporat. |
| **ACC-05** | **General Ledger (GL) & Laporan Keuangan Penuh** | **Nice to Have** | Modul akuntansi lengkap mencakup jurnal umum manual, manajemen hutang usaha (AP), buku besar, Neraca, Laporan Laba Rugi, Arus Kas, serta mekanisme tutup buku (*period closing*). |
| **ACC-06** | **Manajemen Aset Tetap & Depresiasi Infrastruktur** | **Nice to Have** | Pencatatan aset kapital (OLT, router core, server, jaringan kabel backbone, kendaraan operasional) lengkap dengan perhitungan penyusutan otomatis bulanan. |
| **ACC-07** | **HR Operasional & Penjadwalan Shift NOC** | **Nice to Have** | Pengelolaan daftar karyawan, penjadwalan shift 24/7 tim NOC dan teknisi lapangan, absensi terintegrasi dengan jadwal tugas, serta rekap lembur/insentif instalasi untuk input penggajian. |

---

## 4. Alur Bisnis End-to-End Kritis

Sistem wajib menjamin integritas data lintas modul pada tiga alur operasional utama berikut:

### 1. Order-to-Activate (Instalasi Pelanggan Baru)
1. Sales mendaftarkan prospek dan memeriksa ketersediaan port ODP terdekat (**CRM-02**).
2. Prospek dikonversi menjadi pelanggan dan langganan berstatus `Pending Install`, memicu pembuatan Tiket Permintaan Layanan PSB dan *Work Order* (**TKT-01**, **TKT-05**).
3. Gudang menyerahkan ONT ke stok teknisi (`With Technician`) (**INV-01**, **INV-02**).
4. Teknisi menyelesaikan pemasangan, memindai SN ONT, menginput redaman optik, mencatat pemakaian kabel dropcore, dan mengambil tanda tangan BAA di PWA (**TKT-05**).
5. Dalam satu transaksi ACID: status layanan berubah menjadi `Active`, SN ONT terikat ke Service ID (`Installed`), stok kabel terpotong, port ODP ditandai terpakai, invoice pertama (biaya instalasi + prorata) diterbitkan, dan event `service.activated` masuk ke tabel *outbox*.
6. *Network Provisioning Worker* mengambil event dari NATS JetStream, mengalokasikan IP dari IPAM, dan mendaftarkan akun pelanggan ke FreeRADIUS (**OSS-01**, **OSS-02**, **OSS-03**).

### 2. Billing-to-Cash & Auto-Isolir
1. *Billing Worker* menerbitkan invoice bulanan dan mengirim tagihan otomatis (**BIL-01**, **BIL-02**).
2. *Dunning Engine* mengirim pengingat jatuh tempo sesuai jadwal (**BIL-07**).
3. Jika melewati tanggal jatuh tempo dan tidak ada *Promise-to-Pay* aktif, layanan otomatis berubah ke `Suspended` dan event `service.suspended` dikirim ke NATS JetStream.
4. *Network Worker* memperbarui grup pelanggan di FreeRADIUS ke profil isolir dan mengirim **RADIUS CoA / Disconnect-Request** ke BRAS (**OSS-02**).
5. Saat pelanggan membayar melalui VA/QRIS, webhook terverifikasi menandai invoice `PAID`, mencatat jurnal AR (**ACC-01**), mengubah layanan kembali ke `Active`, dan memicu *Network Worker* membuka isolir via CoA secara otomatis dalam hitungan detik.

### 3. Incident-to-Resolution (Penanganan Gangguan & Penggantian CPE)
1. Pelanggan melapor atau sistem monitoring memicu tiket Insiden dengan prioritas otomatis dan *SLA Timer* berjalan (**TKT-02**, **TKT-03**).
2. NOC mendiagnosis; jika perlu kunjungan fisik, *Work Order* ditugaskan ke teknisi lapangan (**TKT-05**).
3. Jika ONT pelanggan rusak, teknisi memindai SN ONT baru sebagai pengganti dan menandai ONT lama untuk ditarik (`Pulled → RMA`) sehingga riwayat aset dan konfigurasi jaringan tetap sinkron (**INV-02**).
4. Tiket ditutup setelah konfirmasi koneksi normal; seluruh durasi penanganan, perpindahan perangkat, dan komunikasi terekam dalam *audit trail*.

---

## 5. Persyaratan Non-Fungsional (NFR) & Standar Teknis Rust

| Kategori | Spesifikasi Wajib |
|---|---|
| **Isolasi Kegagalan (*Availability*)** | Server FreeRADIUS dan BRAS beroperasi secara otonom menggunakan basis data AAA lokal/replikasi. Gangguan pada `api-server` atau `billing-worker` tidak boleh mengganggu autentikasi PPPoE yang sedang berjalan. |
| **Integritas Data & Finansial** | Seluruh nominal uang dan pajak wajib menggunakan `rust_decimal` (PostgreSQL `NUMERIC(18,4)`). Semua operasi mutasi saldo, penerbitan invoice, webhook pembayaran, dan perintah jaringan wajib bersifat idempoten (*idempotency key*). |
| **Performa & Konkurensi** | Waktu respons p95 untuk API operasional standar kurang dari 200 ms. *Billing worker* harus mampu menerbitkan minimal 10.000 invoice dalam waktu kurang dari 5 menit tanpa menurunkan responsivitas antarmuka admin. |
| **Keamanan Jaringan & Aplikasi** | TLS 1.3 untuk seluruh komunikasi eksternal; `network-worker` dijalankan sebagai binary terpisah di segmen *management VLAN* tanpa akses publik; validasi input ketat dan pencegahan SQL injection via *compile-time checked queries* (`sqlx`). |
| **Observability & Operasional** | Logging terstruktur berformat JSON (`tracing`) dengan korelasi `trace_id` dari HTTP request hingga *background worker*; ekspor metrik `/metrics` kompatibel Prometheus/VictoriaMetrics (latensi API, kedalaman antrean NATS, tingkat kegagalan CoA); binary Linux statis yang dikelola bersih oleh `systemd`. |
| **Kualitas Kode & Pengujian** | Pengujian unit otomatis untuk seluruh logika prorata, pajak, SLA timer, dan transisi *state machine*; pengujian integrasi terhadap instans PostgreSQL dan NATS JetStream nyata pada pipeline CI. |

---

## 6. Pemetaan Rilis Bertahap

Untuk meminimalkan risiko integrasi dan segera menghasilkan nilai operasional, implementasi dipecah menjadi lima tahap:

| Tahap | Cakupan Fitur | Fokus Utama |
|---|---|---|
| **Fase 1: Fondasi & Core BSS** | `PLT-01..06`, `CRM-03..05`, `BIL-01..06`, `ACC-01..02`, `ACC-04` | Sistem siap digunakan untuk manajemen pelanggan, penagihan otomatis, pembayaran VA/QRIS, pajak, dan pelaporan piutang. |
| **Fase 2: Otomasi OSS Dasar** | `OSS-01..05`, `BIL-07` | Sinkronisasi FreeRADIUS, IPAM, dan eksekusi auto-isolir / auto-resume via RADIUS CoA secara penuh. |
| **Fase 3: Operasional Lapangan & Aset** | `CRM-01..02`, `CRM-06..07`, `TKT-01..05`, `INV-01..05`, `ACC-03` | Siklus lengkap pemasangan baru, penanganan gangguan ber-SLA, PWA teknisi, inventori gudang, pelacakan CPE, dan PR/PO dasar. |
| **Fase 4: Otomasi Jaringan & Skala Bisnis** | `OSS-06..08`, `TKT-06`, `CRM-08`, `PLT-07`, `INV-06..08` | Auto-provisioning OLT, integrasi alert Zabbix/Prometheus (*mass outage*), portal mandiri pelanggan, dan 3-way matching pengadaan. |
| **Fase 5: Ekspansi Enterprise & Korporat** | `BIL-08..11`, `CRM-09..11`, `OSS-09`, `TKT-07..10`, `ACC-05..07`, `PLT-08..10` | Fitur penuh untuk segmen B2B/Carrier, GL akuntansi penuh, manajemen aset tetap, HR/shift, dan analitik lanjutan. |
