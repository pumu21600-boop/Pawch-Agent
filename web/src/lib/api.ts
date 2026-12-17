export class ApiError extends Error {
  status: number;
  body: unknown;

  constructor(status: number, message: string, body?: unknown) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
    this.body = body;
  }
}

export async function requestJson<T = unknown>(
  url: string,
  init?: RequestInit,
  missingMsg = '服务端没有该接口，可能跑着旧版服务，请重启后重试'
): Promise<T> {
  let resp: Response;
  try {
    resp = await fetch(url, init);
  } catch (e: unknown) {
    const msg = e instanceof Error ? e.message : String(e);
    throw new ApiError(0, '服务连不上：' + msg);
  }
  const text = await resp.text();
  let data: Record<string, unknown> | null = null;
  if (text) {
    try {
      data = JSON.parse(text) as Record<string, unknown>;
    } catch {
      if (text.trimStart().startsWith('<') || resp.status === 404) {
        throw new ApiError(resp.status, missingMsg, text);
      }
      throw new ApiError(resp.status, `服务返回异常（HTTP ${resp.status}）`, text);
    }
  }
  if (!resp.ok) {
    throw new ApiError(
      resp.status,
      String((data && (data.error || data.message)) || `请求失败（HTTP ${resp.status}）`),
      data
    );
  }
  return (data ?? {}) as T;
}

export function apiGet<T = unknown>(url: string, init?: RequestInit): Promise<T> {
  return requestJson<T>(url, { ...init, method: init?.method ?? 'GET' });
}

export function apiPost<T = unknown>(url: string, body?: unknown, init?: RequestInit): Promise<T> {
  const headers = new Headers(init?.headers);
  if (body !== undefined && !headers.has('Content-Type')) {
    headers.set('Content-Type', 'application/json');
  }
  return requestJson<T>(url, {
    ...init,
    method: init?.method ?? 'POST',
    headers,
    body: body === undefined ? init?.body : JSON.stringify(body),
  });
}

export function apiPut<T = unknown>(url: string, body?: unknown, init?: RequestInit): Promise<T> {
  return apiPost<T>(url, body, { ...init, method: 'PUT' });
}

export function apiDelete<T = unknown>(url: string, init?: RequestInit): Promise<T> {
  return requestJson<T>(url, { ...init, method: 'DELETE' });
}

export async function apiFetchOk(url: string, init?: RequestInit): Promise<Response> {
  const resp = await fetch(url, init);
  if (!resp.ok) {
    const text = await resp.text().catch(() => '');
    let data: Record<string, unknown> | null = null;
    try {
      data = text ? (JSON.parse(text) as Record<string, unknown>) : null;
    } catch {}
    throw new ApiError(
      resp.status,
      String((data && (data.error || data.message)) || `HTTP ${resp.status}`),
      data ?? text
    );
  }
  return resp;
}
