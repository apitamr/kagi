import { SITE_URL } from "./site"

/** What one page says about itself to search engines and link previews;
 *  the root route adds what every page shares (the preview image). */
export function pageHead({
  path,
  title,
  description,
  summary = description,
}: {
  /** The page's path, from `/`. */
  path: string
  title: string
  description: string
  /** A link preview's shorter line, where the description is long. */
  summary?: string
}) {
  const url = `${SITE_URL}${path}`
  return {
    meta: [
      { title },
      { name: "description", content: description },
      { property: "og:url", content: url },
      { property: "og:title", content: title },
      { property: "og:description", content: summary },
    ],
    links: [{ rel: "canonical", href: url }],
  }
}
