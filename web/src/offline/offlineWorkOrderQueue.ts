export interface OfflinePhotoAttachment {
  filename: string;
  mimeType: string;
  base64Data: string;
  capturedAt: string;
}

export interface OfflineWorkOrderDraft {
  clientSyncId: string;
  workOrderId: string;
  notes: string;
  photos: OfflinePhotoAttachment[];
  createdAt: string;
  synced: boolean;
}

export interface OfflineSyncResult {
  syncedCount: number;
  deduplicatedCount: number;
  remainingPending: number;
}

export interface OfflineStoreAdapter {
  put(draft: OfflineWorkOrderDraft): Promise<void>;
  listPending(): Promise<OfflineWorkOrderDraft[]>;
  markSynced(clientSyncId: string): Promise<void>;
}

const DB_NAME = "telcore_pwa_offline_v1";
const STORE_NAME = "wo_sync_queue";

export class IndexedDbOfflineStore implements OfflineStoreAdapter {
  private openDb(): Promise<IDBDatabase> {
    return new Promise((resolve, reject) => {
      const req = indexedDB.open(DB_NAME, 1);
      req.onupgradeneeded = () => {
        const db = req.result;
        if (!db.objectStoreNames.contains(STORE_NAME)) {
          db.createObjectStore(STORE_NAME, { keyPath: "clientSyncId" });
        }
      };
      req.onsuccess = () => resolve(req.result);
      req.onerror = () => reject(req.error);
    });
  }

  async put(draft: OfflineWorkOrderDraft): Promise<void> {
    const db = await this.openDb();
    await new Promise<void>((resolve, reject) => {
      const tx = db.transaction(STORE_NAME, "readwrite");
      tx.objectStore(STORE_NAME).put(draft);
      tx.oncomplete = () => resolve();
      tx.onerror = () => reject(tx.error);
    });
  }

  async listPending(): Promise<OfflineWorkOrderDraft[]> {
    const db = await this.openDb();
    return new Promise((resolve, reject) => {
      const tx = db.transaction(STORE_NAME, "readonly");
      const req = tx.objectStore(STORE_NAME).getAll();
      req.onsuccess = () => {
        const all = (req.result as OfflineWorkOrderDraft[]) || [];
        resolve(all.filter((d) => !d.synced));
      };
      req.onerror = () => reject(req.error);
    });
  }

  async markSynced(clientSyncId: string): Promise<void> {
    const db = await this.openDb();
    await new Promise<void>((resolve, reject) => {
      const tx = db.transaction(STORE_NAME, "readwrite");
      const store = tx.objectStore(STORE_NAME);
      const getReq = store.get(clientSyncId);
      getReq.onsuccess = () => {
        const existing = getReq.result as OfflineWorkOrderDraft | undefined;
        if (existing) {
          store.put({ ...existing, synced: true });
        }
      };
      tx.oncomplete = () => resolve();
      tx.onerror = () => reject(tx.error);
    });
  }
}

export class OfflineWorkOrderSyncManager {
  private syncing = false;

  constructor(
    private readonly store: OfflineStoreAdapter,
    private readonly postSyncBatch: (
      items: Array<{
        client_sync_id: string;
        work_order_id: string;
        notes: string;
        photos: OfflinePhotoAttachment[];
      }>
    ) => Promise<{
      synced: Array<{ client_sync_id: string; deduplicated: boolean }>;
    }>
  ) {}

  async enqueueOfflineWorkOrder(
    workOrderId: string,
    notes: string,
    photos: OfflinePhotoAttachment[],
    clientSyncId?: string
  ): Promise<OfflineWorkOrderDraft> {
    const draft: OfflineWorkOrderDraft = {
      clientSyncId:
        clientSyncId ??
        `wo-${workOrderId}-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
      workOrderId,
      notes,
      photos,
      createdAt: new Date().toISOString(),
      synced: false,
    };
    await this.store.put(draft);
    return draft;
  }

  async flushWhenOnline(isOnline: boolean): Promise<OfflineSyncResult> {
    if (!isOnline || this.syncing) {
      const pending = await this.store.listPending();
      return {
        syncedCount: 0,
        deduplicatedCount: 0,
        remainingPending: pending.length,
      };
    }

    this.syncing = true;
    try {
      const pending = await this.store.listPending();
      if (pending.length === 0) {
        return { syncedCount: 0, deduplicatedCount: 0, remainingPending: 0 };
      }

      const resp = await this.postSyncBatch(
        pending.map((item) => ({
          client_sync_id: item.clientSyncId,
          work_order_id: item.workOrderId,
          notes: item.notes,
          photos: item.photos,
        }))
      );

      let syncedCount = 0;
      let deduplicatedCount = 0;
      for (const outcome of resp.synced) {
        await this.store.markSynced(outcome.client_sync_id);
        syncedCount += 1;
        if (outcome.deduplicated) {
          deduplicatedCount += 1;
        }
      }

      const remaining = await this.store.listPending();
      return {
        syncedCount,
        deduplicatedCount,
        remainingPending: remaining.length,
      };
    } finally {
      this.syncing = false;
    }
  }
}
