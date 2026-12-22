#!/usr/bin/env node
// Release step: writes native.json, the schema 7 list of every native file the module may run
// (https://schemas.wittymediaserver.com/module/7/native.json), from the catalogue in builds.json.
//
//   node scripts/pin-native.mjs --write    download every build, unpack the file that runs, hash it,
//                                          write native.json (and the download pins of builds.json)
//   node scripts/pin-native.mjs            the same, but write nothing; exit 1 on any difference
//
// What is hashed is the file the host verifies, not the download: a core is the
// <id>_libretro.<ext> inside its zip, an emulator the program (`entry`) inside its archive. Its
// name in native.json is the file's name without folders. Schema 7 has no name for 32-bit ARM,
// 32-bit x86 or FreeBSD yet, so those builds stay in builds.json and are left out here (see SUPPORTED;
// so is one with an `unlisted` reason in builds.json); a universal macOS build is one entry for each architecture.
//
// Options: --file <path>      the catalogue (default builds.json at the repository root)
//          --out <path>       native.json (default: beside the catalogue)
//          --base <url>       replaces https://buildbot.libretro.com, for tests
//          --jobs <n>         builds at once (default 4)
//          --archives <list>  only these archive kinds are opened, comma separated (default: every
//                             kind this computer can open: a disk image needs a Mac). Entries for
//                             the builds left out are kept as native.json has them.
//          --programs <list>  only these emulators are fetched, comma separated, and the support files;
//                             every other entry is kept as native.json has it.
//          --keep <folder>    keeps the support files' archives there.
//          --unpacker <cmd>   the program that opens an archive, called as
//                             <cmd> <archive kind> <archive> <folder> <entry>
//                             (default: the Rust example `unpack-entry` of wittyplay-emulators, the
//                             very code that installs an emulator). A disk image on a Mac is opened
//                             here with hdiutil.
// Node 24, no dependencies.
import { createHash } from 'node:crypto';
import { createReadStream, createWriteStream } from 'node:fs';
import { copyFile, lstat, mkdtemp, readFile, realpath, rm, writeFile, mkdir } from 'node:fs/promises';
import { execFile } from 'node:child_process';
import { tmpdir } from 'node:os';
import { fileURLToPath } from 'node:url';
import { resolve, dirname, join, sep, basename } from 'node:path';
import { pipeline } from 'node:stream/promises';

export const BUILDBOT = 'https://buildbot.libretro.com';
const SUPPORT = 'https://buildbot.libretro.com/assets/system';
const MAX_BYTES = 1 << 30;
const MAX_ENTRIES = 4096; // schemas/7/native.json
const MAX_SIZE = 4294967296;
const NAME = /^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$/;

// The libretro build server's folder for each operating system and architecture of builds.json.
const PLATFORMS = {
  'windows/x64': 'windows/x86_64',
  'linux/x64': 'linux/x86_64',
  'linux/arm64': 'linux/aarch64',
  'linux/arm32': 'linux/armv7-neon-hf',
  'macos/x64': 'apple/osx/x86_64',
  'macos/arm64': 'apple/osx/arm64',
};
const EXT = { windows: '.dll', macos: '.dylib', linux: '.so' };
/** builds.json's operating systems as native.json names them. */
const OS = { windows: 'windows', linux: 'linux', macos: 'macos', freebsd: 'freebsd' };
/** builds.json's architectures as native.json names them; `universal` (macOS) is both. */
const ARCH = { x64: ['x86_64'], arm64: ['aarch64'], arm32: ['armv7'], x86: ['x86'], universal: ['x86_64', 'aarch64'] };
/**
 * The os/arch pairs the pinned schema (module API 7, schemas/7/native.json) can express: the one
 * place that says what native.json may hold. A build for any other pair stays in builds.json and is
 * left out of native.json; when the schema gains a target (linux/armv7, linux/x86, freebsd/x86_64,
 * freebsd/aarch64), add it here and nowhere else.
 */
export const SUPPORTED = ['linux/x86_64', 'linux/aarch64', 'macos/x86_64', 'macos/aarch64', 'windows/x86_64', 'windows/aarch64'];
const KIND = { core: 'library', program: 'program' };

/** The URL a build is downloaded from: its own `url`, or for a core the build server's latest nightly. */
export function buildUrl(build, base = BUILDBOT) {
  if (build.url) return build.url;
  if (build.kind !== 'core') throw new Error(`${build.name}: a ${build.kind} build needs a url`);
  const dir = PLATFORMS[`${build.os}/${build.arch}`];
  if (!dir) throw new Error(`${build.name}: no libretro build folder for ${build.os}/${build.arch}`);
  if (!/^[a-z0-9][a-z0-9_-]{0,63}$/.test(build.name)) throw new Error(`${build.name}: not a core id`);
  return `${base}/nightly/${dir}/latest/${build.name}_libretro${EXT[build.os]}.zip`;
}

/**
 * What a build adds to native.json: `{ dropped }` (the reason) when schema 7 has no name for it,
 * else the archive to open, the file inside, and the entries (name, os, arch, kind) it stands for.
 */
export function planBuild(b) {
  if (b.unlisted) return { dropped: `unlisted: ${b.unlisted}` };
  const os = OS[b.os];
  if (!os) return { dropped: `unknown operating system ${b.os}` };
  const arches = ARCH[b.arch];
  if (!arches) return { dropped: `unknown architecture ${b.arch}` };
  const kind = KIND[b.kind];
  if (!kind) return { dropped: `unknown kind ${b.kind}` };
  let archive, entry;
  if (b.kind === 'core') {
    if (b.arch === 'universal') return { dropped: 'a core is built for one architecture' };
    archive = 'zip';
    entry = `${b.name}_libretro${EXT[os]}`;
  } else {
    archive = b.archive;
    entry = String(b.entry ?? '').replaceAll('\\', '/');
    if (!archive || !entry) throw new Error('a program needs its archive and entry');
  }
  const name = basename(entry);
  const targets = arches.map((arch) => ({ name, os, arch, kind })).filter((t) => SUPPORTED.includes(`${t.os}/${t.arch}`));
  if (!targets.length) return { dropped: `the pinned schema has no ${os}/${arches.join(' or ')} yet` };
  return { archive, entry, targets };
}

const keyOf = (e) => `${e.os}/${e.arch}/${e.name}`;
const sortKey = (e) => `${e.os}/${e.arch}/${e.kind}/${e.name}`;
const order = (a, b) => (sortKey(a) < sortKey(b) ? -1 : 1);

/** Checks a native.json list against schemas/7/native.json; returns the problems. */
export function validate(list) {
  const bad = [];
  if (!Array.isArray(list)) return ['not a list'];
  if (list.length > MAX_ENTRIES) bad.push(`${list.length} entries, at most ${MAX_ENTRIES}`);
  const seen = new Set();
  for (const e of list) {
    const label = `${e?.name} ${e?.os}/${e?.arch}`;
    const keys = Object.keys(e ?? {}).sort().join();
    if (keys !== 'arch,kind,name,os,sha256,size') bad.push(`${label}: fields are ${keys}`);
    if (!NAME.test(e.name ?? '')) bad.push(`${label}: not a file name`);
    if (!/^[0-9a-f]{64}$/.test(e.sha256 ?? '')) bad.push(`${label}: sha256`);
    if (!SUPPORTED.includes(`${e.os}/${e.arch}`)) bad.push(`${label}: os/arch`);
    if (!['library', 'program'].includes(e.kind)) bad.push(`${label}: kind`);
    if (!Number.isInteger(e.size) || e.size <= 0 || e.size > MAX_SIZE) bad.push(`${label}: size`);
    if (seen.has(keyOf(e))) bad.push(`${label}: listed twice`);
    seen.add(keyOf(e));
  }
  return bad;
}

/** Downloads a URL (at most 1 GB) to a file, trying again after a dropped connection or a server error. */
export async function download(url, to, fetchFn = fetch, { tries = 4, wait = 2000 } = {}) {
  for (let n = 1; ; n++) {
    try {
      return await downloadOnce(url, to, fetchFn);
    } catch (e) {
      if (n >= tries || !e.retry) throw e;
      await new Promise((r) => setTimeout(r, wait * n));
    }
  }
}

async function downloadOnce(url, to, fetchFn) {
  let res;
  try {
    res = await fetchFn(url, { redirect: 'follow' });
  } catch (e) {
    throw Object.assign(new Error(`${url}: ${e.cause?.message ?? e.message}`), { retry: true });
  }
  if (!res.ok && res.status >= 500) throw Object.assign(new Error(`${url}: ${res.status} ${res.statusText}`), { retry: true });
  if (!res.ok) throw new Error(`${url}: ${res.status} ${res.statusText}`);
  const h = createHash('sha256');
  let size = 0;
  const count = async function* (src) {
    for await (const chunk of src) {
      size += chunk.length;
      if (size > MAX_BYTES) throw new Error(`${url}: more than 1 GB`);
      h.update(chunk);
      yield chunk;
    }
  };
  await pipeline(count(res.body), createWriteStream(to));
  return { sha256: h.digest('hex'), size };
}

/** The sha256 and size of a file, which must be a plain file inside `root`. */
export async function hashEntry(root, entry) {
  const parts = entry.split('/');
  if (!parts.length || parts.some((p) => !p || p === '.' || p === '..')) throw new Error(`${entry}: not a path inside the archive`);
  const file = join(root, ...parts);
  const st = await lstat(file).catch(() => null);
  if (!st) throw new Error(`${entry} is not in the archive`);
  if (!st.isFile()) throw new Error(`${entry} is not a plain file`);
  if (!(await realpath(file)).startsWith((await realpath(root)) + sep)) throw new Error(`${entry} leaves the folder`);
  const h = createHash('sha256');
  let size = 0;
  for await (const chunk of createReadStream(file)) {
    size += chunk.length;
    h.update(chunk);
  }
  return { sha256: h.digest('hex'), size };
}

const run = (cmd, args) =>
  new Promise((res, rej) => {
    execFile(cmd, args, { maxBuffer: 1 << 24 }, (err, out, errOut) =>
      err ? rej(new Error(`${cmd} ${args[0] ?? ''}: ${(errOut || err.message).trim().split('\n').slice(-3).join(' | ')}`)) : res(out));
  });

const repo = resolve(dirname(fileURLToPath(import.meta.url)), '..');

/** The default unpacker: the Rust example of wittyplay-emulators, which installs an emulator by the same code. */
export function rustUnpacker() {
  return async (kind, archive, dir, entry) => {
    await run('cargo', ['run', '-q', '--release', '--manifest-path', join(repo, 'Cargo.toml'), '-p', 'wittyplay-emulators', '--example', 'unpack-entry', '--', kind, archive, dir, entry]);
  };
}

/** An unpacker that runs `cmd` (words split on spaces) as <cmd> kind archive folder entry. */
export function commandUnpacker(cmd) {
  const [prog, ...head] = cmd.split(/\s+/).filter(Boolean);
  return async (kind, archive, dir, entry) => {
    await run(prog, [...head, kind, archive, dir, entry]);
  };
}

/**
 * Opens an archive into `dir`. A disk image is only readable on a Mac, where hdiutil mounts it
 * read-only and the entry is copied out; everything else goes to `unpacker`.
 */
export function openArchive(unpacker) {
  return async (kind, archive, dir, entry) => {
    if (kind !== 'dmg') return unpacker(kind, archive, dir, entry);
    if (process.platform !== 'darwin') throw new Error('a disk image can only be opened on a Mac');
    const mnt = await mkdtemp(join(tmpdir(), 'pin-dmg-'));
    try {
      await run('/usr/bin/hdiutil', ['attach', '-readonly', '-nobrowse', '-noautoopen', '-noverify', '-mountpoint', mnt, archive]);
      try {
        await hashEntry(mnt, entry); // refuses anything but a plain file inside the image
        const to = join(dir, ...entry.split('/'));
        await mkdir(dirname(to), { recursive: true });
        await pipeline(createReadStream(join(mnt, ...entry.split('/'))), createWriteStream(to));
      } finally {
        await run('/usr/bin/hdiutil', ['detach', '-force', '-quiet', mnt]).catch(() => {});
      }
    } finally {
      await rm(mnt, { recursive: true, force: true });
    }
  };
}

/** The archive kinds that can be read on this computer. */
export function openable() {
  return ['zip', 'tar.gz', 'tar.xz', '7z', 'appimage', ...(process.platform === 'darwin' ? ['dmg'] : [])];
}

/** The support files some cores need: pinned too, or the module installs none. */
export async function pinSupport(doc, { write = false, fetchFn = fetch, wait = 2000, keep = '' } = {}) {
  const changed = [];
  const failed = [];
  for (const s of doc.support ?? []) {
    const dir = await mkdtemp(join(tmpdir(), 'pin-'));
    try {
      const got = await download(`${SUPPORT}/${s.name}.zip`, join(dir, 'support.zip'), fetchFn, { wait });
      if (got.sha256 !== s.sha256 || got.size !== s.size) {
        changed.push(`${s.name} support files`);
        if (write) Object.assign(s, got);
      }
      if (keep) await copyFile(join(dir, 'support.zip'), join(keep, `${s.name}.zip`));
    } catch (e) {
      failed.push(`${s.name} support files: ${e.message}`);
    } finally {
      await rm(dir, { recursive: true, force: true });
    }
  }
  return { changed, failed };
}

/**
 * Works out native.json from the catalogue.
 *   doc       builds.json, whose programs get the sha256 and size of their download when write is set
 *   open      (kind, archive, folder, entry) => unpacks the archive
 *   archives  the archive kinds to open; builds in others keep the entries of `existing`
 *   programs  the emulators to fetch; every other build keeps the entries of `existing`
 * Returns { entries, dropped, failed, notes, changed }; `entries` is the new list, in order. A build
 * that fails leaves its entries out and is in `failed`.
 */
export async function pin(doc, { write = false, base = BUILDBOT, jobs = 4, fetchFn = fetch, wait = 2000, open, archives, programs, keep = '', existing = [], log = () => {} }) {
  const dropped = [];
  const failed = [];
  const notes = [];
  const changed = [];
  const entries = [];
  const work = [];
  const left = new Map(existing.map((e) => [keyOf(e), e]));
  for (const b of doc.builds) {
    const label = `${b.name} ${b.os}/${b.arch}`;
    let plan;
    try {
      plan = planBuild(b);
    } catch (e) {
      failed.push(`${label}: ${e.message}`);
      continue;
    }
    if (plan.dropped) {
      dropped.push(`${label}: ${plan.dropped}`);
      continue;
    }
    if ((archives && !archives.includes(plan.archive)) || (programs && !(b.kind === 'program' && programs.includes(b.name)))) {
      // Not opened here: native.json keeps what it has.
      for (const t of plan.targets) {
        const had = left.get(keyOf(t));
        if (had) entries.push(had);
        else notes.push(`${label}: not fetched here (${plan.archive}), and native.json has no entry for ${t.name} ${t.os}/${t.arch}`);
      }
      continue;
    }
    work.push({ b, label, plan });
  }
  const queue = [...work];
  const worker = async () => {
    for (let w = queue.shift(); w; w = queue.shift()) {
      const { b, label, plan } = w;
      const dir = await mkdtemp(join(tmpdir(), 'pin-'));
      try {
        const file = join(dir, 'download');
        const got = await download(buildUrl(b, base), file, fetchFn, { wait });
        if (b.kind === 'program' && (b.sha256 !== got.sha256 || b.size !== got.size)) {
          changed.push(`${label}: the download is not the one builds.json pins`);
          if (write) {
            b.sha256 = got.sha256;
            b.size = got.size;
          }
        }
        const tree = join(dir, 'tree');
        await mkdir(tree);
        await open(plan.archive, file, tree, plan.entry);
        const f = await hashEntry(tree, plan.entry);
        if (f.size === 0) throw new Error(`${plan.entry} is empty`);
        for (const t of plan.targets) entries.push({ name: t.name, sha256: f.sha256, os: t.os, arch: t.arch, kind: t.kind, size: f.size });
        log(`${label}: ${plan.entry} ${f.sha256} ${f.size}`);
      } catch (e) {
        failed.push(`${label}: ${e.message}`);
      } finally {
        await rm(dir, { recursive: true, force: true });
      }
    }
  };
  await Promise.all(Array.from({ length: Math.max(1, jobs) }, worker));
  const support = await pinSupport(doc, { write, fetchFn, wait, keep });
  changed.push(...support.changed);
  failed.push(...support.failed);
  entries.sort(order);
  failed.push(...validate(entries));
  return { entries, dropped, failed, notes, changed };
}

/** native.json as it is written. */
export const render = (entries) => JSON.stringify(entries, null, 2) + '\n';

async function main(argv) {
  const opt = { write: false, base: BUILDBOT, jobs: 4, file: join(repo, 'builds.json'), out: '', archives: null, unpacker: '' };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === '--write') opt.write = true;
    else if (a === '--check') opt.write = false;
    else if (a === '--support-only') opt.supportOnly = true;
    else if (a === '--file') opt.file = resolve(argv[++i]);
    else if (a === '--out') opt.out = resolve(argv[++i]);
    else if (a === '--base') opt.base = argv[++i].replace(/\/+$/, '');
    else if (a === '--jobs') opt.jobs = Number(argv[++i]);
    else if (a === '--archives') opt.archives = argv[++i].split(',').filter(Boolean);
    else if (a === '--programs') opt.programs = argv[++i].split(',').filter(Boolean);
    else if (a === '--keep') opt.keep = resolve(argv[++i]);
    else if (a === '--unpacker') opt.unpacker = argv[++i];
    else throw new Error(`unknown option ${a}`);
  }
  const out = opt.out || join(dirname(opt.file), 'native.json');
  const doc = JSON.parse(await readFile(opt.file, 'utf8'));
  const before = JSON.stringify(doc);
  // Only the three support downloads: no core build is fetched and native.json stays as it is.
  if (opt.supportOnly) {
    const { changed, failed } = await pinSupport(doc, { write: opt.write, keep: opt.keep });
    for (const f of failed) console.error(`FAILED ${f}`);
    if (!opt.write) {
      for (const c of changed) console.error(`DIFFERS ${c}`);
      return failed.length || changed.length ? 1 : 0;
    }
    if (failed.length) return 1;
    if (JSON.stringify(doc) !== before) await writeFile(opt.file, JSON.stringify(doc, null, 2) + '\n');
    return 0;
  }
  const existing = JSON.parse(await readFile(out, 'utf8').catch(() => '[]'));
  const open = openArchive(opt.unpacker ? commandUnpacker(opt.unpacker) : rustUnpacker());
  const { entries, dropped, failed, notes, changed } = await pin(doc, {
    write: opt.write, base: opt.base, jobs: opt.jobs, open, archives: opt.archives ?? openable(), programs: opt.programs, keep: opt.keep, existing, log: (m) => console.error(m),
  });
  for (const d of dropped) console.error(`DROPPED ${d}`);
  for (const n of notes) console.error(`NOTE ${n}`);
  for (const f of failed) console.error(`FAILED ${f}`);
  const text = render(entries);
  const same = text === (await readFile(out, 'utf8').catch(() => ''));
  const count = {};
  for (const e of entries) count[`${e.os}/${e.arch}/${e.kind}`] = (count[`${e.os}/${e.arch}/${e.kind}`] ?? 0) + 1;
  console.error(`${entries.length} entries ${JSON.stringify(count)}, ${dropped.length} builds dropped`);
  if (!opt.write) {
    for (const c of changed) console.error(`DIFFERS ${c}`);
    if (!same) console.error('DIFFERS native.json is not what the builds give');
    return failed.length || changed.length || notes.length || !same ? 1 : 0;
  }
  if (failed.length) return 1;
  await writeFile(out, text);
  if (JSON.stringify(doc) !== before) await writeFile(opt.file, JSON.stringify(doc, null, 2) + '\n');
  console.error(`wrote ${out}`);
  return 0;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main(process.argv.slice(2)).then((c) => process.exit(c), (e) => { console.error(e.message); process.exit(2); });
}
