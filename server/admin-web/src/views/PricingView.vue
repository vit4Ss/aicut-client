<script setup lang="ts">
import { onMounted, reactive, ref } from 'vue'
import { ElMessage } from 'element-plus'
import { api, tryRun } from '@/api'
import { ago, fmtTime } from '@/format'
import type { CreditRules, Message, PriceChange, PriceItem } from '@/types'
import RiIcon from '@/components/RiIcon.vue'
import EmptyState from '@/components/EmptyState.vue'

const items = ref<PriceItem[]>([])
const changes = ref<PriceChange[]>([])
const rules = reactive<CreditRules>({ credit_yuan: 0.1, signup_bonus: 0, usd_cny: 7.2 })
const loading = ref(true)

async function load() {
  const res = await tryRun(() => api.get<{ items: PriceItem[]; changes: PriceChange[]; rules: CreditRules }>('/pricing'))
  if (res) {
    items.value = res.items
    changes.value = res.changes
    Object.assign(rules, res.rules)
  }
  loading.value = false
}
onMounted(load)

// 修改收费项
const dlg = ref(false)
const saving = ref(false)
const edit = reactive<PriceItem>({ code: '', name: '', unit: '', price: 0, min_charge: 0, free_daily: 0, round_up: false, enabled: true, updated_at: '' })
function openEdit(it: PriceItem) {
  Object.assign(edit, it)
  dlg.value = true
}
async function save() {
  if (!edit.name.trim() || !edit.unit.trim()) return ElMessage.warning('名称和单位不能为空')
  saving.value = true
  const res = await tryRun(() => api.put<Message>(`/pricing/${edit.code}`, edit))
  saving.value = false
  if (res) {
    dlg.value = false
    ElMessage.success(res.message)
    load()
  }
}

const savingRules = ref(false)
async function saveRules() {
  savingRules.value = true
  const res = await tryRun(() => api.put<Message>('/settings', rules))
  savingRules.value = false
  if (res) ElMessage.success(res.message)
}
</script>

<template>
  <div v-loading="loading">
    <div class="art-card">
      <div class="card-head"><div><h2>收费项</h2><p>改了马上生效，客户端 5 分钟内刷新；已经提交的任务按提交时的价格算</p></div></div>
      <el-alert type="info" :closable="false" show-icon style="margin-bottom: 16px">
        <b>每天免费</b>：每个用户每天（北京时间）免费的数量。超过以后，单价大于 0 就按单价收费；单价是 0 就不让再用，到明天恢复。每天免费和单价都填 0 = 一直免费、不限次数。<br />
        <b>按整单位</b>：比如按分钟收费时，不足 1 分钟按 1 分钟算。<b>最低收费</b>：一次只要收费，至少收这么多积分。
      </el-alert>
      <el-table :data="items">
        <el-table-column label="收费项" min-width="220">
          <template #default="{ row }"><b style="font-weight: 500">{{ row.name }}</b><span class="sub mono">{{ row.code }}</span></template>
        </el-table-column>
        <el-table-column label="单价" width="140" align="right">
          <template #default="{ row }"><span v-if="row.price">{{ row.price }} 积分 / {{ row.unit }}</span><span v-else class="text-muted">0</span></template>
        </el-table-column>
        <el-table-column label="最低收费" width="100" align="right">
          <template #default="{ row }"><span v-if="row.min_charge">{{ row.min_charge }} 积分</span><span v-else class="text-muted">—</span></template>
        </el-table-column>
        <el-table-column label="每天免费" width="100" align="right">
          <template #default="{ row }"><span v-if="row.free_daily">{{ row.free_daily }} {{ row.unit }}</span><span v-else class="text-muted">—</span></template>
        </el-table-column>
        <el-table-column label="按整单位" width="90">
          <template #default="{ row }"><el-tag v-if="row.round_up">是</el-tag><span v-else class="text-muted">否</span></template>
        </el-table-column>
        <el-table-column label="状态" width="90">
          <template #default="{ row }"><el-tag :type="row.enabled ? 'success' : 'info'"><i class="dot" />{{ row.enabled ? '启用' : '停用' }}</el-tag></template>
        </el-table-column>
        <el-table-column label="更新时间" width="160"><template #default="{ row }"><span class="text-muted">{{ fmtTime(row.updated_at) }}</span></template></el-table-column>
        <el-table-column label="操作" width="80" fixed="right">
          <template #default="{ row }"><button class="act edit" type="button" title="修改" @click="openEdit(row as PriceItem)"><RiIcon name="edit" /></button></template>
        </el-table-column>
      </el-table>
    </div>

    <div class="grid g21">
      <div class="art-card" style="align-self: start">
        <div class="card-head"><div><h2>积分规则</h2><p>积分和人民币的换算、新用户赠送</p></div></div>
        <el-form novalidate label-position="top" @submit.prevent="saveRules">
          <div class="grid" style="grid-template-columns: repeat(auto-fill, minmax(200px, 1fr)); gap: 16px; margin: 0">
            <el-form-item label="1 积分等于（元）" required>
              <el-input-number align="left" v-model="rules.credit_yuan" :min="0.001" :step="0.01" :precision="3" controls-position="right" />
            </el-form-item>
            <el-form-item label="新用户赠送（积分）" required>
              <el-input-number align="left" v-model="rules.signup_bonus" :min="0" :step="10" controls-position="right" />
            </el-form-item>
            <el-form-item label="美元汇率（元 / 美元）" required>
              <el-input-number align="left" v-model="rules.usd_cny" :min="0.01" :step="0.1" :precision="2" controls-position="right" />
              <div class="form-hint">只用来算服务商成本</div>
            </el-form-item>
          </div>
          <div style="text-align: right">
            <el-button type="primary" native-type="submit" :loading="savingRules">保存规则</el-button>
          </div>
        </el-form>
      </div>
      <div class="art-card">
        <div class="card-head"><div><h2>修改记录</h2><p>最近 30 次价格修改</p></div></div>
        <el-timeline v-if="changes.length">
          <el-timeline-item v-for="(c, i) in changes" :key="i" :timestamp="ago(c.created_at)" placement="top" color="#5d87ff" hollow>
            <div class="tl-what">{{ c.admin }} 改了「{{ c.name }}」<small>{{ c.diff.length ? c.diff.join('；') : '没有改动' }}</small></div>
          </el-timeline-item>
        </el-timeline>
        <EmptyState v-else text="还没有改过价格" />
      </div>
    </div>

    <el-dialog v-model="dlg" width="540px" align-center>
      <template #header><span class="el-dialog__title">修改收费项</span>&nbsp;<span class="mono text-muted">{{ edit.code }}</span></template>
      <el-form novalidate label-position="top" @submit.prevent="save">
        <el-form-item label="名称" required><el-input v-model="edit.name" /></el-form-item>
        <div class="grid g2" style="gap: 0 16px; margin: 0">
          <el-form-item label="单价（积分）" required>
            <el-input-number align="left" v-model="edit.price" :min="0" :step="0.5" :precision="3" controls-position="right" />
          </el-form-item>
          <el-form-item label="单位" required><el-input v-model="edit.unit" /></el-form-item>
          <el-form-item label="最低收费（积分）">
            <el-input-number align="left" v-model="edit.min_charge" :min="0" controls-position="right" />
          </el-form-item>
          <el-form-item :label="`每天免费（${edit.unit || '次'}）`">
            <el-input-number align="left" v-model="edit.free_daily" :min="0" controls-position="right" />
          </el-form-item>
        </div>
        <div class="row" style="gap: 28px">
          <el-switch v-model="edit.round_up" active-text="按整单位收费" />
          <el-switch v-model="edit.enabled" active-text="启用" />
        </div>
      </el-form>
      <template #footer>
        <el-button @click="dlg = false">取消</el-button>
        <el-button type="primary" :loading="saving" @click="save">保存</el-button>
      </template>
    </el-dialog>
  </div>
</template>
