# Dino Web brand assets

These files are for the artwork and theme work on issues #413 and #414.

The GitHub file APIs available here only accept text, so the PNGs and the ICO are stored as base64 (`.png.b64`, `.ico.b64`). They are not already-decoded image files.

To restore the real binaries in this folder:

```sh
python3 brand/decode.py
```

That writes the `.png` / `.ico` files next to the `.b64` copies. Expected sizes after decoding:

| File | Bytes | Use |
|---|---:|---|
| `master-1024.png` | 1184320 | In-app logo / source (transparent corners) |
| `apple-touch-icon.png` | 49671 | iOS home-screen icon, 180×180, full-bleed |
| `icon-192.png` | 55434 | PWA / notification icon, 192×192 |
| `icon-512.png` | 325536 | PWA icon, 512×512 |
| `maskable-512.png` | 219778 | PWA maskable icon (dino in 80% safe zone) |
| `favicon-16.png` | 790 | Favicon, head crop |
| `favicon-32.png` | 2403 | Favicon, head crop |
| `favicon-48.png` | 4602 | Favicon, head crop |
| `favicon.ico` | 15086 | Favicon ICO (16, 32, 48) |
| `og-image-1200x630.png` | 439036 | Open Graph / Twitter image |
| `preview.png` | 367529 | Contact sheet |
| `theme-preview.png` | 133018 | Palette and sample UI |

Text files already in place: `palette.json`, `contrast-report.txt`.
