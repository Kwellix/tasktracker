// Pure helpers for the all-projects List scope: page merging, card patching and reconciliation rules.

/** Total number of cards across groups. */
export const countCards = (groups) => groups.reduce((n, g) => n + g.cards.length, 0);

/**
 * Append a page to the loaded groups. A project's group may continue on the next page, so groups merge by
 * project id; a card that is already loaded (an edit shifted the ordering between requests) is kept once.
 */
export function mergePage(groups, page) {
  const seen = new Set();
  for (const g of groups) for (const c of g.cards) seen.add(c.id);
  const out = groups.map((g) => ({ ...g, cards: [...g.cards] }));
  const byProject = new Map(out.map((g) => [g.project.id, g]));
  for (const g of page) {
    let target = byProject.get(g.project.id);
    for (const c of g.cards) {
      if (seen.has(c.id)) continue;
      seen.add(c.id);
      if (!target) {
        target = { project: g.project, cards: [] };
        out.push(target);
        byProject.set(g.project.id, target);
      }
      target.cards.push(c);
    }
  }
  return out;
}

/** Drop a card (and its group when it becomes empty). Returns the same array when the card is not present. */
export function removeCard(groups, id) {
  if (!groups.some((g) => g.cards.some((c) => c.id === id))) return groups;
  return groups.map((g) => ({ ...g, cards: g.cards.filter((c) => c.id !== id) })).filter((g) => g.cards.length);
}

/** The list card for a full task: what the screen shows without the heavy fields. */
export function cardFromTask(task, columns, previous) {
  const column = columns?.find((c) => c.id === task.columnId);
  return {
    id: task.id,
    title: task.title,
    column: column ? { id: column.id, name: column.name, color: column.color, hidden: !!column.hidden } : previous?.column,
    priority: task.priority,
    dueAt: task.dueAt ?? null,
    dueHasTime: !!task.dueHasTime,
  };
}

/** Refresh a card in place from an edited task (same project only: other moves are repaired by a reload). */
export function patchCard(groups, projectId, task, columns) {
  let found = false;
  const next = groups.map((g) => {
    if (g.project.id !== projectId || !g.cards.some((c) => c.id === task.id)) return g;
    found = true;
    return { ...g, cards: g.cards.map((c) => (c.id === task.id ? cardFromTask(task, columns, c) : c)) };
  });
  return found ? next : groups;
}

/** Whether a task still belongs in the all-projects List scope (done-column and archived tasks do not). */
export const isOpenTask = (task, columns) => !task.archived && !columns.find((c) => c.id === task.columnId)?.isDone;

/**
 * Apply the server's version of a task after a write. Fields another in-flight write still owns keep their
 * optimistic local value, so an older full response never overwrites newer unrelated edits.
 * @param {Set<string>|string[]} protectedKeys task fields with pending local writes
 */
export function mergeServerTask(current, response, protectedKeys) {
  const keep = new Set(protectedKeys);
  if (!keep.size) return response;
  const out = { ...response };
  for (const k of keep) if (k in current) out[k] = current[k];
  return out;
}

/**
 * Refetch a list from the first page until at least `wanted` cards are loaded (or it ends), so a refresh after
 * an edit keeps the extent the user already scrolled through and never duplicates a card.
 * @param {(cursor:string|null) => Promise<{groups:any[], nextCursor:string|null}>} fetchPage
 */
export async function loadExtent(fetchPage, wanted, { maxPages = 12 } = {}) {
  let groups = [];
  let cursor = null;
  for (let i = 0; i < maxPages; i++) {
    const page = await fetchPage(cursor);
    groups = mergePage(groups, page.groups);
    cursor = page.nextCursor ?? null;
    if (!cursor || countCards(groups) >= wanted) break;
  }
  return { groups, nextCursor: cursor };
}
