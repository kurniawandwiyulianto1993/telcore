import type React from 'react';
import { useCallback, useEffect, useState } from 'react';
import type { components } from '../api/schema';
import { useAuth } from '../auth/AuthContext';

type AuditLogRow = components['schemas']['AuditLogRecord'];
type OutboxDlqRow = components['schemas']['OutboxEventRecord'];

export function AuditPage(): React.ReactElement {
  const { client, hasPermission } = useAuth();
  const [logs, setLogs] = useState<AuditLogRow[]>([]);
  const [dlq, setDlq] = useState<OutboxDlqRow[]>([]);
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const canRequeue = hasPermission('outbox:requeue');

  const loadData = useCallback(async () => {
    try {
      const [auditRes, dlqRes] = await Promise.all([
        client.request<AuditLogRow[]>('/api/v1/audit-logs'),
        client.request<OutboxDlqRow[]>('/api/v1/admin/outbox/dlq'),
      ]);
      setLogs(Array.isArray(auditRes) ? auditRes : []);
      setDlq(Array.isArray(dlqRes) ? dlqRes : []);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal memuat audit log / DLQ');
    }
  }, [client]);

  useEffect(() => {
    void loadData();
  }, [loadData]);

  const onRequeue = async (id: string) => {
    setError(null);
    setMessage(null);
    try {
      await client.request(`/api/v1/admin/outbox/dlq/${id}/requeue`, { method: 'POST' });
      setMessage(`Event DLQ ${id} berhasil di-requeue`);
      await loadData();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal requeue event DLQ');
    }
  };

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 16 }}>
      {message && <div className="status-banner">{message}</div>}
      {error && <div className="error-banner">{error}</div>}

      <section className="card">
        <h2>Viewer Audit Log</h2>
        <table className="data-table">
          <thead>
            <tr>
              <th>Waktu</th>
              <th>Aksi</th>
              <th>Entitas</th>
              <th>Trace ID</th>
            </tr>
          </thead>
          <tbody>
            {logs.map((row) => (
              <tr key={row.id}>
                <td>{row.created_at}</td>
                <td>{row.action}</td>
                <td>
                  {row.resource_type} ({row.resource_id})
                </td>
                <td>{row.request_id}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </section>

      <section className="card">
        <h3>Outbox Dead-Letter Queue (DLQ)</h3>
        <table className="data-table">
          <thead>
            <tr>
              <th>Event</th>
              <th>Aggregate ID</th>
              <th>Retry</th>
              <th>Error Terakhir</th>
              {canRequeue && <th>Aksi</th>}
            </tr>
          </thead>
          <tbody>
            {dlq.map((row) => (
              <tr key={row.id}>
                <td>{row.event_type}</td>
                <td>{row.aggregate_id}</td>
                <td>{row.attempt_count}</td>
                <td>{row.last_error ?? '-'}</td>
                {canRequeue && (
                  <td>
                    <button
                      type="button"
                      className="btn-secondary"
                      onClick={() => void onRequeue(row.id)}
                    >
                      Requeue
                    </button>
                  </td>
                )}
              </tr>
            ))}
          </tbody>
        </table>
      </section>
    </div>
  );
}
