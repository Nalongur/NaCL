import { test } from "node:test";
import assert from "node:assert/strict";
import { effectScope } from "vue";
import { useFileChecks } from "../src/modules/fileChecks.ts";

function setup(t) {
  const scope = effectScope();
  t.after(() => scope.stop());
  const target = { instanceId: "one", location: { minecraftRoot: "A", instancesDir: "A/records" } };
  const calls = [];
  const dialogs = [];
  const checks = scope.run(() => useFileChecks(target, (command, args) => {
    const pending = Promise.withResolvers();
    calls.push({ command, args, ...pending });
    return pending.promise;
  }, () => {
    const pending = Promise.withResolvers();
    dialogs.push(pending);
    return pending.promise;
  }));
  return { scope, checks, target, calls, dialogs };
}

test("cancelling keeps the last report, but a failed retry cannot show the previous success", async t => {
  const { checks, calls, dialogs, target } = setup(t);
  const first = checks.repairFiles();
  dialogs[0].resolve(true);
  await Promise.resolve();
  assert.equal(calls[0].command, "repair_instance");
  assert.deepEqual(calls[0].args, target);
  calls[0].resolve({ repairedFiles: 1, after: { corruptedFiles: 0 } });
  await first;
  const cancelled = checks.repairFiles();
  dialogs[1].resolve(false);
  await cancelled;
  assert.equal(calls.length, 1);
  assert.equal(checks.repairReport.value.repairedFiles, 1);
  const retry = checks.repairFiles();
  dialogs[2].resolve(true);
  await Promise.resolve();
  calls[1].reject("instance busy");
  await retry;
  assert.equal(checks.fileReport.value, null);
  assert.equal(checks.repairReport.value, null);
  assert.equal(checks.scanError.value, "instance busy");
  assert.equal(checks.scanState.value, "idle");
});

test("leaving the panel cancels a pending confirmation and blocks overlapping checks", async t => {
  const { scope, checks, calls, dialogs } = setup(t);
  const pending = checks.repairFiles();
  await checks.scanFiles();
  await checks.repairFiles();
  assert.equal(dialogs.length, 1);
  scope.stop();
  dialogs[0].resolve(true);
  await pending;
  assert.equal(calls.length, 0);
});

test("failed scans do not retain healthy counts, and disposed panels ignore late results", async t => {
  const { scope, checks, calls } = setup(t);
  const first = checks.scanFiles();
  assert.equal(calls[0].command, "scan_instance_files");
  calls[0].resolve({ corruptedFiles: 0 });
  await first;
  assert.equal(checks.fileReport.value.corruptedFiles, 0);
  const retry = checks.scanFiles();
  assert.equal(checks.fileReport.value, null);
  calls[1].reject("missing");
  await retry;
  assert.equal(checks.scanError.value, "missing");
  const late = checks.scanFiles();
  assert.equal(checks.scanError.value, "");
  scope.stop();
  calls[2].resolve({ corruptedFiles: 1 });
  await late;
  assert.equal(checks.fileReport.value, null);
});
