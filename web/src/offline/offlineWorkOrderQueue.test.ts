import { describe, expect, it } from 'vitest';
import {
  type OfflineStoreAdapter,
  type OfflineWorkOrderDraft,
  OfflineWorkOrderSyncManager,
} from './offlineWorkOrderQueue';

class InMemoryOfflineStore implements OfflineStoreAdapter {
  private map = new Map<string, OfflineWorkOrderDraft>();

  async put(draft: OfflineWorkOrderDraft): Promise<void> {
    this.map.set(draft.clientSyncId, draft);
  }

  async listPending(): Promise<OfflineWorkOrderDraft[]> {
    return Array.from(this.map.values()).filter((d) => !d.synced);
  }

  async markSynced(clientSyncId: string): Promise<void> {
    const existing = this.map.get(clientSyncId);
    if (existing) {
      this.map.set(clientSyncId, { ...existing, synced: true });
    }
  }
}

describe('OfflineWorkOrderSyncManager (TKT-09)', () => {
  it('queues WO form and photo while offline and syncs idempotently without duplicates when online', async () => {
    const store = new InMemoryOfflineStore();
    const seenSyncIds = new Set<string>();

    const manager = new OfflineWorkOrderSyncManager(store, async (items) => {
      return {
        synced: items.map((item) => {
          const deduplicated = seenSyncIds.has(item.client_sync_id);
          seenSyncIds.add(item.client_sync_id);
          return { client_sync_id: item.client_sync_id, deduplicated };
        }),
      };
    });

    await manager.enqueueOfflineWorkOrder(
      'wo-123',
      'Splicing ODP selesai, redaman -18.5 dBm',
      [
        {
          filename: 'odp_before.jpg',
          mimeType: 'image/jpeg',
          base64Data: 'ZmFrZS1pbWFnZS1kYXRh',
          capturedAt: '2026-12-20T08:00:00Z',
        },
      ],
      'sync-id-001',
    );

    // Offline flush should keep pending intact
    const offlineResult = await manager.flushWhenOnline(false);
    expect(offlineResult.syncedCount).toBe(0);
    expect(offlineResult.remainingPending).toBe(1);

    // Online flush syncs once cleanly
    const onlineResult = await manager.flushWhenOnline(true);
    expect(onlineResult.syncedCount).toBe(1);
    expect(onlineResult.deduplicatedCount).toBe(0);
    expect(onlineResult.remainingPending).toBe(0);

    // Subsequent online flush sends zero duplicates
    const secondFlush = await manager.flushWhenOnline(true);
    expect(secondFlush.syncedCount).toBe(0);
    expect(seenSyncIds.size).toBe(1);
  });
});
