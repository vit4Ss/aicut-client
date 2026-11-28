<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { api, tryRun } from '@/api'
import { money, pct, initial, vendorType } from '@/format'
import type { Finance, Vendor } from '@/types'
import StatCard from '@/components/StatCard.vue'
import BarChart from '@/components/BarChart.vue'
import RiIcon from '@/components/RiIcon.vue'

const days = ref(14)
const fin = ref<Finance>()
const vendors = ref<Vendor[]>([])
const loading = ref(true)
const tab = ref('days')

async function load() {
  loading.value = true
  const [f, v] = await Promise.all([
    tryRun(() => api.get<Finance>('/costs?days=' + days.value)),
    tryRun(() => api.get<{ vendors: Vendor[] }>('/vendors')),
  ])
  if (f) fin.value = f
  if (v) vendors.value = v.vendors
  loading.value = false
}
onMounted(load)
watch(days, load)

const okRate = computed(() => (fin.value && fin.value.calls ? (fin.value.ok * 100) / fin.value.calls : 100))
const chart = computed(() => {
  const s = fin.value?.series ?? []
  return {
    labels: s.map((d) => d.day.slice(5)),
    series: [
      { name: '积分收入', data: s.map((d) => d.income), color: '#5d87ff' },
      { name: '服务商成本', data: s.map((d) => d.cost), color: '#9fdcff' },
    ],
  }
})
const daysWithData = computed(() => [...(fin.value?.series ?? [])].reverse().filter((d) => d.income || d.cost || d.calls))
</script>

<template>
  <div v-loading="loading">
    <div class="page-head">
      <div>
        <h1>成本和收入</h1>
        <p v-if="fin">北京时间。收入按 1 积分 = {{ fin.yuan }} 元折算，成本按 1 美元 = {{ fin.rate }} 元折算</p>
      </div>
      <span class="sp" />
      <el-radio-group v-model="days">
        <el-radio-button :value="7">7 天</el-radio-button>
        <el-radio-button :value="14">14 天</el-radio-button>
        <el-radio-button :value="30">30 天</el-radio-button>
        <el-radio-button :value="90">90 天</el-radio-button>
      </el-radio-group>
    </div>

    <template v-if="fin">
      <div class="grid g4">
        <StatCard label="积分收入（元）" :value="money(fin.income)" icon="wallet" :foot="`${fin.credits} 积分`" />
        <StatCard label="服务商成本（元）" :value="money(fin.cost)" icon="funds" foot="TikHub 等是估算值，以账单为准" />
        <StatCard label="毛利（元）" :value="money(fin.margin)" icon="coins" foot="收入减成本" />
        <StatCard label="服务商调用（次）" :value="fin.calls" icon="plug" foot="成功率" :trend="pct(okRate)" :up="okRate >= 95" />
      </div>

      <div class="grid g21">
        <div class="art-card">
          <div class="card-head">
            <div><h2>每天收入和成本</h2><p>单位：元</p></div>
            <span class="sp" />
            <div class="legend"><span><i />积分收入</span><span><i class="s2" />服务商成本</span></div>
          </div>
          <BarChart :labels="chart.labels" :series="chart.series" unit=" 元" :height="280" />
        </div>
        <div class="art-card">
          <div class="card-head">
            <h2>服务商</h2><span class="sp" />
            <router-link class="more" to="/vendors">去设置<RiIcon name="right" /></router-link>
          </div>
          <div class="vendor-list">
            <div v-for="v in vendors" :key="v.name" class="vendor-row">
              <span class="vlogo" :class="v.name">{{ initial(v.title) }}</span>
              <div class="name">{{ v.title }}<small>{{ v.use }}</small></div>
              <el-tag :type="vendorType(v)"><i class="dot" />{{ v.status }}</el-tag>
            </div>
          </div>
        </div>
      </div>

      <div class="art-card">
        <el-tabs v-model="tab">
          <el-tab-pane label="每天汇总" name="days">
            <el-table :data="daysWithData" max-height="520" empty-text="没有数据">
              <el-table-column prop="day" label="日期" min-width="120" />
              <el-table-column label="积分收入（元）" align="right"><template #default="{ row }">{{ money(row.income) }}</template></el-table-column>
              <el-table-column label="服务商成本（元）" align="right"><template #default="{ row }">{{ money(row.cost) }}</template></el-table-column>
              <el-table-column label="毛利（元）" align="right">
                <template #default="{ row }"><span :class="row.margin < 0 ? 'text-danger' : 'text-success'">{{ money(row.margin) }}</span></template>
              </el-table-column>
              <el-table-column prop="calls" label="服务商调用" align="right" />
            </el-table>
          </el-tab-pane>
          <el-tab-pane label="积分消耗" name="usage">
            <el-table :data="fin.usage" max-height="520" empty-text="没有数据">
              <el-table-column prop="day" label="日期" width="130" />
              <el-table-column prop="name" label="收费项" min-width="200" />
              <el-table-column prop="credits" label="积分" align="right" />
              <el-table-column label="折合（元）" align="right"><template #default="{ row }">{{ money(row.yuan) }}</template></el-table-column>
            </el-table>
          </el-tab-pane>
          <el-tab-pane label="服务商调用" name="calls">
            <el-table :data="fin.costs" max-height="520" empty-text="没有数据">
              <el-table-column prop="day" label="日期" width="130" />
              <el-table-column prop="provider" label="服务商" width="110" />
              <el-table-column label="接口" min-width="280"><template #default="{ row }"><span class="mono text-muted">{{ row.endpoint }}</span></template></el-table-column>
              <el-table-column prop="calls" label="次数" width="80" align="right" />
              <el-table-column label="成功" width="80" align="right">
                <template #default="{ row }"><span :class="row.ok < row.calls ? 'text-danger' : ''">{{ row.ok }}</span></template>
              </el-table-column>
              <el-table-column label="成本（美元）" width="120" align="right"><template #default="{ row }">{{ row.cost_usd.toFixed(4) }}</template></el-table-column>
            </el-table>
          </el-tab-pane>
        </el-tabs>
      </div>
    </template>
  </div>
</template>
