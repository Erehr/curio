// Lazy-loads vendored three.js and its loaders from /vendor/three/ and parses 3D models into a scene object.
import { besideModelUrl } from '../platform/fileUrls.js'
import { upAxis, unzippedSize } from './modelMath.js'

export const MB = 1 << 20
// a 3MF is a zip: what it unpacks to is read whole, so a small file could otherwise fill the memory
const UNZIPPED_LIMIT = 1024 * MB
const TEXTURE_WAIT_MS = 20000

const VENDOR = '/vendor/three/'
let corePromise = null
const loaderCache = new Map()

const importVendor = (rel) => import(/* @vite-ignore */ new URL(VENDOR + rel, window.location.href).href)

/** Loads three.js core and OrbitControls on demand so libraries without 3D models pay zero startup cost. */
export function loadThree() {
  return (corePromise ??= Promise.all([
    importVendor('three.module.min.js'),
    importVendor('addons/controls/OrbitControls.js'),
  ]).then(([THREE, { OrbitControls }]) => ({ THREE, OrbitControls })))
}

function loadAddon(rel) {
  let p = loaderCache.get(rel)
  if (!p) {
    p = importVendor(rel)
    loaderCache.set(rel, p)
  }
  return p
}

/** A file over the viewer's limit: its size, or the limit its unpacked contents passed (`unpacked`). */
export class TooLarge extends Error {
  constructor(size, unpacked = false) {
    super(size)
    this.unpacked = unpacked
  }
}

/** The file's bytes, refused without reading them when it is larger than `limit`. */
async function bytesOf(url, limit, signal) {
  const r = await fetch(url, signal ? { signal } : undefined)
  if (!r.ok) throw new Error(`HTTP ${r.status}`)
  const size = Number(r.headers.get('content-length') || 0)
  if (limit && size > limit) {
    r.body?.cancel().catch(() => {})
    throw new TooLarge(`${Math.round(size / MB)} MB`)
  }
  return r.arrayBuffer()
}

/** The folder of the file's address, which the files it refers to are relative to. */
const folderOf = (url) => url.slice(0, url.lastIndexOf('/') + 1)

/** Resolves relative texture/material/buffer paths beside the model, keeping paths inside the model's folder. */
function besideModel(THREE, base) {
  const manager = new THREE.LoadingManager()
  manager.setURLModifier((url) => {
    if (/^(data|blob):/.test(url)) return url
    const plain = url.replace(/\\/g, '/')
    const rel = (plain.startsWith(base) ? plain.slice(base.length) : plain).replace(/^\.\//, '')
    const inside = /^(?:[a-z][a-z0-9+.-]*:|\/)/i.test(rel) || rel.split('/').includes('..') ? rel.split('/').pop() : rel
    return besideModelUrl(base + inside)
  })
  return manager
}

/** Follows the pictures the loaders start; `settled(ms)` waits until they are in, or `ms` at most, and says whether they are. */
function track(manager) {
  let loading = false
  let waiters = []
  manager.onStart = () => (loading = true)
  manager.onLoad = () => {
    loading = false
    waiters.forEach((w) => w(true))
    waiters = []
  }
  return (ms) => new Promise((resolve) => {
    if (!loading) return resolve(true)
    waiters.push(resolve)
    setTimeout(resolve, ms, false)
  })
}

const plainMaterial = (THREE, vertexColors = false) => new THREE.MeshStandardMaterial({ color: 0xffffff, roughness: 0.75, metalness: 0, vertexColors, side: THREE.DoubleSide })

function meshOf(THREE, geometry, { normals = false } = {}) {
  if (normals || !geometry.getAttribute('normal')) geometry.computeVertexNormals()
  const colours = !!geometry.getAttribute('color')
  const mesh = new THREE.Mesh(geometry, plainMaterial(THREE, colours))
  mesh.userData.plain = !colours
  return mesh
}

function pointsOf(THREE, geometry) {
  const colours = !!geometry.getAttribute('color')
  const points = new THREE.Points(geometry, new THREE.PointsMaterial({ size: 2, sizeAttenuation: false, vertexColors: colours }))
  points.userData.plain = !colours
  return points
}

async function readObj(buffer, base, manager, signal) {
  const [{ OBJLoader }, { MTLLoader }] = await Promise.all([
    loadAddon('addons/loaders/OBJLoader.js'),
    loadAddon('addons/loaders/MTLLoader.js'),
  ])
  const text = new TextDecoder().decode(buffer)
  const obj = new OBJLoader(manager)
  const names = [...text.matchAll(/^\s*mtllib\s+(.+?)\s*$/gm)].map((m) => m[1])
  for (const name of names) {
    if (signal?.aborted) throw new DOMException('Aborted', 'AbortError')
    try {
      const mtl = new MTLLoader(manager)
      mtl.setResourcePath(base)
      const mtlText = await fetch(manager.resolveURL(base + name), signal ? { signal } : undefined).then((r) => (r.ok ? r.text() : Promise.reject(new Error(String(r.status)))))
      const materials = mtl.parse(mtlText, base)
      materials.preload()
      obj.setMaterials(materials)
      break
    } catch (e) {
      if (signal?.aborted || e?.name === 'AbortError') throw e
      /* a missing .mtl leaves the model in its plain colour */
    }
  }
  return obj.parse(text)
}

async function readGltf(THREE, buffer, base, manager) {
  const [{ GLTFLoader }, { DRACOLoader }, { MeshoptDecoder }] = await Promise.all([
    loadAddon('addons/loaders/GLTFLoader.js'),
    loadAddon('addons/loaders/DRACOLoader.js'),
    loadAddon('addons/libs/meshopt_decoder.module.js'),
  ])
  const loader = new GLTFLoader(manager)
  // the decoder is Curio's own, not a file beside the model
  const draco = new DRACOLoader()
  draco.setDecoderPath(new URL(VENDOR + 'addons/libs/draco/', window.location.href).href)
  draco.setDecoderConfig({ type: 'wasm' })
  loader.setDRACOLoader(draco)
  loader.setMeshoptDecoder(MeshoptDecoder)
  try {
    const gltf = await loader.parseAsync(buffer, base)
    return gltf.scene || gltf.scenes?.[0] || new THREE.Group()
  } finally {
    draco.dispose()
  }
}

/** An FBX or Collada scene without its lights and cameras, and the axis the file says it stands on. */
function sceneOf(object, own) {
  const extra = []
  object.traverse((o) => (o.isLight || o.isCamera) && extra.push(o))
  for (const o of extra) o.removeFromParent()
  return { object, own }
}

async function readFbx(buffer, base, manager) {
  const { FBXLoader } = await loadAddon('addons/loaders/FBXLoader.js')
  const object = new FBXLoader(manager).parse(buffer, base)
  return sceneOf(object, object.userData.upAxis === 2 ? 'z' : 'y')
}

async function readCollada(buffer, base, manager) {
  const { ColladaLoader } = await loadAddon('addons/loaders/ColladaLoader.js')
  const scene = new ColladaLoader(manager).parse(new TextDecoder().decode(buffer), base)?.scene
  if (!scene) throw new Error('COLLADA')
  // the loader stands a Z-up scene upright itself
  const own = scene.rotation.x ? 'z' : 'y'
  scene.rotation.set(0, 0, 0)
  return sceneOf(scene, own)
}

async function read3ds(buffer, base, manager) {
  const { TDSLoader } = await loadAddon('addons/loaders/TDSLoader.js')
  return new TDSLoader(manager).parse(buffer, base)
}

/** Lets a loader use TGA pictures, which browsers don't know. */
async function withTga(manager) {
  const { TGALoader } = await loadAddon('addons/loaders/TGALoader.js')
  manager.addHandler(/\.tga$/i, new TGALoader(manager))
}

/** Takes out the textures whose picture didn't load: a material would draw them black. */
function dropEmptyTextures(root) {
  root.traverse((o) => {
    if (!o.isMesh) return
    for (const m of materialsOf(o)) {
      for (const [k, v] of Object.entries(m)) {
        if (!v?.isTexture || v.image) continue
        v.dispose()
        m[k] = null
        m.needsUpdate = true
      }
    }
  })
}

/** Loads the model at `url` as a three.js object standing with Y up, returning `{ THREE, object, own, triangles, textured }`; `own` is the axis the file says it stands on. */
export async function loadModel(url, ext, { limit = 0, up = 'auto', wait = true, signal = null } = {}) {
  ext = String(ext || '').toLowerCase()
  const [{ THREE }, buffer] = await Promise.all([loadThree(), bytesOf(url, limit, signal)])
  if (signal?.aborted) throw new DOMException('Aborted', 'AbortError')
  const base = folderOf(url)
  const manager = besideModel(THREE, base)
  const missing = new Set()
  manager.onError = (u) => {
    const raw = u.slice(u.lastIndexOf('/') + 1)
    try {
      missing.add(decodeURIComponent(raw))
    } catch {
      missing.add(raw)
    }
  }
  const settled = track(manager)
  let object
  let own = null
  if (['obj', 'fbx', '3ds', 'dae'].includes(ext)) await withTga(manager)
  if (ext === 'stl') {
    const { STLLoader } = await loadAddon('addons/loaders/STLLoader.js')
    // many programs write an STL's normals as zeros
    object = meshOf(THREE, new STLLoader().parse(buffer), { normals: true })
  } else if (ext === 'ply') {
    const { PLYLoader } = await loadAddon('addons/loaders/PLYLoader.js')
    const geometry = new PLYLoader().parse(buffer)
    object = geometry.index ? meshOf(THREE, geometry) : pointsOf(THREE, geometry)
  } else if (ext === '3mf') {
    if (unzippedSize(new Uint8Array(buffer)) > UNZIPPED_LIMIT) throw new TooLarge('1 GB', true)
    const { ThreeMFLoader } = await loadAddon('addons/loaders/3MFLoader.js')
    object = new ThreeMFLoader(manager).parse(buffer)
  } else if (ext === 'obj') {
    object = await readObj(buffer, base, manager, signal)
  } else if (ext === 'glb' || ext === 'gltf') {
    object = await readGltf(THREE, buffer, base, manager)
  } else if (ext === 'fbx') {
    ;({ object, own } = await readFbx(buffer, base, manager))
  } else if (ext === 'dae') {
    ;({ object, own } = await readCollada(buffer, base, manager))
  } else if (ext === '3ds') {
    object = await read3ds(buffer, base, manager)
  } else {
    throw new Error(`.${ext}`)
  }
  if (signal?.aborted) {
    disposeModel(object)
    throw new DOMException('Aborted', 'AbortError')
  }
  if (wait && (await settled(TEXTURE_WAIT_MS)) && missing.size) dropEmptyTextures(object)
  if (signal?.aborted) {
    disposeModel(object)
    throw new DOMException('Aborted', 'AbortError')
  }
  const holder = new THREE.Group()
  holder.add(object)
  if (upAxis(ext, up, own) === 'z') object.rotation.x = -Math.PI / 2
  holder.updateMatrixWorld(true)
  return { THREE, object: holder, own, ...facts(holder) }
}

/** A material that only fills in for one the file doesn't have: drawn in the page's own colour. */
function isPlain(THREE, mesh, m) {
  if (mesh.userData.plain) return true
  if (!m || m.map || m.vertexColors) return false
  return m.name === THREE.Loader.DEFAULT_MATERIAL_NAME || (m.color?.getHex() === 0xffffff && !m.emissiveMap)
}

export const materialsOf = (mesh) => (Array.isArray(mesh.material) ? mesh.material : [mesh.material]).filter(Boolean)

/** The materials the file gave a mesh, whatever it is drawn with now. */
export const ownMaterials = (o) => (o.userData.own === undefined ? materialsOf(o) : [o.userData.own].flat().filter(Boolean))

/** Whether the file gives a mesh or points no colours of their own. */
export const plainMesh = (THREE, o) => (o.isPoints ? !!o.userData.plain : ownMaterials(o).every((m) => isPlain(THREE, o, m)))

function facts(root) {
  let triangles = 0
  let textured = false
  root.traverse((o) => {
    if (!o.isMesh) return
    const g = o.geometry
    triangles += (g.index ? g.index.count : g.getAttribute('position')?.count || 0) / 3
    if (materialsOf(o).some((m) => m.map)) textured = true
  })
  return { triangles: Math.round(triangles), textured }
}

/** Gives the meshes without a material of the file's own `colour`, lit on both sides. */
export function paintPlain(THREE, root, colour, { textures = true } = {}) {
  const shared = plainMaterial(THREE)
  shared.color.set(colour)
  const points = new THREE.PointsMaterial({ size: 2, sizeAttenuation: false, color: shared.color })
  root.traverse((o) => {
    if (!o.isMesh && !o.isPoints) return
    if (o.userData.own === undefined) o.userData.own = o.material
    const own = o.userData.own
    if (plainMesh(THREE, o) || !textures) o.material = o.isPoints ? points : shared
    else o.material = own
    for (const m of materialsOf(o)) if (m !== shared && m !== points) m.side = THREE.DoubleSide
  })
  return (c) => shared.color.set(c)
}

/** Frees what the model holds on the graphics card, leaving any shared materials in `skip` untouched. */
export function disposeModel(root, skip = null) {
  const seen = new Set(skip || undefined)
  root.traverse((o) => {
    o.geometry?.dispose()
    for (const m of [...materialsOf(o), ...(o.userData.own ? [o.userData.own].flat() : [])]) {
      if (seen.has(m)) continue
      seen.add(m)
      for (const v of Object.values(m)) if (v?.isTexture) v.dispose()
      m.dispose()
    }
  })
}
