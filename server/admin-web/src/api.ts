import { ElMessage } from 'element-plus'
import { session, signedOut } from './session'

export class ApiError extends Error {
  status: number
  constructor(message: string, status: number) {
    super(message)
    this.status = status
  }
}

let onUnauthorized: () => void = () => {}
export function setUnauthorizedHandler(fn: () => void) {
  onUnauthorized = fn
}

async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
  const headers: Record<string, string> = {}
  const form = body instanceof FormData
  if (body !== undefined && !form) headers['Content-Type'] = 'application/json'
  if (method !== 'GET' && session.csrf) headers['X-CSRF-Token'] = session.csrf
  let res: Response
  try {
    res = await fetch('/admin/api' + path, {
      method,
      headers,
      credentials: 'same-origin',
      body: body === undefined ? undefined : form ? (body as FormData) : JSON.stringify(body),
    })
  } catch {
    throw new ApiError('连不上服务器，请检查网络', 0)
  }
  let data: unknown = null
  try {
    data = await res.json()
  } catch {
    /* empty or not JSON */
  }
  if (res.status === 401 && path !== '/login') {
    signedOut()
    onUnauthorized()
  }
  if (!res.ok) {
    const msg = (data as { error?: string } | null)?.error || `请求失败（${res.status}）`
    throw new ApiError(msg, res.status)
  }
  return data as T
}

export const api = {
  get: <T>(path: string) => request<T>('GET', path),
  post: <T>(path: string, body: unknown = {}) => request<T>('POST', path, body),
  put: <T>(path: string, body: unknown = {}) => request<T>('PUT', path, body),
  del: <T>(path: string) => request<T>('DELETE', path),
  upload: <T>(path: string, form: FormData) => request<T>('POST', path, form),
}

// tryRun runs an API call, shows its error as a message and returns undefined on failure.
export async function tryRun<T>(fn: () => Promise<T>): Promise<T | undefined> {
  try {
    return await fn()
  } catch (e) {
    if (!(e instanceof ApiError && e.status === 401)) {
      ElMessage.error(e instanceof Error ? e.message : String(e))
    }
    return undefined
  }
}
