<template>
  <div class="art-card">
    <el-result icon="warning" title="页面不存在" sub-title="地址可能写错了，或者这个页面已经去掉了">
      <template #extra><el-button type="primary" @click="$router.push('/dashboard')">回到概览</el-button></template>
    </el-result>
  </div>
</template>
