"""How the .dmg's window looks, for dmgbuild (see scripts/dmg.sh)."""
import os

app = defines["app"]  # noqa: F821, dmgbuild passes it in
here = defines["here"]  # noqa: F821

files = [app]
symlinks = {"Applications": "/Applications"}
icon = os.path.join(app, "Contents/Resources/AppIcon.icns")
# No hide_extensions: it marks the app with Finder info, which breaks its signature.
format = "UDZO"

# dmgbuild adds dmg-background@2x.png by itself.
background = os.path.join(here, "dmg-background.png")
window_rect = ((200, 200), (660, 420))
icon_size = 128
text_size = 13
icon_locations = {"Kagi.app": (165, 180), "Applications": (495, 180)}
