/** Schemes that run or embed something instead of opening an app or a page. */
const UNSAFE_SCHEMES = ['javascript:', 'data:', 'vbscript:', 'blob:', 'file:']

/** A link of a feed that is safe to open as a web page (http or https), else `null`. */
export function toWebUrl(url: string | null) {
  return url !== null && /^https?:$/.test(getScheme(url)) ? url : null
}

/** As {@link toWebUrl}, but an app's own scheme (`operator://...`) is fine too. */
export function toAppUrl(url: string | null) {
  if (url === null) return null
  const scheme = getScheme(url)
  return scheme !== '' && !UNSAFE_SCHEMES.includes(scheme) ? url : null
}

function getScheme(url: string) {
  return URL.canParse(url) ? new URL(url).protocol : ''
}
