import { createFileRoute, notFound } from "@tanstack/react-router"

import { DocsLayout } from "@/components/docs/layout"
import { loadPage } from "@/components/docs/pages"
import { DOCS_PAGES } from "@/lib/docs"
import { NEW_TAB } from "@/lib/links"
import { pageHead } from "@/lib/page-head"
import { REPO_URL } from "@/lib/release"

/** A page of the guide, from docs/guide/<slug>.md. */
export const Route = createFileRoute("/docs_/$slug")({
  loader: async ({ params }) => {
    const page = await loadPage(params.slug)
    if (!page) throw notFound()
    return {
      title: page.title,
      description: page.description,
      html: page.html,
      headings: page.sections
        .filter((section) => section.depth === 2)
        .map(({ id, heading }) => ({ id, heading })),
    }
  },
  head: ({ loaderData, params }) =>
    loaderData
      ? pageHead({
          path: `/docs/${params.slug}`,
          title: `${loaderData.title} · Kagi DB docs`,
          description: loaderData.description,
        })
      : {},
  component: DocsArticle,
})

function DocsArticle() {
  const { slug } = Route.useParams()
  const { title, description, html, headings } = Route.useLoaderData()
  const at = DOCS_PAGES.findIndex((page) => page.slug === slug)
  const around = [
    { page: DOCS_PAGES.at(at - 1), label: "Previous", shown: at > 0 },
    { page: DOCS_PAGES.at(at + 1), label: "Next", shown: true },
  ]
  return (
    <DocsLayout slug={slug}>
      <div className="grid gap-x-14 xl:grid-cols-[minmax(0,1fr)_12rem]">
        <article className="max-w-180 min-w-0">
          <h1 className="title">{title}</h1>
          <p className="mt-4 text-xl text-mute">{description}</p>
          {/* Our own Markdown, read when the site is built. */}
          <div
            className="prose mt-8"
            dangerouslySetInnerHTML={{ __html: html }}
          />
          <p className="mt-14 text-[0.9375rem]">
            <a
              href={`${REPO_URL}/edit/main/docs/guide/${slug}.md`}
              {...NEW_TAB}
              className="textlink"
            >
              Edit this page on GitHub
            </a>
          </p>
          <nav
            aria-label="Previous and next page"
            className="mt-6 flex justify-between gap-6 border-t pt-6"
          >
            {around.map(({ page, label, shown }) =>
              shown && page ? (
                <a
                  key={label}
                  href={`/docs/${page.slug}`}
                  className="group last:ml-auto last:text-right"
                >
                  <span className="block text-sm text-mute">{label}</span>
                  <span className="font-semibold underline decoration-transparent underline-offset-4 transition-colors group-hover:decoration-edge">
                    {page.label}
                  </span>
                </a>
              ) : null
            )}
          </nav>
        </article>
        {headings.length > 1 && (
          <nav
            aria-label="On this page"
            className="sticky top-30 self-start text-sm max-xl:hidden"
          >
            <p className="font-semibold">On this page</p>
            <ul className="mt-2.5 flex flex-col gap-2">
              {headings.map(({ id, heading }) => (
                <li key={id}>
                  <a
                    href={`#${id}`}
                    className="text-mute transition-colors hover:text-ink"
                  >
                    {heading}
                  </a>
                </li>
              ))}
            </ul>
          </nav>
        )}
      </div>
    </DocsLayout>
  )
}
