import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import ts from 'typescript';
import { ref } from 'vue';

const source = fs.readFileSync(new URL('../src/components/RefreshFileInfoDialog.vue', import.meta.url), 'utf8');
const body = ts.transpile(source.split('<script setup lang="ts">')[1].split('</script>')[0]
  .replace(/^import .*;\n/gm, ''), { target: ts.ScriptTarget.ES2022 });
function fixture(responses, options = {}) {
  let responseIndex = 0;
  let mounted;
  const refreshed = [];
  const calls = [];
  const props = { fileIds: options.fileIds ?? responses.map((_, i) => i + 1), libraryId: 'test',
    finishRefresh: async results => refreshed.push(...results) };
  const library = { _libraryId: 'test' };
  const deps = {
    ref, defineProps: () => props, defineEmits: () => () => {},
    onMounted: callback => { mounted = callback; }, onBeforeUnmount: () => {}, watch: () => {},
    invoke: async (command, args) => {
      calls.push({ command, args });
      if (command === 'begin_file_refresh_batch') {
        if (options.beginError) throw options.beginError;
        return 42;
      }
      if (command === 'end_file_refresh_batch') return;
      if (command === 'check_selected_file_info') {
        const check = options.checks?.[args.fileId - 1] ?? true;
        if (check instanceof Error) throw check;
        return check;
      }
      const response = responses[responseIndex++];
      if (response instanceof Error) throw response;
      // The fork's library-switch test mutates the library object; upstream's
      // cancellation test inspects the command arguments.
      options.afterRefresh?.(args, library);
      return response;
    },
    config: { settings: { thumbnailSize: 512 } },
    libConfig: library,
    getRawDisplayOptions: () => ({}),
    useUIStore: () => ({ pushInputHandler() {}, removeInputHandler() {}, isInputActive: () => true }),
    window: { addEventListener() {}, removeEventListener() {} }, console: { error() {} },
  };
  const state = new Function(...Object.keys(deps), body +
    '; return { processed, succeeded, skipped, failed, warned, lastError, running, cancelled, ready, pendingIds, rebuildPreviews, checkSelection, update: () => runRefresh(filesToUpdate()) };')(...Object.values(deps));
  return { state, refreshed, calls, library, run: () => mounted() };
}
const result = (id, extra = {}) => ({ file: { id, cloud_only: false, metadata_pending: false },
  size_delta: 10, skipped: false, warning: null, error: null, ...extra });

test('queued cloud refresh validates private state before importing sidecars or updating scan time', () => {
  // The merged backend refreshes through AFile::refresh_metadata, which owns
  // the private-state check, the cloud-only skip and the XMP import.
  const backend = fs.readFileSync(new URL('../../src-tauri/src/t_sqlite.rs', import.meta.url), 'utf8');
  const refresh = backend.split('pub(crate) fn refresh_metadata(')[1].split('pub(crate) fn refresh_file_and_thumbnail')[0];
  const authorization = refresh.indexOf('validate_original(file_id, path, false)?');
  assert.ok(authorization >= 0);
  for (const action of ['let skipped = t_utils::is_cloud_only(&info);', 'import_with_system(', 'update_column(file_id, "last_scan_time"']) {
    assert.ok(refresh.indexOf(action) > authorization, `${action} must follow the original/private-state check`);
  }
});

test('ordinary metadata refresh never invokes cloud download or release commands', async () => {
  const f = fixture([result(1)]); await f.run(); await f.state.update();
  assert.ok(f.calls.every(call => !['index_cloud_file', 'free_cloud_file'].includes(call.command)));
  assert.deepEqual(f.calls.find(call => call.command === 'refresh_selected_file_info').args, { libraryId: 'test', fileId: 1, batchId: 42, rebuildPreviews: false });
  assert.equal(f.state.succeeded.value, 1);
});

test('skipped cloud originals are not reported as successful updates', async () => {
  const f = fixture([result(1, { skipped: true }), result(2)]); await f.run(); await f.state.update();
  assert.equal(f.state.skipped.value, 1);
  assert.equal(f.state.succeeded.value, 1);
  assert.equal(f.state.failed.value, 0);
  assert.equal(f.state.processed.value, 2);
});

test('a mixed batch preserves partial updates and continues after failures', async () => {
  const partial = result(2, { error: 'Cache update failed' }), complete = result(3);
  const f = fixture([new Error('Metadata failed'), partial, complete]); await f.run();
  await f.state.update();
  assert.deepEqual(f.refreshed, [partial, complete]);
  assert.equal(f.state.failed.value, 2);
  assert.equal(f.state.succeeded.value, 1);
  assert.equal(f.state.running.value, false);
});

test('switching library stops the remaining work and never patches the new gallery', async () => {
  const f = fixture([result(1), result(2)], { afterRefresh: (_args, library) => { library._libraryId = 'other'; } });
  await f.run();
  await f.state.update();
  assert.equal(f.calls.filter(call => call.command === 'refresh_selected_file_info').length, 1);
  assert.equal(f.refreshed.length, 0);
  assert.deepEqual(f.calls.at(-1), { command: 'end_file_refresh_batch', args: { batchId: 42 } });
});

test('normal refresh forwards the shared index and releases it after completion', async () => {
  const f = fixture([result(1), new Error('Refresh failed')], {});
  await f.run();
  await f.state.update();
  assert.ok(f.calls.filter(call => call.command === 'refresh_selected_file_info').every(call => call.args.batchId === 42));
  assert.deepEqual(f.calls.at(-1), { command: 'end_file_refresh_batch', args: { batchId: 42 } });
  assert.equal(f.state.failed.value,1);
});

test('cancellation releases the batch without refreshing any files', async () => {
  const f = fixture([result(1)]);
  f.state.cancelled.value = true;
  await f.run();
  assert.deepEqual(f.calls.map(call => call.command), ['begin_file_refresh_batch','end_file_refresh_batch']);
  assert.equal(f.state.running.value,false);
});

test('failure to begin a batch is surfaced and does not invoke refresh commands', async () => {
  const f = fixture([result(1)], { beginError: new Error('Library changed') });
  await f.run();
  assert.deepEqual(f.calls.map(call => call.command), ['begin_file_refresh_batch']);
  assert.match(f.state.lastError.value,/Library changed/);
  assert.equal(f.state.running.value,false);
});

test('normal refresh checks without writing until Update is confirmed', async () => {
  const f = fixture([result(1), result(2)], { checks: [false, true] });
  await f.run();
  assert.equal(f.state.ready.value, true);
  assert.deepEqual(f.state.pendingIds.value, [2]);
  assert.deepEqual(f.refreshed, []);
  assert.ok(!f.calls.some(call => call.command === 'refresh_selected_file_info'));
  await f.state.update();
  assert.deepEqual(f.calls.filter(call => call.command === 'refresh_selected_file_info').map(call => call.args.fileId), [2]);
});

test('no changes leaves an empty confirmation with no refresh commands', async () => {
  const f = fixture([result(1)], { checks: [false] });
  await f.run();
  assert.deepEqual(f.state.pendingIds.value, []);
  assert.equal(f.state.running.value, false);
  assert.equal(f.state.lastError.value, '');
  assert.deepEqual(f.refreshed, []);
});

test('check failures are reported instead of claiming all files are current', async () => {
  const f = fixture([result(1)], { checks: [new Error('File not found')] });
  await f.run();
  assert.deepEqual(f.state.pendingIds.value, []);
  assert.match(f.state.lastError.value, /File not found/);
  assert.deepEqual(f.calls.at(-1), { command: 'end_file_refresh_batch', args: { batchId: 42 } });
});

test('skipped originals retain their metadata result without counting as updated', async () => {
  const unchanged = result(1, { skipped: true, file: { id: 1, cloud_only: true, metadata_pending: true } });
  const f = fixture([unchanged], {});
  await f.run();
  await f.state.update();
  assert.equal(f.state.skipped.value, 1);
  assert.equal(f.state.succeeded.value, 0);
  assert.equal(f.state.failed.value, 0);
  assert.deepEqual(f.refreshed, [unchanged]);
});

test('XMP failure keeps extracted metadata and pending state without reporting success', async () => {
  const partial = result(1, { error: 'XMP import failed: Malformed XML',
    file: { id: 1, icc_profile: 'Display P3', metadata_pending: true } });
  const f = fixture([partial], {});
  await f.run();
  await f.state.update();
  assert.equal(f.state.succeeded.value, 0);
  assert.equal(f.state.failed.value, 1);
  assert.deepEqual(f.refreshed, [partial]);
  assert.equal(f.state.lastError.value, partial.error);
});

test('preview repair refreshes the full selection even when timestamps are unchanged', async () => {
  const f = fixture([result(1), result(2)], { checks: [false, false] });
  await f.run();
  assert.deepEqual(f.state.pendingIds.value, []);
  f.state.rebuildPreviews.value = true;
  await f.state.update();
  const updates = f.calls.filter(call => call.command === 'refresh_selected_file_info');
  assert.deepEqual(updates.map(call => call.args.fileId), [1, 2]);
  assert.ok(updates.every(call => call.args.rebuildPreviews === true));
});

test('cloud-only XMP errors are reported while retaining skipped metadata and pending state', async () => {
  const partial = result(1, { skipped: true, error: 'XMP import failed: Malformed XML',
    file: { id: 1, cloud_only: true, metadata_pending: true, last_scan_time: 12345 } });
  const f = fixture([partial], {});
  await f.run();
  await f.state.update();
  assert.equal(f.state.failed.value, 1);
  assert.equal(f.state.succeeded.value, 0);
  assert.deepEqual(f.refreshed, [partial]);
  assert.equal(f.state.lastError.value, partial.error);
});

test('a successful refresh applies its metadata result and reports one update', async () => {
  const updated = result(1, { file: { id: 1, cloud_only: false, metadata_pending: false } });
  const f = fixture([updated]);
  await f.run();
  await f.state.update();
  assert.equal(f.state.succeeded.value, 1);
  assert.equal(f.refreshed[0], updated);
});

test('thumbnail failure still refreshes the downloaded file, metadata and size delta', async () => {
  const updated = result(1, { error: 'Thumbnail could not be cached' });
  const f = fixture([updated]);
  await f.run();
  await f.state.update();
  assert.deepEqual(f.refreshed, [updated]);
  assert.equal(f.state.failed.value, 1);
  assert.equal(f.state.succeeded.value, 0);
});

test('cancellation between files retains completed results and releases the batch', async () => {
  const f = fixture([result(1), result(2)], {
    freeSpace: false, afterRefresh: () => { f.state.cancelled.value = true; },
  });
  await f.run();
  await f.state.update();
  assert.deepEqual(f.refreshed.map(result => result.file.id), [1]);
  assert.equal(f.state.processed.value, 1);
  assert.equal(f.state.running.value, false);
  assert.deepEqual(f.calls.at(-1), { command: 'end_file_refresh_batch', args: { batchId: 42 } });
});

test('XMP warnings keep downloaded files local and are separate from failures', async () => {
  const partial = result(1, { warning: 'XMP import failed: Malformed XML',
    file: { id: 1, metadata_pending: true, cloud_only: false } });
  const f = fixture([partial, result(2), new Error('Read failed')]);
  await f.run();
  await f.state.update();
  assert.equal(f.state.processed.value, 3);
  assert.equal(f.state.warned.value, 1);
  assert.equal(f.state.failed.value, 1);
  assert.equal(f.state.succeeded.value, 1);
  assert.equal(f.refreshed[0], partial);
});

test('metadata import and preview failures are both counted while retaining updated metadata', async () => {
  const partial = result(1, { warning: 'XMP import failed: Malformed XML', error: 'Preview rebuild failed: Permission denied' });
  const f = fixture([partial]);
  await f.run();
  await f.state.update();
  assert.equal(f.state.processed.value, 1);
  assert.equal(f.state.failed.value, 1);
  assert.equal(f.state.warned.value, 1);
  assert.equal(f.state.succeeded.value, 0);
  assert.deepEqual(f.refreshed, [partial]);
});

const content = fs.readFileSync(new URL('../src/components/Content.vue', import.meta.url), 'utf8');
function contentRefresh(startAnchor, endAnchor, dependencies, name) {
  const start = content.indexOf(startAnchor);
  const end = content.indexOf(endAnchor, start);
  assert.ok(start >= 0 && end > start);
  return new Function(...Object.keys(dependencies), ts.transpile(content.slice(start, end), { target: ts.ScriptTarget.ES2022 }) +
    `; return ${name};`)(...Object.values(dependencies));
}

test('single-file panel refresh preserves metadata and distinguishes warnings from errors', async () => {
  for (const extra of [{ warning: 'XMP import failed' }, { warning: 'XMP import failed', error: 'Preview rebuild failed' }]) {
    const updated = result(1, extra);
    const file = { id: 1 };
    const messages = [];
    const deps = {
      libConfig: { _libraryId: 'test' }, refreshFileInfo: async () => updated,
      fileInfoRevision: ref(0), tauriEmit: async () => {}, getFileListThumb: async () => {},
      refreshFileGeometryLayout: () => {},
      currentContentRequestId: 0,
      metadataRefreshRequiresQuery: () => false,
      getGroupingQueryParams: () => ({}),
      clearCachedThumbnailDataUrl: () => {},
      config: { settings: { thumbnailSize: 512 } },
      refreshContentAfterFileInfoChange: async () => {},
      toast: { warning: text => messages.push(['warning', text]), error: text => messages.push(['error', text]) },
    };
    const refresh = contentRefresh('const refreshFileInfoFromPanel = async', '// update the file info from the file;', deps, 'refreshFileInfoFromPanel');
    await refresh(file);
    // The merged panel refresh also flags the thumbnail as stale so the RAW
    // thumbnail policy reloads it.
    assert.deepEqual(file, { ...updated.file, rawThumbnailStale: true });
    assert.deepEqual(messages, [[extra.error ? 'error' : 'warning', [extra.warning, extra.error].filter(Boolean).join('; ')]]);
    assert.equal(deps.fileInfoRevision.value, 1);
  }
});

test('single-file menu refresh reports warnings and failures for both local and skipped originals', async () => {
  for (const skipped of [false, true]) {
    for (const extra of [{ warning: 'XMP import failed' }, { warning: 'XMP import failed', error: 'Preview rebuild failed' }]) {
      const updated = result(1, { skipped, ...extra });
      const file = { id: 1, file_path: '/photo.jpg' };
      const messages = [];
      const thumbnailLoads = [];
      const deps = {
        requireOriginalFiles: async () => true, refreshFileInfo: async () => updated,
        libConfig: { _libraryId: 'test' }, fileInfoRevision: ref(0), tauriEmit: async () => {},
        refreshFileGeometryLayout: () => {},
        currentContentRequestId: 0,
        metadataRefreshRequiresQuery: () => false,
        getGroupingQueryParams: () => ({}),
        refreshContentAfterFileInfoChange: async () => {},
        updateFileInfo: async () => updated.file,
        fileList: { value: [{ id: 1 }] },
        scanHasPendingEdits: () => false,
        updateThumbForFile: async () => { thumbnailLoads.push(['updateThumbForFile']); },
        getFileListThumb: async () => {},
        updateSelectedImage: async () => {}, selectedItemIndex: ref(0),
        nextTick: async () => {}, uiStore: { clearActiveAdjustments() {} },
        localeMsg: ref({ tooltip: { update_image: { success: 'Updated', failed: 'Failed' } } }),
        toast: { warning: text => messages.push(['warning', text]), error: text => messages.push(['error', text]), success: text => messages.push(['success', text]) },
      };
      const refresh = contentRefresh('const updateFile = async', '// force-update the thumbnail for the file', deps, 'updateFile');
      await refresh(file, true);
      assert.equal(file.id, updated.file.id);
      // The merged menu refresh regenerates the thumbnail through updateThumbForFile.
      assert.equal(thumbnailLoads.length, skipped ? 0 : 1);
      assert.deepEqual(messages, [[extra.error ? 'error' : 'warning', [extra.warning, extra.error].filter(Boolean).join('; ')]]);
    }
  }
});

test('all supported locales include the metadata import failure count with its placeholder', () => {
  for (const name of ['en','cs','de','es','fr','hu','it','ja','ko','nl','pl','pt','ru','uk','vi','zh-CN','zh-TW']) {
    const locale = JSON.parse(fs.readFileSync(new URL(`../src/locales/${name}.json`, import.meta.url), 'utf8'));
    assert.match(locale.msgbox.file_refresh.metadata_failed, /\{count\}/, name);
  }
});

test('the retired upstream rebuild-pending key stays absent from every locale', () => {
  // The fork keeps the manual preview-rebuild checkbox, so rebuild_previews is
  // still used; only upstream's retired rebuild_pending key must be gone.
  for (const name of ['en','cs','de','es','fr','hu','it','ja','ko','nl','pl','pt','ru','uk','vi','zh-CN','zh-TW']) {
    const locale = JSON.parse(fs.readFileSync(new URL(`../src/locales/${name}.json`, import.meta.url), 'utf8'));
    assert.equal(locale.msgbox.file_refresh.rebuild_pending, undefined, name);
  }
});
