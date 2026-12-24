// Imports nothing: vite.config.ts reads it for the sitemap.

/** Where the page is served: its canonical address, and the base of every
 *  absolute link a crawler or a link preview needs (the sitemap's too).
 *  `public/robots.txt`, `public/install.sh` and `scripts/social_preview.sh` name it as well. */
export const SITE_URL = "https://kagidb.com"

/** The link preview card, `make www`'s render of the social card. */
export const PREVIEW_IMAGE = {
  url: `${SITE_URL}/assets/og.png`,
  width: 1280,
  height: 640,
  alt: "Kagi DB, a fast, lightweight database client: its corgi icon among the logos of the databases it opens.",
}
