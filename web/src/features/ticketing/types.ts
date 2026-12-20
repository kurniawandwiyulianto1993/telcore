export interface TicketRecord {
  id: string;
  ticket_number: string;
  ticket_type: string;
  category: string;
  subject: string;
  description: string;
  status: string;
  priority: string;
  created_at: string;
}

export interface TicketCommentRecord {
  id: string;
  ticket_id: string;
  visibility: string;
  body: string;
  created_at: string;
}

export interface SlaClockSnapshot {
  target_minutes: number;
  elapsed_minutes: number;
  percent_used: string;
  breached: boolean;
}

export interface TicketSlaEvaluation {
  ticket_id: string;
  ticket_number: string;
  priority: string;
  status: string;
  response_sla: SlaClockSnapshot;
  resolution_sla: SlaClockSnapshot;
}
