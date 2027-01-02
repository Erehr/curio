<script setup>
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import Popover from 'openvue/popover'
import { S } from '../app/state.js'
import { edit } from './edits.js'
import { selectAll, stopPicking } from './selection.js'
import { shareItems } from './shares.js'
import { openPicker } from '../tags/tags.js'
import { cycleInspector, letGoInspector, pulled, pullInspector } from '../layout/arrangement.js'
import { STILL_PX, swiped } from '../shared/touch.js'
import { t } from '../shared/i18n.js'
import AppIcon from '../shared/AppIcon.vue'
import AppRating from '../shared/AppRating.vue'
import AppMenu from '../shared/AppMenu.vue'
import ItemMenu from './ItemMenu.vue'
import { canDeleteSubs, deleteSubfolders, pickedOf, scopeSubs, subfolderMenuItems } from '../display/groupLabels.js'

// What can be done with the items, or subfolders, picked by touch, where there are no keys and no right button. Delete is at the other end from the rest, so that no finger meets it by mistake. On a phone the toolbar says how many they are, and it is pulled up to the Inspector, as that is pulled down again.
const menu = ref()
const rate = ref()
const inTrash = computed(() => S.scope.kind === 'trash')
const ids = () => [...S.selected]
// taking the last item off ends the picking
watch(() => S.selected.length + S.pickedSubs.length, (n) => !n && stopPicking())
const subs = computed(() => pickedOf(scopeSubs()))
const subMenu = ref()
const picked = computed(() => S.selected.length || S.pickedSubs.length)
const pickAllSubs = () => (S.pickedSubs = scopeSubs().map((s) => s.key))
// where there is no Back, the menu ends the picking
const first = (all) => [{ label: t('grid.menu.selectAll'), icon: 'select-all', command: all }, { label: t('library.picking.stop'), icon: 'x', command: stopPicking }, { separator: true }]

const rows = computed(() => (void S.itemsVer, S.selected.map((id) => S.items.get(id)).filter(Boolean)))
const rating = computed(() => (rows.value.length && rows.value.every((r) => r.rating === rows.value[0].rating) ? rows.value[0].rating || 0 : 0))
const every = (key) => rows.value.length > 0 && rows.value.every((r) => r[key])
const favorite = computed(() => every('favorite'))
const explicit = computed(() => every('explicit'))
function setRating(n) {
  rate.value.hide()
  edit.rating(ids(), n ?? 0)
}

const bar = ref()
let from = null
function down(e) {
  if (S.phone && e.pointerType !== 'mouse') from = { id: e.pointerId, y: e.clientY, at: e.timeStamp }
}
function move(e) {
  if (e.pointerId !== from?.id) return
  const up = from.y - e.clientY
  if (pulled.value != null || up > STILL_PX) pullInspector(bar.value.offsetHeight + Math.max(0, up))
}
function up(e) {
  if (e.pointerId !== from?.id) return
  const dy = e.clientY - from.y
  letGoInspector(dy < 0 && e.type === 'pointerup' && swiped(dy, e.timeStamp - from.at))
  from = null
}
onBeforeUnmount(() => from && letGoInspector(false))
</script>

<template>
  <div ref="bar" class="picked" :class="{ pull: S.phone }" role="toolbar" @pointerdown="down" @pointermove="move" @pointerup="up" @pointercancel="up">
    <button v-if="S.phone" class="grip" :aria-label="$t('layout.tips.showInspector')" @click="cycleInspector"><i /></button>
    <button v-if="S.pickedSubs.length" class="icon-btn" :disabled="!canDeleteSubs(subs)" :aria-label="$t('sidebar.menu.delete')" @click="deleteSubfolders(subs)"><AppIcon name="trash" :size="20" /></button>
    <button v-else-if="!inTrash" class="icon-btn" :aria-label="$t('library.menu.items.trash')" @click="edit.trash(ids(), true)"><AppIcon name="trash" :size="20" /></button>
    <span v-if="!S.phone && S.picking === 'many'" class="n" :aria-label="$t('library.picking.count', { count: picked })">{{ picked.toLocaleString() }}</span>
    <span class="grow" />
    <template v-if="inTrash">
      <button class="icon-btn" :aria-label="$t('library.menu.items.restore')" @click="edit.trash(ids(), false)"><AppIcon name="restore" :size="20" /></button>
    </template>
    <template v-else-if="!S.pickedSubs.length">
      <button v-if="S.can.share" class="icon-btn" :aria-label="$t('library.menu.items.share')" @click="shareItems(ids())"><AppIcon name="share" :size="20" /></button>
      <button class="icon-btn" :aria-label="$t('library.menu.items.rating')" @click="rate.toggle($event)"><AppIcon name="star" :size="20" /></button>
      <button class="icon-btn" :aria-label="$t('library.menu.items.addTags')" @click="openPicker('tags', $event)"><AppIcon name="bookmark" :size="20" /></button>
      <button class="icon-btn" :aria-label="$t('library.menu.items.toFolders')" @click="openPicker('folders', $event)"><AppIcon name="folder-plus" :size="20" /></button>
    </template>
    <button class="icon-btn" :aria-label="$t('shared.menu.more')" @click="(S.pickedSubs.length ? subMenu : menu).show($event)"><AppIcon name="dots-vertical" :size="20" /></button>
    <ItemMenu ref="menu" :top="() => first(selectAll)" />
    <AppMenu ref="subMenu" :model="() => [...first(pickAllSubs), ...subfolderMenuItems(subs)]" searchable />
    <Popover ref="rate" class="rate-pop">
      <div class="rate">
        <AppRating :model-value="rating" :size="22" @update:model-value="setRating" />
        <button class="icon-btn" :class="{ fav: favorite }" :aria-label="$t('inspector.favorite')" :aria-pressed="favorite" @click="edit.favorite(ids(), !favorite)"><AppIcon :name="favorite ? 'heart-filled' : 'heart'" :size="20" /></button>
        <button class="icon-btn" :class="{ exp: explicit }" :aria-label="$t('inspector.explicit')" :aria-pressed="explicit" @click="edit.explicit(ids(), !explicit)"><AppIcon name="shield-exclamation" :size="20" /></button>
      </div>
    </Popover>
  </div>
</template>

<style scoped>
.picked { position: relative; display: flex; align-items: center; flex: none; height: 3.6rem; padding: 0 0.28rem; background: var(--panel); border-top: 1px solid var(--border); }
.picked > .icon-btn { flex: 0 1 2.94rem; min-width: 2.3rem; height: 2.94rem; }
.pull { height: 4.2rem; padding-top: 0.7rem; touch-action: none; }
.grip { position: absolute; left: 50%; top: 0; width: 7rem; height: 1.12rem; margin-left: -3.5rem; padding: 0; border: 0; background: transparent; }
.grip i { display: block; width: 2.6rem; height: 0.3rem; margin: 0.21rem auto 0; border-radius: var(--round); background: color-mix(in srgb, var(--text) 28%, transparent); }
.n { font-size: 1.15rem; font-weight: 500; }
.grow { flex: 1; }
.rate { display: flex; align-items: center; }
.rate :deep(.p-rating) { gap: 0; margin-right: auto; padding-right: 1.4rem; }
.rate :deep(.p-rating-option) { padding: 0.42rem; }
.rate .icon-btn { width: 2.6rem; height: 2.6rem; }
.rate .fav { color: #e5686b; }
.rate .exp { color: var(--warning); }
</style>
