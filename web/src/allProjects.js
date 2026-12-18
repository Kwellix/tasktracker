// All-projects grouping: columns with the same status name across projects become one group.

export const statusKey = (name) => name.trim().toLowerCase();

/**
 * Group every visible column of the active projects by status name, in saved project order
 * and each project's column order. The first column supplies the display name/color.
 */
export function groupAllColumns(columns, projects) {
  const active = projects.filter((p) => !p.archived);
  const order = new Map(active.map((p, i) => [p.id, i]));
  const sorted = columns
    .filter((c) => order.has(c.projectId) && !c.hidden)
    .sort((a, b) => order.get(a.projectId) - order.get(b.projectId) || a.position - b.position || a.id - b.id);
  const groups = new Map();
  for (const column of sorted) {
    const key = statusKey(column.name);
    let group = groups.get(key);
    if (!group) {
      group = { key, name: column.name, color: column.color, isDone: column.isDone, columns: [] };
      groups.set(key, group);
    } else {
      group.isDone = group.isDone && column.isDone;
    }
    group.columns.push(column);
  }
  return [...groups.values()];
}
