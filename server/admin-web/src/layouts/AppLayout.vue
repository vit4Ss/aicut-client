<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { ElMessageBox } from 'element-plus'
import RiIcon from '@/components/RiIcon.vue'
import { menu } from '@/router'
import { prefs, toggleMenu, toggleTheme } from '@/prefs'
import { session, signedOut } from '@/session'
import { api, tryRun } from '@/api'
import { initial } from '@/format'
import { closeAll, closeOthers, closeTab, openTab, tabs } from '@/tabs'

const route = useRoute()
const router = useRouter()
const refreshKey = ref(0)
const drawer = ref(false)
const narrow = ref(false)
const fullscreen = ref(false)

const activeMenu = computed(() => (route.meta.parent as string) || (route.name as string))
const collapsed = computed(() => prefs.menuClosed && !narrow.value)
const crumbs = computed(() => {
  const list: { title: string; to?: string }[] = []
  if (route.meta.group) list.push({ title: route.meta.group })
  if (route.meta.parent) {
    const p = menu.flatMap((g) => g.items).find((i) => i.name === route.meta.parent)
    if (p) list.push({ title: p.title, to: '/' + p.name })
  }
  const tab = tabs.list.find((t) => t.path === route.fullPath)
  list.push({ title: tab?.title || route.meta.title || '' })
  return list
})

watch(
  () => route.fullPath,
  () => {
    drawer.value = false
    if (route.name && route.name !== 'notfound') {
      openTab({ path: route.fullPath, name: route.name as string, title: route.meta.title || '' })
    }
  },
  { immediate: true },
)

function go(name: string) {
  router.push({ name })
}

function onFold() {
  if (narrow.value) drawer.value = !drawer.value
  else toggleMenu()
}

function toggleFullscreen() {
  if (document.fullscreenElement) document.exitFullscreen()
  else document.documentElement.requestFullscreen?.()
}

function onTabClose(path: string) {
  const next = closeTab(path)
  if (next && path === route.fullPath) router.push(next.path)
}

function onTabCommand(cmd: string) {
  if (cmd === 'others') closeOthers(route.fullPath)
  if (cmd === 'all') {
    closeAll()
    router.push('/dashboard')
  }
  if (cmd === 'reload') refreshKey.value++
}

async function logout() {
  try {
    await ElMessageBox.confirm('确定退出登录？', '退出', { confirmButtonText: '退出', cancelButtonText: '取消', type: 'warning' })
  } catch {
    return
  }
  await tryRun(() => api.post('/logout'))
  signedOut()
  closeAll()
  router.replace({ name: 'login' })
}

function onUserCommand(cmd: string) {
  if (cmd === 'logout') logout()
  if (cmd === 'logs') go('logs')
}

const mq = window.matchMedia('(max-width: 1000px)')
const onMq = () => (narrow.value = mq.matches)
const onFs = () => (fullscreen.value = !!document.fullscreenElement)
onMounted(() => {
  onMq()
  mq.addEventListener('change', onMq)
  document.addEventListener('fullscreenchange', onFs)
})
onBeforeUnmount(() => {
  mq.removeEventListener('change', onMq)
  document.removeEventListener('fullscreenchange', onFs)
})
</script>

<template>
  <div class="layout" :class="{ 'menu-closed': collapsed, narrow, 'drawer-open': drawer }">
    <aside class="sidebar">
      <router-link to="/dashboard" class="brand">
        <span class="logo">AI</span>
        <b v-show="!collapsed">AICut 后台</b>
      </router-link>
      <el-scrollbar class="menu-scroll">
        <el-menu :default-active="activeMenu" :collapse="collapsed" :collapse-transition="false" class="side-menu" @select="go">
          <template v-for="g in menu" :key="g.group">
            <div v-if="g.group" class="menu-group">{{ collapsed ? '' : g.group }}</div>
            <el-menu-item v-for="it in g.items" :key="it.name" :index="it.name">
              <el-icon><RiIcon :name="it.icon" /></el-icon>
              <template #title>{{ it.title }}</template>
            </el-menu-item>
          </template>
        </el-menu>
      </el-scrollbar>
    </aside>
    <div class="mask" @click="drawer = false" />

    <div class="main">
      <header class="header">
        <button class="hbtn fold" type="button" title="收起 / 展开菜单" @click="onFold"><RiIcon name="fold" /></button>
        <button class="hbtn" type="button" title="刷新" @click="refreshKey++"><RiIcon name="refresh" /></button>
        <el-breadcrumb separator="/" class="crumbs">
          <el-breadcrumb-item v-for="(c, i) in crumbs" :key="i" :to="c.to">{{ c.title }}</el-breadcrumb-item>
        </el-breadcrumb>
        <span class="sp" />
        <button class="hbtn" type="button" :title="fullscreen ? '退出全屏' : '全屏'" @click="toggleFullscreen">
          <RiIcon :name="fullscreen ? 'fullscreen-exit' : 'fullscreen'" />
        </button>
        <button class="hbtn" type="button" title="切换浅色 / 深色" @click="toggleTheme"><RiIcon :name="prefs.dark ? 'sun' : 'moon'" /></button>
        <el-dropdown trigger="click" @command="onUserCommand">
          <span class="user-chip">
            <span class="avatar">{{ initial(session.username) }}</span>
            <span class="user-name">{{ session.username }}</span>
            <RiIcon name="down" />
          </span>
          <template #dropdown>
            <div class="user-head">
              <span class="avatar">{{ initial(session.username) }}</span>
              <div>
                <b>{{ session.username }}</b>
                <small>管理员 · 登录 12 小时内有效</small>
              </div>
            </div>
            <el-dropdown-menu>
              <el-dropdown-item command="logs"><RiIcon name="log" />&nbsp;操作日志</el-dropdown-item>
              <el-dropdown-item command="logout" divided><RiIcon name="logout" />&nbsp;退出登录</el-dropdown-item>
            </el-dropdown-menu>
          </template>
        </el-dropdown>
      </header>

      <div class="work-tabs">
        <el-scrollbar class="work-tabs-scroll">
          <div class="work-tabs-list">
            <router-link
              v-for="(t, i) in tabs.list"
              :key="t.path"
              :to="t.path"
              class="work-tab"
              :class="{ on: t.path === route.fullPath }"
            >
              {{ t.title }}
              <span v-if="i > 0" class="work-tab-x" title="关闭" @click.prevent.stop="onTabClose(t.path)"><RiIcon name="close" /></span>
            </router-link>
          </div>
        </el-scrollbar>
        <el-dropdown trigger="click" @command="onTabCommand">
          <button class="hbtn sm" type="button" title="标签页"><RiIcon name="more" /></button>
          <template #dropdown>
            <el-dropdown-menu>
              <el-dropdown-item command="reload">刷新当前页</el-dropdown-item>
              <el-dropdown-item command="others">关闭其他</el-dropdown-item>
              <el-dropdown-item command="all">关闭全部</el-dropdown-item>
            </el-dropdown-menu>
          </template>
        </el-dropdown>
      </div>

      <main class="page">
        <router-view v-slot="{ Component, route: r }">
          <transition name="page" mode="out-in">
            <component :is="Component" :key="r.fullPath + ':' + refreshKey" />
          </transition>
        </router-view>
      </main>
    </div>
  </div>
</template>
