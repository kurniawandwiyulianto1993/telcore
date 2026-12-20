import type React from 'react';
import { useCallback, useEffect, useState } from 'react';
import { useAuth } from '../auth/AuthContext';
import {
  createPurchaseRequest,
  createWarehouse,
  fetchInventorySnapshot,
} from '../features/inventory/api';
import type {
  PurchaseOrderRecord,
  PurchaseRequestRecord,
  SerializedDeviceRecord,
  StockBalanceRecord,
  WarehouseRecord,
} from '../features/inventory/types';

export function InventoryProcurementPage(): React.ReactElement {
  const { client, isAuditor, hasPermission } = useAuth();
  const canWriteInventory = !isAuditor && hasPermission('inventory:write');
  const canWriteProcurement = !isAuditor && hasPermission('procurement:write');

  const [warehouses, setWarehouses] = useState<WarehouseRecord[]>([]);
  const [balances, setBalances] = useState<StockBalanceRecord[]>([]);
  const [devices, setDevices] = useState<SerializedDeviceRecord[]>([]);
  const [purchaseRequests, setPurchaseRequests] = useState<PurchaseRequestRecord[]>([]);
  const [purchaseOrders, setPurchaseOrders] = useState<PurchaseOrderRecord[]>([]);
  const [whCode, setWhCode] = useState('');
  const [whName, setWhName] = useState('');
  const [whKind, setWhKind] = useState('central');
  const [prWarehouseId, setPrWarehouseId] = useState('');
  const [prItemId, setPrItemId] = useState('');
  const [prQty, setPrQty] = useState('1');
  const [prUnitCost, setPrUnitCost] = useState('0');
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const loadAll = useCallback(async () => {
    try {
      const snap = await fetchInventorySnapshot(client);
      setWarehouses(snap.warehouses);
      setBalances(snap.balances);
      setDevices(snap.devices);
      setPurchaseRequests(snap.purchaseRequests);
      setPurchaseOrders(snap.purchaseOrders);
      if (snap.warehouses.length > 0 && !prWarehouseId) {
        setPrWarehouseId(snap.warehouses[0].id);
      }
      if (snap.balances.length > 0 && !prItemId) {
        setPrItemId(snap.balances[0].item_id);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal memuat data inventory');
    }
  }, [client, prItemId, prWarehouseId]);

  useEffect(() => {
    void loadAll();
  }, [loadAll]);

  const onCreateWarehouse = async (e: React.FormEvent) => {
    e.preventDefault();
    setMessage(null);
    setError(null);
    try {
      await createWarehouse(client, { code: whCode, name: whName, warehouse_kind: whKind });
      setWhCode('');
      setWhName('');
      setMessage('Gudang berhasil ditambahkan.');
      await loadAll();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal menambahkan gudang');
    }
  };

  const onCreatePr = async (e: React.FormEvent) => {
    e.preventDefault();
    setMessage(null);
    setError(null);
    try {
      await createPurchaseRequest(client, {
        target_warehouse_id: prWarehouseId,
        item_id: prItemId,
        requested_qty: prQty,
        estimated_unit_cost: prUnitCost,
      });
      setMessage('Purchase Request berhasil dibuat.');
      await loadAll();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Gagal membuat Purchase Request');
    }
  };

  return (
    <div className="page-grid">
      <h1>Inventory & Procurement</h1>
      {message && <div className="alert alert-success">{message}</div>}
      {error && <div className="alert alert-error">{error}</div>}

      <section className="card">
        <h2>Daftar Gudang</h2>
        {canWriteInventory && (
          <form className="inline-form" onSubmit={onCreateWarehouse}>
            <input
              placeholder="Kode gudang"
              value={whCode}
              onChange={(e) => setWhCode(e.target.value)}
              required
            />
            <input
              placeholder="Nama gudang"
              value={whName}
              onChange={(e) => setWhName(e.target.value)}
              required
            />
            <select value={whKind} onChange={(e) => setWhKind(e.target.value)}>
              <option value="central">Central</option>
              <option value="branch">Branch</option>
              <option value="technician_van">Technician Van</option>
            </select>
            <button type="submit" className="btn-primary">
              Tambah Gudang
            </button>
          </form>
        )}
        <table className="data-table">
          <thead>
            <tr>
              <th>Kode</th>
              <th>Nama</th>
              <th>Jenis</th>
              <th>Status</th>
            </tr>
          </thead>
          <tbody>
            {warehouses.length === 0 ? (
              <tr>
                <td colSpan={4}>Belum ada data gudang.</td>
              </tr>
            ) : (
              warehouses.map((wh) => (
                <tr key={wh.id}>
                  <td>{wh.code}</td>
                  <td>{wh.name}</td>
                  <td>{wh.warehouse_kind}</td>
                  <td>{wh.is_active ? 'Aktif' : 'Nonaktif'}</td>
                </tr>
              ))
            )}
          </tbody>
        </table>
      </section>

      <section className="card">
        <h2>Saldo Stok</h2>
        <table className="data-table">
          <thead>
            <tr>
              <th>Gudang</th>
              <th>SKU</th>
              <th>Item</th>
              <th>Qty On Hand</th>
            </tr>
          </thead>
          <tbody>
            {balances.length === 0 ? (
              <tr>
                <td colSpan={4}>Belum ada saldo stok.</td>
              </tr>
            ) : (
              balances.map((b) => (
                <tr key={`${b.warehouse_id}-${b.item_id}`}>
                  <td>{b.warehouse_code}</td>
                  <td>{b.sku}</td>
                  <td>{b.item_name}</td>
                  <td>
                    {b.quantity_on_hand} {b.uom}
                  </td>
                </tr>
              ))
            )}
          </tbody>
        </table>
      </section>

      <section className="card">
        <h2>Perangkat Serial (ONT / Router)</h2>
        <table className="data-table">
          <thead>
            <tr>
              <th>Serial Number</th>
              <th>MAC</th>
              <th>Status</th>
              <th>Kepemilikan</th>
              <th>Harga Pokok</th>
            </tr>
          </thead>
          <tbody>
            {devices.length === 0 ? (
              <tr>
                <td colSpan={5}>Belum ada perangkat serial.</td>
              </tr>
            ) : (
              devices.map((d) => (
                <tr key={d.id}>
                  <td>{d.serial_number}</td>
                  <td>{d.mac_address ?? '-'}</td>
                  <td>{d.status}</td>
                  <td>{d.ownership}</td>
                  <td>{d.unit_cost}</td>
                </tr>
              ))
            )}
          </tbody>
        </table>
      </section>

      <section className="card">
        <h2>Purchase Requests (PR) & Purchase Orders (PO)</h2>
        {canWriteProcurement && (
          <form className="inline-form" onSubmit={onCreatePr}>
            <input
              placeholder="Warehouse UUID"
              value={prWarehouseId}
              onChange={(e) => setPrWarehouseId(e.target.value)}
              required
            />
            <input
              placeholder="Item UUID"
              value={prItemId}
              onChange={(e) => setPrItemId(e.target.value)}
              required
            />
            <input
              placeholder="Qty"
              value={prQty}
              onChange={(e) => setPrQty(e.target.value)}
              required
            />
            <input
              placeholder="Est. Unit Cost"
              value={prUnitCost}
              onChange={(e) => setPrUnitCost(e.target.value)}
              required
            />
            <button type="submit" className="btn-primary">
              Buat PR
            </button>
          </form>
        )}
        <table className="data-table">
          <thead>
            <tr>
              <th>No. PR</th>
              <th>Qty</th>
              <th>Est. Unit Cost</th>
              <th>Status</th>
            </tr>
          </thead>
          <tbody>
            {purchaseRequests.length === 0 ? (
              <tr>
                <td colSpan={4}>Belum ada Purchase Request.</td>
              </tr>
            ) : (
              purchaseRequests.map((pr) => (
                <tr key={pr.id}>
                  <td>{pr.pr_number}</td>
                  <td>{pr.requested_qty}</td>
                  <td>{pr.estimated_unit_cost}</td>
                  <td>{pr.status}</td>
                </tr>
              ))
            )}
          </tbody>
        </table>

        <h3>Purchase Orders</h3>
        <table className="data-table">
          <thead>
            <tr>
              <th>No. PO</th>
              <th>Vendor</th>
              <th>Ordered / Received</th>
              <th>Status</th>
            </tr>
          </thead>
          <tbody>
            {purchaseOrders.length === 0 ? (
              <tr>
                <td colSpan={4}>Belum ada Purchase Order.</td>
              </tr>
            ) : (
              purchaseOrders.map((po) => (
                <tr key={po.id}>
                  <td>{po.po_number}</td>
                  <td>{po.vendor_name}</td>
                  <td>
                    {po.ordered_qty} / {po.received_qty}
                  </td>
                  <td>{po.status}</td>
                </tr>
              ))
            )}
          </tbody>
        </table>
      </section>
    </div>
  );
}
