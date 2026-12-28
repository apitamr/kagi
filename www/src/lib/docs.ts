/** The guide's pages in reading order; each is docs/guide/<slug>.md. */
export const DOCS_GROUPS = [
  {
    title: "Start",
    pages: [
      { slug: "install", label: "Install" },
      { slug: "first-connection", label: "First connection" },
      { slug: "moving", label: "Moving from another app" },
    ],
  },
  {
    title: "Use",
    pages: [
      { slug: "query", label: "Query" },
      { slug: "assistant", label: "Assistant" },
      { slug: "browse-and-edit", label: "Browse and edit data" },
      { slug: "structure", label: "Table structure" },
      { slug: "diagram", label: "Schema diagram" },
      { slug: "import-export", label: "Import and export" },
      { slug: "backup-restore", label: "Backup and restore" },
    ],
  },
  {
    title: "Connections",
    pages: [
      { slug: "databases", label: "Supported databases" },
      { slug: "ssh-and-tls", label: "SSH and TLS" },
      { slug: "passwords", label: "Passwords and keychain" },
    ],
  },
  {
    title: "Reference",
    pages: [
      { slug: "shortcuts", label: "Shortcuts" },
      { slug: "vim", label: "Vim mode" },
      { slug: "privacy", label: "Privacy" },
      { slug: "troubleshooting", label: "Troubleshooting" },
    ],
  },
]

export const DOCS_PAGES = DOCS_GROUPS.flatMap((group) => group.pages)

/** A part of a page under a heading. */
export type DocsSection = {
  id: string
  /** 2 or 3, as in `##`. */
  depth: number
  heading: string
  /** Its words, for the search. */
  text: string
}

/** A page as docs-plugin.ts reads it from its Markdown. */
export type DocsPage = {
  title: string
  description: string
  html: string
  /** The words before its first heading, for the search. */
  text: string
  sections: Array<DocsSection>
}

/** A place the search finds. */
export type DocsHit = {
  href: string
  page: string
  heading?: string
  /** The words around the first match. */
  excerpt: string
}

/** Up to `limit` places holding every word of `query`: those named by a
 *  title or heading first, then in reading order. */
export function searchDocs(
  pages: Array<{ slug: string; page: DocsPage }>,
  query: string,
  limit = 12
): Array<DocsHit> {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean)
  if (!words.length) return []
  const hits: Array<DocsHit & { rank: number }> = []
  for (const { slug, page } of pages) {
    const parts = [{ id: "", heading: "", text: page.text }, ...page.sections]
    for (const { id, heading, text } of parts) {
      const title = page.title.toLowerCase()
      const name = heading.toLowerCase()
      const body = text.toLowerCase()
      // The page's title alone finds the page, not each of its sections.
      const own = id ? `${name} ${body}` : `${title} ${body}`
      if (!words.every((word) => `${title} ${own}`.includes(word))) continue
      if (!words.some((word) => own.includes(word))) continue
      const at = Math.min(
        ...words.map((word) => body.indexOf(word)).filter((i) => i >= 0),
        body.length
      )
      const from = at < body.length ? text.lastIndexOf(" ", at - 30) + 1 : 0
      hits.push({
        href: `/docs/${slug}${id && `#${id}`}`,
        page: page.title,
        heading: heading || undefined,
        excerpt: (from ? "… " : "") + text.slice(from, from + 120),
        rank: words.every((word) => (id ? name : title).includes(word))
          ? id
            ? 1
            : 0
          : 2,
      })
    }
  }
  return hits.sort((a, b) => a.rank - b.rank).slice(0, limit)
}
