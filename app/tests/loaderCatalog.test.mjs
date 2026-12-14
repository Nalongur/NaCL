import { test } from "node:test";
import assert from "node:assert/strict";
import { effectScope, ref } from "vue";
import { useLoaderCatalog } from "../src/modules/loaderCatalog.ts";

test("late loader results cannot replace a newer selection or reopen a closed catalog", async () => {
  const pending = [];
  const version = ref("1.21.1");
  const scope = effectScope();
  const store = scope.run(() => useLoaderCatalog(() => version.value, () => {
    const request = Promise.withResolvers();
    pending.push(request);
    return request.promise;
  }));
  store.loader.value = "forge";
  store.loader.value = "fabric";
  store.loader.value = "neoforge";
  pending[2].resolve({ versions: [{ version: "a" }, { version: "b", recommended: true }] });
  await Promise.resolve();
  pending[0].resolve({ versions: [{ version: "old" }] });
  pending[1].reject("old error");
  await Promise.resolve();
  assert.equal(store.loaderVersion.value, "b");
  assert.equal(store.loaderError.value, "");
  assert.equal(store.loaderState.value, "ready");
  version.value = "1.20.1";
  assert.equal(store.loaderVersion.value, "");
  version.value = undefined;
  pending[3].resolve({ versions: [{ version: "closed" }] });
  await Promise.resolve();
  assert.equal(store.loaderCatalog.value, null);
  assert.equal(store.loaderState.value, "ready");
  scope.stop();
});
