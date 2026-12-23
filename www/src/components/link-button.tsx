import { cn } from "@/lib/utils"

const LOOKS = {
  main: "border-ink bg-ink text-stage hover:border-mute hover:bg-mute",
  quiet: "border-edge text-ink hover:border-ink",
}

/** A link that looks like a button; the page's one main action is `main`. */
export function LinkButton({
  look = "main",
  className,
  ...props
}: React.ComponentProps<"a"> & { look?: keyof typeof LOOKS }) {
  return (
    <a
      className={cn(
        "inline-flex h-12.5 items-center justify-center gap-2.5 rounded-xl border px-5.5 font-semibold whitespace-nowrap transition-colors",
        LOOKS[look],
        className
      )}
      {...props}
    />
  )
}
