// Times are shown in Beijing time (the server bills by Beijing days).
const parts = new Intl.DateTimeFormat('zh-CN', {
  timeZone: 'Asia/Shanghai',
  year: 'numeric',
  month: '2-digit',
  day: '2-digit',
  hour: '2-digit',
  minute: '2-digit',
  hourCycle: 'h23',
})

function bj(d: Date) {
  const p: Record<string, string> = {}
  for (const x of parts.formatToParts(d)) p[x.type] = x.value
  return p
}

export function fmtTime(iso: string | null | undefined): string {
  if (!iso) return ''
  const p = bj(new Date(iso))
  return `${p.year}-${p.month}-${p.day} ${p.hour}:${p.minute}`
}

export function fmtDay(iso: string): string {
  const p = bj(new Date(iso))
  return `${p.year}-${p.month}-${p.day}`
}

// ago: 刚刚 / 5 分钟前 / 3 小时前 / 昨天 15:04 / 11-02 15:04 / 2025-11-02
export function ago(iso: string | null | undefined): string {
  if (!iso) return ''
  const t = new Date(iso)
  const now = new Date()
  const s = (now.getTime() - t.getTime()) / 1000
  if (s < 60) return '刚刚'
  if (s < 3600) return `${Math.floor(s / 60)} 分钟前`
  const a = bj(t)
  const n = bj(now)
  const y = bj(new Date(now.getTime() - 86400000))
  const day = (p: Record<string, string>) => `${p.year}-${p.month}-${p.day}`
  if (day(a) === day(n)) return `${Math.floor(s / 3600)} 小时前`
  if (day(a) === day(y)) return `昨天 ${a.hour}:${a.minute}`
  if (a.year === n.year) return `${a.month}-${a.day} ${a.hour}:${a.minute}`
  return day(a)
}

export function money(n: number): string {
  return n.toFixed(2)
}

export function signed(n: number): string {
  return n > 0 ? `+${n}` : String(n)
}

export function pct(n: number, digits = 1): string {
  return `${Number(n.toFixed(digits))}%`
}

export function initial(s: string): string {
  const c = [...s.trim()][0]
  return c ? c.toUpperCase() : '?'
}

const statusMap: Record<string, [string, 'primary' | 'success' | 'warning' | 'danger' | 'info']> = {
  queued: ['排队中', 'warning'],
  running: ['进行中', 'primary'],
  succeeded: ['完成', 'success'],
  failed: ['失败', 'danger'],
  canceled: ['已取消', 'info'],
}

export function taskStatus(s: string) {
  const [label, type] = statusMap[s] || [s, 'info']
  return { label, type }
}

const kindNames: Record<string, string> = {
  analyze: 'AI 分析素材',
  cut_plan: 'AI 初剪',
  voice: 'AI 配音',
  music: 'AI 配乐',
}

export function taskKind(k: string): string {
  return kindNames[k] || k
}

const ledgerMap: Record<string, [string, 'primary' | 'success' | 'warning' | 'danger' | 'info']> = {
  signup: ['新用户赠送', 'success'],
  charge: ['扣费', 'primary'],
  freeze: ['冻结', 'warning'],
  refund: ['退回', 'success'],
  adjust: ['手动调整', 'info'],
  recharge: ['充值', 'success'],
}

export function ledgerKind(k: string) {
  const [label, type] = ledgerMap[k] || [k, 'info']
  return { label, type }
}

export function actionType(a: string): 'primary' | 'success' | 'warning' | 'danger' | 'info' {
  if (a === '登录') return 'info'
  if (a.startsWith('新建') || a.startsWith('启用')) return 'success'
  if (a.startsWith('停用') || a.startsWith('作废') || a.startsWith('取消')) return 'danger'
  if (a.startsWith('测试')) return 'warning'
  return 'primary'
}

export function vendorType(v: { ready: boolean; key_broken: boolean; key_hint: string }) {
  if (v.ready) return 'success'
  if (v.key_broken) return 'danger'
  if (!v.key_hint) return 'info'
  return 'warning'
}

export function trend(today: number, yesterday: number): { text: string; up: boolean } {
  if (yesterday === 0) return { text: today === 0 ? '持平' : '新增', up: true }
  const p = Math.round(((today - yesterday) / yesterday) * 100)
  return { text: `${p >= 0 ? '+' : ''}${p}%`, up: p >= 0 }
}

export async function copyText(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text)
    return true
  } catch {
    return false
  }
}
