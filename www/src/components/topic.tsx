import { Download } from "lucide-react"

import { LinkButton } from "./link-button"

/** The top of a page about one thing. */
export function TopicTop({
  title,
  intro,
  children,
}: {
  title: string
  intro: string
  children?: React.ReactNode
}) {
  return (
    <section className="wrap grid items-end gap-x-16 gap-y-8 pt-14 pb-16 md:pt-21 lg:grid-cols-2">
      <div>
        {children}
        <h1 className="mt-7 topic">{title}</h1>
      </div>
      <div className="flex flex-col items-start gap-6">
        <p className="text-lg text-pretty text-mute md:text-xl">{intro}</p>
        <LinkButton href="/download">
          <Download aria-hidden className="size-4.5" />
          Download Kagi DB
        </LinkButton>
      </div>
    </section>
  )
}

/** The way on to the rest of the site. */
export function TopicEnd() {
  return (
    <section className="border-t">
      <div className="wrap flex flex-wrap items-center gap-8 py-14">
        <img src="/assets/kagi.svg" alt="" className="size-20" />
        <p className="mr-auto max-w-lg heading text-3xl">
          It knows a few more tricks.
        </p>
        <LinkButton look="quiet" href="/">
          See all of Kagi DB
        </LinkButton>
      </div>
    </section>
  )
}
