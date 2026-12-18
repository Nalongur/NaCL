import { test } from "node:test";
import assert from "node:assert/strict";
import { effectScope, nextTick, reactive } from "vue";
import { useContentBrowser } from "../src/modules/contentBrowser.ts";

function setup(t) {
  const scope = effectScope();
  t.after(() => scope.stop());
  const props = reactive({
    open: true, initialKind: "mod", worldName: "deleted",
    location: { minecraftRoot: "root-a", instancesDir: "records-a" },
    instance: { id: "one", gameVersion: "1.21.1", loader: { kind: "fabric" } },
  });
  const calls = [];
  const events = [];
  const browser = scope.run(() => useContentBrowser(props, (command, args) => {
    const pending = Promise.withResolvers();
    calls.push({ command, args, ...pending });
    return pending.promise;
  }, items => events.push(items), () => events.push("close")));
  return { browser, calls, props, events };
}

test("only datapacks load worlds and a late search cannot overwrite the active kind", async t => {
  const { browser, calls } = setup(t);
  assert.deepEqual(calls.map(c => c.command), ["search_content"]);
  browser.selectKind("datapack");
  assert.equal(calls[1].command, "list_instance_worlds");
  assert.equal(calls[1].args.location.instancesDir, "records-a");
  assert.equal(calls[2].args.request.kind, "datapack");
  calls[2].resolve({ hits: ["pack"], totalHits: 1 });
  calls[1].resolve([{ name: "available" }]);
  calls[0].reject("stale");
  await nextTick();
  assert.deepEqual(browser.results.value, ["pack"]);
  assert.equal(browser.selectedWorld.value, "available");
  assert.equal(browser.error.value, "");
});

test("the same ID in a new directory cannot receive the old installation result", async t => {
  const { browser, calls, props, events } = setup(t);
  calls[0].resolve({ hits: [], totalHits: 0 });
  await nextTick();
  const selection = browser.selectProject({ projectId: "project" });
  calls[1].resolve([{ id: "release" }]);
  await selection;
  const done = browser.installSelected();
  assert.equal(calls[2].args.location, props.location);
  props.location = { minecraftRoot: "root-b", instancesDir: "records-b" };
  await nextTick();
  assert.equal(calls[2].args.location.minecraftRoot, "root-a");
  calls[2].resolve(["old content"]);
  await done;
  assert.deepEqual(events, []);
  assert.equal(browser.selectedVersion.value, null);
});

test("an old version list and a different instance's installation cannot take over the drawer", async t => {
  const { browser, calls, props, events } = setup(t);
  calls[0].resolve({ hits: [], totalHits: 0 });
  await nextTick();
  void browser.selectProject({ projectId: "one" });
  browser.leaveProject();
  void browser.selectProject({ projectId: "two" });
  calls[2].resolve([{ id: "current" }]);
  calls[1].resolve([{ id: "late" }]);
  await nextTick();
  const done = browser.installSelected();
  assert.equal(calls[3].args.request.versionId, "current");
  props.instance.id = "two";
  await nextTick();
  calls[3].resolve(["old instance"]);
  await done;
  assert.deepEqual(events, []);
  assert.equal(browser.selectedVersion.value, null);
});
