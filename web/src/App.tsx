import type React from 'react';
import { Navigate, Route, Routes } from 'react-router-dom';
import { AuthProvider, useAuth } from './auth/AuthContext';
import { Layout } from './components/Layout';
import { AccountingHrPage } from './pages/AccountingHrPage';
import { ArAgingPage } from './pages/ArAgingPage';
import { AuditPage } from './pages/AuditPage';
import { BillingPage } from './pages/BillingPage';
import { BranchesPage } from './pages/BranchesPage';
import { CatalogPage } from './pages/CatalogPage';
import { CrmLeadsPage } from './pages/CrmLeadsPage';
import { CustomerPortalPwaPage } from './pages/CustomerPortalPwaPage';
import { CustomersPage } from './pages/CustomersPage';
import { ExecutiveDashboardPage } from './pages/ExecutiveDashboardPage';
import { ExportsPage } from './pages/ExportsPage';
import { InventoryProcurementPage } from './pages/InventoryProcurementPage';
import { LoginPage } from './pages/LoginPage';
import { NetworkIpamPage } from './pages/NetworkIpamPage';
import { PaymentsPage } from './pages/PaymentsPage';
import { ServiceDiagnosticsPage } from './pages/ServiceDiagnosticsPage';
import { TechnicianPwaPage } from './pages/TechnicianPwaPage';
import { TicketingSlaPage } from './pages/TicketingSlaPage';

export interface AppProps {
  fetchImpl?: typeof fetch;
  initialAccessToken?: string | null;
}

function HomeRedirect(): React.ReactElement {
  const { hasPermission } = useAuth();
  if (hasPermission('portal:self_service') && !hasPermission('branch:read')) {
    return <Navigate to="/portal" replace />;
  }
  return <Navigate to="/branches" replace />;
}

function ProtectedShell(): React.ReactElement {
  const { profile, loading } = useAuth();
  if (loading) {
    return <div className="page-content">Memuat sesi...</div>;
  }
  if (!profile) {
    return <Navigate to="/login" replace />;
  }
  return <Layout />;
}

export function App({ fetchImpl, initialAccessToken }: AppProps): React.ReactElement {
  return (
    <AuthProvider fetchImpl={fetchImpl} initialAccessToken={initialAccessToken}>
      <Routes>
        <Route path="/login" element={<LoginPage />} />
        <Route element={<ProtectedShell />}>
          <Route path="/analytics" element={<ExecutiveDashboardPage />} />
          <Route path="/branches" element={<BranchesPage />} />
          <Route path="/customers" element={<CustomersPage />} />
          <Route path="/crm" element={<CrmLeadsPage />} />
          <Route path="/catalog" element={<CatalogPage />} />
          <Route path="/inventory" element={<InventoryProcurementPage />} />
          <Route path="/ticketing" element={<TicketingSlaPage />} />
          <Route path="/billing" element={<BillingPage />} />
          <Route path="/payments" element={<PaymentsPage />} />
          <Route path="/ar-aging" element={<ArAgingPage />} />
          <Route path="/accounting-hr" element={<AccountingHrPage />} />
          <Route path="/exports" element={<ExportsPage />} />
          <Route path="/network" element={<NetworkIpamPage />} />
          <Route path="/diagnostics" element={<ServiceDiagnosticsPage />} />
          <Route path="/field-service" element={<TechnicianPwaPage />} />
          <Route path="/portal" element={<CustomerPortalPwaPage />} />
          <Route path="/audit" element={<AuditPage />} />
          <Route path="/" element={<HomeRedirect />} />
        </Route>
        <Route path="*" element={<Navigate to="/" replace />} />
      </Routes>
    </AuthProvider>
  );
}
