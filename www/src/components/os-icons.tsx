// Platform marks: Simple Icons' (CC0) where it has them; it carries no
// Windows logo, so that one is drawn here.

import { siApple, siLinux } from "simple-icons"

type IconProps = React.ComponentProps<"svg">

function simple(path: string) {
  return function SimpleIcon(props: IconProps) {
    return (
      <svg viewBox="0 0 24 24" fill="currentColor" aria-hidden {...props}>
        <path d={path} />
      </svg>
    )
  }
}

export const AppleIcon = simple(siApple.path)
export const LinuxIcon = simple(siLinux.path)
export const WindowsIcon = simple(
  "M0 3.4 9.8 2v9.4H0Zm10.9-1.6L24 0v11.3H10.9ZM0 12.6h9.8V22L0 20.6Zm10.9 0H24V24l-13.1-1.8Z"
)
