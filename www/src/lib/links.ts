/** What a link off the site carries: it opens in a new tab, which gets no
 *  hold on this page. */
export const NEW_TAB = { target: "_blank", rel: "noopener noreferrer" } as const

/** NEW_TAB for a link to another site, nothing for one on this page. */
export function newTabIfExternal(href: string) {
  return /^https?:\/\//.test(href) ? NEW_TAB : {}
}
