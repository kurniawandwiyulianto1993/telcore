export interface TokenResponse {
  token_type: string;
  access_token: string;
  refresh_token: string;
  expires_in: number;
}

export interface AuthUser {
  user_id: string;
  username: string;
  roles: string[];
  permissions: string[];
  branch_ids: string[];
  all_branches: boolean;
}

export interface ApiClientOptions {
  baseUrl?: string;
  fetchImpl?: typeof fetch;
}

export class TelcoreApiClient {
  constructor(_options: ApiClientOptions = {}) {}

  async request<T>(_path: string, _init?: RequestInit): Promise<T> {
    throw new Error('TelcoreApiClient::request not implemented yet');
  }
}
