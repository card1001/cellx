import type { Dashboard } from "./api";

type Store = {
  dashboards(): Promise<Dashboard[]>;
  saveDashboard(dashboard: Dashboard): Promise<Dashboard>;
};

// Keep optimistic snapshots outside React's render cycle. Each edit reads the
// latest snapshot, including edits still waiting for a Tauri response.
export class DashboardEdits {
  private list: Dashboard[] = [];
  private sequence = 0;
  private pending = new Map<number, Dashboard>();
  private saving?: Promise<void>;

  constructor(private store: Store, private publish: (list: Dashboard[]) => void) {}

  async refresh() {
    const request = ++this.sequence;
    const list = await this.store.dashboards();
    if (request !== this.sequence || this.saving) return;
    this.list = list;
    this.publish(list);
    return list;
  }

  private replace(next: Dashboard) {
    this.sequence++;
    this.list = this.list.map((d) => d.id === next.id ? next : d);
    this.publish(this.list);
  }

  edit(id: number, update: (current: Dashboard) => Dashboard, persist = true) {
    const current = this.list.find((d) => d.id === id);
    if (!current) return;
    const next = update(current);
    this.replace(next);
    if (!persist) return;
    this.pending.set(id, next);
    if (this.saving) return;
    this.saving = this.drain();
    return this.saving;
  }

  idle() {
    return this.saving;
  }

  private async drain() {
    let failure: unknown;
    try {
      for (const [id, next] of this.pending) {
        this.pending.delete(id);
        try {
          const saved = await this.store.saveDashboard(next);
          if (this.list.includes(next)) this.replace(saved);
        } catch (error) {
          failure = error;
        }
      }
    } finally {
      this.saving = undefined;
    }
    if (failure !== undefined) {
      await this.refresh();
      throw failure;
    }
  }
}
