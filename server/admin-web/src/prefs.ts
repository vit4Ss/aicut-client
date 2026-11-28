import { reactive, watch } from 'vue'

// Per-browser preferences: theme (light / dark / follow the system) and the folded menu.
type Theme = 'light' | 'dark' | 'auto'

function load(key: string, fallback: string) {
  try {
    return localStorage.getItem(key) || fallback
  } catch {
    return fallback
  }
}

function save(key: string, value: string) {
  try {
    localStorage.setItem(key, value)
  } catch {
    /* private mode */
  }
}

const media = window.matchMedia('(prefers-color-scheme: dark)')

export const prefs = reactive({
  theme: load('aicut-theme', 'auto') as Theme,
  menuClosed: load('aicut-menu', 'open') === 'closed',
  systemDark: media.matches,
  get dark(): boolean {
    return this.theme === 'dark' || (this.theme === 'auto' && this.systemDark)
  },
})

media.addEventListener('change', (e) => (prefs.systemDark = e.matches))

export function toggleTheme() {
  prefs.theme = prefs.dark ? 'light' : 'dark'
  save('aicut-theme', prefs.theme)
}

export function toggleMenu() {
  prefs.menuClosed = !prefs.menuClosed
  save('aicut-menu', prefs.menuClosed ? 'closed' : 'open')
}

watch(
  () => prefs.dark,
  (dark) => document.documentElement.classList.toggle('dark', dark),
  { immediate: true },
)
