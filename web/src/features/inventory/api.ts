import type { TelcoreApiClient } from '../../api/client';
import type {
  InventorySnapshot,
  PurchaseOrderRecord,
  PurchaseRequestRecord,
  SerializedDeviceRecord,
  StockBalanceRecord,
  WarehouseRecord,
} from './types';

export async function fetchInventorySnapshot(client: TelcoreApiClient): Promise<InventorySnapshot> {
  const [warehouses, balances, devices, purchaseRequests, purchaseOrders] = await Promise.all([
    client.request<WarehouseRecord[]>('/api/v1/inventory/warehouses').catch(() => []),
    client.request<StockBalanceRecord[]>('/api/v1/inventory/balances').catch(() => []),
    client.request<SerializedDeviceRecord[]>('/api/v1/inventory/devices').catch(() => []),
    client
      .request<PurchaseRequestRecord[]>('/api/v1/procurement/purchase-requests')
      .catch(() => []),
    client.request<PurchaseOrderRecord[]>('/api/v1/procurement/purchase-orders').catch(() => []),
  ]);

  return { warehouses, balances, devices, purchaseRequests, purchaseOrders };
}

export async function createWarehouse(
  client: TelcoreApiClient,
  payload: { code: string; name: string; warehouse_kind: string },
): Promise<WarehouseRecord> {
  return client.request<WarehouseRecord>('/api/v1/inventory/warehouses', {
    method: 'POST',
    body: JSON.stringify(payload),
  });
}

export async function createPurchaseRequest(
  client: TelcoreApiClient,
  payload: {
    target_warehouse_id: string;
    item_id: string;
    requested_qty: string;
    estimated_unit_cost: string;
    notes?: string;
  },
): Promise<PurchaseRequestRecord> {
  return client.request<PurchaseRequestRecord>('/api/v1/procurement/purchase-requests', {
    method: 'POST',
    body: JSON.stringify(payload),
  });
}
