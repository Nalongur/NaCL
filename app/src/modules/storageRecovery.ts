import { ref } from 'vue';
import type { StoragePathConfiguration, StoragePathSettings } from '../types.ts';

type RecoveryActions = {
  read: () => Promise<StoragePathConfiguration>;
  persist: (settings: StoragePathSettings, expected: StoragePathSettings) => Promise<StoragePathConfiguration>;
  restart: () => Promise<boolean>;
  canChange?: () => boolean;
};
const pathKey = (path: string) => path.replace(/^\\\\\?\\/, '').replace(/\\/g, '/').replace(/\/+$/, '').toLowerCase();

/** Owns recovery while normal settings remain locked after a failed bootstrap. */
export function createStorageRecovery(actions: RecoveryActions) {
  const configuration = ref<StoragePathConfiguration | null>(null);
  const busy = ref(false);
  const error = ref('');
  const saved = ref(false);
  let disposed = false;

  async function load() {
    if (disposed || busy.value) return;
    busy.value = true;
    configuration.value = null;
    error.value = '';
    try {
      const current = await actions.read();
      if (!disposed) configuration.value = current;
    } catch (failure) {
      if (!disposed) error.value = typeof failure === 'string' ? failure : '无法读取存储配置，原文件保留';
    } finally {
      if (!disposed) busy.value = false;
    }
  }

  async function restore(gameDirectory: string, cacheDirectory: string): Promise<boolean> {
    if (disposed || busy.value) return false;
    const current = configuration.value;
    if (!current) { error.value = '未能读取原存储配置，已阻止覆盖'; return false; }
    if (actions.canChange?.() === false) { error.value = '请先结束游戏和下载任务，再恢复目录'; return false; }
    const game = gameDirectory.trim();
    const cache = cacheDirectory.trim();
    if (!game || !cache) { error.value = '请选择游戏根目录和缓存目录'; return false; }
    const existing = current.storagePaths.gameDirectories.find(entry => pathKey(entry.path) === pathKey(game));
    const next: StoragePathSettings = {
      ...current.storagePaths, instancesDirectory: null, cacheDirectory: cache,
      gameDirectories: existing ? [...current.storagePaths.gameDirectories]
        : [...current.storagePaths.gameDirectories, { path: game, legacyInstancesDirectory: null }],
      activeGameDirectory: existing?.path ?? game,
    };
    busy.value = true;
    error.value = '';
    saved.value = false;
    try {
      const persisted = await actions.persist(next, current.storagePaths);
      if (disposed) return false;
      configuration.value = persisted;
      saved.value = true;
      if (!await actions.restart()) {
        if (!disposed) error.value = '目录已保存，启动仍未恢复，请查看上方错误';
        return false;
      }
      if (disposed) return false;
      configuration.value = null;
      return true;
    } catch (failure) {
      if (!disposed) error.value = saved.value ? '目录已保存，但重新加载失败，请重新启动 NaCL'
        : typeof failure === 'string' ? failure : '目录恢复失败，原存储配置保留';
      return false;
    } finally {
      if (!disposed) busy.value = false;
    }
  }

  return { configuration, busy, error, saved, load, restore, dispose() { disposed = true; } };
}
