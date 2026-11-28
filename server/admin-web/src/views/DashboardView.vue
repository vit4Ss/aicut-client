<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { api, tryRun } from '@/api'
import { session } from '@/session'
import { ago, money, pct, taskKind, taskStatus, trend, vendorType, initial } from '@/format'
import type { Overview } from '@/types'
import StatCard from '@/components/StatCard.vue'
import BarChart from '@/components/BarChart.vue'
import EmptyState from '@/components/EmptyState.vue'
import RiIcon from '@/components/RiIcon.vue'

const data = ref<Overview>()
const loading = ref(true)

onMounted(async () => {
  data.value = await tryRun(() => api.get<Overview>('/dashboard'))
  loading.value = false
})

const greeting = computed(() => {
  const h = Number(new Intl.DateTimeFormat('zh-CN', { timeZone: 'Asia/Shanghai', hour: 'numeric', hourCycle: 'h23' }).format(new Date()))
  if (h < 5) return '夜深了'
  if (h < 11) return '早上好'
  if (h < 13) return '中午好'
  if (h < 18) return '下午好'
  return '晚上好'
})
const today = new Intl.DateTimeFormat('zh-CN', { timeZone: 'Asia/Shanghai', dateStyle: 'full' }).format(new Date())

const days = computed(() => data.value?.finance.series ?? [])
const td = computed(() => days.value[days.value.length - 1] ?? { income: 0, cost: 0 })
const yd = computed(() => days.value[days.value.length - 2] ?? { income: 0, cost: 0 })
const userTrend = computed(() => trend(data.value?.users_today ?? 0, data.value?.users_yesterday ?? 0))
const incomeTrend = computed(() => trend(td.value.income, yd.value.income))
const costTrend = computed(() => trend(td.value.cost, yd.value.cost))
const chart = computed(() => ({
  labels: days.value.map((d) => d.day.slice(5)),
  series: [
    { name: '积分收入', data: days.value.map((d) => d.income), color: '#5d87ff' },
    { name: '服务商成本', data: days.value.map((d) => d.cost), color: '#9fdcff' },
  ],
}))
</script>

<template>
  <div v-loading="loading">
    <div class="page-head">
      <div>
        <h1>{{ greeting }}，{{ session.username }}</h1>
        <p>今天是 {{ today }}。下面是今天和最近 14 天的情况（北京时间）。</p>
      </div>
    </div>

    <template v-if="data">
      <div class="grid g4">
        <StatCard label="用户总数" :value="data.users" icon="users" :trend="userTrend.text" :up="userTrend.up" :foot="`今日新增 ${data.users_today} · 较昨天`" />
        <StatCard label="今日积分收入（元）" :value="money(td.income)" icon="wallet" foot="较昨天" :trend="incomeTrend.text" :up="incomeTrend.up" />
        <StatCard label="今日服务商成本（元）" :value="money(td.cost)" icon="funds" foot="较昨天" :trend="costTrend.text" :up="!costTrend.up || td.cost === yd.cost" />
        <StatCard
          label="进行中的任务"
          :value="data.active_tasks"
          icon="task"
          :foot="`今日提交 ${data.tasks_today} · 失败`"
          :trend="String(data.failed_today)"
          :up="data.failed_today === 0"
        />
      </div>

      <div class="grid g21">
        <div class="art-card">
          <div class="card-head">
            <div><h2>收入和成本</h2><p>最近 14 天，单位：元</p></div>
            <span class="sp" />
            <div class="legend"><span><i />积分收入</span><span><i class="s2" />服务商成本</span></div>
          </div>
          <BarChart :labels="chart.labels" :series="chart.series" unit=" 元" />
          <div class="chart-sum">
            <span>14 天收入 <b>¥{{ money(data.finance.income) }}</b></span>
            <span>成本 <b>¥{{ money(data.finance.cost) }}</b></span>
            <span>毛利 <b :class="data.finance.margin < 0 ? 'text-danger' : 'text-success'">¥{{ money(data.finance.margin) }}</b></span>
            <span>用户手上还有 <b>{{ data.balance }}</b> 积分</span>
          </div>
        </div>
        <div class="art-card">
          <div class="card-head"><div><h2>积分花在哪</h2><p>最近 14 天 · 共 {{ data.finance.credits }} 积分</p></div></div>
          <div v-if="data.finance.shares.length" class="share">
            <div v-for="s in data.finance.shares" :key="s.name" class="share-row">
              <div class="top"><span>{{ s.name }}</span><span>{{ s.credits }} 积分 · {{ pct(s.pct) }}</span></div>
              <el-progress :percentage="s.pct" :show-text="false" :stroke-width="6" />
            </div>
          </div>
          <EmptyState v-else text="最近 14 天还没有人花积分" icon="pie" />
        </div>
      </div>

      <div class="grid g21">
        <div class="art-card">
          <div class="card-head">
            <h2>最近任务</h2><span class="sp" />
            <router-link class="more" to="/tasks">全部任务<RiIcon name="right" /></router-link>
          </div>
          <el-table :data="data.tasks" empty-text="还没有任务">
            <el-table-column label="任务" min-width="160">
              <template #default="{ row }">{{ taskKind(row.kind) }}<span class="sub mono">{{ row.id }}</span></template>
            </el-table-column>
            <el-table-column label="用户" width="80">
              <template #default="{ row }"><router-link :to="`/users/${row.user_id}`">{{ row.user_id }}</router-link></template>
            </el-table-column>
            <el-table-column label="状态" width="100">
              <template #default="{ row }"><el-tag :type="taskStatus(row.status).type">{{ taskStatus(row.status).label }}</el-tag></template>
            </el-table-column>
            <el-table-column label="进度" min-width="160">
              <template #default="{ row }">
                <el-progress
                  :percentage="Math.round(row.progress * 100)"
                  :status="row.status === 'succeeded' ? 'success' : row.status === 'failed' ? 'exception' : undefined"
                  :stroke-width="6"
                />
              </template>
            </el-table-column>
            <el-table-column label="提交时间" width="120">
              <template #default="{ row }"><span class="text-muted">{{ ago(row.created_at) }}</span></template>
            </el-table-column>
          </el-table>
        </div>
        <div class="stack">
          <div class="art-card">
            <div class="card-head">
              <h2>服务商</h2><span class="sp" />
              <router-link class="more" to="/vendors">去设置<RiIcon name="right" /></router-link>
            </div>
            <div class="vendor-list">
              <div v-for="v in data.vendors" :key="v.name" class="vendor-row">
                <span class="vlogo" :class="v.name">{{ initial(v.title) }}</span>
                <div class="name">{{ v.title }}<small>{{ v.use }}</small></div>
                <el-tag :type="vendorType(v)"><i class="dot" />{{ v.status }}</el-tag>
              </div>
            </div>
          </div>
          <div class="art-card">
            <div class="card-head">
              <h2>最近改动</h2><span class="sp" />
              <router-link class="more" to="/logs">全部<RiIcon name="right" /></router-link>
            </div>
            <el-timeline v-if="data.logs.length">
              <el-timeline-item v-for="(l, i) in data.logs" :key="i" :timestamp="ago(l.created_at)" placement="top" color="#5d87ff" hollow>
                <div class="tl-what">{{ l.admin }} · {{ l.action }}<small v-if="l.target">{{ l.target }}</small></div>
              </el-timeline-item>
            </el-timeline>
            <EmptyState v-else text="还没有改过东西" />
          </div>
        </div>
      </div>
    </template>
  </div>
</template>
