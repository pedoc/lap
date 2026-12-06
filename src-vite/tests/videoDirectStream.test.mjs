import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import ts from 'typescript';

const source = fs.readFileSync(new URL('../src/components/Video.vue', import.meta.url), 'utf8');
const start = source.indexOf('  const loadDirect = async');
const code = ts.transpile(source.slice(start, source.indexOf('  // Matroska files', start)), { target: ts.ScriptTarget.ES2022 });

const utils = fs.readFileSync(new URL('../src/common/utils.ts', import.meta.url), 'utf8');
const mediaUrlStart = utils.indexOf('let originalMediaBaseUrl');
const mediaUrlCode = ts.transpile(
  utils.slice(mediaUrlStart, utils.indexOf('// get country name', mediaUrlStart)).replaceAll('export ', ''),
  { target: ts.ScriptTarget.ES2022 },
);
const mediaBase = 'http://127.0.0.1:54321/media/token/';
const media = new Function('invoke', 'useUIStore', `
  ${mediaUrlCode}
  return { initializeOriginalMedia, getAssetSrc };
`)(
  async () => mediaBase,
  () => ({ getFileVersion: () => 2 }),
);
await media.initializeOriginalMedia();

function setup(isLinux, filePath, resolveUrl = async () => 'http://127.0.0.1/video', privateOptions = {}) {
  const calls = [], listeners = {}, timers = [];
  const player = {
    reset() { calls.push('reset'); },
    src(value) { calls.push(value); },
    one(name, fn) { listeners[name] = fn; },
    off(name) { delete listeners[name]; },
    load() { calls.push('load'); },
    videoWidth: () => 1920,
    videoHeight: () => 1080,
  };
  const create = new Function('isLinux', 'filePath', 'getVideoStreamUrl', 'getAssetSrc', 'player', 'resetCompatibilityProcessing', 'loadPrepared', 'handleSuccessfulLoad', 'loadAttemptCleanups', 'setTimeout', 'clearTimeout', 'DIRECT_PLAYBACK_TIMEOUT_MS', 'props', 'convertFileSrc', `
    let currentLoadId = 1, currentLoadingId = 1, nextUpIndex = 0;
    ${code}
    return { load: loadDirect };
  `);
  const controls = create(isLinux, filePath, async path => { calls.push(['stream', path]); return resolveUrl(); }, path => `asset:${path}`, player, () => {}, mode => calls.push(['prepare', mode]), () => calls.push('success'), [], fn => { timers.push(fn); return timers.length; }, () => {}, 8000, { privateTicket: '', privateUrl: '', ...privateOptions }, (ticket, protocol) => `${protocol}:${ticket}`);
  return { ...controls, calls, listeners, timers };
}

test('Linux MP4/M4V uses the original HTTP stream and retains playback fallback', async () => {
  for (const path of ['/nas/clip.mp4', '/Volumes/clip.M4V', 'C:\\Videos\\clip.mp4']) {
    const t = setup(true, path);
    await t.load(null);
    assert.deepEqual(t.calls[0], ['stream', path]);
    assert.ok(t.calls.some(c => c?.src === 'http://127.0.0.1/video'));
    assert.ok(!t.calls.some(c => c?.[0] === 'prepare'));
    t.listeners.error();
    t.timers[0]();
    assert.equal(t.calls.filter(c => c?.[0] === 'prepare').length, 1);
  }
});

test('other platforms and Linux WebM retain asset transport', async () => {
  for (const [linux, path] of [[false, '/clip.mp4'], [true, '/clip.webm']]) {
    const t = setup(linux, path);
    await t.load('video/mp4');
    assert.ok(t.calls.some(c => c?.src === `asset:${path}`));
    assert.ok(!t.calls.some(c => c?.[0] === 'stream'));
  }
});

test('private playback keeps its authorized transport instead of opening a public original stream', async () => {
  for (const privateUrl of ['', 'http://127.0.0.1/private/ticket']) {
    const t = setup(true, '/private/clip.mp4', undefined, { privateTicket: 'ticket', privateUrl });
    await t.load('video/mp4');
    assert.ok(t.calls.some(c => c?.src === (privateUrl || 'private-media:ticket')));
    assert.ok(!t.calls.some(c => c?.[0] === 'stream'));
  }
});

test('URL resolution failure falls back to compatibility processing', async () => {
  const t = setup(true, '/clip.mp4', async () => { throw new Error('unavailable'); });
  await t.load('video/mp4');
  assert.deepEqual(t.calls.at(-1), ['prepare', 'compatible']);
  assert.ok(!t.calls.includes('load'));
});

test('original image URLs preserve special characters and cache versions', () => {
  const path = '/Photos/图 + #?.png';
  const url = new URL(media.getAssetSrc(path, 17));
  assert.equal(decodeURIComponent(url.pathname.split('/').at(-1)), path);
  assert.equal(url.searchParams.get('v'), '17');
  assert.equal(url.searchParams.get('u'), '2');
});

test('direct timeout retains compatibility fallback while a loaded frame settles the attempt', async () => {
  const stalled = setup(true, '/clip.mp4');
  await stalled.load('video/mp4');
  stalled.timers[0]();
  assert.deepEqual(stalled.calls.at(-1), ['prepare', 'compatible']);

  const loaded = setup(true, '/clip.mp4');
  await loaded.load('video/mp4');
  loaded.listeners.loadeddata();
  loaded.timers[0]();
  assert.equal(loaded.calls.at(-1), 'success');
  assert.ok(!loaded.calls.some(c => c?.[0] === 'prepare'));
});
