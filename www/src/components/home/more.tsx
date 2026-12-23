import { MORE } from "@/content"

/** The rest of what Kagi does, a line each. */
export function More() {
  return (
    <section
      id="features"
      aria-labelledby="more-title"
      className="wrap pt-24 md:pt-30"
    >
      <h2 id="more-title" className="title">
        It knows more tricks.
      </h2>
      <dl className="mt-11 grid gap-x-9 sm:grid-cols-2 lg:grid-cols-4">
        {MORE.map((item) => (
          <div key={item.name} className="border-t pt-5 pb-7">
            <dt className="flex items-center justify-between gap-3 text-[1.1875rem] font-semibold tracking-[-0.015em]">
              {item.name}
              {item.keys && (
                <kbd className="rounded-md border bg-raised px-2 py-0.5 font-mono text-[0.8125rem] font-medium tracking-normal text-mute">
                  {item.keys}
                </kbd>
              )}
            </dt>
            <dd className="mt-1.5 text-mute">{item.body}</dd>
          </div>
        ))}
      </dl>
    </section>
  )
}
