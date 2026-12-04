<script setup>
import { computed, inject, ref } from 'vue'
import Button from 'openvue/button'
import AppIcon from '../shared/AppIcon.vue'

// One value of a JSON tree: a line for a plain value, or an object or array that opens to its members.
const props = defineProps({ node: Object, label: String, depth: Number, last: Boolean })
const tree = inject('jsonTree')
const FIRST_SHOWN = 200
const MORE_STEP = 1000
// an empty object or array is a plain value: `{}`, `[]`
const container = computed(() => (props.node.t === 'o' || props.node.t === 'a') && props.node.e.length > 0)
const open = computed(() => container.value && tree.isOpen(props.node, props.depth))
const shown = ref(FIRST_SHOWN)
const members = computed(() => props.node.e.slice(0, shown.value))
const brackets = computed(() => (props.node.t === 'o' ? ['{', '}'] : ['[', ']']))
const VALUE_CLASS = { s: 'hljs-string', n: 'hljs-number', l: 'hljs-literal' }
const toggle = (e) => tree.setOpen(props.node, props.depth, !open.value, e.altKey)
</script>

<template>
  <div class="json-node">
    <div class="json-row">
      <button v-if="container" class="json-toggle" type="button" tabindex="-1" v-tooltip.bottom="$t('formats.json.toggleAll')" @click="toggle"><AppIcon :name="open ? 'chevron-down' : 'chevron-right'" :size="12" /></button>
      <template v-if="label"><span class="hljs-attr">{{ label }}</span><span class="hljs-punctuation">: </span></template>
      <template v-if="container">
        <span class="hljs-punctuation json-bracket" @click="toggle">{{ brackets[0] }}</span>
        <template v-if="!open">
          <span class="json-summary" @click="toggle">…</span><span class="hljs-punctuation json-bracket" @click="toggle">{{ brackets[1] }}</span><span v-if="!last" class="hljs-punctuation">,</span>
          <span class="json-count">{{ $t('formats.json.items', { count: node.e.length.toLocaleString() }, node.e.length) }}</span>
        </template>
      </template>
      <template v-else><span :class="VALUE_CLASS[node.t] || 'hljs-punctuation'">{{ node.v ?? brackets.join('') }}</span><span v-if="!last" class="hljs-punctuation">,</span></template>
    </div>
    <template v-if="open">
      <div class="json-members">
        <template v-if="node.t === 'o'">
          <TextViewJsonNode v-for="([k, v], i) in members" :key="i" :node="v" :label="k" :depth="depth + 1" :last="i === node.e.length - 1" />
        </template>
        <template v-else>
          <TextViewJsonNode v-for="(v, i) in members" :key="i" :node="v" :depth="depth + 1" :last="i === node.e.length - 1" />
        </template>
        <Button v-if="node.e.length > shown" class="json-more" severity="secondary" text size="small" :label="$t('formats.json.more', { count: Math.min(MORE_STEP, node.e.length - shown).toLocaleString() }, Math.min(MORE_STEP, node.e.length - shown))" @click="shown += MORE_STEP" />
      </div>
      <div class="json-row"><span class="hljs-punctuation">{{ brackets[1] }}</span><span v-if="!last" class="hljs-punctuation">,</span></div>
    </template>
  </div>
</template>
