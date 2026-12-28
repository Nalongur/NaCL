import { ref, type Ref } from 'vue';

/** Persisted values change only after an acknowledged write; UI drafts stay separate. */
export function createSettingsStore<T extends object>(initial: T, persist: (changes: Partial<T>) => Promise<T>, canWrite: () => boolean = () => true) {
  const settings = ref(initial) as Ref<T>;
  const saving = ref(false);
  const error = ref('');
  let disposed = false;

  async function save(next: T): Promise<boolean> {
    if (saving.value || disposed) return false;
    if (!canWrite()) {
      error.value = '配置尚未成功读取，已阻止保存以保留原文件';
      return false;
    }
    saving.value = true;
    error.value = '';
    try {
      // Both preference forms contain scalar fields. Never replay an unchanged
      // value over a newer edit saved by another window.
      const changes: Partial<T> = {};
      for (const key of Object.keys(next) as (keyof T)[]) {
        if (next[key] !== settings.value[key]) changes[key] = next[key];
      }
      const saved = await persist(changes);
      if (disposed) return false;
      settings.value = saved;
      return true;
    } catch (failure) {
      if (!disposed) error.value = typeof failure === 'string' ? failure : '保存设置失败';
      return false;
    } finally {
      if (!disposed) saving.value = false;
    }
  }

  return { settings, saving, error, save, dispose() { disposed = true; } };
}
