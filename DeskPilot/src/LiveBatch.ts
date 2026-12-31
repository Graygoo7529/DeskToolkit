type Call = { call_id: string; name: string; arguments: string; type: string };
type Event = { type: string; response_id?: string; response?: { id?: string; status?: string }; item?: Call };

// Only a successful terminal event authorizes running the collected tools.
// A timer can discard a broken response, never synthesize its completion.
export class LiveBatches {
  private current = new Map<string, string>();
  private pending = new Map<string, { calls: Map<string, Call>; timer: ReturnType<typeof setTimeout> }>();
  private retired = new Set<string>();
  private seen = new Set<string>();
  private onError: (message: string) => void;
  private timeout: number;

  constructor(onError: (message: string) => void, timeout = 15000) {
    this.onError = onError;
    this.timeout = timeout;
  }

  get busy() { return this.pending.size !== 0; }

  accept(delegation: string, event: Event): Call[] {
    const type = event.type;
    const id = event.response?.id || event.response_id;
    if (type === "response.created" && id) this.current.set(delegation, id);
    const key = JSON.stringify([delegation, id || this.current.get(delegation) || ""]);
    if (this.retired.has(key)) return [];
    const item = event.item;
    if (type === "response.output_item.done" && item?.type === "function_call") {
      if (!item.name || !item.call_id || this.seen.has(item.call_id)) return [];
      this.seen.add(item.call_id);
      if (!this.pending.has(key)) {
        const timer = setTimeout(() => {
          this.retire(key);
          this.onError("未收到完整委托，已放弃本轮工具调用");
        }, this.timeout);
        this.pending.set(key, {calls: new Map(), timer});
      }
      this.pending.get(key)!.calls.set(item.call_id, item);
    } else if (["response.completed", "response.done", "response.failed", "response.cancelled", "response.incomplete"].includes(type)) {
      const batch = this.pending.get(key);
      this.retire(key);
      if (batch && (type === "response.completed" || type === "response.done") &&
          (!event.response?.status || event.response.status === "completed")) {
        return [...batch.calls.values()];
      }
    }
    return [];
  }

  private retire(key: string) {
    clearTimeout(this.pending.get(key)?.timer);
    this.pending.delete(key);
    this.retired.add(key);
  }

  clear() {
    for (const b of this.pending.values()) clearTimeout(b.timer);
    this.pending.clear();
    this.current.clear();
    this.retired.clear();
    this.seen.clear();
  }
}
