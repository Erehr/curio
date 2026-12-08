// Locale, size and shortcut helpers for the built-in reader, bridged to Curio's own window helpers.
import { t } from '../shared/i18n.js'
import { sizeText as fmtSize } from '../shared/numbers.js'
import { keyText } from '../shared/keys.js'

export { t, keyText }
export const tc = (key, n, named = {}) => t(key, { ...named, count: n.toLocaleString() }, n)
export const sizeText = (bytes) => fmtSize(bytes, 1)
