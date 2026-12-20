import type { TelcoreApiClient } from '../../api/client';
import type { TicketCommentRecord, TicketRecord, TicketSlaEvaluation } from './types';

export async function listTickets(client: TelcoreApiClient): Promise<TicketRecord[]> {
  return client.request<TicketRecord[]>('/api/v1/ticketing/tickets');
}

export async function createTicket(
  client: TelcoreApiClient,
  payload: {
    ticket_type: string;
    category: string;
    subject: string;
    description: string;
    impact: string;
    urgency: string;
  },
): Promise<TicketRecord> {
  return client.request<TicketRecord>('/api/v1/ticketing/tickets', {
    method: 'POST',
    body: JSON.stringify(payload),
  });
}

export async function fetchTicketComments(
  client: TelcoreApiClient,
  ticketId: string,
): Promise<TicketCommentRecord[]> {
  return client
    .request<TicketCommentRecord[]>(`/api/v1/ticketing/tickets/${ticketId}/comments`)
    .catch(() => []);
}

export async function fetchTicketSla(
  client: TelcoreApiClient,
  ticketId: string,
): Promise<TicketSlaEvaluation | null> {
  return client
    .request<TicketSlaEvaluation>(`/api/v1/ticketing/tickets/${ticketId}/sla`)
    .catch(() => null);
}

export async function addTicketComment(
  client: TelcoreApiClient,
  ticketId: string,
  payload: { visibility: string; body: string },
): Promise<TicketCommentRecord> {
  return client.request<TicketCommentRecord>(`/api/v1/ticketing/tickets/${ticketId}/comments`, {
    method: 'POST',
    body: JSON.stringify(payload),
  });
}

export async function transitionTicket(
  client: TelcoreApiClient,
  ticketId: string,
  status: string,
): Promise<TicketRecord> {
  return client.request<TicketRecord>(`/api/v1/ticketing/tickets/${ticketId}/transition`, {
    method: 'POST',
    body: JSON.stringify({ status }),
  });
}
