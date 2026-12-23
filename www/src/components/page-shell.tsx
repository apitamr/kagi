import { newTabIfExternal } from "@/lib/links"
import { REPO_URL, SPONSOR_URL } from "@/lib/release"
import { cn } from "@/lib/utils"
import { LinkButton } from "./link-button"

// From the root, so they lead back to the home page from any other.
const NAV = [
  { href: "/#features", label: "Features" },
  { href: "/#engines", label: "Engines" },
  { href: "/docs", label: "Docs" },
  { href: "/changelog", label: "Changelog" },
  { href: REPO_URL, label: "GitHub" },
]

const FOOTER = [
  { href: "/docs", label: "Docs" },
  { href: "/changelog", label: "Changelog" },
  { href: "/#privacy", label: "Privacy" },
  { href: REPO_URL, label: "GitHub" },
  { href: `${REPO_URL}/issues`, label: "Report a bug" },
  { href: SPONSOR_URL, label: "Sponsor" },
]

/** Every page's header and footer. */
export function PageShell({ children }: { children: React.ReactNode }) {
  return (
    <>
      <a
        href="#main"
        className="sr-only focus:not-sr-only focus:absolute focus:z-50 focus:bg-raised focus:p-3"
      >
        Skip to the page
      </a>
      <header className="sticky top-0 z-40 bg-stage/92 backdrop-blur-sm">
        <div className="wrap flex h-20 items-center gap-7">
          <a
            href="/"
            className="mr-auto flex items-center gap-2.75 text-lg font-[650] tracking-[-0.02em]"
          >
            <img src="/assets/kagi.svg" alt="" className="size-8" />
            Kagi DB
          </a>
          <nav aria-label="Site" className="flex items-center gap-7">
            {NAV.map((item) => (
              <a
                key={item.href}
                href={item.href}
                {...newTabIfExternal(item.href)}
                className={cn(
                  "text-[0.9375rem] text-mute transition-colors hover:text-ink",
                  // A phone has room for one; the footer holds the rest.
                  item.href !== "/docs" && "max-md:hidden"
                )}
              >
                {item.label}
              </a>
            ))}
          </nav>
          <LinkButton href="/download" className="h-11 px-4.5 text-[0.9375rem]">
            Download
          </LinkButton>
        </div>
      </header>
      <main id="main">{children}</main>
      <footer className="border-t">
        <div className="wrap flex flex-col gap-8 py-10 text-[0.9375rem] md:py-12">
          <div className="flex flex-col justify-between gap-x-12 gap-y-6 lg:flex-row lg:items-center">
            <a
              href="/"
              className="flex items-center gap-2.75 self-start text-lg font-[650] tracking-[-0.02em]"
            >
              <img src="/assets/kagi.svg" alt="" className="size-8" />
              Kagi DB
            </a>
            <nav aria-label="Footer">
              <ul className="grid grid-cols-2 gap-x-7 gap-y-3 sm:flex sm:flex-wrap">
                {FOOTER.map((link) => (
                  <li key={link.href}>
                    <a
                      href={link.href}
                      {...newTabIfExternal(link.href)}
                      className="text-mute transition-colors hover:text-ink"
                    >
                      {link.label}
                    </a>
                  </li>
                ))}
              </ul>
            </nav>
          </div>
          <div className="flex flex-col justify-between gap-x-12 gap-y-1.5 text-sm text-resting sm:flex-row">
            <p>Free and open source, under MIT or Apache 2.0.</p>
            <p>Not affiliated with Kagi Search.</p>
          </div>
        </div>
      </footer>
    </>
  )
}
