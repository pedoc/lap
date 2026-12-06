import test from 'node:test';
import assert from 'node:assert/strict';
import { findShortcutMatches, matchesShortcut, SHORTCUTS, VIEW_BACKGROUND_SHORTCUTS, type ShortcutPlatform } from '../src/common/shortcuts.ts';

for (const platform of ['windows', 'linux', 'mac'] as ShortcutPlatform[]) {
  test(`${platform} adopts upstream Space, Z, M and Shift metadata bindings`, () => {
    assert.equal(matchesShortcut('view.quickPreview', { key: ' ', code: 'Space' }, platform), true);
    assert.equal(matchesShortcut('view.zoomFit', { key: 'z', code: 'KeyZ' }, platform), true);
    assert.equal(matchesShortcut('view.zoomFit', { key: ' ', code: 'Space' }, platform), false);
    // Upstream replaced the fork's D shortcut: metadata/comment editing now
    // lives on M and D stays unbound in every preview context.
    assert.equal(matchesShortcut('meta.edit', { key: 'm', code: 'KeyM' }, platform), true);
    assert.deepEqual(findShortcutMatches('content', { key: 'd', code: 'KeyD' }, platform), []);
    assert.equal(matchesShortcut('meta.rating.four', { key: '$', code: 'Digit4', shiftKey: true }, platform), true);
    assert.equal(matchesShortcut('meta.culling.pick', { key: 'P', code: 'KeyP', shiftKey: true }, platform), true);
    assert.equal(matchesShortcut('meta.favorite', { key: 'F', code: 'KeyF', shiftKey: true }, platform), true);
    assert.ok(VIEW_BACKGROUND_SHORTCUTS.every(({ actionId }) => !matchesShortcut(actionId, { key: '$', code: 'Digit4', shiftKey: true }, platform)));
    assert.equal(SHORTCUTS.some(({ id }) => String(id) === 'slideshow.toggle'), false);
  });
}
