import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { createHash } from 'node:crypto';
import { mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { buildUrl, pin } from './pin-native.mjs';

const script = fileURLToPath(new URL('./pin-native.mjs', import.meta.url));
const sha = (b) => createHash('sha256').update(b).digest('hex');

test('buildUrl follows the libretro build server layout', () => {
  const core = (os, arch) => ({ name: 'fceumm', os, arch, kind: 'core' });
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
  '/nightly/linux/x86_64/latest/fceumm_libretro.so.zip': Buffer.from('fake core one'),
  '/nightly/apple/osx/arm64/latest/fceumm_libretro.dylib.zip': Buffer.from('fake core two'),
  '/emu.AppImage': Buffer.from('fake emulator'),
};
const doc = (base) => ({
  note: 'n',
  builds: [
    { name: 'fceumm', os: 'linux', arch: 'x64', kind: 'core' },
    { name: 'fceumm', os: 'macos', arch: 'arm64', kind: 'core' },
    { name: 'emu', os: 'linux', arch: 'amd64', kind: 'program', url: `${base}/emu.AppImage`, sha256: 'old', size: 1 },
  ],
});

test('pin writes sha256 and size, check verifies', async () => {
  const { srv, base } = await serve(files);
  try {
    const d = doc(base);
    const r = await pin(d, { base });
    assert.deepEqual(r.failed, []);
    assert.equal(r.changed.length, 3);
    assert.equal(d.builds[0].sha256, sha(Buffer.from('fake core one')));
    assert.equal(d.builds[0].size, 13);
    assert.equal(d.builds[2].sha256, sha(Buffer.from('fake emulator')));
    const again = await pin(d, { base, check: true });
    assert.deepEqual(again, { changed: [], failed: [] });
    d.builds[1].sha256 = 'wrong';
    const bad = await pin(d, { base, check: true });
    assert.equal(bad.changed.length, 1);
    assert.equal(d.builds[1].sha256, 'wrong', 'check never writes');
  } finally { srv.close(); }
});

test('a missing file fails and leaves the entry', async () => {
  const { srv, base } = await serve({});
  try {
    const d = doc(base);
    const r = await pin(d, { base });
    assert.equal(r.failed.length, 3);
    assert.equal(d.builds[2].sha256, 'old');
  } finally { srv.close(); }
});

test('the command writes the file and --check verifies it', async () => {
  const { srv, base } = await serve(files);
  try {
    const dir = await mkdtemp(join(tmpdir(), 'pin-'));
    const file = join(dir, 'builds.json');
    await writeFile(file, JSON.stringify(doc(base), null, 2) + '\n');
    const run = (...a) => new Promise((res) => {
      import('node:child_process').then(({ spawn }) => {
        const p = spawn(process.execPath, [script, '--file', file, '--base', base, ...a]);
        p.on('close', (code) => res(code));
      });
    });
    assert.equal(await run('--check'), 1);
    assert.equal(await run(), 0);
    const out = JSON.parse(await readFile(file, 'utf8'));
    assert.equal(out.builds[1].size, 13);
    assert.equal(await run('--check'), 0);
  } finally { srv.close(); }
});
