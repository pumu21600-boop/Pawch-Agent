// 设置保存（防抖 + 卸载 keepalive 兜底）、配置管理、模型拉取与串行勾选队列控制器（从 App.svelte 拆出）。
// 遵循 Svelte 5 legacy 混写安全规则：所有响应式状态变更均通过 deps setter 回到 App.svelte 顶层赋值。

import { apiPost, apiPut } from '../api';

export interface ProviderPreset {
  id: string;
  default_base_url?: string;
}

export interface ConfigEntry {
  id: string;
  name?: string;
  thinking?: string;
  models?: string[];
  model?: string;
}

export interface SettingsControllerState {
  apiKey: string;
  baseUrl: string;
  savedBaseUrl: string;
  providerId: string;
  providers: ProviderPreset[];
  configs: ConfigEntry[];
  activeConfigId: string;
  model: string;
  savedModels: string[];
  fetchedModels: string[];
  composerConfigId: string;
}

export interface SettingsControllerDeps {
  getState: () => SettingsControllerState;
  setApiKey: (v: string) => void;
  setBaseUrl: (v: string) => void;
  setSavedKeyUrl: (v: string) => void;
  setSettingsMsg: (v: string) => void;
  setModel: (v: string) => void;
  setSavedModels: (v: string[]) => void;
  setFetchedModels: (v: string[]) => void;
  setModelModalOpen: (v: boolean) => void;
  setModelMenuOpen: (v: boolean) => void;
  setComposerConfigId: (v: string) => void;
  setComposerModel: (v: string) => void;
  getComposerThinkingForConfig?: (cfgId: string) => string | null;
  setComposerThinking: (v: string) => void;
  applyState: (s: Record<string, unknown>) => void;
  configLabel: (cfg: ConfigEntry) => string;
  confirmAsk: (msg: string) => Promise<boolean>;
  persistComposerModel: () => void;
  syncComposerFromConfig: (cfg: ConfigEntry | undefined) => void;
}

export function createSettingsController(deps: SettingsControllerDeps) {
  let autoSaveTimer: ReturnType<typeof setTimeout> | undefined;
  let pendingSave: Record<string, unknown> | null = null;
  let inFlightSave: Record<string, unknown> | null = null;
  let modelSaveChain: Promise<unknown> = Promise.resolve();

  function flashSaved() {
    deps.setSettingsMsg('已自动保存 ' + new Date().toTimeString().slice(0, 8));
  }

  async function sendSettings(body: Record<string, unknown>): Promise<boolean> {
    inFlightSave = body;
    try {
      const d = await apiPut<Record<string, unknown>>('/api/settings', body);
      if (d.error) {
        deps.setSettingsMsg(`保存失败: ${d.error}`);
        return false;
      }
      deps.setApiKey('');
      deps.applyState(d);
      flashSaved();
      return true;
    } catch (e) {
      deps.setSettingsMsg(`保存失败: ${e instanceof Error ? e.message : String(e)}`);
      return false;
    } finally {
      inFlightSave = null;
    }
  }

  function autoSave(fields: Record<string, unknown>, delay = 500) {
    if (autoSaveTimer !== undefined) clearTimeout(autoSaveTimer);
    pendingSave = { ...(pendingSave || {}), ...fields };
    autoSaveTimer = setTimeout(async () => {
      const body: Record<string, unknown> = { ...(pendingSave || {}) };
      const key = deps.getState().apiKey.trim();
      if (key) body.api_key = key;
      pendingSave = null;
      await sendSettings(body);
    }, delay);
  }

  async function flushPendingSave() {
    if (autoSaveTimer !== undefined) clearTimeout(autoSaveTimer);
    if (!pendingSave) return;
    const body: Record<string, unknown> = { ...pendingSave };
    pendingSave = null;
    const key = deps.getState().apiKey.trim();
    if (key) body.api_key = key;
    await sendSettings(body);
  }

  function flushPendingSaveOnHide() {
    const typedKey = deps.getState().apiKey.trim();
    const base = pendingSave || inFlightSave;
    if (!base && !typedKey) return;
    const body: Record<string, unknown> = { ...(base || {}) };
    if (typedKey) body.api_key = typedKey;
    pendingSave = null;
    if (autoSaveTimer !== undefined) clearTimeout(autoSaveTimer);
    try {
      fetch('/api/settings', {
        method: 'PUT',
        keepalive: true,
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(body),
      }).catch(() => {});
    } catch {}
  }

  async function clearKey() {
    await sendSettings({ clear_key: true });
    deps.setSavedKeyUrl('');
  }

  async function manageConfig(action: string, id?: string) {
    await flushPendingSave();
    const d = await apiPost<Record<string, unknown>>('/api/configs', { action, id });
    if (d.error) {
      deps.setSettingsMsg(`操作失败: ${d.error}`);
      return;
    }
    deps.applyState(d);
    flashSaved();
  }

  function newConfig() {
    void manageConfig('new');
  }

  async function deleteConfig() {
    const { configs, activeConfigId } = deps.getState();
    if (configs.length <= 1) {
      deps.setSettingsMsg('至少保留一套配置');
      return;
    }
    const cur = configs.find((c) => c.id === activeConfigId);
    const label = cur ? deps.configLabel(cur) : activeConfigId;
    if (!(await deps.confirmAsk(`删除配置「${label}」？\n该配置的密钥会一并删除，不可恢复。`))) return;
    void manageConfig('delete', activeConfigId);
  }

  function onProviderChange() {
    const { providers, providerId, baseUrl } = deps.getState();
    const p = providers.find((x) => x.id === providerId);
    const newBase = p?.default_base_url || '';
    const matchesPreset = providers.some((x) => x.default_base_url && x.default_base_url === baseUrl);
    if (!baseUrl || matchesPreset) {
      deps.setBaseUrl(newBase);
      autoSave({ provider_id: providerId, base_url: newBase });
    } else {
      autoSave({ provider_id: providerId });
    }
  }

  function queueModelSave<T>(fn: () => Promise<T>): Promise<T> {
    const next = modelSaveChain.then(fn, fn);
    modelSaveChain = next;
    return next;
  }

  async function fetchModels() {
    deps.setSettingsMsg('获取模型中…');
    await flushPendingSave();
    try {
      const { baseUrl, apiKey, savedBaseUrl } = deps.getState();
      const d = await apiPost<{ models?: string[]; error?: string }>('/api/models', {
        base_url: baseUrl,
        api_key: apiKey,
      });
      if (d.error) throw new Error(d.error);
      const models = d.models || [];
      deps.setFetchedModels(models);
      deps.setModelModalOpen(true);
      const norm = (u: string) => (u || '').trim().replace(/\/+$/, '');
      if (models.length && norm(baseUrl) === norm(savedBaseUrl)) {
        await queueModelSave(async () => {
          const cur = deps.getState();
          const keep = cur.savedModels.filter((m) => models.includes(m));
          if (keep.length === cur.savedModels.length) return;
          const prevModels = cur.savedModels;
          const prevModel = cur.model;
          const newModel = keep.includes(cur.model) ? cur.model : keep[0] || '';
          deps.setSavedModels(keep);
          deps.setModel(newModel);
          if (!(await sendSettings({ models: keep, model: newModel }))) {
            deps.setSavedModels(prevModels);
            deps.setModel(prevModel);
          }
        });
      }
      deps.setSettingsMsg('');
    } catch (e: unknown) {
      const msg = e instanceof Error ? e.message : String(e);
      deps.setSettingsMsg(`获取模型失败: ${msg}`);
    }
  }

  function isChecked(m: string): boolean {
    return deps.getState().savedModels.includes(m);
  }

  function toggleModel(m: string) {
    return queueModelSave(async () => {
      const cur = deps.getState();
      const prevModels = cur.savedModels;
      const prevModel = cur.model;
      const base = cur.fetchedModels.length
        ? cur.savedModels.filter((x) => cur.fetchedModels.includes(x))
        : cur.savedModels;
      const list = base.includes(m) ? base.filter((x) => x !== m) : [...base, m].sort();
      deps.setSavedModels(list);
      let newModel = cur.model;
      if (list.length && !list.includes(cur.model)) {
        newModel = list[0];
        deps.setModel(newModel);
      }
      if (!(await sendSettings({ models: list, model: newModel, api_key: cur.apiKey.trim() || undefined }))) {
        deps.setSavedModels(prevModels);
        deps.setModel(prevModel);
      }
    });
  }

  function selectAllModels() {
    return queueModelSave(async () => {
      const cur = deps.getState();
      const prevModels = cur.savedModels;
      const prevModel = cur.model;
      const list = [...cur.fetchedModels].sort();
      deps.setSavedModels(list);
      let newModel = cur.model;
      if (!list.includes(cur.model) && list.length) {
        newModel = list[0];
        deps.setModel(newModel);
      }
      if (!(await sendSettings({ models: list, model: newModel }))) {
        deps.setSavedModels(prevModels);
        deps.setModel(prevModel);
      }
    });
  }

  function selectNoModels() {
    return queueModelSave(async () => {
      const cur = deps.getState();
      const prevModels = cur.savedModels;
      const prevModel = cur.model;
      deps.setSavedModels([]);
      deps.setModel('');
      if (!(await sendSettings({ models: [], model: '' }))) {
        deps.setSavedModels(prevModels);
        deps.setModel(prevModel);
      }
    });
  }

  async function pickModel(m: string) {
    const prevModel = deps.getState().model;
    deps.setModel(m);
    deps.setModelMenuOpen(false);
    if (!(await sendSettings({ model: m }))) {
      deps.setModel(prevModel);
    }
  }

  function pickCrossModel(cfg: ConfigEntry, m: string) {
    deps.setModelMenuOpen(false);
    if (cfg.id !== deps.getState().composerConfigId) {
      const remembered = deps.getComposerThinkingForConfig?.(cfg.id);
      deps.setComposerThinking(
        typeof remembered === 'string'
          ? remembered
          : typeof cfg.thinking === 'string'
            ? cfg.thinking
            : ''
      );
    }
    deps.setComposerConfigId(cfg.id);
    deps.setComposerModel(m);
    deps.persistComposerModel();
    deps.syncComposerFromConfig(cfg);
  }

  return {
    flashSaved,
    autoSave,
    flushPendingSave,
    sendSettings,
    flushPendingSaveOnHide,
    clearKey,
    manageConfig,
    newConfig,
    deleteConfig,
    onProviderChange,
    fetchModels,
    isChecked,
    queueModelSave,
    toggleModel,
    selectAllModels,
    selectNoModels,
    pickModel,
    pickCrossModel,
  };
}
