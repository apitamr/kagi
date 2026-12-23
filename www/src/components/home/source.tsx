import { CommandLine } from "@/components/command-line"
import { NEW_TAB } from "@/lib/links"
import { REPO_URL } from "@/lib/release"

/** What it is made of, and how to build it. */
export function Source() {
  return (
    <section
      aria-labelledby="source-title"
      className="wrap grid items-end gap-x-12 gap-y-9 py-24 md:py-30 lg:grid-cols-2"
    >
      <h2 id="source-title" className="title">
        Built in Rust.
        <br />
        Drawn by GPUI.
      </h2>
      <div className="flex min-w-0 flex-col gap-3">
        <p className="mb-2.5 text-lg text-pretty text-mute md:text-xl">
          No browser inside. Your graphics card draws every frame, and the
          source is yours to read and{" "}
          <a
            href={`${REPO_URL}/blob/main/CONTRIBUTING.md`}
            {...NEW_TAB}
            className="textlink"
          >
            change
          </a>
          .
        </p>
        <CommandLine command="git clone https://github.com/apitamr/kagi" />
        <CommandLine command="cd kagi && make up" />
      </div>
    </section>
  )
}
