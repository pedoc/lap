import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';

// The location breadcrumb navigates the hierarchical country > region > place
// ancestor chain. Extract the sidebar branch from Content.vue and run it
// against the three shapes the selection can take.
const source = fs.readFileSync(new URL('../src/components/Content.vue', import.meta.url), 'utf8');
const start = source.indexOf('// Address breadcrumbs select the exact ancestor');
const end = source.indexOf('// Camera: clicking parent segment', start);
assert.ok(start >= 0 && end > start, 'location breadcrumb branch not found in Content.vue');
const code = source.slice(start, end);

const SIDEBAR = { LOCATION: 4 };

function navigate(segmentIndex, path) {
  const libConfig = { location: { nodeId: 2025, label: 'US > California > San Francisco', path } };
  new Function('SIDEBAR', 'libConfig', 'sidebarIndex', 'segmentIndex', code)(
    SIDEBAR, libConfig, SIDEBAR.LOCATION, segmentIndex,
  );
  return libConfig.location;
}

const country = { nodeId: 1, name: 'US' };
const region = { nodeId: 2, name: 'California' };
const place = { nodeId: 3, name: 'San Francisco' };
const chain = [country, region, place];

test('the country segment selects only the country ancestor', () => {
  assert.deepEqual(navigate(0, chain), {
    nodeId: 1, label: 'US', path: [country],
  });
});

test('the region segment selects the country and region ancestors', () => {
  assert.deepEqual(navigate(1, chain), {
    nodeId: 2, label: 'US > California', path: [country, region],
  });
});

test('a path entry without a node id leaves the selection alone', () => {
  const path = [{ nodeId: null, name: 'US' }, region, place];
  assert.deepEqual(navigate(0, path), {
    nodeId: 2025, label: 'US > California > San Francisco', path,
  });
});

test('an out-of-range segment leaves the selection alone', () => {
  assert.deepEqual(navigate(3, chain), {
    nodeId: 2025, label: 'US > California > San Francisco', path: chain,
  });
});

import { buildCountryChildren } from '../src/common/locationTree.js';

test('regions and direct places sort together by name and count', () => {
  const regions = [
    { admin1: '', names: ['Z', 'B', ''], counts: [2, 9, 3] },
    { admin1: 'A', names: ['City'], counts: [5] },
  ];
  assert.deepEqual(buildCountryChildren(regions, 0, 'en').map(n => n.name), ['A', 'B', 'Z']);
  assert.deepEqual(buildCountryChildren(regions, 1, 'en').map(n => n.name), ['Z', 'B', 'A']);
  assert.deepEqual(buildCountryChildren(regions, 2, 'en').map(n => n.name), ['Z', 'A', 'B']);
  assert.deepEqual(buildCountryChildren(regions, 3, 'en').map(n => n.name), ['B', 'A', 'Z']);
});

test('country-only records have no expandable children', () => {
  assert.deepEqual(buildCountryChildren([{ admin1: '', names: [''], counts: [4] }], 0, 'en'), []);
});
