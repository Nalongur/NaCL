import { computed, onScopeDispose, ref, shallowRef } from "vue";
import type { MinecraftVersion, VersionCatalog } from "../types";

export function useVersionCatalog(
  showSnapshots: () => boolean,
  fetchCatalog: (forceRefresh: boolean) => Promise<VersionCatalog>,
) {
  const versionCatalog = shallowRef<VersionCatalog | null>(null);
  const versionState = ref<"idle" | "loading" | "ready" | "unavailable">("idle");
  const versionError = ref("");
  const versionSearch = ref("");
  let generation = 0;
  let disposed = false;

  const visibleVersions = computed(() => {
    const query = versionSearch.value.trim().toLowerCase();
    const snapshots = showSnapshots();
    const rows: MinecraftVersion[] = [];
    for (const version of versionCatalog.value?.versions ?? []) {
      if (version.type !== "release" && !(snapshots && version.type === "snapshot")) continue;
      if (query && !version.id.toLowerCase().includes(query)) continue;
      rows.push(version);
      if (rows.length === 80) break;
    }
    return rows;
  });

  function resetVersionCatalog() {
    generation++;
    versionCatalog.value = null;
    versionState.value = "idle";
    versionError.value = "";
  }

  onScopeDispose(() => {
    disposed = true;
    resetVersionCatalog();
  });

  async function loadVersionCatalog(forceRefresh: boolean) {
    if (disposed || versionState.value === "loading" || (!forceRefresh && versionCatalog.value)) return;
    const current = generation;
    versionState.value = "loading";
    versionError.value = "";
    try {
      const catalog = await fetchCatalog(forceRefresh);
      if (current !== generation) return;
      versionCatalog.value = catalog;
      versionState.value = "ready";
    } catch (error) {
      if (current !== generation) return;
      versionState.value = versionCatalog.value ? "ready" : "unavailable";
      versionError.value = typeof error === "string" && error ? error : "无法读取 Mojang 官方版本清单";
    }
  }

  return {
    versionCatalog, versionState, versionError, versionSearch, visibleVersions,
    loadVersionCatalog, resetVersionCatalog,
  };
}
