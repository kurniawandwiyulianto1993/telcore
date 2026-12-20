import type React from 'react';
import { useCallback, useEffect, useState } from 'react';
import { useAuth } from '../auth/AuthContext';
import { GpsCheckinForm } from '../features/field-service/GpsCheckinForm';
import { IncidentReplacementForm } from '../features/field-service/IncidentReplacementForm';
import { PsbCompletionForm } from '../features/field-service/PsbCompletionForm';
import { WorkOrderTable } from '../features/field-service/WorkOrderTable';
import {
  acceptWorkOrder,
  checkinWorkOrder,
  completePsbWorkOrder,
  completeReplacementWorkOrder,
  fetchWorkOrders,
} from '../features/field-service/api';
import type {
  IncidentReplacementOutcome,
  PsbCompletionOutcome,
  WorkOrderRecord,
} from '../features/field-service/types';

export type { WorkOrderRecord };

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

  const [latitude, setLatitude] = useState('-6.2088');
  const [longitude, setLongitude] = useState('106.8456');
  const [opticalRxDbm, setOpticalRxDbm] = useState('-19.5');
  const [materialWarehouseId, setMaterialWarehouseId] = useState('');
  const [materialItemId, setMaterialItemId] = useState('');
  const [materialQuantity, setMaterialQuantity] = useState('');
  const [photoKeysInput, setPhotoKeysInput] = useState('field/wo/install-ont.jpg');
  const [notes, setNotes] = useState('');

  const [cpeSerialNumber, setCpeSerialNumber] = useState('');
  const [odpId, setOdpId] = useState('');
  const [odpPortNumber, setOdpPortNumber] = useState('1');
  const [baaSignerName, setBaaSignerName] = useState('');
  const [baaSignatureData, setBaaSignatureData] = useState('');

  const [oldCpeSerialNumber, setOldCpeSerialNumber] = useState('');
  const [newCpeSerialNumber, setNewCpeSerialNumber] = useState('');

  const [psbOutcome, setPsbOutcome] = useState<PsbCompletionOutcome | null>(null);
  const [replacementOutcome, setReplacementOutcome] = useState<IncidentReplacementOutcome | null>(
    null,
  );

  const loadWorkOrders = useCallback(async () => {
    setError(null);
    try {
      const list = await fetchWorkOrders(client, statusFilter, kindFilter);
      setWorkOrders(list);
      setSelectedId((prev) =>
        prev && list.some((wo) => wo.id === prev) ? prev : (list[0]?.id ?? ''),
      );
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal memuat daftar Work Order');
    }
  }, [client, kindFilter, statusFilter]);

  useEffect(() => {
    void loadWorkOrders();
  }, [loadWorkOrders]);

  const selectedWo = workOrders.find((wo) => wo.id === selectedId) ?? null;

  const parseMaterials = () =>
    materialWarehouseId.trim() && materialItemId.trim() && materialQuantity.trim()
      ? [
          {
            warehouse_id: materialWarehouseId.trim(),
            item_id: materialItemId.trim(),
            quantity: materialQuantity.trim(),
          },
        ]
      : [];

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
      await acceptWorkOrder(client, wo.id);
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
      await checkinWorkOrder(client, selectedWo.id, Number(latitude), Number(longitude));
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
      const outcome = await completePsbWorkOrder(client, selectedWo.id, {
        cpe_serial_number: cpeSerialNumber.trim(),
        odp_id: odpId.trim(),
        odp_port_number: Number(odpPortNumber),
        optical_rx_dbm: opticalRxDbm.trim(),
        materials: parseMaterials(),
        installation_photo_keys: parsePhotoKeys(),
        baa_signer_name: baaSignerName.trim(),
        baa_signature_data: baaSignatureData.trim(),
        notes: notes.trim() || undefined,
      });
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
      const outcome = await completeReplacementWorkOrder(client, selectedWo.id, {
        old_cpe_serial_number: oldCpeSerialNumber.trim(),
        new_cpe_serial_number: newCpeSerialNumber.trim(),
        optical_rx_dbm: opticalRxDbm.trim(),
        materials: parseMaterials(),
        installation_photo_keys: parsePhotoKeys(),
        notes: notes.trim() || undefined,
      });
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

      <WorkOrderTable
        workOrders={workOrders}
        selectedId={selectedId}
        canWrite={canWrite}
        busy={busy}
        onSelect={setSelectedId}
        onAccept={(wo) => void onAccept(wo)}
      />

      {selectedWo && canWrite && (
        <div style={{ display: 'grid', gap: 16 }}>
          <GpsCheckinForm
            workOrder={selectedWo}
            latitude={latitude}
            longitude={longitude}
            busy={busy}
            onLatitudeChange={setLatitude}
            onLongitudeChange={setLongitude}
            onCaptureGps={onCaptureGps}
            onSubmit={(e) => void onCheckin(e)}
          />

          {selectedWo.wo_kind === 'psb' && (
            <PsbCompletionForm
              busy={busy}
              cpeSerialNumber={cpeSerialNumber}
              odpId={odpId}
              odpPortNumber={odpPortNumber}
              opticalRxDbm={opticalRxDbm}
              materialWarehouseId={materialWarehouseId}
              materialItemId={materialItemId}
              materialQuantity={materialQuantity}
              photoKeysInput={photoKeysInput}
              baaSignerName={baaSignerName}
              baaSignatureData={baaSignatureData}
              notes={notes}
              psbOutcome={psbOutcome}
              onChange={{
                cpeSerialNumber: setCpeSerialNumber,
                odpId: setOdpId,
                odpPortNumber: setOdpPortNumber,
                opticalRxDbm: setOpticalRxDbm,
                materialWarehouseId: setMaterialWarehouseId,
                materialItemId: setMaterialItemId,
                materialQuantity: setMaterialQuantity,
                photoKeysInput: setPhotoKeysInput,
                baaSignerName: setBaaSignerName,
                baaSignatureData: setBaaSignatureData,
                notes: setNotes,
              }}
              onSubmit={(e) => void onCompletePsb(e)}
            />
          )}

          {selectedWo.wo_kind === 'incident_replacement' && (
            <IncidentReplacementForm
              busy={busy}
              oldCpeSerialNumber={oldCpeSerialNumber}
              newCpeSerialNumber={newCpeSerialNumber}
              opticalRxDbm={opticalRxDbm}
              photoKeysInput={photoKeysInput}
              notes={notes}
              replacementOutcome={replacementOutcome}
              onChange={{
                oldCpeSerialNumber: setOldCpeSerialNumber,
                newCpeSerialNumber: setNewCpeSerialNumber,
                opticalRxDbm: setOpticalRxDbm,
                photoKeysInput: setPhotoKeysInput,
                notes: setNotes,
              }}
              onSubmit={(e) => void onCompleteReplacement(e)}
            />
          )}
        </div>
      )}
    </section>
  );
}
