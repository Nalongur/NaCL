import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createLauncherEvents } from '../src/modules/launcherEvents.ts';

test('stopping while registration is pending releases the late subscription', async () => {
  let resolveListen;
  let released = 0;
  let delivered = 0;
  const events = createLauncherEvents({
    listen: () => new Promise(resolve => { resolveListen = resolve; }),
    setInterval: () => 1,
    clearInterval: () => {},
  }, { installProgress: () => { delivered++; }, gameExited: () => {}, reconcile: async () => {} });
  const started = events.start();
  events.stop();
  resolveListen(() => { released++; });
  await started;
  assert.equal(released, 1);
  assert.equal(delivered, 0);
});

test('repeated start registers one set of handlers and stop suppresses old events', async () => {
  const registered = [];
  const timers = [];
  let released = 0;
  let delivered = 0;
  const events = createLauncherEvents({
    listen: async (name, handler) => { registered.push({ name, handler }); return () => { released++; }; },
    setInterval: handler => { timers.push(handler); return 1; },
    clearInterval: () => {},
  }, { installProgress: () => { delivered++; }, gameExited: () => {}, reconcile: async () => {} });
  await Promise.all([events.start(), events.start()]);
  assert.deepEqual(registered.map(item => item.name), ['install-progress', 'game-exited']);
  assert.equal(timers.length, 1);
  registered[0].handler({ payload: {} });
  events.stop();
  registered[0].handler({ payload: {} });
  assert.equal(delivered, 1);
  assert.equal(released, 2);
});
