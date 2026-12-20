import type React from 'react';
import type { PsbCompletionOutcome } from './types';

interface PsbCompletionFormProps {
  busy: boolean;
  cpeSerialNumber: string;
  odpId: string;
  odpPortNumber: string;
  opticalRxDbm: string;
  materialWarehouseId: string;
  materialItemId: string;
  materialQuantity: string;
  photoKeysInput: string;
  baaSignerName: string;
  baaSignatureData: string;
  notes: string;
  psbOutcome: PsbCompletionOutcome | null;
  onChange: {
    cpeSerialNumber: (v: string) => void;
    odpId: (v: string) => void;
    odpPortNumber: (v: string) => void;
    opticalRxDbm: (v: string) => void;
    materialWarehouseId: (v: string) => void;
    materialItemId: (v: string) => void;
    materialQuantity: (v: string) => void;
    photoKeysInput: (v: string) => void;
    baaSignerName: (v: string) => void;
    baaSignatureData: (v: string) => void;
    notes: (v: string) => void;
  };
  onSubmit: (e: React.FormEvent) => void;
}

export function PsbCompletionForm({
  busy,
  cpeSerialNumber,
  odpId,
  odpPortNumber,
  opticalRxDbm,
  materialWarehouseId,
  materialItemId,
  materialQuantity,
  photoKeysInput,
  baaSignerName,
  baaSignatureData,
  notes,
  psbOutcome,
  onChange,
  onSubmit,
}: PsbCompletionFormProps): React.ReactElement {
  return (
    <div className="card">
      <h3>Penyelesaian PSB (Order-to-Activate + BAA Digital)</h3>
      <form className="form-grid" onSubmit={onSubmit}>
        <div className="field">
          <label htmlFor="psb-cpe-sn">Scan / Input SN CPE (ONT)</label>
          <input
            id="psb-cpe-sn"
            value={cpeSerialNumber}
            onChange={(e) => onChange.cpeSerialNumber(e.target.value)}
            placeholder="ZTEG-PSB-0001"
            required
          />
        </div>
        <div className="field">
          <label htmlFor="psb-odp-id">ODP ID</label>
          <input
            id="psb-odp-id"
            value={odpId}
            onChange={(e) => onChange.odpId(e.target.value)}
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
            onChange={(e) => onChange.odpPortNumber(e.target.value)}
            required
          />
        </div>
        <div className="field">
          <label htmlFor="psb-optical-dbm">Redaman Optik Rx (dBm)</label>
          <input
            id="psb-optical-dbm"
            value={opticalRxDbm}
            onChange={(e) => onChange.opticalRxDbm(e.target.value)}
            placeholder="-19.5"
            required
          />
        </div>
        <div className="field">
          <label htmlFor="psb-mat-wh">Gudang Material Dropcore (Opsional)</label>
          <input
            id="psb-mat-wh"
            value={materialWarehouseId}
            onChange={(e) => onChange.materialWarehouseId(e.target.value)}
            placeholder="UUID Gudang / Mobil Teknisi"
          />
        </div>
        <div className="field">
          <label htmlFor="psb-mat-item">Item ID Material Dropcore (Opsional)</label>
          <input
            id="psb-mat-item"
            value={materialItemId}
            onChange={(e) => onChange.materialItemId(e.target.value)}
            placeholder="UUID Item Dropcore"
          />
        </div>
        <div className="field">
          <label htmlFor="psb-mat-qty">Jumlah Material (Meter/Unit)</label>
          <input
            id="psb-mat-qty"
            value={materialQuantity}
            onChange={(e) => onChange.materialQuantity(e.target.value)}
            placeholder="100"
          />
        </div>
        <div className="field">
          <label htmlFor="psb-photos">Kunci Foto Instalasi (pisah koma)</label>
          <input
            id="psb-photos"
            value={photoKeysInput}
            onChange={(e) => onChange.photoKeysInput(e.target.value)}
            placeholder="field/wo/ont.jpg, field/wo/odp.jpg"
          />
        </div>
        <div className="field">
          <label htmlFor="psb-baa-signer">Nama Penandatangan BAA</label>
          <input
            id="psb-baa-signer"
            value={baaSignerName}
            onChange={(e) => onChange.baaSignerName(e.target.value)}
            placeholder="Budi Santoso"
            required
          />
        </div>
        <div className="field">
          <label htmlFor="psb-baa-sig">Tanda Tangan Digital BAA</label>
          <input
            id="psb-baa-sig"
            value={baaSignatureData}
            onChange={(e) => onChange.baaSignatureData(e.target.value)}
            placeholder="data:image/png;base64,..."
            required
          />
        </div>
        <div className="field">
          <label htmlFor="psb-notes">Catatan Lapangan</label>
          <input
            id="psb-notes"
            value={notes}
            onChange={(e) => onChange.notes(e.target.value)}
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
          <code>{psbOutcome.first_invoice_number}</code> (Rp {psbOutcome.first_invoice_total}) |
          Provisioning Outbox <code>{psbOutcome.provisioning_outbox_id}</code>
        </div>
      )}
    </div>
  );
}
