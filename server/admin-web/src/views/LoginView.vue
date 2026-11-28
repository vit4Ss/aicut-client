<script setup lang="ts">
import { reactive, ref } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import type { FormInstance, FormRules } from 'element-plus'
import { api, ApiError } from '@/api'
import { signedIn } from '@/session'
import { prefs, toggleTheme } from '@/prefs'
import { ri } from '@/ri'
import RiIcon from '@/components/RiIcon.vue'
import LoginArt from '@/components/LoginArt.vue'
import type { Me } from '@/types'

const route = useRoute()
const router = useRouter()
const form = reactive({ username: '', password: '' })
const formRef = ref<FormInstance>()
const loading = ref(false)
const error = ref('')
const rules: FormRules = {
  username: [{ required: true, message: '请输入用户名', trigger: 'blur' }],
  password: [{ required: true, message: '请输入密码', trigger: 'blur' }],
}

async function submit() {
  if (!(await formRef.value?.validate().catch(() => false))) return
  loading.value = true
  error.value = ''
  try {
    signedIn(await api.post<Me>('/login', form))
    const to = typeof route.query.redirect === 'string' && route.query.redirect.startsWith('/') ? route.query.redirect : '/dashboard'
    router.replace(to)
  } catch (e) {
    error.value = e instanceof ApiError ? e.message : '登录失败'
  } finally {
    loading.value = false
  }
}
</script>

<template>
  <div class="auth">
    <div class="auth-art">
      <span class="blob b1" /><span class="blob b2" /><span class="blob b3" /><span class="blob b4" /><span class="blob b5" /><span class="blob b6" />
      <div class="brand"><span class="logo">AI</span><b>AICut</b></div>
      <div class="art"><LoginArt /></div>
      <div class="slogan">
        <h2>AI 帮商家剪带货短视频</h2>
        <p>价格、积分、用户和服务商，都在这里管理</p>
      </div>
    </div>
    <div class="auth-form">
      <div class="auth-top">
        <button class="hbtn" type="button" title="切换浅色 / 深色" @click="toggleTheme"><RiIcon :name="prefs.dark ? 'sun' : 'moon'" /></button>
      </div>
      <div class="auth-box">
        <h1>欢迎回来</h1>
        <p class="sub">输入管理员账号和密码登录</p>
        <el-form novalidate ref="formRef" :model="form" :rules="rules" size="large" @submit.prevent="submit">
          <el-alert v-if="error" :title="error" type="error" show-icon :closable="false" style="margin-bottom: 20px" />
          <el-form-item prop="username">
            <el-input v-model="form.username" name="username" placeholder="用户名" autocomplete="username" :prefix-icon="ri('user')" autofocus />
          </el-form-item>
          <el-form-item prop="password">
            <el-input
              v-model="form.password"
              name="password"
              type="password"
              placeholder="密码"
              autocomplete="current-password"
              :prefix-icon="ri('lock')"
              show-password
              @keyup.enter="submit"
            />
          </el-form-item>
          <el-button type="primary" native-type="submit" :loading="loading">登录</el-button>
        </el-form>
        <p class="auth-foot">连续输错 5 次要等 15 分钟 · 登录后 12 小时内有效</p>
      </div>
    </div>
  </div>
</template>
