import type { components } from './schema';

export type TokenPairResponse = components['schemas']['TokenResponse'];
export type UserProfile = components['schemas']['AuthProfileResponse'];
export type ErrorBody = components['schemas']['ErrorBody'];
export type HealthResponse = components['schemas']['HealthResponse'];
export type PublicApiStatusResponse = components['schemas']['PublicApiStatusResponse'];

export interface TelcoreApiClientOptions {
  baseUrl?: string;
  fetchImpl?: typeof fetch;
  onSessionExpired?: () => void;
}

export const ACCESS_TOKEN_KEY = 'telcore_access_token';
export const REFRESH_TOKEN_KEY = 'telcore_refresh_token';

export class ApiError extends Error {
  readonly status: number;

  constructor(status: number, message: string) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
  }
}

export class TelcoreApiClient {
  private readonly baseUrl: string;
  private readonly fetchImpl: typeof fetch;
  private readonly onSessionExpired?: () => void;
  private refreshInFlight: Promise<boolean> | null = null;

  constructor(options: TelcoreApiClientOptions = {}) {
    this.baseUrl = options.baseUrl ?? '';
    this.fetchImpl = options.fetchImpl ?? window.fetch.bind(window);
    this.onSessionExpired = options.onSessionExpired;
  }

  getAccessToken(): string | null {
    return window.localStorage.getItem(ACCESS_TOKEN_KEY);
  }

  getRefreshToken(): string | null {
    return window.localStorage.getItem(REFRESH_TOKEN_KEY);
  }

  setTokens(accessToken: string, refreshToken: string): void {
    window.localStorage.setItem(ACCESS_TOKEN_KEY, accessToken);
    window.localStorage.setItem(REFRESH_TOKEN_KEY, refreshToken);
  }

  clearTokens(): void {
    window.localStorage.removeItem(ACCESS_TOKEN_KEY);
    window.localStorage.removeItem(REFRESH_TOKEN_KEY);
  }

  async login(identifier: string, password: string): Promise<TokenPairResponse> {
    const tokens = await this.request<TokenPairResponse>('/api/v1/auth/login', {
      method: 'POST',
      body: JSON.stringify({ identifier, password }),
    });
    this.setTokens(tokens.access_token, tokens.refresh_token);
    return tokens;
  }

  async logout(): Promise<void> {
    try {
      if (this.getAccessToken()) {
        await this.request<unknown>('/api/v1/auth/logout', { method: 'POST' });
      }
    } finally {
      this.clearTokens();
    }
  }

  private async tryRefreshTokens(): Promise<boolean> {
    if (this.refreshInFlight) {
      return this.refreshInFlight;
    }
    const refreshToken = this.getRefreshToken();
    if (!refreshToken) {
      return false;
    }

    this.refreshInFlight = (async () => {
      try {
        const res = await this.fetchImpl(`${this.baseUrl}/api/v1/auth/refresh`, {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ refresh_token: refreshToken }),
        });
        if (!res.ok) {
          this.clearTokens();
          this.onSessionExpired?.();
          return false;
        }
        const rotated = (await res.json()) as TokenPairResponse;
        this.setTokens(rotated.access_token, rotated.refresh_token);
        return true;
      } catch {
        this.clearTokens();
        this.onSessionExpired?.();
        return false;
      } finally {
        this.refreshInFlight = null;
      }
    })();

    return this.refreshInFlight;
  }

  private buildHeaders(init?: RequestInit): Headers {
    const headers = new Headers(init?.headers ?? {});
    const token = this.getAccessToken();
    if (token && !headers.has('Authorization')) {
      headers.set('Authorization', `Bearer ${token}`);
    }
    if (init?.body && !headers.has('Content-Type')) {
      headers.set('Content-Type', 'application/json');
    }
    return headers;
  }

  async rawFetch(path: string, init?: RequestInit, allowRefresh = true): Promise<Response> {
    const url = `${this.baseUrl}${path}`;
    const isAuthPublic =
      path.startsWith('/api/v1/auth/login') || path.startsWith('/api/v1/auth/refresh');

    const res = await this.fetchImpl(url, {
      ...init,
      headers: this.buildHeaders(init),
    });

    if (res.status === 401 && allowRefresh && !isAuthPublic) {
      const refreshed = await this.tryRefreshTokens();
      if (refreshed) {
        return this.fetchImpl(url, {
          ...init,
          headers: this.buildHeaders(init),
        });
      }
    }
    return res;
  }

  async request<T>(path: string, init?: RequestInit): Promise<T> {
    const res = await this.rawFetch(path, init, true);
    if (!res.ok) {
      let msg = `HTTP ${res.status}`;
      try {
        const data = (await res.json()) as { error?: string };
        if (data?.error) {
          msg = data.error;
        }
      } catch {
        // fallback to status code message
      }
      throw new ApiError(res.status, msg);
    }
    if (res.status === 204) {
      return undefined as T;
    }
    return (await res.json()) as T;
  }

  async requestText(path: string): Promise<string> {
    const res = await this.rawFetch(path, { method: 'GET' }, true);
    if (!res.ok) {
      throw new ApiError(res.status, `HTTP ${res.status}`);
    }
    return res.text();
  }

  async downloadBlob(path: string): Promise<Blob> {
    const res = await this.rawFetch(path, { method: 'GET' });
    if (!res.ok) {
      let msg = `HTTP ${res.status}`;
      try {
        const body = (await res.json()) as { error?: string };
        if (body.error) msg = body.error;
      } catch {
        // ignore parse failure
      }
      throw new ApiError(res.status, msg);
    }
    return res.blob();
  }
}
