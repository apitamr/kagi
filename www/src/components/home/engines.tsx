import { EngineLogo } from "@/components/engine-logo"
import { ENGINES } from "@/content"

export function Engines() {
  return (
    <section
      id="engines"
      aria-labelledby="engines-title"
      className="wrap pt-24 md:pt-30"
    >
      <h2 id="engines-title" className="title">
        {ENGINES.length} engines.
        <br />
        The same few keys.
      </h2>
      <ul className="mt-11 grid grid-cols-3 gap-2.5 sm:grid-cols-5 md:gap-3 lg:grid-cols-9">
        {ENGINES.map(([name, logo]) => (
          <li
            key={name}
            className="flex min-h-32 flex-col items-center justify-center gap-3 rounded-[1.25rem] bg-linear-to-b from-[#1d1e23] to-[#141519] text-center text-sm text-mute shadow-[inset_0_1px_0_#3a3d45,0_0_0_1px_#202228]"
          >
            <EngineLogo name={logo} className="size-9.5 object-contain" />
            {name}
          </li>
        ))}
      </ul>
    </section>
  )
}
