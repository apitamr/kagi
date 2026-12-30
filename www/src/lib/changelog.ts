// CHANGELOG.md read into releases for the changelog page. It is written to
// a few rules (CLAUDE.md): `## <version>` or `## Unreleased`, then
// a `### ` section for a kind of change or a platform, each entry one `- ` line
// with **bold**, `code` and [links](url) in it, and now and then a plain paragraph.

/** One release's notes, newest first in the file. */
export type Release = {
  /** Its version, or null for what is not released yet. */
  version: string | null
  /** Paragraphs before or between its lists. */
  notes: Array<string>
  sections: Array<{ kind: string; entries: Array<string> }>
}

/** The releases in `text`, in the file's order (newest first). */
export function parseChangelog(text: string): Array<Release> {
  const releases: Array<Release> = []
  for (const line of text.split("\n")) {
    const release = releases.at(-1)
    if (line.startsWith("## ")) {
      const name = line.slice(3).trim()
      releases.push({
        version: name === "Unreleased" ? null : name,
        notes: [],
        sections: [],
      })
    } else if (!release || !line.trim()) {
      // The title and introduction before the first release.
    } else if (line.startsWith("### ")) {
      release.sections.push({ kind: line.slice(4).trim(), entries: [] })
    } else if (line.startsWith("- ")) {
      release.sections.at(-1)?.entries.push(line.slice(2).trim())
    } else {
      release.notes.push(line.trim())
    }
  }
  return releases
}

/** A piece of an entry's text: plain, **strong**, `code` or a link. */
export type Span =
  | { kind: "text" | "strong" | "code"; text: string }
  | { kind: "link"; text: string; href: string }

/** An entry's text split at its **bold**, `code` and links; an unclosed marker is
 *  left as text. */
export function spans(text: string): Array<Span> {
  const out: Array<Span> = []
  const pattern = /\*\*.+?\*\*|`[^`]+`|\[([^\]]+)\]\((https:[^)\s]+)\)/g
  let last = 0
  for (const match of text.matchAll(pattern)) {
    if (match.index > last) {
      out.push({ kind: "text", text: text.slice(last, match.index) })
    }
    last = match.index + match[0].length
    if (match[2]) {
      out.push({ kind: "link", text: match[1], href: match[2] })
      continue
    }
    // The markers are two characters for bold, one for code.
    const strong = match[0].startsWith("**")
    out.push({
      kind: strong ? "strong" : "code",
      text: match[0].slice(strong ? 2 : 1, strong ? -2 : -1),
    })
  }
  if (last < text.length) out.push({ kind: "text", text: text.slice(last) })
  return out
}
