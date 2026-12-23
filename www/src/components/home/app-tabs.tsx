import { useState } from "react"

import { Clip } from "@/components/clip"
import { TABS } from "@/content"
import { cn } from "@/lib/utils"

/** The app itself, filmed doing four things in one window; it changes only when somebody picks another. */
export function AppTabs() {
  const [at, setAt] = useState(0)
  const tab = TABS[at]

  return (
    <section
      id="app"
      aria-label="What Kagi does"
      className="wrap pt-14 md:pt-18"
    >
      <div
        role="tablist"
        aria-label="What Kagi does"
        className="flex flex-wrap gap-x-7 gap-y-1"
        onKeyDown={(e) => {
          const step = { ArrowRight: 1, ArrowLeft: -1 }[e.key]
          if (!step) return
          e.preventDefault()
          const next = (at + step + TABS.length) % TABS.length
          setAt(next)
          e.currentTarget.querySelectorAll("button")[next].focus()
        }}
      >
        {TABS.map((item, i) => (
          <button
            key={item.clip}
            type="button"
            role="tab"
            id={`app-${item.clip}`}
            aria-selected={i === at}
            aria-controls="app-panel"
            tabIndex={i === at ? 0 : -1}
            onClick={() => setAt(i)}
            className={cn(
              "min-h-14 font-mono text-[clamp(1.75rem,3.3vw,2.875rem)] leading-[1.1] font-bold tracking-[-0.06em] transition-colors",
              i === at ? "text-ink" : "text-resting hover:text-mute"
            )}
          >
            {item.title}.
          </button>
        ))}
      </div>
      <div role="tabpanel" id="app-panel" aria-labelledby={`app-${tab.clip}`}>
        <p className="mt-2 min-h-15 max-w-[45rem] text-lg text-pretty text-mute md:text-xl">
          {tab.body}
        </p>
        {/* The square a phone sees is cut around what the words talk about. */}
        <div
          className="mt-6 max-md:[&_video]:aspect-square"
          style={{ "--focus": tab.focus } as React.CSSProperties}
        >
          <Clip
            key={tab.clip}
            name={tab.clip}
            alt={tab.alt}
            className="object-[var(--focus)_50%]"
          />
        </div>
      </div>
    </section>
  )
}
