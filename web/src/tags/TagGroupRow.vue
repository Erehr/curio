<script setup>
import { computed } from 'vue'
import InputText from 'openvue/inputtext'
import { tagGroupOpen } from '../app/state.js'
import { treeCaretLeft, treeGuides, treeRowStyle } from '../sidebar/sidebar.js'
import AppHighlight from '../shared/AppHighlight.vue'
import AppIcon from '../shared/AppIcon.vue'
import { tagTree } from './tagGroups.js'

// One row of a tree of tag groups: a group, or the field for the name of a new one.
// `row` and `edits` are from `useTagGroups`; `opens` where there is something inside to unfold besides groups
const props = defineProps({ row: { type: Object, required: true }, edits: { type: Object, required: true }, active: Boolean, count: { type: [Number, String], default: '' }, opens: Boolean, open: Boolean, q: { type: String, default: '' } })
defineEmits(['choose', 'menu'])
const g = computed(() => props.row.g)
const caret = computed(() => !!(props.row.kids || props.opens))
const isOpen = computed(() => props.open || !!tagGroupOpen[g.value.id])
const { renaming, adding } = props.edits
const toggle = () => caret.value && (tagGroupOpen[g.value.id] = !tagGroupOpen[g.value.id])
</script>

<template>
  <div v-if="row.adding" class="item tree" :style="treeRowStyle(row.depth)">
    <span v-for="(x, i) in treeGuides(row.depth, row.tail, false, row.first)" :key="i" class="guide" :class="x.cls" :style="{ left: x.left }" data-drag-skip />
    <AppIcon name="bookmark" :size="18" />
    <InputText v-if="adding" v-model="adding.name" v-focus class="field inline" :placeholder="$t('tags.view.groupName')" @keydown.enter="edits.finishAdd()" @keydown.esc="adding = null" @blur="edits.finishAdd()" />
  </div>
  <div v-else class="item tree" :data-depth="row.depth" :class="{ active }" :style="treeRowStyle(row.depth)" :data-drop="'tgroup:' + g.id" @click="$emit('choose', $event)" @dblclick="toggle" @pointerdown="edits.drag($event, g)" @contextmenu.prevent="$emit('menu', $event)">
    <span v-for="(x, i) in treeGuides(row.depth, row.tail, caret, row.first)" :key="i" class="guide" :class="x.cls" :style="{ left: x.left }" data-drag-skip />
    <span v-if="caret" class="caret" :style="{ left: treeCaretLeft(row.depth) }" data-drag-skip @click.stop="toggle" @dblclick.stop @pointerdown.stop><AppIcon :name="isOpen ? 'caret-down-filled' : 'caret-right-filled'" :size="10" /></span>
    <AppIcon :name="g.icon || 'bookmark'" :size="18" :style="{ color: tagTree.color(g.id) || undefined }" />
    <InputText v-if="renaming?.id === g.id" v-model="renaming.name" v-focus class="field inline" @click.stop @pointerdown.stop @keydown.enter="edits.finishRename()" @keydown.esc="renaming = null" @blur="edits.finishRename()" />
    <span v-else class="name"><AppHighlight :text="g.name" :q="q" /></span>
    <span class="count">{{ count }}</span>
  </div>
</template>

<style scoped>
.item { position: relative; z-index: 0; display: flex; align-items: center; gap: calc(0.56rem * var(--g)); height: round(2.1rem * var(--row), 1px); padding-right: calc(0.56rem * var(--g)); border-radius: calc(6px * var(--r)); color: var(--text); font-size: 1rem; }
.item::before { content: ''; position: absolute; top: 0; bottom: 0; left: var(--pill-left, 0); right: 0; border-radius: calc(6px * var(--r)); z-index: -1; pointer-events: none; }
.item .ico { color: var(--text-muted); }
.item:hover::before { background: var(--hover); }
.item.active::before { background: var(--active); }
.item.drop-hover::before { background: color-mix(in srgb, var(--accent) 22%, transparent); }
.item.side-cur::before { box-shadow: inset 2px 0 0 var(--accent); }
.name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.caret { position: absolute; top: 0; bottom: 0; width: round(0.84rem, 1px); display: inline-flex; align-items: center; justify-content: center; color: var(--text-faint); cursor: pointer; transition: color var(--anim); }
.caret:hover { color: var(--text); }
.guide { position: absolute; top: 0; bottom: 0; width: 1px; background: color-mix(in srgb, var(--text) 16%, transparent); pointer-events: none; }
.guide.first { top: 0.14rem; }
.guide.top-gap { bottom: calc(50% + 0.49rem); }
.guide.bot-gap { top: calc(50% + 0.49rem); }
.guide.elbow { bottom: 50%; width: 0.49rem; background: none; border: solid color-mix(in srgb, var(--text) 16%, transparent); border-width: 0 0 1px 1px; border-bottom-left-radius: calc(5px * var(--r)); }
.field.inline { padding: 0.14rem calc(0.42rem * var(--g)); height: round(1.68rem, 1px); }
</style>
