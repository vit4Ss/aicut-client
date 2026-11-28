import { reactive } from 'vue'
import type { Me } from './types'

// The signed-in admin. csrf goes with every request that changes something.
export const session = reactive({
  checked: false,
  username: '',
  csrf: '',
})

export function signedIn(me: Me) {
  session.username = me.username
  session.csrf = me.csrf
  session.checked = true
}

export function signedOut() {
  session.username = ''
  session.csrf = ''
  session.checked = true
}
