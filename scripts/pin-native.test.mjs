import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { createHash } from 'node:crypto';
import { spawn } from 'node:child_process';
import { chmod, mkdir, mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { SUPPORTED, buildUrl, hashEntry, pin, planBuild, render, validate } from './pin-native.mjs';

const script = fileURLToPath(new URL('./pin-native.mjs', import.meta.url));
const sha = (b) => createHash('sha256').update(b).digest('hex');
const core = (os, arch, name = 'fceumm') => ({ name, os, arch, kind: 'core' });

test('buildUrl follows the libretro build server layout', () => {
  const t = 'https://buildbot.libretro.com/nightly/';
  assert.equal(buildUrl(core('windows', 'x64')), t + 'windows/x86_64/latest/fceumm_libretro.dll.zip');
  assert.equal(buildUrl(core('linux', 'x64')), t + 'linux/x86_64/latest/fceumm_libretro.so.zip');
  assert.equal(buildUrl(core('linux', 'arm64')), t + 'linux/aarch64/latest/fceumm_libretro.so.zip');
  assert.equal(buildUrl(core('linux', 'arm32')), t + 'linux/armv7-neon-hf/latest/fceumm_libretro.so.zip');
  assert.equal(buildUrl(core('macos', 'x64')), t + 'apple/osx/x86_64/latest/fceumm_libretro.dylib.zip');
  assert.equal(buildUrl(core('macos', 'arm64')), t + 'apple/osx/arm64/latest/fceumm_libretro.dylib.zip');
  assert.equal(buildUrl({ kind: 'program', name: 'x', url: 'https://a/b' }), 'https://a/b');
  assert.throws(() => buildUrl(core('freebsd', 'x64')));
  assert.throws(() => buildUrl({ name: '../x', os: 'linux', arch: 'x64', kind: 'core' }));
});

test('planBuild maps names, drops what schema 7 cannot name and splits universal builds', () => {
  assert.deepEqual(planBuild(core('linux', 'x64')), {
    archive: 'zip', entry: 'fceumm_libretro.so', targets: [{ name: 'fceumm_libretro.so', os: 'linux', arch: 'x86_64', kind: 'library' }],
  });
  assert.equal(planBuild(core('windows', 'x64')).targets[0].name, 'fceumm_libretro.dll');
  assert.equal(planBuild(core('macos', 'arm64')).targets[0].name, 'fceumm_libretro.dylib');
  assert.equal(planBuild(core('macos', 'arm64')).targets[0].arch, 'aarch64');
  assert.match(planBuild(core('linux', 'arm32')).dropped, /armv7/);
  const prog = (os, arch, entry, archive = 'zip') => ({ name: 'emu', os, arch, kind: 'program', archive, entry });
  assert.match(planBuild(prog('freebsd', 'x64', 'emu')).dropped, /freebsd/);
  const uni = planBuild(prog('macos', 'universal', 'Emu.app/Contents/MacOS/Emu'));
  assert.deepEqual(uni.targets.map((t) => [t.name, t.os, t.arch, t.kind]), [
    ['Emu', 'macos', 'x86_64', 'program'], ['Emu', 'macos', 'aarch64', 'program'],
  ]);
  assert.equal(uni.entry, 'Emu.app/Contents/MacOS/Emu');
  assert.equal(planBuild(prog('windows', 'x64', 'Emu_2.6\\Emu.exe')).targets[0].name, 'Emu.exe');
  assert.match(planBuild({ ...prog('linux', 'x64', 'emu'), unlisted: 'withdrawn' }).dropped, /withdrawn/);
  assert.throws(() => planBuild({ name: 'emu', os: 'linux', arch: 'x64', kind: 'program' }));
});

test('validate holds a list to schema 7', () => {
  const good = { name: 'a_libretro.so', sha256: sha('a'), os: 'linux', arch: 'x86_64', kind: 'library', size: 1 };
  assert.deepEqual(validate([good]), []);
  for (const bad of [
    { ...good, sha256: sha('a').toUpperCase() }, { ...good, size: 0 }, { ...good, os: 'darwin' }, { ...good, arch: 'x64' }, { ...good, os: 'freebsd' }, { ...good, arch: 'armv7' },
    { ...good, kind: 'core' }, { ...good, name: 'dir/a.so' }, { ...good, extra: 1 },
  ]) assert.notEqual(validate([bad]).length, 0, JSON.stringify(bad));
  assert.match(validate([good, good])[0], /twice/);
});

// A fake archive is "ARCHIVE:" and the bytes of the file inside, so that the file that runs and the
// download are never the same bytes.
const archive = (inner) => Buffer.from(`ARCHIVE:${inner}`);
const fakeOpen = async (kind, file, dir, entry) => {
  const body = await readFile(file, 'utf8');
  if (!body.startsWith('ARCHIVE:')) throw new Error('not an archive');
  const to = join(dir, ...entry.split('/'));
  await mkdir(dirname(to), { recursive: true });
  await writeFile(to, body.slice('ARCHIVE:'.length));
};

async function serve(files) {
  const srv = createServer((req, res) => {
    const body = files[req.url];
    if (!body) { res.statusCode = 404; res.end(); return; }
    res.end(body);
  });
  await new Promise((r) => srv.listen(0, '127.0.0.1', r));
  return { srv, base: `http://127.0.0.1:${srv.address().port}` };
}

const files = {
  '/nightly/linux/x86_64/latest/fceumm_libretro.so.zip': archive('core one'),
  '/nightly/apple/osx/arm64/latest/fceumm_libretro.dylib.zip': archive('core two'),
  '/emu.zip': archive('the emulator'),
  '/uni.zip': archive('the universal emulator'),
  '/bsd.zip': archive('never read'),
};
const doc = (base) => ({
  note: 'n',
  builds: [
    core('linux', 'x64'),
    core('macos', 'arm64'),
    core('linux', 'arm32'),
    { name: 'emu', os: 'windows', arch: 'x64', kind: 'program', url: `${base}/emu.zip`, sha256: sha(files['/emu.zip']), size: files['/emu.zip'].length, archive: 'zip', entry: 'Emu_1/Emu.exe' },
    { name: 'uni', os: 'macos', arch: 'universal', kind: 'program', url: `${base}/uni.zip`, sha256: 'old', size: 1, archive: 'zip', entry: 'Uni.app/Contents/MacOS/Uni' },
    { name: 'bsd', os: 'freebsd', arch: 'x64', kind: 'program', url: `${base}/bsd.zip`, sha256: 'x', size: 1, archive: 'zip', entry: 'bsd' },
  ],
});

test('pin hashes the file that runs, not the download', async () => {
  const { srv, base } = await serve(files);
  try {
    const d = doc(base);
    const r = await pin(d, { base, open: fakeOpen, write: true });
    assert.deepEqual(r.failed, []);
    assert.equal(r.dropped.length, 2, 'arm32 and freebsd');
    const by = (name, os, arch) => r.entries.find((e) => e.name === name && e.os === os && e.arch === arch);
    assert.deepEqual(by('fceumm_libretro.so', 'linux', 'x86_64'), {
      name: 'fceumm_libretro.so', sha256: sha('core one'), os: 'linux', arch: 'x86_64', kind: 'library', size: 8,
    });
    assert.equal(by('fceumm_libretro.dylib', 'macos', 'aarch64').sha256, sha('core two'));
    assert.equal(by('Emu.exe', 'windows', 'x86_64').sha256, sha('the emulator'));
    assert.equal(by('Emu.exe', 'windows', 'x86_64').kind, 'program');
    const u = [by('Uni', 'macos', 'x86_64'), by('Uni', 'macos', 'aarch64')];
    assert.ok(u[0] && u[1]);
    assert.equal(u[0].sha256, u[1].sha256);
    assert.equal(u[0].sha256, sha('the universal emulator'));
    assert.equal(r.entries.length, 5);
    assert.deepEqual(validate(r.entries), []);
    // The download pins of a program are kept in builds.json: its stale pin is rewritten, a good one stays.
    assert.equal(d.builds[4].sha256, sha(files['/uni.zip']));
    assert.equal(d.builds[3].sha256, sha(files['/emu.zip']));
    assert.equal(r.changed.length, 1);
    // A core carries no hash in builds.json.
    assert.equal(d.builds[0].sha256, undefined);
    // The list is in a fixed order.
    const keys = r.entries.map((e) => `${e.os}/${e.arch}/${e.kind}/${e.name}`);
    assert.deepEqual(keys, [...keys].sort());
  } finally { srv.close(); }
});

test('a build that fails stays out of the list and is reported', async () => {
  const { srv, base } = await serve({ ...files, '/emu.zip': Buffer.from('not an archive') });
  try {
    const r = await pin(doc(base), { base, open: fakeOpen });
    assert.equal(r.failed.length, 1);
    assert.match(r.failed[0], /emu windows\/x64/);
    assert.equal(r.entries.some((e) => e.name === 'Emu.exe'), false);
    const gone = await serve({});
    try {
      assert.ok((await pin(doc(gone.base), { base: gone.base, open: fakeOpen })).failed.length >= 4);
    } finally { gone.srv.close(); }
  } finally { srv.close(); }
});

test('archives left out keep the entries native.json has', async () => {
  const { srv, base } = await serve(files);
  try {
    const kept = { name: 'Uni', sha256: sha('kept'), os: 'macos', arch: 'x86_64', kind: 'program', size: 4 };
    const d = doc(base);
    d.builds[4].archive = 'dmg';
    const r = await pin(d, { base, open: fakeOpen, archives: ['zip'], existing: [kept] });
    assert.deepEqual(r.entries.filter((e) => e.name === 'Uni'), [kept]);
    assert.equal(r.notes.length, 1, 'the other architecture has nothing to keep');
  } finally { srv.close(); }
});

test('hashEntry refuses anything but a plain file inside the folder', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'pin-t-'));
  await writeFile(join(dir, 'a'), 'abc');
  await mkdir(join(dir, 'd'));
  assert.deepEqual(await hashEntry(dir, 'a'), { sha256: sha('abc'), size: 3 });
  await assert.rejects(hashEntry(dir, 'missing'), /not in the archive/);
  await assert.rejects(hashEntry(dir, 'd'), /not a plain file/);
  await assert.rejects(hashEntry(dir, '../a'), /not a path/);
});

test('the command writes native.json and a check verifies it', async () => {
  const { srv, base } = await serve(files);
  try {
    const dir = await mkdtemp(join(tmpdir(), 'pin-'));
    const file = join(dir, 'builds.json');
    await writeFile(file, JSON.stringify(doc(base), null, 2) + '\n');
    const unpacker = join(dir, 'unpack.mjs');
    await writeFile(unpacker, `#!/usr/bin/env node
import { readFileSync, writeFileSync, mkdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
const [, file, dir, entry] = process.argv.slice(2);
const body = readFileSync(file, 'utf8');
if (!body.startsWith('ARCHIVE:')) { console.error('not an archive'); process.exit(1); }
const to = join(dir, ...entry.split('/'));
mkdirSync(dirname(to), { recursive: true });
writeFileSync(to, body.slice(8));
`);
    await chmod(unpacker, 0o755);
    const go = (...a) => new Promise((res) => {
      const p = spawn(process.execPath, [script, '--file', file, '--base', base, '--unpacker', unpacker, ...a]);
      p.on('close', (code) => res(code));
    });
    assert.equal(await go(), 1, 'nothing written yet');
    assert.equal(await go('--write'), 0);
    const out = JSON.parse(await readFile(join(dir, 'native.json'), 'utf8'));
    assert.equal(out.length, 5);
    assert.equal(await readFile(join(dir, 'native.json'), 'utf8'), render(out));
    assert.equal(await go(), 0);
    assert.equal(await go('--check'), 0);
    await writeFile(join(dir, 'native.json'), '[]\n');
    assert.equal(await go('--check'), 1);
    assert.equal(await go('--write'), 0);
    assert.equal(await go('--check'), 0);
  } finally { srv.close(); }
});

test('a dropped connection is tried again', async () => {
  const { srv, base } = await serve(files);
  try {
    let n = 0;
    const flaky = (url, o) => (++n < 3 ? Promise.reject(new TypeError('fetch failed')) : fetch(url, o));
    const r = await pin({ builds: [core('linux', 'x64')] }, { base, open: fakeOpen, fetchFn: flaky, wait: 1 });
    assert.deepEqual(r.failed, []);
    assert.equal(r.entries.length, 1);
    const never = await pin({ builds: [core('linux', 'x64')] }, { base, open: fakeOpen, fetchFn: () => Promise.reject(new TypeError('fetch failed')), wait: 1 });
    assert.equal(never.failed.length, 1);
  } finally { srv.close(); }
});

test('adding a target to SUPPORTED lets its builds into the list', () => {
  const arm = core('linux', 'arm32');
  assert.match(planBuild(arm).dropped, /armv7/);
  SUPPORTED.push('linux/armv7');
  try {
    assert.deepEqual(planBuild(arm).targets, [{ name: 'fceumm_libretro.so', os: 'linux', arch: 'armv7', kind: 'library' }]);
  } finally { SUPPORTED.pop(); }
});
