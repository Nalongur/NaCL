import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createLauncherEvents } from '../src/modules/launcherEvents.ts';

test('stopping while registration is pending releases the late subscription', async () => {
  const pending = Promise.withResolvers();
  let released = 0;
  let delivered = 0;
  const events = createLauncherEvents({
    listen: () => pending.promise,
    setInterval: () => 1,
    clearInterval: () => {},
  }, { installProgress: () => { delivered++; }, gameExited: () => {}, reconcile: async () => {} });
  const started = events.start();
  events.stop();
  pending.resolve(async () => { released++; throw new Error('window closed'); });
  await started;
  assert.equal(released, 2);
  assert.equal(delivered, 0);
});

test('a pending subscription cannot block the other channel or polling', async () => {
  const pending = Promise.withResolvers();
  let tick, exit;
  let polls = 0, exits = 0, released = 0;
  const events = createLauncherEvents({
    listen: async (name, handler) => {
      if (name === 'install-progress') return pending.promise;
      exit = handler;
      return () => { released++; };
    },
    setInterval: handler => { tick = handler; return 1; },
    clearInterval() {},
  }, {
    installProgress() {},
    gameExited() { exits++; },
    async reconcile() { polls++; },
  });
  const starting = events.start();
  await new Promise(resolve => setImmediate(resolve));
  try {
    assert.equal(typeof exit, 'function');
    exit({ payload: {} });
    tick();
    assert.deepEqual([exits, polls], [1, 1]);
  } finally {
    events.stop();
    pending.resolve(() => { released++; });
    await starting;
  }
  assert.equal(released, 2);
});

test('one failed unsubscribe does not leak other listeners or prevent restart', async () => {
  let released = 0, timers = 0, errors = 0;
  const events = createLauncherEvents({
    listen: async name => () => {
      if (name === 'install-progress') throw new Error('channel closed');
      released++;
    },
    setInterval: () => ++timers,
    clearInterval: () => timers--,
  }, {
    installProgress() {}, gameExited() {}, async reconcile() {},
    error() { errors++; },
  });
  for (let i = 0; i < 2; i++) {
    await events.start();
    assert.equal(timers, 1);
    events.stop();
    events.stop();
    assert.equal(timers, 0);
  }
  assert.equal(released, 2);
  assert.equal(errors, 0);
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
