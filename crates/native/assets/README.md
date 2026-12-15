# DeviceSteer app icon

The [editable SVG](icon.svg) uses two folded surfaces to form a D around a transparent center. The rounded silhouette and 48-unit grid follow [Microsoft's Windows icon guidance](https://learn.microsoft.com/en-us/windows/apps/design/iconography/app-icon-design). The ten transparent PNGs cover Microsoft's [minimum Win32 set](https://learn.microsoft.com/en-us/windows/apps/design/iconography/app-icon-construction) and intermediate scaling factors. The build packs them into ICO resource 101. The 64 px image doubles as an in-app brand asset.

## Re-export after a design change

Use [Inkscape](https://inkscape.org/about/features/) to edit the Bézier paths and gradients. The master uses standard SVG, so [Illustrator](https://www.adobe.com/products/illustrator.html) can open it too. Exports used [Inkscape 1.4](https://inkscape.org/doc/inkscape-man.html) and [ImageMagick 7.1](https://imagemagick.org/command-line-options/#filter). Neither is needed to build or run the app.

Run from this directory in Bash.

```bash
master=$(mktemp --suffix=.png)
inkscape icon.svg -w 2048 -o "$master"
for n in 16 20 24 32 40 48 64 96 128 256; do
  magick "$master" -filter Lanczos2 -resize "${n}x${n}" -strip "PNG32:icon-$n.png"
done
unlink "$master"
```

Review the actual 16 px and 24 px icons on light and dark backgrounds. Across the ten exports, at least 54% of fully opaque pixels reached 3:1 contrast on white and at least 75% on `#202020`, using sRGB relative luminance.
