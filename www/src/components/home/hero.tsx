import { Download } from "lucide-react"

import { LinkButton } from "@/components/link-button"
import { ENGINES } from "@/content"
import { NEW_TAB } from "@/lib/links"
import { useOs } from "@/lib/platform"
import { REPO_URL } from "@/lib/release"

const OS_NAMES = { mac: "macOS", windows: "Windows", linux: "Linux" }

export function Hero() {
  return (
    <section className="wrap pt-14 md:pt-19">
      <h1 className="heading text-[clamp(2.625rem,6.3vw,5.6875rem)]">
        <span className="inline-block">All your data.</span>{" "}
        <span className="inline-block">One app.</span>
      </h1>
      <div className="mt-7.5 flex flex-wrap items-center justify-between gap-x-12 gap-y-6">
        <p className="max-w-[35rem] text-lg text-pretty text-mute md:text-xl">
          Kagi DB opens {ENGINES.length} kinds of database, from Postgres to
          Kafka, in one fast native window. Free and open source.
        </p>
        <Actions />
      </div>
    </section>
  )
}

/** The download, named after the visitor's system once it is known, and the source. */
export function Actions() {
  const os = useOs()
  return (
    <div className="flex flex-wrap gap-3">
      <LinkButton href="/download">
        <Download aria-hidden className="size-4.5" />
        Download{os && ` for ${OS_NAMES[os]}`}
      </LinkButton>
      <LinkButton look="quiet" href={REPO_URL} {...NEW_TAB}>
        See the source
      </LinkButton>
    </div>
  )
}
