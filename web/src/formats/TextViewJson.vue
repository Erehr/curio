<script setup>
import { provide, reactive } from 'vue'
import { countNodes } from './jsonTree.js'
import TextViewJsonNode from './TextViewJsonNode.vue'

// A JSON file as a tree whose objects and arrays open and close: all open when the file is small, its first two levels otherwise. Made again for each file.
const props = defineProps({ tree: Object })
const OPEN_ALL_BELOW = 3000
const OPEN_DEPTH = 2
const openDepth = countNodes(props.tree, OPEN_ALL_BELOW) < OPEN_ALL_BELOW ? Infinity : OPEN_DEPTH
// what was opened or closed by hand, by node
const opened = reactive(new WeakMap())
const isContainer = (n) => n.t === 'o' || n.t === 'a'
const valueOf = (member) => (Array.isArray(member) ? member[1] : member)
provide('jsonTree', {
  isOpen: (node, depth) => (opened.has(node) ? opened.get(node) : depth < openDepth),
  // with Alt, everything inside opens or closes with it
  setOpen(node, depth, open, all) {
    opened.set(node, open)
    if (!all) return
    const stack = node.e.map(valueOf)
    while (stack.length) {
      const n = stack.pop()
      if (!isContainer(n)) continue
      opened.set(n, open)
      for (const m of n.e) stack.push(valueOf(m))
    }
  },
})
</script>

<template>
  <div class="json-tree">
    <TextViewJsonNode :node="tree" :depth="0" last />
  </div>
</template>
