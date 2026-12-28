<script setup>
import { computed, ref } from 'vue'
import Button from 'openvue/button'
import Checkbox from 'openvue/checkbox'
import Dialog from 'openvue/dialog'
import { S } from '../app/state.js'
import AppIcon from '../shared/AppIcon.vue'

// Which plugins of a ZIP file to add (plugins/adding.js).
const { plugins, done } = S.dialogs.pluginChoice
const picked = ref([])
// a problem is written to follow the plugin's name
const about = (p) => (p.problem ? p.problem[0].toUpperCase() + p.problem.slice(1) : p.description)
const usable = computed(() => plugins.filter((p) => !p.problem))
</script>

<template>
  <Dialog visible modal :header="$t('plugins.add.title')" :style="{ width: '32.17rem' }" @update:visible="done([])">
    <div class="choice">
      <label v-for="(p, n) in plugins" :key="n" class="choice-row" :class="{ off: p.problem }">
        <Checkbox v-model="picked" :value="p.id" :disabled="!!p.problem" />
        <AppIcon :name="p.icon || 'puzzle'" :size="20" class="choice-icon" />
        <span class="choice-text">
          <span class="choice-name">{{ p.name }} <span class="faint small">{{ p.here ? $t('plugins.add.replaces', { version: p.version, here: p.here }) : p.version }}</span></span>
          <span class="faint small">{{ about(p) }}</span>
        </span>
      </label>
    </div>
    <template #footer>
      <Button v-if="usable.length > 1 && picked.length < usable.length" :label="$t('plugins.add.all')" severity="secondary" text @click="picked = usable.map((p) => p.id)" />
      <Button :label="$t('plugins.add.ok')" :disabled="!picked.length" @click="done(picked)" />
      <Button :label="$t('common.cancel')" severity="secondary" @click="done([])" />
    </template>
  </Dialog>
</template>

<style scoped>
.choice { display: flex; flex-direction: column; gap: calc(0.28rem * var(--g)); max-height: 60vh; overflow-y: auto; }
.choice-row { display: flex; align-items: flex-start; gap: calc(0.7rem * var(--g)); padding: calc(0.56rem * var(--g)); border-radius: calc(6px * var(--r)); cursor: pointer; }
.choice-row:hover { background: var(--hover); }
.choice-row.off { cursor: default; opacity: 0.6; }
.choice-icon { flex: none; color: var(--text-muted); }
.choice-text { display: flex; flex-direction: column; min-width: 0; }
</style>
