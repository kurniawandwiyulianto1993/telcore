import type React from 'react';
import { createContext, useCallback, useContext, useEffect, useMemo, useState } from 'react';
import { TelcoreApiClient, type UserProfile } from '../api/client';

interface AuthContextValue {
  client: TelcoreApiClient;
  profile: UserProfile | null;
  loading: boolean;
  isAuditor: boolean;
  hasPermission: (permission: string) => boolean;
  login: (identifier: string, password: string) => Promise<void>;
  logout: () => Promise<void>;
  refreshProfile: () => Promise<void>;
}

const AuthContext = createContext<AuthContextValue | null>(null);

interface AuthProviderProps {
  children: React.ReactNode;
  fetchImpl?: typeof fetch;
}

export function AuthProvider({ children, fetchImpl }: AuthProviderProps) {
  const [profile, setProfile] = useState<UserProfile | null>(null);
  const [loading, setLoading] = useState<boolean>(() =>
    Boolean(window.localStorage.getItem('telcore_access_token')),
  );

  const handleExpired = useCallback(() => {
    setProfile(null);
  }, []);

  const client = useMemo(
    () =>
      new TelcoreApiClient({
        fetchImpl,
        onSessionExpired: handleExpired,
      }),
    [fetchImpl, handleExpired],
  );

  const refreshProfile = useCallback(async () => {
    if (!client.getAccessToken()) {
      setProfile(null);
      setLoading(false);
      return;
    }
    setLoading(true);
    try {
      const me = await client.request<UserProfile>('/api/v1/auth/me');
      setProfile(me);
    } catch {
      client.clearTokens();
      setProfile(null);
    } finally {
      setLoading(false);
    }
  }, [client]);

  useEffect(() => {
    void refreshProfile();
  }, [refreshProfile]);

  const login = useCallback(
    async (identifier: string, password: string) => {
      await client.login(identifier, password);
      await refreshProfile();
    },
    [client, refreshProfile],
  );

  const logout = useCallback(async () => {
    await client.logout();
    setProfile(null);
  }, [client]);

  const hasPermission = useCallback(
    (permission: string) => {
      if (!profile) return false;
      return profile.permissions.includes(permission);
    },
    [profile],
  );

  const isAuditor = useMemo(() => {
    if (!profile) return false;
    const hasWrite = profile.permissions.some((perm) =>
      /:(write|run|verify|approve|requeue|revoke)$/.test(perm),
    );
    return profile.roles.includes('auditor') && !hasWrite;
  }, [profile]);

  const value = useMemo<AuthContextValue>(
    () => ({
      client,
      profile,
      loading,
      isAuditor,
      hasPermission,
      login,
      logout,
      refreshProfile,
    }),
    [client, profile, loading, isAuditor, hasPermission, login, logout, refreshProfile],
  );

  return <AuthContext.Provider value={value}>{children}</AuthContext.Provider>;
}

export function useAuth(): AuthContextValue {
  const ctx = useContext(AuthContext);
  if (!ctx) {
    throw new Error('useAuth must be used inside AuthProvider');
  }
  return ctx;
}
