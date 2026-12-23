import { Check, Copy } from "lucide-react"
import { useState } from "react"

/** A command to paste in a terminal, with a button that copies it. */
export function CommandLine({ command }: { command: string }) {
  const [copied, setCopied] = useState(false)

  return (
    <div className="flex min-w-0 items-center gap-3 rounded-xl border bg-raised py-1.5 pr-2 pl-4 font-mono text-[0.9375rem]">
      <span aria-hidden className="text-mute select-none">
        $
      </span>
      <code className="min-w-0 flex-1 overflow-x-auto whitespace-nowrap">
        {command}
      </code>
      <button
        type="button"
        aria-label={copied ? "Copied" : "Copy the command"}
        onClick={() => {
          navigator.clipboard
            .writeText(command)
            .then(() => {
              setCopied(true)
              setTimeout(() => setCopied(false), 1500)
            })
            .catch(() => {})
        }}
        className="grid size-9 shrink-0 place-items-center rounded-lg text-mute transition-colors hover:bg-window hover:text-ink"
      >
        {copied ? (
          <Check aria-hidden className="size-4 text-added" />
        ) : (
          <Copy aria-hidden className="size-4" />
        )}
      </button>
    </div>
  )
}
