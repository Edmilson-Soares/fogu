// Makes the PNG, ICO and ICNS files of assets/branding/fogu from their SVGs,
// and copies the icons of the VS Code extension into editors/vscode/images.
//
//   scripts/branding.sh            (installs the rasteriser in a temporary folder)
//   node scripts/branding.mjs      (with @resvg/resvg-js importable)
//
// Needs Node 22.2 or later (zlib.crc32). The ICO and ICNS files are written
// here, so the output is the same on every system. An icon may have a
// `-small.svg` drawing, used for 16 to 32 px. The ICNS has the margin of the
// macOS icon grid (the square is 824 of 1024 px); the PNG and ICO keep the
// fuller square (480 of 512) that Windows and Linux icons use.
import { Resvg } from '@resvg/resvg-js'
import { createRequire } from 'node:module'
import { copyFileSync, existsSync, readFileSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { crc32 } from 'node:zlib'

const root = process.env.FOGU_ROOT ?? join(dirname(fileURLToPath(import.meta.url)), '..')
const brand = join(root, 'assets/branding/fogu')
const vscode = join(root, 'editors/vscode/images')
const resvgVersion = createRequire(import.meta.url)('@resvg/resvg-js/package.json').version
const software = `@resvg/resvg-js ${resvgVersion}, scripts/branding.mjs`

/** The icon `base` for `size` px: its small drawing up to 32 px, if it has one; on the macOS grid if `macos`. */
function source(base, size, macos = false) {
  const small = `${base}-small.svg`
  let svg = readFileSync(join(brand, size <= 32 && existsSync(join(brand, small)) ? small : `${base}.svg`), 'utf8')
  // the 480 px square of the 512 px canvas becomes 824 of 1024
  if (macos) svg = svg.replace('viewBox="0 0 512 512"', 'viewBox="-42.3 -42.3 596.6 596.6"')
  return svg
}

const render = (svg, width) => new Resvg(svg, { fitTo: { mode: 'width', value: width }, font: { loadSystemFonts: false } }).render()

/** An SVG (a file of assets/branding/fogu, or the text of one) as a PNG `width` pixels wide, with a tEXt chunk that names the tool. */
function png(file, width) {
  const svg = file.startsWith('<') ? file : readFileSync(join(brand, file))
  const out = render(svg, width).asPng()
  // The signature (8 bytes) and IHDR (25 bytes) come first.
  const text = Buffer.from(`Software\0${software}`, 'latin1')
  const chunk = Buffer.alloc(12 + text.length)
  chunk.writeUInt32BE(text.length, 0)
  chunk.write('tEXt', 4, 'latin1')
  text.copy(chunk, 8)
  chunk.writeUInt32BE(crc32(chunk.subarray(4, 8 + text.length)), 8 + text.length)
  return Buffer.concat([out.subarray(0, 33), chunk, out.subarray(33)])
}

/** An ICO with one PNG entry per size (valid since Windows Vista). */
function ico(base, sizes) {
  const images = sizes.map((s) => png(source(base, s), s))
  const head = Buffer.alloc(6 + 16 * sizes.length)
  head.writeUInt16LE(0, 0)
  head.writeUInt16LE(1, 2)
  head.writeUInt16LE(sizes.length, 4)
  let offset = head.length
  sizes.forEach((s, i) => {
    const e = 6 + 16 * i
    head.writeUInt8(s >= 256 ? 0 : s, e)
    head.writeUInt8(s >= 256 ? 0 : s, e + 1)
    head.writeUInt16LE(1, e + 4) // planes
    head.writeUInt16LE(32, e + 6) // bits per pixel
    head.writeUInt32LE(images[i].length, e + 8)
    head.writeUInt32LE(offset, e + 12)
    offset += images[i].length
  })
  return Buffer.concat([head, ...images])
}

/** The SVG at `file` as `size`×`size` straight-alpha RGBA pixels. */
function rgba(svg, size) {
  const px = Buffer.from(render(svg, size).pixels)
  for (let i = 0; i < px.length; i += 4) {
    const a = px[i + 3]
    if (a > 0 && a < 255) for (let c = 0; c < 3; c++) px[i + c] = Math.min(255, Math.round((px[i + c] * 255) / a))
  }
  return px
}

/** One channel of an ICNS ARGB image, compressed as icns does: 0..127 = n+1 bytes follow; 128..255 = the next byte n-125 times. */
function packbits(bytes) {
  const out = []
  let i = 0
  while (i < bytes.length) {
    let run = 1
    while (i + run < bytes.length && run < 130 && bytes[i + run] === bytes[i]) run++
    if (run >= 3) {
      out.push(run + 125, bytes[i])
      i += run
      continue
    }
    const start = i
    while (i < bytes.length && i - start < 128) {
      if (i + 2 < bytes.length && bytes[i] === bytes[i + 1] && bytes[i] === bytes[i + 2]) break
      i++
    }
    out.push(i - start - 1, ...bytes.subarray(start, i))
  }
  return Buffer.from(out)
}

/** The ARGB image of the ic04 (16 px) and ic05 (32 px) entries: "ARGB", then each channel compressed. */
function argb(svg, size) {
  const px = rgba(svg, size)
  const n = size * size
  const channel = (c) => Buffer.from(Array.from({ length: n }, (_, i) => px[i * 4 + c]))
  return Buffer.concat([Buffer.from('ARGB', 'latin1'), ...[3, 0, 1, 2].map((c) => packbits(channel(c)))])
}

/** An ICNS with the entries iconutil writes: ARGB for 16 and 32 px, PNG for the rest. */
function icns(base) {
  const types = [
    ['ic04', 16], ['ic05', 32], ['ic11', 32], ['ic12', 64], ['ic07', 128], ['ic13', 256],
    ['ic08', 256], ['ic14', 512], ['ic09', 512], ['ic10', 1024],
  ]
  const cache = new Map()
  const entries = types.map(([type, size]) => {
    const key = type === 'ic04' || type === 'ic05' ? `argb${size}` : `png${size}`
    if (!cache.has(key)) cache.set(key, key.startsWith('argb') ? argb(source(base, size, true), size) : png(source(base, size, true), size))
    const data = cache.get(key)
    const head = Buffer.alloc(8)
    head.write(type, 0, 'latin1')
    head.writeUInt32BE(8 + data.length, 4)
    return Buffer.concat([head, data])
  })
  const body = Buffer.concat(entries)
  const head = Buffer.alloc(8)
  head.write('icns', 0, 'latin1')
  head.writeUInt32BE(8 + body.length, 4)
  return Buffer.concat([head, body])
}

const write = (file, data) => {
  writeFileSync(join(brand, file), data)
  console.log(`${file} (${data.length} bytes)`)
}

const icoSizes = [16, 24, 32, 48, 64, 128, 256]
for (const name of ['fogu-logo', 'fogu-logo-light', 'fogu-logo-horizontal', 'fogu-logo-horizontal-light', 'fogu-mark']) {
  write(`logo/${name}.png`, png(`logo/${name}.svg`, name.includes('horizontal') ? 1600 : 1024))
}
write('extension/fogu-extension.png', png('extension/fogu-extension.svg', 256))
for (const [name, base] of [['application', 'fogu-app'], ['toolchain', 'fogu-toolchain']]) {
  write(`${name}/${base}.png`, png(`${name}/${base}.svg`, 512))
  write(`${name}/${base}.ico`, ico(`${name}/${base}`, icoSizes))
  write(`${name}/${base}.icns`, icns(`${name}/${base}`))
}

copyFileSync(join(brand, 'extension/fogu-extension.png'), join(vscode, 'icon.png'))
for (const name of ['fogu-fg', 'fogu-test', 'fogu-json', 'fogu-lock']) copyFileSync(join(brand, `file-icons/${name}.svg`), join(vscode, `${name === 'fogu-fg' ? 'file' : name}.svg`))
console.log(`editors/vscode/images: icon.png, file.svg, fogu-test.svg, fogu-json.svg, fogu-lock.svg\nmade with ${software}`)
