export interface WarehouseRecord {
  id: string;
  code: string;
  name: string;
  warehouse_kind: string;
  branch_id?: string | null;
  technician_user_id?: string | null;
  is_active: boolean;
}

export interface StockBalanceRecord {
  warehouse_id: string;
  warehouse_code: string;
  warehouse_kind: string;
  item_id: string;
  sku: string;
  item_name: string;
  uom: string;
  quantity_on_hand: string;
}

export interface SerializedDeviceRecord {
  id: string;
  item_id: string;
  serial_number: string;
  mac_address?: string | null;
  status: string;
  ownership: string;
  unit_cost: string;
  current_warehouse_id?: string | null;
}

export interface PurchaseRequestRecord {
  id: string;
  pr_number: string;
  target_warehouse_id: string;
  item_id: string;
  requested_qty: string;
  estimated_unit_cost: string;
  status: string;
}

export interface PurchaseOrderRecord {
  id: string;
  po_number: string;
  purchase_request_id: string;
  vendor_name: string;
  ordered_qty: string;
  received_qty: string;
  unit_cost: string;
  status: string;
}

export interface InventorySnapshot {
  warehouses: WarehouseRecord[];
  balances: StockBalanceRecord[];
  devices: SerializedDeviceRecord[];
  purchaseRequests: PurchaseRequestRecord[];
  purchaseOrders: PurchaseOrderRecord[];
}
