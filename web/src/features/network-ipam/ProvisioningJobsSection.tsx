import type React from 'react';
import type { ProvisioningJobItem } from './types';

interface ProvisioningJobsSectionProps {
  canExecuteCoa: boolean;
  provisioningJobs: ProvisioningJobItem[];
  onManualRetryJob: (id: string) => void;
}

export function ProvisioningJobsSection({
  canExecuteCoa,
  provisioningJobs,
  onManualRetryJob,
}: ProvisioningJobsSectionProps): React.ReactElement {
  return (
    <section className="card">
      <h3>4. Antrean Provisioning &amp; RADIUS CoA / Disconnect</h3>
      <table className="data-table">
        <thead>
          <tr>
            <th>Event</th>
            <th>Username</th>
            <th>NAS / Strategi</th>
            <th>Status</th>
            <th>Percobaan</th>
            <th>Respons NAS</th>
            {canExecuteCoa && <th>Aksi</th>}
          </tr>
        </thead>
        <tbody>
          {provisioningJobs.map((j) => (
            <tr key={j.id}>
              <td>{j.event_type}</td>
              <td>{j.username}</td>
              <td>
                {j.nas_ip} ({j.strategy.toUpperCase()})
              </td>
              <td>{j.status}</td>
              <td>
                {j.attempts}/{j.max_attempts}
              </td>
              <td>
                {j.nas_response_code
                  ? `${j.nas_response_code}${j.nas_response_message ? `: ${j.nas_response_message}` : ''}`
                  : (j.last_error ?? '-')}
              </td>
              {canExecuteCoa && (
                <td>
                  {(j.status === 'failed' || j.status === 'retrying') && (
                    <button
                      type="button"
                      className="btn-secondary"
                      onClick={() => onManualRetryJob(j.id)}
                    >
                      Retry Manual
                    </button>
                  )}
                </td>
              )}
            </tr>
          ))}
        </tbody>
      </table>
    </section>
  );
}
