// Apply the server's version of a task after a write. Fields another in-flight write still owns keep their
// optimistic local value, so an older full response never overwrites newer unrelated edits.
/**
 * @param {Set<string>|string[]} protectedKeys task fields with pending local writes
 */
export function mergeServerTask(current, response, protectedKeys) {
  const keep = new Set(protectedKeys);
  if (!keep.size) return response;
  const out = { ...response };
  for (const k of keep) if (k in current) out[k] = current[k];
  return out;
}
