import { useRelease } from "@/lib/use-release"
import { Actions } from "./hero"

export function End() {
  const { version } = useRelease()
  return (
    <section
      aria-labelledby="end-title"
      className="flex flex-col items-center gap-5.5 border-t px-6 py-24 text-center"
    >
      <img
        src="/assets/kagi.svg"
        alt="Kagi the corgi"
        width={148}
        height={148}
      />
      <h2 id="end-title" className="title">
        Good at fetch.
      </h2>
      <p className="text-lg text-mute md:text-xl">
        Version {version} for macOS, Windows and Linux.
      </p>
      <Actions />
    </section>
  )
}
