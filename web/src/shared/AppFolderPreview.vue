<script setup>
import { computed } from 'vue'
import AppIcon from './AppIcon.vue'
import { readableOn, toHex } from './theme.js'

// Vector 4:3 folder silhouette shared by Folder (preview tucked inside) and Icon modes; neutral by default and tinted when a folder has a colour.
const props = defineProps({
  src: { type: String, default: '' },
  icon: { type: String, default: '' },
  color: { type: String, default: '' },
  iconSize: { type: Number, default: 28 },
  compact: { type: Boolean, default: false },
})

const hasPic = computed(() => !!props.src && !props.compact)
const customIcon = computed(() => (props.icon && props.icon !== 'folder' ? props.icon : ''))
const badgeSize = computed(() => (hasPic.value ? Math.max(12, Math.round(props.iconSize * 0.5)) : props.compact ? Math.max(11, Math.round(props.iconSize * 0.58)) : props.iconSize))

const tintStyle = computed(() => {
  const c = String(props.color || '').trim()
  if (!c) return undefined
  const isVar = /^var\(/i.test(c)
  return {
    '--fp-back': `color-mix(in srgb, ${c} 76%, black)`,
    '--fp-front': c,
    '--fp-ico': isVar ? 'var(--accent-text)' : readableOn(toHex(c)),
  }
})
</script>

<template>
  <div class="fp" :class="{ open: hasPic, tinted: !!color, compact }" :style="tintStyle">
    <svg class="fp-svg fp-back" viewBox="0 0 120 90" preserveAspectRatio="xMidYMid meet" aria-hidden="true">
      <path class="fp-back-path" d="M 10,4 H 42 C 47,4 49,6 52,10 C 54,12.5 56,14 60,14 H 110 A 8,8 0 0 1 118,22 V 78 A 8,8 0 0 1 110,86 H 10 A 8,8 0 0 1 2,78 V 12 A 8,8 0 0 1 10,4 Z" />
    </svg>
    <div v-if="hasPic" class="fp-pic">
      <img :src="src" draggable="false" decoding="async" />
    </div>
    <svg class="fp-svg fp-front" viewBox="0 0 120 90" preserveAspectRatio="xMidYMid meet" aria-hidden="true">
      <path v-if="hasPic" class="fp-front-path" d="M 2,58 A 4,4 0 0 1 6,54 H 40 C 44,54 46,52.5 49,51 C 51,50 53,49.5 57,49.5 H 114 A 4,4 0 0 1 118,53.5 V 78 A 8,8 0 0 1 110,86 H 10 A 8,8 0 0 1 2,78 Z" />
      <path v-else class="fp-front-path" d="M 2,27 A 5,5 0 0 1 7,22 H 40 C 44,22 46,20.5 49,19 C 51,18 53,17.5 57,17.5 H 113 A 5,5 0 0 1 118,22.5 V 78 A 8,8 0 0 1 110,86 H 10 A 8,8 0 0 1 2,78 Z" />
    </svg>
    <span v-if="customIcon && (!compact || iconSize >= 18)" class="fp-ico" :class="{ pocket: hasPic }">
      <AppIcon :name="customIcon" :size="badgeSize" />
    </span>
  </div>
</template>

<style scoped>
.fp { position: relative; width: 100%; height: 100%; --fp-back: var(--folder-back); --fp-front: var(--folder-front); --fp-ico: var(--text-muted); }
.fp-svg { position: absolute; inset: 0; width: 100%; height: 100%; display: block; pointer-events: none; }
.fp-back-path { fill: var(--fp-back); }
.fp-front-path { fill: var(--fp-front); }
/* 5 viewBox units inset from back-plate top (14) and left/right edges (2, 118) for equal top and side padding */
.fp-pic { position: absolute; left: 5.833%; right: 5.833%; top: 21.111%; bottom: 14%; border-radius: calc(4px * var(--r)); overflow: hidden; background: var(--surface); }
.fp-pic img { width: 100%; height: 100%; object-fit: cover; object-position: 50% 25%; display: block; }
.fp-ico { position: absolute; left: 50%; top: 58%; transform: translate(-50%, -50%); color: var(--fp-ico); opacity: 0.78; pointer-events: none; display: inline-flex; align-items: center; justify-content: center; }
.fp-ico.pocket { left: auto; right: 10%; top: 75%; transform: translateY(-50%); opacity: 0.85; }
.fp.tinted .fp-ico { opacity: 0.9; }
</style>
