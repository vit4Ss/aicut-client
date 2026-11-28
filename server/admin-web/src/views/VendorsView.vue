<script setup lang="ts">
import { onMounted, reactive, ref } from 'vue'
import { ElMessage } from 'element-plus'
import { api, tryRun } from '@/api'
import { fmtTime, initial, vendorType } from '@/format'
import { ri } from '@/ri'
import type { Message, Vendor } from '@/types'

interface Draft {
  enabled: boolean
  base: string
  key: string
  clear: boolean
  saving: boolean
  testing: boolean
}

const vendors = ref<Vendor[]>([])
const hasBox = ref(true)
const loading = ref(true)
const drafts = reactive<Record<string, Draft>>({})

async function load() {
  const res = await tryRun(() => api.get<{ vendors: Vendor[]; has_box: boolean }>('/vendors'))
  if (res) {
    vendors.value = res.vendors
    hasBox.value = res.has_box
    for (const v of res.vendors) drafts[v.name] = { enabled: v.enabled, base: v.base, key: '', clear: false, saving: false, testing: false }
  }
  loading.value = false
}
onMounted(load)

async function save(v: Vendor) {
  const d = drafts[v.name]!
  d.saving = true
  const res = await tryRun(() => api.put<Message>(`/vendors/${v.name}`, { enabled: d.enabled, base: d.base, key: d.key, clear: d.clear }))
  d.saving = false
  if (res) {
    ElMessage.success(res.message)
    load()
  }
}

async function test(v: Vendor) {
  const d = drafts[v.name]!
  d.testing = true
  const res = await tryRun(() => api.post<{ ok: boolean; message: string }>(`/vendors/${v.name}/test`))
  d.testing = false
  if (res) ElMessage({ type: res.ok ? 'success' : 'error', message: res.message, duration: res.ok ? 3000 : 7000 })
}
</script>

<template>
  <div v-loading="loading">
    <div class="page-head">
      <div><h1>服务商</h1><p>第三方接口的 Key 和地址。改了马上生效，不用重启</p></div>
    </div>
    <el-alert v-if="!hasBox" type="error" :closable="false" show-icon style="margin-bottom: 16px">
      服务器没有设置主密钥 AICUT_SECRET_KEY，Key 存不进去，也用不了。在服务器的 .env 里加一行 AICUT_SECRET_KEY=（用 openssl rand -base64 32 生成），重启后再来填。
    </el-alert>
    <el-alert type="primary" :closable="false" show-icon style="margin-bottom: 20px">
      Key 加密后存在数据库里（AES-256-GCM），解密用的主密钥只在服务器的 .env 里：数据库或备份泄露，Key 也不会泄露。这里<b>只能填、不能看</b>，保存后只显示最后 4 位。每次修改都记在操作日志里（不记 Key）。
    </el-alert>

    <div class="grid g2">
      <div v-for="v in vendors" :key="v.name" class="art-card vendor-card">
        <div class="card-head">
          <span class="vlogo" :class="v.name">{{ initial(v.title) }}</span>
          <div><h2>{{ v.title }}</h2><p>{{ v.use }}</p></div>
          <span class="sp" />
          <el-tag :type="vendorType(v)"><i class="dot" />{{ v.status }}</el-tag>
        </div>
        <el-form novalidate v-if="drafts[v.name]" label-position="top" @submit.prevent="save(v)">
          <el-form-item label="接口地址">
            <el-input v-model="drafts[v.name]!.base" :placeholder="v.default_base" clearable />
            <div class="form-hint">留空就用默认地址</div>
          </el-form-item>
          <el-form-item>
            <template #label>API Key <span v-if="v.key_hint" class="text-muted small">当前 Key 尾号 {{ v.key_hint }}</span></template>
            <el-input
              v-model="drafts[v.name]!.key"
              type="password"
              autocomplete="new-password"
              :placeholder="v.key_hint ? '不换就留空' : '粘贴 Key'"
              :prefix-icon="ri('key')"
            />
            <div class="form-hint">没有 Key？<a :href="v.key_url" target="_blank" rel="noreferrer">去 {{ v.title }} 申请</a></div>
          </el-form-item>
          <div class="row" style="gap: 24px; margin-bottom: 18px">
            <el-switch v-model="drafts[v.name]!.enabled" active-text="启用" />
            <el-checkbox v-if="v.key_hint" v-model="drafts[v.name]!.clear">删除已保存的 Key</el-checkbox>
          </div>
        </el-form>
        <div class="vendor-meta">
          <span class="text-muted">{{ v.updated_at ? `${fmtTime(v.updated_at)} · ${v.updated_by} 修改` : '还没有设置过' }}</span>
          <div class="row">
            <el-button :icon="ri('flashlight')" :disabled="!v.key_hint" :loading="drafts[v.name]?.testing" @click="test(v)">测试</el-button>
            <el-button type="primary" :loading="drafts[v.name]?.saving" @click="save(v)">保存</el-button>
          </div>
        </div>
      </div>
    </div>
    <el-alert type="info" :closable="false" show-icon>
      主密钥丢了或换了：这里的状态会变成「主密钥对不上」，把 Key 重新填一遍就行，别的数据不受影响。
    </el-alert>
  </div>
</template>
