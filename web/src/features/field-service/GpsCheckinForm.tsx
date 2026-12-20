import type React from 'react';
import type { WorkOrderRecord } from './types';

interface GpsCheckinFormProps {
  workOrder: WorkOrderRecord;
  latitude: string;
  longitude: string;
  busy: boolean;
  onLatitudeChange: (v: string) => void;
  onLongitudeChange: (v: string) => void;
  onCaptureGps: () => void;
  onSubmit: (e: React.FormEvent) => void;
}

export function GpsCheckinForm({
  workOrder,
  latitude,
  longitude,
  busy,
  onLatitudeChange,
  onLongitudeChange,
  onCaptureGps,
  onSubmit,
}: GpsCheckinFormProps): React.ReactElement {
  return (
    <div className="card">
      <h3>
        Detail &amp; Check-in GPS — {workOrder.wo_number} ({workOrder.status})
      </h3>
      <form className="form-grid" onSubmit={onSubmit}>
        <div className="field">
          <label htmlFor="wo-lat">Latitude GPS</label>
          <input
            id="wo-lat"
            value={latitude}
            onChange={(e) => onLatitudeChange(e.target.value)}
            required
          />
        </div>
        <div className="field">
          <label htmlFor="wo-lng">Longitude GPS</label>
          <input
            id="wo-lng"
            value={longitude}
            onChange={(e) => onLongitudeChange(e.target.value)}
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
  );
}
