import { createFileRoute, notFound } from "@tanstack/react-router"

import { ENGINE_PAGES } from "@/content"
import { Clip } from "@/components/clip"
import { EngineLogo } from "@/components/engine-logo"
import { PageShell } from "@/components/page-shell"
import { TopicEnd, TopicTop } from "@/components/topic"
import { pageHead } from "@/lib/page-head"

/** A page for one kind of database (`ENGINE_PAGES`), by its slug. */
export const Route = createFileRoute("/$page")({
  loader: ({ params }) => {
    const page = ENGINE_PAGES.find((p) => p.slug === params.page)
    if (!page) throw notFound()
    return page
  },
  head: ({ loaderData }) =>
    loaderData
      ? pageHead({
          path: `/${loaderData.slug}`,
          title: loaderData.seoTitle,
          description: loaderData.description,
          summary: loaderData.intro,
        })
      : {},
  component: EngineLanding,
})

function EngineLanding() {
  const page = Route.useLoaderData()
  return (
    <PageShell>
      <TopicTop title={page.heading} intro={page.intro}>
        <span className="flex gap-4">
          {page.logos.map((logo) => (
            <EngineLogo key={logo} name={logo} className="size-16" />
          ))}
        </span>
      </TopicTop>
      {page.clip && (
        <div className="wrap pb-20">
          <Clip name={page.clip.name} alt={page.clip.alt} />
        </div>
      )}
      <section aria-label="What it does" className="wrap pb-20 md:pb-28">
        <dl className="grid gap-x-14 md:grid-cols-2 lg:grid-cols-3">
          {page.features.map((feature) => (
            <div key={feature.title} className="border-t pt-6 pb-9">
              <dt className="text-2xl font-semibold tracking-[-0.025em]">
                {feature.title}
              </dt>
              <dd className="mt-2.5 text-[1.0625rem] text-mute">
                {feature.body}
              </dd>
            </div>
          ))}
        </dl>
      </section>
      <TopicEnd />
    </PageShell>
  )
}
