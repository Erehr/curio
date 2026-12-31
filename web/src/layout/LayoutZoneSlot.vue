<script setup>
import { computed, inject, ref } from 'vue'
import { S } from '../app/state.js'
import { L, editZones, movePart } from './arrangement.js'
import { saveUi } from '../app/preferences.js'
import { baseOf, barRoom, fitsZone, formOf, hidePart, orderPinMarkers, widgetInfo } from './widgets.js'
import { beginDrag, keepHold } from '../app/dragDrop.js'
import AppIcon from '../shared/AppIcon.vue'
import BrowseWidgets from '../sidebar/BrowseWidgets.vue'
import { onChosen } from '../sidebar/sidebar.js'
import ToolbarWidgets from './ToolbarWidgets.vue'
import ViewerTool from '../plugins/ViewerTool.vue'
import { supplied } from '../plugins/viewerTools.js'
import ItemWidgets from '../library/ItemWidgets.vue'
import SelectionWidgets from '../library/SelectionWidgets.vue'
import DisplaySpectrumMap from '../display/DisplaySpectrumMap.vue'
import TagWidgets from '../tags/TagWidgets.vue'
import { tagFocus } from '../tags/tagFocus.js'
import FilterBar from '../filters/FilterBar.vue'
import LayoutZone from './LayoutZone.vue'
import PluginWidgets from '../plugins/PluginWidgets.vue'
import LayoutZoneSlotCollapsedWidget from './LayoutZoneSlotCollapsedWidget.vue'
import ViewerSearch from '../viewer/ViewerSearch.vue'
import ViewerContents from '../viewer/ViewerContents.vue'
import ViewerBookmarks from '../viewer/ViewerBookmarks.vue'
import { viewerSearch } from '../viewer/viewerSearch.js'
import { viewerNav } from '../viewer/viewerNav.js'
import { widgetEmpty } from '../library/itemSelectors.js'

// One placed widget. While editing, the real widget itself can be dragged to another place, or onto
// the edit window to remove it; lists and details fold down to their headings so the layout is easy
// to read. Widgets about the selection only show while they apply.
// `popup`: drawn inside the popup of its own icon, open in full and with nothing of the edit mode.
const props = defineProps({ id: String, zone: String, index: Number, mode: String, popup: Boolean })
const BROWSE = ['libswitcher', 'libcard', 'favorites', 'smart', 'folders', 'tags', 'taggroups', 'locations', 'libraries', 'panels', 'libfilter', 'b.menu', 'b.add', 'b.libswitch', 'b.library', 'm.quick', 'm.favorites', 'm.smart', 'm.folders', 'm.tags', 'm.locations', 'm.libraries']
const base = computed(() => baseOf(props.id))
const info = computed(() => widgetInfo(props.id, S.contrib, S.sidebar.fields, S.actions))
const applies = computed(() => {
  const w = info.value?.when
  if (!w) return true
  const n = S.selected.length
  return w === 'one' ? n === 1 : w === 'many' ? n > 1 : w === 'some' ? n > 0 : n === 0
})
// an icon for a widget that would show nothing for this item goes too, as the widget does in an open sidebar
const empty = computed(() => collapsed.value && !S.customize && (sheet.value ? !listed() : !!info.value?.when && applies.value && (info.value.page ? pageEmpty.value : widgetEmpty(info.value, base.value))))
// a plugin's widget behind an icon stays loaded, out of sight, and is moved into the popup when it opens: its page then shows at once and can say it has nothing to show
const kept = computed(() => collapsed.value && applies.value && !!info.value?.page && !S.customize)
const keep = ref(null)
const pageEmpty = ref(false)
// the Filters button shows and hides the filters wherever they are placed, not only in the filter bar
const filtersOff = computed(() => base.value === 'filters' && L().filterbar === false && !S.customize)
// a viewer page's control shows while the page gives it
const toolOff = computed(() => !!info.value?.tool && !S.customize && !supplied(info.value.tool))
// a widget for one display layout shows while items are in it
const viewOff = computed(() => !S.customize && ((!!info.value?.display && L().layout !== info.value.display) || (!!info.value?.tags && !tagFocus.value)))
// in-document search, contents and bookmarks show only while the open viewer supplies them
const searchOff = computed(() => base.value === 'v.search' && !S.customize && !viewerSearch.available)
const navOff = computed(() => !S.customize && ((base.value === 'v.contents' && (!viewerNav.available || !viewerNav.contents.length)) || (base.value === 'v.bookmarks' && !viewerNav.available)))
// a viewer's widget in a kind's Inspector waits for an item of it to be open, as the grid's selection shares that Inspector
const viewerOff = computed(() => !S.customize && !S.viewer && info.value?.group === 'viewer')
const headOnly = computed(() => !props.popup && S.customize && props.mode !== 'bar' && (info.value?.scroll || info.value?.when))
// too wide for where it sits: its icon, opening it in a popup (in a toolbar a widget about the selection waits, greyed; in a compact sidebar it hides like in an open one)
const collapsed = computed(() => {
  if (props.popup) return false
  if (sheet.value) return true
  const form = formOf(info.value)
  return (props.mode === 'rail' && (form === 'panel' || form === 'inline')) || (props.mode === 'bar' && form === 'panel')
})
// Beside a phone's grid these open as they are in the whole Library, whose rows a finger can unfold and hold, and go once something in them is chosen.
const SHEETS = ['favorites', 'smart', 'folders', 'tags', 'taggroups', 'locations', 'panels']
const sheet = computed(() => S.phone && props.mode === 'rail' && SHEETS.includes(base.value))
// the lists with a heading of their own, while it shows
const headed = computed(() => !collapsed.value && !headOnly.value && (base.value === 'libraries' || SHEETS.includes(base.value)))
const FAVORITES = { folder: 'folders', smart: 'smart', root: 'roots', tag: 'tags' }
const listed = () => (base.value === 'favorites' ? S.sidebar.favorites?.some((f) => S.sidebar[FAVORITES[f.kind]]?.some((x) => x.id === f.id)) : base.value === 'tags' ? S.sidebar.tags.some((t) => t.count) : base.value === 'taggroups' ? S.sidebar.tagGroups.length > 0 : base.value === 'panels' ? S.contrib.panels.some((p) => p.filters.length) : true)
const closeSheet = props.popup && SHEETS.includes(baseOf(props.id)) ? inject('closeCollapsed', null) : null
const chosen = closeSheet ? onChosen(closeSheet) : undefined
const panelPad = computed(() => props.mode === 'panel' && !props.popup && !info.value?.scroll && ['launcher', 'inline'].includes(formOf(info.value)))

function dragPart(e) {
  beginDrag(e, {
    drop: (target, where) => {
      const zones = editZones()
      if (target === 'palette') hidePart(zones, props.id)
      else {
        const [, zone, at] = target.split(':')
        movePart(zones, props.id, zone, Number(at) + (where === 'after' ? 1 : 0))
        orderPinMarkers(zones[zone])
      }
      saveUi()
    },
  }, info.value?.label || props.id, { hold: true, room: (box) => barRoom(info.value, box), sort: (t) => t.startsWith('zone:'), lift: e.currentTarget.closest('.slot'), radius: info.value?.isRow ? '0' : undefined, wide: !!info.value?.isRow, accept: (t) => t === 'palette' || (t.startsWith('zone:') && fitsZone(info.value, t.split(':')[1])) })
}
// the button's own tooltip shows alone
const overRemove = ref(false)
// a finger's tap that only brings the button up can still end on it
let pressed = false
const press = () => (pressed = true)
function remove() {
  if (!pressed) return
  pressed = false
  hidePart(editZones(), props.id)
  saveUi()
}
</script>

<template>
  <div v-if="info && (applies || S.customize || (collapsed && mode === 'bar')) && !empty && !filtersOff && !toolOff && !viewOff && !searchOff && !navOff && !viewerOff" class="slot" :class="['part-' + base.replace('.', '-'), { 'popup-part': popup, 'panel-pad': panelPad, headed }]" :data-drop="S.customize && !popup ? `zone:${zone}:${index}` : undefined" @click="chosen">
    <LayoutZoneSlotCollapsedWidget v-if="collapsed" :id="base" :info="info" :mode="mode" :disabled="!applies && !S.customize" :keep="kept ? keep : null"><LayoutZoneSlot v-if="!kept" :id="id" :zone="zone" :index="index" mode="panel" popup /></LayoutZoneSlotCollapsedWidget>
    <div v-else-if="headOnly" class="edit-head"><AppIcon :name="info.icon" :size="16" /><span class="ellipsis grow">{{ info.label }}</span></div>
    <template v-else>
      <div v-if="info.fixed" class="pin-line"><AppIcon name="pin" :size="12" />{{ base === 'pin.top' ? $t('layout.pinTop') : $t('layout.pinBottom') }}</div>
      <div v-else-if="base === 'gap'" class="room-gap" />
      <div v-else-if="base === 'spacer'" class="room-elastic" />
      <div v-else-if="base === 'separator'" class="room-line" />
      <LayoutZone v-else-if="base === 'row'" :name="id" :mode="mode === 'rail' ? 'rail' : 'bar'" class="row-zone" data-window-drag />
      <BrowseWidgets v-else-if="BROWSE.includes(base) || base.startsWith('q.') || base.startsWith('view:')" :id="base" :mode="mode" :popup="popup" />
      <PluginWidgets v-else-if="info.page" :id="id" :popup="popup" />
      <FilterBar v-else-if="base === 'filters'" :mode="mode" />
      <SelectionWidgets v-else-if="base === 'w.batch' || base === 'w.summary'" :many="base === 'w.batch'" />
      <DisplaySpectrumMap v-else-if="base === 'w.spectrum'" />
      <TagWidgets v-else-if="info.tags" :id="base" />
      <ViewerSearch v-else-if="base === 'v.search'" :popup="popup" />
      <ViewerContents v-else-if="base === 'v.contents'" :id="id" :popup="popup" />
      <ViewerBookmarks v-else-if="base === 'v.bookmarks'" :id="id" :popup="popup" />
      <ItemWidgets v-else-if="info.when" :id="id" :popup="popup" />
      <ViewerTool v-else-if="info.tool" :id="info.tool.id" :tool="info.tool" />
      <ToolbarWidgets v-else :id="base" :mode="mode" />
    </template>
    <!-- the pinned edges stay where they are: widgets move across them -->
    <div v-if="S.customize && !popup && !info.fixed" class="slot-over" :class="{ 'row-grip': base === 'row' }" v-tooltip.bottom="overRemove ? '' : info.label" @pointerdown="dragPart" @touchmove="keepHold">
      <AppIcon v-if="base === 'row'" name="grip-vertical" :size="14" />
      <button class="slot-x" data-drag-skip v-tooltip="$t('common.remove')" @pointerenter="overRemove = true" @pointerleave="overRemove = false" @pointerdown.stop="press" @click="remove"><AppIcon name="x" :size="11" /></button>
    </div>
  </div>
  <Teleport v-if="kept" to="body">
    <div class="kept-widgets" inert><div ref="keep" class="kept-widget"><PluginWidgets :id="id" popup @empty="(v) => (pageEmpty = v)" /></div></div>
  </Teleport>
</template>
