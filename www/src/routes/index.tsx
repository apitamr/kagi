import { createFileRoute } from "@tanstack/react-router"

import { PageShell } from "@/components/page-shell"
import { AppTabs } from "@/components/home/app-tabs"
import { Contacts } from "@/components/home/contacts"
import { End } from "@/components/home/end"
import { Engines } from "@/components/home/engines"
import { Hero } from "@/components/home/hero"
import { More } from "@/components/home/more"
import { Source } from "@/components/home/source"
import { pageHead } from "@/lib/page-head"
import { structuredData } from "@/lib/structured-data"

// What a search result shows: the engines and systems people search for.
const TITLE = "Kagi DB, a fast database client for Postgres, MySQL and SQLite"
const DESCRIPTION =
  "Kagi DB is a free, open source database client for macOS, Windows and Linux: PostgreSQL, MySQL, SQLite, SQL Server, MongoDB, Redis, S3 and Kafka in one native app."

export const Route = createFileRoute("/")({
  head: () => ({
    ...pageHead({
      path: "/",
      title: TITLE,
      description: DESCRIPTION,
      summary: "All your data. One app. Free and open source.",
    }),
    scripts: [
      { type: "application/ld+json", children: structuredData(DESCRIPTION) },
    ],
  }),
  component: Landing,
})

function Landing() {
  return (
    <PageShell>
      <Hero />
      <AppTabs />
      <Engines />
      <More />
      <Contacts />
      <Source />
      <End />
    </PageShell>
  )
}
