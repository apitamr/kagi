import { readFileSync } from "node:fs"
import { basename, dirname, join } from "node:path"

import { Marked } from "marked"
import type { Plugin } from "vite"

import type { DocsPage, DocsSection } from "./src/lib/docs"

/** A heading's id, as GitHub makes it, so its links work there too. */
const idOf = (text: string) =>
  text
    .toLowerCase()
    .replace(/[^\p{L}\p{N}\s_-]/gu, "")
    .replace(/\s/g, "-")

const ENTITIES: Record<string, string> = {
  "&lt;": "<",
  "&gt;": ">",
  "&quot;": '"',
  "&#39;": "'",
  "&amp;": "&",
}
const plain = (html: string) =>
  html
    .replace(/<\/?(?:a|code|strong|em)\b[^>]*>/g, "")
    .replace(/<[^>]+>/g, " ")
    .replace(/&(?:lt|gt|quot|#39|amp);/g, (entity) => ENTITIES[entity])
    .replace(/\s+/g, " ")
    .trim()

function headingIds(file: string) {
  const markdown = readFileSync(file, "utf8").replace(/^```.*?^```/gms, "")
  return [...markdown.matchAll(/^#{2,3} (.+)$/gm)].map((match) =>
    idOf(match[1])
  )
}

/** Where a link in `file` goes on the site; throws on one that goes nowhere. */
function siteHref(href: string, file: string) {
  if (/^https?:/.test(href)) return href
  const [name, id = ""] = href.split("#")
  const target = name ? join(dirname(file), name) : file
  if (id && !headingIds(target).includes(id)) {
    throw new Error(`${file}: no heading for ${href}`)
  }
  // Read even without an id, so a missing page fails the build.
  readFileSync(target)
  const path = name ? `/docs/${basename(name, ".md")}` : ""
  return path + (id && `#${id}`)
}

/** A guide page's Markdown as the site shows it: a `# title`, a first
 *  paragraph that says what it is for, then the rest. */
export function readPage(markdown: string, file: string): DocsPage {
  const start = /^# (.+)\n\n(.+)\n\n/.exec(markdown)
  if (!start) throw new Error(`${file}: needs a # title and a first paragraph`)
  const marked = new Marked({
    renderer: {
      heading({ tokens, depth, text }) {
        return `<h${depth} id="${idOf(text)}">${this.parser.parseInline(tokens)}</h${depth}>\n`
      },
      link({ href, tokens }) {
        const to = siteHref(href, file)
        const tab = to.startsWith("http")
          ? ' target="_blank" rel="noopener noreferrer"'
          : ""
        return `<a href="${to}"${tab}>${this.parser.parseInline(tokens)}</a>`
      },
    },
  })
  const html = marked
    .parse(markdown.slice(start[0].length), { async: false })
    .replaceAll("<table>", '<div class="table"><table>')
    .replaceAll("</table>", "</table></div>")

  // The newline keeps a page that opens with a heading from losing it.
  const [intro, ...parts] = `\n${html}`.split(/(?=<h[23] id=)/)
  const sections: Array<DocsSection> = parts.map((part) => {
    const heading = /^<h([23]) id="([^"]*)">(.*?)<\/h\1>/.exec(part)
    if (!heading) throw new Error(`${file}: a heading it can't read`)
    return {
      id: heading[2],
      depth: Number(heading[1]),
      heading: plain(heading[3]),
      text: plain(part.slice(heading[0].length)),
    }
  })
  const description = plain(marked.parseInline(start[2], { async: false }))
  return {
    title: start[1],
    description,
    html,
    text: `${description} ${plain(intro)}`.trim(),
    sections,
  }
}

/** Turns docs/guide's Markdown into pages at build time, so no parser
 *  reaches the browser. */
export function docsPlugin(): Plugin {
  return {
    name: "kagi-docs",
    transform(code, id) {
      if (!id.includes("/docs/guide/") || !id.endsWith(".md")) return
      return {
        code: `export default ${JSON.stringify(readPage(code, id))}`,
        map: null,
      }
    },
  }
}
