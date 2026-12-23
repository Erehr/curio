<script setup>
import { computed, ref, watch } from 'vue'
import Popover from 'openvue/popover'
import { S } from '../app/state.js'
import { edit } from './edits.js'
import { selectAll, stopPicking } from './selection.js'
import { openPicker } from '../tags/tags.js'
import { cycleInspector } from '../layout/arrangement.js'
import { swiped } from '../shared/touch.js'
import { t } from '../shared/i18n.js'
import AppIcon from '../shared/AppIcon.vue'
import AppRating from '../shared/AppRating.vue'
import ItemMenu from './ItemMenu.vue'

// What can be done with the items picked by touch, where there are no keys and no right button. On a phone it is pulled up to the Inspector, as that is pulled down again.
const menu = ref()
const rate = ref()
const inTrash = computed(() => S.scope.kind === 'trash')
const ids = () => [...S.selected]
// taking the last item off ends the picking, as leaving the view does
watch(() => S.selected.length, (n) => !n && stopPicking())
const first = () => [{ label: t('grid.menu.selectAll'), icon: 'select-all', command: selectAll }, { separator: true }]

const rows = computed(() => (void S.itemsVer, S.selected.map((id) => S.items.get(id)).filter(Boolean)))
const rating = computed(() => (rows.value.length && rows.value.every((r) => r.rating === rows.value[0].rating) ? rows.value[0].rating || 0 : 0))
const favorite = computed(() => rows.value.length > 0 && rows.value.every((r) => r.favorite))
function setRating(n) {
  rate.value.hide()
  edit.rating(ids(), n ?? 0)
}

let from = null
function down(e) {
  if (S.phone && e.pointerType !== 'mouse') from = { id: e.pointerId, y: e.clientY, at: e.timeStamp }
}
function up(e) {
  if (e.pointerId !== from?.id) return
  const dy = e.clientY - from.y
  if (dy < 0 && swiped(dy, e.timeStamp - from.at)) S.drawer = 'inspector'
  from = null
}
</script>

<template>
  <div class="picked" :class="{ pull: S.phone }" role="toolbar" @pointerdown="down" @pointerup="up" @pointercancel="from = null">
    <button v-if="S.phone" class="grip" :aria-label="$t('layout.tips.showInspector')" @click="cycleInspector"><i /></button>
    <button class="icon-btn" :aria-label="$t('library.picking.stop')" @click="stopPicking"><AppIcon name="x" :size="20" /></button>
    <span class="n" :aria-label="$t('library.picking.count', { count: S.selected.length })">{{ S.selected.length.toLocaleString() }}</span>
    <span class="grow" />
    <template v-if="inTrash">
      <button class="icon-btn" :aria-label="$t('library.menu.items.restore')" @click="edit.trash(ids(), false)"><AppIcon name="restore" :size="20" /></button>
    </template>
    <template v-else>
      <button class="icon-btn" :aria-label="$t('library.menu.items.rating')" @click="rate.toggle($event)"><AppIcon name="star" :size="20" /></button>
      <button class="icon-btn" :aria-label="$t('library.menu.items.addTags')" @click="openPicker('tags', $event)"><AppIcon name="bookmark" :size="20" /></button>
      <button class="icon-btn" :aria-label="$t('library.menu.items.toFolders')" @click="openPicker('folders', $event)"><AppIcon name="folder-plus" :size="20" /></button>
      <button class="icon-btn" :aria-label="$t('library.menu.items.trash')" @click="edit.trash(ids(), true)"><AppIcon name="trash" :size="20" /></button>
    </template>
    <button class="icon-btn" :aria-label="$t('shared.menu.more')" @click="menu.show($event)"><AppIcon name="dots-vertical" :size="20" /></button>
    <ItemMenu ref="menu" :top="first" />
    <Popover ref="rate">
      <div class="rate">
        <AppRating :model-value="rating" :size="32" @update:model-value="setRating" />
        <button class="icon-btn" :class="{ fav: favorite }" :aria-label="$t('inspector.favorite')" :aria-pressed="favorite" @click="edit.favorite(ids(), !favorite)"><AppIcon :name="favorite ? 'heart-filled' : 'heart'" :size="30" /></button>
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
.rate { display: flex; align-items: center; justify-content: space-between; gap: 1.4rem; padding: 0.56rem 0.28rem; }
.rate .icon-btn { width: 3.2rem; height: 3.2rem; }
.rate .fav { color: #e5686b; }
</style>
