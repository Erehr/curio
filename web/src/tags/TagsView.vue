<script setup>
import { t } from '../shared/i18n.js'
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch, watchEffect } from 'vue'
import InputText from 'openvue/inputtext'
import { S, tagGroupOpen } from '../app/state.js'
import { edit } from '../library/edits.js'
import { showTagged } from '../library/navigation.js'
import { byTouch } from '../shared/touch.js'
import { fuzzy } from '../shared/text.js'
import AppIcon from '../shared/AppIcon.vue'
import AppHighlight from '../shared/AppHighlight.vue'
import AppMenu from '../shared/AppMenu.vue'
import { dragTags, removeTags, tagMenu, useTagGroups } from './tagEditing.js'
import { countTags, tagTree } from './tagGroups.js'
import { TAG_LAYOUTS, TAG_SORTS, setTagView, tagColor } from './tags.js'
import TagGroupRow from './TagGroupRow.vue'

// The tag manager: All, Uncategorized, Starred and the groups on the left; tags on the right, as a
// grid or a list, sorted and grouped as asked. A tag can sit in several groups; its first group's
// colour follows it everywhere in the app.
const view = computed(() => S.ui.tagView)
const place = computed({ get: () => S.tagPlace, set: (v) => (S.tagPlace = v) })
// typed into the toolbar's one search box
const q = computed(() => S.tagSearch)
const selected = ref(new Set())
watch([selected, place, () => S.sidebar.tags], () => (S.tagFocus = { names: S.sidebar.tags.filter((t) => selected.value.has(t.id)).map((t) => t.name), place: place.value }), { immediate: true })
onBeforeUnmount(() => (S.tagFocus = null))
let anchor = null
const menu = ref()
const menuItems = ref([])
const groupMenu = ref()
const groupItems = ref([])
const bgMenu = ref()
const renaming = ref(null)
const addingTag = ref(null)
const groupEdits = useTagGroups({ keys: true, onRemoved: () => (place.value = 'all') })

const groups = computed(() => S.sidebar.tagGroups)
const allTags = computed(() => S.sidebar.tags)
const tagCounts = computed(() => ({ ...countTags(tagTree.value, allTags.value), starred: allTags.value.filter((t) => t.starred).length }))
const inGroup = (id) => {
  const within = tagTree.value.within(id)
  return allTags.value.filter((t) => t.group_ids?.some((g) => within.has(g)))
}
const currentGroup = computed(() => (typeof place.value === 'number' ? tagTree.value.byId.get(place.value) : null))
const shown = computed(() => {
  let list = allTags.value
  if (place.value === 'none') list = list.filter((t) => !t.group_ids?.length)
  else if (place.value === 'starred') list = list.filter((t) => t.starred)
  else if (currentGroup.value) list = inGroup(place.value)
  if (q.value.trim()) {
    const term = q.value.trim()
    list = list.filter((t) => fuzzy(t.name, term) || t.group_ids?.some((g) => fuzzy(tagTree.value.path(g), term)))
  }
  const by = view.value.sort
  const name = (a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: 'base', numeric: true })
  return [...list].sort(by === 'za' ? (a, b) => name(b, a) : by === 'high' ? (a, b) => b.count - a.count || name(a, b) : by === 'low' ? (a, b) => a.count - b.count || name(a, b) : name)
})
const sections = computed(() => {
  // inside a group, or sorted by count, letters would only get in the way
  if (currentGroup.value || view.value.groupBy === 'groups') {
    const within = currentGroup.value && tagTree.value.within(place.value)
    const byGroup = new Map()
    const rest = []
    for (const tag of shown.value) {
      if (!tag.group_ids?.length) rest.push(tag)
      else {
        for (const gid of tag.group_ids) {
          let arr = byGroup.get(gid)
          if (!arr) byGroup.set(gid, (arr = []))
          arr.push(tag)
        }
      }
    }
    const out = []
    for (const g of groups.value) {
      const list = byGroup.get(g.id)
      if (!list?.length || !(within?.has(g.id) ?? true)) continue
      // the heading above names the group shown
      out.push({ key: 'g' + g.id, name: g.id === place.value ? null : tagTree.value.trail(g.id).slice(within ? tagTree.value.depth(place.value) + 1 : 0).map((x) => x.name).join(' / '), color: tagTree.value.color(g.id), list })
    }
    if (rest.length) out.push({ key: 'g0', name: t('tags.view.uncategorized'), list: rest })
    return out
  }
  if (view.value.sort === 'high' || view.value.sort === 'low') return [{ key: 'count', list: shown.value }]
  const map = new Map()
  for (const t of shown.value) {
    const c = t.name[0]?.toUpperCase() || '#'
    const letter = /\p{L}/u.test(c) ? c : '#'
    if (!map.has(letter)) map.set(letter, [])
    map.get(letter).push(t)
  }
  return [...map].map(([name, list]) => ({ key: name, name, list }))
})
const flat = computed(() => sections.value.flatMap((s) => s.list))
watchEffect(() => {
  const name = currentGroup.value?.name || (place.value === 'none' ? t('tags.view.uncategorized') : place.value === 'starred' ? t('tags.view.starred') : t('sidebar.quick.tags'))
  S.tagTitle = selected.value.size ? t('tags.view.titleSelected', { name, n: selected.value.size }) : t('tags.view.titleCount', { name, n: shown.value.length })
})
onBeforeUnmount(() => {
  S.tagTitle = ''
  S.tagSearch = ''
})
watch(place, () => {
  selected.value = new Set()
  anchor = null
})

// ---------------------------------------------------------------- choosing tags
function click(e, t) {
  // a finger has no double click to show its items with
  if (byTouch()) return showTagged([t])
  const next = new Set(e.ctrlKey || e.metaKey || e.shiftKey ? selected.value : [])
  const list = flat.value
  const a = e.shiftKey ? list.findIndex((x) => x.id === anchor) : -1
  if (a >= 0) {
    const b = list.findIndex((x) => x.id === t.id)
    for (const x of list.slice(Math.min(a, b), Math.max(a, b) + 1)) next.add(x.id)
  } else if ((e.ctrlKey || e.metaKey) && next.has(t.id)) next.delete(t.id)
  else next.add(t.id)
  // a range starts here where the tag it would start from isn't listed any more
  if (a < 0) anchor = t.id
  selected.value = next
}
const targets = () => allTags.value.filter((t) => selected.value.has(t.id))

function ctx(e, tag) {
  if (!selected.value.has(tag.id)) selected.value = new Set([tag.id])
  const list = targets()
  menuItems.value = tagMenu(list, { here: currentGroup.value?.id, keys: true, rename: () => (renaming.value = { id: tag.id, name: tag.name }), remove: () => confirmRemove(list) })
  menu.value.show(e)
}
const confirmRemove = (list) => removeTags(list, () => (selected.value = new Set()))
async function finishRename() {
  const r = renaming.value
  renaming.value = null
  if (r && r.name.trim()) await edit.tag('rename', { id: r.id, name: r.name.trim() })
}
async function finishAddTag() {
  const name = (addingTag.value || '').trim()
  addingTag.value = null
  if (!name) return
  await edit.tag('new_tag', { name, group: currentGroup.value?.id ?? null })
  added.value = name.toLowerCase()
}
// a tag just made is chosen and scrolled to once it is listed, as sorting may put it far from the field
const added = ref(null)
watch([added, flat], () => {
  const tag = added.value && flat.value.find((x) => x.name.toLowerCase() === added.value)
  if (!tag) return
  added.value = null
  selected.value = new Set([tag.id])
  anchor = tag.id
  nextTick(() => cols.value?.querySelector('.tag.sel')?.scrollIntoView({ block: 'nearest' }))
})
function dragTag(e, t) {
  // a finger scrolls the list, and a tag it is held on is chosen with its menu
  if (e.pointerType === 'touch') return
  // with Ctrl or Shift the click that follows says what is chosen
  if (!e.ctrlKey && !e.metaKey && !e.shiftKey && !selected.value.has(t.id)) selected.value = new Set([t.id])
  dragTags(e, () => (selected.value.has(t.id) ? targets() : [t]))
}

// a band drawn from the empty background chooses the tags it touches; a click there chooses none
const cols = ref()
const band = ref(null)
let bandOff = null
const TAKES_PRESS = '.tag, input, textarea, button, .add-tag'
/** A finger's tap beside the tags. */
const clearByTouch = (e) => byTouch() && !e.target.closest(TAKES_PRESS) && (selected.value = new Set())
function bandDown(e) {
  if (e.button !== 0 || e.pointerType === 'touch' || e.target.closest(TAKES_PRESS)) return
  bandOff?.()
  const el = cols.value
  const at = (ev) => {
    const r = el.getBoundingClientRect()
    return [ev.clientX - r.left + el.scrollLeft, ev.clientY - r.top + el.scrollTop]
  }
  const [x0, y0] = at(e)
  const additive = e.ctrlKey || e.metaKey || e.shiftKey
  const base = additive ? [...selected.value] : []
  const ids = new Map(flat.value.map((t) => [t.name, t.id]))
  let moved = false
  const move = (ev) => {
    const [x1, y1] = at(ev)
    if (!moved && Math.abs(x1 - x0) + Math.abs(y1 - y0) < 5) return
    moved = true
    band.value = { x: Math.min(x0, x1), y: Math.min(y0, y1), w: Math.abs(x1 - x0), h: Math.abs(y1 - y0) }
    const r = el.getBoundingClientRect()
    const box = { left: band.value.x - el.scrollLeft + r.left, top: band.value.y - el.scrollTop + r.top }
    box.right = box.left + band.value.w
    box.bottom = box.top + band.value.h
    const next = new Set(base)
    for (const tag of el.querySelectorAll('.tag')) {
      const t = tag.getBoundingClientRect()
      if (t.left < box.right && t.right > box.left && t.top < box.bottom && t.bottom > box.top) next.add(ids.get(tag.dataset.tag))
    }
    selected.value = next
  }
  const up = () => {
    bandOff?.()
    band.value = null
    if (!moved && !additive) selected.value = new Set()
  }
  bandOff = () => {
    window.removeEventListener('pointermove', move)
    window.removeEventListener('pointerup', up)
    window.removeEventListener('pointercancel', up)
    bandOff = null
  }
  window.addEventListener('pointermove', move)
  window.addEventListener('pointerup', up)
  window.addEventListener('pointercancel', up)
}
// Escape lets go of the chosen tags wherever the keys are, unless a menu or dialog takes it
function escape(e) {
  if (e.key !== 'Escape' || !selected.value.size || /^(INPUT|TEXTAREA)$/.test(e.target.tagName) || document.querySelector('.app-menu, .p-dialog-mask')) return
  selected.value = new Set()
}
onMounted(() => window.addEventListener('keydown', escape, true))
watch([() => S.tagTop, cols], ([top, el]) => {
  if (top == null || !el) return
  S.tagTop = null
  el.scrollTop = top
}, { flush: 'post', immediate: true })
onBeforeUnmount(() => {
  bandOff?.()
  window.removeEventListener('keydown', escape, true)
})

// ---------------------------------------------------------------- the empty background
function bgItems() {
  const group = currentGroup.value
  const choice = (key, value, label, icon) => ({ label, icon, checked: view.value[key] === value, command: () => setTagView(key, value) })
  return [
    { label: t('tags.view.newTag'), icon: 'plus', visible: place.value !== 'starred', command: startAddTag },
    { label: group ? t('tags.view.menu.newSubgroup') : t('tags.view.newGroup'), icon: 'bookmark-plus', command: () => groupEdits.add(group?.id) },
    { separator: true },
    { label: t('layout.tags.sortBy'), icon: 'arrows-sort', items: TAG_SORTS.map((v) => choice('sort', v, t(`layout.tags.sorts.${v}`))) },
    { label: t('layout.tags.groupBy'), icon: 'layout-list', visible: !group, items: [choice('groupBy', 'alphabet', t('layout.tags.alphabet')), choice('groupBy', 'groups', t('layout.tags.groups'))] },
    { label: t('layout.tags.view'), icon: 'layout-grid', items: TAG_LAYOUTS.value.map((x) => choice('layout', x.value, x.label, x.icon)) },
  ]
}
function ctxBackground(e) {
  if (e.defaultPrevented || e.target.closest('input, textarea')) return
  e.preventDefault()
  bgMenu.value.show(e)
}

// ---------------------------------------------------------------- groups
function chooseGroup(e, g) {
  place.value = g.id
  if (!S.phone) return
  // in a phone's row the groups inside follow the one chosen
  tagGroupOpen[g.id] = true
  const row = e.currentTarget
  nextTick(() => row.scrollIntoView({ block: 'nearest', inline: 'center', behavior: 'smooth' }))
}
function ctxGroup(e, g) {
  place.value = g.id
  groupItems.value = groupEdits.menu(g)
  groupMenu.value.show(e)
}
watch(() => S.renameSide, (r) => {
  if (r?.kind !== 'tagGroup') return
  S.renameSide = null
  const [one] = targets()
  if (selected.value.size === 1 && one) renaming.value = { id: one.id, name: one.name }
  else if (currentGroup.value) groupEdits.rename(currentGroup.value)
})
function key(e) {
  if (e.target.tagName === 'INPUT' || e.target.tagName === 'TEXTAREA') return
  if (e.key === 'Delete' && selected.value.size) confirmRemove(targets())
  else if (e.key === 'Delete' && currentGroup.value) groupEdits.remove(currentGroup.value)
}
function startAddTag() {
  addingTag.value = ''
  nextTick(() => document.querySelector('.add-tag input')?.focus())
}
</script>

<template>
  <div class="tagsview" tabindex="-1" @keydown="key" @contextmenu="ctxBackground">
    <aside class="groups">
      <div class="g" :class="{ active: place === 'all' }" @click="place = 'all'"><AppIcon name="bookmark" :size="18" /><span class="grow">{{ $t('tags.view.allTags') }}</span><span class="count">{{ allTags.length }}</span></div>
      <div class="g" :class="{ active: place === 'none' }" data-drop="tgroup:none" @click="place = 'none'"><AppIcon name="folder-question" :size="18" /><span class="grow">{{ $t('tags.view.uncategorized') }}</span><span class="count">{{ tagCounts.none }}</span></div>
      <div class="g" :class="{ active: place === 'starred' }" data-drop="tgroup:star" @click="place = 'starred'"><AppIcon name="star" :size="18" /><span class="grow">{{ $t('tags.view.starred') }}</span><span class="count">{{ tagCounts.starred }}</span></div>
      <div class="head row" data-drop="tgroup-root"><span class="section-title grow">{{ $t('tags.view.groups', { n: groups.length }) }}</span><button class="icon-btn mini" v-tooltip="$t('tags.view.newGroup')" @click="groupEdits.add()"><AppIcon name="plus" :size="15" /></button></div>
      <div data-drop-list>
        <TagGroupRow v-for="r in groupEdits.rows()" :key="r.key" :row="r" :edits="groupEdits" :active="place === r.g?.id" :count="tagCounts.byGroup.get(r.g?.id) || 0" @choose="chooseGroup($event, r.g)" @menu="ctxGroup($event, r.g)" />
      </div>
    </aside>
    <div class="main">
      <div ref="cols" class="cols" @pointerdown="bandDown" @click="clearByTouch">
        <template v-if="currentGroup">
          <h2><span>{{ currentGroup.name }}</span> <span class="count big">({{ shown.length }})</span><button class="icon-btn mini" v-tooltip="$t('tags.view.newTag')" @click="startAddTag"><AppIcon name="plus" :size="16" /></button></h2>
        </template>
        <section v-for="s in sections" :key="s.key">
          <h3 v-if="s.name"><span v-if="s.color" class="head-dot" :style="{ background: s.color }" />{{ s.name }} <span class="count big">({{ s.list.length }})</span></h3>
          <div class="tag-list" :class="view.layout">
            <div v-for="t in s.list" :key="t.id" class="tag" :class="{ sel: selected.has(t.id) }" :data-tag="t.name" @click="click($event, t)" @dblclick="showTagged([t])" @pointerdown="dragTag($event, t)" @contextmenu.prevent="ctx($event, t)">
              <AppIcon v-if="t.starred" name="star-filled" :size="12" class="star" :style="{ color: tagColor(t) || undefined }" />
              <span v-else class="bullet" :style="{ background: tagColor(t) || undefined }" />
              <InputText v-if="renaming && renaming.id === t.id" v-model="renaming.name" v-focus class="field inline" @click.stop @pointerdown.stop @keydown.enter="finishRename" @keydown.esc="renaming = null" @blur="finishRename" />
              <span v-else class="ellipsis name"><AppHighlight :text="t.name" :q="q" /></span>
              <span class="count">({{ t.count }})</span>
            </div>
          </div>
        </section>
        <div v-if="addingTag !== null" class="add-tag"><InputText v-model="addingTag" class="field inline" :placeholder="$t('tags.view.tagName')" @keydown.enter="finishAddTag" @keydown.esc="addingTag = null" @blur="finishAddTag" /></div>
        <div v-if="band" class="band" :style="{ left: band.x + 'px', top: band.y + 'px', width: band.w + 'px', height: band.h + 'px' }" />
        <div v-if="!flat.length && addingTag === null" class="faint empty">{{ q ? $t('tags.view.noMatch') : currentGroup ? $t('tags.view.emptyGroup') : $t('tags.view.empty') }}</div>
      </div>
    </div>
    <AppMenu ref="menu" :model="() => menuItems" searchable />
    <AppMenu ref="bgMenu" :model="bgItems" />
    <AppMenu ref="groupMenu" :model="() => groupItems" searchable />
  </div>
</template>

<style scoped>
.tagsview { position: absolute; inset: 0; display: flex; outline: none; }
.groups { width: round(18.32rem, 1px); flex: none; padding: calc(0.7rem * var(--g)) var(--pane-pad); overflow-y: auto; }
.g { position: relative; display: flex; align-items: center; gap: calc(0.56rem * var(--g)); height: round(2.1rem * var(--row), 1px); padding: 0 calc(0.56rem * var(--g)); border-radius: calc(6px * var(--r)); font-size: 1rem; }
.g .ico { color: var(--text-muted); }
.g:hover { background: var(--hover); }
.g.active { background: var(--active); }
.head { margin: calc(1.12rem * var(--g)) 0 calc(0.28rem * var(--g)); padding: 0 calc(0.42rem * var(--g)) 0 calc(0.7rem * var(--g)); }
.icon-btn.mini { min-width: round(1.54rem, 1px); height: round(1.54rem, 1px); padding: 0; }
.main { flex: 1; min-width: 0; min-height: 0; display: flex; flex-direction: column; }
.cols { position: relative; flex: 1; min-height: 0; overflow-y: auto; user-select: none; padding: calc(0.7rem * var(--g)) var(--pane-pad) calc(2.1rem * var(--g)); }
h2 { display: flex; align-items: center; gap: calc(0.56rem * var(--g)); height: round(2.1rem * var(--row), 1px); margin: 0 0 calc(0.7rem * var(--g)); font-weight: 500; font-size: 1.45rem; }
section { padding: calc(0.56rem * var(--g)) 0 calc(0.84rem * var(--g)); }
/* level with the rows of the groups beside it */
section:first-of-type { padding-top: 0; }
section:first-of-type h3 { margin-top: 0; min-height: round(2.1rem * var(--row), 1px); }
section + section { border-top: 1px solid var(--border); }
h3 { display: flex; align-items: center; gap: calc(0.56rem * var(--g)); font-weight: 400; font-size: 1.15rem; margin: calc(0.28rem * var(--g)) 0 calc(0.7rem * var(--g)); }
.head-dot { width: round(0.7rem, 1px); height: round(0.7rem, 1px); border-radius: var(--round); }
.count.big { font-size: 0.92rem; }
.tag-list.grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(16.78rem, 1fr)); gap: 0 calc(1.68rem * var(--g)); }
.tag-list.list { display: flex; flex-direction: column; }
.tag { display: flex; align-items: center; gap: calc(0.63rem * var(--g)); height: round(2.1rem * var(--row), 1px); padding: 0 calc(0.56rem * var(--g)); border-radius: calc(6px * var(--r)); font-size: 1rem; cursor: default; min-width: 0; }
.tag:hover { background: var(--hover); }
.tag.sel { background: var(--selection); }
.name { min-width: 0; }
.bullet { width: 0.42rem; height: 0.42rem; margin: 0 calc(0.21rem * var(--g)); border-radius: var(--round); background: var(--text-faint); flex: none; }
.star { flex: none; color: var(--star); }
.band { position: absolute; border: 1px solid var(--accent); background: color-mix(in srgb, var(--accent) 15%, transparent); pointer-events: none; }
.empty { padding: calc(2.8rem * var(--g)); text-align: center; }
.add-tag { padding: calc(0.42rem * var(--g)) calc(0.56rem * var(--g)); max-width: 19.58rem; }
.field.inline { padding: 0.14rem calc(0.42rem * var(--g)); height: round(1.82rem, 1px); }
</style>
