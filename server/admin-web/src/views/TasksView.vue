<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { ElMessage, ElMessageBox } from 'element-plus'
import { api, tryRun } from '@/api'
import { ago, fmtTime, taskKind, taskStatus } from '@/format'
import type { Message, Task } from '@/types'
import RiIcon from '@/components/RiIcon.vue'

const status = ref('')
const list = ref<Task[]>([])
const limit = ref(200)
const loading = ref(false)
const auto = ref(true)
let timer: number | undefined

async function load(quiet = false) {
  if (!quiet) loading.value = true
  const res = await tryRun(() => api.get<{ tasks: Task[]; limit: number }>('/tasks' + (status.value ? '?status=' + status.value : '')))
  if (res) {
    list.value = res.tasks
    limit.value = res.limit
  }
  loading.value = false
}

const active = computed(() => list.value.some((t) => t.status === 'queued' || t.status === 'running'))

onMounted(() => {
  load()
  timer = window.setInterval(() => auto.value && active.value && !document.hidden && load(true), 5000)
})
onBeforeUnmount(() => clearInterval(timer))
watch(status, () => load())

async function cancel(t: Task) {
  try {
    await ElMessageBox.confirm(`取消这个任务？冻结的 ${t.credits_frozen} 积分会全部退回用户。`, '取消任务', {
      confirmButtonText: '取消任务',
      cancelButtonText: '不取消',
      type: 'warning',
      confirmButtonClass: 'el-button--danger',
    })
  } catch {
    return
  }
  const res = await tryRun(() => api.post<Message>(`/tasks/${t.id}/cancel`))
  if (res) {
    ElMessage.success(res.message)
    load()
  }
}
</script>

<template>
  <div class="art-card">
    <div class="table-toolbar">
      <el-radio-group v-model="status">
        <el-radio-button value="">全部</el-radio-button>
        <el-radio-button value="queued">排队中</el-radio-button>
        <el-radio-button value="running">进行中</el-radio-button>
        <el-radio-button value="failed">失败</el-radio-button>
        <el-radio-button value="succeeded">完成</el-radio-button>
        <el-radio-button value="canceled">已取消</el-radio-button>
      </el-radio-group>
      <span class="sp" />
      <el-checkbox v-model="auto">有任务在跑时每 5 秒刷新</el-checkbox>
      <span class="count">{{ list.length }} 个任务{{ list.length >= limit ? `（只显示最新的 ${limit} 个）` : '' }}</span>
      <button class="hbtn" type="button" title="刷新" @click="load()"><RiIcon name="refresh" /></button>
    </div>
    <el-table v-loading="loading" :data="list" empty-text="没有任务">
      <el-table-column label="任务" min-width="170">
        <template #default="{ row }">{{ taskKind(row.kind) }}<span class="sub mono">{{ row.id }}</span></template>
      </el-table-column>
      <el-table-column label="用户" width="80">
        <template #default="{ row }"><router-link :to="`/users/${row.user_id}`">{{ row.user_id }}</router-link></template>
      </el-table-column>
      <el-table-column label="状态" width="100">
        <template #default="{ row }"><el-tag :type="taskStatus(row.status).type">{{ taskStatus(row.status).label }}</el-tag></template>
      </el-table-column>
      <el-table-column label="进度" min-width="170">
        <template #default="{ row }">
          <el-progress
            :percentage="Math.round(row.progress * 100)"
            :status="row.status === 'succeeded' ? 'success' : row.status === 'failed' ? 'exception' : undefined"
            :stroke-width="6"
          />
        </template>
      </el-table-column>
      <el-table-column prop="credits_frozen" label="冻结" width="70" align="right" />
      <el-table-column prop="credits_used" label="实扣" width="70" align="right" />
      <el-table-column prop="attempts" label="次数" width="70" align="right" />
      <el-table-column prop="error" label="原因" min-width="200" show-overflow-tooltip />
      <el-table-column label="提交" width="160"><template #default="{ row }">{{ fmtTime(row.created_at) }}</template></el-table-column>
      <el-table-column label="更新" width="110">
        <template #default="{ row }"><span class="text-muted">{{ ago(row.updated_at) }}</span></template>
      </el-table-column>
      <el-table-column label="操作" width="80" fixed="right">
        <template #default="{ row }">
          <button v-if="row.status === 'queued' || row.status === 'running'" class="act del" type="button" title="取消并退积分" @click="cancel(row as Task)">
            <RiIcon name="close" />
          </button>
        </template>
      </el-table-column>
    </el-table>
  </div>
</template>
