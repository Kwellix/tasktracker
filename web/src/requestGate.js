// Keeps only the newest of a series of async requests: starting a new one aborts the old one, and
// anything that still arrives late can tell it is obsolete with `isCurrent(token)`.

export function createRequestGate() {
  let generation = 0;
  let controller = null;
  return {
    /** Start a request; the previous one (if any) is aborted and becomes obsolete. */
    begin() {
      controller?.abort();
      controller = new AbortController();
      generation += 1;
      return { token: generation, signal: controller.signal };
    },
    isCurrent: (token) => token === generation,
    /** Token of the newest request (so dependent requests can check they still belong to it). */
    current: () => generation,
    /** Abort everything in flight and make every outstanding token obsolete (route left, component unmounted). */
    cancel() {
      controller?.abort();
      controller = null;
      generation += 1;
    },
  };
}

export const isAbort = (err) => err?.name === 'AbortError';
