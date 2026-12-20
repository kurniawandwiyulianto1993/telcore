import type React from 'react';
import type { WorkOrderRecord } from './types';

interface WorkOrderTableProps {
  workOrders: WorkOrderRecord[];
  selectedId: string;
  canWrite: boolean;
  busy: boolean;
  onSelect: (id: string) => void;
  onAccept: (wo: WorkOrderRecord) => void;
}

export function WorkOrderTable({
  workOrders,
  selectedId,
  canWrite,
  busy,
  onSelect,
  onAccept,
}: WorkOrderTableProps): React.ReactElement {
  return (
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
                <button type="button" className="btn-secondary" onClick={() => onSelect(wo.id)}>
                  {selectedId === wo.id ? 'Dipilih' : 'Pilih'}
                </button>
                {canWrite && wo.status === 'assigned' && (
                  <button
                    type="button"
                    className="btn-primary"
                    disabled={busy}
                    onClick={() => onAccept(wo)}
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
  );
}
