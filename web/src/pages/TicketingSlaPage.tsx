import type React from 'react';
import { useCallback, useEffect, useState } from 'react';
import { useAuth } from '../auth/AuthContext';
import {
  addTicketComment,
  createTicket,
  fetchTicketComments,
  fetchTicketSla,
  listTickets,
  transitionTicket,
} from '../features/ticketing/api';
import type {
  TicketCommentRecord,
  TicketRecord,
  TicketSlaEvaluation,
} from '../features/ticketing/types';

export function TicketingSlaPage(): React.ReactElement {
  const { client, isAuditor, hasPermission } = useAuth();
  const canWrite = !isAuditor && hasPermission('ticketing:write');

  const [tickets, setTickets] = useState<TicketRecord[]>([]);
  const [selectedTicket, setSelectedTicket] = useState<TicketRecord | null>(null);
  const [comments, setComments] = useState<TicketCommentRecord[]>([]);
  const [slaEval, setSlaEval] = useState<TicketSlaEvaluation | null>(null);
  const [subject, setSubject] = useState('');
  const [description, setDescription] = useState('');
  const [category, setCategory] = useState('connectivity');
  const [commentBody, setCommentBody] = useState('');
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const loadTickets = useCallback(async () => {
    try {
      const data = await listTickets(client);
      setTickets(data);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal memuat daftar tiket');
    }
  }, [client]);

  useEffect(() => {
    void loadTickets();
  }, [loadTickets]);

  const onSelectTicket = async (ticket: TicketRecord) => {
    setSelectedTicket(ticket);
    const [commentRows, sla] = await Promise.all([
      fetchTicketComments(client, ticket.id),
      fetchTicketSla(client, ticket.id),
    ]);
    setComments(commentRows);
    setSlaEval(sla);
  };

  const onCreateTicket = async (e: React.FormEvent) => {
    e.preventDefault();
    setMessage(null);
    setError(null);
    try {
      await createTicket(client, {
        ticket_type: 'incident',
        category,
        subject,
        description,
        impact: 'medium',
        urgency: 'medium',
      });
      setSubject('');
      setDescription('');
      setMessage('Tiket berhasil dibuat.');
      await loadTickets();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal membuat tiket');
    }
  };

  const onAddComment = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!selectedTicket || !commentBody.trim()) return;
    setMessage(null);
    setError(null);
    try {
      await addTicketComment(client, selectedTicket.id, {
        visibility: 'internal',
        body: commentBody,
      });
      setCommentBody('');
      await onSelectTicket(selectedTicket);
      setMessage('Komentar berhasil ditambahkan.');
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal menambahkan komentar');
    }
  };

  const onTransition = async (status: string) => {
    if (!selectedTicket) return;
    try {
      await transitionTicket(client, selectedTicket.id, status);
      setMessage(`Status tiket diperbarui menjadi ${status}.`);
      await loadTickets();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal memperbarui status tiket');
    }
  };

  return (
    <div className="page-grid">
      <h1>Ticketing & SLA</h1>
      {message && <div className="alert alert-success">{message}</div>}
      {error && <div className="alert alert-error">{error}</div>}

      {canWrite && (
        <section className="card">
          <h2>Buat Tiket Baru</h2>
          <form className="inline-form" onSubmit={onCreateTicket}>
            <input
              placeholder="Subjek tiket"
              value={subject}
              onChange={(e) => setSubject(e.target.value)}
              required
            />
            <input
              placeholder="Deskripsi masalah"
              value={description}
              onChange={(e) => setDescription(e.target.value)}
              required
            />
            <select value={category} onChange={(e) => setCategory(e.target.value)}>
              <option value="connectivity">Connectivity</option>
              <option value="billing">Billing</option>
              <option value="hardware">Hardware</option>
            </select>
            <button type="submit" className="btn-primary">
              Buat Tiket
            </button>
          </form>
        </section>
      )}

      <section className="card">
        <h2>Daftar Tiket</h2>
        <table className="data-table">
          <thead>
            <tr>
              <th>No. Tiket</th>
              <th>Subjek</th>
              <th>Prioritas</th>
              <th>Status</th>
              <th>Aksi</th>
            </tr>
          </thead>
          <tbody>
            {tickets.length === 0 ? (
              <tr>
                <td colSpan={5}>Belum ada tiket.</td>
              </tr>
            ) : (
              tickets.map((t) => (
                <tr key={t.id}>
                  <td>{t.ticket_number}</td>
                  <td>{t.subject}</td>
                  <td>{t.priority}</td>
                  <td>{t.status}</td>
                  <td>
                    <button
                      type="button"
                      className="btn-secondary"
                      onClick={() => void onSelectTicket(t)}
                    >
                      Lihat Detail
                    </button>
                  </td>
                </tr>
              ))
            )}
          </tbody>
        </table>
      </section>

      {selectedTicket && (
        <section className="card">
          <h2>
            Detail {selectedTicket.ticket_number}: {selectedTicket.subject}
          </h2>
          <p>{selectedTicket.description}</p>
          {slaEval && (
            <div className="kpi-row">
              <div className="kpi-card">
                <span>Response SLA</span>
                <strong>{slaEval.response_sla.percent_consumed}%</strong>
                <small>{slaEval.response_sla.is_breached ? 'Breached' : 'On Track'}</small>
              </div>
              <div className="kpi-card">
                <span>Resolution SLA</span>
                <strong>{slaEval.resolution_sla.percent_consumed}%</strong>
                <small>{slaEval.resolution_sla.is_breached ? 'Breached' : 'On Track'}</small>
              </div>
            </div>
          )}

          {canWrite && (
            <div className="action-row">
              <button
                type="button"
                className="btn-secondary"
                onClick={() => void onTransition('in_progress')}
              >
                Mulai Tangani
              </button>
              <button
                type="button"
                className="btn-primary"
                onClick={() => void onTransition('resolved')}
              >
                Tandai Selesai
              </button>
            </div>
          )}

          <h3>Komentar</h3>
          <ul>
            {comments.length === 0 ? (
              <li>Belum ada komentar.</li>
            ) : (
              comments.map((c) => (
                <li key={c.id}>
                  <strong>[{c.visibility}]</strong> {c.body}
                </li>
              ))
            )}
          </ul>
          {canWrite && (
            <form className="inline-form" onSubmit={onAddComment}>
              <input
                placeholder="Tambah komentar..."
                value={commentBody}
                onChange={(e) => setCommentBody(e.target.value)}
                required
              />
              <button type="submit" className="btn-primary">
                Kirim Komentar
              </button>
            </form>
          )}
        </section>
      )}
    </div>
  );
}
