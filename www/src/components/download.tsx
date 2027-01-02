import { Download } from "lucide-react"
import { useState } from "react"

import { CommandLine } from "@/components/command-line"
import { LinkButton } from "@/components/link-button"
import { AppleIcon, LinuxIcon, WindowsIcon } from "@/components/os-icons"
import { NEW_TAB } from "@/lib/links"
import { useOs } from "@/lib/platform"
import type { Os } from "@/lib/platform"
import { RELEASES_URL, SPONSOR_URL } from "@/lib/release"
import type { AssetKind, Release } from "@/lib/release"
import { SITE_URL } from "@/lib/site"
import { useRelease } from "@/lib/use-release"
import { cn } from "@/lib/utils"

/** The file to download, where a system has just one. */
const ONE_FILE: Record<"mac" | "windows", AssetKind> = {
  mac: "dmg",
  windows: "msi",
}

const PACKAGES_URL = "https://apitamr.github.io/kagi"

const PLATFORMS: Array<{
  os: Os
  name: string
  icon: (props: React.ComponentProps<"svg">) => React.JSX.Element
}> = [
  { os: "mac", name: "macOS", icon: AppleIcon },
  { os: "windows", name: "Windows", icon: WindowsIcon },
  { os: "linux", name: "Linux", icon: LinuxIcon },
]

type Cpu = "x86_64" | "arm64"

/** A way to put Kagi on Linux, as the packages page lists them. */
type Method = {
  id: string
  name: string
  note: string
  /** The file to download, by processor, when the way starts with one. */
  file?: { label: string; kinds: Record<Cpu, AssetKind> }
  /** What to run, given the file's name when there is one. */
  command?: (file: string) => string
  /** The processors it is built for, when not both. */
  only?: Cpu
}

const METHODS: Array<Method> = [
  {
    id: "deb",
    name: "Ubuntu & Debian",
    note: "It adds Kagi's APT repository, so Software Updater brings each new version.",
    file: { label: ".deb", kinds: { x86_64: "deb", arm64: "debArm" } },
    command: (file) => `sudo apt install ./${file}`,
  },
  {
    id: "arch",
    name: "Arch & Omarchy",
    note: "It adds the [kagi] repository to pacman; pacman -Syu keeps it up to date.",
    command: () => `curl -fsSL ${PACKAGES_URL}/arch/setup.sh | sh`,
    only: "x86_64",
  },
  {
    id: "flatpak",
    name: "Flatpak",
    note: "Any distribution. flatpak update and your software centre update it.",
    command: () => `flatpak install --user ${PACKAGES_URL}/kagi.flatpakref`,
  },
  {
    id: "snap",
    name: "Snap",
    note: "From the Snap Store, which keeps it up to date.",
    command: () => "sudo snap install kagi",
  },
  {
    id: "appimage",
    name: "AppImage",
    note: "One file that runs anywhere and updates itself.",
    file: {
      label: "AppImage",
      kinds: { x86_64: "appimage", arm64: "appimageArm" },
    },
    command: (file) => `chmod +x ${file} && ./${file}`,
  },
  {
    id: "tar",
    name: "Tarball",
    note: "The app with its icon and desktop entry, to unpack where you like.",
    file: { label: ".tar.gz", kinds: { x86_64: "tar", arm64: "tarArm" } },
  },
]

/** What to do after a download, on the systems with one file. */
const AFTER: Record<
  "mac" | "windows",
  {
    note: string
    label: string
    steps: Array<string>
    /** Commands that each do the download and the steps. */
    commands?: Array<string>
  }
> = {
  mac: {
    note: "For Macs with Apple silicon",
    label: ".dmg",
    steps: [
      "Open the disk image and drag Kagi onto Applications.",
      "Open Kagi, and choose Open when macOS asks about an app from the internet.",
      "From then on, Kagi updates itself.",
    ],
    commands: [
      "brew install --cask apitamr/tap/kagi-db",
      `curl -fsSL ${SITE_URL}/install.sh | sh`,
    ],
  },
  windows: {
    note: "For Windows on x64",
    label: ".msi",
    steps: [
      "Run the installer.",
      "It isn't signed yet, so Windows may warn you. Choose More info, then Run anyway.",
      "From then on, Kagi updates itself.",
    ],
  },
}

export function DownloadSection() {
  const os = useOs()
  const release = useRelease()
  const [picked, setPicked] = useState<Os | null>(null)
  const current = picked ?? os ?? "mac"

  return (
    <section className="wrap grid items-start gap-x-20 gap-y-14 py-16 md:py-22 lg:grid-cols-2">
      <div>
        <img
          src="/assets/kagi.svg"
          alt="Kagi the corgi"
          className="size-36 md:size-64"
        />
        <h1 className="mt-7 topic">Bring it home.</h1>
        <p className="mt-6 text-lg text-mute md:text-xl">
          Version {release.version}. Free, with nothing to sign up for.
        </p>
      </div>

      <div className="min-w-0">
        <div
          role="tablist"
          aria-label="Your system"
          className="inline-flex gap-1 rounded-[0.9375rem] border bg-raised p-1.25"
          onKeyDown={(e) => {
            const step = { ArrowRight: 1, ArrowLeft: -1 }[e.key]
            if (!step) return
            e.preventDefault()
            const at = PLATFORMS.findIndex((p) => p.os === current)
            const next = (at + step + PLATFORMS.length) % PLATFORMS.length
            setPicked(PLATFORMS[next].os)
            e.currentTarget.querySelectorAll("button")[next].focus()
          }}
        >
          {PLATFORMS.map(({ os: id, name, icon: Icon }) => (
            <button
              key={id}
              type="button"
              role="tab"
              id={`platform-${id}`}
              aria-selected={id === current}
              aria-controls="platform-panel"
              tabIndex={id === current ? 0 : -1}
              onClick={() => setPicked(id)}
              className={cn(
                "flex h-12 items-center gap-2 rounded-[0.625rem] px-3.5 font-semibold transition-colors sm:px-5",
                id === current
                  ? "bg-ink text-stage"
                  : "text-mute hover:text-ink"
              )}
            >
              <Icon className="size-4 max-sm:hidden" />
              {name}
            </button>
          ))}
        </div>
        <div
          role="tabpanel"
          id="platform-panel"
          aria-labelledby={`platform-${current}`}
          className="min-h-96 pt-8"
        >
          {current === "linux" ? (
            <Linux release={release} />
          ) : (
            <OneFile os={current} release={release} />
          )}
        </div>
        <div className="flex flex-wrap items-center gap-x-8 gap-y-3 border-t pt-6 text-mute">
          <a href="/docs/install" className="textlink">
            Install guide
          </a>
          <a href={`${RELEASES_URL}/latest`} {...NEW_TAB} className="textlink">
            All files and checksums
          </a>
          <a href={SPONSOR_URL} {...NEW_TAB} className="textlink">
            Sponsor the certificates that end the warnings
          </a>
        </div>
      </div>
    </section>
  )
}

function OneFile({ os, release }: { os: "mac" | "windows"; release: Release }) {
  const { note, label, steps, commands } = AFTER[os]
  return (
    <>
      <FileButton release={release} kind={ONE_FILE[os]} label={label} />
      <p className="mt-3.5 text-mute">{note}</p>
      <ol className="mt-8 border-b">
        {steps.map((step) => (
          <li key={step} className="border-t py-4.5 text-[1.0625rem]">
            {step}
          </li>
        ))}
      </ol>
      {commands && (
        <div className="my-7 grid gap-3">
          <p className="text-mute">
            Or skip these steps: run one of these in Terminal, with Homebrew or
            without.
          </p>
          {commands.map((command) => (
            <CommandLine key={command} command={command} />
          ))}
        </div>
      )}
    </>
  )
}

function Linux({ release }: { release: Release }) {
  const [methodId, setMethodId] = useState(METHODS[0].id)
  const [cpu, setCpu] = useState<Cpu>("x86_64")
  const method = METHODS.find((m) => m.id === methodId) ?? METHODS[0]
  const kind = method.file?.kinds[cpu]
  const fileName = kind ? fileNameOf(release.assets[kind]) : ""

  return (
    <>
      <Choice
        label="How to install"
        options={METHODS.map((m) => [m.id, m.name])}
        value={method.id}
        onPick={setMethodId}
      />
      <p className="mt-6 text-lg text-mute">
        {method.note}
        {method.only && ` For ${method.only} only.`}
      </p>
      {method.file && kind && (
        <div className="mt-6 flex flex-wrap items-center gap-4">
          <FileButton release={release} kind={kind} label={method.file.label} />
          <Choice
            label="Processor"
            options={[
              ["x86_64", "x86_64"],
              ["arm64", "ARM64"],
            ]}
            value={cpu}
            onPick={(id) => setCpu(id as Cpu)}
          />
        </div>
      )}
      {method.command && (
        <div className="my-6">
          <CommandLine command={method.command(fileName)} />
        </div>
      )}
    </>
  )
}

function Choice({
  label,
  options,
  value,
  onPick,
}: {
  label: string
  options: Array<[id: string, name: string]>
  value: string
  onPick: (id: string) => void
}) {
  return (
    <fieldset className="flex flex-wrap gap-2">
      <legend className="sr-only">{label}</legend>
      {options.map(([id, name]) => (
        <label
          key={id}
          className="cursor-pointer rounded-lg border px-3.5 py-2 font-medium text-mute transition-colors hover:text-ink has-checked:border-ink has-checked:text-ink has-focus-visible:outline-3 has-focus-visible:outline-focus"
        >
          <input
            type="radio"
            name={label}
            checked={id === value}
            onChange={() => onPick(id)}
            className="sr-only"
          />
          {name}
        </label>
      ))}
    </fieldset>
  )
}

function FileButton({
  release,
  kind,
  label,
}: {
  release: Release
  kind: AssetKind
  label: string
}) {
  const size = release.sizes[kind]
  return (
    <LinkButton href={release.assets[kind]} className="h-15 px-7.5 text-lg">
      <Download aria-hidden className="size-5" />
      Download {label}
      {size !== undefined && (
        <span className="font-normal">{Math.round(size / 1_000_000)} MB</span>
      )}
    </LinkButton>
  )
}

/** A download link's file name, the last part of its URL. */
function fileNameOf(url: string) {
  return url.slice(url.lastIndexOf("/") + 1)
}
