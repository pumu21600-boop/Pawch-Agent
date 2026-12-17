/**
 * Pawch Host Plugin SDK (ES module mount) & Bridge Type Definitions.
 * Imported raw by PluginMakerModal to keep plugin generation aligned with host contracts.
 */

export interface HostPluginInitPayload {
  theme: 'dark' | 'light';
  themeMode: 'dark' | 'light' | 'system';
  selStyle: string;
  sessionId: string | null;
  sessionTitle: string;
  workspace: string;
  appVersion: { version?: string } | null;
  ext?: {
    name: string;
    title: string;
    dir?: string;
    perms?: string[];
  };
}

export interface HostPluginContext {
  call<T = unknown>(method: string, params?: Record<string, unknown>): Promise<T>;
  api(url: string, init?: RequestInit): Promise<Response>;
  onInit(cb: (payload: HostPluginInitPayload) => void): void;
  initPayload: HostPluginInitPayload;
}

export interface HostPluginModule {
  mount(root: HTMLElement, ctx: HostPluginContext): void | (() => void);
}
