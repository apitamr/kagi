import { RELEASES_URL } from "./release"
import { PREVIEW_IMAGE, SITE_URL } from "./site"

/** The page described for search engines as JSON-LD: the app, free, for
 *  three systems. */
export function structuredData(description: string) {
  const data = {
    "@context": "https://schema.org",
    "@graph": [
      {
        "@type": "SoftwareApplication",
        name: "Kagi DB",
        alternateName: "Kagi",
        description,
        url: SITE_URL,
        applicationCategory: "DeveloperApplication",
        operatingSystem: "macOS, Windows, Linux",
        softwareVersion: __KAGI_VERSION__,
        downloadUrl: `${RELEASES_URL}/latest`,
        screenshot: PREVIEW_IMAGE.url,
        offers: { "@type": "Offer", price: "0", priceCurrency: "USD" },
      },
    ],
  }
  // Inside a script tag, "</script>" in an answer would end it early.
  return JSON.stringify(data).replace(/</g, "\\u003c")
}
