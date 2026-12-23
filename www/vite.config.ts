import { createHash } from "node:crypto"
import { readFileSync, readdirSync } from "node:fs"
import { fileURLToPath } from "node:url"

import { defineConfig } from "vite"
import type { Plugin } from "vite"
import { tanstackStart } from "@tanstack/react-start/plugin/vite"
import viteReact from "@vitejs/plugin-react"
import tailwindcss from "@tailwindcss/vite"

import { docsPlugin } from "./docs-plugin"
import { DOCS_PAGES } from "./src/lib/docs"
import { SITE_URL } from "./src/lib/site"

// The app's version, so the page's links fall back on the release it was built for.
const cargo = readFileSync(new URL("../Cargo.toml", import.meta.url), "utf8")
const version = /^\[workspace\.package\][^[]*?^version = "([^"]+)"/m.exec(
  cargo
)?.[1]
if (!version) throw new Error("no workspace version in Cargo.toml")

// The release notes, for the changelog page.
const changelog = readFileSync(
  new URL("../CHANGELOG.md", import.meta.url),
  "utf8"
)

// A fingerprint of the clips, on their URLs: filmed again under the same
// names, they get new URLs, so no browser plays the ones it cached.
const clipsDir = new URL("public/assets/clips/", import.meta.url)
const clipsHash = createHash("sha256")
for (const name of readdirSync(clipsDir).sort()) {
  clipsHash.update(name).update(readFileSync(new URL(name, clipsDir)))
}
const clipsVersion = clipsHash.digest("hex").slice(0, 10)

/** Restarts the dev server when the clips change, so their fingerprint
 *  above, read once at start, follows them. */
function clipsWatcher(): Plugin {
  const dir = fileURLToPath(clipsDir)
  return {
    name: "kagi-clips-version",
    configureServer(server) {
      server.watcher.add(dir)
      // Once for a batch: copying the clips in changes every file.
      let timer: ReturnType<typeof setTimeout> | undefined
      const restart = (file: string) => {
        if (!file.startsWith(dir)) return
        clearTimeout(timer)
        timer = setTimeout(() => void server.restart(), 300)
      }
      server.watcher.on("add", restart)
      server.watcher.on("change", restart)
      server.watcher.on("unlink", restart)
    },
  }
}

const config = defineConfig({
  define: {
    __KAGI_VERSION__: JSON.stringify(version),
    __CLIPS_VERSION__: JSON.stringify(clipsVersion),
    __CHANGELOG__: JSON.stringify(changelog),
  },
  resolve: { tsconfigPaths: true },
  // The guide is outside www, so it reads on GitHub too.
  server: { fs: { allow: [".."] } },
  plugins: [
    clipsWatcher(),
    docsPlugin(),
    tailwindcss(),
    // The page is static: prerendered to HTML at build time, served from any host.
    tanstackStart({
      // Every page by name: crawling would take the header's /#engines and
      // the like for pages, and list them in the sitemap.
      prerender: { enabled: true, crawlLinks: false },
      // The engine pages' slugs are ENGINE_PAGES' in src/content.ts.
      pages: [
        "/",
        "/tableplus-alternative",
        "/changelog",
        "/download",
        "/postgresql-client",
        "/redis-gui",
        "/s3-browser",
        "/postgis-viewer",
        "/docs",
        ...DOCS_PAGES.map((page) => `/docs/${page.slug}`),
      ].map((path) => ({ path })),
      sitemap: { enabled: true, host: SITE_URL },
    }),
    viteReact(),
  ],
})

export default config
