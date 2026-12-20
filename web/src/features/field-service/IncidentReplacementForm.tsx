import type React from 'react';
import type { IncidentReplacementOutcome } from './types';

interface IncidentReplacementFormProps {
  busy: boolean;
  oldCpeSerialNumber: string;
  newCpeSerialNumber: string;
  opticalRxDbm: string;
  photoKeysInput: string;
  notes: string;
  replacementOutcome: IncidentReplacementOutcome | null;
  onChange: {
    oldCpeSerialNumber: (v: string) => void;
    newCpeSerialNumber: (v: string) => void;
    opticalRxDbm: (v: string) => void;
    photoKeysInput: (v: string) => void;
    notes: (v: string) => void;
  };
  onSubmit: (e: React.FormEvent) => void;
}

export function IncidentReplacementForm({
  busy,
  oldCpeSerialNumber,
  newCpeSerialNumber,
  opticalRxDbm,
  photoKeysInput,
  notes,
  replacementOutcome,
  onChange,
  onSubmit,
}: IncidentReplacementFormProps): React.ReactElement {
  return (
    <div className="card">
      <h3>Penggantian ONT Rusak (Incident-to-Resolution)</h3>
      <form className="form-grid" onSubmit={onSubmit}>
        <div className="field">
          <label htmlFor="rep-old-sn">SN ONT Lama (Rusak)</label>
          <input
            id="rep-old-sn"
            value={oldCpeSerialNumber}
            onChange={(e) => onChange.oldCpeSerialNumber(e.target.value)}
            placeholder="ZTEG-OLD-0001"
            required
          />
        </div>
        <div className="field">
          <label htmlFor="rep-new-sn">SN ONT Baru (Pengganti)</label>
          <input
            id="rep-new-sn"
            value={newCpeSerialNumber}
            onChange={(e) => onChange.newCpeSerialNumber(e.target.value)}
            placeholder="ZTEG-NEW-0002"
            required
          />
        </div>
        <div className="field">
          <label htmlFor="rep-optical-dbm">Redaman Optik Rx (dBm)</label>
          <input
            id="rep-optical-dbm"
            value={opticalRxDbm}
            onChange={(e) => onChange.opticalRxDbm(e.target.value)}
            placeholder="-20.1"
            required
          />
        </div>
        <div className="field">
          <label htmlFor="rep-photos">Kunci Foto Penggantian</label>
          <input
            id="rep-photos"
            value={photoKeysInput}
            onChange={(e) => onChange.photoKeysInput(e.target.value)}
          />
        </div>
        <div className="field">
          <label htmlFor="rep-notes">Catatan Incident</label>
          <input
            id="rep-notes"
            value={notes}
            onChange={(e) => onChange.notes(e.target.value)}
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
  );
}
