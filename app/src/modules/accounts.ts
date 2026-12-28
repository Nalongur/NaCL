import { computed, ref } from 'vue';
import type { MicrosoftAccount, OfflineProfile } from '../types.ts';

type Invoke = <T>(command: string, args?: Record<string, unknown>) => Promise<T>;

/** Owns identity selection, auth requests, editor state and obsolete async results. */
export function createAccounts(invoke: Invoke, confirm: (message: string) => boolean | Promise<boolean>) {
  const offlineProfile = ref<OfflineProfile | null>(null);
  const offlineEditorOpen = ref(false);
  const offlineUsername = ref('');
  const offlineProfileState = ref<'idle' | 'saving'>('idle');
  const offlineProfileError = ref('');
  const microsoftAccount = ref<MicrosoftAccount | null>(null);
  const accountMode = ref<'microsoft' | 'offline'>('offline');
  const accountsReady = ref(false);
  const microsoftLoginState = ref<'idle' | 'waiting' | 'signing-out'>('idle');
  const microsoftLoginError = ref('');
  let disposed = false;
  let microsoftGeneration = 0;
  let offlineGeneration = 0;

  const activeMinecraftSkin = computed(() =>
    microsoftAccount.value?.skins.find(skin => skin.state.toLowerCase() === 'active')
      ?? microsoftAccount.value?.skins[0] ?? null);
  const activeMinecraftCape = computed(() =>
    microsoftAccount.value?.capes.find(cape => cape.state.toLowerCase() === 'active') ?? null);
  const usingMicrosoftAccount = computed(() => accountMode.value === 'microsoft' && microsoftAccount.value !== null);
  const launchIdentity = computed(() => {
    if (!accountsReady.value || microsoftLoginState.value !== 'idle' || offlineProfileState.value !== 'idle') return null;
    const playerId = usingMicrosoftAccount.value ? microsoftAccount.value?.minecraftId : offlineProfile.value?.uuid;
    return playerId ? { mode: accountMode.value, playerId } : null;
  });
  const currentAccountName = computed(() => usingMicrosoftAccount.value
    ? microsoftAccount.value?.minecraftName ?? 'Microsoft' : offlineProfile.value?.username ?? '未登录');
  const currentAccountStatus = computed(() => usingMicrosoftAccount.value
    ? activeMinecraftCape.value ? `Microsoft 正版 · ${activeMinecraftCape.value.alias || '已启用披风'}` : 'Microsoft 正版 · 官方皮肤'
    : offlineProfile.value ? '离线档案' : '需要登录');

  function openOfflineEditor() {
    offlineUsername.value = offlineProfile.value?.username ?? '';
    offlineProfileError.value = '';
    offlineEditorOpen.value = true;
  }
  function closeOfflineEditor() {
    if (offlineProfileState.value === 'saving') return;
    offlineEditorOpen.value = false;
    offlineProfileError.value = '';
  }
  async function connectMicrosoft() {
    if (disposed || microsoftLoginState.value !== 'idle') return;
    const generation = ++microsoftGeneration;
    microsoftLoginState.value = 'waiting';
    microsoftLoginError.value = '';
    try {
      const account = await invoke<MicrosoftAccount>('login_microsoft');
      if (disposed || generation !== microsoftGeneration) return;
      microsoftAccount.value = account;
      accountMode.value = 'microsoft';
    } catch (error) {
      if (!disposed && generation === microsoftGeneration) microsoftLoginError.value = typeof error === 'string' ? error : 'Microsoft 登录失败';
    } finally {
      if (!disposed && generation === microsoftGeneration) microsoftLoginState.value = 'idle';
    }
  }
  async function logoutMicrosoft() {
    if (disposed || microsoftLoginState.value !== 'idle' || !microsoftAccount.value) return;
    const account = microsoftAccount.value;
    if (!await confirm(`退出 Microsoft 正版账号 ${account.minecraftName} 并删除本机保存的登录凭据？`)) return;
    if (disposed || microsoftAccount.value !== account || microsoftLoginState.value !== 'idle') return;
    const generation = ++microsoftGeneration;
    microsoftLoginState.value = 'signing-out';
    microsoftLoginError.value = '';
    try {
      await invoke('logout_microsoft', { playerId: account.minecraftId });
      if (disposed || generation !== microsoftGeneration) return;
      microsoftAccount.value = null;
      accountMode.value = 'offline';
    } catch (error) {
      if (!disposed && generation === microsoftGeneration) microsoftLoginError.value = typeof error === 'string' ? error : '无法退出 Microsoft 账号';
    } finally {
      if (!disposed && generation === microsoftGeneration) microsoftLoginState.value = 'idle';
    }
  }
  function useOfflineAccount() {
    if (usingMicrosoftAccount.value && offlineProfile.value) accountMode.value = 'offline';
    else openOfflineEditor();
  }
  function useMicrosoftAccount() {
    if (microsoftAccount.value) accountMode.value = 'microsoft';
    else void connectMicrosoft();
  }
  function skinLayerStyle(layer: 'face' | 'hat') {
    const url = activeMinecraftSkin.value?.url;
    return url ? {
      backgroundImage: `url("${url.replace(/"/g, '%22')}")`,
      backgroundSize: '800% 800%',
      backgroundPosition: layer === 'face' ? '14.2857% 14.2857%' : '71.4286% 14.2857%',
    } : {};
  }
  async function saveOfflineProfile() {
    if (disposed || offlineProfileState.value !== 'idle') return;
    const generation = ++offlineGeneration;
    offlineProfileState.value = 'saving';
    offlineProfileError.value = '';
    try {
      const profile = await invoke<OfflineProfile>('save_offline_profile', {
        username: offlineUsername.value, expectedId: offlineProfile.value?.uuid ?? null,
      });
      if (disposed || generation !== offlineGeneration) return;
      offlineProfile.value = profile;
      accountMode.value = 'offline';
      offlineEditorOpen.value = false;
    } catch (error) {
      if (!disposed && generation === offlineGeneration) offlineProfileError.value = typeof error === 'string' ? error : '保存离线档案失败';
    } finally {
      if (!disposed && generation === offlineGeneration) offlineProfileState.value = 'idle';
    }
  }
  async function loadOfflineProfile() {
    const generation = ++offlineGeneration;
    try {
      const profile = await invoke<OfflineProfile | null>('get_offline_profile');
      if (!disposed && generation === offlineGeneration) offlineProfile.value = profile;
    } catch (error) {
      if (!disposed && generation === offlineGeneration) offlineProfileError.value = typeof error === 'string' ? error : '无法读取离线档案';
    }
  }
  async function loadMicrosoftAccount() {
    const generation = ++microsoftGeneration;
    try {
      const account = await invoke<MicrosoftAccount | null>('get_microsoft_account');
      if (disposed || generation !== microsoftGeneration) return;
      microsoftAccount.value = account;
      accountMode.value = account ? 'microsoft' : 'offline';
    } catch (error) {
      if (disposed || generation !== microsoftGeneration) return;
      accountMode.value = 'offline';
      microsoftLoginError.value = typeof error === 'string' ? error : '无法读取 Microsoft 账号';
    }
  }
  async function loadAccounts() {
    accountsReady.value = false;
    await Promise.all([loadOfflineProfile(), loadMicrosoftAccount()]);
    if (!disposed) accountsReady.value = true;
  }
  function dispose() {
    disposed = true;
    accountsReady.value = false;
  }

  return {
    offlineProfile, offlineEditorOpen, offlineUsername, offlineProfileState, offlineProfileError,
    microsoftAccount, accountMode, microsoftLoginState, microsoftLoginError,
    activeMinecraftSkin, activeMinecraftCape, usingMicrosoftAccount, currentAccountName, currentAccountStatus,
    openOfflineEditor, closeOfflineEditor, connectMicrosoft, logoutMicrosoft,
    useOfflineAccount, useMicrosoftAccount, skinLayerStyle, saveOfflineProfile,
    loadOfflineProfile, loadMicrosoftAccount, loadAccounts, accountsReady, launchIdentity, dispose,
  };
}
