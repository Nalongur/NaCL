import { onScopeDispose, ref } from "vue";
import type { invoke as invokeCommand } from "@tauri-apps/api/core";
import type { InstanceFileReport, RepairInstanceReport } from "../types";
import type { InstanceLocation } from "./contentBrowser";

export function useFileChecks(
  target: { instanceId: string; location: InstanceLocation },
  invoke: typeof invokeCommand,
  confirmRepair: () => Promise<boolean>,
) {
  const scanState = ref<"idle" | "running" | "confirming" | "repairing">("idle");
  const fileReport = ref<InstanceFileReport | null>(null);
  const repairReport = ref<RepairInstanceReport | null>(null);
  const scanError = ref("");
  let disposed = false;
  onScopeDispose(() => { disposed = true; });

  async function run(repair: boolean) {
    if (disposed || scanState.value !== "idle") return;
    try {
      if (repair) {
        scanState.value = "confirming";
        if (!await confirmRepair() || disposed) return;
      }
      scanState.value = repair ? "repairing" : "running";
      scanError.value = "";
      fileReport.value = null;
      repairReport.value = null;
      if (repair) {
        const report = await invoke<RepairInstanceReport>("repair_instance", target);
        if (disposed) return;
        repairReport.value = report;
        fileReport.value = report.after;
      } else {
        const report = await invoke<InstanceFileReport>("scan_instance_files", target);
        if (!disposed) fileReport.value = report;
      }
    } catch (reason) {
      if (disposed) return;
      scanError.value = typeof reason === "string" ? reason
        : scanState.value === "confirming" ? "无法打开补全确认窗口"
        : repair ? "无法修复实例文件" : "无法校验实例文件";
    } finally {
      scanState.value = "idle";
    }
  }

  return {
    scanState, fileReport, repairReport, scanError,
    scanFiles: () => run(false),
    repairFiles: () => run(true),
  };
}
