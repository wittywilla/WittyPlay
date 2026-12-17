#!/usr/bin/env node
// Release step: pins the sha256 and size of every build listed in native.json.
//
//   node scripts/pin-native.mjs            download each build, hash it, write native.json
//   node scripts/pin-native.mjs --check    download and verify only; exit 1 on any difference
//
// Options: --file <path> (default native.json next to the repository root),
//          --base <url>   (replaces https://buildbot.libretro.com, for tests),
//          --jobs <n>     (downloads at once, default 4).
// Node 24, no dependencies.
import { createHash } from 'node:crypto';
import { readFile, writeFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import { resolve, dirname } from 'node:path';

export const BUILDBOT = 'https://buildbot.libretro.com';
const MAX_BYTES = 1 << 30;

// The libretro build server's folder for each operating system and architecture of native.json.
const PLATFORMS = {
  'windows/x64': 'windows/x86_64',
  'linux/x64': 'linux/x86_64',
  'linux/arm64': 'linux/aarch64',
  'linux/arm32': 'linux/armv7-neon-hf',
  'macos/x64': 'apple/osx/x86_64',
  'macos/arm64': 'apple/osx/arm64',
};
const EXT = { windows: '.dll', macos: '.dylib', linux: '.so' };

/** The URL a build is downloaded from: its own `url`, or for a core the build server's latest nightly. */
export function buildUrl(build, base = BUILDBOT) {
  if (build.url) return build.url;
  if (build.kind !== 'core') throw new Error(`${build.name}: a ${build.kind} build needs a url`);
  const dir = PLATFORMS[`${build.os}/${build.arch}`];
  if (!dir) throw new Error(`${build.name}: no libretro build folder for ${build.os}/${build.arch}`);
  if (!/^[a-z0-9][a-z0-9_-]{0,63}$/.test(build.name)) throw new Error(`${build.name}: not a core id`);
  return `${base}/nightly/${dir}/latest/${build.name}_libretro${EXT[build.os]}.zip`;
}

/** Downloads a URL (at most 1 GB) and returns its sha256 and size. */
export async function hashUrl(url, fetchFn = fetch) {
  const res = await fetchFn(url, { redirect: 'follow' });
  if (!res.ok) throw new Error(`${url}: ${res.status} ${res.statusText}`);
  const h = createHash('sha256');
  let size = 0;
  for await (const chunk of res.body) {
    size += chunk.length;
    if (size > MAX_BYTES) throw new Error(`${url}: more than 1 GB`);
    h.update(chunk);
  }
  return { sha256: h.digest('hex'), size };
}

/**
 * Pins (or with check, verifies) every build of the document in place.
 * Returns { changed, failed } lists of messages; a failed download leaves its entry as it was.
 */
export async function pin(doc, { check = false, base = BUILDBOT, jobs = 4, fetchFn = fetch, log = () => {} } = {}) {
  const changed = [];
  const failed = [];
  const queue = [...doc.builds];
  const worker = async () => {
    for (let b = queue.shift(); b; b = queue.shift()) {
      const label = `${b.name} ${b.os}/${b.arch}`;
      try {
        const url = buildUrl(b, base);
        const got = await hashUrl(url, fetchFn);
        if (b.sha256 !== got.sha256 || b.size !== got.size) {
          changed.push(label);
          if (!check) {
            b.sha256 = got.sha256;
            b.size = got.size;
          }
        }
        log(`${label}: ${got.sha256} ${got.size}`);
      } catch (e) {
        failed.push(`${label}: ${e.message}`);
      }
    }
  };
  await Promise.all(Array.from({ length: Math.max(1, jobs) }, worker));
  return { changed, failed };
}

async function main(argv) {
  const opt = { check: false, base: BUILDBOT, jobs: 4, file: resolve(dirname(fileURLToPath(import.meta.url)), '..', 'native.json') };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === '--check') opt.check = true;
    else if (a === '--file') opt.file = resolve(argv[++i]);
    else if (a === '--base') opt.base = argv[++i].replace(/\/+$/, '');
    else if (a === '--jobs') opt.jobs = Number(argv[++i]);
    else throw new Error(`unknown option ${a}`);
  }
  const doc = JSON.parse(await readFile(opt.file, 'utf8'));
  const { changed, failed } = await pin(doc, { ...opt, log: (m) => console.error(m) });
  for (const f of failed) console.error(`FAILED ${f}`);
  if (opt.check) {
    for (const c of changed) console.error(`DIFFERS ${c}`);
    return failed.length || changed.length ? 1 : 0;
  }
  if (failed.length) return 1;
  await writeFile(opt.file, JSON.stringify(doc, null, 2) + '\n');
  console.error(`${changed.length} of ${doc.builds.length} builds pinned`);
  return 0;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main(process.argv.slice(2)).then((c) => process.exit(c), (e) => { console.error(e.message); process.exit(2); });
}
