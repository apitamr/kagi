// Kagi's latest release on GitHub. The page ships with the links of the version in
// Cargo.toml and swaps in a newer release's once GitHub answers.

import { queryOptions } from "@tanstack/react-query"

export const REPO_URL = "https://github.com/apitamr/kagi"
export const RELEASES_URL = `${REPO_URL}/releases`

/** Where to sponsor Kagi, as FUNDING.yml names it. */
export const SPONSOR_URL = "https://github.com/sponsors/apitamr"

/** The release files the page links to; `Arm` ones are for ARM64 Linux. */
export type AssetKind =
  | "dmg"
  | "msi"
  | "appimage"
  | "appimageArm"
  | "deb"
  | "debArm"
  | "tar"
  | "tarArm"

/** How each file is named, as the release workflow names them. */
const PATTERNS: Record<AssetKind, RegExp> = {
  dmg: /\.dmg$/,
  msi: /-x64\.msi$/,
  appimage: /-x86_64\.AppImage$/,
  appimageArm: /-aarch64\.AppImage$/,
  deb: /_amd64\.deb$/,
  debArm: /_arm64\.deb$/,
  tar: /-x86_64\.tar\.gz$/,
  tarArm: /-aarch64\.tar\.gz$/,
}

export type Release = {
  version: string
  assets: Record<AssetKind, string>
  /** Each file's size in bytes, known once GitHub answers. */
  sizes: Partial<Record<AssetKind, number>>
}

function filesFor(version: string): Record<AssetKind, string> {
  const base = `${RELEASES_URL}/download/v${version}`
  return {
    dmg: `${base}/kagi-${version}.dmg`,
    msi: `${base}/kagi-${version}-x64.msi`,
    appimage: `${base}/kagi-${version}-x86_64.AppImage`,
    appimageArm: `${base}/kagi-${version}-aarch64.AppImage`,
    deb: `${base}/kagi_${version}_amd64.deb`,
    debArm: `${base}/kagi_${version}_arm64.deb`,
    tar: `${base}/kagi-${version}-x86_64.tar.gz`,
    tarArm: `${base}/kagi-${version}-aarch64.tar.gz`,
  }
}

/** The release the page was built for: links that work without GitHub's API. */
export const KNOWN_RELEASE: Release = {
  version: __KAGI_VERSION__,
  assets: filesFor(__KAGI_VERSION__),
  sizes: {},
}

type GithubRelease = {
  tag_name: string
  assets: Array<{ name: string; browser_download_url: string; size: number }>
}

async function fetchLatest(): Promise<Release> {
  const response = await fetch(
    "https://api.github.com/repos/apitamr/kagi/releases/latest",
    { headers: { Accept: "application/vnd.github+json" } }
  )
  if (!response.ok) throw new Error(`GitHub answered ${response.status}`)
  const release = (await response.json()) as GithubRelease
  const version = release.tag_name.replace(/^v/, "")
  const assets = filesFor(version)
  const sizes: Release["sizes"] = {}
  for (const kind of Object.keys(PATTERNS) as Array<AssetKind>) {
    const file = release.assets.find((a) => PATTERNS[kind].test(a.name))
    if (file) {
      assets[kind] = file.browser_download_url
      sizes[kind] = file.size
    }
  }
  return { version, assets, sizes }
}

export const latestRelease = queryOptions({
  queryKey: ["release", "latest"],
  queryFn: fetchLatest,
  staleTime: 60 * 60 * 1000,
  retry: false,
})
