<script setup>
import { t } from '../shared/i18n.js'
import { computed, ref, watch } from 'vue'
import InputText from 'openvue/inputtext'
import { S, folderOpen } from '../app/state.js'
import { edit } from '../library/edits.js'
import { sideClick, sideSelected, sideCurrent, sideTargets, sideMenuClosed, visibleFolderOrder, finishNewFolder, newFolderListed, folderInScope, sideScoped, treeRowStyle, treeCaretLeft, treeGuides } from './sidebar.js'
import { beginDrag } from '../app/dragDrop.js'
import { parseLocationTarget, isFullLocation, folderDropText } from '../app/drops.js'
import { fuzzy } from '../shared/text.js'
import AppIcon from '../shared/AppIcon.vue'
import AppHighlight from '../shared/AppHighlight.vue'
import AppMenu from '../shared/AppMenu.vue'
import { folderMenu } from './folderMenu.js'

// tail: for each level above this row, whether its branch was the last one there
const props = defineProps({ folder: Object, depth: Number, filter: String, tail: { type: Array, default: () => [] }, first: { type: Boolean, default: false } })
const open = folderOpen
const menu = ref()
const menuItems = ref([])
const renaming = ref(null)
const adding = ref('')
// left out when there is nothing to count
const fmt = (n) => (n ? Number(n).toLocaleString() : '')

const children = computed(() => S.sidebar.folders.filter((f) => f.parent_id === props.folder.id))
const narrowed = computed(() => !!props.filter || sideScoped())
const folderVisible = (f) => !narrowed.value || (fuzzy(f.name, props.filter || '') && folderInScope(f)) || S.sidebar.folders.some((c) => c.parent_id === f.id && folderVisible(c))
const visible = computed(() => folderVisible(props.folder))
const shownChildren = computed(() => (narrowed.value ? children.value.filter(folderVisible) : children.value))
// only text search auto-expands closed branches; Empty / Color filter keeps folders as the user left them
const isOpen = computed(() => !!props.filter || open[props.folder.id])
const active = computed(() => sideSelected('folder', props.folder.id))
const addingHere = computed(() => S.newFolder?.parent === props.folder.id && !newFolderListed())

// F2 with this folder selected
watch(() => S.renameSide, (r) => {
  if (r?.kind === 'folder' && r.id === props.folder.id) {
    renaming.value = props.folder.name
    S.renameSide = null
  }
})

function ctx(e) {
  const point = { type: 'contextmenu', clientX: e.clientX, clientY: e.clientY }
  menuItems.value = folderMenu(sideTargets('folder', props.folder.id), { rename: () => (renaming.value = props.folder.name) })
  menu.value.show(point)
}

function click(e) {
  if (e.target.closest('.caret')) {
    open[props.folder.id] = !open[props.folder.id]
    return
  }
  sideClick(e, 'folder', props.folder.id, visibleFolderOrder())
}
function dbl(e) {
  // its two presses did it already
  if (shownChildren.value.length && !e.target.closest('.caret')) open[props.folder.id] = !open[props.folder.id]
}
async function finishRename() {
  const name = (renaming.value || '').trim()
  renaming.value = null
  if (name && name !== props.folder.name) await edit.folder('rename', { id: props.folder.id, name })
}
function finishAdd() {
  const name = adding.value
  adding.value = ''
  finishNewFolder(name)
}
function drag(e) {
  const s = S.sideSel
  const ids = s.kind === 'folder' && s.ids.includes(props.folder.id) && s.ids.length > 1 ? [...s.ids] : [props.folder.id]
  beginDrag(e, { type: 'folder', ids }, ids.length > 1 ? `${ids.length} folders` : props.folder.name, {
    // onto a folder nests it; near its top or bottom edge places it before or after; Full locations take drops inside
    zones: true,
    sort: (t) => t.startsWith('folder:'),
    guides: treeGuides,
    count: ids.length,
    accept: (t) => {
      if (t === 'folders-root' || (t.startsWith('folder:') && !ids.includes(Number(t.split(':')[1])))) return true
      const loc = parseLocationTarget(t)
      return !!(loc && isFullLocation(S.sidebar, loc.root))
    },
    describe: (target, mods) => folderDropText(target, ids.length, S.sidebar, { how: mods?.how }),
  })
}
</script>

<template>
  <template v-if="visible">
    <div class="item tree" :data-depth="depth" :data-side-nav="'folder:' + folder.id" :class="{ active, 'side-cur': sideCurrent('folder:' + folder.id) }" :style="treeRowStyle(depth)" :data-drop="'folder:' + folder.id"
         @click="click" @dblclick="dbl" @pointerdown="drag" @contextmenu.prevent="ctx">
      <span v-for="(g, gi) in treeGuides(depth, tail, shownChildren.length > 0, first)" :key="gi" class="guide" :class="g.cls" :style="{ left: g.left }" data-drag-skip />
      <span v-if="shownChildren.length" class="caret" :style="{ left: treeCaretLeft(depth) }" data-drag-skip><AppIcon :name="isOpen ? 'caret-down-filled' : 'caret-right-filled'" :size="10" /></span>
      <AppIcon :name="folder.icon || (isOpen && shownChildren.length ? 'folder-open' : 'folder')" :size="18" :style="{ color: folder.color || undefined }" />
      <InputText v-if="renaming !== null" v-focus v-model="renaming" class="field inline" @keydown.enter="finishRename" @keydown.esc="renaming = null" @blur="finishRename" @click.stop @pointerdown.stop />
      <span v-else class="name"><AppHighlight :text="folder.name" :q="filter" /></span>
      <AppIcon v-if="folder.missing" name="alert-triangle" :size="14" class="missing-ico" v-tooltip.bottom="$t('grid.badges.folderMissing')" />
      <AppIcon v-if="folder.auto_tags?.length" name="tag" :size="12" class="auto-tag-ico" v-tooltip.bottom="$t('sidebar.tips.autoTags', { tags: folder.auto_tags.join(', ') })" />
      <span class="count">{{ fmt(folder.count) }}</span>
    </div>
    <template v-if="isOpen">
      <BrowseWidgetsFolderNode v-for="(c, i) in shownChildren" :key="c.id" :folder="c" :depth="depth + 1" :filter="filter" :first="i === 0" :tail="[...tail, i === shownChildren.length - 1 && !addingHere]" />
    </template>
    <div v-if="addingHere" class="item tree" :style="treeRowStyle(depth + 1)">
      <span v-for="(g, gi) in treeGuides(depth + 1, [...tail, true], false, !shownChildren.length)" :key="gi" class="guide" :class="g.cls" :style="{ left: g.left }" data-drag-skip />
      <AppIcon name="folder" :size="18" />
      <InputText v-if="S.newFolder.name == null" v-focus v-model="adding" class="field inline" :placeholder="$t('sidebar.subfolderName')" @keydown.enter="finishAdd" @keydown.esc="adding = ''; S.newFolder = null" @blur="finishAdd" />
      <span v-else class="name">{{ S.newFolder.name }}</span>
    </div>
    <AppMenu ref="menu" :model="() => menuItems" searchable @hide="sideMenuClosed" />
  </template>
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
.item .missing-ico { color: var(--warning); flex: none; }
.auto-tag-ico { color: var(--text-faint); flex: none; opacity: 0.75; }
.caret { position: absolute; top: 0; bottom: 0; width: round(0.84rem, 1px); display: inline-flex; align-items: center; justify-content: center; color: var(--text-faint); cursor: pointer; transition: color var(--anim); }
.caret:hover { color: var(--text); }
.guide { position: absolute; top: 0; bottom: 0; width: 1px; background: color-mix(in srgb, var(--text) 16%, transparent); pointer-events: none; }
.guide.first { top: 0.14rem; }
.guide.top-gap { bottom: calc(50% + 0.49rem); }
.guide.bot-gap { top: calc(50% + 0.49rem); }
/* the last branch turns towards its folder */
.guide.elbow { bottom: 50%; width: 0.49rem; background: none; border: solid color-mix(in srgb, var(--text) 16%, transparent); border-width: 0 0 1px 1px; border-bottom-left-radius: calc(5px * var(--r)); }
.field.inline { padding: 0.14rem calc(0.42rem * var(--g)); height: round(1.68rem, 1px); }
</style>
