import { defineComponent, h, markRaw, type Component } from 'vue'
import { icons } from './icons'

// ri('add') → a component for Element Plus `icon` props (buttons, inputs).
const cache: Record<string, Component> = {}
export function ri(name: string): Component {
  return (cache[name] ||= markRaw(
    defineComponent({
      name: 'Ri-' + name,
      render: () => h('svg', { class: 'ri', viewBox: '0 0 24 24', fill: 'currentColor', 'aria-hidden': 'true' }, [h('path', { d: icons[name] })]),
    }),
  ))
}
