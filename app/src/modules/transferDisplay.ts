import type { InstallProgress } from "../types";

export function formatFileSize(bytes: number) {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 ** 2) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${(bytes / 1024 ** 2).toFixed(1)} MiB`;
}

export function progressPercent(progress: InstallProgress | null) {
  if (!progress?.totalFiles) return 0;
  return Math.min(100, Math.round(100 * progress.completedFiles / progress.totalFiles));
}

export function transferSummary(progress: InstallProgress | null, paused: boolean) {
  if (!progress) return paused ? "已暂停" : "准备中";
  const rate = paused ? "已暂停" : `${formatFileSize(progress.downloadSpeedBytesPerSecond)}/s`;
  const engine = progress.downloadEngine === "segmented"
    ? `原生分片 ${progress.activeConnections} 连接`
    : progress.downloadEngine === "streaming" ? "流式下载" : "缓存命中";
  return `${rate} · ${engine}`;
}
