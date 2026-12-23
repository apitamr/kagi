import type { QueryClient } from "@tanstack/react-query"
import { QueryClientProvider } from "@tanstack/react-query"
import {
  HeadContent,
  Scripts,
  createRootRouteWithContext,
} from "@tanstack/react-router"
import { Analytics } from "@vercel/analytics/react"

import { PREVIEW_IMAGE } from "@/lib/site"
import appCss from "../styles.css?url"

export const Route = createRootRouteWithContext<{ queryClient: QueryClient }>()(
  {
    // What every page shares; each route adds its own title, description
    // and address through `pageHead`.
    head: () => ({
      meta: [
        { charSet: "utf-8" },
        { name: "viewport", content: "width=device-width, initial-scale=1" },
        { name: "theme-color", content: "#070708" },
        { property: "og:type", content: "website" },
        { property: "og:site_name", content: "Kagi DB" },
        { property: "og:image", content: PREVIEW_IMAGE.url },
        { property: "og:image:width", content: String(PREVIEW_IMAGE.width) },
        { property: "og:image:height", content: String(PREVIEW_IMAGE.height) },
        { property: "og:image:alt", content: PREVIEW_IMAGE.alt },
        { name: "twitter:card", content: "summary_large_image" },
      ],
      links: [
        { rel: "stylesheet", href: appCss },
        { rel: "icon", href: "/favicon.ico", sizes: "48x48" },
        { rel: "icon", href: "/assets/kagi-small.svg", type: "image/svg+xml" },
        { rel: "apple-touch-icon", href: "/assets/apple-touch-icon.png" },
      ],
    }),
    notFoundComponent: () => (
      <main className="wrap py-24">
        <h1 className="topic">Fetched nothing.</h1>
        <p className="mt-4 text-lg text-mute">
          There is no page at this address.{" "}
          <a href="/" className="textlink">
            Back to Kagi DB
          </a>
          .
        </p>
      </main>
    ),
    shellComponent: RootDocument,
  }
)

function RootDocument({ children }: { children: React.ReactNode }) {
  const { queryClient } = Route.useRouteContext()

  return (
    <html lang="en">
      <head>
        <HeadContent />
      </head>
      <body>
        <QueryClientProvider client={queryClient}>
          {children}
        </QueryClientProvider>
        <Scripts />
        {/* Page views only, without cookies: the privacy section says so. */}
        <Analytics />
      </body>
    </html>
  )
}
