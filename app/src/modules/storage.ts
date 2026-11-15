import { ref } from 'vue';
import type { AppPaths, StoragePathConfiguration, StoragePathSettings } from '../types.ts';

const emptySettings = (): StoragePathSettings => ({
  schemaVersion: 2, instancesDirectory: null, cacheDirectory: null,
  gameDirectories: [], activeGameDirectory: null,
});
const pathKey = (path: string) => path.replace(/^\\\\\?\\/, '').replace(/\\/g, '/').replace(/\/+$/, '').toLowerCase();

/** Owns effective storage configuration; a failed switch never replaces the current paths. */
export function createStorageController(
  persist: (settings: StoragePathSettings, expected: StoragePathSettings) => Promise<StoragePathConfiguration>,
  options: { canChange?: () => boolean; changed?: () => Promise<void> } = {},
) {
  const paths = ref<AppPaths | null>(null);
  const settings = ref<StoragePathSettings>(emptySettings());
  const busy = ref(false);
  const error = ref('');
  let disposed = false;
  let hydrated = false;

  function hydrate(configuration: StoragePathConfiguration) {
    if (disposed) return;
    paths.value = configuration.paths;
    settings.value = configuration.storagePaths;
    hydrated = true;
  }

  async function save(next: StoragePathSettings): Promise<boolean> {
    if (disposed || busy.value) return false;
    if (!hydrated || options.canChange?.() === false) {
      error.value = hydrated ? '任务运行中不能切换目录，请先结束任务' : '尚未读取存储配置，不能保存';
      return false;
    }
    busy.value = true;
    error.value = '';
    try {
      const configuration = await persist(next, settings.value);
      if (disposed) return false;
      hydrate(configuration);
      try { await options.changed?.(); }
      catch { if (!disposed) error.value = '目录已切换，但刷新未完成，请重新打开此页面'; }
      return true;
    } catch (failure) {
      if (!disposed) error.value = typeof failure === 'string' ? failure : '无法更新存储目录';
      return false;
    } finally {
      if (!disposed) busy.value = false;
    }
  }

  function selectGameDirectory(path: string) {
    const entry = settings.value.gameDirectories.find(item => pathKey(item.path) === pathKey(path));
    if (!entry) { error.value = '请先添加该游戏目录'; return Promise.resolve(false); }
    return save({ ...settings.value, activeGameDirectory: entry.path });
  }

  function addGameDirectory(path: string) {
    const entry = settings.value.gameDirectories.find(item => pathKey(item.path) === pathKey(path));
    if (entry) return selectGameDirectory(entry.path);
    return save({ ...settings.value, instancesDirectory: null,
      gameDirectories: [...settings.value.gameDirectories, { path, legacyInstancesDirectory: null }],
      activeGameDirectory: path });
  }

  function setCacheDirectory(path: string | null) {
    return save({ ...settings.value, cacheDirectory: path });
  }

  return { paths, settings, busy, error, hydrate, selectGameDirectory, addGameDirectory, setCacheDirectory,
    dispose() { disposed = true; } };
}
