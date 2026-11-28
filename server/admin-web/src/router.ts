import { createRouter, createWebHistory, type RouteRecordRaw } from 'vue-router'
import { api, setUnauthorizedHandler } from './api'
import { session, signedIn, signedOut } from './session'
import type { Me } from './types'
import AppLayout from './layouts/AppLayout.vue'

declare module 'vue-router' {
  interface RouteMeta {
    title?: string
    group?: string // breadcrumb parent (运营 / 计费 / 系统)
    icon?: string
    public?: boolean
    parent?: string // route name highlighted in the menu
  }
}

// The left menu, in order. Each entry is a route below.
export const menu: { group: string; items: { name: string; title: string; icon: string }[] }[] = [
  { group: '', items: [{ name: 'dashboard', title: '概览', icon: 'dashboard' }] },
  {
    group: '运营',
    items: [
      { name: 'users', title: '用户', icon: 'users' },
      { name: 'tasks', title: '任务', icon: 'task' },
    ],
  },
  {
    group: '计费',
    items: [
      { name: 'pricing', title: '价格和积分', icon: 'price' },
      { name: 'costs', title: '成本和收入', icon: 'chart' },
    ],
  },
  {
    group: '系统',
    items: [
      { name: 'vendors', title: '服务商', icon: 'plug' },
      { name: 'releases', title: '版本发布', icon: 'rocket' },
      { name: 'logs', title: '操作日志', icon: 'log' },
    ],
  },
]

const routes: RouteRecordRaw[] = [
  { path: '/login', name: 'login', component: () => import('./views/LoginView.vue'), meta: { title: '登录', public: true } },
  {
    path: '/',
    component: AppLayout,
    redirect: '/dashboard',
    children: [
      { path: 'dashboard', name: 'dashboard', component: () => import('./views/DashboardView.vue'), meta: { title: '概览', icon: 'dashboard' } },
      { path: 'users', name: 'users', component: () => import('./views/UsersView.vue'), meta: { title: '用户', group: '运营', icon: 'users' } },
      {
        path: 'users/:id(\\d+)',
        name: 'user',
        component: () => import('./views/UserView.vue'),
        meta: { title: '用户详情', group: '运营', parent: 'users', icon: 'user' },
      },
      { path: 'tasks', name: 'tasks', component: () => import('./views/TasksView.vue'), meta: { title: '任务', group: '运营', icon: 'task' } },
      { path: 'pricing', name: 'pricing', component: () => import('./views/PricingView.vue'), meta: { title: '价格和积分', group: '计费', icon: 'price' } },
      { path: 'costs', name: 'costs', component: () => import('./views/CostsView.vue'), meta: { title: '成本和收入', group: '计费', icon: 'chart' } },
      { path: 'vendors', name: 'vendors', component: () => import('./views/VendorsView.vue'), meta: { title: '服务商', group: '系统', icon: 'plug' } },
      { path: 'releases', name: 'releases', component: () => import('./views/ReleasesView.vue'), meta: { title: '版本发布', group: '系统', icon: 'rocket' } },
      { path: 'logs', name: 'logs', component: () => import('./views/LogsView.vue'), meta: { title: '操作日志', group: '系统', icon: 'log' } },
      { path: ':rest(.*)*', name: 'notfound', component: () => import('./views/NotFoundView.vue'), meta: { title: '页面不存在' } },
    ],
  },
]

export const router = createRouter({
  history: createWebHistory('/admin/'),
  routes,
  scrollBehavior: () => ({ top: 0 }),
})

router.beforeEach(async (to) => {
  if (!session.checked) {
    try {
      const me = await api.get<Me>('/me')
      if (me.username) signedIn(me)
      else signedOut()
    } catch {
      signedOut()
    }
  }
  if (to.meta.public) {
    return session.username && to.name === 'login' ? { name: 'dashboard' } : true
  }
  if (!session.username) {
    return { name: 'login', query: to.fullPath === '/dashboard' || to.fullPath === '/' ? {} : { redirect: to.fullPath } }
  }
  return true
})

router.afterEach((to) => {
  document.title = (to.meta.title ? to.meta.title + ' · ' : '') + 'AICut 管理后台'
})

setUnauthorizedHandler(() => {
  const here = router.currentRoute.value
  if (!here.meta.public) router.replace({ name: 'login', query: { redirect: here.fullPath } })
})
