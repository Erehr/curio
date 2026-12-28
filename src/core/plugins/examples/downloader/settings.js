const curio = Curio.connect()
const el = document.getElementById('height')
// the body starts hidden and shows once filled in
curio.plugin.settings.get().then((s) => { el.value = String(s?.maxHeight || '') }).catch(() => {}).finally(() => { document.body.hidden = false })
el.addEventListener('change', () => {
  curio.plugin.settings.set({ values: { maxHeight: el.value ? Number(el.value) : null } }).catch(() => {})
})
