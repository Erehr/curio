<script setup>
import { computed, ref, watch } from 'vue'
import { S } from '../app/state.js'
import { edit } from './edits.js'
import { selectAll, stopPicking } from './selection.js'
import { openPicker } from '../tags/tags.js'
import { cycleInspector } from '../layout/arrangement.js'
import AppIcon from '../shared/AppIcon.vue'
import ItemMenu from './ItemMenu.vue'

// What can be done with the items picked by touch, where there are no keys and no right button.
const menu = ref()
const inTrash = computed(() => S.scope.kind === 'trash')
const ids = () => [...S.selected]
// taking the last item off ends the picking, as leaving the view does
watch(() => S.selected.length, (n) => !n && stopPicking())
</script>

<template>
  <div class="picked" role="toolbar">
    <button class="icon-btn" :aria-label="$t('library.picking.stop')" @click="stopPicking"><AppIcon name="x" :size="20" /></button>
    <span class="n" :aria-label="$t('library.picking.count', { count: S.selected.length })">{{ S.selected.length.toLocaleString() }}</span>
    <span class="grow" />
    <button class="icon-btn" :aria-label="$t('grid.menu.selectAll')" @click="selectAll"><AppIcon name="select-all" :size="20" /></button>
    <template v-if="inTrash">
      <button class="icon-btn" :aria-label="$t('library.menu.items.restore')" @click="edit.trash(ids(), false)"><AppIcon name="restore" :size="20" /></button>
    </template>
    <template v-else>
      <button class="icon-btn" :aria-label="$t('library.menu.items.addTags')" @click="openPicker('tags', $event)"><AppIcon name="bookmark" :size="20" /></button>
      <button class="icon-btn" :aria-label="$t('library.menu.items.toFolders')" @click="openPicker('folders', $event)"><AppIcon name="folder-plus" :size="20" /></button>
      <button class="icon-btn" :aria-label="$t('library.menu.items.trash')" @click="edit.trash(ids(), true)"><AppIcon name="trash" :size="20" /></button>
    </template>
    <button v-if="S.phone" class="icon-btn" :aria-label="$t('layout.tips.showInspector')" @click="cycleInspector"><AppIcon name="info-circle" :size="20" /></button>
    <button class="icon-btn" :aria-label="$t('shared.menu.more')" @click="menu.show($event)"><AppIcon name="dots-vertical" :size="20" /></button>
    <ItemMenu ref="menu" />
  </div>
</template>

<style scoped>
.picked { display: flex; align-items: center; flex: none; height: 3.6rem; padding: 0 0.28rem; background: var(--panel); border-top: 1px solid var(--border); }
.picked .icon-btn { min-width: 2.94rem; height: 2.94rem; }
.n { font-size: 1.15rem; font-weight: 500; }
.grow { flex: 1; }
</style>
