import type React from 'react';
import { NavLink, Outlet, useNavigate } from 'react-router-dom';
import { useAuth } from '../auth/AuthContext';

interface NavItem {
  to: string;
  label: string;
  perm?: string;
  anyPerms?: string[];
}

const NAV_ITEMS: NavItem[] = [
  { to: '/analytics', label: 'Dasbor Eksekutif & KPI', perm: 'analytics:read' },
  { to: '/branches', label: 'Cabang & RBAC', perm: 'branch:read' },
  { to: '/customers', label: 'Pelanggan & Langganan', perm: 'customer:read' },
  { to: '/crm', label: 'CRM Leads & Coverage', perm: 'crm_lead:read' },
  { to: '/catalog', label: 'Katalog Paket', perm: 'package:read' },
  { to: '/inventory', label: 'Inventory & Procurement', perm: 'inventory:read' },
  { to: '/ticketing', label: 'Ticketing & SLA', perm: 'ticketing:read' },
  { to: '/billing', label: 'Invoice & Billing', perm: 'billing:read' },
  { to: '/payments', label: 'Pembayaran & Nota', perm: 'payment:read' },
  { to: '/ar-aging', label: 'AR Aging & Jurnal', perm: 'accounting:read' },
  {
    to: '/accounting-hr',
    label: 'GL/AP & HR Summary',
    anyPerms: ['accounting:read', 'hr:read'],
  },
  { to: '/exports', label: 'Ekspor Pajak & Jurnal', perm: 'accounting:read' },
  { to: '/network', label: 'Topologi & IPAM', perm: 'network:read' },
  { to: '/diagnostics', label: 'Diagnostik OLT & PPPoE', perm: 'diagnostics:read' },
  { to: '/field-service', label: 'Teknisi Lapangan (PWA)', perm: 'field_service:read' },
  { to: '/audit', label: 'Audit Log & DLQ', perm: 'audit:read' },
  { to: '/portal', label: 'Portal Pelanggan (PWA)', perm: 'portal:self_service' },
];

export function Layout(): React.ReactElement {
  const { profile, isAuditor, hasPermission, logout } = useAuth();
  const navigate = useNavigate();

  const onLogout = async () => {
    await logout();
    navigate('/login');
  };

  return (
    <div className="app-shell">
      <aside className="sidebar">
        <div className="brand">
          <strong>Telcore</strong>
          <span>Core BSS / ERP</span>
        </div>
        <nav aria-label="Menu Utama" className="nav-list">
          {NAV_ITEMS.filter((item) => {
            if (item.anyPerms) return item.anyPerms.some((p) => hasPermission(p));
            return !item.perm || hasPermission(item.perm);
          }).map((item) => (
            <NavLink
              key={item.to}
              to={item.to}
              className={({ isActive }) => (isActive ? 'nav-link active' : 'nav-link')}
            >
              {item.label}
            </NavLink>
          ))}
        </nav>
      </aside>

      <div className="main-area">
        <header className="topbar">
          <div className="user-meta">
            <span className="username">{profile?.username}</span>
            {isAuditor ? (
              <span className="badge badge-readonly">Read-Only Auditor</span>
            ) : (
              <span className="badge badge-role">{profile?.roles.join(', ')}</span>
            )}
          </div>
          <button type="button" className="btn-secondary" onClick={onLogout}>
            Keluar
          </button>
        </header>

        <main className="page-content">
          <Outlet />
        </main>
      </div>
    </div>
  );
}
