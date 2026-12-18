import { computed, ref, watch } from "vue";
import type { invoke as invokeCommand } from "@tauri-apps/api/core";
import type {
  ContentKind, ContentProject, ContentSearchPage, ContentVersion,
  AppPaths, LauncherInstance, ManagedContent, WorldInfo,
} from "../types";

type Kind = Exclude<ContentKind, "modpack">;
type State = "idle" | "loading" | "ready" | "error";
export type InstanceLocation = Pick<AppPaths, "minecraftRoot" | "instancesDir"> | null;

export interface BrowserProps {
  location: InstanceLocation;
  open: boolean;
  instance: LauncherInstance;
  initialKind: Kind;
  worldName: string | null;
}

const kindLabels: Record<Kind, string> = {
  mod: "Mod", resourcepack: "资源包", shader: "光影包", datapack: "数据包",
};

export function useContentBrowser(
  props: Readonly<BrowserProps>,
  invoke: typeof invokeCommand,
  installed: (items: ManagedContent[]) => void,
  close: () => void,
) {
  const kind = ref<Kind>("mod");
  const query = ref("");
  const results = ref<ContentProject[]>([]);
  const totalHits = ref(0);
  const state = ref<State>("idle");
  const error = ref("");
  const selectedProject = ref<ContentProject | null>(null);
  const versions = ref<ContentVersion[]>([]);
  const selectedVersionId = ref("");
  const versionState = ref<State>("idle");
  const installState = ref<"idle" | "installing">("idle");
  const worlds = ref<WorldInfo[]>([]);
  const selectedWorld = ref("");
  const worldsLoading = ref(false);
  const selectedVersion = computed(() =>
    versions.value.find(item => item.id === selectedVersionId.value) ?? null);
  const requiredDependencies = computed(() =>
    selectedVersion.value?.dependencies.filter(item => item.dependencyType === "required") ?? []);
  let view = 0;
  let worldRequest = 0;

  function leaveProject() {
    ++view;
    selectedProject.value = null;
    versions.value = [];
    selectedVersionId.value = "";
    versionState.value = "idle";
    error.value = "";
  }

  async function search() {
    leaveProject();
    const request = view;
    state.value = "loading";
    results.value = [];
    totalHits.value = 0;
    try {
      const page = await invoke<ContentSearchPage>("search_content", {
        request: {
          query: query.value.trim(), kind: kind.value, gameVersion: props.instance.gameVersion,
          loader: props.instance.loader.kind, offset: 0, limit: 30,
        },
      });
      if (request !== view) return;
      results.value = page.hits;
      totalHits.value = page.totalHits;
      state.value = "ready";
    } catch (reason) {
      if (request !== view) return;
      state.value = "error";
      error.value = typeof reason === "string" ? reason : "无法搜索社区内容";
    }
  }

  async function loadWorlds() {
    const request = ++worldRequest;
    worlds.value = [];
    selectedWorld.value = "";
    worldsLoading.value = kind.value === "datapack";
    if (!worldsLoading.value) return;
    try {
      const list = await invoke<WorldInfo[]>("list_instance_worlds", {
        instanceId: props.instance.id, location: props.location,
      });
      if (request !== worldRequest) return;
      worlds.value = list;
      selectedWorld.value = list.find(world => world.name === props.worldName)?.name ?? list[0]?.name ?? "";
    } catch (reason) {
      if (request === worldRequest) error.value = typeof reason === "string" ? reason : "无法读取存档";
    } finally {
      if (request === worldRequest) worldsLoading.value = false;
    }
  }

  function selectKind(nextKind: Kind) {
    if (kind.value === nextKind) return;
    kind.value = nextKind;
    query.value = "";
    void loadWorlds();
    void search();
  }

  async function selectProject(project: ContentProject) {
    leaveProject();
    const request = view;
    selectedProject.value = project;
    versionState.value = "loading";
    try {
      const available = await invoke<ContentVersion[]>("list_content_versions", {
        projectId: project.projectId, gameVersion: props.instance.gameVersion,
        loader: props.instance.loader.kind, kind: kind.value,
      });
      if (request !== view) return;
      versions.value = available;
      selectedVersionId.value = available.find(item => item.versionType === "release")?.id
        ?? available[0]?.id ?? "";
      versionState.value = "ready";
    } catch (reason) {
      if (request !== view) return;
      versionState.value = "error";
      error.value = typeof reason === "string" ? reason : "无法读取项目版本";
    }
  }

  async function installSelected() {
    if (!selectedVersion.value || !selectedProject.value || installState.value === "installing") return;
    if (kind.value === "datapack" && !selectedWorld.value) return;
    const instanceId = props.instance.id;
    const location = props.location;
    const request = view;
    installState.value = "installing";
    error.value = "";
    try {
      const items = await invoke<ManagedContent[]>("install_content", {
        location,
        request: {
          instanceId, versionId: selectedVersion.value.id, kind: kind.value,
          worldName: kind.value === "datapack" ? selectedWorld.value : null,
        },
      });
      if (instanceId === props.instance.id && location === props.location) installed(items);
      if (request === view) close();
    } catch (reason) {
      if (request !== view) return;
      error.value = typeof reason === "string" ? reason : "内容安装失败";
    } finally {
      installState.value = "idle";
    }
  }

  watch(
    () => [props.open, props.instance.id, props.initialKind, props.location] as const,
    ([open], _, onCleanup) => {
      onCleanup(() => { ++view; ++worldRequest; });
      if (!open) return;
      kind.value = props.initialKind;
      query.value = "";
      void loadWorlds();
      void search();
    },
    { immediate: true },
  );

  return {
    kind, query, results, totalHits, state, error, selectedProject, versions,
    selectedVersionId, versionState, installState, worlds, selectedWorld, worldsLoading,
    selectedVersion, requiredDependencies, targetWorld: selectedWorld, kindLabels, leaveProject,
    search, selectKind, selectProject, installSelected,
  };
}
