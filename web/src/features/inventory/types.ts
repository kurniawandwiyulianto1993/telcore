import type { components } from '../../api/schema';

export type WarehouseRecord = components['schemas']['WarehouseRecordSchema'];
export type StockBalanceRecord = components['schemas']['StockBalanceRecordSchema'];
export type SerializedDeviceRecord = components['schemas']['SerializedDeviceRecordSchema'];
export type PurchaseRequestRecord = components['schemas']['PurchaseRequestRecordSchema'];
export type PurchaseOrderRecord = components['schemas']['PurchaseOrderRecordSchema'];

export interface InventorySnapshot {
  warehouses: WarehouseRecord[];
  balances: StockBalanceRecord[];
  devices: SerializedDeviceRecord[];
  purchaseRequests: PurchaseRequestRecord[];
  purchaseOrders: PurchaseOrderRecord[];
}
