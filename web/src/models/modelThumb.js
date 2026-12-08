// Renders a 3D model's thumbnail directly in the window on a transparent square, releasing its WebGL context after idling.
import { modelFileUrl } from '../platform/fileUrls.js'
import { MB, disposeModel, loadModel, paintPlain } from './modelLoader.js'
import { HOME, fitDistance, squareAround } from './modelMath.js'

const FILE_LIMIT = 256 * MB
const HEAVY = 5_000_000
const TOO_HEAVY = 20_000_000
const FOV = 45
const MARGIN = 0.06
// a grey that reads on light and dark cards alike
const PLAIN = '#a5a8ae'
const IDLE_RELEASE_MS = 30000

let renderer = null
let releaseTimer = 0
let queue = Promise.resolve()

function setup(THREE, px) {
  clearTimeout(releaseTimer)
  if (!renderer) {
    renderer = new THREE.WebGLRenderer({ antialias: false, alpha: true, preserveDrawingBuffer: true })
    renderer.setPixelRatio(1)
    renderer.setClearColor(0x000000, 0)
  }
  renderer.setSize(px, px, false)
  return renderer
}

function scheduleRelease() {
  clearTimeout(releaseTimer)
  releaseTimer = setTimeout(() => {
    if (!renderer) return
    renderer.dispose()
    renderer.forceContextLoss?.()
    renderer = null
  }, IDLE_RELEASE_MS)
}

async function renderOne(id, ext, size, ver) {
  const { THREE, object, triangles } = await loadModel(modelFileUrl(id, ver), ext, { limit: FILE_LIMIT })
  try {
    if (triangles > TOO_HEAVY) return null
    paintPlain(THREE, object, PLAIN)
    const sphere = new THREE.Box3().setFromObject(object).getBoundingSphere(new THREE.Sphere())
    if (!(sphere.radius > 0) || !Number.isFinite(sphere.radius)) return null
    const px = Math.min(2048, triangles > HEAVY ? size : size * 2)
    const r = setup(THREE, px)
    const camera = new THREE.PerspectiveCamera(FOV, 1, 1, 2)
    const d = fitDistance(sphere.radius, FOV)
    camera.position.copy(sphere.center).add(new THREE.Vector3(...HOME).normalize().multiplyScalar(d))
    camera.near = Math.max(d - sphere.radius * 1.5, d / 1000)
    camera.far = d + sphere.radius * 1.5
    camera.lookAt(sphere.center)
    camera.updateProjectionMatrix()
    camera.add(new THREE.DirectionalLight(0xffffff, 1.9))
    const scene = new THREE.Scene()
    scene.add(new THREE.AmbientLight(0xffffff, 1.6), object, camera)
    r.render(scene, camera)
    scene.remove(object)
    const read = document.createElement('canvas')
    read.width = read.height = px
    const rc = read.getContext('2d', { willReadFrequently: true })
    rc.drawImage(r.domElement, 0, 0)
    const rgba = rc.getImageData(0, 0, px, px).data
    const alpha = new Uint8Array(px * px)
    for (let i = 0; i < alpha.length; i++) alpha[i] = rgba[i * 4 + 3]
    const box = squareAround(alpha, px, MARGIN)
    if (!box) return null
    const out = document.createElement('canvas')
    out.width = out.height = size
    const oc = out.getContext('2d')
    oc.imageSmoothingQuality = 'high'
    oc.drawImage(read, box.x, box.y, box.side, box.side, 0, 0, size, size)
    return out.toDataURL('image/png')
  } finally {
    disposeModel(object)
    scheduleRelease()
  }
}

/** Renders model `id` into a PNG data URL (`size` px square), serialised on one shared WebGL context. */
export function drawModelThumb(id, ext, size, ver = 0) {
  const run = queue.then(() => renderOne(id, ext, size, ver))
  queue = run.catch(() => {})
  return run
}
