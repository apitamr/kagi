import { useEffect, useState } from "react"

/** Whether the element is at least partly on screen. */
export function useInView(ref: React.RefObject<Element | null>): boolean {
  const [inView, setInView] = useState(false)

  useEffect(() => {
    const element = ref.current
    if (!element) return
    const observer = new IntersectionObserver(([entry]) =>
      setInView(entry.isIntersecting)
    )
    observer.observe(element)
    return () => observer.disconnect()
  }, [ref])

  return inView
}
