<script setup>
import { computed, inject, nextTick, ref } from 'vue'
import InputText from 'openvue/inputtext'
import AppIcon from '../shared/AppIcon.vue'
import AppMenu from '../shared/AppMenu.vue'
import AppWidgetHeading from '../shared/AppWidgetHeading.vue'
import { L } from '../layout/arrangement.js'
import { saveUi } from '../app/preferences.js'
import { t } from '../shared/i18n.js'
import { keyTip } from '../app/shortcuts.js'
import { goViewerNav, removeViewerMark, renameViewerMark, toggleViewerMark, viewerNav } from './viewerNav.js'

// Bookmarks widget (`v.bookmarks`): matches Folders/Tags in sidebars (heading + `+`) and shows `+ Add bookmark` at the bottom after a separator in popovers.
const props = defineProps({ id: { type: String, default: 'v.bookmarks' }, popup: Boolean })
const closePopup = inject('closeCollapsed', null)

const renamingKey = ref(null)
const renameDraft = ref('')
const renameInput = ref()
const rowMenu = ref()
const rowMenuMark = ref(null)

const state = computed(() => {
  const l = L()
  l.widgetState ||= {}
  return (l.widgetState[props.id] ||= {})
})
const collapsed = computed(() => !props.popup && !!state.value.collapsed)
function toggleCollapsed() {
  state.value.collapsed = !collapsed.value
  saveUi()
}

const isCurrentMarked = computed(() => viewerNav.shown.size > 0)
const bookmarkKey = computed(() => viewerNav.keyOf('bookmark'))
const addTip = computed(() => keyTip(t('reader.marks.add'), [bookmarkKey.value]))

function addBookmark() {
  if (!isCurrentMarked.value) toggleViewerMark()
}

function startRename(b) {
  renamingKey.value = b.key
  renameDraft.value = b.label || b.text
  nextTick(() => {
    const el = renameInput.value?.$el || (Array.isArray(renameInput.value) ? renameInput.value[0]?.$el : null)
    el?.focus?.()
    el?.select?.()
  })
}

function finishRename(b, keep) {
  if (renamingKey.value !== b.key) return
  renamingKey.value = null
  const next = renameDraft.value.trim()
  if (keep && next !== (b.label || b.text)) renameViewerMark(b.key, next)
}

function onEsc(e) {
  if (renamingKey.value != null) return
  if (props.popup && closePopup) {
    e.preventDefault()
    closePopup()
  }
}

const rowMenuItems = computed(() => [
  { label: t('reader.marks.rename'), icon: 'pencil', command: () => rowMenuMark.value && startRename(rowMenuMark.value) },
  { label: t('reader.marks.removeItem'), icon: 'trash', command: () => rowMenuMark.value && removeViewerMark(rowMenuMark.value.key) },
])

function openRowMenu(e, b) {
  if (renamingKey.value === b.key) return
  rowMenuMark.value = b
  rowMenu.value?.show(e)
}
</script>

<template>
  <div class="vb-root" :class="{ popup }">
    <AppWidgetHeading v-if="!popup" :title="$t('layout.parts.v.bookmarks.label')" :collapsed="collapsed" @toggle="toggleCollapsed">
      <button type="button" class="icon-btn mini" :disabled="isCurrentMarked" v-tooltip.bottom="addTip" :aria-label="$t('reader.marks.add')" @click="addBookmark"><AppIcon name="plus" :size="14" /></button>
    </AppWidgetHeading>
    <div v-if="!collapsed" class="vb-box" :class="{ popup }" tabindex="-1" @keydown.esc.stop="onEsc">
      <div v-if="viewerNav.marks.length" class="vb-list">
        <div v-for="b in viewerNav.marks" :key="b.key" class="vb-row" :class="{ current: viewerNav.shown.has(b.key), editing: renamingKey === b.key }" @click="renamingKey !== b.key && goViewerNav(b.key)" @dblclick.stop="renamingKey !== b.key && startRename(b)" @contextmenu.prevent="openRowMenu($event, b)">
          <InputText v-if="renamingKey === b.key" ref="renameInput" v-model="renameDraft" :maxlength="120" class="vb-rename grow" @click.stop @contextmenu.prevent @keydown.enter.prevent.stop="finishRename(b, true)" @keydown.esc.prevent.stop="finishRename(b, false)" @blur="finishRename(b, true)" />
          <template v-else>
            <span class="grow ellipsis">{{ b.text }}</span>
            <span v-if="b.num != null" class="vb-num faint">{{ b.num }}</span>
          </template>
        </div>
      </div>
      <div v-if="popup && !isCurrentMarked" class="vb-foot" :class="{ sep: viewerNav.marks.length > 0 }">
        <button type="button" class="vb-add" @click="addBookmark">
          <AppIcon name="plus" :size="16" />
          <span class="grow ellipsis">{{ $t('reader.marks.add') }}</span>
          <span v-if="bookmarkKey" class="vb-key faint">{{ bookmarkKey }}</span>
        </button>
      </div>
    </div>
    <AppMenu ref="rowMenu" :model="rowMenuItems" />
  </div>
</template>

<style scoped>
.vb-root { display: flex; flex-direction: column; min-height: 0; }
.vb-root.popup { flex: 1; }
.vb-box { display: flex; flex-direction: column; min-height: 0; font-size: 1rem; outline: none; }
.vb-box.popup { max-height: min(36rem, 72vh); flex: 1; }
.vb-list { flex: 1; min-height: 0; overflow: auto; }
.vb-box.popup .vb-list { padding: calc(0.28rem * var(--g)); }
.vb-box:not(.popup) .vb-list { max-height: min(24rem, 45vh); padding-bottom: calc(0.28rem * var(--g)); }
.vb-row { display: flex; align-items: center; gap: calc(0.56rem * var(--g)); min-height: round(2.1rem * var(--row), 1px); padding: calc(0.28rem * var(--g)) calc(0.56rem * var(--g)); border-radius: calc(6px * var(--r)); cursor: pointer; }
.vb-row:hover { background: var(--hover); }
.vb-row.current { background: var(--active); color: var(--text); }
.vb-num { font-variant-numeric: tabular-nums; font-size: 0.85rem; flex: none; }
.vb-rename { min-width: 0; padding: 0.14rem 0.42rem; height: auto; }
.vb-foot { padding: calc(0.28rem * var(--g)); flex: none; }
.vb-foot.sep { border-top: 1px solid var(--border); }
.vb-add { display: flex; align-items: center; gap: calc(0.56rem * var(--g)); width: 100%; border: 0; padding: calc(0.35rem * var(--g)) calc(0.56rem * var(--g)); border-radius: calc(6px * var(--r)); background: transparent; color: var(--text); font: inherit; text-align: left; cursor: pointer; transition: background-color var(--anim); }
.vb-add:hover { background: var(--hover); }
.vb-key { font-size: 0.85rem; flex: none; }
</style>
