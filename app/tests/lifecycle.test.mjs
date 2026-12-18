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

for (const failed of ['install-progress', 'game-exited']) {
  test(`failure of ${failed} keeps the other subscription and exit polling alive`, async () => {
    const pending = Promise.withResolvers();
    const handlers = new Map();
    let tick, released = 0, cleared = 0, polls = 0, received = 0, errors = 0;
    const events = createLauncherEvents({
      listen: async (name, handler) => {
        if (name === failed) throw new Error(name);
        handlers.set(name, handler);
        return () => { released++; };
      },
      setInterval: handler => { tick = handler; return 9; },
      clearInterval: id => { assert.equal(id, 9); cleared++; },
    }, {
      installProgress: () => { received++; },
      gameExited: () => { received++; },
      reconcile: async () => { polls++; await pending.promise; },
      error: () => { errors++; },
    });
    await events.start();
    assert.equal(errors, 1);
    assert.equal(handlers.size, 1);
    const deliver = [...handlers.values()][0];
    deliver({ payload: {} });
    tick();
    tick();
    assert.equal(polls, 1);
    events.stop();
    pending.reject(new Error('late poll'));
    await new Promise(resolve => setImmediate(resolve));
    deliver({ payload: {} });
    tick();
    assert.deepEqual({ polls, received, errors, released, cleared },
      { polls: 1, received: 1, errors: 1, released: 1, cleared: 1 });
  });
}
