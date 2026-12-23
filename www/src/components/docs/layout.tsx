import { PageShell } from "@/components/page-shell"
import { DOCS_GROUPS } from "@/lib/docs"
import { cn } from "@/lib/utils"
import { DocsSearch } from "./search"

/** A docs page: the search and every page's name at the left (folded away
 *  on a phone), the page beside them. */
export function DocsLayout({
  slug,
  children,
}: {
  /** The page shown; none on the overview. */
  slug?: string
  children: React.ReactNode
}) {
  return (
    <PageShell>
      <div className="wrap grid gap-x-14 border-t lg:grid-cols-[14rem_minmax(0,1fr)]">
        <aside className="pt-6 lg:sticky lg:top-20 lg:h-[calc(100vh-5rem)] lg:overflow-y-auto lg:pt-10 lg:pb-10">
          <DocsSearch />
          <details className="mt-3 rounded-xl border px-3.5 lg:hidden">
            <summary className="py-2.5 text-[0.9375rem] font-semibold">
              All pages
            </summary>
            <DocsNav slug={slug} className="pb-4" />
          </details>
          <DocsNav slug={slug} className="mt-8 max-lg:hidden" />
        </aside>
        <div className="min-w-0 pt-10 pb-24">{children}</div>
      </div>
    </PageShell>
  )
}

function DocsNav({ slug, className }: { slug?: string; className?: string }) {
  return (
    <nav aria-label="Docs" className={cn("flex flex-col gap-6", className)}>
      {DOCS_GROUPS.map((group) => (
        <div key={group.title}>
          <p className="text-sm font-semibold">{group.title}</p>
          <ul className="mt-1.5">
            {group.pages.map((page) => (
              <li key={page.slug}>
                <a
                  href={`/docs/${page.slug}`}
                  aria-current={page.slug === slug ? "page" : undefined}
                  className="block border-l py-1.5 pl-3.5 text-[0.9375rem] text-mute transition-colors hover:text-ink aria-[current=page]:border-ink aria-[current=page]:text-ink"
                >
                  {page.label}
                </a>
              </li>
            ))}
          </ul>
        </div>
      ))}
    </nav>
  )
}
