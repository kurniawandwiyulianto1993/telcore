import React, { useCallback, useEffect, useState } from 'react';
import { useAuth } from '../auth/AuthContext';

export interface WorkOrderRecord {
  id: string;
  wo_number: string;
  wo_kind: 'psb' | 'incident_replacement' | 'maintenance' | string;
  status: string;
  branch_id?: string | null;
  ticket_id?: string | null;
  subscription_id: string;
  assigned_technician_id: string;
  team_id?: string | null;
  scheduled_at: string;
  accepted_at?: string | null;
  checked_in_at?: string | null;
  checkin_latitude?: number | null;
  checkin_longitude?: number | null;
  optical_rx_dbm?: string | number | null;
  optical_signal_quality?: string | null;
  installed_device_id?: string | null;
  replaced_device_id?: string | null;
  odp_id?: string | null;
  odp_port_number?: number | null;
  first_invoice_id?: string | null;
  baa_signer_name?: string | null;
  baa_signature_data?: string | null;
  installation_photo_keys: string[];
  notes?: string | null;
  completed_at?: string | null;
}

interface PsbCompletionOutcome {
  work_order: WorkOrderRecord;
  subscription_status: string;
  installed_device_id: string;
  installed_serial_number: string;
  odp_assignment_id: string;
  first_invoice_id: string;
  first_invoice_number: string;
  first_invoice_total: string | number;
  provisioning_outbox_id: string;
}

interface IncidentReplacementOutcome {
  work_order: WorkOrderRecord;
  old_device_id: string;
  old_device_status: string;
  new_device_id: string;
  new_device_status: string;
  provisioning_outbox_id: string;
}

export function TechnicianPwaPage(): React.ReactElement {
  const { client, hasPermission } = useAuth();
  const canWrite = hasPermission('field_service:write');

  const [workOrders, setWorkOrders] = useState<WorkOrderRecord[]>([]);
  const [selectedId, setSelectedId] = useState<string>('');
  const [statusFilter, setStatusFilter] = useState<string>('');
  const [kindFilter, setKindFilter] = useState<string>('');
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  // GPS Check-in form state
  const [latitude, setLatitude] = useState('-6.2088');
  const [longitude, setLongitude] = useState('106.8456');

  // Shared optical / material / photo / notes state
  const [opticalRxDbm, setOpticalRxDbm] = useState('-19.5');
  const [materialWarehouseId, setMaterialWarehouseId] = useState('');
  const [materialItemId, setMaterialItemId] = useState('');
  const [materialQuantity, setMaterialQuantity] = useState('');
  const [photoKeysInput, setPhotoKeysInput] = useState('field/wo/install-ont.jpg');
  const [notes, setNotes] = useState('');

  // PSB completion fields
  const [cpeSerialNumber, setCpeSerialNumber] = useState('');
  const [odpId, setOdpId] = useState('');
  const [odpPortNumber, setOdpPortNumber] = useState('1');
  const [baaSignerName, setBaaSignerName] = useState('');
  const [baaSignatureData, setBaaSignatureData] = useState('');

  // Incident ONT replacement fields
  const [oldCpeSerialNumber, setOldCpeSerialNumber] = useState('');
  const [newCpeSerialNumber, setNewCpeSerialNumber] = useState('');

  const [psbOutcome, setPsbOutcome] = useState<PsbCompletionOutcome | null>(null);
  const [replacementOutcome, setReplacementOutcome] = useState<IncidentReplacementOutcome | null>(
    null,
  );

  const loadWorkOrders = useCallback(async () => {
    setError(null);
    const params = new URLSearchParams();
    if (statusFilter) params.set('status', statusFilter);
    if (kindFilter) params.set('wo_kind', kindFilter);
    const qs = params.toString();
    const url = qs
      ? `/api/v1/field-service/work-orders?${qs}`
      : '/api/v1/field-service/work-orders';
    try {
      const data = await client.request<WorkOrderRecord[]>(url);
      const list = Array.isArray(data) ? data : [];
      setWorkOrders(list);
      setSelectedId((prev) => {
        if (prev && list.some((wo) => wo.id === prev)) return prev;
        return list[0]?.id ?? '';
      });
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal memuat daftar Work Order');
    }
  }, [client, kindFilter, statusFilter]);

  useEffect(() => {
    void loadWorkOrders();
  }, [loadWorkOrders]);

  const selectedWo = workOrders.find((wo) => wo.id === selectedId) ?? null;

  const parseMaterials = () => {
    if (materialWarehouseId.trim() && materialItemId.trim() && materialQuantity.trim()) {
      return [
        {
          warehouse_id: materialWarehouseId.trim(),
          item_id: materialItemId.trim(),
          quantity: materialQuantity.trim(),
        },
      ];
    }
    return [];
  };

  const parsePhotoKeys = () =>
    photoKeysInput
      .split(',')
      .map((s) => s.trim())
      .filter((s) => s.length > 0);

  const onCaptureGps = () => {
    if (!navigator.geolocation) {
      setError('Perangkat tidak mendukung Geolocation API; isi koordinat secara manual.');
      return;
    }
    navigator.geolocation.getCurrentPosition(
      (pos) => {
        setLatitude(pos.coords.latitude.toFixed(6));
        setLongitude(pos.coords.longitude.toFixed(6));
        setMessage('Koordinat GPS berhasil diambil dari perangkat.');
      },
      () => {
        setError('Gagal mengambil lokasi GPS otomatis; silakan isi latitude/longitude manual.');
      },
    );
  };

  const onAccept = async (wo: WorkOrderRecord) => {
    setBusy(true);
    setError(null);
    setMessage(null);
    try {
      await client.request<WorkOrderRecord>(
        `/api/v1/field-service/work-orders/${wo.id}/accept`,
        { method: 'POST' },
      );
      setMessage(`Work Order ${wo.wo_number} diterima oleh teknisi.`);
      await loadWorkOrders();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal menerima Work Order');
    } finally {
      setBusy(false);
    }
  };

  const onCheckin = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!selectedWo) return;
    setBusy(true);
    setError(null);
    setMessage(null);
    try {
      await client.request<WorkOrderRecord>(
        `/api/v1/field-service/work-orders/${selectedWo.id}/checkin`,
        {
          method: 'POST',
          body: JSON.stringify({
            latitude: Number(latitude),
            longitude: Number(longitude),
          }),
        },
      );
      setMessage(`Check-in GPS berhasil untuk ${selectedWo.wo_number}.`);
      await loadWorkOrders();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal melakukan check-in GPS');
    } finally {
      setBusy(false);
    }
  };

  const onCompletePsb = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!selectedWo) return;
    setBusy(true);
    setError(null);
    setMessage(null);
    setPsbOutcome(null);
    try {
      const outcome = await client.request<PsbCompletionOutcome>(
        `/api/v1/field-service/work-orders/${selectedWo.id}/complete-psb`,
        {
          method: 'POST',
          body: JSON.stringify({
            cpe_serial_number: cpeSerialNumber.trim(),
            odp_id: odpId.trim(),
            odp_port_number: Number(odpPortNumber),
            optical_rx_dbm: opticalRxDbm.trim(),
            materials: parseMaterials(),
            installation_photo_keys: parsePhotoKeys(),
            baa_signer_name: baaSignerName.trim(),
            baa_signature_data: baaSignatureData.trim(),
            notes: notes.trim() || undefined,
          }),
        },
      );
      setPsbOutcome(outcome);
      setMessage(
        `PSB ${selectedWo.wo_number} selesai! Langganan ${outcome.subscription_status}, Invoice pertama ${outcome.first_invoice_number}.`,
      );
      await loadWorkOrders();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal menyelesaikan Work Order PSB');
    } finally {
      setBusy(false);
    }
  };

  const onCompleteReplacement = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!selectedWo) return;
    setBusy(true);
    setError(null);
    setMessage(null);
    setReplacementOutcome(null);
    try {
      const outcome = await client.request<IncidentReplacementOutcome>(
        `/api/v1/field-service/work-orders/${selectedWo.id}/complete-replacement`,
        {
          method: 'POST',
          body: JSON.stringify({
            old_cpe_serial_number: oldCpeSerialNumber.trim(),
            new_cpe_serial_number: newCpeSerialNumber.trim(),
            optical_rx_dbm: opticalRxDbm.trim(),
            materials: parseMaterials(),
            installation_photo_keys: parsePhotoKeys(),
            notes: notes.trim() || undefined,
          }),
        },
      );
      setReplacementOutcome(outcome);
      setMessage(
        `Penggantian ONT ${selectedWo.wo_number} selesai! ONT lama berstatus ${outcome.old_device_status}, ONT baru ${outcome.new_device_status}.`,
      );
      await loadWorkOrders();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal menyelesaikan penggantian ONT');
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="card">
      <h2>Mobile PWA Teknisi Lapangan — Work Order &amp; Order-to-Activate</h2>
      {!canWrite && (
        <div className="status-banner" role="note">
          Mode Read-Only: Anda hanya dapat memantau daftar Work Order lapangan.
        </div>
      )}
      {message && <div className="status-banner">{message}</div>}
      {error && <div className="error-banner">{error}</div>}

      <div className="form-grid" style={{ marginBottom: 16 }}>
        <div className="field">
          <label htmlFor="wo-filter-status">Filter Status</label>
          <select
            id="wo-filter-status"
            value={statusFilter}
            onChange={(e) => setStatusFilter(e.target.value)}
          >
            <option value="">Semua Status</option>
            <option value="assigned">Assigned</option>
            <option value="accepted">Accepted</option>
            <option value="checked_in">Checked In</option>
            <option value="completed">Completed</option>
          </select>
        </div>
        <div className="field">
          <label htmlFor="wo-filter-kind">Jenis Work Order</label>
          <select
            id="wo-filter-kind"
            value={kindFilter}
            onChange={(e) => setKindFilter(e.target.value)}
          >
            <option value="">Semua Jenis</option>
            <option value="psb">PSB (Order-to-Activate)</option>
            <option value="incident_replacement">Incident (Ganti ONT)</option>
            <option value="maintenance">Maintenance</option>
          </select>
        </div>
      </div>

      <table className="data-table" style={{ marginBottom: 20 }}>
        <thead>
          <tr>
            <th>No. WO</th>
            <th>Jenis</th>
            <th>Status</th>
            <th>Jadwal</th>
            <th>Redaman (dBm)</th>
            <th>Aksi</th>
          </tr>
        </thead>
        <tbody>
          {workOrders.length === 0 ? (
            <tr>
              <td colSpan={6}>Belum ada Work Order yang ditugaskan.</td>
            </tr>
          ) : (
            workOrders.map((wo) => (
              <tr key={wo.id}>
                <td>{wo.wo_number}</td>
                <td>{wo.wo_kind}</td>
                <td>{wo.status}</td>
                <td>{wo.scheduled_at}</td>
                <td>
                  {wo.optical_rx_dbm != null
                    ? `${wo.optical_rx_dbm} dBm (${wo.optical_signal_quality ?? '-'})`
                    : '-'}
                </td>
                <td>
                  <button
                    type="button"
                    className="btn-secondary"
                    onClick={() => setSelectedId(wo.id)}
                  >
                    {selectedId === wo.id ? 'Dipilih' : 'Pilih'}
                  </button>
                  {canWrite && wo.status === 'assigned' && (
                    <button
                      type="button"
                      className="btn-primary"
                      disabled={busy}
                      onClick={() => void onAccept(wo)}
                      style={{ marginLeft: 8 }}
                    >
                      Terima Tugas
                    </button>
                  )}
                </td>
              </tr>
            ))
          )}
        </tbody>
      </table>

      {selectedWo && canWrite && (
        <div style={{ display: 'grid', gap: 16 }}>
          <div className="card">
            <h3>
              Detail &amp; Check-in GPS — {selectedWo.wo_number} ({selectedWo.status})
            </h3>
            <form className="form-grid" onSubmit={onCheckin}>
              <div className="field">
                <label htmlFor="wo-lat">Latitude GPS</label>
                <input
                  id="wo-lat"
                  value={latitude}
                  onChange={(e) => setLatitude(e.target.value)}
                  required
                />
              </div>
              <div className="field">
                <label htmlFor="wo-lng">Longitude GPS</label>
                <input
                  id="wo-lng"
                  value={longitude}
                  onChange={(e) => setLongitude(e.target.value)}
                  required
                />
              </div>
              <div style={{ display: 'flex', gap: 8, alignItems: 'end' }}>
                <button type="button" className="btn-secondary" onClick={onCaptureGps}>
                  Ambil GPS Perangkat
                </button>
                <button type="submit" className="btn-primary" disabled={busy}>
                  Check-in Lokasi GPS
                </button>
              </div>
            </form>
          </div>

          {selectedWo.wo_kind === 'psb' && (
            <div className="card">
              <h3>Penyelesaian PSB (Order-to-Activate + BAA Digital)</h3>
              <form className="form-grid" onSubmit={onCompletePsb}>
                <div className="field">
                  <label htmlFor="psb-cpe-sn">Scan / Input SN CPE (ONT)</label>
                  <input
                    id="psb-cpe-sn"
                    value={cpeSerialNumber}
                    onChange={(e) => setCpeSerialNumber(e.target.value)}
                    placeholder="ZTEG-PSB-0001"
                    required
                  />
                </div>
                <div className="field">
                  <label htmlFor="psb-odp-id">ODP ID</label>
                  <input
                    id="psb-odp-id"
                    value={odpId}
                    onChange={(e) => setOdpId(e.target.value)}
                    placeholder="UUID ODP"
                    required
                  />
                </div>
                <div className="field">
                  <label htmlFor="psb-odp-port">Nomor Port ODP</label>
                  <input
                    id="psb-odp-port"
                    type="number"
                    min={1}
                    value={odpPortNumber}
                    onChange={(e) => setOdpPortNumber(e.target.value)}
                    required
                  />
                </div>
                <div className="field">
                  <label htmlFor="psb-optical-dbm">Redaman Optik Rx (dBm)</label>
                  <input
                    id="psb-optical-dbm"
                    value={opticalRxDbm}
                    onChange={(e) => setOpticalRxDbm(e.target.value)}
                    placeholder="-19.5"
                    required
                  />
                </div>
                <div className="field">
                  <label htmlFor="psb-mat-wh">Gudang Material Dropcore (Opsional)</label>
                  <input
                    id="psb-mat-wh"
                    value={materialWarehouseId}
                    onChange={(e) => setMaterialWarehouseId(e.target.value)}
                    placeholder="UUID Gudang / Mobil Teknisi"
                  />
                </div>
                <div className="field">
                  <label htmlFor="psb-mat-item">Item ID Material Dropcore (Opsional)</label>
                  <input
                    id="psb-mat-item"
                    value={materialItemId}
                    onChange={(e) => setMaterialItemId(e.target.value)}
                    placeholder="UUID Item Dropcore"
                  />
                </div>
                <div className="field">
                  <label htmlFor="psb-mat-qty">Jumlah Material (Meter/Unit)</label>
                  <input
                    id="psb-mat-qty"
                    value={materialQuantity}
                    onChange={(e) => setMaterialQuantity(e.target.value)}
                    placeholder="100"
                  />
                </div>
                <div className="field">
                  <label htmlFor="psb-photos">Kunci Foto Instalasi (pisah koma)</label>
                  <input
                    id="psb-photos"
                    value={photoKeysInput}
                    onChange={(e) => setPhotoKeysInput(e.target.value)}
                    placeholder="field/wo/ont.jpg, field/wo/odp.jpg"
                  />
                </div>
                <div className="field">
                  <label htmlFor="psb-baa-signer">Nama Penandatangan BAA</label>
                  <input
                    id="psb-baa-signer"
                    value={baaSignerName}
                    onChange={(e) => setBaaSignerName(e.target.value)}
                    placeholder="Budi Santoso"
                    required
                  />
                </div>
                <div className="field">
                  <label htmlFor="psb-baa-sig">Tanda Tangan Digital BAA</label>
                  <input
                    id="psb-baa-sig"
                    value={baaSignatureData}
                    onChange={(e) => setBaaSignatureData(e.target.value)}
                    placeholder="data:image/png;base64,..."
                    required
                  />
                </div>
                <div className="field">
                  <label htmlFor="psb-notes">Catatan Lapangan</label>
                  <input
                    id="psb-notes"
                    value={notes}
                    onChange={(e) => setNotes(e.target.value)}
                    placeholder="Instalasi rapi, redaman optimal"
                  />
                </div>
                <button type="submit" className="btn-primary" disabled={busy}>
                  Selesaikan PSB &amp; Aktivasi
                </button>
              </form>

              {psbOutcome && (
                <div className="status-banner" style={{ marginTop: 12 }}>
                  <strong>Aktivasi Berhasil:</strong> Status Langganan{' '}
                  <code>{psbOutcome.subscription_status}</code> | CPE{' '}
                  <code>{psbOutcome.installed_serial_number}</code> | Invoice{' '}
                  <code>{psbOutcome.first_invoice_number}</code> (Rp {psbOutcome.first_invoice_total}
                  ) | Provisioning Outbox <code>{psbOutcome.provisioning_outbox_id}</code>
                </div>
              )}
            </div>
          )}

          {selectedWo.wo_kind === 'incident_replacement' && (
            <div className="card">
              <h3>Penggantian ONT Rusak (Incident-to-Resolution)</h3>
              <form className="form-grid" onSubmit={onCompleteReplacement}>
                <div className="field">
                  <label htmlFor="rep-old-sn">SN ONT Lama (Rusak)</label>
                  <input
                    id="rep-old-sn"
                    value={oldCpeSerialNumber}
                    onChange={(e) => setOldCpeSerialNumber(e.target.value)}
                    placeholder="ZTEG-OLD-0001"
                    required
                  />
                </div>
                <div className="field">
                  <label htmlFor="rep-new-sn">SN ONT Baru (Pengganti)</label>
                  <input
                    id="rep-new-sn"
                    value={newCpeSerialNumber}
                    onChange={(e) => setNewCpeSerialNumber(e.target.value)}
                    placeholder="ZTEG-NEW-0002"
                    required
                  />
                </div>
                <div className="field">
                  <label htmlFor="rep-optical-dbm">Redaman Optik Rx (dBm)</label>
                  <input
                    id="rep-optical-dbm"
                    value={opticalRxDbm}
                    onChange={(e) => setOpticalRxDbm(e.target.value)}
                    placeholder="-20.1"
                    required
                  />
                </div>
                <div className="field">
                  <label htmlFor="rep-photos">Kunci Foto Penggantian</label>
                  <input
                    id="rep-photos"
                    value={photoKeysInput}
                    onChange={(e) => setPhotoKeysInput(e.target.value)}
                  />
                </div>
                <div className="field">
                  <label htmlFor="rep-notes">Catatan Incident</label>
                  <input
                    id="rep-notes"
                    value={notes}
                    onChange={(e) => setNotes(e.target.value)}
                    placeholder="ONT lama LOS, diganti unit baru"
                  />
                </div>
                <button type="submit" className="btn-primary" disabled={busy}>
                  Selesaikan Penggantian ONT
                </button>
              </form>

              {replacementOutcome && (
                <div className="status-banner" style={{ marginTop: 12 }}>
                  <strong>Penggantian Berhasil:</strong> ONT Lama{' '}
                  <code>{replacementOutcome.old_device_status}</code> | ONT Baru{' '}
                  <code>{replacementOutcome.new_device_status}</code> | Provisioning Outbox{' '}
                  <code>{replacementOutcome.provisioning_outbox_id}</code>
                </div>
              )}
            </div>
          )}
        </div>
      )}
    </section>
  );
}
