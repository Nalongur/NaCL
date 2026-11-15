import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createStorageController } from '../src/modules/storage.ts';

const initial = {
  paths: { minecraftRoot: 'P:/Games/.minecraft', instancesDir: 'P:/Games/.minecraft/.nacl/instances', cacheDir: 'P:/NaCL/cache' },
  storagePaths: { schemaVersion: 2, instancesDirectory: null, cacheDirectory: null,
    gameDirectories: [{ path: 'P:/Games/.minecraft', legacyInstancesDirectory: null }, { path: 'Q:/Other/.minecraft', legacyInstancesDirectory: null }],
    activeGameDirectory: 'P:/Games/.minecraft' },
};

test('failed game-directory selection preserves the effective directory and reports the failure', async () => {
  let expected;
  const storage = createStorageController(async (_next, snapshot) => { expected = snapshot; throw 'directory is read only'; });
  storage.hydrate(initial);
  assert.equal(await storage.selectGameDirectory('Q:/Other/.minecraft'), false);
  assert.equal(storage.paths.value.minecraftRoot, 'P:/Games/.minecraft');
  assert.equal(storage.settings.value.activeGameDirectory, 'P:/Games/.minecraft');
  assert.equal(storage.error.value, 'directory is read only');
  assert.deepEqual(expected, initial.storagePaths);
});
