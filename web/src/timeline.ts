import type { Message, MessagePage } from "./api";

// order responses by request start so a slow fetch cannot undo a later deletion
export class TimelineRequests {
  private sequence = 0;
  private snapshot = 0;
  private changes = new Map<number, number>();

  begin(messageId?: number) {
    const version = ++this.sequence;
    if (messageId !== undefined) this.changes.set(messageId, version);
    return version;
  }

  current(version: number, messageId?: number) {
    return version >= this.snapshot &&
      (messageId === undefined || version >= (this.changes.get(messageId) ?? 0));
  }

  beginPagination() {
    const snapshot = this.snapshot;
    const version = this.begin();
    return (id?: number) => snapshot === this.snapshot && this.current(version, id);
  }

  beginMutation() {
    const version = this.begin();
    return (id: number) => {
      if (!this.current(version, id)) return false;
      this.begin(id);
      return true;
    };
  }

  reconcile(version: number) {
    if (!this.current(version)) return false;
    this.snapshot = version;
    for (const [id, change] of this.changes) {
      if (change <= version) this.changes.delete(id);
    }
    return true;
  }
}

// a deleted anchor falls back to the latest page, which may be far from the loaded history
export function overlapsOpeningPage(ids: Set<number>, messages: { id: number }[], anchor?: number) {
  if (anchor !== undefined && ids.has(anchor)) return messages.some(message => message.id === anchor);
  return messages.some(message => ids.has(message.id));
}

export function messageOrder(a: Message, b: Message) {
  return a.created_at.localeCompare(b.created_at) || a.id - b.id;
}

// only paged rows are contiguous, live messages may be separated by a gap
export class HistoryWindow {
  rows: Message[] = [];
  private deleted = new Set<number>();
  private hasBefore = false;
  private hasAfter = false;

  get before() { return this.hasBefore ? this.rows[0]?.id ?? null : null; }
  get after() { return this.hasAfter ? this.rows.at(-1)?.id ?? null : null; }
  get needsReload() { return !this.rows.length && (this.hasBefore || this.hasAfter); }

  remove(id: number) {
    this.deleted.add(id);
    this.rows = this.rows.filter(row => row.id !== id);
  }

  apply(page: MessagePage, direction?: "before" | "after") {
    if (direction !== "after") this.hasBefore = page.before !== null;
    if (direction !== "before") this.hasAfter = page.after !== null;
    const rows = page.messages.filter(row => !this.deleted.has(row.id));
    if (direction === "before") this.rows.unshift(...rows);
    else if (direction === "after") this.rows.push(...rows);
    else this.rows = rows;
    return rows;
  }
}

// recheck both boundaries after each round in case pagination advanced while one side waited
export async function refreshExtensions(
  page: MessagePage,
  earlier: () => Message | undefined,
  later: () => Message | undefined,
  load: (direction: "before" | "after", cursor: number) => Promise<MessagePage>,
): Promise<MessagePage> {
  const result = { ...page, messages: [...page.messages] };
  const visited = { before: new Set<number>(), after: new Set<number>() };
  function extend(direction: "before" | "after", target?: Message) {
    const left = direction === "before";
    const sign = left ? -1 : 1;
    const cursor = result[direction];
    const edge = left ? result.messages[0] : result.messages.at(-1);
    if (!target || !edge || cursor === null || visited[direction].has(cursor) ||
        sign * messageOrder(target, edge) <= 0) return;
    visited[direction].add(cursor);
    return load(direction, cursor).then(next => {
      const far = left ? next.messages[0] : next.messages.at(-1);
      if (far && sign * messageOrder(far, edge) <= 0) return;
      if (left) result.messages.unshift(...next.messages);
      else result.messages.push(...next.messages);
      result[direction] = next[direction];
    }).catch(cause => {
      if (cause?.status !== 404) return;
      result.messages = result.messages.filter(row => row.id !== cursor);
      const replacement = left ? result.messages[0] : result.messages.at(-1);
      if (replacement) result[direction] = replacement.id;
    });
  }
  while (true) {
    const left = extend("before", earlier());
    const right = extend("after", later());
    if (!left && !right) return result;
    await Promise.all([left, right]);
  }
}
