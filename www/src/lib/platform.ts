import { useSyncExternalStore } from "react"

export type Os = "mac" | "windows" | "linux"

function detect(): Os | null {
  const nav = navigator as Navigator & { userAgentData?: { platform?: string } }
  const p = (
    nav.userAgentData?.platform ||
    nav.platform ||
    nav.userAgent
  ).toLowerCase()
  if (p.includes("mac")) return "mac"
  if (p.includes("win")) return "windows"
  if (p.includes("linux") || p.includes("x11")) return "linux"
  return null
}

const noChanges = () => () => {}

/** The visitor's OS, or null while prerendering and when it can't be told. */
export function useOs(): Os | null {
  return useSyncExternalStore(noChanges, detect, () => null)
}
