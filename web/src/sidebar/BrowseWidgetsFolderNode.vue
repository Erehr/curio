<script setup>
import { t } from '../shared/i18n.js'
import { computed, ref, watch } from 'vue'
import InputText from 'openvue/inputtext'
import { S, folderOpen } from '../app/state.js'
import { L } from '../layout/arrangement.js'
import { edit, isFavorite, toggleFavorite } from '../library/edits.js'
import { keepEntry } from '../library/offline.js'
import { toast } from '../app/notify.js'
import { saveUi } from '../app/preferences.js'
import { exportFiles } from '../library/lifecycle.js'
import { autoTransferEntry } from '../library/autoTransfer.js'
import { toLibraries } from '../library/transfers.js'
import { sideClick, sideSelected, sideCurrent, sideTargets, sideMenuClosed, deleteSide, visibleFolderOrder, startNewFolder, finishNewFolder, newFolderListed, setAllFoldersOpen, moveFolders, moveFoldersTo, folderInScope, sideScoped, hasSubfolders, LOOK_COLORS as COLORS, colorName, treeRowStyle, treeCaretLeft, treeGuides } from './sidebar.js'
import { call } from '../platform/ipc.js'
import { beginDrag } from '../app/dragDrop.js'
import { parseLocationTarget, isFullLocation, folderDropText } from '../app/drops.js'
import { fuzzy } from '../shared/text.js'
import AppIcon from '../shared/AppIcon.vue'
import AppHighlight from '../shared/AppHighlight.vue'
import AppMenu from '../shared/AppMenu.vue'
import { shortcutLabel } from '../app/shortcuts.js'

const sc = (id) => shortcutLabel(S.ui.keys, id)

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

async function allItems(ids) {
  const lists = await Promise.all(ids.map((id) => call('folder_items', { id })))
  return [...new Set(lists.flat())]
}

async function ctx(e) {
  const point = { type: 'contextmenu', clientX: e.clientX, clientY: e.clientY }
  const ids = sideTargets('folder', props.folder.id)
  const many = ids.length > 1
  const f = props.folder
  const [copyInto, moveInto] = [false, true].map((move) => toLibraries((l) => edit.sendFoldersTo(l, ids, move)))
  const lay = L()
  const fav = isFavorite('folder', f.id)
  const parent = f.parent_id ?? null
  menuItems.value = [
    { label: t('sidebar.menu.recreateFolder'), icon: 'folder-plus', visible: !many && !!f.missing, command: () => edit.folder('make_dir', { id: f.id }) },
    { separator: true, visible: !many && !!f.missing },
    { label: t('sidebar.menu.newFolder'), icon: 'folder-plus', shortcut: sc('folder.new'), visible: !many, command: () => startNewFolder() },
    { label: t('sidebar.menu.newSubfolder'), icon: 'folder-down', shortcut: sc('folder.newInside'), visible: !many, command: () => startNewFolder(f.id) },
    { label: t('sidebar.menu.moveTo'), icon: 'corner-up-right', command: () => moveFoldersTo(ids) },
    { label: t('sidebar.menu.moveToTop'), icon: 'arrow-bar-to-up', visible: many || parent != null, command: () => moveFolders(ids, null) },
    { separator: true },
    { label: fav ? t('sidebar.menu.unpin') : t('sidebar.menu.pin'), icon: fav ? 'pinned-off' : 'pin', visible: !many, command: () => toggleFavorite('folder', f.id) },
    { separator: true },
    { label: t('sidebar.menu.rename'), icon: 'cursor-text', shortcut: 'F2', visible: !many, command: () => (renaming.value = f.name) },
    { label: t('sidebar.menu.autoTag'), icon: 'tag', shortcut: sc('folder.defaultTags'), visible: !many, command: () => (S.dialogs.autoTag = { id: f.id, name: f.name, tags: [...(f.auto_tags || [])] }) },
    {
      label: t('sidebar.menu.orderFolders'), icon: 'arrows-sort', visible: !many,
      items: [
        { label: t('sidebar.menu.sortLevelAz'), icon: 'sort-ascending-letters', command: () => edit.folder('sort', { parent, value: 'asc' }) },
        { label: t('sidebar.menu.sortLevelZa'), icon: 'sort-descending-letters', command: () => edit.folder('sort', { parent, value: 'desc' }) },
        { label: t('sidebar.menu.sortAllAz'), icon: 'sort-ascending-letters', command: () => edit.folder('sort', { value: 'asc-all' }) },
        { label: t('sidebar.menu.sortAllZa'), icon: 'sort-descending-letters', command: () => edit.folder('sort', { value: 'desc-all' }) },
        { separator: true },
        { label: t('sidebar.menu.sortLevelCount'), icon: 'sort-descending-numbers', command: () => edit.folder('sort', { parent, value: 'count-desc' }) },
        { label: t('sidebar.menu.sortLevelCountUp'), icon: 'sort-ascending-numbers', command: () => edit.folder('sort', { parent, value: 'count-asc' }) },
        { label: t('sidebar.menu.sortAllCount'), icon: 'sort-descending-numbers', command: () => edit.folder('sort', { value: 'count-desc-all' }) },
        { separator: true, visible: children.value.length > 0 },
        { label: t('sidebar.menu.sortSubAz'), icon: 'sort-ascending-letters', visible: children.value.length > 0, command: () => edit.folder('sort', { parent: f.id, value: 'asc' }) },
        { label: t('sidebar.menu.sortSubZa'), icon: 'sort-descending-letters', visible: children.value.length > 0, command: () => edit.folder('sort', { parent: f.id, value: 'desc' }) },
        { label: t('sidebar.menu.sortSubCount'), icon: 'sort-descending-numbers', visible: children.value.length > 0, command: () => edit.folder('sort', { parent: f.id, value: 'count-desc' }) },
      ],
    },
    { separator: true },
    { label: t('sidebar.menu.expand'), icon: 'list-tree', visible: !many && children.value.length > 0, command: () => (open[f.id] = !open[f.id]) },
    { label: t('sidebar.menu.expandLevel'), icon: 'list-details', visible: !many, command: () => setAllFoldersOpen(S.sidebar.folders.filter((x) => (x.parent_id ?? null) === parent).map((x) => x.id)) },
    { label: t('sidebar.menu.expandAll'), icon: 'binary-tree', shortcut: '/', command: () => setAllFoldersOpen() },
    { separator: true },
    { label: t('sidebar.menu.duplicate'), icon: 'copy-plus', command: () => ids.forEach((id) => edit.folder('clone', { id })) },
    { separator: true },
    keepEntry(ids.map((id) => ({ kind: 'folder', uid: S.sidebar.folders.find((x) => x.id === id)?.uid })).filter((c) => c.uid), many ? null : f.name),
    { label: t('sidebar.menu.exportFiles'), icon: 'upload', visible: S.can.files, command: async () => exportFiles(await allItems(ids)).catch(() => {}) },
    { label: t('sidebar.menu.copyTo'), icon: 'copy', visible: copyInto.length > 0, items: copyInto },
    { label: t('sidebar.menu.moveToLibrary'), icon: 'corner-up-right', visible: moveInto.length > 0, items: moveInto },
    autoTransferEntry('folder', f, many),
    { separator: true },
    { label: t('sidebar.menu.subfolders'), icon: 'folders', visible: hasSubfolders(ids), checked: !!lay.subfolders, command: () => { lay.subfolders = !lay.subfolders; saveUi() } },
    { separator: true },
    { label: t('sidebar.menu.icon'), icon: 'mood-smile', visible: !many, command: () => (S.dialogs.icon = { kind: 'folder', id: f.id, current: f.icon }) },
    { dots: COLORS.map(([n, c]) => ({ label: colorName(n), color: c, selected: !many && (f.color || null) === c, command: () => ids.forEach((id) => edit.folder('color', { id, value: c })) })) },
    { separator: true },
    { label: many ? t('sidebar.menu.removeFolders', { count: ids.length }) : t('sidebar.menu.removeFolder'), icon: 'folder-x', shortcut: 'Delete', command: () => deleteSide('folder', ids) },
  ]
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
