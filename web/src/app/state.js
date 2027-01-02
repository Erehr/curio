// The window's state, `S`, which components read and the modules beside them change, with its defaults.
import { reactive, markRaw } from 'vue'
import { DEFAULT_FOR, defaultDisplay } from '../layout/layouts.js'
import { android, browser, onPhone, remote, windowed } from '../platform/webBridge.js'

export const DEFAULT_UI = () => ({
  themeMode: 'dark', darkTheme: 'Dark', lightTheme: 'Light',
  userCss: '', font: '', fontSystem: false, corners: 'normal', spacing: 'normal', customThemes: {}, layouts: {}, layoutFor: { ...DEFAULT_FOR }, display: defaultDisplay(),
  // what the list's font samples and the Fonts viewer write, empty for their own line (view.setSample)
  fontSample: { text: '' },
  // the font viewer's view, text size and background (formats/FontView.vue)
  fontViewer: { view: 'sample', size: 40, look: 'theme' },
  // the tools' settings as last used, and Batch rename's presets (tools/)
  duplicates: null, rename: null, renamePresets: [],
  // Settings › Notifications: OS import notices and notification sounds
  addNotices: 'background', notifySound: true, notifySoundOs: true,
  notifySoundEvents: { import: true, deleteItem: true, deleteFolder: true, error: true, other: false },
  pinnedFilters: ['color', 'tags', 'folder', 'shape', 'rating', 'types', 'ext', 'duration', 'size'],
  spaceAction: 'toggle', viewerDoubleClick: 'zoom', rightDragZoom: true, sideClicks: false,
  // how the mouse and animated images behave (Settings → Controls)
  doubleClick: 'here', middleClick: 'window', sideButtons: 'history', gifAlways: false,
  pixelated: false, transparency: false, rememberZoom: false,
  // the text viewer's size, Markdown view (rendered, source or split) and wrapping, the same for every file
  textView: { zoom: 1, mode: 'rendered', modeWeb: 'rendered', modeJson: 'rendered', wrap: true, lines: false, colors: true },
  picker: { sidebar: true, starred: true, recent: true },
  recents: {},
  // per library, by folder id: the view settings a folder has of its own, which its subfolders take too
  folderViews: {},
  searchScope: {},
  keys: {},
  viewerWheel: 'navigate',
  // muted until the person turns sound on; the choice is remembered for the whole app
  hoverMuted: true, hoverPlay: true, hoverScrub: 'bar',
  playerVolume: 1, playerMuted: false, playerSpeed: 1, playerEnd: 'repeat', playerSubtitles: '',
  viewerStrip: false,
  // bottom, left or right of the open item
  viewerStripSide: 'bottom',
  // thin scrollbars over the content that fade away, rather than the system's own
  overlayScrollbars: true,
  // the Plugins menu: plugins pinned to its top, and the last used
  pluginPins: [],
  pluginRecent: [],
  // Settings: General and Preview; `language` empty to follow the system's
  language: '', zoomLevel: 100, sidebarCounts: true,
  // Settings: General › Window material (Windows 11)
  windowMaterial: 'off', acrylicTransparency: 'medium', windowButtons: true, keepMaterial: false, edgeReveal: false, railOpen: 'hover',
  imageRotation: 'preview', defaultImageSize: 'fit', rawPreview: 'embedded', folderPreview: 'cover', histogramMode: 'rgb', videoAutoplay: true, videoRememberPosition: false,
  hoverAudioAutoplay: true,
  tagView: { layout: 'grid', sort: 'high', groupBy: 'alphabet' },
  // the edit window: tiles or a list
  editView: 'grid',
  // a .css file read after the theme, and read again whenever the window comes back to the front
  themeFile: '',
  // the window shape the main window last had (Settings reads it from its own window)
  aspect: 'horizontal',
  // the size of the cards on a phone, whatever is shown
  phoneSize: 100,
  // the Library kept beside the grid as its icons on a phone
  phoneRail: false,
  // the filter bar shown on a phone
  phoneFilterbar: false,
  // what a tap on an asset does: `open` it, or `select` it, a second one opening it
  tapAction: 'open',
  // Settings › Layout: each library keeps its own layouts, view and pinned filters
  layoutPerLibrary: false,
})

// the colour filter's accuracy, 0 to 100, where the query's plain "color ~" sits
export const COLOR_ACCURACY = 50
export function emptyFilters() {
  return {
    kinds: [], kindsNot: [], exts: [], extsNot: [], animated: null, ratings: [], ratingsNot: [], favorite: null, explicit: null, shapes: [], shapesNot: [], ratioW: null, ratioH: null, color: null, colorAccuracy: COLOR_ACCURACY, gray: null, addedWithin: null, modifiedWithin: null, createdWithin: null, addedFrom: null, addedTo: null, modifiedFrom: null, modifiedTo: null, createdFrom: null, createdTo: null,
    sizeMin: null, sizeMax: null, sizeUnit: 'KB', durMin: null, durMax: null, durUnit: 'sec', preset: null, tags: [], tagsNot: [], tagRule: 'OR', untagged: null, folders: [], foldersNot: [], folderColors: [], folderColorsNot: [], note: '', noteHas: null, url: '', urlHas: null, minW: null, maxW: null, minH: null, maxH: null, fieldConds: [],
    // a field's own filter chip, by key: { values, not, contains, min, max, has }
    fieldPick: {},
  }
}

export const S = reactive({
  ready: false,
  startup: {},
  libOpen: false,
  // counts the libraries opened in this window (sameLibrary)
  libVer: 0,
  // what this window can do beside showing the library, adding to it and editing its items: use the files, folders and programs of the computer with it, open its tools and plugins in windows of their own, manage it, as also the app for Android does with those kept on its phone, and open what plugins bring; `app`: it is a window of Curio's on a desktop, which has others, settings and libraries here; `transfer`: it copies and moves assets to other libraries; `network`: it keeps computers whose libraries it lists; `apart`: an item can have a window or tab of its own; `folders`: whole folders can be picked, for which Android's web view has no picker; `outside`: another app can open a file; `reveal`: the library's folders are here to be shown in the file manager
  can: {
    files: !remote, windows: !remote, manage: !remote || onPhone, app: windowed, transfer: windowed || android, network: !browser, apart: !android, folders: !android, share: android, outside: !remote || android, reveal: !remote || onPhone, fullscreen: android || (browser && !!document.fullscreenEnabled),
    get plugins() {
      return !remote || !!(S.contrib.windows?.length || S.contrib.views?.length || S.contrib.actions?.length)
    },
  },
  // no library of another computer to show yet: the page to sign in, choose one or say why (library/RemoteStart.vue)
  remoteStart: null,
  // the computer with the library can't be reached right now
  linkLost: false,
  // when the copy on this device was made that is shown instead, while that computer is away
  copyFrom: null,
  // that computer may be away only because the app for Android isn't allowed on the local network
  linkBarred: false,
  // what is kept on this device of the library of another computer, by the item's uid: whether all its files are here (library/offline.js)
  kept: {},
  scope: { kind: 'all', id: 0 },
  back: [],
  fwd: [],
  search: '',
  filters: emptyFilters(),
  // a locked filter stays when moving to another folder
  filterLock: false,
  savedFilters: [],
  // the library's Actions (actions.js)
  actions: [],
  results: markRaw({ ids: new Uint32Array(0), aspects: new Float32Array(0) }),
  resultsScope: null,
  resultsVer: 0,
  resultsMs: 0,
  queryError: null,
  searching: false,
  // the search under way asks for something other than what is shown (another folder, query or sort), not for it again after a change
  searchingAnew: false,
  items: markRaw(new Map()),
  itemsVer: 0,
  cells: markRaw(new Map()),
  cellsVer: 0,
  // the Tags screen's selected tags and open group, for its widgets
  tagFocus: null,
  // the sidebar filter's options beside its text: only empty folders, only folders of these colours (null for none)
  sideScope: { empty: null, colors: [] },
  sidebar: { counts: {}, folders: [], tags: [], tagGroups: [], smart: [], roots: [], fields: [], history: [], favorites: [] },
  // locations being scanned, by id: their sidebar rows show it
  scanning: {},
  contrib: { widgets: [], actions: [], filters: [], sorts: [], panels: [], columns: [], views: [], viewers: [], viewerTools: [], opensAsFilter: [], formatTypes: [], downloaders: [], themeVariables: {} },
  selected: [],
  focus: null,
  anchor: null,
  detail: null,
  view: 'grid',
  // { index, id, file }: `file`, when set, is one of the files grouped into the item that the viewer shows instead of the item's own
  viewer: null,
  // the files the viewer steps through inside the item `item` (loadViewerFiles)
  viewerFiles: { item: null, ids: [] },
  // a viewer page's title and buttons in the item toolbar (viewer.setTools): { frame, title, buttons }
  viewerTools: null,
  // what an action or address opened a plugin's view for: { key, data, seq }
  viewRun: null,
  status: { busy: null, thumbs: 0, downloads: { active: 0, waiting: 0, failed: 0, progress: null } },
  ui: DEFAULT_UI(),
  copiedTags: null,
  // this window kept above the others
  onTop: false,
  dialogs: { prefs: false, prefsTab: 'general', smart: null, libName: null, share: null, network: false, scan: null, offline: null, name: null, icon: null, confirm: null, choice: null, autoTag: null, action: null, examplePlugin: null, pluginChoice: null },
  // what F2 should start renaming in the sidebar or tag manager
  renameSide: null,
  // bumped when the list of libraries changed outside a library list
  // this computer's libraries, shared by every list and switcher in the window
  libraries: [],
  drag: null,
  toasts: [],
  // how far down the results scroll next, in pixels or to the place navigation.js noted of a view
  scrollTo: null,
  // an index the grid scrolls into the middle once its cards are laid out
  revealAt: null,
  systemDark: true,
  recordingKey: false,
  summary: null,
  // popups for adding tags and folders (tags/TagFolderPicker.vue)
  picker: null,
  // what the API asks the person at this window (app/ApiAsk.vue)
  apiAsk: null,
  // sidebar selection: several folders, smart folders or locations
  tagTop: null, // how far down the Tags view scrolls next
  tagPlace: 'all', // what the Tags view lists: 'all', 'none', 'starred' or a group's id
  sideSel: { kind: null, ids: [], anchor: null },
  sideFocus: false,
  sideKey: null,
  sideFilter: '',
  // where a new folder is being named: { parent } or null
  newFolder: null,
  // files being dragged over the window from outside: { folder: name or null }
  fileDrag: null,
  customize: false,
  // the edit mode can show the other window shape's layout, and any screen's
  editAspect: null,
  editScreen: null,
  // the tag manager's search and title, shown by the toolbar's widgets
  tagSearch: '',
  tagTitle: '',
  // what is typed in the toolbar's search box over each View plugin that has it, by its key
  viewSearch: {},
  // the items each View plugin lists in the grid, by its key: `{ ids, title }`
  viewLists: {},
  windowAspect: 'horizontal',
  // a phone's screen, where one thing shows at a time: the sidebars come over it, one at once, `drawer` being 'library', 'inspector' or null
  phone: false,
  drawer: null,
  // the side column of a tool was brought over it, where it is narrow (tools/ToolPage.vue)
  toolSide: false,
  // items are picked by touch: 'many', a tap adding or removing one rather than opening it, or 'one', tapped to select it
  picking: false,
  // the subfolders selected above the grid (their keys), never together with items
  pickedSubs: [],
  // this window is Settings
  prefsWindow: false,
  fullscreen: false,
  // the whole window fills the screen, as asked with its Full screen button
  wholeScreen: false,
  // a Mac's window buttons are shown (MacWindowButtons; not in full screen)
  lights: false,
  // the window is maximised, on a Mac zoomed
  maximized: false,
  // this window only shows the given items ("Open in New Window")
  itemWindow: false,
  // this window shows a Window plugin's page: { plugin, page }
  pluginWindow: null,
  // this window is one of Curio's tools (tools/), which `tool` tells of
  toolWindow: false,
  // the tool shown, in a window of its own or, where there are none, over the library: { tool, run, seq }, `seq` counting the runs it was opened for, with files dropped on it and held over it
  tool: null,
  // counts the themes applied, so plugin pages follow (themeShown)
  themeVer: 0,
})

/** Answers later whether the library open now still is. Row numbers of items, folders, tags and locations kept over a wait mean others in the next library. */
export function sameLibrary() {
  const ver = S.libVer
  return () => S.libVer === ver
}

/** Whether this is the library's own window, not Settings, a tool's, a plugin's or an item's. */
export const isMainWindow = () => !S.prefsWindow && !S.itemWindow && !S.pluginWindow && !S.toolWindow

/** The theme as plugin pages and app.theme get it: every token as its CSS variable takes it. */
export const themeShown = { theme: null, seeThrough: false }

// open/closed state of sidebar folders, kept for the session
export const folderOpen = reactive({})
export const smartOpen = reactive({})
export const tagGroupOpen = reactive({})
// open locations, and their open folders as "<location id>:<path>"
export const rootOpen = reactive({})
