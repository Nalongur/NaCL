import { ref, watch } from "vue";
import type { LoaderCatalog, LoaderKind } from "../types";

export function useLoaderCatalog(
  gameVersion: () => string | undefined,
  fetchCatalog: (loader: LoaderKind, version: string) => Promise<LoaderCatalog>,
) {
  const loader = ref<LoaderKind>("vanilla");
  const loaderVersion = ref("");
  const loaderCatalog = ref<LoaderCatalog | null>(null);
  const loaderState = ref<"loading" | "ready" | "error">("ready");
  const loaderError = ref("");

  watch([loader, gameVersion], async ([kind, version], _, onCleanup) => {
    let current = true;
    onCleanup(() => { current = false; });
    loaderVersion.value = "";
    loaderCatalog.value = null;
    loaderError.value = "";
    if (!version || kind === "vanilla") {
      loaderState.value = "ready";
      return;
    }
    loaderState.value = "loading";
    try {
      const catalog = await fetchCatalog(kind, version);
      if (!current) return;
      loaderCatalog.value = catalog;
      loaderVersion.value = catalog.versions.find(item => item.recommended)?.version
        ?? catalog.versions.find(item => item.stable)?.version
        ?? catalog.versions[0]?.version ?? "";
      loaderState.value = "ready";
      if (!loaderVersion.value) loaderError.value = "该 Minecraft 版本没有可用的加载器版本";
    } catch (error) {
      if (!current) return;
      loaderState.value = "error";
      loaderError.value = typeof error === "string" ? error : "无法读取加载器版本";
    }
  }, { flush: "sync" });

  return { loader, loaderVersion, loaderCatalog, loaderState, loaderError };
}
