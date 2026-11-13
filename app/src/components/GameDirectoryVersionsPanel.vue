<script setup lang="ts">
import type { DiscoveredGameVersion, GameDirectoryDiscovery } from '../types';

defineProps<{
  versions: DiscoveredGameVersion[];
  issues: GameDirectoryDiscovery['issues'];
  choices: Record<string, 'root' | 'version' | ''>;
  loading: boolean;
  busy: boolean;
  error: string;
}>();
const emit = defineEmits<{
  refresh: [];
  add: [version: DiscoveredGameVersion];
  choose: [version: string, choice: 'root' | 'version'];
}>();

function canAdd(version: DiscoveredGameVersion) {
  return version.loader !== 'unknown' && !!version.gameVersion;
}
</script>

<template>
  <div class="game-directory-versions">
    <div class="section-heading-row">
      <h2>已有游戏版本</h2>
      <button class="setting-action" :disabled="loading || busy" @click="emit('refresh')">重新识别</button>
    </div>
    <p class="muted-note">读取当前游戏目录中的版本。添加时只保存 NaCL 记录，保留原启动配置、语言和存档。</p>
    <p v-if="loading" class="muted-note" role="status">正在识别…</p>
    <div v-if="error" class="inline-error" role="alert">{{ error }}</div>
    <div v-if="!loading && !versions.length" class="data-empty">没有尚未添加的游戏版本</div>
    <div v-for="version in versions" :key="version.versionDirectory" class="discovered-version">
      <div class="discovered-version-copy">
        <strong>{{ version.versionDirectory }}</strong>
        <small>{{ version.gameVersion ?? '基础版本未确定' }} · {{ version.loader }}</small>
        <small v-if="!version.recommendedGameDirectory">隔离方式未确定。存档位于 .minecraft 时使用共享目录，位于版本文件夹时使用独立目录。</small>
        <small v-for="issue in version.issues" :key="issue">{{ issue }}</small>
      </div>
      <select :value="choices[version.versionDirectory] ?? ''" :aria-label="`${version.versionDirectory} 的游戏目录`" :disabled="busy"
        @change="emit('choose', version.versionDirectory, ($event.target as HTMLSelectElement).value as 'root' | 'version')">
        <option value="" disabled>请选择游戏目录</option>
        <option value="root">共享游戏目录</option>
        <option value="version">独立版本目录</option>
      </select>
      <button class="setting-action" :disabled="busy || !canAdd(version) || !choices[version.versionDirectory]" @click="emit('add', version)">添加</button>
    </div>
    <details v-if="issues.length" class="discovery-issues">
      <summary>{{ issues.length }} 个条目无法识别</summary>
      <p v-for="issue in issues" :key="`${issue.entry}:${issue.message}`">{{ issue.entry }}：{{ issue.message }}</p>
    </details>
  </div>
</template>
