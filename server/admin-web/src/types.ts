// Shapes returned by the Go admin API (server/internal/admin). Times are RFC 3339 strings.

export interface Me {
  username: string
  csrf: string
}

export interface Message {
  message: string
}

export interface User {
  id: number
  name: string
  phone: string
  plan: string
  plan_expires: string // YYYY-MM-DD or ''
  credits: number
  frozen: number
  disabled: boolean
  note: string
  created_at: string
}

export interface Token {
  id: number
  label: string
  created_at: string
  last_used_at: string | null
  revoked_at: string | null
}

export interface LedgerEntry {
  id: number
  kind: string
  amount: number
  balance_after: number
  item: string
  item_name: string
  quantity: number
  task_id: string
  note: string
  created_at: string
}

export interface NewToken {
  user: User
  token: string
}

export interface Task {
  id: string
  user_id: number
  kind: string
  status: 'queued' | 'running' | 'succeeded' | 'failed' | 'canceled'
  progress: number
  error: string
  credits_frozen: number
  credits_used: number
  attempts: number
  created_at: string
  updated_at: string
}

export interface PriceItem {
  code: string
  name: string
  unit: string
  price: number
  min_charge: number
  free_daily: number
  round_up: boolean
  enabled: boolean
  updated_at: string
}

export interface PriceChange {
  code: string
  name: string
  admin: string
  diff: string[]
  created_at: string
}

export interface CreditRules {
  credit_yuan: number
  signup_bonus: number
  usd_cny: number
}

export interface Vendor {
  name: string
  title: string
  use: string
  default_base: string
  key_url: string
  enabled: boolean
  base: string
  key_hint: string
  key_broken: boolean
  ready: boolean
  status: string
  updated_at: string | null
  updated_by: string
  fields: VendorField[]
  options: Record<string, string>
  presets: VendorPreset[]
}

export interface VendorField {
  key: string
  label: string
  placeholder: string
  hint: string
  required: boolean
}

export interface VendorPreset {
  name: string
  base: string
  key_url: string
  options: Record<string, string>
}

export interface DayTotal {
  day: string
  cost: number
  income: number
  margin: number
  calls: number
}

export interface Finance {
  days: number
  series: DayTotal[]
  usage: { day: string; item: string; name: string; credits: number; yuan: number }[]
  costs: { day: string; provider: string; endpoint: string; calls: number; ok: number; cost_usd: number }[]
  shares: { name: string; credits: number; pct: number }[]
  yuan: number
  rate: number
  income: number
  cost: number
  margin: number
  calls: number
  ok: number
  credits: number
}

export interface LogEntry {
  admin: string
  action: string
  target: string
  detail: string
  created_at: string
}

export interface Overview {
  users: number
  users_today: number
  users_yesterday: number
  balance: number
  active_tasks: number
  failed_today: number
  tasks_today: number
  finance: Finance
  tasks: Task[]
  logs: LogEntry[]
  vendors: Vendor[]
}

export interface Release {
  id: number
  version: string
  os: string
  channel: 'stable' | 'beta'
  file: string
  size: number
  sha256: string
  commit: string
  notes: string
  withdrawn: boolean
  created_at: string
  published_at: string
  download: string
}

export interface ReleasesPage {
  releases: Release[]
  token_set: boolean
  latest_stable: string
  latest_beta: string
}
