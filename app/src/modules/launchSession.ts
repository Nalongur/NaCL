import { ref } from 'vue';
import type { AppPaths, GameExited, LauncherInstance, LaunchResult } from '../types.ts';

interface LaunchContext {
  invoke<T>(command: string, args: Record<string, unknown>): Promise<T>;
  confirm(message: string): Promise<boolean>;
  selection(): LauncherInstance | null;
  location(): Pick<AppPaths, 'minecraftRoot' | 'instancesDir'> | null;
  identity(): { mode: 'offline' | 'microsoft'; playerId: string } | null;
  showWarnings(): boolean;
  refreshLogs(): Promise<void>;
}

/** One in-flight launch. The selection can change independently of the running game. */
export function createLaunchSession(context: LaunchContext) {
  const launchState = ref<'idle' | 'preparing' | 'running'>('idle');
  const launchedInstanceId = ref<string | null>(null);
  const launchError = ref('');
  const failureLogSection = ref<'launcher' | 'game'>('launcher');
  const launchWarning = ref('');
  const lastLaunch = ref<(LaunchResult & { instanceName: string }) | null>(null);
  const lastExitCode = ref<number | null>(null);
  let disposed = false;

  function finish() {
    launchState.value = 'idle';
    launchedInstanceId.value = null;
  }

  async function start() {
    if (disposed || launchState.value !== 'idle') return;
    const instance = context.selection();
    const identity = context.identity();
    const location = context.location();
    if (!instance || instance.installation.state !== 'ready' || !identity || !location) return;

    launchState.value = 'preparing';
    launchedInstanceId.value = instance.id;
    launchError.value = '';
    failureLogSection.value = 'launcher';
    launchWarning.value = '';

    function selectionChanged() {
      if (disposed) return true;
      if (context.selection() === instance && context.location() === location) return false;
      finish();
      launchWarning.value = '已取消本次启动，请确认当前实例后重新启动';
      return true;
    }

    try {
      const warnings = await context.invoke<string[]>('launch_preflight', { instanceId: instance.id, location })
        .catch(() => {
          if (!disposed) launchWarning.value = '兼容性预检未完成，将继续执行启动校验';
          return [];
        });
      if (selectionChanged()) return;
      if (context.showWarnings() && warnings.length) {
        const accepted = await context.confirm(`${warnings.join('\n')}\n仍要启动游戏？`);
        if (disposed) return;
        if (!accepted) return finish();
        if (selectionChanged()) return;
      }
      if (identity !== context.identity()) throw '启动账号已变更，请确认后重新启动';
      const result = await context.invoke<LaunchResult>('launch_game', {
        location,
        request: { instanceId: instance.id, account: identity.mode, playerId: identity.playerId },
      });
      if (disposed) return;
      lastLaunch.value = { ...result, instanceName: instance.name };
      lastExitCode.value = null;
      launchState.value = 'running';
      // A very short-lived game may have exited before launch_game returned.
      void reconcile();
      void context.refreshLogs();
    } catch (error) {
      if (disposed) return;
      finish();
      launchError.value = typeof error === 'string' ? error : '启动游戏失败';
      void context.refreshLogs();
    }
  }

  function gameExited(result: GameExited) {
    const launch = lastLaunch.value;
    if (disposed || launchState.value !== 'running' || !launch
      || result.instanceId !== launch.instanceId || result.processId !== launch.processId
      || result.startedEpochMs !== launch.startedEpochMs) return;
    finish();
    lastExitCode.value = result.exitCode;
    if (result.exitCode !== 0) {
      failureLogSection.value = 'game';
      launchError.value = result.exitCode === null
        ? '游戏进程已结束，未返回退出码'
        : `游戏异常退出（代码 ${result.exitCode}），请查看游戏日志`;
    }
    void context.refreshLogs();
  }

  async function reconcile() {
    const instanceId = launchedInstanceId.value;
    if (disposed || !instanceId || launchState.value !== 'running') return;
    try {
      const exit = await context.invoke<GameExited | null>('game_exit_result', { instanceId });
      if (exit) gameExited(exit);
    } catch {
      // A later exit event or timer tick can recover a missed poll.
    }
  }

  return {
    launchState, launchedInstanceId, launchError, failureLogSection, launchWarning,
    lastLaunch, lastExitCode, start, gameExited, reconcile,
    dispose() { disposed = true; },
  };
}
