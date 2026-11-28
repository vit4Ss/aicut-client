<script setup lang="ts">
import { ref } from 'vue'
import { ElMessage } from 'element-plus'
import { copyText } from '@/format'
import RiIcon from './RiIcon.vue'

const props = defineProps<{ token: string; userName: string }>()
const open = defineModel<boolean>({ required: true })
const box = ref<HTMLElement>()

async function copy() {
  if (await copyText(props.token)) {
    ElMessage.success('已复制')
  } else if (box.value) {
    const r = document.createRange()
    r.selectNodeContents(box.value)
    const s = getSelection()
    s?.removeAllRanges()
    s?.addRange(r)
    ElMessage.info('浏览器不让自动复制，已选中，请按 Ctrl+C')
  }
}
</script>

<template>
  <el-dialog v-model="open" width="560px" :close-on-click-modal="false" align-center>
    <div class="token-result">
      <RiIcon name="ok" class="token-ok" />
      <h3>访问令牌已生成</h3>
      <p class="text-muted">用户「{{ userName }}」</p>
      <div class="token-box">
        <code ref="box">{{ token }}</code>
        <el-button size="small" @click="copy"><RiIcon name="copy" />&nbsp;复制</el-button>
      </div>
      <el-alert type="warning" :closable="false" show-icon class="mt-16">
        令牌<b>只显示这一次</b>，关掉就看不到了。复制后填进 AICut「设置 · AI 与云端 · 访问令牌」。丢了就作废，再新建一个。
      </el-alert>
    </div>
    <template #footer>
      <el-button type="primary" @click="open = false">我已复制</el-button>
    </template>
  </el-dialog>
</template>
