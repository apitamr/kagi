import { createFileRoute } from "@tanstack/react-router"

import { DocsLayout } from "@/components/docs/layout"
import { loadPages } from "@/components/docs/pages"
import { DOCS_GROUPS } from "@/lib/docs"
import { pageHead } from "@/lib/page-head"

export const Route = createFileRoute("/docs")({
  loader: async () =>
    Object.fromEntries(
      (await loadPages()).map(({ slug, page }) => [slug, page.description])
    ),
  head: () =>
    pageHead({
      path: "/docs",
      title: "Kagi DB docs",
      description:
        "How to install Kagi DB, connect to a database, query and edit it, and keep it safe.",
    }),
  component: DocsHome,
})

function DocsHome() {
  const descriptions = Route.useLoaderData()
  return (
    <DocsLayout>
      <h1 className="title">Docs.</h1>
      <p className="mt-4 max-w-xl text-lg text-mute">
        New here?{" "}
        <a href="/docs/install" className="textlink">
          Install Kagi
        </a>
        , then make your{" "}
        <a href="/docs/first-connection" className="textlink">
          first connection
        </a>
        .
      </p>
      {DOCS_GROUPS.map((group) => (
        <section key={group.title} className="mt-12">
          <h2 className="text-xl font-semibold tracking-[-0.02em]">
            {group.title}
          </h2>
          <ul className="mt-3 grid gap-x-10 sm:grid-cols-2">
            {group.pages.map((page) => (
              <li key={page.slug} className="border-t">
                <a href={`/docs/${page.slug}`} className="group block py-4">
                  <span className="font-semibold underline decoration-transparent underline-offset-4 transition-colors group-hover:decoration-edge">
                    {page.label}
                  </span>
                  <span className="mt-1 block text-[0.9375rem] text-mute">
                    {descriptions[page.slug]}
                  </span>
                </a>
              </li>
            ))}
          </ul>
        </section>
      ))}
    </DocsLayout>
  )
}
