import { useQuery } from "@tanstack/react-query"

import { KNOWN_RELEASE, latestRelease } from "./release"
import type { Release } from "./release"

/** The latest release, or the one the page was built with until GitHub answers. */
export function useRelease(): Release {
  const { data } = useQuery(latestRelease)
  return data ?? KNOWN_RELEASE
}
