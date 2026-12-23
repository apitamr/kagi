import { createFileRoute } from "@tanstack/react-router"

import { TABLEPLUS } from "@/content"
import { PageShell } from "@/components/page-shell"
import { TopicEnd, TopicTop } from "@/components/topic"
import { NEW_TAB } from "@/lib/links"
import { pageHead } from "@/lib/page-head"

export const Route = createFileRoute("/tableplus-alternative")({
  head: () =>
    pageHead({
      path: "/tableplus-alternative",
      title: "A free TablePlus alternative: Kagi DB",
      description:
        "Kagi DB is a free, native database client for macOS, Windows and Linux, with no trial limits and no license to renew. Import your TablePlus connections and carry on.",
      summary:
        "Free, native, no trial limits. Bring your TablePlus connections.",
    }),
  component: TablePlusAlternative,
})

function TablePlusAlternative() {
  return (
    <PageShell>
      <TopicTop
        title="A free TablePlus alternative."
        intro="Kagi DB is a native database client for macOS, Windows and Linux, like TablePlus. It's free on every computer, with no trial limits and no license to renew, and it reads your TablePlus connections."
      />

      <section aria-labelledby="compare-title">
        <div className="wrap pb-20 md:pb-28">
          <h2 id="compare-title" className="title">
            Side by side.
          </h2>
          <div className="mt-8 overflow-x-auto">
            <table className="w-full min-w-[40rem] text-left text-[1.0625rem]">
              <thead>
                <tr>
                  <th scope="col" className="w-1/4 py-4">
                    <span className="sr-only">Topic</span>
                  </th>
                  <th scope="col" className="py-4 pr-6 text-xl font-semibold">
                    Kagi DB
                  </th>
                  <th
                    scope="col"
                    className="py-4 text-xl font-semibold text-mute"
                  >
                    TablePlus
                  </th>
                </tr>
              </thead>
              <tbody>
                {TABLEPLUS.rows.map((row) => (
                  <tr key={row.topic} className="border-t align-top">
                    <th scope="row" className="py-4 pr-6 font-semibold">
                      {row.topic}
                    </th>
                    <td className="py-4 pr-6">{row.kagi}</td>
                    <td className="py-4 text-mute">{row.other}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          <p className="mt-4 text-sm text-mute">
            TablePlus's terms as{" "}
            <a href={TABLEPLUS.source} {...NEW_TAB} className="textlink">
              its pricing page
            </a>{" "}
            gave them in {TABLEPLUS.checked}; they may have changed since.
          </p>
        </div>
      </section>

      <section
        aria-labelledby="move-title"
        className="wrap grid gap-10 pb-20 md:pb-28 lg:grid-cols-2"
      >
        <h2 id="move-title" className="title">
          Bring your connections.
        </h2>
        <div>
          <ol className="flex list-decimal flex-col gap-4 pl-6 text-lg leading-relaxed marker:text-mute">
            {TABLEPLUS.steps.map((step) => (
              <li key={step} className="pl-2">
                {step}
              </li>
            ))}
          </ol>
          <p className="mt-5 text-mute">{TABLEPLUS.leftBehind}</p>
        </div>
      </section>

      <section aria-labelledby="extras-title" className="wrap pb-16 md:pb-24">
        <h2 id="extras-title" className="title">
          A few things to try.
        </h2>
        <dl className="mt-8 grid gap-x-12 md:grid-cols-2">
          {TABLEPLUS.extras.map((extra) => (
            <div key={extra.title} className="border-t py-6">
              <dt className="text-2xl font-semibold tracking-[-0.025em]">
                {extra.title}
              </dt>
              <dd className="mt-2 text-lg text-mute">{extra.body}</dd>
            </div>
          ))}
        </dl>
      </section>
      <TopicEnd />
    </PageShell>
  )
}
