import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createInstallTask } from '../src/modules/installTask.ts';

const game = { name: 'test', versionId: '1.21.1', loader: 'vanilla', loaderVersion: null };
const pack = { name: 'pack', versionId: null, localPath: 'fixture.mrpack' };

function setup(methods = {}, confirm = async () => true) {
  const calls = [], created = [];
  const selection = { visible: 'A', remembered: null };
  let reloads = 0;
  const task = createInstallTask({
    invoke: async (command, args) => {
      calls.push({ command, args });
      return methods[command]?.(args);
    },
    confirm, gameRoot: () => 'fixture',
    selectedInstanceId: () => selection.visible,
    rememberedInstanceId: () => selection.remembered,
    created: (instance, kind, selectionUnchanged) => created.push([instance.id, kind, selectionUnchanged]),
    reload: async () => { reloads++; },
  });
  return { task, calls, created, selection, reloads: () => reloads };
}

test('reserve before the first await and ignore other tasks and late progress', async () => {
  const pending = Promise.withResolvers();
  const { task, calls, created } = setup({ install_instance: () => pending.promise });
  const running = task.start(game);
  await Promise.all([task.start(game), task.start(pack), task.sync()]);
  assert.equal(calls.length, 1);
  const { taskId, expectedGameRoot } = calls[0].args;
  assert.ok(taskId);
  assert.equal(expectedGameRoot, 'fixture');
  task.progress({ taskId: 'other', completedFiles: 4 });
  assert.equal(task.installProgress.value, null);
  task.progress({ taskId, completedFiles: 5 });
  assert.equal(task.installProgress.value.completedFiles, 5);
  pending.resolve({ id: 'one' });
  await running;
  task.progress({ taskId, completedFiles: 6 });
  assert.equal(task.installProgress.value, null);
  assert.deepEqual(created, [['one', 'version', true]]);
  assert.equal(task.installState.value, 'idle');
});

test('install completion respects a different visible instance even with remembering off', async () => {
  const pending = Promise.withResolvers();
  const { task, selection, created } = setup({ install_instance: () => pending.promise });
  const running = task.start(game);
  selection.visible = 'B';
  pending.resolve({ id: 'C' });
  await running;
  assert.deepEqual(created, [['C', 'version', false]]);
});

test('saving the already visible fallback during a modpack install counts as a selection', async () => {
  const pending = Promise.withResolvers();
  const { task, selection, created } = setup({ install_modpack: () => pending.promise });
  const running = task.start(pack);
  selection.remembered = selection.visible;
  pending.resolve({ id: 'C' });
  await running;
  assert.deepEqual(created, [['C', 'modpack', false]]);
});

test('confirmation from a completed install cannot cancel a new modpack', async () => {
  const first = Promise.withResolvers(), second = Promise.withResolvers(), dialog = Promise.withResolvers();
  const { task, calls, created } = setup({
    install_instance: () => first.promise, install_modpack: () => second.promise,
  }, () => dialog.promise);
  const old = task.start(game);
  const cancel = task.cancel();
  first.resolve({ id: 'one' });
  await old;
  const current = task.start(pack);
  dialog.resolve(true);
  await cancel;
  assert.deepEqual(calls.map(c => c.command), ['install_instance', 'install_modpack']);
  assert.notEqual(calls[0].args.taskId, calls[1].args.taskId);
  assert.equal(task.kind.value, 'modpack');
  assert.equal(task.controlsDisabled.value, false);
  second.resolve({ id: 'two' });
  await current;
  assert.deepEqual(created, [['one', 'version', true], ['two', 'modpack', true]]);
});

test('late pause reply cannot resurrect a finished task', async () => {
  const install = Promise.withResolvers(), pause = Promise.withResolvers();
  const { task, calls } = setup({ install_instance: () => install.promise, pause_install: () => pause.promise });
  const running = task.start(game);
  const pausing = task.pause();
  await task.pause();
  assert.equal(calls.length, 2);
  assert.equal(calls[1].args.taskId, calls[0].args.taskId);
  install.resolve({ id: 'ok' });
  await running;
  pause.resolve();
  await pausing;
  assert.equal(task.installState.value, 'idle');
});

test('pause, resume and cancel are scoped to one id and cancellation cannot hide disk errors', async () => {
  const pending = Promise.withResolvers();
  const { task, calls } = setup({ install_modpack: () => pending.promise });
  const running = task.start(pack);
  await task.pause();
  assert.equal(task.installState.value, 'paused');
  await task.resume();
  assert.equal(task.installState.value, 'installing');
  await task.cancel();
  assert.equal(task.installState.value, 'cancelling');
  await task.resume();
  await task.cancel();
  assert.deepEqual(calls.map(c => c.command), ['install_modpack', 'pause_install', 'resume_install', 'cancel_install']);
  assert.ok(calls.every(c => c.args.taskId === calls[0].args.taskId));
  pending.reject('磁盘写入失败');
  await running;
  assert.equal(task.installError.value, '磁盘写入失败');
  assert.equal(task.installState.value, 'idle');
});

test('restored tasks poll until idle, then refresh instances exactly once', async () => {
  let snapshot = { status: 'paused', taskId: 'restored', name: 'Quilt', progress: { downloadedBytes: 7648 } };
  const { task, reloads, calls } = setup({ get_install_snapshot: () => snapshot });
  await task.sync();
  assert.equal(task.installTaskName.value, 'Quilt');
  assert.equal(task.installProgress.value.downloadedBytes, 7648);
  await task.resume();
  task.progress({ taskId: 'restored', downloadedBytes: 8192 });
  await task.reconcile();
  assert.equal(task.installProgress.value.downloadedBytes, 8192);
  assert.equal(calls[1].args.taskId, 'restored');
  snapshot = { status: 'idle', taskId: null };
  await Promise.all([task.reconcile(), task.reconcile()]);
  assert.equal(task.installState.value, 'idle');
  assert.equal(reloads(), 1);
});

test('restored snapshots fill progress gaps without overwriting a newer event or missing a task handoff', async () => {
  const first = { status: 'installing', taskId: 'A', name: 'First', progress: { completedFiles: 1 } };
  let snapshot = first;
  const { task, reloads } = setup({ get_install_snapshot: () => snapshot });
  await task.sync();
  snapshot = { ...first, progress: { completedFiles: 2 } };
  await task.reconcile();
  assert.equal(task.installProgress.value.completedFiles, 2);

  const pending = Promise.withResolvers();
  snapshot = pending.promise;
  const poll = task.reconcile();
  task.progress({ taskId: 'A', completedFiles: 4 });
  pending.resolve({ ...first, progress: { completedFiles: 3 } });
  await poll;
  assert.equal(task.installProgress.value.completedFiles, 4);

  snapshot = { status: 'installing', taskId: 'B', name: 'Second', progress: { completedFiles: 1 } };
  await task.reconcile();
  task.progress({ taskId: 'A', completedFiles: 5 });
  assert.equal(reloads(), 1);
  assert.equal(task.installTaskName.value, 'Second');
  assert.equal(task.installProgress.value.completedFiles, 1);
});

test('late status and callbacks after disposal do not overwrite the active view', async () => {
  const status = Promise.withResolvers(), install = Promise.withResolvers();
  const { task, created } = setup({ get_install_snapshot: () => status.promise, install_instance: () => install.promise });
  const sync = task.sync();
  const running = task.start(game);
  status.resolve({ status: 'idle', taskId: null });
  await sync;
  assert.equal(task.installState.value, 'installing');
  task.dispose();
  install.resolve({ id: 'old' });
  await running;
  assert.deepEqual(created, []);
});
