import type React from 'react';
import type { PortalTicket } from './types';

interface PortalTicketsSectionProps {
  tickets: PortalTicket[];
  ticketCategory: string;
  ticketSubject: string;
  ticketDescription: string;
  onCategoryChange: (value: string) => void;
  onSubjectChange: (value: string) => void;
  onDescriptionChange: (value: string) => void;
  onSubmit: (e: React.FormEvent) => void;
}

export function PortalTicketsSection({
  tickets,
  ticketCategory,
  ticketSubject,
  ticketDescription,
  onCategoryChange,
  onSubjectChange,
  onDescriptionChange,
  onSubmit,
}: PortalTicketsSectionProps): React.ReactElement {
  return (
    <div className="card">
      <h2>Buka &amp; Lacak Tiket Gangguan</h2>
      <form onSubmit={onSubmit}>
        <label>
          Kategori Gangguan
          <select
            aria-label="Kategori Gangguan"
            value={ticketCategory}
            onChange={(e) => onCategoryChange(e.target.value)}
          >
            <option value="connectivity_down">Internet Mati / LOS</option>
            <option value="slow_speed">Koneksi Lambat</option>
            <option value="billing_question">Pertanyaan Tagihan</option>
            <option value="other">Lainnya</option>
          </select>
        </label>
        <label>
          Judul Gangguan
          <input
            aria-label="Judul Gangguan"
            type="text"
            required
            value={ticketSubject}
            onChange={(e) => onSubjectChange(e.target.value)}
            placeholder="Contoh: Modem LOS berkedip merah"
          />
        </label>
        <label>
          Deskripsi Gangguan
          <textarea
            aria-label="Deskripsi Gangguan"
            required
            value={ticketDescription}
            onChange={(e) => onDescriptionChange(e.target.value)}
            placeholder="Jelaskan kendala koneksi yang dialami"
          />
        </label>
        <button type="submit" className="btn-primary">
          Kirim Tiket Gangguan
        </button>
      </form>

      <h3>Daftar Tiket Saya</h3>
      <ul>
        {tickets.map((t) => (
          <li key={t.id}>
            <strong>{t.ticket_number}</strong> — {t.subject} ({t.status} / {t.priority})
          </li>
        ))}
      </ul>
    </div>
  );
}
