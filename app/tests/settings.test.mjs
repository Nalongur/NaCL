import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createSettingsStore } from '../src/modules/settings.ts';

test('failed persistence preserves effective settings and exposes the failure', async () => {
  const store = createSettingsStore({ theme: 'dark', rememberLastInstance: true }, async () => { throw 'disk full'; });
  assert.equal(await store.save({ theme: 'light', rememberLastInstance: true }), false);
  assert.equal(store.settings.value.theme, 'dark');
  assert.equal(store.error.value, 'disk full');
  assert.equal(store.saving.value, false);
});

test('successful writes take effect after acknowledgement and later saves use the new values', async () => {
  let acknowledge;
  const store = createSettingsStore({ theme: 'dark' }, () => new Promise(resolve => { acknowledge = resolve; }));
  const pending = store.save({ theme: 'light' });
  assert.equal(store.settings.value.theme, 'dark');
  assert.equal(store.saving.value, true);
  acknowledge({ theme: 'light' });
  assert.equal(await pending, true);
  assert.equal(store.settings.value.theme, 'light');
  assert.equal(store.error.value, '');
});
