import { computed, ref } from 'vue';
import type { InstallProgress, LauncherInstance, LoaderKind } from '../types.ts';

type VersionRequest = { name: string; versionId: string; loader: LoaderKind; loaderVersion: string | null };
type ModpackRequest = { name: string; versionId: string | null; localPath: string | null };
type Kind = 'version' | 'modpack';
type Status = 'idle' | 'installing' | 'paused' | 'cancelling';
type Snapshot = { status: Status; taskId: string | null; name: string; progress: InstallProgress | null };
type Progress = InstallProgress & { taskId?: string | null };
type Command = 'pause' | 'resume' | 'cancel';

interface Context {
  invoke<T>(command: string, args?: Record<string, unknown>): Promise<T>;
  confirm(message: string): Promise<boolean>;
  gameRoot(): string | undefined;
  selectedInstanceId?(): string | null;
  rememberedInstanceId?(): string | null;
  created(instance: LauncherInstance, kind: Kind, selectionUnchanged: boolean): void;
  reload(): Promise<void>;
}

export function createInstallTask(context: Context) {
  const installState = ref<Status>('idle');
  const installError = ref('');
  const installProgress = ref<InstallProgress | null>(null);
  const installTaskName = ref('');
  const kind = ref<Kind | 'restored' | null>(null);
  const controlling = ref(false);
  const taskId = ref<string | null>(null);
  let generation = 0;
  let receivedProgress = false;
  let disposed = false;

  const controlsDisabled = computed(() =>
    !taskId.value || controlling.value || installState.value === 'cancelling');

  function finish() {
    generation++;
    taskId.value = null;
    kind.value = null;
    controlling.value = false;
    installState.value = 'idle';
    installError.value = '';
    installProgress.value = null;
    receivedProgress = false;
    installTaskName.value = '';
  }

  // A reloaded window has no original install promise. Only poll those tasks.
  async function sync() {
    if (disposed || (kind.value && kind.value !== 'restored') || controlling.value) return;
    const seen = generation;
    try {
      const snapshot = await context.invoke<Snapshot>('get_install_snapshot');
      if (!snapshot || disposed || seen !== generation || controlling.value) return;
      if (snapshot.status === 'idle') {
        if (kind.value === 'restored') {
          finish();
          await context.reload();
        }
        return;
      }
      const replaced = kind.value === 'restored' && taskId.value !== snapshot.taskId;
      if (replaced || !kind.value) {
        finish();
        kind.value = 'restored';
        taskId.value = snapshot.taskId;
        installTaskName.value = snapshot.name || (snapshot.taskId ? '整合包' : '后台维护任务');
      }
      // A live event can overtake the snapshot response. Poll only fills gaps.
      if (!receivedProgress && snapshot.progress) installProgress.value = snapshot.progress;
      receivedProgress = false;
      installState.value = snapshot.status;
      // Another task may have started between polls without an observable idle state.
      if (replaced) await context.reload();
    } catch {
      // A temporary failure must not clear a task we already know about.
    }
  }

  async function start(request: VersionRequest | ModpackRequest) {
    if (disposed || installState.value !== 'idle') return;
    const expectedGameRoot = context.gameRoot();
    if (!expectedGameRoot) {
      installError.value = '尚未读取游戏目录，请重新打开启动器后重试';
      return;
    }
    const type = 'loader' in request ? 'version' : 'modpack';
    const selection = context.selectedInstanceId?.();
    // The first visible instance can be a fallback with no saved selection.
    const remembered = context.rememberedInstanceId?.();
    const id = crypto.randomUUID();
    generation++;
    taskId.value = id;
    kind.value = type;
    installState.value = 'installing';
    installTaskName.value = request.name || '整合包';
    installProgress.value = null;
    installError.value = '';
    try {
      const created = await context.invoke<LauncherInstance>(
        type === 'version' ? 'install_instance' : 'install_modpack',
        { taskId: id, expectedGameRoot, request },
      );
      if (disposed || taskId.value !== id) return;
      finish();
      context.created(created, type, selection === context.selectedInstanceId?.()
        && remembered === context.rememberedInstanceId?.());
    } catch (error) {
      if (disposed || taskId.value !== id) return;
      finish();
      const message = typeof error === 'string' ? error : '安装失败，请检查网络后重试';
      installError.value = /^(安装|下载|内容操作)已取消$/.test(message) ? '' : message;
      await sync();
    }
  }

  async function control(command: Command) {
    const id = taskId.value;
    if (disposed || !id || controlsDisabled.value) return;
    if (command === 'pause' && installState.value !== 'installing') return;
    if (command === 'resume' && installState.value !== 'paused') return;
    const current = ++generation;
    controlling.value = true;
    try {
      if (command === 'cancel') {
        const accepted = await context.confirm('取消当前安装？已完成并校验的共享文件会保留，之后可复用。');
        if (!accepted || disposed || generation !== current) return;
      }
      await context.invoke(command + '_install', { taskId: id });
      if (disposed || generation !== current) return;
      installState.value = command === 'pause' ? 'paused' : command === 'resume' ? 'installing' : 'cancelling';
      installError.value = '';
    } catch (error) {
      if (!disposed && generation === current) {
        installError.value = typeof error === 'string' ? error : '无法操作当前安装任务';
      }
    } finally {
      if (generation === current) controlling.value = false;
    }
  }

  return {
    installState, installProgress, installError, installTaskName, kind, controlsDisabled, start, sync,
    progress(event: Progress) {
      if (disposed || !taskId.value || event.taskId !== taskId.value) return;
      receivedProgress = true;
      installProgress.value = event;
    },
    pause: () => control('pause'),
    resume: () => control('resume'),
    cancel: () => control('cancel'),
    async reconcile() { if (kind.value === 'restored') await sync(); },
    dispose() { disposed = true; generation++; },
  };
}
