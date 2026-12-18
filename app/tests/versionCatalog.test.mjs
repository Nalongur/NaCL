import { test } from "node:test";
import assert from "node:assert/strict";
import { effectScope, ref } from "vue";
import { useVersionCatalog } from "../src/modules/versionCatalog.ts";

function fixture(t) {
  const pending = [];
  const snapshots = ref(false);
  const scope = effectScope();
  t.after(() => scope.stop());
  const store = scope.run(() => useVersionCatalog(() => snapshots.value, forceRefresh => {
    const request = Promise.withResolvers();
    pending.push({ ...request, forceRefresh });
    return request.promise;
  }));
  return { store, scope, pending, snapshots };
}

test("changing storage rejects stale catalog responses and errors", async t => {
  const { store, pending } = fixture(t);
  const stale = store.loadVersionCatalog(false);
  store.resetVersionCatalog();
  const failed = store.loadVersionCatalog(false);
  store.resetVersionCatalog();
  const current = store.loadVersionCatalog(false);
  pending[2].resolve({ versions: [{ id: "current", type: "release" }] });
  await current;
  pending[0].resolve({ versions: [] });
  pending[1].reject("old error");
  await Promise.all([stale, failed]);
  assert.equal(store.visibleVersions.value[0].id, "current");
  assert.equal(store.versionState.value, "ready");
  assert.equal(store.versionError.value, "");
});

test("failed refresh keeps a usable catalog and successful retry clears the error", async t => {
  const { store, pending } = fixture(t);
  const first = store.loadVersionCatalog(false);
  await store.loadVersionCatalog(true);
  assert.equal(pending.length, 1);
  pending[0].resolve({ versions: [{ id: "cached", type: "release" }] });
  await first;
  await store.loadVersionCatalog(false);
  assert.equal(pending.length, 1);
  const refresh = store.loadVersionCatalog(true);
  assert.equal(pending[1].forceRefresh, true);
  pending[1].reject("offline");
  await refresh;
  assert.equal(store.versionState.value, "ready");
  assert.equal(store.versionError.value, "offline");
  assert.equal(store.visibleVersions.value[0].id, "cached");
  const retry = store.loadVersionCatalog(true);
  pending[2].resolve({ versions: [] });
  await retry;
  assert.equal(store.versionError.value, "");
  assert.equal(store.visibleVersions.value.length, 0);
});

test("initial failure can retry and late response after unmount is ignored", async t => {
  const { store, scope, pending } = fixture(t);
  const first = store.loadVersionCatalog(false);
  pending[0].reject("offline");
  await first;
  assert.equal(store.versionState.value, "unavailable");
  const retry = store.loadVersionCatalog(false);
  scope.stop();
  pending[1].resolve({ versions: [] });
  await retry;
  assert.equal(store.versionCatalog.value, null);
  await store.loadVersionCatalog(true);
  assert.equal(pending.length, 2);
});

test("search and snapshot selection apply before limiting rows", async t => {
  const { store, pending, snapshots } = fixture(t);
  const first = store.loadVersionCatalog(false);
  pending[0].resolve({ versions: [
    ...Array.from({ length: 81 }, (_, i) => ({ id: String(i), type: "release" })),
    { id: "24w33a", type: "snapshot" },
    { id: "24w33b", type: "old_beta" },
  ] });
  await first;
  assert.equal(store.visibleVersions.value.length, 80);
  store.versionSearch.value = " 24W ";
  assert.equal(store.visibleVersions.value.length, 0);
  snapshots.value = true;
  assert.deepEqual(store.visibleVersions.value.map(v => v.id), ["24w33a"]);
});
