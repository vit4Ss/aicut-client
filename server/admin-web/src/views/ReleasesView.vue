<script setup lang="ts">
import { onMounted, reactive, ref } from 'vue'
import { ElMessage, ElMessageBox } from 'element-plus'
import { api, tryRun } from '@/api'
import { copyText, fmtTime } from '@/format'
import type { Message, Release, ReleasesPage } from '@/types'
import RiIcon from '@/components/RiIcon.vue'

const page = ref<ReleasesPage>({ releases: [], token_set: false, latest_stable: '', latest_beta: '' })
const loading = ref(false)

async function load() {
  loading.value = true
  const res = await tryRun(() => api.get<ReleasesPage>('/releases'))
  if (res) page.value = res
  loading.value = false
}
onMounted(load)

function size(n: number): string {
  if (n >= 1 << 20) return (n / (1 << 20)).toFixed(1) + ' MB'
  if (n >= 1 << 10) return (n / (1 << 10)).toFixed(0) + ' KB'
  return n + ' B'
}

const abs = (path: string) => location.origin + path

async function copy(text: string) {
  if (await copyText(text)) ElMessage.success('已复制')
  else ElMessage.info(text)
}

// ---- upload token (CI)

const token = ref('')
const tokenOpen = ref(false)

async function newToken() {
  if (page.value.token_set) {
    try {
      await ElMessageBox.confirm('生成新的上传密钥后，旧密钥马上失效，GitHub 里的 AICUT_RELEASE_TOKEN 也要换成新的。', '换上传密钥', {
        confirmButtonText: '生成新密钥',
        cancelButtonText: '不换',
        type: 'warning',
      })
    } catch {
      return
    }
  }
  const res = await tryRun(() => api.post<{ token: string }>('/releases/token'))
  if (res) {
    token.value = res.token
    tokenOpen.value = true
    page.value.token_set = true
  }
}

// ---- upload by hand

const upOpen = ref(false)
const uploading = ref(false)
const up = reactive({ version: '', channel: 'beta', notes: '', file: null as File | null })

function pick(e: Event) {
  const f = (e.target as HTMLInputElement).files?.[0] ?? null
  up.file = f
  const m = f?.name.match(/(\d+\.\d+\.\d+)/)
  if (m && !up.version) up.version = m[1]
}

async function upload() {
  if (!up.file) return ElMessage.warning('先选安装包文件')
  if (!/^\d+\.\d+\.\d+$/.test(up.version.trim())) return ElMessage.warning('版本号写成 0.12.3 这样')
  const form = new FormData()
  form.append('version', up.version.trim())
  form.append('channel', up.channel)
  form.append('notes', up.notes)
  form.append('file', up.file, up.file.name)
  uploading.value = true
  const res = await tryRun(() => api.upload<Release>('/releases', form))
  uploading.value = false
  if (res) {
    ElMessage.success(`已上传 ${res.version}`)
    upOpen.value = false
    Object.assign(up, { version: '', channel: 'beta', notes: '', file: null })
    load()
  }
}

// ---- changes

async function save(r: Release, change: Partial<Pick<Release, 'channel' | 'notes' | 'withdrawn'>>, done: string) {
  const res = await tryRun(() => api.put<Release>(`/releases/${r.id}`, change))
  if (res) {
    ElMessage.success(done)
    load()
  }
}

async function promote(r: Release) {
  try {
    await ElMessageBox.confirm(`把 ${r.version} 发成正式版？所有用正式版的电脑下次检查更新时都会装上它。`, '发布正式版', {
      confirmButtonText: '发布',
      cancelButtonText: '取消',
      type: 'warning',
    })
  } catch {
    return
  }
  save(r, { channel: 'stable' }, `${r.version} 已是正式版`)
}

async function editNotes(r: Release) {
  let notes: string
  try {
    const res = await ElMessageBox.prompt('用户在「发现新版本」里看到的说明', `${r.version} 的更新说明`, {
      inputType: 'textarea',
      inputValue: r.notes,
      confirmButtonText: '保存',
      cancelButtonText: '取消',
    })
    notes = (res as { value: string }).value
  } catch {
    return
  }
  save(r, { notes }, '已保存')
}

async function remove(r: Release) {
  try {
    await ElMessageBox.confirm(`删除 ${r.version} 和它的安装包文件？`, '删除版本', {
      confirmButtonText: '删除',
      cancelButtonText: '取消',
      type: 'warning',
      confirmButtonClass: 'el-button--danger',
    })
  } catch {
    return
  }
  const res = await tryRun(() => api.del<Message>(`/releases/${r.id}`))
  if (res) {
    ElMessage.success(res.message)
    load()
  }
}
</script>

<template>
  <div class="release-top">
    <div class="art-card release-links">
      <h3>下载地址</h3>
      <p class="text-muted">第一次安装用这个地址下载；装好以后 AICut 会自己检查更新。</p>
      <div v-for="l in [{ label: '正式版', path: page.latest_stable }, { label: '内测版', path: page.latest_beta }]" :key="l.label" class="release-link">
        <span class="release-link-label">{{ l.label }}</span>
        <template v-if="l.path">
          <code class="mono">{{ abs(l.label === '正式版' ? '/download' : '/download?channel=beta') }}</code>
          <button class="hbtn" type="button" title="复制" @click="copy(abs(l.label === '正式版' ? '/download' : '/download?channel=beta'))"><RiIcon name="copy" /></button>
        </template>
        <span v-else class="text-muted">还没有</span>
      </div>
    </div>
    <div class="art-card release-links">
      <h3>自动上传</h3>
      <p class="text-muted">GitHub 每次构建 Windows 版后，用这个密钥把安装包传上来，先进「内测版」。</p>
      <div class="release-link">
        <el-tag :type="page.token_set ? 'success' : 'info'" disable-transitions>{{ page.token_set ? '已设置' : '没有设置' }}</el-tag>
        <el-button size="small" @click="newToken"><RiIcon name="key" />&nbsp;{{ page.token_set ? '换一个密钥' : '生成上传密钥' }}</el-button>
      </div>
    </div>
  </div>

  <div class="art-card">
    <div class="table-toolbar">
      <span class="text-muted">内测版只保留最近 8 个；正式版不会自动删除。</span>
      <span class="sp" />
      <el-button type="primary" @click="upOpen = true"><RiIcon name="upload" />&nbsp;上传安装包</el-button>
      <button class="hbtn" type="button" title="刷新" @click="load()"><RiIcon name="refresh" /></button>
    </div>
    <el-table v-loading="loading" :data="page.releases" empty-text="还没有版本">
      <el-table-column label="版本" min-width="130">
        <template #default="{ row }">
          <b>{{ row.version }}</b><span class="sub mono">{{ row.os }}</span>
        </template>
      </el-table-column>
      <el-table-column label="通道" width="100">
        <template #default="{ row }">
          <el-tag v-if="row.withdrawn" type="info" disable-transitions>已撤回</el-tag>
          <el-tag v-else-if="row.channel === 'stable'" type="success" disable-transitions>正式版</el-tag>
          <el-tag v-else type="warning" disable-transitions>内测版</el-tag>
        </template>
      </el-table-column>
      <el-table-column label="大小" width="90" align="right"><template #default="{ row }">{{ size(row.size) }}</template></el-table-column>
      <el-table-column label="代码" width="90">
        <template #default="{ row }"><span class="mono">{{ row.commit.slice(0, 7) || '—' }}</span></template>
      </el-table-column>
      <el-table-column prop="notes" label="更新说明" min-width="220" show-overflow-tooltip />
      <el-table-column label="上传" width="160"><template #default="{ row }">{{ fmtTime(row.created_at) }}</template></el-table-column>
      <el-table-column label="操作" width="300" fixed="right">
        <template #default="{ row }">
          <div class="ops">
            <el-button v-if="row.channel === 'beta' && !row.withdrawn" size="small" type="primary" link @click="promote(row as Release)">发正式版</el-button>
            <el-button v-if="row.channel === 'stable'" size="small" link @click="save(row as Release, { channel: 'beta' }, '已改回内测版')">改回内测</el-button>
            <el-button size="small" link @click="save(row as Release, { withdrawn: !row.withdrawn }, row.withdrawn ? '已恢复' : '已撤回，不会再推给用户')">
              {{ row.withdrawn ? '恢复' : '撤回' }}
            </el-button>
            <span class="sp" />
            <button class="act edit" type="button" title="改更新说明" @click="editNotes(row as Release)"><RiIcon name="edit" /></button>
            <a v-if="!row.withdrawn" class="act view" :href="row.download" title="下载"><RiIcon name="download" /></a>
            <button class="act del" type="button" title="删除" @click="remove(row as Release)"><RiIcon name="delete" /></button>
          </div>
        </template>
      </el-table-column>
    </el-table>
  </div>

  <el-dialog v-model="upOpen" title="上传安装包" width="520px" :close-on-click-modal="false">
    <el-form label-width="80px" novalidate @submit.prevent="upload">
      <el-form-item label="文件">
        <input type="file" accept=".exe,.msi,.zip" @change="pick" />
      </el-form-item>
      <el-form-item label="版本号">
        <el-input v-model="up.version" placeholder="0.12.3" />
      </el-form-item>
      <el-form-item label="通道">
        <el-radio-group v-model="up.channel">
          <el-radio-button value="beta">内测版</el-radio-button>
          <el-radio-button value="stable">正式版</el-radio-button>
        </el-radio-group>
      </el-form-item>
      <el-form-item label="更新说明">
        <el-input v-model="up.notes" type="textarea" :rows="4" placeholder="这一版改了什么（用户能看到）" />
      </el-form-item>
    </el-form>
    <template #footer>
      <el-button @click="upOpen = false">取消</el-button>
      <el-button type="primary" :loading="uploading" @click="upload">上传</el-button>
    </template>
  </el-dialog>

  <el-dialog v-model="tokenOpen" width="560px" :close-on-click-modal="false" align-center>
    <div class="token-result">
      <RiIcon name="ok" class="token-ok" />
      <h3>上传密钥已生成</h3>
      <div class="token-box">
        <code>{{ token }}</code>
        <el-button size="small" @click="copy(token)"><RiIcon name="copy" />&nbsp;复制</el-button>
      </div>
      <el-alert type="warning" :closable="false" show-icon class="mt-16">
        密钥<b>只显示这一次</b>。填到 GitHub 仓库 Settings → Secrets and variables → Actions，名字写 <code>AICUT_RELEASE_TOKEN</code>。
      </el-alert>
    </div>
    <template #footer>
      <el-button type="primary" @click="tokenOpen = false">我已保存</el-button>
    </template>
  </el-dialog>
</template>

<style scoped>
.release-top {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(320px, 1fr));
  gap: 16px;
  margin-bottom: 16px;
}
.release-links h3 {
  margin: 0 0 4px;
  font-size: 15px;
}
.release-links p {
  margin: 0 0 12px;
  font-size: 13px;
}
.release-link {
  display: flex;
  align-items: center;
  gap: 8px;
  min-height: 32px;
  font-size: 13px;
  min-width: 0;
}
.release-link-label {
  width: 52px;
  flex: none;
  color: var(--el-text-color-regular);
}
.release-link code {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  min-width: 0;
}
.ops {
  display: flex;
  align-items: center;
  flex-wrap: nowrap;
}
.ops .el-button + .el-button {
  margin-left: 8px;
}
.ops .sp {
  flex: 1;
  min-width: 8px;
}
a.act {
  text-decoration: none;
}
</style>
