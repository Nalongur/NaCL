import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createAccounts } from '../src/modules/accounts.ts';

test('a login that completes after disposal cannot change the selected identity', async () => {
  let complete;
  const accounts = createAccounts(() => new Promise(resolve => { complete = resolve; }), () => true);
  const pending = accounts.connectMicrosoft();
  accounts.dispose();
  complete({ minecraftName: 'Test player', skins: [], capes: [] });
  await pending;
  assert.equal(accounts.microsoftAccount.value, null);
});

test('an offline profile write failure preserves the last saved identity', async () => {
  const accounts = createAccounts(async command => {
    if (command === 'get_offline_profile') return { username: 'Previous' };
    throw 'cannot write';
  }, () => true);
  await accounts.loadOfflineProfile();
  accounts.openOfflineEditor();
  accounts.offlineUsername.value = 'New name';
  await accounts.saveOfflineProfile();
  assert.equal(accounts.offlineProfile.value.username, 'Previous');
  assert.equal(accounts.offlineEditorOpen.value, true);
  assert.equal(accounts.offlineProfileError.value, 'cannot write');
});
