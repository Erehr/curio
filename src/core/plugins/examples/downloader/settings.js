const curio = Curio.connect()
const el = document.getElementById('height')
curio.plugin.settings.get().then((s) => { el.value = String(s?.maxHeight || '') }).catch(() => {})
el.addEventListener('change', () => {
  curio.plugin.settings.set({ values: { maxHeight: el.value ? Number(el.value) : null } }).catch(() => {})
})
