// The web page a link shows over the viewer's stage: one of the program's own web views, told what to do from here.
import { call } from '../platform/ipc.js'

let last = Promise.resolve()

/** Opens, places or closes the page. One call after another, as a page takes a moment to be made: a close that overtook its opening would leave it over the window. */
export function pageOp(args) {
  const done = last.then(() => call('viewer_page', args))
  last = done.catch(() => {})
  return done
}
