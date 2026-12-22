// Hidden downloader page: hears `plugin.download`, runs a declared tool with `process.run`, and reports progress and files back to Curio's queue.
const curio = Curio.connect()
const active = new Map()
const waiters = new Map()

curio.on('job.output', ({ data }) => {
  waiters.get(data?.job)?.onOutput?.(data)
})

curio.on('job.finished', ({ data }) => {
  waiters.get(data?.id)?.onFinished?.(data)
})

curio.on('plugin.downloadCancel', ({ data }) => {
  const job = active.get(data?.id)
  if (job) curio.job.cancel({ job }).catch(() => {})
})

async function waitForJob(job, onLine) {
  return new Promise((resolve) => {
    let settled = false
    const done = (info) => {
      if (settled) return
      settled = true
      waiters.delete(job)
      resolve(info)
    }
    waiters.set(job, {
      onOutput: (out) => {
        for (const line of out.lines || []) onLine(out.pipe, line)
      },
      onFinished: done,
    })
    curio.job.get({ job }).then((info) => {
      if (info && info.state !== 'running') done(info)
    }).catch(() => {})
  })
}

curio.on('plugin.download', async ({ data }) => {
  const { id, url } = data || {}
  if (!id || !url) return
  try {
    const settings = (await curio.plugin.settings.get()) || {}
    await curio.download.progress({ id, text: 'Starting download' })
    const args = ['--no-playlist', '--print', 'after_move:filepath']
    if (settings.maxHeight) args.push('-f', `bestvideo[height<=${settings.maxHeight}]+bestaudio/best`)
    // what follows is an address, whatever it begins with
    args.push('--', url)
    const run = await curio.process.run({ tool: 'yt-dlp', args, wait: false, title: url })
    active.set(id, run.job)
    await curio.download.progress({ id, job: run.job, text: 'Downloading' })
    const files = new Set()
    const collect = (line) => {
      const trimmed = line.trim()
      if (trimmed && !trimmed.startsWith('[')) files.add(trimmed)
    }
    const finished = await waitForJob(run.job, (pipe, line) => {
      if (pipe === 'stdout') collect(line)
    })
    active.delete(id)
    if (finished.state === 'cancelled') return
    if (finished.state !== 'done') {
      return void (await curio.download.finish({ id, error: finished.error || 'Download failed', log: finished.result?.stderr || '' }))
    }
    for (const line of String(finished.result?.stdout || '').split(/\r?\n/)) collect(line)
    for (const path of files) await curio.download.file({ id, path })
    await curio.download.finish({ id })
  } catch (e) {
    active.delete(id)
    await curio.download.finish({ id, error: e?.message || String(e) }).catch(() => {})
  }
})
