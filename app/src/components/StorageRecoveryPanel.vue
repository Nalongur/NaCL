<script setup lang="ts">
import { ref, watch } from 'vue';
import { open } from '@tauri-apps/plugin-dialog';
import type { StoragePathConfiguration } from '../types';

const props = defineProps<{ configuration: StoragePathConfiguration | null; busy: boolean; error: string; saved: boolean }>();
const emit = defineEmits<{ restore: [gameDirectory: string, cacheDirectory: string]; retry: [] }>();
const gameDirectory = ref('');
const cacheDirectory = ref('');
const choosing = ref(false);
const pickerError = ref('');
watch(() => props.configuration, current => {
  if (!current) return;
  gameDirectory.value = current.paths.minecraftRoot;
  cacheDirectory.value = current.paths.cacheDir;
}, { immediate: true });

async function browse(target: 'game' | 'cache') {
  if (props.busy || choosing.value || !props.configuration) return;
  choosing.value = true;
  pickerError.value = '';
  try {
    const selected = await open({ directory: true, multiple: false,
      title: target === 'game' ? '选择 .minecraft 游戏根目录' : '选择缓存目录' });
    if (selected) {
      if (target === 'game') gameDirectory.value = selected;
      else cacheDirectory.value = selected;
    }
  } catch (failure) {
    pickerError.value = typeof failure === 'string' ? failure : '无法打开文件夹选择器，可以直接输入完整路径';
  } finally { choosing.value = false; }
}
</script>

<template>
  <section class="storage-recovery" aria-label="恢复存储目录">
    <h2>恢复存储目录</h2>
    <p>如果游戏根或缓存无法访问，可同时改选两个可写目录。选择 .minecraft 文件夹本身；已有目录登记和文件会保留，不会自动搬移。</p>
    <form @submit.prevent="emit('restore', gameDirectory, cacheDirectory)">
      <label class="field">游戏根目录
        <span class="recovery-path"><input v-model="gameDirectory" aria-label="恢复用游戏根目录" placeholder=".minecraft 的完整路径"
          :disabled="busy || choosing || !configuration" /><button type="button" class="setting-action" :disabled="busy || choosing || !configuration" @click="browse('game')">选择</button></span>
      </label>
      <label class="field">缓存目录
        <span class="recovery-path"><input v-model="cacheDirectory" aria-label="恢复用缓存目录" placeholder="缓存的完整路径"
          :disabled="busy || choosing || !configuration" /><button type="button" class="setting-action" :disabled="busy || choosing || !configuration" @click="browse('cache')">选择</button></span>
      </label>
      <div class="recovery-actions">
        <button class="setting-action" type="submit" :disabled="busy || choosing || !configuration || !gameDirectory.trim() || !cacheDirectory.trim()">{{ busy ? '正在检查…' : '保存目录并重试启动' }}</button>
        <button class="text-action" type="button" :disabled="busy || choosing" @click="emit('retry')">重新读取配置</button>
      </div>
    </form>
    <p v-if="saved" role="status">目录更改已保存。</p>
    <p v-if="error || pickerError" class="inline-error" role="alert">{{ error || pickerError }}</p>
  </section>
</template>

<style scoped>
.storage-recovery { margin: 12px 32px; padding: 20px; border: 1px solid var(--line); border-radius: 12px; }
.storage-recovery h2 { margin: 0 0 8px; font-size: 18px; }
.storage-recovery p { font-size: 13px; line-height: 1.6; }
.storage-recovery form { display: grid; gap: 12px; }
.storage-recovery label { display: grid; gap: 6px; font-size: 13px; }
.recovery-path { display: flex; gap: 8px; }
.recovery-path input { min-width: 0; flex: 1; }
.recovery-actions { display: flex; align-items: center; gap: 16px; flex-wrap: wrap; }
</style>
