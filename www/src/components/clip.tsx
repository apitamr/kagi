import { useEffect, useRef } from "react"

import type { ClipName } from "@/content"
import { useInView } from "@/lib/use-in-view"
import { useReducedMotion } from "@/lib/use-reduced-motion"
import { cn } from "@/lib/utils"

/** The app filmed in use, playing while it is on screen; its last picture for visitors who prefer less motion. */
export function Clip({
  name,
  alt,
  className,
}: {
  name: ClipName
  alt: string
  className?: string
}) {
  const video = useRef<HTMLVideoElement>(null)
  const playing = useInView(video)
  const still = useReducedMotion()

  useEffect(() => {
    const element = video.current
    if (!element) return
    if (playing && !still) {
      element.currentTime = 0
      element.play().catch(() => {})
    } else {
      element.pause()
    }
  }, [playing, still])

  const url = (type: string) =>
    `/assets/clips/${name}.${type}?v=${__CLIPS_VERSION__}`
  return (
    <video
      ref={video}
      src={url("mp4")}
      poster={url("webp")}
      aria-label={alt}
      width={1600}
      height={1040}
      muted
      loop
      playsInline
      preload="none"
      className={cn(
        "aspect-[1600/1040] w-full rounded-[0.875rem] bg-window object-cover ring-1 ring-[#34363d]",
        className
      )}
    />
  )
}
