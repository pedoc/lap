import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createMetadataSyncTracker, getMatchingPaneFileInfo } from '../src/common/metadataSync.ts';
import ts from 'typescript';

const content = await readFile(new URL('../src/components/Content.vue', import.meta.url), 'utf8');
const viewer = await readFile(new URL('../src/views/ImageViewer.vue', import.meta.url), 'utf8');
function productionFunction(source, name, bindings) {
  bindings = { libConfig: { _libraryId: 'A' }, titleTransition: 0, ...bindings };
  const start = source.indexOf(`const ${name} = async `);
  assert.ok(start >= 0);
  const end = source.indexOf('\n};', start) + 3;
  const code = ts.transpile(source.slice(start, end), { target: ts.ScriptTarget.ES2022 });
  return new Function(...Object.keys(bindings), `${code}\nreturn ${name};`)(...Object.values(bindings));
}

function metadataSetter(source, startMarker, endMarker, bindings) {
  const start = source.indexOf(startMarker);
  assert.ok(start >= 0, startMarker);
  const end = source.indexOf(endMarker, start);
  assert.ok(end >= 0, endMarker);
  const code = ts.transpile(source.slice(start, end), { target: ts.ScriptTarget.ES2022 });
  const name = startMarker.slice(startMarker.indexOf('function ') + 'function '.length, startMarker.indexOf('('));
  return new Function(...Object.keys(bindings), `${code}; return ${name};`)(...Object.values(bindings));
}

function setters(scope, { file, persist, synchronized = [], advances = [] }) {
  const metadataWriters = {
    is_favorite: { tracker: createMetadataSyncTracker('is_favorite'), persist },
    rating: { tracker: createMetadataSyncTracker('rating'), persist },
  };
  if (scope === 'content') {
    const set = metadataSetter(content, 'async function setSelectedMetadata(', '\nconst toggleFavorite', {
      metadataWriters,
      currentContentRequestId: 10,
      libConfig: { _libraryId: 'A' },
      isRealFileItem: item => !!item,
      fileList: { value: [file] },
      selectedItemIndex: { value: 0 },
      syncFileMetaToImageViewer: (...args) => synchronized.push(args),
      tauriEmit: () => {},
      advanceAfterMetadataShortcut: (...args) => advances.push(args),
      toast: { error() {} },
      t: key => key,
    });
    return (field, value, advance = false) => set(field, value, advance);
  }
  const set = metadataSetter(viewer, 'async function setCurrentMetadata(', '\nconst clickRotate', {
    metadataWriters,
    libConfig: { _libraryId: 'A' },
    titleTransition: 0,
    getFileIdByPane: () => file.id,
    getFileInfoByPane: () => file,
    getMatchingPaneFileInfo,
    applyFileMetaToPanes: (_id, change) => Object.assign(file, change),
    syncFileMetaToContent: (...args) => synchronized.push(args),
    emit: () => {},
    advanceAfterMetadataShortcut: (...args) => advances.push(args),
    toast: { error() {} },
    t: key => key,
  });
  return (field, value, advance = false, pane = 'left') => set(field, value, pane, advance);
}

for (const scope of ['content', 'viewer']) {
  for (const field of ['is_favorite', 'rating']) {
    test(`${scope} ${field} rolls back failed persistence without publishing unsaved metadata`, async () => {
      for (const saved of [false, true]) {
        const file = { id: 1, is_favorite: false, rating: 2 };
        const synchronized = [], writes = [];
        const persist = async (id, value) => { writes.push([id, value]); return saved ? 1 : null; };
        const set = setters(scope, { file, persist, synchronized });
        const desired = field === 'rating' ? 5 : 1;
        await set(field, desired);
        const expected = field === 'rating' ? desired : true;
        assert.equal(file[field], saved ? expected : field === 'rating' ? 2 : false);
        assert.deepEqual(writes, [[1, desired]]);
        assert.deepEqual(synchronized, saved ? [[1, { [field]: expected }]] : []);
      }
    });
  }
}

test('setting the current star rating again still clears it in both viewers', async () => {
  for (const scope of ['content', 'viewer']) {
    const file = { id: 1, rating: 4 };
    const writes = [];
    const set = setters(scope, { file, persist: async (id, value) => { writes.push([id, value]); return 1; } });
    await set('rating', 4);
    assert.equal(file.rating, 0);
    assert.deepEqual(writes, [[1, 0]]);
  }
});

test('Shift rating retains repeat-to-clear and only advances after a successful save', async () => {
  for (const scope of ['content', 'viewer']) {
    for (const saved of [false, true]) {
      const file = { id: 7, rating: 4 };
      const advances = [], writes = [];
      const persist = async (id, rating) => { writes.push([id, rating]); return saved ? 1 : null; };
      const set = setters(scope, { file, persist, advances });
      if (scope === 'content') await set('rating', 4, true);
      else await set('rating', 4, true, 'right');
      assert.deepEqual(writes, [[7, 0]]);
      assert.equal(file.rating, saved ? 0 : 4);
      assert.deepEqual(advances, saved ? [scope === 'content' ? [7, 10] : [7, 'right', 'A', 0]] : []);
    }
  }
});

function advanceFunction(source, bindings) {
  const script = source.split('<script setup lang="ts">')[1].split('</script>')[0];
  const ast = ts.createSourceFile('viewer.ts', script, ts.ScriptTarget.ES2022, true);
  const declaration = ast.statements.find(node => ts.isFunctionDeclaration(node) && node.name?.text === 'advanceAfterMetadataShortcut');
  assert.ok(declaration);
  const code = ts.transpile(declaration.getText(ast), { target: ts.ScriptTarget.ES2022 });
  return new Function(...Object.keys(bindings), `${code};return advanceAfterMetadataShortcut;`)(...Object.values(bindings));
}

test('metadata shortcuts never advance a replaced content query or a different active pane', () => {
  const contentMoves = [], viewerMoves = [];
  const selection = { value: 0 };
  const selectMode = { value: false };
  const advanceContent = advanceFunction(content, {
    currentContentRequestId: 10, selectMode, selectedItemIndex: selection,
    fileList: { value: [{ id: 7 }, { id: 8 }] }, performNavigate: direction => contentMoves.push(direction),
  });
  advanceContent(7, 9);
  selection.value = 1; advanceContent(7, 10);
  selection.value = 0; selectMode.value = true; advanceContent(7, 10);
  assert.deepEqual(contentMoves, []);
  selectMode.value = false; advanceContent(7, 10);
  assert.deepEqual(contentMoves, ['next']);

  let activePane = 'left', fileId = 7, index = 1;
  const advanceViewer = advanceFunction(viewer, {
    libConfig: { _libraryId: 'A' }, titleTransition: 0,
    getFileIdByPane: () => fileId, getActiveFilePane: () => activePane,
    getFileIndexByPane: () => index, fileCount: { value: 3 }, clickNext: pane => viewerMoves.push(pane),
  });
  advanceViewer(7, 'right', 'A', 0);
  activePane = 'right'; fileId = 8; advanceViewer(7, 'right', 'A', 0);
  fileId = 7; index = 2; advanceViewer(7, 'right', 'A', 0);
  assert.deepEqual(viewerMoves, []);
  index = 1; advanceViewer(7, 'right', 'A', 0);
  assert.deepEqual(viewerMoves, ['right']);
});

test('standalone info refresh updates matching panes and discards responses after changing pane or library', async () => {
  for (const change of ['none', 'pane', 'library']) {
    const file = { id: 7, comments: 'before' };
    const library = { _libraryId: 'A' }, active = { value: file };
    const changes = [], events = [];
    const updated = { id: 7, comments: 'from sidecar', icc_profile: 'Display P3' };
    const refresh = productionFunction(viewer, 'refreshFileInfoFromPanel', {
      libConfig: library, activeFileInfo: active,
      refreshFileInfo: async (libraryId, fileId) => {
        assert.deepEqual([libraryId, fileId], ['A', 7]);
        if (change === 'pane') active.value = { id: 8 };
        if (change === 'library') library._libraryId = 'B';
        return { file: updated };
      },
      applyFileMetaToPanes: (...args) => changes.push(args),
      syncFileMetaToContent: (...args) => events.push(args),
      emit: (...args) => events.push(args), toast: { warning() {} },
    });
    await refresh(file);
    assert.deepEqual(changes, change === 'none' ? [[7, updated]] : []);
    assert.deepEqual(events, change === 'none' ? [
      ['message-from-image-viewer', { message: 'file-info-refreshed', libraryId: 'A', result: { file: updated } }],
      ['tags-changed', { source: 'metadata-refresh', libraryId: 'A' }],
    ] : []);
  }
});
