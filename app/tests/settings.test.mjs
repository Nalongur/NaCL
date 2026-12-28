import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createSettingsStore } from '../src/modules/settings.ts';

test('a failed initial load prevents default settings from overwriting the file', async () => {
  let wrote = false;
  const store = createSettingsStore({ theme: 'dark' }, async value => { wrote = true; return value; }, () => false);
  assert.equal(await store.save({ theme: 'light' }), false);
  assert.equal(wrote, false);
});

test('failed persistence preserves effective settings and exposes the failure', async () => {
  const store = createSettingsStore({ theme: 'dark', rememberLastInstance: true }, async () => { throw 'disk full'; });
  assert.equal(await store.save({ theme: 'light', rememberLastInstance: true }), false);
  assert.equal(store.settings.value.theme, 'dark');
  assert.equal(store.error.value, 'disk full');
  assert.equal(store.saving.value, false);
});

test('successful writes take effect after acknowledgement and later saves use the new values', async () => {
  let acknowledge;
  const store = createSettingsStore({ theme: 'dark', width: 854 }, changes => new Promise(resolve => {
    assert.deepEqual(changes, { theme: 'light' });
    acknowledge = resolve;
  }));
  const pending = store.save({ theme: 'light', width: 854 });
  assert.equal(store.settings.value.theme, 'dark');
  assert.equal(store.saving.value, true);
  acknowledge({ theme: 'light', width: 1280 });
  assert.equal(await pending, true);
  assert.equal(store.settings.value.theme, 'light');
  assert.equal(store.settings.value.width, 1280);
  assert.equal(store.error.value, '');
});
