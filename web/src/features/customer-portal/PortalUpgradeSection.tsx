import type React from 'react';
import type { PortalUpgradeOption } from './types';

interface PortalUpgradeSectionProps {
  upgradeOptions: PortalUpgradeOption[];
  upgradeReason: string;
  onReasonChange: (value: string) => void;
  onRequestUpgrade: (targetPackageId: string) => void;
}

export function PortalUpgradeSection({
  upgradeOptions,
  upgradeReason,
  onReasonChange,
  onRequestUpgrade,
}: PortalUpgradeSectionProps): React.ReactElement {
  return (
    <div className="card">
      <h2>Ajukan Upgrade Paket Mandiri</h2>
      <label>
        Catatan Upgrade (Opsional)
        <input
          aria-label="Catatan Upgrade"
          type="text"
          value={upgradeReason}
          onChange={(e) => onReasonChange(e.target.value)}
          placeholder="Contoh: Kebutuhan WFH dan streaming 4K"
        />
      </label>
      {upgradeOptions.length === 0 ? (
        <p className="muted">Anda sudah berada pada paket tertinggi yang tersedia.</p>
      ) : (
        <ul>
          {upgradeOptions.map((pkg) => (
            <li key={pkg.id}>
              <strong>{pkg.name}</strong> ({pkg.download_mbps}/{pkg.upload_mbps} Mbps) — Rp{' '}
              {pkg.mrc_amount}/bulan (+Rp {pkg.price_delta}){' '}
              <button
                type="button"
                className="btn-primary"
                onClick={() => onRequestUpgrade(pkg.id)}
              >
                Ajukan Upgrade
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
