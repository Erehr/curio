<script>
let legacyModelsChecked = false
</script>

<script setup>
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { S } from '../app/state.js'
import { flushWith, saveUi } from '../app/preferences.js'
import { call, callFor } from '../platform/ipc.js'
import { modelFileUrl } from '../platform/fileUrls.js'
import { language, t } from '../shared/i18n.js'
import { pluginKeys } from '../plugins/pluginActions.js'
import { clearViewerZoom, setViewerZoom } from '../viewer/viewerControls.js'
import { MB, TooLarge, disposeModel, loadModel, loadThree, materialsOf, ownMaterials, plainMesh } from './modelLoader.js'
import { HOME, figure, fitDistance, gridFor, solidOf, upAxis } from './modelMath.js'

// The built-in 3D model viewer: one model at a time in a three.js scene, with tools in Curio's toolbar.
const props = defineProps({ item: { type: Object, required: true } })

const PLUGIN = 'builtin.format.model'
const FILE_LIMIT = 512 * MB
const HEAVY = 5_000_000
const MEASURED = 2_000_000
const FOV = 45
const EDGE_ANGLE = 20
const KEYS = ['fit', 'grid', 'edges', 'textures', 'details', 'shading']
const SHADINGS = ['materials', 'plain', 'normals', 'wireframe']
const MAPS = ['map', 'normalMap', 'bumpMap', 'roughnessMap', 'metalnessMap', 'aoMap', 'emissiveMap', 'specularMap', 'alphaMap', 'lightMap', 'displacementMap']
const MM = { 'µm': 0.001, mm: 1, cm: 10, m: 1000, in: 25.4, ft: 304.8 }
const DEFAULT_PREFS = { grid: true, edges: false, textures: true, details: false, shading: 'materials', light: 1 }

const prefs = computed(() => ({ ...DEFAULT_PREFS, ...S.ui.models }))
const setPref = (patch) => {
  S.ui.models = { ...prefs.value, ...patch }
  saveUi()
}

// One-time import of legacy curio.models plugin settings when S.ui.models has not been saved yet.
if (!S.ui.models && !legacyModelsChecked && S.can.files) {
  legacyModelsChecked = true
  call('plugin_settings_get', { plugin: 'curio.models' }).then((s) => {
    if (!s || typeof s !== 'object' || S.ui.models) return
    const next = {}
    for (const k of ['grid', 'edges', 'textures', 'details']) if (typeof s[k] === 'boolean') next[k] = s[k]
    if (SHADINGS.includes(s.shading)) next.shading = s.shading
    if (Number.isFinite(s.light)) next.light = Math.min(2, Math.max(0.2, s.light))
    if (Object.keys(next).length) setPref(next)
  }).catch(() => {})
}

const stageEl = ref(null)
const statusText = ref('')
const problemText = ref('')
const detailRows = ref([])
const showDetails = computed(() => prefs.value.details && hasModel.value)
const hasModel = ref(false)
const modelMeta = ref({ heavy: false, textured: false, up: 'auto' })

let THREE = null
let renderer = null
let scene = null
let camera = null
let ambient = null
let head = null
let controls = null
let plain = null
let plainPoints = null
let normals = null
let wire = null
let edgeLines = null
let sharedMaterials = null
let resizeObserver = null
let cur = null
let loading = 0
let loadAbort = null
let frame = 0
let saveTimer = 0
let unsaved = null
let measureTimer = 0
let unmounted = false

const probe = document.createElement('canvas').getContext('2d')
function themeColour(name, fallback) {
  probe.fillStyle = fallback
  probe.fillStyle = getComputedStyle(document.documentElement).getPropertyValue(name).trim() || fallback
  return new THREE.Color(probe.fillStyle)
}

const draw = () => {
  if (!renderer || unmounted) return
  frame ||= requestAnimationFrame(tick)
}

function tick() {
  frame = 0
  if (!renderer || unmounted) return
  if (controls?.update()) draw()
  renderer.render(scene, camera)
}

async function ensureScene() {
  if (renderer) return
  const loaded = await loadThree()
  if (unmounted || renderer) return
  THREE = loaded.THREE
  const OrbitControls = loaded.OrbitControls
  renderer = new THREE.WebGLRenderer({ antialias: true })
  renderer.setPixelRatio(Math.min(devicePixelRatio, 2))
  stageEl.value?.append(renderer.domElement)
  scene = new THREE.Scene()
  camera = new THREE.PerspectiveCamera(FOV, 1, 0.01, 1000)
  ambient = new THREE.AmbientLight(0xffffff, 1.5)
  head = new THREE.DirectionalLight(0xffffff, 1.8)
  camera.add(head)
  scene.add(camera, ambient)
  controls = new OrbitControls(camera, renderer.domElement)
  controls.enableDamping = true
  controls.dampingFactor = 0.12
  controls.zoomToCursor = true
  controls.mouseButtons = { LEFT: THREE.MOUSE.ROTATE, MIDDLE: THREE.MOUSE.PAN, RIGHT: THREE.MOUSE.PAN }
  plain = new THREE.MeshStandardMaterial({ roughness: 0.75, metalness: 0, side: THREE.DoubleSide })
  plainPoints = new THREE.PointsMaterial({ size: 2, sizeAttenuation: false })
  normals = new THREE.MeshNormalMaterial({ side: THREE.DoubleSide })
  wire = new THREE.MeshBasicMaterial({ wireframe: true })
  edgeLines = new THREE.LineBasicMaterial()
  sharedMaterials = new Set([plain, plainPoints, normals, wire, edgeLines])
  controls.addEventListener('change', () => {
    draw()
    keep()
  })
  renderer.domElement.addEventListener('dblclick', () => {
    if (!cur) return
    fit()
    keep()
  })
  if (stageEl.value) {
    resizeObserver = new ResizeObserver(resize)
    resizeObserver.observe(stageEl.value)
  }
  colours()
  lights()
}

function colours() {
  if (!renderer || !THREE) return
  const bg = themeColour('--bg', '#202124')
  const text = themeColour('--text', '#e8e8e8')
  renderer.setClearColor(bg)
  plain.color.copy(text).lerp(bg, 0.3)
  plainPoints.color.copy(text)
  wire.color.copy(text)
  edgeLines.color.copy(themeColour('--text-muted', '#9a9a9a'))
  if (cur) floor()
  draw()
}

function lights() {
  if (!ambient || !head) return
  ambient.intensity = 1.5 * prefs.value.light
  head.intensity = 1.8 * prefs.value.light
  draw()
}

function bare(own) {
  const one = (m) => {
    const c = m.clone()
    for (const k of MAPS) if (k in c) c[k] = null
    c.needsUpdate = true
    return c
  }
  return Array.isArray(own) ? own.map(one) : one(own)
}

function applyLook() {
  if (!cur || !THREE) return
  const p = prefs.value
  cur.model.traverse((o) => {
    if (!o.isMesh && !o.isPoints) return
    if (o.userData.own === undefined) o.userData.own = o.material
    const own = o.userData.own
    if (o.isPoints) return void (o.material = p.shading === 'materials' && !plainMesh(THREE, o) ? own : plainPoints)
    if (p.shading === 'normals') o.material = normals
    else if (p.shading === 'wireframe') o.material = wire
    else if (p.shading === 'plain' || plainMesh(THREE, o)) o.material = plain
    else if (!p.textures) o.material = (o.userData.bare ||= bare(own))
    else o.material = own
    for (const m of materialsOf(o)) m.side = THREE.DoubleSide
  })
  draw()
}

function seat() {
  const { model, holder } = cur
  holder.position.set(0, 0, 0)
  model.rotation.x = upAxis(cur.item.ext, cur.up) === 'z' ? -Math.PI / 2 : 0
  holder.updateMatrixWorld(true)
  const box = new THREE.Box3().setFromObject(holder)
  if (box.isEmpty()) {
    cur.box = new THREE.Box3(new THREE.Vector3(-0.5, 0, -0.5), new THREE.Vector3(0.5, 1, 0.5))
    cur.sphere = new THREE.Sphere(new THREE.Vector3(0, 0.5, 0), 1)
    return
  }
  const c = box.getCenter(new THREE.Vector3())
  holder.position.set(-c.x, -box.min.y, -c.z)
  holder.updateMatrixWorld(true)
  cur.box = new THREE.Box3().setFromObject(holder)
  cur.sphere = cur.box.getBoundingSphere(new THREE.Sphere())
}

function floor() {
  if (!cur || !scene || !THREE) return
  if (cur.grid) {
    scene.remove(cur.grid)
    cur.grid.geometry.dispose()
    cur.grid.material.dispose()
  }
  const size = cur.box.getSize(new THREE.Vector3())
  const g = gridFor(Math.max(size.x, size.z, size.y * 0.5))
  const line = themeColour('--border', '#444444')
  cur.grid = new THREE.GridHelper(g.side, g.cells, line, line)
  cur.grid.visible = prefs.value.grid
  scene.add(cur.grid)
}

function applyEdges() {
  if (!cur || cur.heavy || !THREE) return
  if (prefs.value.edges && !cur.edges) {
    cur.edges = []
    cur.model.traverse((o) => {
      if (!o.isMesh) return
      const lines = new THREE.LineSegments(new THREE.EdgesGeometry(o.geometry, EDGE_ANGLE), edgeLines)
      lines.userData.edges = true
      o.add(lines)
      cur.edges.push(lines)
    })
  }
  for (const l of cur.edges || []) l.visible = prefs.value.edges
  draw()
}

function clip() {
  const r = Number.isFinite(cur.sphere.radius) && cur.sphere.radius > 0 ? cur.sphere.radius : 1
  camera.near = r / 1000
  camera.far = r * 200
  controls.maxDistance = r * 50
  camera.updateProjectionMatrix()
}

function fit() {
  if (!cur || !camera || !controls) return
  const radius = Number.isFinite(cur.sphere.radius) && cur.sphere.radius > 0 ? cur.sphere.radius : 1
  const center = Number.isFinite(cur.sphere.center.x) ? cur.sphere.center : new THREE.Vector3()
  const half = (FOV * Math.PI) / 360
  const across = camera.aspect < 1 ? (2 * Math.atan(Math.tan(half) * camera.aspect) * 180) / Math.PI : FOV
  const d = fitDistance(radius, across) * 1.15
  camera.position.copy(center).add(new THREE.Vector3(...HOME).normalize().multiplyScalar(d))
  controls.target.copy(center)
  clip()
  controls.update()
  draw()
}

function keep() {
  if (!cur || !camera || !controls) return
  unsaved = { id: cur.item.id, value: { up: cur.up, camera: camera.position.toArray(), target: controls.target.toArray() } }
  clearTimeout(saveTimer)
  saveTimer = setTimeout(saveView, 800)
}

const callHere = callFor(S.startup.opened)
function saveView() {
  clearTimeout(saveTimer)
  const view = unsaved
  unsaved = null
  return view && callHere('model_state_set', view).catch(() => {})
}
const unflush = flushWith(saveView)

function resize() {
  if (!renderer || !camera || !stageEl.value) return
  const box = stageEl.value.getBoundingClientRect()
  if (!box.width || !box.height) return
  renderer.setSize(box.width, box.height, false)
  camera.aspect = box.width / box.height
  camera.updateProjectionMatrix()
  draw()
}

const fmtSize = (dims, unit) => `${dims.map(figure).join(' x ')}${unit ? ` ${unit}` : ''}`

function updateDetails() {
  if (!prefs.value.details || !cur || !THREE) {
    detailRows.value = []
    return
  }
  const { item, fields, triangles } = cur
  let meshes = 0
  const materials = new Set()
  const textures = new Set()
  cur.model.traverse((o) => {
    if (!o.isMesh && !o.isPoints) return
    if (o.userData.edges) return
    meshes++
    for (const m of ownMaterials(o)) {
      materials.add(m)
      for (const k of MAPS) if (m[k]) textures.add(m[k].source || m[k])
    }
  })
  const unit = fields.model_unit || 'mm'
  const toUnit = MM.mm / (MM[unit] || 1)
  let size = ''
  if (Number.isFinite(fields.model_width)) size = fmtSize([fields.model_width, fields.model_depth, fields.model_height].map((v) => v * toUnit), unit)
  else {
    const s = cur.box.getSize(new THREE.Vector3())
    size = fmtSize([s.x, s.z, s.y])
  }
  const solid = cur.solid
  const rows = [
    { label: t('models.details.triangles'), value: triangles.toLocaleString(), mono: true },
    { label: t('models.details.vertices'), value: solid?.points.toLocaleString(), mono: true },
    { label: t('models.details.size'), value: size, mono: true },
  ]
  if (solid === undefined && triangles <= MEASURED) {
    rows.push({ label: t('models.details.surfaceArea'), value: t('models.details.measuring'), mono: true })
    clearTimeout(measureTimer)
    measureTimer = setTimeout(() => measure(item.id), 30)
  } else if (solid) {
    const [aUnit, vUnit, a, v] = unit === 'mm' ? ['cm²', 'cm³', solid.area / 100, solid.volume / 1000] : [`${unit}²`, `${unit}³`, solid.area, solid.volume]
    if (solid.volume != null) rows.push({ label: t('models.details.volume'), value: `${figure(v)} ${vUnit}`, mono: true })
    rows.push({ label: t('models.details.surfaceArea'), value: `${figure(a)} ${aUnit}`, mono: true })
  }
  rows.push(
    { label: t('models.details.meshes'), value: meshes.toLocaleString(), mono: true },
    { label: t('models.details.materials'), value: materials.size ? materials.size.toLocaleString() : '', mono: true },
    { label: t('models.details.textures'), value: textures.size ? textures.size.toLocaleString() : '', mono: true },
  )
  if (cur.missing.length) rows.push({ label: t('models.details.missingTextures'), value: cur.missing.join(', ') })
  detailRows.value = rows.filter((r) => r.value)
}

function measure(id) {
  if (!cur || cur.item.id !== id || cur.solid !== undefined || !THREE) return
  let area = 0
  let volume = 0
  let points = 0
  let closed = true
  let hasMesh = false
  const p = new THREE.Vector3()
  cur.model.updateMatrixWorld(true)
  cur.model.traverse((o) => {
    if (!o.isMesh || o.userData.edges) return
    const pos = o.geometry.getAttribute('position')
    if (!pos || !pos.count) return
    hasMesh = true
    const world = new Float32Array(pos.count * 3)
    for (let i = 0; i < pos.count; i++) {
      p.fromBufferAttribute(pos, i).applyMatrix4(o.matrixWorld)
      world[i * 3] = p.x
      world[i * 3 + 1] = p.y
      world[i * 3 + 2] = p.z
    }
    const s = solidOf(world, o.geometry.index?.array || null)
    area += s.area
    points += s.points
    if (s.volume == null) closed = false
    else volume += s.volume
  })
  cur.solid = { area, volume: hasMesh && closed ? volume : null, points }
  updateDetails()
}

function hasPictures(root) {
  let any = false
  root.traverse((o) => {
    if ((o.isMesh || o.isPoints) && ownMaterials(o).some((m) => MAPS.some((k) => m[k]))) any = true
  })
  return any
}

function clearModel() {
  saveView()
  clearTimeout(measureTimer)
  if (!cur) return
  scene?.remove(cur.holder)
  if (cur.grid) {
    scene?.remove(cur.grid)
    cur.grid.geometry.dispose()
    cur.grid.material.dispose()
  }
  for (const l of cur.edges || []) l.geometry.dispose()
  cur.model.traverse((o) => {
    if (o.userData.bare) [o.userData.bare].flat().forEach((m) => m.dispose())
  })
  disposeModel(cur.holder, sharedMaterials)
  cur = null
  hasModel.value = false
  detailRows.value = []
}

async function show(item) {
  loadAbort?.abort()
  const ctrl = (loadAbort = new AbortController())
  const n = ++loading
  problemText.value = ''
  statusText.value = t('models.loading')
  try {
    await ensureScene()
    if (n !== loading || unmounted) return
    const [kept, detail] = await Promise.all([
      call('model_state_get', { id: item.id }).then((r) => (r && typeof r === 'object' ? r : {}), () => ({})),
      call('asset_detail', { id: item.id }).catch(() => null),
    ])
    if (n !== loading || unmounted) return
    const byId = new Map((S.sidebar.fields || []).map((f) => [f.id, f]))
    const fields = {}
    for (const v of detail?.values || []) {
      const f = byId.get(v.field_id)
      if (f) fields[f.key] = v.num ?? v.text
    }
    const up = ['y', 'z'].includes(kept.up) ? kept.up : 'auto'
    const loaded = await loadModel(modelFileUrl(item.id, item.thumb_ver || 0), item.ext, { limit: FILE_LIMIT, up, signal: ctrl.signal })
    if (n !== loading || unmounted) return void disposeModel(loaded.object, sharedMaterials)
    clearModel()
    const holder = loaded.object
    const heavy = loaded.triangles > HEAVY
    const textured = hasPictures(holder)
    cur = { item, holder, model: holder.children[0], up, fields, triangles: loaded.triangles, textured, heavy, missing: loaded.missing, solid: undefined }
    hasModel.value = true
    modelMeta.value = { heavy, textured, up }
    renderer.setPixelRatio(heavy ? 1 : Math.min(devicePixelRatio, 2))
    controls.enableDamping = !heavy
    scene.add(holder)
    seat()
    floor()
    applyLook()
    applyEdges()
    resize()
    if (Array.isArray(kept.camera) && Array.isArray(kept.target)) {
      camera.position.fromArray(kept.camera)
      controls.target.fromArray(kept.target)
      clip()
      controls.update()
    } else fit()
    // placing the camera isn't a view the user chose
    unsaved = null
    updateDetails()
    draw()
  } catch (e) {
    if (n !== loading || unmounted || e?.name === 'AbortError') return
    clearModel()
    draw()
    problemText.value = e instanceof TooLarge
      ? (e.unpacked ? t('models.tooLargeUnpacked', { size: e.message }) : t('models.tooLarge', { size: e.message }))
      : t('models.problem', { error: e?.message || String(e) })
  } finally {
    if (n === loading && !unmounted) statusText.value = ''
  }
}

function setUp(up) {
  if (!cur || !['auto', 'y', 'z'].includes(up)) return
  cur.up = up
  modelMeta.value = { ...modelMeta.value, up }
  seat()
  floor()
  fit()
  keep()
  saveView()
}

function togglePref(id) {
  const next = !prefs.value[id]
  setPref({ [id]: next })
  if (id === 'grid' && cur?.grid) cur.grid.visible = next
  if (id === 'edges') applyEdges()
  if (id === 'textures') applyLook()
  if (id === 'details') updateDetails()
  draw()
}

function setShading(value) {
  if (!SHADINGS.includes(value)) return
  setPref({ shading: value })
  applyLook()
}

function onTool(id) {
  if (!cur) return
  if (id === 'fit') {
    fit()
    keep()
  } else if (['grid', 'edges', 'textures', 'details'].includes(id)) {
    togglePref(id)
  } else if (id === 'shading') {
    setShading(SHADINGS[(SHADINGS.indexOf(prefs.value.shading) + 1) % SHADINGS.length])
  }
}

function onChange(id, value) {
  if (!cur) return
  if (id === 'shading') setShading(value)
  else if (id === 'light' && Number.isFinite(Number(value))) {
    setPref({ light: Math.min(2, Math.max(0.2, Number(value))) })
    lights()
  } else if (id === 'up') setUp(value)
}

const tools = computed(() => {
  void language()
  if (!hasModel.value) return null
  const p = prefs.value
  const m = modelMeta.value
  const buttons = [
    { id: 'grid', label: t('models.tools.grid'), icon: 'grid-4x4', on: p.grid, panel: null },
  ]
  if (!m.heavy) buttons.push({ id: 'edges', label: t('models.tools.edges'), icon: 'polygon', on: p.edges, panel: null })
  if (m.textured) buttons.push({ id: 'textures', label: t('models.tools.textures'), icon: 'texture', on: p.textures, panel: null })
  buttons.push(
    { id: 'details', label: t('models.tools.details'), icon: 'info-circle', on: p.details, panel: null },
    {
      id: 'look',
      label: t('models.tools.appearance'),
      icon: 'adjustments-horizontal',
      on: false,
      panel: [{
        label: '',
        icon: null,
        controls: [
          { type: 'choice', id: 'shading', label: t('models.tools.shading'), value: p.shading, options: SHADINGS.map((value) => ({ value, label: t(`models.shadings.${value}`) })) },
          { type: 'slider', id: 'light', label: t('models.tools.light'), min: 0.2, max: 2, step: 0.05, value: p.light },
          { type: 'choice', id: 'up', label: t('models.tools.up'), value: m.up, options: [{ value: 'auto', label: t('models.tools.upAuto') }, { value: 'y', label: 'Y' }, { value: 'z', label: 'Z' }] },
        ],
      }],
    },
  )
  const keys = KEYS.filter((k) => k === 'fit' || k === 'shading' || buttons.some((b) => b.id === k))
  return { frame: 'model', plugin: PLUGIN, labels: [], buttons, slider: null, keys, onTool, onChange, onKey: onTool }
})

watch(tools, (v) => (S.viewerTools = v), { immediate: true })
watch(
  hasModel,
  (ok) => {
    if (ok) setViewerZoom({ owner: 'model', fit: { label: () => t('models.tools.fit'), icon: () => 'focus-centered', shortcut: () => pluginKeys(PLUGIN).viewer?.fit || '', run: () => onTool('fit') } })
    else clearViewerZoom('model')
  },
  { immediate: true },
)
watch(() => `${props.item.id}:${props.item.mtime}:${props.item.size}:${props.item.thumb_ver}`, () => show(props.item))
watch(() => S.themeVer, () => requestAnimationFrame(colours))
watch(language, () => updateDetails())

onMounted(() => show(props.item))
onBeforeUnmount(() => {
  unflush()
  unmounted = true
  loading++
  clearViewerZoom('model')
  loadAbort?.abort()
  clearTimeout(measureTimer)
  if (frame) cancelAnimationFrame(frame)
  resizeObserver?.disconnect()
  clearModel()
  controls?.dispose()
  for (const m of sharedMaterials || []) m.dispose()
  renderer?.dispose()
  renderer?.forceContextLoss?.()
  renderer = null
  if (S.viewerTools?.frame === 'model') S.viewerTools = null
})
</script>

<template>
  <div class="model-view">
    <div ref="stageEl" class="stage"></div>
    <aside v-if="showDetails && detailRows.length" class="details">
      <div class="props">
        <div v-for="r in detailRows" :key="r.label" class="kv">
          <span class="k">{{ r.label }}</span>
          <span :class="{ mono: r.mono }" :title="r.value">{{ r.value }}</span>
        </div>
      </div>
    </aside>
    <div v-if="statusText" class="status">{{ statusText }}</div>
    <div v-if="problemText" class="problem">{{ problemText }}</div>
  </div>
</template>

<style scoped>
.model-view { position: absolute; inset: 0; background: var(--bg); color: var(--text); overflow: hidden; }
.stage { position: absolute; inset: 0; }
.stage :deep(canvas) { display: block; width: 100%; height: 100%; outline: none; }
.details { position: absolute; top: calc(0.84rem * var(--g)); right: calc(0.84rem * var(--g)); width: round(19.58rem, 1px); max-height: calc(100% - 1.68rem * var(--g)); overflow: auto; box-sizing: border-box; padding: calc(0.7rem * var(--g)) calc(0.84rem * var(--g)); background: color-mix(in srgb, var(--panel) 92%, transparent); border: 1px solid var(--border); border-radius: calc(8px * var(--r)); }
.props { display: flex; flex-direction: column; gap: calc(0.35rem * var(--g)); font-size: 0.92rem; }
.kv { display: flex; justify-content: space-between; align-items: baseline; gap: calc(0.84rem * var(--g)); }
.kv .k { color: var(--text-muted); flex: 0 0 auto; }
.kv span:last-child { text-align: right; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.mono { font-variant-numeric: tabular-nums; }
.status { position: absolute; left: calc(1.12rem * var(--g)); bottom: calc(0.98rem * var(--g)); color: var(--text-muted); font-size: 0.92rem; pointer-events: none; }
.problem { position: absolute; inset: 0; display: flex; align-items: center; justify-content: center; padding: calc(2.24rem * var(--g)); color: var(--text-muted); text-align: center; }
</style>
