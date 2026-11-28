import { reactive, watch } from 'vue'

// 多标签页 (Art Design Pro's work tabs): pages opened in this browser tab, kept for the session.
export interface WorkTab {
  path: string
  name: string
  title: string
}

const KEY = 'aicut-tabs'
const home: WorkTab = { path: '/dashboard', name: 'dashboard', title: '概览' }

function load(): WorkTab[] {
  try {
    const list = JSON.parse(sessionStorage.getItem(KEY) || '[]') as WorkTab[]
    return [home, ...list.filter((t) => t.path !== home.path)]
  } catch {
    return [home]
  }
}

export const tabs = reactive<{ list: WorkTab[] }>({ list: load() })

watch(
  () => tabs.list,
  (list) => {
    try {
      sessionStorage.setItem(KEY, JSON.stringify(list))
    } catch {
      /* ignore */
    }
  },
  { deep: true },
)

export function openTab(t: WorkTab) {
  const i = tabs.list.findIndex((x) => x.path === t.path)
  if (i >= 0) tabs.list[i] = { ...tabs.list[i], name: t.name }
  else tabs.list.push(t)
}

// setTabTitle: a page names its own tab (the user page uses the user's name).
export function setTabTitle(path: string, title: string) {
  const t = tabs.list.find((x) => x.path === path)
  if (t) t.title = title
}

// closeTab returns the tab to show next when the closed one was showing.
export function closeTab(path: string): WorkTab | undefined {
  const i = tabs.list.findIndex((x) => x.path === path)
  if (i <= 0) return undefined
  tabs.list.splice(i, 1)
  return tabs.list[Math.min(i, tabs.list.length - 1)]
}

export function closeOthers(path: string) {
  tabs.list = tabs.list.filter((t) => t.path === home.path || t.path === path)
}

export function closeAll() {
  tabs.list = [home]
}
