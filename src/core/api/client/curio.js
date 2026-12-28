// curio.js: Curio's web API for scripts, userscripts, browser extensions, Node and plugin pages. See docs/api/connect/client.md.
// Served by the running app at http://127.0.0.1:41733/api/v1/curio.js and, for plugin pages, at /curio/ui/curio.js; its types are in curio.d.ts beside it.
//   const curio = Curio.connect({ token: 'curio_…' })   // in a plugin page, or a plugin's program in Node: Curio.connect()
//   const { items } = await curio.item.query({ query: 'tag = sky', limit: 10 })
//   curio.on('items.added', (e) => console.log(e.library, e.data.ids))
// Every operation in docs/api/operations/ is a method: item.add.fromUrls is curio.item.add.fromUrls(params).
var Curio = (function () {
  'use strict'

  var RETRY_MS = 3000

  class CurioError extends Error {
    constructor(code, message, status) {
      super(message)
      this.name = 'CurioError'
      this.code = code
      this.status = status || 0
    }
  }

  // a userscript's GM_xmlhttpRequest reaches 127.0.0.1 from any page, past the page's CSP and CORS
  function gmRequest() {
    if (typeof GM_xmlhttpRequest === 'function') return GM_xmlhttpRequest
    if (typeof GM === 'object' && GM && typeof GM.xmlHttpRequest === 'function') return GM.xmlHttpRequest
    return null
  }

  // Violentmonkey and others hand a response over only once it ends, so events go through fetch there
  function gmStreams() {
    return typeof GM_info === 'object' && !!GM_info && GM_info.scriptHandler === 'Tampermonkey'
  }

  function unreachable(base, why) {
    return new CurioError('network', 'Curio can\'t be reached at ' + base + (why ? ': ' + why : '') + '. Is it running, with the API on in Settings › API?')
  }

  function refusal(status, type, text) {
    if (type.indexOf('application/json') >= 0) {
      try {
        var e = JSON.parse(text).error
        if (e) return new CurioError(e.code, e.message, status)
      } catch (_) {}
    }
    return new CurioError(status === 503 ? 'busy' : 'failed', text || 'HTTP ' + status, status)
  }

  function headerOf(raw, name) {
    var m = new RegExp('^' + name + ':\\s*(.*)$', 'im').exec(raw || '')
    return m ? m[1].trim() : ''
  }

  // one call: JSON comes back parsed, a file as a Blob
  function viaFetch(base, url, headers, body) {
    return fetch(url, { method: 'POST', headers: headers, body: body }).then(
      function (r) {
        var type = r.headers.get('content-type') || ''
        if (!r.ok) return r.text().then(function (t) { throw refusal(r.status, type, t) })
        return type.indexOf('application/json') >= 0 ? r.json() : r.blob()
      },
      function (e) { throw unreachable(base, e && e.message) },
    )
  }

  function viaGm(xhr, base, url, headers, body) {
    return new Promise(function (resolve, reject) {
      xhr({
        method: 'POST', url: url, headers: headers, data: body, responseType: 'arraybuffer',
        onload: function (r) {
          var type = headerOf(r.responseHeaders, 'content-type')
          var bytes = r.response || new ArrayBuffer(0)
          var text = function () { return new TextDecoder().decode(bytes) }
          if (r.status < 200 || r.status >= 300) return reject(r.status ? refusal(r.status, type, text()) : unreachable(base, r.statusText))
          if (type.indexOf('application/json') >= 0) {
            try { resolve(JSON.parse(text())) } catch (e) { reject(new CurioError('failed', 'The answer isn\'t JSON: ' + e.message, r.status)) }
          } else resolve(new Blob([bytes], { type: type }))
        },
        onerror: function (r) { reject(unreachable(base, r && (r.error || r.statusText))) },
        ontimeout: function () { reject(unreachable(base, 'timed out')) },
      })
    })
  }

  // server-sent events: each `data:` line is one event's JSON
  function lineReader(onEvent) {
    var rest = ''
    return function (chunk) {
      var lines = (rest + chunk).split(/\r?\n/)
      rest = lines.pop()
      for (var i = 0; i < lines.length; i++) {
        if (lines[i].lastIndexOf('data: ', 0) === 0) onEvent(JSON.parse(lines[i].slice(6)))
      }
    }
  }

  // resolves when the stream ends; `stop` set by the caller ends it early
  function streamFetch(base, url, headers, body, take, ctl) {
    var abort = new AbortController()
    ctl.stop = function () { abort.abort() }
    return fetch(url, { method: 'POST', headers: headers, body: body, signal: abort.signal }).then(
      function (r) {
        if (!r.ok) return r.text().then(function (t) { throw refusal(r.status, r.headers.get('content-type') || '', t) })
        ctl.opened()
        var reader = r.body.getReader()
        var dec = new TextDecoder()
        var pump = function () {
          return reader.read().then(function (x) {
            if (x.done) return
            take(dec.decode(x.value, { stream: true }))
            return pump()
          })
        }
        return pump()
      },
      function (e) { if (!abort.signal.aborted) throw unreachable(base, e && e.message) },
    ).catch(function (e) { if (!abort.signal.aborted) throw e })
  }

  function streamGm(xhr, base, url, headers, body, take, ctl) {
    return new Promise(function (resolve, reject) {
      var seen = 0
      var streaming = false
      var req = xhr({
        method: 'POST', url: url, headers: headers, data: body,
        responseType: 'stream',
        onloadstart: function (r) {
          if (r.response && typeof r.response.getReader === 'function') {
            streaming = true
            ctl.opened()
            var reader = r.response.getReader()
            var dec = new TextDecoder()
            var pump = function () {
              reader.read().then(function (x) {
                if (x.done) return resolve()
                take(typeof x.value === 'string' ? x.value : dec.decode(x.value, { stream: true }))
                pump()
              }).catch(resolve)
            }
            pump()
          }
        },
        onprogress: function (r) {
          if (streaming || typeof r.responseText !== 'string') return
          if (r.status >= 400) return
          if (!seen) ctl.opened()
          take(r.responseText.slice(seen))
          seen = r.responseText.length
        },
        onload: function (r) {
          if (r.status >= 400) return reject(refusal(r.status, headerOf(r.responseHeaders, 'content-type'), typeof r.responseText === 'string' ? r.responseText : ''))
          if (!streaming && typeof r.responseText === 'string') take(r.responseText.slice(seen))
          if (!streaming) resolve()
        },
        onerror: function (r) { reject(unreachable(base, r && (r.error || r.statusText))) },
        onabort: function () { resolve() },
      })
      ctl.stop = function () { if (req && req.abort) req.abort() }
    })
  }

  // A plugin page runs in a sandboxed frame inside a Curio window; that window passes its calls on, as this plugin's. On another device it comes from the computer's own address, under /curio/page/.
  function inPluginPage() {
    return typeof window === 'object' && window.parent && window.parent !== window && typeof location === 'object' && /^(http:\/\/plugin\.[a-z0-9-]+\.localhost\/|plugin:\/\/|https?:\/\/[^/]+\/curio\/page\/)/.test(location.href)
  }

  // the theme's tokens become the page's CSS variables, as in the app itself; root font scaling, .curio-kit, overlay scrollbars and tooltips apply only when the page opts into curio.css
  var overlayLoading = null
  var OVERLAY_SCROLL = '/curio/ui/overlay-scroll.js'
  var tooltipsLoading = null
  var TOOLTIPS = '/curio/ui/tooltips.js'
  function hasCurioStyle() {
    return !!document.querySelector('link[href$="/curio/ui/curio.css"], link[href$="curio/ui/curio.css"]')
  }
  function applyTheme(m) {
    var root = document.documentElement
    var t = m.theme.tokens || {}
    var styled = hasCurioStyle()
    for (var k in t) root.style.setProperty('--' + k, t[k])
    root.style.fontSize = styled ? (t['font-size'] || '') : ''
    root.style.colorScheme = m.theme.dark ? 'dark' : 'light'
    root.classList.toggle('curio-kit', styled)
    if (m.role) root.classList.add('curio-role-' + m.role)
    if (m.role === 'widget' || m.role === 'popover' || m.role === 'settings') reportHeight()
    root.classList.toggle('app-dark', !!m.theme.dark)
    root.classList.toggle('fx-see-through', !!m.seeThrough)
    root.classList.toggle('fx-inactive', !!m.inactive)
    root.classList.toggle('overlay-scroll', styled && !!m.overlayScroll)
    if (styled) sideButton(m.optionsLabel)
    // what the wheel does over a picture in Curio's viewer (navigate, zoom or scroll), for a viewer page to do the same
    if (m.wheel) root.dataset.curioWheel = m.wheel
    // whether Curio's viewer keeps the zoom when it steps to another picture, for a viewer page to do the same
    if ('rememberZoom' in m) root.toggleAttribute('data-curio-remember-zoom', !!m.rememberZoom)
    // Curio's own scrollbars, which take no room and show while scrolling
    if (styled && m.overlayScroll && !overlayLoading) overlayLoading = import(/* @vite-ignore */ OVERLAY_SCROLL).then(function (o) { o.installOverlayScroll() }).catch(function () {})
    // what `title` says is shown as Curio's own tooltips are
    if (styled && !tooltipsLoading) tooltipsLoading = import(/* @vite-ignore */ TOOLTIPS).then(function (o) { o.installTooltips() }).catch(function () {})
    if (typeof CustomEvent === 'function') window.dispatchEvent(new CustomEvent('curio-theme', { detail: m.theme }))
    // the language the window shows, which a page can read from document.documentElement.lang or follow with curio-language
    if (m.lang && m.lang !== root.lang) {
      root.lang = m.lang
      if (typeof CustomEvent === 'function') window.dispatchEvent(new CustomEvent('curio-language', { detail: { language: m.lang } }))
    }
  }

  // on a narrow screen the side column of a tool's page (.tool-page of curio.css) comes over its body: from a button at the start of the footer, and away with a press beside it or on one of its main buttons
  function sideButton(label) {
    var page = document.querySelector('.tool-page')
    var side = page && page.querySelector('.tool-page-main > .tool-page-side')
    if (!side) return
    var button = page.querySelector('.tool-page-options')
    if (!button) {
      var foot = page.querySelector('.tool-page-foot')
      if (!foot) {
        foot = page.appendChild(document.createElement('footer'))
        foot.className = 'tool-page-foot made'
      }
      button = document.createElement('button')
      button.type = 'button'
      button.className = 'icon-btn tool-page-options'
      button.innerHTML = '<svg width="1.4em" height="1.4em" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 6a2 2 0 1 0 4 0a2 2 0 1 0 -4 0M4 6h8M16 6h4M6 12a2 2 0 1 0 4 0a2 2 0 1 0 -4 0M4 12h2M10 12h10M15 18a2 2 0 1 0 4 0a2 2 0 1 0 -4 0M4 18h11M19 18h1"/></svg>'
      foot.prepend(button)
      var back = document.createElement('div')
      back.className = 'tool-page-back'
      side.after(back)
      var show = function (on) { page.classList.toggle('side-open', on) }
      button.addEventListener('click', function () { show(!page.classList.contains('side-open')) })
      back.addEventListener('click', function () { show(false) })
      side.addEventListener('click', function (e) { if (e.target.closest('.btn.primary')) show(false) })
      var told = function () { button.setAttribute('aria-expanded', page.classList.contains('side-open')); button.classList.toggle('on', page.classList.contains('side-open')) }
      new MutationObserver(told).observe(page, { attributes: true, attributeFilter: ['class'] })
      told()
    }
    button.setAttribute('aria-label', label || 'Options')
  }

  // the web view's own menu (Back, Refresh, Print) would reload or leave the page; text fields and selected text keep it for copy and paste
  if (typeof window !== 'undefined' && window.parent !== window) {
    window.addEventListener('contextmenu', function (e) {
      var text = (e.target.closest && e.target.closest('input, textarea, [contenteditable]')) || String(window.getSelection ? window.getSelection() : '').trim()
      if (!e.defaultPrevented && !text) e.preventDefault()
    })
  }

  // a widget, popover or settings page is as tall as what it shows, as Curio's own are, unless a widget is given a height
  var heightObserved = false
  function reportHeight() {
    if (heightObserved || typeof ResizeObserver !== 'function' || !document.body) return
    heightObserved = true
    // a page that starts with nothing to show reports its 0 too, so the widget hides
    var last = -1
    var lastTitle = ''
    var measure = function () {
      var h = Math.ceil(document.body.getBoundingClientRect().height)
      if (h !== last) window.parent.postMessage({ curio: 1, height: (last = h) }, '*')
      var title = document.title || ''
      if (title !== lastTitle) window.parent.postMessage({ curio: 1, title: (lastTitle = title) }, '*')
    }
    new ResizeObserver(measure).observe(document.body)
    // a widget folded away for having nothing to show is a frame with no room, which the web view stops drawing, so the size observer stays quiet; what the page changes in itself is measured as it changes
    var pending = false
    new MutationObserver(function () {
      if (pending) return
      pending = true
      Promise.resolve().then(function () { pending = false; measure() })
    }).observe(document.documentElement, { childList: true, subtree: true, attributes: true, characterData: true })
  }

  var bridgeOne = null
  function bridge() {
    if (bridgeOne) return bridgeOne
    var seq = 0
    var waiting = {}
    var subs = {}
    var exits = Object.create(null)
    var exitSeq = 0
    var exited = false
    // fired synchronously on this frame's own pagehide so unmounted views, viewers and widgets receive `plugin.beforeExit` before teardown drops queued postMessages
    function fireExit() {
      if (exited) return
      exited = true
      var ev = { id: null, name: 'plugin.beforeExit', library: null, at: Date.now(), data: {} }
      for (var k in exits) {
        try { exits[k](ev) } catch (_) {}
      }
    }
    window.addEventListener('pagehide', fireExit)
    window.addEventListener('pageshow', function () { exited = false })
    // menus and pickers open where the pointer was in the page, which only the page knows
    var pointer = null
    var track = function (e) { pointer = { x: e.clientX, y: e.clientY } }
    window.addEventListener('pointermove', track, { capture: true, passive: true })
    window.addEventListener('pointerdown', function (e) {
      track(e)
      window.parent.postMessage({ curio: 1, down: true }, '*')
    }, { capture: true, passive: true })
    // keys the page doesn't use (no preventDefault, not typed into a field) reach Curio, so the viewer's and Curio's shortcuts still work
    window.addEventListener('keydown', function (e) {
      if (e.defaultPrevented || e.isComposing) return
      var t = e.target
      if (t && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName || ''))) return
      window.parent.postMessage({ curio: 1, key: { key: e.key, code: e.code, ctrl: e.ctrlKey, shift: e.shiftKey, alt: e.altKey, meta: e.metaKey, repeat: e.repeat } }, '*')
    })
    window.addEventListener('message', function (e) {
      if (e.source !== window.parent) return
      var m = e.data
      if (!m || m.curio !== 1) return
      if (m.theme) return applyTheme(m)
      if (m.sub != null) {
        if (m.event && m.event.name === 'plugin.beforeExit') return fireExit()
        if (subs[m.sub]) subs[m.sub](m.event)
        return
      }
      var w = waiting[m.id]
      if (!w) return
      delete waiting[m.id]
      if (m.error) w.reject(new CurioError(m.error.code, m.error.message, 0))
      else w.resolve(m.ok)
    })
    function send(msg) {
      return new Promise(function (resolve, reject) {
        var id = ++seq
        waiting[id] = { resolve: resolve, reject: reject }
        msg.curio = 1
        msg.id = id
        msg.pointer = pointer
        window.parent.postMessage(msg, '*')
      })
    }
    bridgeOne = { send: send, subs: subs, exits: exits, nextExit: function () { return ++exitSeq } }
    send({ hello: true }).catch(function () {})
    return bridgeOne
  }

  function connectBridge(options) {
    var b = bridge()
    // arguments are JSON for every transport; a copy also takes framework proxies, which can't be posted as they are
    function call(op, params) {
      return Promise.resolve().then(function () { return b.send({ op: String(op), args: JSON.parse(JSON.stringify(params || {})) }) })
    }
    function subscribe(filter, onEvent, onState) {
      var f = filter || {}
      var closed = false
      var sub = null
      var exitKey = null
      if (Array.isArray(f.events) && (f.events.indexOf('plugin.beforeExit') >= 0 || f.events.indexOf('plugin.*') >= 0)) {
        exitKey = b.nextExit()
        b.exits[exitKey] = function (e) { if (!closed) onEvent(e) }
      }
      var state = function (s, e) { if (onState) onState(s, e) }
      b.send({ subscribe: JSON.parse(JSON.stringify({ events: f.events, ids: f.ids })) }).then(
        function (r) {
          sub = r.sub
          if (closed) return b.send({ unsubscribe: sub })
          b.subs[sub] = function (e) { if (!closed) onEvent(e) }
          state('open')
        },
        function (e) {
          closed = true
          if (exitKey != null) delete b.exits[exitKey]
          state('closed', e)
        },
      )
      return {
        close: function () {
          if (closed) return
          closed = true
          if (exitKey != null) delete b.exits[exitKey]
          if (sub != null) {
            delete b.subs[sub]
            b.send({ unsubscribe: sub }).catch(function () {})
          }
          state('closed')
        },
      }
    }
    // a thumbnail page's answer to `plugin.thumbnail`: a picture as a Blob, a data: address or base64, or null when it can't make one
    function thumbnailDone(request, picture, info) {
      var send = function (data) {
        var i = info || {}
        return b.send({ thumbnailDone: { request: request, data: data, width: i.width || null, height: i.height || null } })
      }
      if (picture == null || typeof picture === 'string') return send(picture || null)
      return new Promise(function (resolve, reject) {
        var r = new FileReader()
        r.onload = function () { resolve(r.result) }
        r.onerror = function () { reject(new CurioError('bad_request', 'The picture can\'t be read')) }
        r.readAsDataURL(picture)
      }).then(send)
    }
    // an extractor page's answer to `plugin.extract`: the values it read by field key, or null and why it couldn't
    function extractDone(request, values, error) {
      return b.send({ extractDone: { request: request, values: values || null, error: error ? String(error) : null } })
    }
    return { call: call, subscribe: subscribe, thumbnailDone: thumbnailDone, extractDone: extractDone, options: Object.assign({}, options, { transport: 'bridge' }) }
  }

  // a plugin's program gets its address and a token for its run in its environment
  function programEnv() {
    var env = typeof process === 'object' && process && process.env
    return env && env.CURIO_API_TOKEN ? { token: env.CURIO_API_TOKEN, url: env.CURIO_API_URL } : null
  }

  function connect(options) {
    options = options || {}
    if (options.transport === 'bridge' || (!options.token && !options.transport && inPluginPage())) return withNamespaces(connectBridge(options), function () {
      throw new CurioError('not_allowed', 'A plugin works on the library of the window it was started from')
    })
    if (!options.token && programEnv()) options = Object.assign({}, programEnv(), options)
    if (!options.token) throw new CurioError('unauthorized', 'Curio.connect needs a token from Settings › API')
    var base = options.url ? String(options.url).replace(/\/*$/, '/') : 'http://' + (options.host || '127.0.0.1') + ':' + (options.port || 41733) + '/api/v1/'
    var xhr = options.transport === 'fetch' ? null : gmRequest()
    if (options.transport === 'gm' && !xhr) throw new CurioError('bad_request', 'GM_xmlhttpRequest isn\'t granted to this script')
    var headers = { Authorization: 'Bearer ' + options.token, 'Content-Type': 'application/json' }
    var streamXhr = xhr && (options.transport === 'gm' || gmStreams()) ? xhr : null

    function call(op, params) {
      var url = base + String(op).split('.').join('/')
      // the server leaves it out for operations that take no library
      if (options.library) url += '?library=' + encodeURIComponent(options.library)
      var body = JSON.stringify(params || {})
      return xhr ? viaGm(xhr, base, url, headers, body) : viaFetch(base, url, headers, body)
    }

    function subscribe(filter, onEvent, onState) {
      var closed = false
      var last = null
      var ctl = { stop: null, opened: function () { if (onState) onState('open') } }
      var state = function (s, e) { if (onState) onState(s, e) }
      var run = function () {
        if (closed) return
        // of its own for each connection, as one that broke can leave half a line
        var take = lineReader(function (e) {
          last = e.id
          if (closed) return
          try {
            onEvent(e)
          } catch (err) {
            // the caller's own mistake is reported without ending the stream
            setTimeout(function () { throw err })
          }
        })
        var f = filter || {}
        var body = JSON.stringify({ events: f.events, library: f.library, ids: f.ids, after: last || f.after || undefined })
        var open = streamXhr ? streamGm(streamXhr, base, base + 'events', headers, body, take, ctl) : streamFetch(base, base + 'events', headers, body, take, ctl)
        open.then(
          function () {
            if (closed) return
            state('retrying')
            setTimeout(run, RETRY_MS)
          },
          function (e) {
            if (closed) return
            // a refusal stays a refusal; anything else is tried again, as when the app restarts or another process takes the port over
            if (e.status >= 400 && e.status < 500) {
              closed = true
              return state('closed', e)
            }
            state('retrying', e)
            setTimeout(run, RETRY_MS)
          },
        )
      }
      run()
      return {
        close: function () {
          if (closed) return
          closed = true
          if (ctl.stop) ctl.stop()
          state('closed')
        },
      }
    }

    function forLibrary(library) {
      return connect(Object.assign({}, options, { library: library }))
    }

    return withNamespaces({ call: call, subscribe: subscribe, options: Object.assign({}, options, { token: undefined }) }, forLibrary)
  }

  // every operation is a method: curio.item.add.fromUrls(params) calls item.add.fromUrls
  function withNamespaces(own, forLibrary) {
    own.forLibrary = forLibrary
    own.on = function (name, onEvent, filter) {
      return own.subscribe(Object.assign({}, filter || {}, { events: [name] }), onEvent)
    }
    var namespace = function (path) {
      return new Proxy(function () {}, {
        get: function (_, key) {
          if (typeof key !== 'string' || key === 'then') return undefined
          return namespace(path.concat(key))
        },
        apply: function (_, __, args) { return own.call(path.join('.'), args[0]) },
      })
    }
    return new Proxy(own, {
      get: function (target, key) {
        if (typeof key !== 'string' || key === 'then' || key in target) return target[key]
        return namespace([key])
      },
    })
  }

  // a second copy, such as the UI kit's, leaves the page to the first
  if (inPluginPage() && !(typeof globalThis === 'object' && globalThis.Curio)) bridge()

  return { connect: connect, Error: CurioError, apiVersion: 1 }
})()

if (typeof module === 'object' && module && module.exports) module.exports = Curio
// loaded as a module, as the UI kit does, it still leaves Curio for the page
else if (typeof globalThis === 'object' && !globalThis.Curio) globalThis.Curio = Curio
