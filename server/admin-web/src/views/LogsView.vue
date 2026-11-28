<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { api, tryRun } from '@/api'
import { actionType, fmtTime, initial } from '@/format'
import { ri } from '@/ri'
import type { LogEntry } from '@/types'
import RiIcon from '@/components/RiIcon.vue'

const logs = ref<LogEntry[]>([])
const loading = ref(true)
const q = ref('')
const page = ref(1)
const pageSize = ref(20)

async function load() {
  loading.value = true
  const res = await tryRun(() => api.get<{ logs: LogEntry[] }>('/logs'))
  if (res) logs.value = res.logs
  loading.value = false
}
onMounted(load)

const filtered = computed(() => {
  const k = q.value.trim().toLowerCase()
  if (!k) return logs.value
  return logs.value.filter((l) => [l.admin, l.action, l.target, l.detail].some((s) => s.toLowerCase().includes(k)))
})
const rows = computed(() => filtered.value.slice((page.value - 1) * pageSize.value, page.value * pageSize.value))
</script>

<template>
  <div class="art-card">
    <div class="table-toolbar">
      <div><h2 style="font-size: 16px">操作日志</h2><span class="text-muted small">管理员在后台做的每一次修改和登录，最近 300 条</span></div>
      <span class="sp" />
      <el-input v-model="q" placeholder="搜操作、对象、内容" :prefix-icon="ri('search')" clearable style="width: 240px" @input="page = 1" />
      <button class="hbtn" type="button" title="刷新" @click="load"><RiIcon name="refresh" /></button>
    </div>
    <el-table v-loading="loading" :data="rows" empty-text="没有记录">
      <el-table-column label="时间" width="160"><template #default="{ row }">{{ fmtTime(row.created_at) }}</template></el-table-column>
      <el-table-column label="管理员" width="150">
        <template #default="{ row }"><div class="cell-user"><span class="avatar">{{ initial(row.admin) }}</span>{{ row.admin }}</div></template>
      </el-table-column>
      <el-table-column label="操作" width="120">
        <template #default="{ row }"><el-tag :type="actionType(row.action)">{{ row.action }}</el-tag></template>
      </el-table-column>
      <el-table-column prop="target" label="对象" width="140" show-overflow-tooltip />
      <el-table-column label="内容" min-width="260">
        <template #default="{ row }"><span class="mono text-muted" style="word-break: break-all">{{ row.detail }}</span></template>
      </el-table-column>
    </el-table>
    <div class="table-foot">
      <el-pagination
        v-model:current-page="page"
        v-model:page-size="pageSize"
        :page-sizes="[20, 50, 100]"
        :total="filtered.length"
        layout="total, sizes, prev, pager, next"
        background
        hide-on-single-page
      />
    </div>
  </div>
</template>
