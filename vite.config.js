import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import tailwindcss from '@tailwindcss/vite';
import { createHash } from 'node:crypto';
import { existsSync, readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { join, relative, resolve, sep } from 'node:path';

// After a production build, write dist/sw-precache.json: every built file (fingerprinted assets,
// icons, manifest, index.html shell) plus a content-derived version. The service worker installs
// that whole set atomically into a cache named after the version.
function swPrecache() {
  let outDir;
  return {
    name: 'tasktracker-sw-precache',
    apply: 'build',
    configResolved(config) {
      outDir = resolve(config.root, config.build.outDir);
    },
    closeBundle() {
      const walk = (dir) =>
        readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
          const full = join(dir, e.name);
          return e.isDirectory() ? walk(full) : [full];
        });
      const files = walk(outDir)
        .map((f) => relative(outDir, f).split(sep).join('/'))
        .filter((f) => f !== 'sw.js' && f !== 'sw-precache.json')
        .sort();
      const hash = createHash('sha256');
      const urls = [];
      for (const f of files) {
        const full = join(outDir, f);
        hash.update(f).update('\0').update(readFileSync(full)).update('\0');
        if (f === 'index.html') urls.unshift('/');
        else if (!f.endsWith('.map')) urls.push('/' + f);
      }
      const version = hash.digest('hex').slice(0, 16);
      writeFileSync(join(outDir, 'sw-precache.json'), JSON.stringify({ version, files: urls }));
      // A new build must change /sw.js bytes, otherwise the browser never installs the new worker.
      const swPath = join(outDir, 'sw.js');
      if (existsSync(swPath)) {
        writeFileSync(swPath, readFileSync(swPath, 'utf8').replaceAll('__TT_BUILD_VERSION__', version));
      }
    },
  };
}

export default defineConfig({
  root: 'web',
  plugins: [react(), tailwindcss(), swPrecache()],
  build: { outDir: 'dist', emptyOutDir: true, chunkSizeWarningLimit: 800 },
  server: {
    port: 5173,
    proxy: { '/api': { target: 'http://127.0.0.1:1717' } },
  },
});
