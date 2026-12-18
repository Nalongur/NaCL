<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { createAccounts } from "./modules/accounts";
import { createSettingsStore } from "./modules/settings";
import { createStorageController } from "./modules/storage";
import { createStorageRecovery } from "./modules/storageRecovery";
import { createLauncherEvents } from "./modules/launcherEvents";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { confirm, open } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import DownloadStrategyPanel from "./components/DownloadStrategyPanel.vue";
import ContentBrowserDrawer from "./components/ContentBrowserDrawer.vue";
import DeletedInstancesPanel from "./components/DeletedInstancesPanel.vue";
import FlatIcon, { type FlatIconName } from "./components/FlatIcon.vue";
import InstallInstanceDrawer from "./components/InstallInstanceDrawer.vue";
import InstanceContentPanel from "./components/InstanceContentPanel.vue";
import InstanceMaintenancePanel from "./components/InstanceMaintenancePanel.vue";
import InstanceSettingsDrawer from "./components/InstanceSettingsDrawer.vue";
import LogDetailDrawer from "./components/LogDetailDrawer.vue";
import ModpackInstallDrawer from "./components/ModpackInstallDrawer.vue";
import SettingsSectionPanel from "./components/SettingsSectionPanel.vue";
import GameDirectoryVersionsPanel from "./components/GameDirectoryVersionsPanel.vue";
import StorageRecoveryPanel from "./components/StorageRecoveryPanel.vue";
import brandIcon from "./assets/brand/nacl-icon.svg";
import type {
  DiagnosticReport,
  DownloadSettings,
  DiscoveredGameVersion,
  GameDirectoryDiscovery,
  InstallProgress,
  InstanceTab,
  JavaRuntime,
  LauncherInstance,
  LauncherSettings,
  LoaderKind,
  ContentKind,
  LogContent,
  LogFile,
  MinecraftVersion,
  MemoryReport,
  LaunchResult,
  GameExited,
  Page,
  SettingsSection,
  StorageReport,
  AppPaths,
  StoragePathSettings,
  StoragePathConfiguration,
  Theme,
  VersionCatalog,
} from "./types";

type ResizeDirection =
  | "East"
  | "North"
  | "NorthEast"
  | "NorthWest"
  | "South"
  | "SouthEast"
  | "SouthWest"
  | "West";

type DownloadSection = "versions" | "content" | "queue" | "strategy";
type LogSection = "launcher" | "game";
type HelpSection = "diagnostics" | "directories" | "about";

interface SettingRow {
  name: string;
  description: string;
  value: string;
  action: string;
  section: InstanceTab;
  behavior?: "editor" | "directory";
}

interface AppBootstrap {
  paths: AppPaths;
  storagePaths: StoragePathSettings;
  settings: LauncherSettings;
  downloadSettings: DownloadSettings;
  gameLanguages: Array<[string, string]>;
}

function initialTheme(): Theme {
  try {
    const stored = window.localStorage.getItem("nacl-theme");
    if (stored === "light" || stored === "dark") return stored;
  } catch {
    // The startup page already falls back to the operating-system preference.
  }
  return document.documentElement.dataset.theme === "light" ? "light" : "dark";
}

const currentPage = ref<Page>("home");
const currentTab = ref<InstanceTab>("overview");
const theme = ref<Theme>(initialTheme());
const javaRuntimes = ref<JavaRuntime[]>([]);
const javaDetectionState = ref<"loading" | "ready" | "unavailable">("loading");
const javaDownloadState = ref<"idle" | "downloading">("idle");
const javaError = ref("");
const memoryReport = ref<MemoryReport | null>(null);
const memoryState = ref<"loading" | "ready" | "unavailable">("loading");
const settingsBackendAvailable = ref(false);
const bootstrapError = ref("");
const applicationInitializing = ref(false);
const availableUpdate = ref<{ version: string; releaseUrl: string } | null>(null);
const updateCheckError = ref("");
const launcherStore = createSettingsStore<LauncherSettings>({
  schemaVersion: 1,
  theme: theme.value,
  selectedInstanceId: null,
  defaultPage: "home",
  rememberLastInstance: true,
  closeBehavior: "exit",
  checkUpdates: true,
  notifications: true,
  animationsEnabled: true,
  animationSpeed: "normal",
  interfaceDensity: "comfortable",
  useSmileyHeadings: true,
  autoDetectJava: true,
  preferredJavaPath: null,
  manageRuntimes: true,
  compatibilityWarnings: true,
  defaultMemoryMb: 4096,
  defaultGameLanguage: "zh_cn",
  defaultWindowWidth: 1280,
  defaultWindowHeight: 720,
  logLevel: "info",
  logRetentionDays: 14,
  autoDiagnostics: true,
}, settings => invoke<LauncherSettings>("update_settings", { settings }), () => settingsBackendAvailable.value);
const { settings: launcherSettings, error: settingsSaveError } = launcherStore;
const settingsSaveState = computed(() => launcherStore.saving.value ? "saving" : "idle");
const downloadStore = createSettingsStore<DownloadSettings>({
  schemaVersion: 1,
  concurrentDownloads: 4,
  connectionsPerDownload: 4,
  segmentedDownloadThresholdMib: 8,
  retryCount: 3,
  connectionTimeoutSeconds: 30,
  speedLimitKibPerSecond: 0,
  showSnapshots: false,
  verifyAfterDownload: true,
}, settings => invoke<DownloadSettings>("update_download_settings", { settings }), () => settingsBackendAvailable.value);
const { settings: downloadSettings, error: downloadSaveError } = downloadStore;
const downloadSaveState = computed(() => downloadStore.saving.value ? "saving" : "idle");
const gameLanguages = ref<Array<[string, string]>>([]);
const storageController = createStorageController(
  (settings, expected) => invoke<StoragePathConfiguration>("update_storage_paths", { settings, expected }),
  {
    canChange: () => settingsBackendAvailable.value && !applicationInitializing.value && installState.value === "idle"
      && launchState.value === "idle" && instanceSaveState.value === "idle" && !deletedInstancesBusy.value && !importingVersion.value,
    changed: async () => {
      selectedInstanceId.value = null;
      instanceEditorOpen.value = false;
      await Promise.all([loadInstances(), loadStorage(), loadDeletedInstances()]);
      versionCatalog.value = null;
      versionState.value = "idle";
      await loadGameDirectoryVersions();
    },
  },
);
const { paths: appPaths, settings: storagePaths, busy: storageBusy, error: storagePathError } = storageController;
const storageRecovery = createStorageRecovery({
  read: () => invoke<StoragePathConfiguration>("read_storage_path_configuration"),
  persist: (settings, expected) => invoke<StoragePathConfiguration>("update_storage_paths", { settings, expected }),
  restart: initializeApplication,
  canChange: () => !applicationInitializing.value && installState.value === "idle"
    && launchState.value === "idle" && instanceSaveState.value === "idle" && !deletedInstancesBusy.value && !importingVersion.value,
});
const { configuration: recoveryConfiguration, busy: recoveryBusy, error: recoveryError, saved: recoverySaved } = storageRecovery;
const instances = ref<LauncherInstance[]>([]);
const deletedInstances = ref<LauncherInstance[]>([]);
const deletedInstancesError = ref("");
const deletedInstancesBusy = ref(false);
const showDeletedInstances = ref(false);
const selectedInstanceId = ref<string | null>(null);
const instancesState = ref<"loading" | "ready" | "unavailable">("loading");
const gameDirectoryDiscovery = ref<GameDirectoryDiscovery | null>(null);
const discoveryState = ref<"idle" | "loading" | "ready" | "error">("idle");
const discoveryError = ref("");
const importingVersion = ref<string | null>(null);
const gameDirectoryChoices = ref<Record<string, "root" | "version" | "">>({});
let discoveryGeneration = 0;
const discoveredVersions = computed(() => (gameDirectoryDiscovery.value?.versions ?? [])
  .filter(version => !instances.value.some(instance => instance.versionDirectory?.toLowerCase() === version.versionDirectory.toLowerCase())));
const installPanelOpen = ref(false);
const modpackPanelOpen = ref(false);
const downloadContentBrowserOpen = ref(false);
const downloadContentKind = ref<Exclude<ContentKind, "modpack">>("mod");
const downloadContentInstanceId = ref("");
const installState = ref<"idle" | "installing" | "paused">("idle");
const installCancelledByUser = ref(false);
const installError = ref("");
const installProgress = ref<InstallProgress | null>(null);
const selectedVersion = ref<MinecraftVersion | null>(null);
const installTaskName = ref("");
const versionCatalog = ref<VersionCatalog | null>(null);
const versionState = ref<"idle" | "loading" | "ready" | "unavailable">("idle");
const versionError = ref("");
const versionSearch = ref("");
const downloadSection = ref<DownloadSection>("versions");
const instanceEditorOpen = ref(false);
const instanceEditorTab = ref<InstanceTab>("overview");
const instanceSaveState = ref<"idle" | "saving">("idle");
const instanceSaveError = ref("");
const instanceMenu = ref<{ instance: LauncherInstance; x: number; y: number } | null>(null);
const instanceMenuPanel = ref<HTMLDivElement | null>(null);
let instanceMenuTrigger: HTMLElement | null = null;
const settingsSection = ref<SettingsSection>("general");
const logs = ref<LogFile[]>([]);
const logsState = ref<"loading" | "ready" | "unavailable">("loading");
const logPanelOpen = ref(false);
const activeLog = ref<LogContent | null>(null);
const logReadState = ref<"idle" | "loading">("idle");
const logReadError = ref("");
const diagnostic = ref<DiagnosticReport | null>(null);
const diagnosticState = ref<"loading" | "ready" | "unavailable">("loading");
const copyState = ref<"idle" | "copied" | "error">("idle");
const storage = ref<StorageReport | null>(null);
const maintenanceState = ref<"idle" | "working" | "done" | "error">("idle");
const logSearch = ref("");
const logSection = ref<LogSection>("game");
const helpSection = ref<HelpSection>("diagnostics");
const accounts = createAccounts(invoke, confirm);
const {
  offlineProfile, offlineEditorOpen, offlineUsername, offlineProfileState, offlineProfileError,
  microsoftAccount, accountsReady, launchIdentity, microsoftLoginState, microsoftLoginError,
  activeMinecraftSkin, activeMinecraftCape, usingMicrosoftAccount, currentAccountName, currentAccountStatus,
  openOfflineEditor, closeOfflineEditor, connectMicrosoft, logoutMicrosoft,
  useOfflineAccount, useMicrosoftAccount, skinLayerStyle, saveOfflineProfile,
  loadAccounts,
} = accounts;
const launchState = ref<"idle" | "preparing" | "running">("idle");
const launchedInstanceId = ref<string | null>(null);
const launchError = ref("");
const failureLogSection = ref<LogSection>("launcher");
const launchWarning = ref("");
const lastLaunch = ref<(LaunchResult & { instanceName: string }) | null>(null);
const lastExitCode = ref<number | null>(null);
const requiredJavaMajor = computed(() => {
  const match = launchError.value.match(/Java\s+(\d+)/i);
  return match ? Number(match[1]) : null;
});
const railItems: Array<{ page: Page; icon: FlatIconName; label: string }> = [
  { page: "home", icon: "home", label: "首页" },
  { page: "instances", icon: "instances", label: "实例" },
  { page: "downloads", icon: "download", label: "下载" },
  { page: "logs", icon: "file", label: "日志" },
];

const tabs: Array<{ id: InstanceTab; label: string }> = [
  { id: "overview", label: "概览" },
  { id: "version", label: "游戏版本" },
  { id: "content", label: "模组与资源" },
  { id: "runtime", label: "Java 与 JVM" },
  { id: "display", label: "显示" },
  { id: "files", label: "文件" },
  { id: "advanced", label: "高级" },
];

const resizeHandles: Array<{
  direction: ResizeDirection;
  position: string;
}> = [
  { direction: "North", position: "north" },
  { direction: "NorthEast", position: "north-east" },
  { direction: "East", position: "east" },
  { direction: "SouthEast", position: "south-east" },
  { direction: "South", position: "south" },
  { direction: "SouthWest", position: "south-west" },
  { direction: "West", position: "west" },
  { direction: "NorthWest", position: "north-west" },
];

const settings: Record<InstanceTab, SettingRow[]> = {
  overview: [
    { name: "游戏版本", description: "该实例使用的 Minecraft 版本", value: "Minecraft 1.21 · 正式版", action: "检查", section: "version" },
    { name: "Java 运行环境", description: "启动前自动检查兼容性", value: "Java 21 · 64 位", action: "更改", section: "runtime" },
    { name: "内存分配", description: "仅应用于当前实例", value: "最小 1 GB · 最大 4 GB", action: "调整", section: "runtime" },
    { name: "文件状态", description: "客户端、资源和依赖库", value: "完整 · 上次检查于今天", action: "查看", section: "files" },
  ],
  version: [
    { name: "Minecraft 版本", description: "切换版本前会检查存档兼容风险", value: "1.21", action: "选择版本", section: "version" },
    { name: "版本频道", description: "控制版本选择器显示范围", value: "正式版", action: "更改", section: "version" },
  ],
  content: [],
  runtime: [
    { name: "Java 路径", description: "自动管理或使用自定义运行环境", value: "自动选择 · Java 21", action: "浏览", section: "runtime" },
    { name: "内存", description: "当前实例的 JVM 内存上限", value: "4 GB", action: "调整", section: "runtime" },
    { name: "JVM 参数", description: "高级用户可覆盖默认参数", value: "使用推荐参数", action: "编辑", section: "runtime" },
  ],
  display: [
    { name: "启动模式", description: "窗口、最大化或全屏", value: "窗口模式", action: "更改", section: "display" },
    { name: "窗口尺寸", description: "Minecraft 客户端初始尺寸", value: "1280 × 720", action: "调整", section: "display" },
  ],
  files: [
    { name: "实例目录", description: "存档、截图、资源包与配置", value: "instances\\survival", action: "打开目录", section: "files", behavior: "directory" },
    { name: "文件占用", description: "不包含共享资源和依赖库", value: "386 MB", action: "查看", section: "files" },
  ],
  advanced: [
    { name: "游戏参数", description: "在默认参数之后追加", value: "未设置", action: "编辑", section: "advanced" },
    { name: "调试模式", description: "记录更详细的启动信息", value: "关闭", action: "启用", section: "advanced" },
  ],
};

const primaryJava = computed(
  () =>
    javaRuntimes.value.find(
      (runtime) => runtime.path === launcherSettings.value.preferredJavaPath,
    ) ??
    javaRuntimes.value[0],
);
const selectedInstance = computed(
  () =>
    instances.value.find((instance) => instance.id === selectedInstanceId.value) ??
    instances.value[0] ??
    null,
);
const downloadContentInstance = computed(() =>
  instances.value.find((instance) => instance.id === downloadContentInstanceId.value)
    ?? selectedInstance.value
    ?? instances.value[0]
    ?? null,
);

function openDownloadContentBrowser(kind: Exclude<ContentKind, "modpack">) {
  if (!downloadContentInstance.value) return;
  downloadContentInstanceId.value = downloadContentInstance.value.id;
  downloadContentKind.value = kind;
  downloadContentBrowserOpen.value = true;
}

function instanceVersionLabel(instance: LauncherInstance) {
  if (instance.loader.kind === "vanilla") return instance.gameVersion;
  const loaderNames: Record<LoaderKind, string> = {
    vanilla: "原版",
    fabric: "Fabric",
    quilt: "Quilt",
    forge: "Forge",
    neoforge: "NeoForge",
  };
  return `${instance.gameVersion} · ${loaderNames[instance.loader.kind]}${instance.loader.version ? ` ${instance.loader.version}` : ""}`;
}
const visibleVersions = computed(() => {
  const query = versionSearch.value.trim().toLowerCase();
  return (versionCatalog.value?.versions ?? [])
    .filter((version) =>
      downloadSettings.value.showSnapshots
        ? version.type === "release" || version.type === "snapshot"
        : version.type === "release",
    )
    .filter((version) => !query || version.id.toLowerCase().includes(query))
    .slice(0, 80);
});
const visibleLogs = computed(() => {
  const query = logSearch.value.trim().toLowerCase();
  return logs.value
    .filter((log) =>
      logSection.value === "game"
        ? log.name.startsWith("game-")
        : !log.name.startsWith("game-"),
    )
    .filter((log) => !query || log.name.toLowerCase().includes(query));
});
const settingsSectionTitle = computed(
  () =>
    ({
      general: "常规",
      appearance: "外观",
      java: "Java",
      defaults: "新实例默认值",
      storage: "存储与维护",
      logs: "日志与诊断",
    })[settingsSection.value],
);
const installedInstances = computed(() =>
  [...instances.value]
    .filter((instance) => instance.installation.state === "ready")
    .sort(
      (left, right) =>
        (right.installation.installedEpochMs ?? 0) -
        (left.installation.installedEpochMs ?? 0),
    ),
);
const installProgressPercent = computed(() => {
  if (!installProgress.value?.totalFiles) return 0;
  return Math.min(
    100,
    Math.round(
      (installProgress.value.completedFiles /
        installProgress.value.totalFiles) *
        100,
    ),
  );
});
const downloadSectionTitle = computed(() => ({
  versions: "版本浏览",
  content: "社区内容",
  queue: "安装队列",
  strategy: "下载策略",
})[downloadSection.value]);
const downloadSectionSubtitle = computed(() => ({
  versions: "选择 Mojang 官方版本并创建独立实例",
  content: "为现有实例添加 Mod、资源包、光影包和数据包",
  queue: "查看进行中的任务与最近完成的安装",
  strategy: "只影响 Minecraft 文件下载，不属于全局设置",
})[downloadSection.value]);
const pageContext = computed(() => {
  const contexts: Record<
    Page,
    {
      title: string;
      label: string;
      items: Array<{ label: string; section: string }>;
    }
  > = {
    home: { title: "快速启动", label: "最近实例", items: [] },
    instances: { title: "实例", label: "全部实例", items: [] },
    downloads: {
      title: "下载",
      label: "Minecraft",
      items: [
        { label: "版本浏览", section: "versions" },
        { label: "社区内容", section: "content" },
        { label: "安装队列", section: "queue" },
        { label: "下载策略", section: "strategy" },
      ],
    },
    logs: {
      title: "日志",
      label: "本地记录",
      items: [
        { label: "启动器日志", section: "launcher" },
        { label: "游戏日志", section: "game" },
      ],
    },
    settings: {
      title: "全局设置",
      label: "NaCL",
      items: [
        { label: "常规", section: "general" },
        { label: "外观", section: "appearance" },
        { label: "Java", section: "java" },
        { label: "新实例默认值", section: "defaults" },
        { label: "存储与维护", section: "storage" },
        { label: "日志与诊断", section: "logs" },
      ],
    },
    help: {
      title: "帮助",
      label: "支持",
      items: [
        { label: "环境诊断", section: "diagnostics" },
        { label: "数据目录", section: "directories" },
        { label: "关于 NaCL", section: "about" },
      ],
    },
  };
  return contexts[currentPage.value];
});

const javaSummary = computed(() => {
  if (javaDetectionState.value === "loading") return "正在检测 Java…";
  if (javaDetectionState.value === "unavailable") return "桌面端检测";
  if (!primaryJava.value) return "未检测到 Java";

  const version = primaryJava.value.version
    ? `Java ${primaryJava.value.version}`
    : "Java";
  const architecture = formatArchitecture(primaryJava.value.architecture);
  return architecture ? `${version} · ${architecture}` : version;
});

const accountBusy = computed(() => !accountsReady.value || microsoftLoginState.value !== "idle" || offlineProfileState.value !== "idle");
const launchButtonText = computed(() => {
  if (!selectedInstance.value) return "添加实例";
  if (selectedInstance.value.installation.state !== "ready") return "安装不完整";
  if (launchState.value === "preparing") return "正在准备";
  if (
    launchState.value === "running" &&
    launchedInstanceId.value === selectedInstance.value.id
  ) {
    return "游戏运行中";
  }
  if (accountBusy.value) return "正在读取账号";
  if (launchIdentity.value?.mode === "microsoft") return "正版启动";
  return launchIdentity.value ? "离线启动" : "创建离线档案";
});

const launchButtonTitle = computed(() => {
  if (accountBusy.value) return "请等待账号准备完成";
  if (selectedInstance.value?.installation.state !== "ready") {
    return "请从下载页重新安装";
  }
  if (usingMicrosoftAccount.value) {
    return `以 ${microsoftAccount.value?.minecraftName ?? "Microsoft 账号"} 正版启动`;
  }
  if (!offlineProfile.value) return "连接 Microsoft 或创建本地离线档案后启动";
  return `以 ${offlineProfile.value.username} 离线启动`;
});

const visibleSettings = computed(() =>
  settings[currentTab.value].map((row) => {
    const instance = selectedInstance.value;
    if (row.name === "游戏版本" || row.name === "Minecraft 版本") {
      return {
        ...row,
        value: instance ? `Minecraft ${instance.gameVersion}` : "未选择实例",
      };
    }
    if (row.name === "Java 运行环境") {
      return { ...row, value: javaSummary.value };
    }
    if (row.name === "Java 路径") {
      return {
        ...row,
        value:
          instance?.java.mode === "custom"
            ? instance.java.path
            : primaryJava.value?.home ?? javaSummary.value,
      };
    }
    if (row.name === "内存分配" && instance) {
      return {
        ...row,
        value: `最小 ${instance.memory.minimumMb / 1024} GB · 最大 ${instance.memory.maximumMb / 1024} GB`,
      };
    }
    if (row.name === "内存" && instance) {
      return { ...row, value: `${instance.memory.maximumMb / 1024} GB` };
    }
    if (row.name === "实例目录" && instance) {
      return {
        ...row,
        value: instance.source === "external" && instance.gameDirectoryMode === "root"
          ? appPaths.value?.minecraftRoot ?? ".minecraft"
          : instance.versionDirectory
          ? `${appPaths.value?.minecraftRoot ?? ".minecraft"}\\versions\\${instance.versionDirectory}`
          : "待迁移",
      };
    }
    if (row.name === "启动模式" && instance) {
      const labels = {
        windowed: "窗口模式",
        maximized: "最大化",
        fullscreen: "全屏",
      };
      return { ...row, value: labels[instance.display.mode] };
    }
    if (row.name === "窗口尺寸" && instance) {
      return {
        ...row,
        value: `${instance.display.width} × ${instance.display.height}`,
      };
    }
    if (row.name === "JVM 参数" && instance) {
      return {
        ...row,
        value: instance.advanced.jvmArguments || "使用推荐参数",
      };
    }
    if (row.name === "游戏参数" && instance) {
      return {
        ...row,
        value: instance.advanced.gameArguments || "未设置",
      };
    }
    if (row.name === "调试模式" && instance) {
      return {
        ...row,
        value: instance.advanced.debugLogging ? "开启" : "关闭",
      };
    }
    if (row.name === "文件状态") {
      return {
        ...row,
        value: instance?.installation.state === "ready"
          ? instance.source === "external" ? "已登记 · 启动前检查依赖" : "已安装 · 启动前检查依赖"
          : "安装不完整",
        action: "查看",
      };
    }
    if (row.name === "文件占用") {
      return { ...row, value: "尚未计算", action: "打开目录" };
    }
    return row;
  }),
);

function formatArchitecture(architecture?: string) {
  if (!architecture) return "";

  const normalized = architecture.toLowerCase();
  if (normalized === "amd64" || normalized === "x86_64") return "x64";
  if (normalized === "aarch64" || normalized === "arm64") return "ARM64";
  if (normalized === "x86" || normalized === "i386") return "x86";
  return architecture;
}

function setPage(page: Page) {
  currentPage.value = page;
  if (page !== "instances") showDeletedInstances.value = false;
  if (page === "downloads") void loadVersionCatalog(false);
  if (page === "logs") void loadLogs();
  if (page === "settings") void loadStorage();
  if (page === "help") {
    void loadDiagnostics();
    void loadStorage();
  }
}

function selectInstance(instance: LauncherInstance, navigateToDetails = currentPage.value !== "home") {
  showDeletedInstances.value = false;
  selectedInstanceId.value = instance.id;
  if (launcherSettings.value.rememberLastInstance) {
    launcherSettings.value = { ...launcherSettings.value, selectedInstanceId: instance.id };
  }
  if (navigateToDetails) currentPage.value = "instances";
  void invoke("select_instance", { instanceId: instance.id }).catch(error => {
    settingsSaveError.value = typeof error === "string" ? error : "无法保存当前实例选择";
  });
}

async function showInstanceMenu(event: MouseEvent | KeyboardEvent, instance: LauncherInstance) {
  const trigger = event.currentTarget;
  if (!(trigger instanceof HTMLElement)) return;
  const bounds = trigger.getBoundingClientRect();
  const fromPointer = event instanceof MouseEvent && (event.clientX !== 0 || event.clientY !== 0);
  const menu = {
    instance,
    x: fromPointer ? event.clientX : bounds.left,
    y: fromPointer ? event.clientY : bounds.bottom,
  };
  instanceMenuTrigger = trigger;
  instanceMenu.value = menu;
  await nextTick();
  const panel = instanceMenuPanel.value;
  if (!panel || instanceMenu.value?.instance.id !== instance.id || instanceMenuTrigger !== trigger) return;
  const size = panel.getBoundingClientRect();
  instanceMenu.value.x = Math.max(4, Math.min(menu.x, window.innerWidth - size.width - 4));
  instanceMenu.value.y = Math.max(4, Math.min(menu.y, window.innerHeight - size.height - 4));
  panel.querySelector<HTMLButtonElement>("button:not(:disabled)")?.focus();
}

function closeInstanceMenu(restoreFocus = false) {
  instanceMenu.value = null;
  if (restoreFocus) instanceMenuTrigger?.focus();
  instanceMenuTrigger = null;
}

function runInstanceMenuAction(action: "launch" | "settings" | "directory" | "duplicate") {
  const instance = instanceMenu.value?.instance;
  closeInstanceMenu(true);
  if (!instance) return;
  if (action === "directory") {
    void openDirectory("instance", instance.id);
    return;
  }
  selectInstance(instance, action !== "launch");
  if (action === "launch") void startSelectedGame();
  if (action === "settings") openInstanceEditor();
  if (action === "duplicate") void duplicateSelectedInstance();
}

function beginAddInstance() {
  showDeletedInstances.value = false;
  setPage("downloads");
  downloadSection.value = "versions";
  selectedVersion.value = null;
  versionSearch.value = "";
}

async function startSelectedGame() {
  const instance = selectedInstance.value;
  if (!instance || instance.installation.state !== "ready") return;
  if (accountBusy.value || launchState.value !== "idle") return;
  const identity = launchIdentity.value;
  if (!identity) {
    openOfflineEditor();
    return;
  }

  launchState.value = "preparing";
  launchedInstanceId.value = instance.id;
  launchError.value = "";
  failureLogSection.value = "launcher";
  launchWarning.value = "";
  const stillSelected = () => !disposed && selectedInstance.value === instance;
  function cancelLaunch() {
    launchState.value = "idle";
    launchedInstanceId.value = null;
    launchWarning.value = disposed ? "" : "已取消本次启动，请确认当前实例后重新启动";
  }
  try {
    // Optional warnings never replace the definitive launch validation or failure handling.
    const warnings = await invoke<string[]>("launch_preflight", { instanceId: instance.id }).catch(() => {
      launchWarning.value = "兼容性预检未完成，将继续执行启动校验";
      return [];
    });
    if (!stillSelected()) return cancelLaunch();
    if (launcherSettings.value.compatibilityWarnings && warnings.length
      && !await confirm(`${warnings.join("\n")}\n仍要启动游戏？`)) {
      launchState.value = "idle";
      launchedInstanceId.value = null;
      return;
    }
    if (!stillSelected()) return cancelLaunch();
    if (identity !== launchIdentity.value) throw "启动账号已变更，请确认后重新启动";
    const result = await invoke<LaunchResult>("launch_game", {
      request: {
        instanceId: instance.id,
        account: identity.mode,
      },
    });
    if (disposed) return;
    lastLaunch.value = { ...result, instanceName: instance.name };
    lastExitCode.value = null;
    if (
      launchState.value === "preparing" &&
      launchedInstanceId.value === instance.id
    ) {
      launchState.value = "running";
      void reconcileGameState();
    }
    void loadLogs();
  } catch (error) {
    if (disposed) return;
    launchState.value = "idle";
    launchedInstanceId.value = null;
    launchError.value = typeof error === "string" ? error : "启动游戏失败";
    void loadLogs();
  }
}

async function openFailureLogs() {
  logSection.value = failureLogSection.value;
  logSearch.value = "";
  currentPage.value = "logs";
  await loadLogs();
}

function openInstallPanel(version: MinecraftVersion) {
  if (installState.value !== "idle") {
    installPanelOpen.value = true;
    return;
  }
  selectedVersion.value = version;
  installError.value = "";
  installProgress.value = null;
  installState.value = "idle";
  installCancelledByUser.value = false;
  installPanelOpen.value = true;
}

function openInstanceEditor(tab: InstanceTab = currentTab.value) {
  if (!selectedInstance.value) return;
  instanceSaveError.value = "";
  instanceSaveState.value = "idle";
  instanceEditorTab.value = tab;
  instanceEditorOpen.value = true;
}

function closeInstanceEditor() {
  if (instanceSaveState.value === "saving") return;
  instanceEditorOpen.value = false;
  instanceSaveError.value = "";
}

async function saveInstance(instance: LauncherInstance) {
  instanceSaveState.value = "saving";
  instanceSaveError.value = "";
  try {
    const updated = await invoke<LauncherInstance>("update_instance", { instance });
    instances.value = instances.value
      .map((candidate) => (candidate.id === updated.id ? updated : candidate))
      .sort((left, right) => left.name.localeCompare(right.name, "zh-CN"));
    instanceEditorOpen.value = false;
  } catch (error) {
    instanceSaveError.value =
      typeof error === "string" ? error : "保存实例设置失败";
  } finally {
    instanceSaveState.value = "idle";
  }
}

function handleSettingAction(row: SettingRow) {
  if (row.behavior === "directory") {
    void openDirectory("instance");
    return;
  }
  openInstanceEditor(row.section);
}

function applyGameExit(result: GameExited) {
  const launch = lastLaunch.value;
  if (disposed || launchState.value !== "running" || !launch
    || result.instanceId !== launch.instanceId || result.processId !== launch.processId
    || result.startedEpochMs !== launch.startedEpochMs) return;
  launchState.value = "idle";
  launchedInstanceId.value = null;
  lastExitCode.value = result.exitCode;
  if (result.exitCode !== 0) {
    failureLogSection.value = "game";
    launchError.value = result.exitCode === null
      ? "游戏进程已结束，未返回退出码"
      : `游戏异常退出（代码 ${result.exitCode}），请查看游戏日志`;
  }
  void loadLogs();
}

async function reconcileGameState() {
  const instanceId = launchedInstanceId.value;
  if (!instanceId || launchState.value !== "running") return;
  try {
    const exit = await invoke<GameExited | null>("game_exit_result", { instanceId });
    if (exit) applyGameExit(exit);
  } catch {
    // The exit event remains the primary signal; polling only repairs missed events.
  }
}

function activeContextSection() {
  if (currentPage.value === "downloads") return downloadSection.value;
  if (currentPage.value === "settings") return settingsSection.value;
  if (currentPage.value === "logs") return logSection.value;
  if (currentPage.value === "help") return helpSection.value;
  return "";
}

function selectContextSection(section: string) {
  if (currentPage.value === "downloads") {
    downloadSection.value = section as DownloadSection;
  } else if (currentPage.value === "settings") {
    settingsSection.value = section as SettingsSection;
    settingsSaveError.value = "";
  } else if (currentPage.value === "logs") {
    logSection.value = section as LogSection;
  } else if (currentPage.value === "help") {
    helpSection.value = section as HelpSection;
  }
}

async function updateLauncherSettings(settings: LauncherSettings) {
  const scanWasEnabled = launcherSettings.value.autoDetectJava;
  if (await launcherStore.save(settings)) {
    theme.value = launcherSettings.value.theme;
    if (scanWasEnabled !== launcherSettings.value.autoDetectJava) void loadJavaRuntimes(true);
  }
}

async function updateDownloadSettings(settings: DownloadSettings) {
  await downloadStore.save(settings);
}

async function loadLogs() {
  logsState.value = "loading";
  try {
    logs.value = await invoke<LogFile[]>("list_logs");
    logsState.value = "ready";
  } catch {
    logsState.value = "unavailable";
  }
}

async function openLog(log: LogFile) {
  logPanelOpen.value = true;
  logReadState.value = "loading";
  logReadError.value = "";
  activeLog.value = null;
  try {
    activeLog.value = await invoke<LogContent>("read_log", { name: log.name });
  } catch (error) {
    logReadError.value = typeof error === "string" ? error : "读取日志失败";
  } finally {
    logReadState.value = "idle";
  }
}

function formatFileSize(bytes: number) {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function formatTransferRate(bytesPerSecond: number) {
  return `${formatFileSize(bytesPerSecond)}/s`;
}

function formatTimestamp(epochMs: number) {
  if (!epochMs) return "时间未知";
  return new Intl.DateTimeFormat("zh-CN", {
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
  }).format(new Date(epochMs));
}

function versionInstallCount(versionId: string) {
  return instances.value.filter(
    (instance) =>
      instance.gameVersion === versionId &&
      instance.installation.state === "ready",
  ).length;
}

function closeLogPanel() {
  logPanelOpen.value = false;
  activeLog.value = null;
  logReadError.value = "";
}

async function deleteActiveLog() {
  const log = activeLog.value;
  if (!log || !await confirm(`删除日志“${log.name}”？`)) return;
  try {
    await invoke("delete_log", { name: log.name });
    closeLogPanel();
    await loadLogs();
  } catch (error) {
    logReadError.value = typeof error === "string" ? error : "删除日志失败";
  }
}

async function clearOldLogs() {
  maintenanceState.value = "working";
  try {
    await invoke("clear_old_logs", {
      retentionDays: launcherSettings.value.logRetentionDays,
    });
    await loadLogs();
    maintenanceState.value = "done";
  } catch {
    maintenanceState.value = "error";
  }
}

async function loadDiagnostics() {
  diagnosticState.value = "loading";
  try {
    diagnostic.value = await invoke<DiagnosticReport>("diagnostics");
    diagnosticState.value = "ready";
  } catch {
    diagnosticState.value = "unavailable";
  }
}

async function loadStorage() {
  try {
    storage.value = await invoke<StorageReport>("storage_report");
  } catch {
    storage.value = null;
  }
}

async function cleanTemporaryDownloads() {
  maintenanceState.value = "working";
  try {
    await invoke<number>("clean_temporary_downloads");
    await loadStorage();
    maintenanceState.value = "done";
  } catch {
    maintenanceState.value = "error";
  }
}

async function openDirectory(
  target: "data" | "logs" | "cache" | "downloads" | "instances" | "instance",
  instanceId = selectedInstance.value?.id ?? null,
) {
  try {
    await invoke("open_directory", {
      target,
      instanceId: target === "instance" ? instanceId : null,
    });
  } catch {
    // The visible page already exposes the path for manual access.
  }
}

async function browseStorageDirectory(target: "instances" | "cache") {
  try {
    const selected = await open({
      multiple: false,
      directory: true,
      title: target === "instances" ? "选择 .minecraft 游戏根目录" : "选择共享缓存保存目录",
      defaultPath: target === "instances" ? appPaths.value?.minecraftRoot : appPaths.value?.cacheDir,
    });
    if (!selected) return;
    if (target === "instances") await storageController.addGameDirectory(selected);
    else await storageController.setCacheDirectory(selected);
  } catch (error) {
    storagePathError.value = typeof error === "string" ? error : "无法选择存储目录";
  }
}

async function resetStorageDirectory(target: "instances" | "cache") {
  if (target === "cache") await storageController.setCacheDirectory(null);
}

async function loadGameDirectoryVersions() {
  const generation = ++discoveryGeneration;
  discoveryState.value = "loading";
  discoveryError.value = "";
  gameDirectoryDiscovery.value = null;
  try {
    const report = await invoke<GameDirectoryDiscovery>("discover_game_versions");
    if (disposed || generation !== discoveryGeneration) return;
    gameDirectoryDiscovery.value = report;
    gameDirectoryChoices.value = Object.fromEntries(report.versions.map(version =>
      [version.versionDirectory, version.recommendedGameDirectory ?? ""]));
    discoveryState.value = "ready";
  } catch (error) {
    if (disposed || generation !== discoveryGeneration) return;
    discoveryError.value = typeof error === "string" ? error : "无法识别游戏目录中的版本";
    discoveryState.value = "error";
  }
}

async function addDiscoveredVersion(version: DiscoveredGameVersion) {
  if (importingVersion.value || storageBusy.value) return;
  const choice = gameDirectoryChoices.value[version.versionDirectory];
  if (!choice) { discoveryError.value = "请先选择该版本的游戏目录"; return; }
  const generation = discoveryGeneration;
  importingVersion.value = version.versionDirectory;
  discoveryError.value = "";
  try {
    const instance = await invoke<LauncherInstance>("import_game_version", {
      gameRoot: appPaths.value?.minecraftRoot,
      versionDirectory: version.versionDirectory,
      gameDirectoryChoice: choice,
    });
    if (disposed || generation !== discoveryGeneration) return;
    instances.value = [...instances.value.filter(item => item.id !== instance.id), instance]
      .sort((a, b) => a.name.localeCompare(b.name, "zh-CN"));
    selectInstance(instance, false);
  } catch (error) {
    if (!disposed) discoveryError.value = typeof error === "string" ? error : "添加已有版本失败";
  } finally {
    if (!disposed) importingVersion.value = null;
  }
}

async function copyDiagnostics() {
  if (!diagnostic.value) return;
  const report = [
    `NaCL ${diagnostic.value.appVersion}`,
    `${diagnostic.value.operatingSystem} ${diagnostic.value.architecture}`,
    `Java: ${diagnostic.value.javaRuntimeCount}`,
    `实例: ${diagnostic.value.instanceCount}`,
    `配置: ${diagnostic.value.roamingDataPath}`,
    `缓存: ${diagnostic.value.localDataPath}`,
  ].join("\n");
  try {
    await navigator.clipboard.writeText(report);
    copyState.value = "copied";
  } catch {
    copyState.value = "error";
  }
}

function closeInstallPanel() {
  installPanelOpen.value = false;
  if (installState.value === "idle") installError.value = "";
}

async function loadVersionCatalog(forceRefresh: boolean) {
  if (versionState.value === "loading") return;
  if (!forceRefresh && versionCatalog.value) return;
  versionState.value = "loading";
  versionError.value = "";
  try {
    versionCatalog.value = await invoke<VersionCatalog>("load_version_catalog", {
      forceRefresh,
    });
    versionState.value = "ready";
  } catch (error) {
    versionState.value = "unavailable";
    versionError.value =
      typeof error === "string" ? error : "无法读取 Mojang 官方版本清单";
  }
}

async function installSelectedVersion(request: {
  name: string;
  versionId: string;
  loader: LoaderKind;
  loaderVersion: string | null;
}) {
  const expectedGameRoot = appPaths.value?.minecraftRoot;
  if (!expectedGameRoot) {
    installError.value = "尚未读取游戏目录，请重新打开启动器后重试";
    return;
  }
  const backendState = await invoke<string>("get_install_status").catch(() => "idle");
  if (backendState !== "idle") {
    installState.value = backendState === "paused" ? "paused" : "installing";
    installError.value = "已有安装任务正在运行，请先完成或取消当前任务";
    return;
  }
  installState.value = "installing";
  installTaskName.value = `Minecraft ${request.versionId}`;
  installCancelledByUser.value = false;
  installError.value = "";
  installProgress.value = null;
  try {
    const created = await invoke<LauncherInstance>("install_instance", {
      expectedGameRoot, request,
    });
    instances.value = [...instances.value, created].sort((left, right) =>
      left.name.localeCompare(right.name, "zh-CN"),
    );
    selectedInstanceId.value = created.id;
    launcherSettings.value = { ...launcherSettings.value, selectedInstanceId: launcherSettings.value.rememberLastInstance ? created.id : null };
    const showCreatedInstance = installPanelOpen.value;
    installPanelOpen.value = false;
    if (showCreatedInstance) currentPage.value = "instances";
  } catch (error) {
    installError.value = installCancelledByUser.value
      ? ""
      : typeof error === "string"
        ? error
        : "安装失败，请检查网络后重试";
  } finally {
    installState.value = "idle";
  }
}

async function installModpack(request: {
  name: string;
  versionId: string | null;
  localPath: string | null;
}) {
  const expectedGameRoot = appPaths.value?.minecraftRoot;
  if (!expectedGameRoot) {
    installError.value = "尚未读取游戏目录，请重新打开启动器后重试";
    return;
  }
  const backendState = await invoke<string>("get_install_status").catch(() => "idle");
  if (backendState !== "idle") {
    installState.value = backendState === "paused" ? "paused" : "installing";
    installError.value = "已有安装任务正在运行，请先完成或取消当前任务";
    return;
  }
  installState.value = "installing";
  installTaskName.value = request.name;
  installCancelledByUser.value = false;
  installError.value = "";
  installProgress.value = null;
  try {
    const created = await invoke<LauncherInstance>("install_modpack", { expectedGameRoot, request });
    instances.value = [...instances.value, created].sort((left, right) => left.name.localeCompare(right.name, "zh-CN"));
    selectedInstanceId.value = created.id;
    launcherSettings.value = { ...launcherSettings.value, selectedInstanceId: launcherSettings.value.rememberLastInstance ? created.id : null };
    modpackPanelOpen.value = false;
    currentPage.value = "instances";
    currentTab.value = "content";
  } catch (error) {
    installError.value = installCancelledByUser.value
      ? ""
      : typeof error === "string" ? error : "整合包安装失败";
  } finally {
    installState.value = "idle";
  }
}

async function pauseInstall() {
  try {
    await invoke("pause_install");
    installState.value = "paused";
  } catch (error) {
    installError.value = typeof error === "string" ? error : "暂停失败";
  }
}

async function resumeInstall() {
  try {
    await invoke("resume_install");
    installState.value = "installing";
  } catch (error) {
    installError.value = typeof error === "string" ? error : "继续安装失败";
  }
}

async function cancelInstall() {
  if (!await confirm("取消当前安装？已完成并校验的共享文件会保留，之后可复用。")) return;
  try {
    installCancelledByUser.value = true;
    await invoke("cancel_install");
  } catch (error) {
    installCancelledByUser.value = false;
    installError.value = typeof error === "string" ? error : "取消失败";
  }
}

async function changeInstanceLayout(rollback: boolean) {
  const instance = selectedInstance.value;
  if (!instance || instanceSaveState.value === "saving") return;
  const message = rollback
    ? "请先退出 PCL 和 NaCL 中正在运行的该实例。回退会把当前游戏数据带回旧布局，PCL 中的副本将独立保存。继续？"
    : `将“${instance.name}”迁移到 ${appPaths.value?.minecraftRoot ?? ".minecraft"}？旧游戏目录会作为备份保留。`;
  if (!await confirm(message)) return;
  instanceSaveState.value = "saving";
  instanceSaveError.value = "";
  try {
    const updated = await invoke<LauncherInstance>("change_instance_layout", {
      instanceId: instance.id,
      rollback,
    });
    instances.value = instances.value.map((item) => item.id === updated.id ? updated : item);
  } catch (error) {
    instanceSaveError.value = String(error);
  } finally {
    instanceSaveState.value = "idle";
  }
}

async function duplicateSelectedInstance() {
  if (!selectedInstance.value) return;
  instanceSaveState.value = "saving";
  try {
    const duplicate = await invoke<LauncherInstance>("duplicate_instance", {
      instanceId: selectedInstance.value.id,
    });
    instances.value = [...instances.value, duplicate].sort((left, right) =>
      left.name.localeCompare(right.name, "zh-CN"),
    );
    selectedInstanceId.value = duplicate.id;
  } catch (error) {
    instanceSaveError.value = typeof error === "string" ? error : "复制实例失败";
  } finally {
    instanceSaveState.value = "idle";
  }
}

async function deleteSelectedInstance() {
  const instance = selectedInstance.value;
  if (!instance || instanceSaveState.value === "saving") return;
  instanceSaveError.value = "";
  if (launchState.value !== "idle" && launchedInstanceId.value === instance.id) {
    instanceSaveError.value = "游戏正在运行，无法移动此实例到回收区";
    return;
  }
  if (!await confirm(instance.source === "external"
    ? `移除“${instance.name}”的 NaCL 记录？原版本文件、存档和 PCL 配置会保留。`
    : `将实例“${instance.name}”及其存档移到回收区？共享目录中的 PCL 版本也会移出。`)) return;
  instanceSaveState.value = "saving";
  try {
    const settings = await invoke<LauncherSettings>("delete_instance", {
      instanceId: instance.id,
    });
    instances.value = instances.value.filter((candidate) => candidate.id !== instance.id);
    launcherSettings.value = settings;
    selectedInstanceId.value = settings.rememberLastInstance ? settings.selectedInstanceId : instances.value[0]?.id ?? null;
    deletedInstances.value = [...deletedInstances.value, instance].sort((left, right) =>
      left.name.localeCompare(right.name, "zh-CN"),
    );
    showDeletedInstances.value = true;
  } catch (error) {
    instanceSaveError.value = typeof error === "string" ? error : "删除实例失败";
  } finally {
    instanceSaveState.value = "idle";
  }
}

async function restoreDeletedInstance(instanceId: string) {
  if (deletedInstancesBusy.value) return;
  deletedInstancesBusy.value = true;
  deletedInstancesError.value = "";
  try {
    const instance = await invoke<LauncherInstance>("restore_instance", { instanceId });
    deletedInstances.value = deletedInstances.value.filter((item) => item.id !== instanceId);
    instances.value = [...instances.value, instance].sort((left, right) =>
      left.name.localeCompare(right.name, "zh-CN"),
    );
    selectedInstanceId.value = instanceId;
    showDeletedInstances.value = false;
    instanceSaveError.value = "";
    try {
      launcherSettings.value = await invoke<LauncherSettings>("select_instance", { instanceId });
    } catch (error) {
      instanceSaveError.value = `实例已恢复，但无法保存当前选择：${String(error)}`;
    }
  } catch (error) {
    deletedInstancesError.value = typeof error === "string" ? error : "恢复实例失败";
  } finally {
    deletedInstancesBusy.value = false;
  }
}

async function permanentlyDeleteInstance(instanceId: string) {
  const instance = deletedInstances.value.find((item) => item.id === instanceId);
  if (!instance || deletedInstancesBusy.value) return;
  if (!await confirm(instance.source === "external"
    ? `彻底删除“${instance.name}”的 NaCL 记录？原游戏文件和存档不会删除。此记录操作无法撤销。`
    : `彻底删除“${instance.name}”及其存档？此操作无法撤销。`)) return;
  deletedInstancesBusy.value = true;
  deletedInstancesError.value = "";
  try {
    await invoke("permanently_delete_instance", { instanceId });
    deletedInstances.value = deletedInstances.value.filter((item) => item.id !== instanceId);
  } catch (error) {
    deletedInstancesError.value = typeof error === "string" ? error : "彻底删除实例失败";
  } finally {
    deletedInstancesBusy.value = false;
  }
}

function handleGlobalKeydown(event: KeyboardEvent) {
  if (event.key !== "Escape") return;
  if (installPanelOpen.value) {
    closeInstallPanel();
  } else if (downloadContentBrowserOpen.value) {
    downloadContentBrowserOpen.value = false;
  } else if (modpackPanelOpen.value && installState.value === "idle") {
    modpackPanelOpen.value = false;
  } else if (offlineEditorOpen.value) {
    closeOfflineEditor();
  } else if (instanceEditorOpen.value) {
    closeInstanceEditor();
  } else if (logPanelOpen.value) {
    closeLogPanel();
  }
}

function toggleTheme() {
  void updateLauncherSettings({
    ...launcherSettings.value,
    theme: theme.value === "dark" ? "light" : "dark",
  });
}

async function runWindowAction(action: "minimize" | "maximize" | "close") {
  try {
    const appWindow = getCurrentWindow();
    if (action === "minimize") await appWindow.minimize();
    if (action === "maximize") await appWindow.toggleMaximize();
    if (action === "close") await appWindow.close();
  } catch {
    // Browser preview has no native Tauri window.
  }
}

async function startWindowResize(
  direction: ResizeDirection,
  event: MouseEvent,
) {
  if (event.button !== 0) return;
  event.preventDefault();
  event.stopPropagation();

  try {
    await getCurrentWindow().startResizeDragging(direction);
  } catch {
    // Browser preview has no native Tauri window.
  }
}

let javaScanGeneration = 0;
async function loadJavaRuntimes(configured = false) {
  const generation = ++javaScanGeneration;
  javaDetectionState.value = "loading";
  javaError.value = "";
  try {
    const runtimes = await invoke<JavaRuntime[]>("detect_java_runtimes", { configured });
    if (disposed || generation !== javaScanGeneration) return;
    javaRuntimes.value = runtimes;
    javaDetectionState.value = "ready";
  } catch (error) {
    if (disposed || generation !== javaScanGeneration) return;
    javaDetectionState.value = "unavailable";
    javaError.value =
      typeof error === "string" ? error : "Java 检测暂不可用";
  }
}

async function browseJavaRuntime() {
  javaError.value = "";
  try {
    const selected = await open({
      multiple: false,
      directory: false,
      title: "选择 java.exe",
      filters: [{ name: "Java 运行程序", extensions: ["exe"] }],
    });
    if (!selected) return;
    const runtime = await invoke<JavaRuntime>("inspect_java_runtime", {
      path: selected,
    });
    javaRuntimes.value = [
      runtime,
      ...javaRuntimes.value.filter(
        (candidate) => candidate.path !== runtime.path,
      ),
    ];
    await updateLauncherSettings({
      ...launcherSettings.value,
      preferredJavaPath: runtime.path,
    });
  } catch (error) {
    javaError.value =
      typeof error === "string" ? error : "无法使用所选 Java";
  }
}

async function installManagedJava(majorVersion: number) {
  if (!launcherSettings.value.manageRuntimes || javaDownloadState.value !== "idle") {
    javaError.value = "请先在全局设置中启用管理独立运行环境";
    return;
  }
  javaDownloadState.value = "downloading";
  javaError.value = "";
  try {
    const runtime = await invoke<JavaRuntime>("install_managed_java", {
      majorVersion,
    });
    javaRuntimes.value = [runtime, ...javaRuntimes.value.filter(candidate => candidate.path !== runtime.path)];
    await updateLauncherSettings({
      ...launcherSettings.value,
      preferredJavaPath: runtime.path,
    });
    if (requiredJavaMajor.value === majorVersion) launchError.value = "";
  } catch (error) {
    javaError.value =
      typeof error === "string" ? error : `Java ${majorVersion} 下载失败`;
    if (requiredJavaMajor.value === majorVersion) {
      launchError.value = `Java ${majorVersion} 下载失败：${javaError.value}`;
    }
  } finally {
    javaDownloadState.value = "idle";
  }
}

async function loadMemoryReport() {
  memoryState.value = "loading";
  try {
    memoryReport.value = await invoke<MemoryReport>("memory_report");
    memoryState.value = "ready";
  } catch {
    memoryReport.value = null;
    memoryState.value = "unavailable";
  }
}

async function loadAppBootstrap(): Promise<boolean> {
  try {
    const bootstrap = await invoke<AppBootstrap>("bootstrap_app");
    if (disposed) return false;
    launcherSettings.value = bootstrap.settings;
    downloadSettings.value = bootstrap.downloadSettings;
    storageController.hydrate({ paths: bootstrap.paths, storagePaths: bootstrap.storagePaths });
    gameLanguages.value = bootstrap.gameLanguages;
    theme.value = bootstrap.settings.theme;
    selectedInstanceId.value = bootstrap.settings.rememberLastInstance ? bootstrap.settings.selectedInstanceId : null;
    setPage(["home", "instances", "downloads"].includes(bootstrap.settings.defaultPage) ? bootstrap.settings.defaultPage : "home");
    settingsBackendAvailable.value = true;
    bootstrapError.value = "";
    return true;
  } catch (error) {
    settingsBackendAvailable.value = false;
    bootstrapError.value = `${typeof error === "string" ? error : "读取配置失败"}。普通设置写入已禁用，原文件保留。可检查下方存储目录，或修复配置后重新读取。`;
    return false;
  }
}

async function initializeApplication(): Promise<boolean> {
  if (disposed || applicationInitializing.value) return false;
  applicationInitializing.value = true;
  try {
    if (!await loadAppBootstrap()) {
      instancesState.value = "unavailable";
      javaDetectionState.value = "unavailable";
      if (!disposed) await storageRecovery.load();
      return false;
    }
    if (disposed) return false;
    await syncInstallStatus();
    if (disposed) return false;
    await loadInstances();
    if (disposed) return false;
    await loadDeletedInstances();
    if (disposed) return false;
    await loadAccounts();
    if (disposed) return false;
    await Promise.all([loadStorage(), loadGameDirectoryVersions()]);
    if (disposed) return false;
    void checkLauncherUpdates();
    void loadJavaRuntimes(true);
    return true;
  } finally {
    applicationInitializing.value = false;
  }
}

async function checkLauncherUpdates() {
  if (!settingsBackendAvailable.value || !launcherSettings.value.checkUpdates) return;
  try {
    const update = await invoke<{ version: string; releaseUrl: string } | null>("check_launcher_updates");
    if (disposed || !launcherSettings.value.checkUpdates || !update) return;
    availableUpdate.value = update;
    await nextTick();
    if (disposed || !launcherSettings.value.checkUpdates) return;
    await invoke("acknowledge_launcher_update", { version: update.version });
  } catch {
    updateCheckError.value = "自动更新检查未完成，下次启动时重试";
  }
}

async function openUpdateRelease() {
  try {
    await openUrl("https://github.com/Nalongur/NaCL/releases/latest");
  } catch {
    updateCheckError.value = "无法打开发布页，请稍后重试";
  }
}

async function loadInstances() {
  instancesState.value = "loading";
  try {
    instances.value = await invoke<LauncherInstance[]>("list_instances");
    if (
      !selectedInstanceId.value ||
      !instances.value.some((instance) => instance.id === selectedInstanceId.value)
    ) {
      selectedInstanceId.value = instances.value[0]?.id ?? null;
    }
    instancesState.value = "ready";
  } catch {
    instancesState.value = "unavailable";
  }
}

async function loadDeletedInstances() {
  try {
    deletedInstances.value = await invoke<LauncherInstance[]>("list_deleted_instances");
    deletedInstancesError.value = "";
  } catch (error) {
    deletedInstancesError.value = typeof error === "string" ? error : "读取实例回收区失败";
    showDeletedInstances.value = true;
  }
}

async function syncInstallStatus() {
  try {
    const status = await invoke<string>("get_install_status");
    installState.value = status === "paused" ? "paused" : status === "idle" ? "idle" : "installing";
  } catch {
    // Browser preview has no native backend.
  }
}

const launcherEvents = createLauncherEvents({
  listen,
  setInterval: (handler, milliseconds) => window.setInterval(handler, milliseconds),
  clearInterval: id => window.clearInterval(id),
}, {
  installProgress: progress => { installProgress.value = progress; },
  gameExited: applyGameExit,
  reconcile: reconcileGameState,
  error: () => { launchError.value = "任务状态监听不可用，请重新打开启动器"; },
});
let disposed = false;

onMounted(async () => {
  try {
    window.addEventListener("keydown", handleGlobalKeydown);
    await launcherEvents.start();
    if (disposed) return;
    await initializeApplication();
  } finally {
    await nextTick();
    if (!disposed) window.requestAnimationFrame(() => {
      if (!disposed) window.dispatchEvent(new Event("nacl-app-ready"));
    });
  }
  if (disposed) return;
  void loadMemoryReport();
});

onBeforeUnmount(() => {
  window.removeEventListener("keydown", handleGlobalKeydown);
  disposed = true;
  discoveryGeneration++;
  accounts.dispose();
  launcherStore.dispose();
  downloadStore.dispose();
  storageController.dispose();
  storageRecovery.dispose();
  launcherEvents.stop();
});

watch(theme, (nextTheme) => {
  document.documentElement.dataset.theme = nextTheme;
  try {
    window.localStorage.setItem("nacl-theme", nextTheme);
  } catch {
    // Theme persistence still remains available through the Rust settings backend.
  }
});

watch(
  [instances, selectedInstanceId],
  () => {
    if (instances.value.some((instance) => instance.id === downloadContentInstanceId.value)) return;
    downloadContentInstanceId.value = selectedInstance.value?.id ?? instances.value[0]?.id ?? "";
  },
  { immediate: true, deep: true },
);

watch(
  () => launcherSettings.value,
  (settings) => {
    document.documentElement.dataset.motion = settings.animationsEnabled
      ? settings.animationSpeed
      : "off";
    document.documentElement.dataset.density = settings.interfaceDensity;
    document.documentElement.dataset.smileyHeadings = settings.useSmileyHeadings
      ? "on"
      : "off";
  },
  { deep: true, immediate: true },
);
</script>

<template>
  <div class="app-shell">
    <div
      v-for="handle in resizeHandles"
      :key="handle.direction"
      class="resize-handle"
      :class="`resize-handle--${handle.position}`"
      aria-hidden="true"
      @mousedown="startWindowResize(handle.direction, $event)"
    ></div>

    <aside class="rail" aria-label="主导航">
      <button class="brand-button" aria-label="NaCL 首页" @click="setPage('home')">
        <img :src="brandIcon" alt="" />
      </button>

      <nav class="rail-nav">
        <button
          v-for="item in railItems"
          :key="item.label"
          class="icon-button"
          :class="{ active: item.page === currentPage }"
          :aria-label="item.label"
          :title="item.label"
          @click="setPage(item.page)"
        >
          <FlatIcon :name="item.icon" />
        </button>
      </nav>

      <div class="rail-bottom">
        <button
          class="icon-button"
          :class="{ active: currentPage === 'help' }"
          aria-label="帮助"
          title="帮助"
          @click="setPage('help')"
        >
          <FlatIcon name="help" />
        </button>
        <button
          class="icon-button"
          :class="{ active: currentPage === 'settings' }"
          aria-label="全局设置"
          title="全局设置"
          @click="setPage('settings')"
        >
          <FlatIcon name="settings" />
        </button>
      </div>
    </aside>

    <aside class="context-sidebar" aria-label="上下文导航">
      <div>
        <div class="context-title">{{ pageContext.title }}</div>
        <div class="context-label">{{ pageContext.label }}</div>
        <select v-if="(currentPage === 'home' || currentPage === 'instances') && storagePaths.gameDirectories.length > 1"
          class="game-root-picker" aria-label="当前游戏目录" :title="appPaths?.minecraftRoot" :value="storagePaths.activeGameDirectory"
          :disabled="applicationInitializing || storageBusy || importingVersion !== null || launchState !== 'idle' || installState !== 'idle'"
          @change="storageController.selectGameDirectory(($event.target as HTMLSelectElement).value)">
          <option v-for="directory in storagePaths.gameDirectories" :key="directory.path" :value="directory.path">{{ directory.path }}</option>
        </select>
        <div v-if="currentPage === 'home' || currentPage === 'instances'" class="instance-list">
          <button
            v-for="instance in instances"
            :key="instance.id"
            class="instance-item"
            :class="{ active: !showDeletedInstances && instance.id === selectedInstance?.id }"
            @click="selectInstance(instance)"
            @contextmenu.prevent="showInstanceMenu($event, instance)"
            @keydown.shift.f10.prevent="showInstanceMenu($event, instance)"
            @keydown.context-menu.prevent="showInstanceMenu($event, instance)"
          >
            <span class="instance-mark"><FlatIcon name="instances" /></span>
            <span class="instance-copy">
              <span class="instance-name">{{ instance.name }}</span>
              <span class="instance-version">Java Edition · {{ instanceVersionLabel(instance) }}</span>
            </span>
          </button>
          <div v-if="instancesState === 'loading'" class="instance-empty">正在读取实例…</div>
          <div v-else-if="instancesState === 'unavailable'" class="instance-empty">桌面端读取不可用</div>
          <div v-else-if="instances.length === 0" class="instance-empty">还没有本地实例</div>
        </div>
        <template v-if="currentPage === 'home' || currentPage === 'instances'">
          <button class="new-instance" @click="beginAddInstance">
            <FlatIcon name="plus" />
            <span>添加实例</span>
          </button>
          <button
            v-if="currentPage === 'instances'"
            class="instance-recycle-link"
            :class="{ active: showDeletedInstances }"
            :aria-current="showDeletedInstances ? 'page' : undefined"
            @click="showDeletedInstances = true"
          >
            <FlatIcon name="trash" />
            <span>回收区</span>
            <span v-if="deletedInstances.length" class="instance-recycle-count">{{ deletedInstances.length }}</span>
          </button>
        </template>
        <nav v-else class="context-links">
          <button
            v-for="item in pageContext.items"
            :key="item.label"
            class="context-link"
            :class="{ active: activeContextSection() === item.section }"
            @click="selectContextSection(item.section)"
          >
            <span>{{ item.label }}</span>
          </button>
        </nav>
      </div>

      <div class="account-summary">
        <div v-if="usingMicrosoftAccount && activeMinecraftSkin" class="avatar skin-avatar skin-avatar--small">
          <span class="skin-layer" :style="skinLayerStyle('face')"></span>
          <span class="skin-layer skin-layer--hat" :style="skinLayerStyle('hat')"></span>
        </div>
        <div v-else class="avatar"><FlatIcon name="user" /></div>
        <div>
          <div class="account-name">{{ currentAccountName }}</div>
          <div class="account-status">{{ currentAccountStatus }}</div>
        </div>
      </div>
    </aside>

    <main class="main-panel">
      <header class="titlebar">
        <div
          class="titlebar-drag"
          data-tauri-drag-region
        >
          <span class="window-brand-short" data-tauri-drag-region>NaCL</span>
          <span class="window-brand-divider" data-tauri-drag-region></span>
          <span class="window-title" data-tauri-drag-region>Na Craft Launcher</span>
        </div>
        <div class="window-controls">
          <button
            class="theme-toggle"
            :aria-label="theme === 'dark' ? '切换到亮色主题' : '切换到暗色主题'"
            :title="theme === 'dark' ? '亮色主题' : '暗色主题'"
            @click="toggleTheme"
          >
            <FlatIcon :name="theme === 'dark' ? 'moon' : 'sun'" />
          </button>
          <button class="window-control" aria-label="最小化" @click="runWindowAction('minimize')">
            <FlatIcon name="minimize" />
          </button>
          <button class="window-control" aria-label="最大化" @click="runWindowAction('maximize')">
            <FlatIcon name="maximize" />
          </button>
          <button class="window-control close" aria-label="关闭" @click="runWindowAction('close')">
            <FlatIcon name="close" />
          </button>
        </div>
      </header>

      <div v-if="availableUpdate && launcherSettings.checkUpdates" class="update-notice" role="status">
        <span>NaCL {{ availableUpdate.version }} 正式版可用</span>
        <button class="text-action" @click="openUpdateRelease">查看发布页</button>
        <button class="text-action" aria-label="关闭更新提示" @click="availableUpdate = null">关闭</button>
      </div>
      <div v-if="settingsSaveError && currentPage !== 'settings'" class="inline-error" role="alert">{{ settingsSaveError }}</div>
      <div v-if="bootstrapError" class="inline-error" role="alert">{{ bootstrapError }}</div>
      <StorageRecoveryPanel v-if="bootstrapError" :configuration="recoveryConfiguration"
        :busy="recoveryBusy || applicationInitializing" :error="recoveryError" :saved="recoverySaved"
        @restore="storageRecovery.restore" @retry="initializeApplication" />
      <div v-if="storagePathError && currentPage !== 'settings'" class="inline-error" role="alert">{{ storagePathError }}</div>
      <div v-if="launchWarning && (currentPage === 'home' || currentPage === 'instances')" class="muted-note" role="status">{{ launchWarning }}</div>
      <div v-if="updateCheckError && currentPage === 'settings' && settingsSection === 'general'" class="muted-note">{{ updateCheckError }}</div>
      <Transition name="page" mode="out-in">
      <section v-if="currentPage === 'home'" key="home" class="content home-page">
        <div class="content-head">
          <div>
            <div class="eyebrow">快速启动</div>
            <h1 class="page-heading">{{ selectedInstance?.name ?? "创建第一个实例" }}</h1>
            <div class="home-subtitle">
              <template v-if="selectedInstance">
                Minecraft {{ instanceVersionLabel(selectedInstance) }} · {{ javaSummary }} ·
                {{ selectedInstance.installation.state === "ready" ? "已安装" : "安装不完整" }}
              </template>
              <template v-else>选择版本并建立独立的游戏目录</template>
            </div>
          </div>
        </div>

        <div class="home-grid">
          <div class="quick-launch">
            <div class="quick-specs">
              <div class="quick-spec">
                <div class="spec-label">游戏版本</div>
                <div class="spec-value">
                  {{ selectedInstance ? `Minecraft ${selectedInstance.gameVersion}` : "未选择" }}
                </div>
              </div>
              <div class="quick-spec">
                <div class="spec-label">运行环境</div>
                <div class="spec-value">{{ javaSummary }}</div>
              </div>
              <div class="quick-spec">
                <div class="spec-label">内存分配</div>
                <div class="spec-value">
                  {{ selectedInstance ? `${selectedInstance.memory.maximumMb / 1024} GB` : "自动" }}
                </div>
              </div>
            </div>
            <div class="quick-actions">
              <button
                v-if="selectedInstance"
                class="launch-button"
                :disabled="accountBusy || selectedInstance.installation.state !== 'ready' || launchState !== 'idle'"
                :title="launchButtonTitle"
                @click="startSelectedGame"
              >
                <FlatIcon name="play" />
                <span>{{ launchButtonText }}</span>
              </button>
              <button v-else class="launch-button" @click="beginAddInstance">
                <FlatIcon name="plus" />
                <span>添加实例</span>
              </button>
              <button
                v-if="selectedInstance"
                class="text-action"
                @click="setPage('instances')"
              >
                查看实例设置
              </button>
            </div>
            <div v-if="launchError" class="inline-error launch-error">
              <span>{{ launchError }}</span>
              <button
                v-if="requiredJavaMajor"
                class="text-action"
                :disabled="javaDownloadState === 'downloading'"
                @click="installManagedJava(requiredJavaMajor)"
              >
                {{ javaDownloadState === "downloading" ? "正在下载 Java…" : `下载 Java ${requiredJavaMajor}` }}
              </button>
              <button class="text-action" @click="openFailureLogs">{{ failureLogSection === "game" ? "查看游戏日志" : "查看启动器日志" }}</button>
            </div>
            <div v-else-if="javaDetectionState === 'ready' && javaRuntimes.length === 0" class="inline-error launch-error">
              <span>{{ javaError || "未检测到 Java。安装游戏时可自动下载，也可现在安装常用的 Java 21。" }}</span>
              <button class="text-action" :disabled="javaDownloadState === 'downloading'" @click="installManagedJava(21)">
                {{ javaDownloadState === "downloading" ? "正在下载…" : "下载 Java 21" }}
              </button>
            </div>
          </div>

          <div class="profile-preview">
            <div class="profile-label">当前账号</div>
            <div class="profile-main">
              <div class="skin-avatar" aria-label="玩家头像预览">
                <template v-if="usingMicrosoftAccount && activeMinecraftSkin">
                  <span class="skin-layer" :style="skinLayerStyle('face')"></span>
                  <span class="skin-layer skin-layer--hat" :style="skinLayerStyle('hat')"></span>
                </template>
                <svg v-else viewBox="0 0 16 16" shape-rendering="crispEdges" role="img" aria-label="占位玩家头像">
                  <rect width="16" height="16" fill="#1b777b" />
                  <rect x="2" y="2" width="12" height="12" fill="#d8a980" />
                  <rect x="2" y="2" width="12" height="3" fill="#20292b" />
                  <rect x="3" y="5" width="3" height="2" fill="#20292b" />
                  <rect x="10" y="5" width="3" height="2" fill="#20292b" />
                  <rect x="4" y="7" width="2" height="2" fill="#f2f6f6" />
                  <rect x="10" y="7" width="2" height="2" fill="#f2f6f6" />
                  <rect x="5" y="8" width="1" height="1" fill="#17585c" />
                  <rect x="10" y="8" width="1" height="1" fill="#17585c" />
                  <rect x="6" y="11" width="4" height="1" fill="#8f5f50" />
                  <rect y="13" width="16" height="3" fill="#17585c" />
                </svg>
              </div>
              <div>
                <div class="profile-name">{{ currentAccountName }}</div>
                <div class="provider">
                  <span class="provider-dot"></span>
                  {{ usingMicrosoftAccount ? "Microsoft 正版账号" : offlineProfile ? "离线档案" : "仅保存在本机" }}
                </div>
                <div class="account-status">
                  {{ usingMicrosoftAccount
                    ? activeMinecraftCape
                      ? `官方皮肤 · 披风 ${activeMinecraftCape.alias || "已启用"}`
                      : "官方皮肤 · 当前未启用披风"
                    : offlineProfile ? "可启动离线游戏" : "连接 Microsoft 或创建离线档案" }}
                </div>
              </div>
            </div>
            <div class="profile-actions">
              <button class="profile-action" :disabled="microsoftLoginState !== 'idle'" @click="connectMicrosoft">
                {{ microsoftLoginState === "waiting" ? "等待浏览器登录…" : microsoftAccount ? "切换 Microsoft" : "连接 Microsoft" }}
              </button>
              <button v-if="microsoftAccount && !usingMicrosoftAccount" class="profile-action" @click="useMicrosoftAccount">
                使用正版账号
              </button>
              <button class="profile-action" @click="useOfflineAccount">
                {{ offlineProfile ? (usingMicrosoftAccount ? "使用离线档案" : "修改离线档案") : "离线登录" }}
              </button>
              <button v-if="microsoftAccount" class="profile-action" :disabled="microsoftLoginState !== 'idle'" @click="logoutMicrosoft">退出正版账号</button>
            </div>
            <div v-if="microsoftLoginError" class="inline-error">{{ microsoftLoginError }}</div>
            <form
              v-if="offlineEditorOpen"
              class="offline-profile-form"
              @submit.prevent="saveOfflineProfile"
            >
              <label for="offline-username">游戏用户名</label>
              <div class="offline-profile-controls">
                <input
                  id="offline-username"
                  v-model="offlineUsername"
                  maxlength="16"
                  autocomplete="off"
                  autofocus
                  placeholder="3–16 位英文、数字或下划线"
                />
                <button type="button" class="profile-action" @click="closeOfflineEditor">取消</button>
                <button
                  type="submit"
                  class="profile-save"
                  :disabled="offlineProfileState === 'saving'"
                >
                  {{ offlineProfileState === "saving" ? "保存中" : "保存" }}
                </button>
              </div>
              <div v-if="offlineProfileError" class="inline-error">{{ offlineProfileError }}</div>
              <div class="offline-profile-note">离线档案不验证正版所有权，仅用于本地与离线服务器。</div>
            </form>
          </div>
        </div>

        <div class="section">
          <div class="section-header">
            <div class="section-title">最近活动</div>
            <div class="section-note">本地实例</div>
          </div>
          <div v-if="selectedInstance" class="activity-row">
            <span class="activity-dot" :class="{ 'activity-dot--idle': launchState === 'idle' }"></span>
            <span class="activity-title">{{ launchState === "running" ? "正在运行" : "最近启动" }}</span>
            <span>
              {{ lastLaunch ? `${lastLaunch.instanceName} · 进程 ${lastLaunch.processId}` : `${selectedInstance.name} · 尚未启动` }}
            </span>
            <span>{{ lastExitCode === null ? "—" : `退出码 ${lastExitCode}` }}</span>
          </div>
          <div v-else class="activity-empty">
            创建实例后，启动记录会显示在这里。
          </div>
        </div>
      </section>

      <section
        v-else-if="currentPage === 'instances' && showDeletedInstances"
        key="instances-deleted"
        class="content feature-page"
      >
        <div class="content-head">
          <div>
            <div class="eyebrow">实例管理</div>
            <h1 class="page-heading">回收区</h1>
          </div>
        </div>
        <DeletedInstancesPanel
          :instances="deletedInstances"
          :busy="deletedInstancesBusy"
          :error="deletedInstancesError"
          @restore="restoreDeletedInstance"
          @remove="permanentlyDeleteInstance"
        />
      </section>

      <section
        v-else-if="currentPage === 'instances' && selectedInstance"
        :key="`instances-${selectedInstance.id}`"
        class="content instance-page"
      >
        <div class="content-head">
          <div>
            <div class="eyebrow">Java Edition · {{ instanceVersionLabel(selectedInstance) }}</div>
            <h1 class="page-heading">{{ selectedInstance.name }}</h1>
          </div>
          <div class="head-actions">
            <button class="setting-action" :disabled="maintenanceState === 'working'" @click="clearOldLogs">
              清理旧日志
            </button>
            <button v-if="!selectedInstance.versionDirectory" class="setting-action" :disabled="instanceSaveState === 'saving'" @click="changeInstanceLayout(false)">迁移布局</button>
            <button v-if="selectedInstance.canRollback" class="setting-action" :disabled="instanceSaveState === 'saving'" @click="changeInstanceLayout(true)">回退布局</button>
            <button class="setting-action" :disabled="!selectedInstance.versionDirectory || selectedInstance.source === 'external' || instanceSaveState === 'saving'"
              :title="selectedInstance.source === 'external' ? '请在原启动器复制后，再添加该版本' : undefined" @click="duplicateSelectedInstance">
              复制
            </button>
            <button class="setting-action danger-action" :disabled="instanceSaveState === 'saving'" @click="deleteSelectedInstance">删除</button>
            <button
              class="launch-button"
              :disabled="accountBusy || selectedInstance.installation.state !== 'ready' || launchState !== 'idle'"
              :title="launchButtonTitle"
              @click="startSelectedGame"
            >
              <FlatIcon name="play" />
              <span>{{ launchButtonText }}</span>
            </button>
          </div>
        </div>
        <div v-if="instanceSaveError" class="inline-error">{{ instanceSaveError }}</div>
        <div v-if="launchError" class="inline-error launch-error">
          <span>{{ launchError }}</span>
          <button
            v-if="requiredJavaMajor"
            class="text-action"
            :disabled="javaDownloadState === 'downloading'"
            @click="installManagedJava(requiredJavaMajor)"
          >
            {{ javaDownloadState === "downloading" ? "正在下载 Java…" : `下载 Java ${requiredJavaMajor}` }}
          </button>
          <button class="text-action" @click="openFailureLogs">{{ failureLogSection === "game" ? "查看游戏日志" : "查看启动器日志" }}</button>
        </div>

        <nav class="instance-tabs" aria-label="实例设置分类">
          <button
            v-for="tab in tabs"
            :key="tab.id"
            class="instance-tab"
            :class="{ active: tab.id === currentTab }"
            @click="currentTab = tab.id"
          >
            {{ tab.label }}
          </button>
        </nav>

        <InstanceContentPanel
          v-if="currentTab === 'content'"
          :key="selectedInstance.id"
          :instance="selectedInstance"
        />
        <InstanceMaintenancePanel
          v-else-if="currentTab === 'files'"
          :key="'files-' + selectedInstance.id"
          :instance="selectedInstance"
        />
        <div v-else class="settings-list">
          <div v-for="row in visibleSettings" :key="row.name" class="setting-row">
            <div>
              <div class="setting-name">{{ row.name }}</div>
              <div class="setting-description">{{ row.description }}</div>
            </div>
            <div class="setting-value">{{ row.value }}</div>
            <button class="setting-action" @click="handleSettingAction(row)">{{ row.action }}</button>
          </div>
        </div>
      </section>

      <section
        v-else-if="currentPage === 'instances'"
        key="instances-empty"
        class="content instance-empty-page"
      >
        <div class="empty-mark"><FlatIcon name="instances" /></div>
        <div class="eyebrow">Java Edition</div>
        <h1 class="empty-heading">还没有实例</h1>
        <p>创建一个原版实例后，可在这里管理版本、Java、内存与游戏目录。</p>
        <button class="launch-button" @click="beginAddInstance">
          <FlatIcon name="plus" />
          <span>添加实例</span>
        </button>
        <div v-if="instanceSaveError" class="inline-error">{{ instanceSaveError }}</div>
      </section>

      <section
        v-else-if="currentPage === 'downloads'"
        :key="`downloads-${downloadSection}`"
        class="content feature-page"
      >
        <div class="content-head">
          <div>
            <div class="eyebrow">Minecraft Java Edition</div>
            <h1 class="page-heading">{{ downloadSectionTitle }}</h1>
            <div class="home-subtitle">{{ downloadSectionSubtitle }}</div>
          </div>
          <div v-if="downloadSection === 'versions'" class="head-actions">
            <button class="setting-action" @click="modpackPanelOpen = true">安装整合包</button>
            <button class="icon-button" aria-label="刷新版本清单" :disabled="versionState === 'loading'" @click="loadVersionCatalog(true)">
              <FlatIcon name="refresh" />
            </button>
          </div>
          <button
            v-else-if="downloadSection === 'queue'"
            class="setting-action"
            @click="openDirectory('downloads')"
          >
            打开下载目录
          </button>
        </div>

        <article v-if="downloadSection === 'versions'" class="feature-card version-browser">
            <div class="feature-card-head">
              <div>
                <div class="feature-kicker">版本浏览</div>
                <h2>Mojang 官方版本</h2>
              </div>
              <div class="version-list-options">
                <span v-if="versionCatalog" class="catalog-source">
                  {{ versionCatalog.source === "network" ? "在线清单" : "本地缓存" }}
                </span>
                <label class="compact-switch">
                  <input
                    type="checkbox"
                    :checked="downloadSettings.showSnapshots"
                    :disabled="downloadSaveState === 'saving'"
                    @change="updateDownloadSettings({ ...downloadSettings, showSnapshots: !downloadSettings.showSnapshots })"
                  />
                  <span>显示快照版本</span>
                </label>
              </div>
            </div>
            <input v-model="versionSearch" class="search-input" placeholder="搜索版本，例如 1.21" />
            <div v-if="versionState === 'loading'" class="data-empty">正在读取官方版本清单…</div>
            <div v-else-if="versionState === 'unavailable'" class="data-empty">
              {{ versionError || "版本服务暂不可用" }}
            </div>
            <div v-else class="version-list">
              <div class="version-list-head" aria-hidden="true">
                <span>版本</span>
                <span>发布频道</span>
                <span>发布时间</span>
                <span>本地状态</span>
                <span></span>
              </div>
              <button
                v-for="version in visibleVersions"
                :key="version.id"
                class="version-row"
                @click="openInstallPanel(version)"
              >
                <strong>{{ version.id }}</strong>
                <span class="version-type">{{ version.type === "release" ? "正式版" : "快照版" }}</span>
                <time :datetime="version.releaseTime">{{ formatTimestamp(Date.parse(version.releaseTime)) }}</time>
                <span class="version-local-state">
                  {{ versionInstallCount(version.id) ? `已安装 ${versionInstallCount(version.id)} 个实例` : "未安装" }}
                </span>
                <span class="version-action">{{ versionInstallCount(version.id) ? "再次安装" : "安装" }}</span>
              </button>
              <div v-if="visibleVersions.length === 0 && versionState === 'ready'" class="data-empty">没有匹配的版本</div>
            </div>
        </article>

        <div v-else-if="downloadSection === 'content'" class="community-download-page">
          <article v-if="downloadContentInstance" class="feature-card community-download-card">
            <div class="feature-card-head">
              <div>
                <div class="feature-kicker">目标实例</div>
                <h2>添加社区内容</h2>
                <p>安装前会按实例的 Minecraft 与加载器版本筛选，并校验文件哈希。</p>
              </div>
              <label class="community-instance-picker">
                <span>安装到</span>
                <select v-model="downloadContentInstanceId">
                  <option v-for="instance in instances" :key="instance.id" :value="instance.id">
                    {{ instance.name }} · {{ instanceVersionLabel(instance) }}
                  </option>
                </select>
              </label>
            </div>
            <div class="community-kind-grid">
              <button type="button" @click="openDownloadContentBrowser('mod')">
                <strong>Mod</strong><span>按当前加载器筛选</span>
              </button>
              <button type="button" @click="openDownloadContentBrowser('resourcepack')">
                <strong>资源包</strong><span>下载并写入实例资源目录</span>
              </button>
              <button type="button" @click="openDownloadContentBrowser('shader')">
                <strong>光影包</strong><span>管理实例的 shaderpacks</span>
              </button>
              <button type="button" @click="openDownloadContentBrowser('datapack')">
                <strong>数据包</strong><span>选择实例中的具体存档</span>
              </button>
            </div>
            <div class="community-download-actions">
              <button class="setting-action" type="button" @click="modpackPanelOpen = true">安装 Modrinth 整合包</button>
              <button class="primary-button" type="button" @click="openDownloadContentBrowser('mod')">浏览社区内容</button>
            </div>
          </article>
          <div v-else class="content-empty-block">
            <FlatIcon name="instances" />
            <h2>还没有可安装内容的实例</h2>
            <p>先创建一个 Minecraft 实例，再添加 Mod、资源包、光影包或数据包。</p>
            <button class="setting-action" @click="beginAddInstance">添加实例</button>
          </div>
        </div>

        <div v-else-if="downloadSection === 'queue'" class="queue-page">
          <article v-if="installState !== 'idle'" class="queue-task">
            <div class="queue-task-main">
              <span class="activity-dot" :class="{ 'activity-dot--idle': installState === 'paused' }"></span>
              <div>
                <div class="feature-kicker">{{ installState === "paused" ? "已暂停" : "正在安装" }}</div>
                <h2>{{ installTaskName || `Minecraft ${selectedVersion?.id ?? ''}` }}</h2>
                <p>{{ installProgress?.currentFile || "正在连接 Mojang 服务…" }}</p>
              </div>
            </div>
            <div class="queue-progress">
              <div class="install-progress-head">
                <span>{{ installProgress?.completedFiles ?? 0 }} / {{ installProgress?.totalFiles ?? 0 }} 个文件</span>
                <strong>{{ installProgressPercent }}%</strong>
              </div>
              <div class="progress-track"><span :style="{ width: `${installProgressPercent}%` }"></span></div>
              <span>
                {{ formatFileSize(installProgress?.downloadedBytes ?? 0) }} 已下载 ·
                {{ installState === "paused" ? "已暂停" : formatTransferRate(installProgress?.downloadSpeedBytesPerSecond ?? 0) }} ·
                {{ installProgress?.downloadEngine === "segmented" ? `原生分片 ${installProgress.activeConnections} 连接` : installProgress?.downloadEngine === "streaming" ? "流式下载" : "缓存命中" }}
              </span>
            </div>
            <div class="queue-actions">
              <button class="setting-action" @click="installPanelOpen = true">查看详情</button>
              <button v-if="installState === 'installing'" class="setting-action" @click="pauseInstall">暂停</button>
              <button v-else class="setting-action" @click="resumeInstall">继续</button>
              <button class="setting-action danger-action" @click="cancelInstall">取消</button>
            </div>
          </article>
          <div v-else class="content-empty-block">
            <FlatIcon name="download" />
            <h2>没有进行中的安装</h2>
            <p>从“版本浏览”选择版本后，任务进度会显示在这里。</p>
            <button class="setting-action" @click="downloadSection = 'versions'">浏览版本</button>
          </div>

          <div class="section queue-history">
            <div class="section-header">
              <div class="section-title">已完成安装</div>
              <div class="section-note">{{ installedInstances.length }} 个实例</div>
            </div>
            <div v-if="installedInstances.length === 0" class="activity-empty">还没有完成的安装记录。</div>
            <template v-else>
              <button
                v-for="instance in installedInstances"
                :key="instance.id"
                class="activity-row queue-history-row"
                @click="selectInstance(instance)"
                @contextmenu.prevent="showInstanceMenu($event, instance)"
                @keydown.shift.f10.prevent="showInstanceMenu($event, instance)"
                @keydown.context-menu.prevent="showInstanceMenu($event, instance)"
              >
                <span class="activity-dot"></span>
                <span class="activity-title">{{ instance.name }}</span>
                <span>Minecraft {{ instance.gameVersion }}</span>
                <span>{{ formatTimestamp(instance.installation.installedEpochMs ?? 0) }}</span>
              </button>
            </template>
          </div>
        </div>

        <DownloadStrategyPanel
          v-else-if="downloadSection === 'strategy'"
          :settings="downloadSettings"
          :saving="downloadSaveState === 'saving' || !settingsBackendAvailable"
          :error="downloadSaveError || bootstrapError"
          @update="updateDownloadSettings"
        />
      </section>

      <section
        v-else-if="currentPage === 'logs'"
        :key="`logs-${logSection}`"
        class="content feature-page"
      >
        <div class="content-head">
          <div>
            <div class="eyebrow">本地记录</div>
            <h1 class="page-heading">{{ logSection === "launcher" ? "启动器日志" : "游戏日志" }}</h1>
            <div class="home-subtitle">
              {{ logSection === "launcher" ? "查看 NaCL 运行和安装过程产生的记录" : "按实例查看 Minecraft 进程输出" }}
            </div>
          </div>
          <div class="head-actions">
            <button class="icon-button" aria-label="刷新日志" @click="loadLogs">
              <FlatIcon name="refresh" />
            </button>
            <button class="setting-action" @click="openDirectory('logs')">打开目录</button>
          </div>
        </div>

        <input v-model="logSearch" class="search-input log-search" placeholder="搜索日志文件名" />
        <div class="data-list">
          <div v-if="logsState === 'loading'" class="data-empty">正在读取日志…</div>
          <div v-else-if="logsState === 'unavailable'" class="data-empty">桌面端日志读取不可用</div>
          <div v-else-if="visibleLogs.length === 0" class="data-empty">
            {{ logSection === "game" ? "暂无游戏日志。首次启动游戏后，进程输出会显示在这里。" : "暂无启动器日志。" }}
          </div>
          <template v-else>
            <button
              v-for="log in visibleLogs"
              :key="log.name"
              class="data-row"
              @click="openLog(log)"
            >
              <span class="data-row-icon"><FlatIcon name="file" /></span>
              <span>
                <strong>{{ log.name }}</strong>
                <small>{{ formatFileSize(log.sizeBytes) }}</small>
              </span>
              <span class="data-row-meta">{{ formatTimestamp(log.modifiedEpochMs) }}</span>
            </button>
          </template>
        </div>
      </section>

      <section
        v-else-if="currentPage === 'settings'"
        :key="`settings-${settingsSection}`"
        class="content feature-page"
      >
        <div class="content-head">
          <div>
            <div class="eyebrow">NaCL</div>
            <h1 class="page-heading">{{ settingsSectionTitle }}</h1>
            <div class="home-subtitle">
              {{
                settingsSection === "storage"
                  ? "查看本地目录并清理临时文件"
                  : settingsSection === "defaults"
                    ? "只影响之后安装的新实例"
                    : "全局设置会自动保存"
              }}
            </div>
          </div>
        </div>

        <div v-if="settingsSection === 'storage'" class="storage-summary">
          <div><span>配置</span><strong>{{ formatFileSize(storage?.configurationBytes ?? 0) }}</strong></div>
          <div><span>实例</span><strong>{{ formatFileSize(storage?.instanceBytes ?? 0) }}</strong></div>
          <div><span>共享缓存</span><strong>{{ formatFileSize(storage?.cacheBytes ?? 0) }}</strong></div>
          <div><span>运行环境</span><strong>{{ formatFileSize(storage?.runtimeBytes ?? 0) }}</strong></div>
        </div>
        <SettingsSectionPanel
          :settings="launcherSettings"
          :section="settingsSection"
          :saving="applicationInitializing || settingsSaveState === 'saving' || maintenanceState === 'working' || storageBusy || importingVersion !== null || !settingsBackendAvailable"
          :error="settingsSaveError || storagePathError || bootstrapError"
          :java-runtimes="javaRuntimes"
          :java-detection-state="javaDetectionState"
          :java-download-state="javaDownloadState"
          :java-error="javaError"
          :memory-report="memoryReport"
          :memory-state="memoryState"
          :paths="appPaths"
          :storage-paths="storagePaths"
          :game-languages="gameLanguages"
          @update="updateLauncherSettings"
          @open-directory="openDirectory"
          @clean-downloads="cleanTemporaryDownloads"
          @rescan-java="loadJavaRuntimes"
          @browse-java="browseJavaRuntime"
          @install-java="installManagedJava"
          @browse-storage="browseStorageDirectory"
          @reset-storage="resetStorageDirectory"
          @select-game-directory="storageController.selectGameDirectory"
        />
        <GameDirectoryVersionsPanel v-if="settingsSection === 'storage'"
          :versions="discoveredVersions" :issues="gameDirectoryDiscovery?.issues ?? []" :choices="gameDirectoryChoices"
          :loading="discoveryState === 'loading'" :busy="applicationInitializing || storageBusy || importingVersion !== null || !settingsBackendAvailable"
          :error="discoveryError" @refresh="loadGameDirectoryVersions" @add="addDiscoveredVersion"
          @choose="(version, choice) => gameDirectoryChoices[version] = choice" />
      </section>

      <section v-else :key="`help-${helpSection}`" class="content feature-page">
        <div class="content-head">
          <div>
            <div class="eyebrow">支持</div>
            <h1 class="page-heading">
              {{ helpSection === "diagnostics" ? "环境诊断" : helpSection === "directories" ? "数据目录" : "关于 NaCL" }}
            </h1>
            <div class="home-subtitle">
              {{
                helpSection === "diagnostics"
                  ? "检查系统、Java 与本地实例概况"
                  : helpSection === "directories"
                    ? "查看 NaCL 的配置、缓存和日志位置"
                    : "Na Craft Launcher 项目信息"
              }}
            </div>
          </div>
          <button
            v-if="helpSection === 'diagnostics'"
            class="setting-action"
            :disabled="!diagnostic"
            @click="copyDiagnostics"
          >
            {{ copyState === "copied" ? "已复制" : "复制诊断信息" }}
          </button>
        </div>

        <template v-if="helpSection === 'diagnostics'">
          <div v-if="diagnosticState === 'loading'" class="data-empty">正在生成诊断信息…</div>
          <div v-else-if="diagnosticState === 'unavailable'" class="data-empty">
            桌面端诊断不可用
          </div>
          <div v-else-if="diagnostic" class="diagnostic-grid">
          <article class="feature-card">
            <div class="feature-kicker">应用</div>
            <h2>NaCL {{ diagnostic.appVersion }}</h2>
            <p>{{ diagnostic.operatingSystem }} · {{ diagnostic.architecture }}</p>
          </article>
          <article class="feature-card">
            <div class="feature-kicker">运行环境</div>
            <div class="metric-value">{{ diagnostic.javaRuntimeCount }}</div>
            <div class="metric-label">个 Java 运行环境</div>
          </article>
          <article class="feature-card">
            <div class="feature-kicker">本地实例</div>
            <div class="metric-value">{{ diagnostic.instanceCount }}</div>
            <div class="metric-label">个有效实例</div>
          </article>
          <article class="feature-card feature-card--wide path-card">
            <div class="feature-kicker">用户数据</div>
            <code>{{ diagnostic.roamingDataPath }}</code>
            <div class="card-actions">
              <button class="text-action" @click="openDirectory('data')">打开配置目录</button>
              <button class="text-action" @click="openDirectory('cache')">打开缓存目录</button>
              <button class="text-action" @click="openDirectory('logs')">打开日志目录</button>
            </div>
          </article>
          </div>
        </template>
        <div v-else-if="helpSection === 'directories'" class="directory-list">
          <div class="setting-control">
            <span><strong>用户数据</strong><small>{{ diagnostic?.roamingDataPath ?? appPaths?.roamingRoot ?? "桌面端读取" }}</small></span>
            <button class="setting-action" @click="openDirectory('data')">打开</button>
          </div>
          <div class="setting-control">
            <span><strong>共享缓存</strong><small>{{ diagnostic?.localDataPath ?? appPaths?.localRoot ?? "桌面端读取" }}</small></span>
            <button class="setting-action" @click="openDirectory('cache')">打开</button>
          </div>
          <div class="setting-control">
            <span><strong>日志</strong><small>{{ appPaths?.logsDir ?? "桌面端读取" }}</small></span>
            <button class="setting-action" @click="openDirectory('logs')">打开</button>
          </div>
          <div class="storage-summary">
            <div><span>实例</span><strong>{{ formatFileSize(storage?.instanceBytes ?? 0) }}</strong></div>
            <div><span>缓存</span><strong>{{ formatFileSize(storage?.cacheBytes ?? 0) }}</strong></div>
            <div><span>日志</span><strong>{{ formatFileSize(storage?.logBytes ?? 0) }}</strong></div>
          </div>
        </div>
        <div v-else class="about-panel">
          <img :src="brandIcon" alt="" />
          <div>
            <div class="eyebrow">NaCL</div>
            <h2>Na Craft Launcher</h2>
            <p>面向 Windows 的极简 Minecraft Java Edition 启动器。</p>
            <p>当前版本 {{ diagnostic?.appVersion ?? "0.4.0" }} · 原版与模组实例</p>
          </div>
        </div>
      </section>
      </Transition>

      <div v-if="currentPage === 'instances' && selectedInstance" class="resource-status">
        <FlatIcon name="file" />
        <span>实例配置</span>
        <strong>{{ selectedInstance.installation.state === "ready" ? "文件完整" : "安装不完整" }}</strong>
      </div>
    </main>

    <InstallInstanceDrawer
      :open="installPanelOpen"
      :version="selectedVersion"
      :installing="installState === 'installing'"
      :paused="installState === 'paused'"
      :progress="installProgress"
      :error="installError"
      :default-memory-mb="launcherSettings.defaultMemoryMb"
      @close="closeInstallPanel"
      @install="installSelectedVersion"
      @pause="pauseInstall"
      @resume="resumeInstall"
      @cancel="cancelInstall"
    />
    <ModpackInstallDrawer
      :open="modpackPanelOpen"
      :installing="installState !== 'idle'"
      :error="installError"
      @close="modpackPanelOpen = false"
      @install="installModpack"
    />
    <ContentBrowserDrawer
      v-if="downloadContentInstance"
      :open="downloadContentBrowserOpen"
      :instance="downloadContentInstance"
      :initial-kind="downloadContentKind"
      :world-name="null"
      @close="downloadContentBrowserOpen = false"
    />
    <InstanceSettingsDrawer
      :open="instanceEditorOpen"
      :instance="selectedInstance"
      :tab="instanceEditorTab"
      :saving="instanceSaveState === 'saving'"
      :error="instanceSaveError"
      @close="closeInstanceEditor"
      @save="saveInstance"
      @open-directory="openDirectory('instance')"
      @browse-versions="instanceEditorOpen = false; beginAddInstance()"
    />
    <LogDetailDrawer
      :open="logPanelOpen"
      :log="activeLog"
      :loading="logReadState === 'loading'"
      :error="logReadError"
      @close="closeLogPanel"
      @delete="deleteActiveLog"
    />
    <Teleport to="body">
      <div
        v-if="instanceMenu"
        class="instance-menu-overlay"
        @pointerdown.self="closeInstanceMenu()"
        @contextmenu.self.prevent="closeInstanceMenu()"
        @keydown.esc.stop.prevent="closeInstanceMenu(true)"
      >
        <div
          ref="instanceMenuPanel"
          class="instance-menu"
          role="group"
          :aria-label="`实例操作 · ${instanceMenu.instance.name}`"
          :style="{ left: `${instanceMenu.x}px`, top: `${instanceMenu.y}px` }"
        >
          <button type="button" :disabled="!instanceMenu.instance.versionDirectory || instanceMenu.instance.installation.state !== 'ready' || launchState !== 'idle'" @click="runInstanceMenuAction('launch')">启动</button>
          <button type="button" :disabled="instanceSaveState === 'saving'" @click="runInstanceMenuAction('settings')">实例设置</button>
          <button type="button" :disabled="!instanceMenu.instance.versionDirectory" @click="runInstanceMenuAction('directory')">打开游戏目录</button>
          <button type="button" :disabled="!instanceMenu.instance.versionDirectory || instanceMenu.instance.source === 'external' || instanceSaveState === 'saving'"
            :title="instanceMenu.instance.source === 'external' ? '请在原启动器复制后，再添加该版本' : undefined" @click="runInstanceMenuAction('duplicate')">复制实例</button>
        </div>
      </div>
    </Teleport>
  </div>
</template>
