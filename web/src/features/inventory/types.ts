import type { components } from '../../api/schema';

export type WarehouseRecord = components['schemas']['WarehouseRecord'];
export type StockBalanceRecord = components['schemas']['StockBalanceRecord'];
export type SerializedDeviceRecord = components['schemas']['SerializedDeviceRecord'];
export type PurchaseRequestRecord = components['schemas']['PurchaseRequestRecord'];
export type PurchaseOrderRecord = components['schemas']['PurchaseOrderRecord'];

export interface InventorySnapshot {
  warehouses: WarehouseRecord[];
  balances: StockBalanceRecord[];
  devices: SerializedDeviceRecord[];
  purchaseRequests: PurchaseRequestRecord[];
  purchaseOrders: PurchaseOrderRecord[];
}
