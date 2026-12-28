import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createAccounts } from '../src/modules/accounts.ts';

test('offline launch waits for both saved accounts and never requests Microsoft login', async () => {
  const calls = [];
  const pending = Promise.withResolvers();
  const accounts = createAccounts(async command => {
    calls.push(command);
    if (command === 'get_offline_profile') return { username: 'Fixture', uuid: 'offline-id' };
    if (command === 'get_microsoft_account') return pending.promise;
    throw new Error('unexpected command');
  }, () => false);
  const loading = accounts.loadAccounts();
  await Promise.resolve();
  assert.equal(accounts.offlineProfile.value.username, 'Fixture');
  assert.equal(accounts.accountsReady.value, false);
  assert.equal(accounts.launchIdentity.value, null);
  pending.resolve(null);
  await loading;
  assert.equal(accounts.accountsReady.value, true);
  assert.equal(accounts.launchIdentity.value.mode, 'offline');
  assert.deepEqual(calls, ['get_offline_profile', 'get_microsoft_account']);
});

test('a mode switch invalidates an existing launch selection during preflight', async () => {
  const accounts = createAccounts(async command => command === 'get_offline_profile'
    ? { username: 'Fixture', uuid: 'offline-id' }
    : { minecraftName: 'Online', minecraftId: 'online-id', skins: [], capes: [] }, () => false);
  await accounts.loadAccounts();
  const identity = accounts.launchIdentity.value;
  assert.deepEqual(identity, { mode: 'microsoft', playerId: 'online-id' });
  accounts.useOfflineAccount();
  assert.deepEqual(accounts.launchIdentity.value, { mode: 'offline', playerId: 'offline-id' });
  assert.equal(accounts.offlineEditorOpen.value, false);
  accounts.useOfflineAccount();
  assert.equal(accounts.offlineEditorOpen.value, true);
  assert.equal(accounts.offlineUsername.value, 'Fixture');
  accounts.dispose();
  assert.equal(accounts.launchIdentity.value, null);
});

test('creating an offline profile switches the active identity only after saving', async () => {
  const accounts = createAccounts(async command => {
    if (command === 'get_offline_profile') return null;
    if (command === 'get_microsoft_account') return { minecraftName: 'Online', minecraftId: 'online-id', skins: [], capes: [] };
    if (command === 'save_offline_profile') return { username: 'Local', uuid: 'local-id' };
    throw new Error(command);
  }, () => false);
  await accounts.loadAccounts();
  accounts.useOfflineAccount();
  accounts.closeOfflineEditor();
  assert.equal(accounts.launchIdentity.value.mode, 'microsoft');
  accounts.useOfflineAccount();
  accounts.offlineUsername.value = 'Local';
  await accounts.saveOfflineProfile();
  assert.equal(accounts.launchIdentity.value.mode, 'offline');
  assert.equal(accounts.currentAccountName.value, 'Local');
});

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

test('logout waits for confirmation and keeps the account on cancellation', async () => {
  const calls = [];
  let answer;
  const accounts = createAccounts(async command => {
    calls.push(command);
    return { minecraftName: 'Test player', skins: [], capes: [] };
  }, () => new Promise(resolve => { answer = resolve; }));
  await accounts.loadMicrosoftAccount();
  const pending = accounts.logoutMicrosoft();
  assert.deepEqual(calls, ['get_microsoft_account']);
  answer(false);
  await pending;
  assert.deepEqual(calls, ['get_microsoft_account']);
  assert.equal(accounts.microsoftAccount.value.minecraftName, 'Test player');
});
