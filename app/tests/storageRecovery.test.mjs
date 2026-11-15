import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createStorageRecovery } from '../src/modules/storageRecovery.ts';

const initial = {
  paths: { minecraftRoot: 'P:/blocked/.minecraft', cacheDir: 'P:/blocked/cache' },
  storagePaths: { schemaVersion: 2, instancesDirectory: null, cacheDirectory: null,
    gameDirectories: [{ path: 'P:/old/.minecraft', legacyInstancesDirectory: 'P:/old/records' }],
    activeGameDirectory: 'P:/old/.minecraft' },
};

test('recovery saves both directories together, preserves registrations and restarts only after acknowledgement', async () => {
  let acknowledge;
  let written;
  let restarted = false;
  const recovery = createStorageRecovery({
    read: async () => initial,
    persist: next => { written = next; return new Promise(resolve => { acknowledge = resolve; }); },
    restart: async () => { restarted = true; return true; },
  });
  await recovery.load();
  const pending = recovery.restore('Q:/Games/.minecraft', 'R:/Cache');
  assert.equal(restarted, false);
  assert.equal(written.activeGameDirectory, 'Q:/Games/.minecraft');
  assert.equal(written.cacheDirectory, 'R:/Cache');
  assert.deepEqual(written.gameDirectories, [
    { path: 'P:/old/.minecraft', legacyInstancesDirectory: 'P:/old/records' },
    { path: 'Q:/Games/.minecraft', legacyInstancesDirectory: null },
  ]);
  acknowledge({ paths: { minecraftRoot: 'Q:/Games/.minecraft', cacheDir: 'R:/Cache' }, storagePaths: written });
  assert.equal(await pending, true);
  assert.equal(restarted, true);
  assert.equal(recovery.configuration.value, null);
});

test('unreadable configuration cannot be replaced with recovery defaults', async () => {
  let writes = 0;
  const recovery = createStorageRecovery({
    read: async () => { throw 'invalid storage schema'; },
    persist: async () => { writes++; throw 'must not write'; },
    restart: async () => { throw 'must not restart'; },
  });
  await recovery.load();
  assert.equal(recovery.error.value, 'invalid storage schema');
  assert.equal(await recovery.restore('Q:/Games/.minecraft', 'R:/Cache'), false);
  assert.equal(writes, 0);
  assert.equal(recovery.configuration.value, null);
});

test('recovery submits its read snapshot and preserves it when the backend reports a conflict', async () => {
  let expected;
  let restarts = 0;
  const recovery = createStorageRecovery({
    read: async () => initial,
    persist: async (_next, snapshot) => { expected = snapshot; throw '存储配置已更改，请重新读取'; },
    restart: async () => { restarts++; return true; },
  });
  await recovery.load();
  assert.equal(await recovery.restore('Q:/Games/.minecraft', 'R:/Cache'), false);
  assert.deepEqual(expected, initial.storagePaths);
  assert.equal(recovery.saved.value, false);
  assert.equal(restarts, 0);
  assert.equal(recovery.error.value, '存储配置已更改，请重新读取');
});

test('failed directory validation preserves the old configuration without restarting', async () => {
  let restarted = false;
  const recovery = createStorageRecovery({
    read: async () => initial,
    persist: async () => { throw 'cache is not writable'; },
    restart: async () => { restarted = true; return true; },
  });
  await recovery.load();
  assert.equal(await recovery.restore('Q:/Games/.minecraft', 'R:/Cache'), false);
  assert.equal(recovery.configuration.value.paths.minecraftRoot, 'P:/blocked/.minecraft');
  assert.equal(recovery.saved.value, false);
  assert.equal(restarted, false);
  assert.equal(recovery.error.value, 'cache is not writable');
});

test('an acknowledged save followed by a bootstrap failure remains saved and can be retried', async () => {
  let calls = 0;
  const recovery = createStorageRecovery({
    read: async () => initial,
    persist: async next => ({ paths: { minecraftRoot: next.activeGameDirectory, cacheDir: next.cacheDirectory }, storagePaths: next }),
    restart: async () => ++calls > 1,
  });
  await recovery.load();
  assert.equal(await recovery.restore('Q:/Games/.minecraft', 'R:/Cache'), false);
  assert.equal(recovery.saved.value, true);
  assert.equal(recovery.configuration.value.paths.cacheDir, 'R:/Cache');
  assert.match(recovery.error.value, /目录已保存/);
  assert.equal(await recovery.restore('Q:/Games/.minecraft', 'R:/Cache'), true);
  assert.equal(recovery.configuration.value, null);
});

test('recovery stays blocked during an existing task and does not duplicate a registered root', async () => {
  let allowed = false;
  let written;
  const recovery = createStorageRecovery({
    read: async () => initial,
    persist: async next => { written = next; return { ...initial, storagePaths: next }; },
    restart: async () => true,
    canChange: () => allowed,
  });
  await recovery.load();
  assert.equal(await recovery.restore('P:/old/.minecraft', 'R:/Cache'), false);
  assert.equal(written, undefined);
  allowed = true;
  assert.equal(await recovery.restore('P:\\OLD\\.minecraft\\', 'R:/Cache'), true);
  assert.deepEqual(written.gameDirectories, [{ path: 'P:/old/.minecraft', legacyInstancesDirectory: 'P:/old/records' }]);
  assert.equal(written.activeGameDirectory, 'P:/old/.minecraft');
});
