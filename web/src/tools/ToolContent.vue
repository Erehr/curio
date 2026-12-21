<script setup>
import { S } from '../app/state.js'
import DuplicatesWindow from './DuplicatesWindow.vue'
import RenameWindow from './RenameWindow.vue'
import CompareWindow from './CompareWindow.vue'
import DownloadsWindow from './DownloadsWindow.vue'

// The tool shown, whichever window it is in.
const TOOL = { duplicates: DuplicatesWindow, rename: RenameWindow, compare: CompareWindow, downloads: DownloadsWindow }
</script>

<template>
  <component :is="TOOL[S.tool.tool]" v-if="TOOL[S.tool?.tool]" />
</template>

<style src="./tools.css"></style>
