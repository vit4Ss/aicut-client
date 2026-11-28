<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, watch } from 'vue'
import * as echarts from 'echarts/core'
import { BarChart } from 'echarts/charts'
import { GridComponent, TooltipComponent } from 'echarts/components'
import { CanvasRenderer } from 'echarts/renderers'
import { prefs } from '@/prefs'

echarts.use([BarChart, GridComponent, TooltipComponent, CanvasRenderer])

const props = defineProps<{
  labels: string[]
  series: { name: string; data: number[]; color: string }[]
  unit?: string
  height?: number
}>()

const el = ref<HTMLDivElement>()
let chart: echarts.ECharts | undefined
let ro: ResizeObserver | undefined

function css(name: string) {
  return getComputedStyle(document.documentElement).getPropertyValue(name).trim()
}

function render() {
  if (!chart) return
  const axis = css('--art-gray-500') || '#949eb7'
  const line = css('--art-card-border') || 'rgba(0,0,0,.08)'
  const empty = props.series.every((s) => s.data.every((v) => !v))
  chart.setOption(
    {
      grid: { left: 8, right: 8, top: 16, bottom: 4, containLabel: true },
      tooltip: {
        trigger: 'axis',
        axisPointer: { type: 'shadow', shadowStyle: { color: 'rgba(93,135,255,0.06)' } },
        valueFormatter: (v: unknown) => `${Number(v).toFixed(2)}${props.unit ?? ''}`,
        backgroundColor: css('--default-box-color'),
        borderColor: line,
        textStyle: { color: css('--art-gray-800') },
      },
      xAxis: {
        type: 'category',
        data: props.labels,
        axisLine: { lineStyle: { color: line } },
        axisTick: { show: false },
        axisLabel: { color: axis, fontSize: 11 },
      },
      yAxis: {
        type: 'value',
        axisLabel: { color: axis, fontSize: 11 },
        splitLine: { lineStyle: { color: line, type: 'dashed' } },
        max: empty ? 1 : undefined,
      },
      series: props.series.map((s) => ({
        name: s.name,
        type: 'bar',
        data: s.data.map((v) => Math.round(v * 100) / 100),
        barMaxWidth: 14,
        barGap: '30%',
        itemStyle: { color: s.color, borderRadius: [4, 4, 0, 0] },
      })),
    },
    true,
  )
}

onMounted(() => {
  chart = echarts.init(el.value!)
  render()
  ro = new ResizeObserver(() => chart?.resize())
  ro.observe(el.value!)
})
onBeforeUnmount(() => {
  ro?.disconnect()
  chart?.dispose()
})
watch(() => [props.labels, props.series, prefs.dark], () => setTimeout(render), { deep: true })
</script>

<template>
  <div ref="el" class="bar-chart" :style="{ height: (height ?? 260) + 'px' }" />
</template>
