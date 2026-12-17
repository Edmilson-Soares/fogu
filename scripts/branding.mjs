// Makes the PNG, ICO and ICNS files of assets/branding/fogu from their SVGs,
// and copies the icons of the VS Code extension into editors/vscode/images.
//
//   scripts/branding.sh            (installs the rasteriser in a temporary folder)
//   node scripts/branding.mjs      (with @resvg/resvg-js importable)
//
// The ICO and ICNS files are written here, with PNG entries, so the output is
// the same on every system.
import { Resvg } from '@resvg/resvg-js'
import { createRequire } from 'node:module'
import { copyFileSync, readFileSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { crc32 } from 'node:zlib'

const root = process.env.FOGU_ROOT ?? join(dirname(fileURLToPath(import.meta.url)), '..')
const brand = join(root, 'assets/branding/fogu')
const vscode = join(root, 'editors/vscode/images')
const resvgVersion = createRequire(import.meta.url)('@resvg/resvg-js/package.json').version
const software = `@resvg/resvg-js ${resvgVersion}, scripts/branding.mjs`

/** The SVG at `file` as a PNG `width` pixels wide, with a tEXt chunk that names the tool. */
function png(file, width) {
  const svg = readFileSync(join(brand, file))
  const out = new Resvg(svg, { fitTo: { mode: 'width', value: width }, font: { loadSystemFonts: false } }).render().asPng()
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
function ico(file, sizes) {
  const images = sizes.map((s) => png(file, s))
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
function rgba(file, size) {
  const svg = readFileSync(join(brand, file))
  const px = Buffer.from(new Resvg(svg, { fitTo: { mode: 'width', value: size } }).render().pixels)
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
function argb(file, size) {
  const px = rgba(file, size)
  const n = size * size
  const channel = (c) => Buffer.from(Array.from({ length: n }, (_, i) => px[i * 4 + c]))
  return Buffer.concat([Buffer.from('ARGB', 'latin1'), ...[3, 0, 1, 2].map((c) => packbits(channel(c)))])
}

/** An ICNS with the entries iconutil writes: ARGB for 16 and 32 px, PNG for the rest. */
function icns(file) {
  const types = [
    ['ic04', 16], ['ic05', 32], ['ic11', 32], ['ic12', 64], ['ic07', 128], ['ic13', 256],
    ['ic08', 256], ['ic14', 512], ['ic09', 512], ['ic10', 1024],
  ]
  const cache = new Map()
  const entries = types.map(([type, size]) => {
    const key = type === 'ic04' || type === 'ic05' ? `argb${size}` : `png${size}`
    if (!cache.has(key)) cache.set(key, key.startsWith('argb') ? argb(file, size) : png(file, size))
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
write('logo/fogu-logo.png', png('logo/fogu-logo.svg', 1240))
write('logo/fogu-logo-light.png', png('logo/fogu-logo-light.svg', 1240))
write('extension/fogu-extension.png', png('extension/fogu-extension.svg', 256))
for (const [name, base] of [['application', 'fogu-app'], ['toolchain', 'fogu-toolchain']]) {
  write(`${name}/${base}.png`, png(`${name}/${base}.svg`, 512))
  write(`${name}/${base}.ico`, ico(`${name}/${base}.svg`, icoSizes))
  write(`${name}/${base}.icns`, icns(`${name}/${base}.svg`))
}

copyFileSync(join(brand, 'extension/fogu-extension.png'), join(vscode, 'icon.png'))
copyFileSync(join(brand, 'file-icons/fogu-json.svg'), join(vscode, 'fogu-json.svg'))
copyFileSync(join(brand, 'file-icons/fogu-lock.svg'), join(vscode, 'fogu-lock.svg'))
console.log(`editors/vscode/images: icon.png, fogu-json.svg, fogu-lock.svg\nmade with ${software}`)
