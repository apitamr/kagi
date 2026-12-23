import { DOCS_PAGES } from "@/lib/docs"
import type { DocsPage } from "@/lib/docs"

// Each page is a file of its own, fetched when it is opened or searched.
const FILES = import.meta.glob<DocsPage>("../../../../docs/guide/*.md", {
  import: "default",
})

/** The page `slug` names, or undefined. */
export async function loadPage(slug: string): Promise<DocsPage | undefined> {
  return DOCS_PAGES.some((page) => page.slug === slug)
    ? FILES[`../../../../docs/guide/${slug}.md`]()
    : undefined
}

/** Every page, in reading order. */
export function loadPages() {
  return Promise.all(
    DOCS_PAGES.map(async ({ slug }) => ({
      slug,
      page: await FILES[`../../../../docs/guide/${slug}.md`](),
    }))
  )
}
