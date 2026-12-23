import { createFileRoute } from "@tanstack/react-router"

import { DownloadSection } from "@/components/download"
import { PageShell } from "@/components/page-shell"
import { pageHead } from "@/lib/page-head"

export const Route = createFileRoute("/download")({
  head: () =>
    pageHead({
      path: "/download",
      title: "Download Kagi DB for macOS, Windows and Linux",
      description:
        "Kagi DB for Macs with Apple silicon, Windows on x64, and Linux as a .deb, Flatpak, Snap, AppImage or from pacman. Free, with nothing to sign up for.",
    }),
  component: () => (
    <PageShell>
      <DownloadSection />
    </PageShell>
  ),
})
