# GhostLink branding assets

Optimized, repository-ready copies of the owner-provided GhostLink logo artwork.
All files are transparent RGBA WebP images with metadata stripped; the original
source PNGs are kept outside the repository and are not tracked.

| Output file | Source PNG | Dimensions | Optimization | Usage |
| --- | --- | --- | --- | --- |
| `ghostlink-logo-vertical.webp` | `Глянцевый киберпризрак GhostLink.png` | 1024×1536 | Pillow WebP, quality 85, method 6, `alpha_quality=100`, metadata stripped | Vertical poster lockup with wordmark |
| `ghostlink-logo-horizontal.webp` | `Глянцевый логотип GhostLink с призраком.png` | 1600×560 | LANCZOS resize from 2120×742, quality 85, method 6, `alpha_quality=100`, metadata stripped | README headers and horizontal banners |
| `ghostlink-icon.webp` | `Неоновый призрак с орбитальным кольцом.png` | 512×512 | LANCZOS resize from 1254×1254, quality 88, method 6, `alpha_quality=100`, metadata stripped | Avatars, icons, and small marks |

## Notes

- The vertical and horizontal logos share the same quality settings; the icon
  uses a slightly higher quality to keep the neon ring and eyes crisp at small
  sizes.
- The horizontal logo is the primary choice for README headers; the square
  icon works best for avatars and compact branding.
- Alpha transparency is preserved, including fully transparent corners.
- Only the optimized WebP files are committed; do not add raw source PNGs to
  the repository.
