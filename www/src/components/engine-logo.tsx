/** An engine's logo, as drawn for a dark background. */
export function EngineLogo({
  name,
  className,
}: {
  name: string
  className?: string
}) {
  return (
    <img
      src={`/assets/engines/${name}-dark.svg`}
      alt=""
      className={className}
    />
  )
}
