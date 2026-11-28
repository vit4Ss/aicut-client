<script setup lang="ts">
import { computed, onMounted, reactive, ref } from 'vue'
import { useRouter } from 'vue-router'
import { ElMessage, type FormInstance, type FormRules } from 'element-plus'
import { api, tryRun } from '@/api'
import { fmtTime, initial } from '@/format'
import { ri } from '@/ri'
import type { NewToken, User } from '@/types'
import RiIcon from '@/components/RiIcon.vue'
import TokenDialog from '@/components/TokenDialog.vue'

const router = useRouter()
const users = ref<User[]>([])
const limit = ref(200)
const bonus = ref(0)
const loading = ref(false)
const q = ref('')
const searched = ref('')
const page = ref(1)
const pageSize = ref(20)

async function load() {
  loading.value = true
  const res = await tryRun(() =>
    api.get<{ users: User[]; limit: number; signup_bonus: number }>('/users' + (q.value ? '?q=' + encodeURIComponent(q.value) : '')),
  )
  if (res) {
    users.value = res.users
    limit.value = res.limit
    bonus.value = res.signup_bonus
    searched.value = q.value
    page.value = 1
  }
  loading.value = false
}
onMounted(load)

function reset() {
  q.value = ''
  load()
}

const rows = computed(() => users.value.slice((page.value - 1) * pageSize.value, page.value * pageSize.value))

// 新建用户
const dlg = ref(false)
const saving = ref(false)
const formRef = ref<FormInstance>()
const form = reactive<{ name: string; credits: number | undefined; note: string }>({ name: '', credits: undefined, note: '' })
const rules: FormRules = { name: [{ required: true, message: '请输入名称', trigger: 'blur' }] }
const created = ref<NewToken>()
const tokenOpen = ref(false)

function openNew() {
  form.name = ''
  form.credits = undefined
  form.note = ''
  dlg.value = true
}

async function create() {
  if (!(await formRef.value?.validate().catch(() => false))) return
  saving.value = true
  const res = await tryRun(() => api.post<NewToken>('/users', { name: form.name, credits: form.credits ?? null, note: form.note }))
  saving.value = false
  if (!res) return
  dlg.value = false
  created.value = res
  tokenOpen.value = true
  ElMessage.success(`已新建用户「${res.user.name}」`)
  load()
}
</script>

<template>
  <div>
    <div class="art-card search-card">
      <el-form novalidate @submit.prevent="load">
        <el-form-item label="关键词">
          <el-input v-model="q" placeholder="名称、手机号或 ID" :prefix-icon="ri('search')" clearable style="width: 300px" @clear="load" />
        </el-form-item>
        <span class="sp" />
        <el-form-item>
          <el-button @click="reset">重置</el-button>
          <el-button type="primary" native-type="submit" :icon="ri('search')">查询</el-button>
        </el-form-item>
      </el-form>
    </div>

    <div class="art-card">
      <div class="table-toolbar">
        <el-button type="primary" :icon="ri('user-add')" @click="openNew">新建用户</el-button>
        <span class="sp" />
        <span class="count">{{ searched ? `找到 ${users.length} 个` : `共 ${users.length} 个用户` }}</span>
        <button class="hbtn" type="button" title="刷新" @click="load"><RiIcon name="refresh" /></button>
      </div>
      <el-table v-loading="loading" :data="rows" :empty-text="searched ? `没有找到「${searched}」` : '还没有用户，点「新建用户」加一个'">
        <el-table-column label="用户" min-width="220">
          <template #default="{ row }">
            <div class="cell-user">
              <span class="avatar" :class="['', 'c1', 'c2', 'c3', 'c4'][row.id % 5]">{{ initial(row.name) }}</span>
              <router-link :to="`/users/${row.id}`"><b>{{ row.name }}</b><span v-if="row.phone" class="sub">{{ row.phone }}</span></router-link>
            </div>
          </template>
        </el-table-column>
        <el-table-column prop="id" label="ID" width="80" />
        <el-table-column label="套餐" width="110">
          <template #default="{ row }"><el-tag>{{ row.plan }}</el-tag></template>
        </el-table-column>
        <el-table-column prop="credits" label="积分" width="100" align="right" />
        <el-table-column prop="frozen" label="冻结中" width="90" align="right" />
        <el-table-column label="状态" width="100">
          <template #default="{ row }">
            <el-tag :type="row.disabled ? 'danger' : 'success'"><i class="dot" />{{ row.disabled ? '已停用' : '正常' }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column label="创建时间" width="160">
          <template #default="{ row }"><span class="text-muted">{{ fmtTime(row.created_at) }}</span></template>
        </el-table-column>
        <el-table-column prop="note" label="备注" min-width="160" show-overflow-tooltip />
        <el-table-column label="操作" width="80" fixed="right">
          <template #default="{ row }">
            <button class="act view" type="button" title="查看和管理" @click="router.push(`/users/${row.id}`)"><RiIcon name="view" /></button>
          </template>
        </el-table-column>
      </el-table>
      <div class="table-foot">
        <span v-if="users.length >= limit" class="text-muted small" style="margin-right: auto">只显示最新的 {{ limit }} 个，其他用户请用搜索找</span>
        <el-pagination
          v-model:current-page="page"
          v-model:page-size="pageSize"
          :page-sizes="[20, 50, 100]"
          :total="users.length"
          layout="total, sizes, prev, pager, next"
          background
          hide-on-single-page
        />
      </div>
    </div>

    <el-dialog v-model="dlg" title="新建用户" width="500px" align-center>
      <el-form novalidate ref="formRef" :model="form" :rules="rules" label-position="top" @submit.prevent="create">
        <el-form-item label="名称" prop="name"><el-input v-model="form.name" placeholder="比如店铺名" /></el-form-item>
        <el-form-item label="初始积分">
          <el-input-number align="left" v-model="form.credits" :min="0" :step="100" :placeholder="`留空 = 按新用户赠送 ${bonus}`" controls-position="right" />
        </el-form-item>
        <el-form-item label="备注"><el-input v-model="form.note" placeholder="只有后台看得到" /></el-form-item>
        <el-alert type="info" :closable="false" show-icon>建好后马上生成一个访问令牌，<b>只显示一次</b>，记得复制给用户。</el-alert>
      </el-form>
      <template #footer>
        <el-button @click="dlg = false">取消</el-button>
        <el-button type="primary" :loading="saving" @click="create">新建并生成令牌</el-button>
      </template>
    </el-dialog>

    <TokenDialog v-if="created" v-model="tokenOpen" :token="created.token" :user-name="created.user.name" />
  </div>
</template>
