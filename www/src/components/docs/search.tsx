import { Search } from "lucide-react"
import { useEffect, useRef, useState } from "react"

import { searchDocs } from "@/lib/docs"
import type { DocsPage } from "@/lib/docs"
import { useOs } from "@/lib/platform"
import { cn } from "@/lib/utils"
import { loadPages } from "./pages"

/** The docs' search: a button, and the dialog it or ⌘K opens. */
export function DocsSearch({ className }: { className?: string }) {
  const dialog = useRef<HTMLDialogElement>(null)
  const os = useOs()
  const [pages, setPages] = useState<Array<{ slug: string; page: DocsPage }>>()
  const [failed, setFailed] = useState(false)
  const [query, setQuery] = useState("")
  const [picked, setPicked] = useState(0)

  function open() {
    if (dialog.current?.open) return
    dialog.current?.showModal()
    setFailed(false)
    loadPages().then(setPages, () => setFailed(true))
  }

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key === "k") {
        event.preventDefault()
        open()
      }
    }
    window.addEventListener("keydown", onKey)
    return () => window.removeEventListener("keydown", onKey)
  }, [])

  const hits = pages ? searchDocs(pages, query) : []

  function onKeyDown(event: React.KeyboardEvent) {
    // Enter while an input method is composing picks its word, not a page.
    if (event.nativeEvent.isComposing || !hits.length) return
    const step = { ArrowDown: 1, ArrowUp: -1 }[event.key]
    if (step) {
      event.preventDefault()
      const next = (picked + step + hits.length) % hits.length
      setPicked(next)
      document
        .getElementById(`docs-hit-${next}`)
        ?.scrollIntoView({ block: "nearest" })
    } else if (event.key === "Enter") {
      event.preventDefault()
      document.getElementById(`docs-hit-${picked}`)?.click()
    }
  }

  return (
    <>
      <button
        type="button"
        onClick={open}
        className={cn(
          "flex h-11 w-full items-center gap-2.5 rounded-xl border bg-raised px-3.5 text-[0.9375rem] text-mute transition-colors hover:border-edge",
          className
        )}
      >
        <Search className="size-4" aria-hidden />
        Search the docs
        <kbd className="ml-auto font-mono text-xs max-md:hidden">
          {os === "mac" ? "⌘K" : "Ctrl K"}
        </kbd>
      </button>
      <dialog
        ref={dialog}
        aria-label="Search the docs"
        // A click on the backdrop is one on the dialog itself.
        onClick={(event) => {
          if (event.target === event.currentTarget) event.currentTarget.close()
        }}
        className="mx-auto mt-[12vh] w-[min(40rem,calc(100vw-2rem))] rounded-2xl border bg-raised p-0 text-ink backdrop:bg-black/65"
      >
        <div>
          <div className="flex items-center gap-3 border-b px-4.5">
            <Search className="size-4.5 shrink-0 text-mute" aria-hidden />
            <input
              autoFocus
              value={query}
              onChange={(event) => {
                setQuery(event.target.value)
                setPicked(0)
              }}
              onKeyDown={onKeyDown}
              placeholder="Search the docs"
              role="combobox"
              aria-label="Search the docs"
              aria-expanded={hits.length > 0}
              aria-controls="docs-hits"
              aria-activedescendant={
                hits.length ? `docs-hit-${picked}` : undefined
              }
              autoComplete="off"
              spellCheck={false}
              className="h-14 min-w-0 flex-1 bg-transparent text-lg outline-none placeholder:text-resting"
            />
            <button
              type="button"
              onClick={() => dialog.current?.close()}
              className="rounded-md px-1.5 py-1 text-sm text-mute hover:text-ink"
            >
              Close
            </button>
          </div>
          <ul
            id="docs-hits"
            role="listbox"
            aria-label="Results"
            className={cn(
              "max-h-[52vh] overflow-y-auto p-2",
              !hits.length && "hidden"
            )}
          >
            {hits.map((hit, index) => (
              <li key={hit.href} role="presentation">
                <a
                  id={`docs-hit-${index}`}
                  role="option"
                  aria-selected={index === picked}
                  tabIndex={-1}
                  href={hit.href}
                  // A heading of the page in front only scrolls to it.
                  onClick={() => dialog.current?.close()}
                  onMouseMove={() => setPicked(index)}
                  className={cn(
                    "block rounded-xl px-3.5 py-2.5",
                    index === picked && "bg-line"
                  )}
                >
                  <span className="block font-semibold">
                    {hit.heading ?? hit.page}
                    {hit.heading && (
                      <span className="ml-2 text-sm font-normal text-mute">
                        {hit.page}
                      </span>
                    )}
                  </span>
                  <span className="mt-0.5 block truncate text-sm text-mute">
                    {hit.excerpt}
                  </span>
                </a>
              </li>
            ))}
          </ul>
          {!hits.length && (
            <p role="status" className="px-4.5 py-6 text-mute">
              {failed
                ? "The search didn't load. Check your connection and open it again."
                : query.trim() && pages
                  ? `Nothing found for “${query.trim()}”.`
                  : "Try “ssh”, “backup” or “safe mode”."}
            </p>
          )}
        </div>
      </dialog>
    </>
  )
}
