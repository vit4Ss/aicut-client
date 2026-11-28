<script setup lang="ts">
import { computed, onMounted, reactive, ref } from 'vue'
import { useRoute } from 'vue-router'
import { ElMessage, ElMessageBox } from 'element-plus'
import { api, tryRun } from '@/api'
import { ago, fmtTime, initial, ledgerKind, signed } from '@/format'
import { setTabTitle } from '@/tabs'
import { ri } from '@/ri'
import type { LedgerEntry, Message, NewToken, Token, User } from '@/types'
import RiIcon from '@/components/RiIcon.vue'
import TokenDialog from '@/components/TokenDialog.vue'

const route = useRoute()
const id = Number(route.params.id)
const user = ref<User>()
const tokens = ref<Token[]>([])
const ledger = ref<LedgerEntry[]>([])
const loading = ref(true)
const notFound = ref(false)

async function load() {
  try {
    const res = await api.get<{ user: User; tokens: Token[]; ledger: LedgerEntry[] }>(`/users/${id}`)
    user.value = res.user
    tokens.value = res.tokens
    ledger.value = res.ledger
    plan.plan = res.user.plan
    plan.expires = res.user.plan_expires
    setTabTitle(route.fullPath, res.user.name)
  } catch (e) {
    notFound.value = true
    ElMessage.error(e instanceof Error ? e.message : String(e))
  }
  loading.value = false
}
onMounted(load)

// 调整积分
const adj = reactive<{ amount: number | undefined; note: string }>({ amount: undefined, note: '' })
const adjusting = ref(false)
async function adjust() {
  if (!adj.amount) return ElMessage.warning('积分要填非 0 的整数，减少就填负数')
  if (!adj.note.trim()) return ElMessage.warning('请写原因，用户能在积分明细里看到')
  adjusting.value = true
  const res = await tryRun(() => api.post<Message>(`/users/${id}/adjust`, adj))
  adjusting.value = false
  if (res) {
    ElMessage.success(res.message)
    adj.amount = undefined
    adj.note = ''
    load()
  }
}

// 套餐
const plan = reactive({ plan: '', expires: '' })
const savingPlan = ref(false)
async function savePlan() {
  savingPlan.value = true
  const res = await tryRun(() => api.put<Message>(`/users/${id}/plan`, { plan: plan.plan, expires: plan.expires || '' }))
  savingPlan.value = false
  if (res) {
    ElMessage.success(res.message)
    load()
  }
}

async function setDisabled(disabled: boolean) {
  if (disabled) {
    try {
      await ElMessageBox.confirm(`停用「${user.value?.name}」？停用后它的所有令牌马上不能用，积分保留，可以随时再启用。`, '停用账号', {
        confirmButtonText: '停用',
        cancelButtonText: '取消',
        type: 'warning',
        confirmButtonClass: 'el-button--danger',
      })
    } catch {
      return
    }
  }
  const res = await tryRun(() => api.put<Message>(`/users/${id}/disabled`, { disabled }))
  if (res) {
    ElMessage.success(res.message)
    load()
  }
}

// 令牌
const label = ref('')
const created = ref<NewToken>()
const tokenOpen = ref(false)
async function newToken() {
  const res = await tryRun(() => api.post<NewToken>(`/users/${id}/tokens`, { label: label.value }))
  if (res) {
    created.value = res
    tokenOpen.value = true
    label.value = ''
    load()
  }
}
async function revoke(t: Token) {
  try {
    await ElMessageBox.confirm(`作废令牌「${t.label}」？用它的电脑马上连不上，需要新建一个令牌。`, '作废令牌', {
      confirmButtonText: '作废',
      cancelButtonText: '取消',
      type: 'warning',
      confirmButtonClass: 'el-button--danger',
    })
  } catch {
    return
  }
  const res = await tryRun(() => api.post<Message>(`/users/${id}/tokens/${t.id}/revoke`))
  if (res) {
    ElMessage.success(res.message)
    load()
  }
}

const page = ref(1)
const rows = computed(() => ledger.value.slice((page.value - 1) * 10, page.value * 10))
</script>

<template>
  <div v-loading="loading">
    <div class="page-head">
      <el-button :icon="ri('back')" @click="$router.push('/users')">返回用户列表</el-button>
    </div>
    <el-empty v-if="notFound" description="没有这个用户" />
    <div v-if="user" class="grid g12">
      <div class="art-card profile">
        <span class="avatar lg" :class="['', 'c1', 'c2', 'c3', 'c4'][user.id % 5]">{{ initial(user.name) }}</span>
        <h2>{{ user.name }}</h2>
        <div class="tags">
          <el-tag>{{ user.plan }}</el-tag>
          <el-tag :type="user.disabled ? 'danger' : 'success'"><i class="dot" />{{ user.disabled ? '已停用' : '正常' }}</el-tag>
        </div>
        <div class="nums">
          <div><b>{{ user.credits }}</b><span>可用积分</span></div>
          <div><b>{{ user.frozen }}</b><span>冻结中</span></div>
        </div>
        <dl class="kv">
          <dt>用户 ID</dt><dd>{{ user.id }}</dd>
          <dt>套餐到期</dt><dd>{{ user.plan_expires || '不限' }}</dd>
          <dt>手机号</dt><dd>{{ user.phone || '—' }}</dd>
          <dt>创建时间</dt><dd>{{ fmtTime(user.created_at) }}</dd>
          <dt>备注</dt><dd>{{ user.note || '—' }}</dd>
        </dl>
      </div>

      <div class="stack">
        <div class="grid g2" style="margin: 0">
          <div class="art-card">
            <div class="card-head"><div><h2>调整积分</h2><p>加积分填正数，扣积分填负数</p></div></div>
            <el-form novalidate label-position="top" @submit.prevent="adjust">
              <el-form-item label="数量" required>
                <el-input-number align="left" v-model="adj.amount" :step="100" placeholder="+100 或 -50" controls-position="right" />
              </el-form-item>
              <el-form-item label="原因" required>
                <el-input v-model="adj.note" placeholder="用户能在积分明细里看到" />
              </el-form-item>
              <div style="text-align: right">
                <el-button type="primary" native-type="submit" :loading="adjusting">确认调整</el-button>
              </div>
            </el-form>
          </div>
          <div class="art-card">
            <div class="card-head"><div><h2>套餐和账号</h2><p>会显示在用户的客户端里，目前不影响扣费</p></div></div>
            <el-form novalidate label-position="top" @submit.prevent="savePlan">
              <div class="grid g2" style="gap: 12px; margin: 0">
                <el-form-item label="套餐" required><el-input v-model="plan.plan" /></el-form-item>
                <el-form-item label="到期日期">
                  <el-date-picker v-model="plan.expires" type="date" value-format="YYYY-MM-DD" placeholder="不限" style="width: 100%" />
                </el-form-item>
              </div>
              <div style="text-align: right">
                <el-button type="primary" native-type="submit" :loading="savingPlan">保存套餐</el-button>
              </div>
            </el-form>
            <div class="divider" />
            <div class="row">
              <span class="text-muted small sp">{{ user.disabled ? '账号已停用，令牌都不能用' : '停用后这个用户的令牌立刻不能用，积分保留' }}</span>
              <el-button v-if="user.disabled" @click="setDisabled(false)">启用账号</el-button>
              <el-button v-else type="danger" plain :icon="ri('forbid')" @click="setDisabled(true)">停用账号</el-button>
            </div>
          </div>
        </div>

        <div class="art-card">
          <div class="card-head">
            <div><h2>访问令牌</h2><p>填进 AICut「设置 · AI 与云端 · 访问令牌」。一台电脑一个，丢了就作废</p></div>
            <span class="sp" />
            <el-input v-model="label" placeholder="备注，如：张三的电脑" style="width: 200px" @keyup.enter="newToken" />
            <el-button type="primary" :icon="ri('add')" @click="newToken">新建令牌</el-button>
          </div>
          <el-table :data="tokens" empty-text="没有令牌">
            <el-table-column prop="id" label="ID" width="70" />
            <el-table-column prop="label" label="备注" min-width="140" />
            <el-table-column label="创建" width="160"><template #default="{ row }">{{ fmtTime(row.created_at) }}</template></el-table-column>
            <el-table-column label="最近使用" width="130">
              <template #default="{ row }"><span class="text-muted">{{ row.last_used_at ? ago(row.last_used_at) : '没用过' }}</span></template>
            </el-table-column>
            <el-table-column label="状态" width="100">
              <template #default="{ row }">
                <el-tag v-if="row.revoked_at" type="info">已作废</el-tag>
                <el-tag v-else type="success"><i class="dot" />有效</el-tag>
              </template>
            </el-table-column>
            <el-table-column label="操作" width="80">
              <template #default="{ row }">
                <button v-if="!row.revoked_at" class="act del" type="button" title="作废" @click="revoke(row as Token)"><RiIcon name="delete" /></button>
              </template>
            </el-table-column>
          </el-table>
        </div>

        <div class="art-card">
          <div class="card-head"><div><h2>积分明细</h2><p>最近 100 笔</p></div></div>
          <el-table :data="rows" empty-text="没有记录">
            <el-table-column label="时间" width="160"><template #default="{ row }">{{ fmtTime(row.created_at) }}</template></el-table-column>
            <el-table-column label="类型" width="110">
              <template #default="{ row }"><el-tag :type="ledgerKind(row.kind).type">{{ ledgerKind(row.kind).label }}</el-tag></template>
            </el-table-column>
            <el-table-column label="积分" width="90" align="right">
              <template #default="{ row }"><span class="num" :class="row.amount < 0 ? 'text-danger' : 'text-success'">{{ signed(row.amount) }}</span></template>
            </el-table-column>
            <el-table-column prop="balance_after" label="余额" width="90" align="right" />
            <el-table-column label="收费项" min-width="140"><template #default="{ row }">{{ row.item_name || row.item }}</template></el-table-column>
            <el-table-column label="数量" width="70" align="right"><template #default="{ row }">{{ row.quantity || '' }}</template></el-table-column>
            <el-table-column prop="note" label="说明" min-width="160" show-overflow-tooltip />
          </el-table>
          <div class="table-foot">
            <el-pagination v-model:current-page="page" :page-size="10" :total="ledger.length" layout="total, prev, pager, next" background hide-on-single-page />
          </div>
        </div>
      </div>
    </div>

    <TokenDialog v-if="created" v-model="tokenOpen" :token="created.token" :user-name="created.user.name" />
  </div>
</template>
