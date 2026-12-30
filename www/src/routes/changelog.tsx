import { createFileRoute } from "@tanstack/react-router"

import { PageShell } from "@/components/page-shell"
import { parseChangelog, spans } from "@/lib/changelog"
import { NEW_TAB } from "@/lib/links"
import { pageHead } from "@/lib/page-head"
import { RELEASES_URL } from "@/lib/release"
import { cn } from "@/lib/utils"

/** What a kind of change is written in; a platform's section keeps the text's own color. */
const KIND_COLORS: Record<string, string> = {
  "Breaking changes": "text-breaking",
  New: "text-added",
  Changed: "text-focus",
  Fixed: "text-fixed",
}

const RELEASES = parseChangelog(__CHANGELOG__)

export const Route = createFileRoute("/changelog")({
  head: () =>
    pageHead({
      path: "/changelog",
      title: "Changelog: what's new in Kagi DB",
      description:
        "Every release of Kagi DB, the free database client for macOS, Windows and Linux: what it added, changed and fixed, newest first.",
    }),
  component: Changelog,
})

function Changelog() {
  return (
    <PageShell>
      <div className="wrap pt-14 pb-28 md:pt-20">
        <h1 className="topic">New tricks.</h1>
        <p className="mt-6 text-lg text-mute md:text-xl">
          Every release, newest first. Each one's files are on{" "}
          <a href={RELEASES_URL} {...NEW_TAB} className="textlink">
            GitHub Releases
          </a>
          .
        </p>

        {RELEASES.map((release) => (
          <section
            key={release.version ?? "next"}
            aria-labelledby={`release-${release.version ?? "next"}`}
            className="mt-16 grid gap-x-12 gap-y-6 border-t pt-12 lg:grid-cols-[1fr_2.4fr]"
          >
            <h2
              id={`release-${release.version ?? "next"}`}
              className="heading text-[2.625rem]"
            >
              {release.version ? (
                <a
                  href={`${RELEASES_URL}/tag/v${release.version}`}
                  {...NEW_TAB}
                  className="transition-colors hover:text-mute"
                >
                  {release.version}
                </a>
              ) : (
                "Next"
              )}
              {!release.version && (
                <span className="mt-2 block font-sans text-base font-normal tracking-normal text-mute [word-spacing:normal]">
                  Not released yet
                </span>
              )}
            </h2>
            <div className="flex min-w-0 flex-col gap-8">
              {release.notes.map((note) => (
                <p key={note} className="text-mute">
                  <Inline text={note} />
                </p>
              ))}
              {release.sections.map((section) => (
                <div key={section.kind}>
                  <h3
                    className={cn(
                      "text-[1.0625rem] font-semibold",
                      KIND_COLORS[section.kind]
                    )}
                  >
                    {section.kind}
                  </h3>
                  <ul className="mt-3">
                    {section.entries.map((entry) => (
                      <li
                        key={entry}
                        className="border-t py-4 text-[1.0625rem] break-words text-mute"
                      >
                        <Inline text={entry} />
                      </li>
                    ))}
                  </ul>
                </div>
              ))}
            </div>
          </section>
        ))}
      </div>
    </PageShell>
  )
}

/** An entry's text with its **bold**, `code` and links drawn; bold may hold code. */
function Inline({ text }: { text: string }) {
  return spans(text).map((span, index) => {
    switch (span.kind) {
      case "strong":
        return (
          <strong key={index} className="font-semibold text-ink">
            <Inline text={span.text} />
          </strong>
        )
      case "code":
        return (
          <code
            key={index}
            className="rounded-md bg-window px-1.5 py-0.5 font-mono text-[0.86em] text-ink"
          >
            {span.text}
          </code>
        )
      case "link":
        return (
          <a key={index} href={span.href} {...NEW_TAB} className="textlink">
            {span.text}
          </a>
        )
      default:
        return span.text
    }
  })
}
