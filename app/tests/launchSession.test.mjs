import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createLaunchSession } from '../src/modules/launchSession.ts';

const instance = id => ({ id, name: 'Game ' + id, installation: { state: 'ready' } });
const processA = { instanceId: 'a', processId: 17, startedEpochMs: 42, logFile: 'game-a.log' };
const exit = { ...processA, exitCode: 1 };
const location = { minecraftRoot: 'game-a', instancesDir: 'records-a' };

function setup(overrides = {}) {
  const calls = [];
  const data = { selected: instance('a'), account: { mode: 'offline', playerId: 'player-a' }, location, logs: 0 };
  const methods = {
    launch_preflight: () => [],
    launch_game: () => processA,
    game_exit_result: () => null,
    ...overrides,
  };
  const session = createLaunchSession({
    selection: () => data.selected,
    location: () => data.location,
    identity: () => data.account,
    showWarnings: () => true,
    confirm: overrides.confirm ?? (async () => true),
    refreshLogs: async () => { data.logs++; },
    invoke: async (command, args) => {
      calls.push([command, args]);
      return methods[command](args);
    },
  });
  return { calls, data, session };
}

test('a location change during confirmation cancels a launch even when the instance ID is unchanged', async () => {
  const { data, calls, session } = setup({
    launch_preflight: () => ['warning'],
    confirm: async () => {
      data.location = { minecraftRoot: 'game-b', instancesDir: 'records-b' };
      return true;
    },
  });
  await session.start();
  assert.equal(session.launchState.value, 'idle');
  assert.deepEqual(calls.map(([name]) => name), ['launch_preflight']);
  assert.ok(session.launchWarning.value);
});

test('a second click cannot launch again, and switching instances cancels a pending preflight', async () => {
  const pending = Promise.withResolvers();
  const { data, calls, session } = setup({ launch_preflight: () => pending.promise });
  const first = session.start();
  await session.start();
  data.selected = instance('b');
  pending.resolve([]);
  await first;
  assert.deepEqual(calls, [['launch_preflight', { instanceId: 'a', location }]]);
  assert.equal(session.launchState.value, 'idle');
  assert.equal(session.launchedInstanceId.value, null);
  assert.match(session.launchWarning.value, /已取消/);
});

test('recheck instance and account after a native warning dialog', async () => {
  for (const field of ['selected', 'account']) {
    const { data, calls, session } = setup({
      launch_preflight: () => ['warning'],
      confirm: async () => { data[field] = { ...data[field] }; return true; },
    });
    await session.start();
    assert.equal(calls.length, 1);
    assert.equal(session.launchState.value, 'idle');
    assert.match(session.launchError.value || session.launchWarning.value, /账号|实例/);
  }
});

test('recover an exit before launch returns, ignore duplicate events, and retain the actual name', async () => {
  const { data, session, calls } = setup({
    launch_game: () => {
      data.selected = instance('b');
      session.gameExited(exit);
      return processA;
    },
    game_exit_result: () => exit,
  });
  await session.start();
  await Promise.resolve();
  assert.deepEqual(calls[1], ['launch_game', { location, request: { instanceId: 'a', account: 'offline', playerId: 'player-a' } }]);
  assert.deepEqual(calls[2], ['game_exit_result', { instanceId: 'a' }]);
  assert.equal(session.lastLaunch.value.instanceName, 'Game a');
  assert.equal(session.launchState.value, 'idle');
  assert.equal(session.failureLogSection.value, 'game');
  assert.equal(session.lastExitCode.value, 1);
  session.gameExited({ ...exit, exitCode: 0 });
  assert.equal(session.lastExitCode.value, 1);
  assert.equal(data.logs, 2);
});

test('an old poll cannot stop a new game with the same process id', async () => {
  const delayed = Promise.withResolvers();
  let count = 0;
  const { session } = setup({
    launch_game: () => ({ ...processA, startedEpochMs: 42 + count++ }),
    game_exit_result: () => count === 1 ? delayed.promise : null,
  });
  await session.start();
  session.gameExited({ ...exit, exitCode: 0 });
  await session.start();
  delayed.resolve(exit);
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(session.launchState.value, 'running');
  assert.equal(session.launchError.value, '');
  session.gameExited({ ...exit, startedEpochMs: 43, exitCode: null });
  assert.equal(session.launchState.value, 'idle');
  assert.match(session.launchError.value, /未返回退出码/);
});

test('a failed relaunch keeps the last process and exit code together', async () => {
  let attempts = 0;
  const { session } = setup({
    launch_game: () => {
      if (attempts++) throw 'Java 21 unavailable';
      return processA;
    },
  });
  await session.start();
  session.gameExited(exit);
  await session.start();
  assert.equal(session.failureLogSection.value, 'launcher');
  assert.equal(session.launchError.value, 'Java 21 unavailable');
  assert.equal(session.lastExitCode.value, 1);
  assert.equal(session.lastLaunch.value.processId, 17);
});

test('unmount during launch prevents late process updates, polls and log refreshes', async () => {
  const { data, calls, session } = setup({
    launch_game: () => { session.dispose(); return processA; },
  });
  await session.start();
  await session.reconcile();
  assert.equal(calls.length, 2);
  assert.equal(session.lastLaunch.value, null);
  assert.equal(data.logs, 0);
});
