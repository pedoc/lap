import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile, readdir } from 'node:fs/promises';
import vm from 'node:vm';
import { computed, effectScope, nextTick, onScopeDispose, reactive, ref, watch } from 'vue';
import ts from 'typescript';

const source = await readFile(new URL('../src/composables/useAppearance.ts', import.meta.url), 'utf8');
const themesSource = await readFile(new URL('../src/common/themes.ts', import.meta.url), 'utf8');

function systemTheme(dark = false) {
  const listeners = new Set();
  return {
    matches: dark,
    addEventListener(type, listener) {
      assert.equal(type, 'change');
      listeners.add(listener);
    },
    removeEventListener(type, listener) {
      assert.equal(type, 'change');
      listeners.delete(listener);
    },
    change(dark) {
      this.matches = dark;
      for (const listener of listeners) listener({ matches: dark });
    },
    get listenerCount() { return listeners.size; },
  };
}

async function fixture(t, { appearance = 2, lightThemeId = 'cupcake', darkThemeId = 'dracula', media = systemTheme() } = {}) {
  let theme;
  let styleElement;
  const config = reactive({ settings: { appearance, lightThemeId, darkThemeId, customThemes: [] } });
  const document = {
    getElementById: () => styleElement,
    createElement: () => ({ id: '', textContent: '' }),
    head: { appendChild(element) { styleElement = element; } },
    documentElement: { style: {}, setAttribute(key, value) {
      assert.equal(key, 'data-theme');
      theme = value;
    } },
  };
  const window = { matchMedia(query) {
    assert.equal(query, '(prefers-color-scheme: dark)');
    return media;
  } };
  // Load the theme helpers and the composable as CommonJS so the standard Node test command needs no
  // experimental vm module flag; the `@/common/themes` import is injected through the require shim.
  const themes = {};
  new Function('require', 'exports', 'document', 'window',
    ts.transpile(themesSource, { module: ts.ModuleKind.CommonJS }))(
    specifier => { throw new Error(`Unexpected theme dependency: ${specifier}`); }, themes, document, window);
  const exports = {};
  const require = specifier => {
    if (specifier === '@/common/themes') return themes;
    const module = specifier === 'vue'
      ? { computed, onScopeDispose, ref, watch }
      : specifier === '@/stores/configStore' ? { useConfigStore: () => config } : null;
    if (!module) throw new Error(`Unexpected appearance dependency: ${specifier}`);
    return module;
  };
  new Function('require', 'exports', 'window',
    ts.transpile(source, { module: ts.ModuleKind.CommonJS }))(require, exports, window);
  const scope = effectScope();
  t.after(() => scope.stop());
  scope.run(exports.useAppTheme);
  return { config, media, scope, themes, useAppearance: exports.useAppearance, get theme() { return theme; } };
}

test('startup immediately uses the saved light or dark theme for the current system appearance', async t => {
  for (const dark of [false, true]) {
    const f = await fixture(t, { media: systemTheme(dark) });
    assert.equal(f.theme, dark ? 'dracula' : 'cupcake');
    assert.equal(f.config.settings.appearance, 2);
  }
});

test('the boot background follows the saved mode before Vue starts', async () => {
  const html = await readFile(new URL('../index.html', import.meta.url), 'utf8');
  const script = html.match(/<script>([\s\S]*?)<\/script>/)[1];
  for (const appearance of [0, 1, 2]) {
    for (const dark of [false, true]) {
      const style = {};
      vm.runInNewContext(script, {
        localStorage: { getItem: () => JSON.stringify({ settings: { appearance } }) },
        window: { matchMedia: () => ({ matches: dark }) },
        document: { documentElement: { style } },
      });
      const expectDark = appearance === 2 ? dark : appearance === 1;
      assert.equal(style.backgroundColor, expectDark ? '#1d232a' : '#ffffff');
    }
  }
});

test('system changes update all windows and closing one removes only its listeners', async t => {
  const media = systemTheme();
  const main = await fixture(t, { media });
  const viewer = await fixture(t, { media, lightThemeId: 'emerald', darkThemeId: 'night' });
  assert.equal(media.listenerCount, 2);
  media.change(true);
  await nextTick();
  assert.equal(main.theme, 'dracula');
  assert.equal(viewer.theme, 'night');
  assert.equal(main.config.settings.appearance, 2);
  main.scope.stop();
  assert.equal(media.listenerCount, 1);
  media.change(false);
  await nextTick();
  assert.equal(main.theme, 'dracula');
  assert.equal(viewer.theme, 'emerald');
  viewer.scope.stop();
  assert.equal(media.listenerCount, 0);
});

test('manual appearance stays fixed and selecting system immediately uses its latest state', async t => {
  const f = await fixture(t, { appearance: 0 });
  f.media.change(true);
  await nextTick();
  assert.equal(f.theme, 'cupcake');
  f.config.settings.appearance = 2;
  await nextTick();
  assert.equal(f.theme, 'dracula');
  f.config.settings.appearance = 1;
  f.media.change(false);
  await nextTick();
  assert.equal(f.theme, 'dracula');
  f.config.settings.appearance = 2;
  await nextTick();
  assert.equal(f.theme, 'cupcake');
});

test('settings edits the currently displayed theme and preserves the other appearance', async t => {
  const f = await fixture(t);
  const settings = await readFile(new URL('../src/views/Settings.vue', import.meta.url), 'utf8');
  const code = ts.transpile(settings.slice(settings.indexOf('const appearance = useAppearance();'), settings.indexOf('const scaleOptions =')),
    { target: ts.ScriptTarget.ES2022 });
  const { currentTheme, themeOptions } = f.scope.run(() => new Function('useAppearance', 'computed', 'ref', 'config',
    'BUILTIN_THEMES', 'sanitizeCustomTheme', 'themeLabel', 't', code + '; return { currentTheme, themeOptions };')(
    f.useAppearance, computed, ref, f.config, f.themes.BUILTIN_THEMES, f.themes.sanitizeCustomTheme, f.themes.themeLabel,
    key => ({ 'settings.general.theme_names.light': 'Light', 'settings.general.theme_names.dark': 'Dark' })[key] || key));
  assert.equal(themeOptions.value[0].label, 'Light');
  currentTheme.value = 'bumblebee';
  await nextTick();
  assert.equal(f.theme, 'bumblebee');
  assert.equal(f.config.settings.darkThemeId, 'dracula');
  f.media.change(true);
  await nextTick();
  assert.equal(currentTheme.value, 'dracula');
  assert.equal(themeOptions.value[0].label, 'Dark');
  currentTheme.value = 'synthwave';
  await nextTick();
  assert.equal(f.theme, 'synthwave');
  assert.equal(f.config.settings.lightThemeId, 'bumblebee');
  // A settings sync for the inactive appearance must not change the active palette.
  f.config.settings.lightThemeId = 'emerald';
  await nextTick();
  assert.equal(f.theme, 'synthwave');
  f.media.change(false);
  await nextTick();
  assert.equal(f.theme, 'emerald');
});

test('every app language exposes system appearance as the third option', async () => {
  const directory = new URL('../src/locales/', import.meta.url);
  for (const file of await readdir(directory)) {
    if (!file.endsWith('.json')) continue;
    const { settings: { general } } = JSON.parse(await readFile(new URL(file, directory), 'utf8'));
    assert.equal(general.appearance_options.length, 3, file);
    assert.equal(general.appearance_options[2], general.date_time_format_options[0], file);
  }
});
