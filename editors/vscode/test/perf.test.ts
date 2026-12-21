// Completion without a dot on a big file: in a process of its own, so that the first call is a cold one. The
// time is that of the CPU of this process, so that a busy machine does not make it fail.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import * as types from '../src/types.ts'

const cpu = () => {
  const u = process.cpuUsage()
  return (u.user + u.system) / 1000
}

test('completion without a dot is fast on a big file, also the first time', () => {
  // 10k lines, 400 locals each made from the one before
  let body = ''
  for (let i = 0; i < 400; i++) body += `  let v${i} = v${Math.max(0, i - 1)}.next()\n`
  let head = ''
  for (let f = 0; f < 24; f++) head += `fn f${f}() {\n${body}}\n`
  // a new text each time, as when typing; the worst of them
  const times: number[] = []
  for (const typed of ['v', 'va', 'val', 'valu']) {
    const text = `${head}fn main() {\n${body}  ${typed}\n}\n`
    assert.ok(text.split('\n').length > 10_000)
    const at = text.lastIndexOf('\n}\n')
    const w: types.World = { file: '/x/main.fg', text, info: { types: [], modules: [] }, standard: {}, read: () => undefined }
    const start = cpu()
    const locals = types.localsAt(w, at)
    // and the type of the first item that is shown, as resolveCompletionItem asks for it
    types.typeAt(w, locals[0]!.name, at)
    times.push(cpu() - start)
    assert.equal(locals[0]!.name, 'v399')
    assert.ok(locals.length > 0)
  }
  assert.ok(Math.max(...times) < 100, times.map((t) => t.toFixed(1)).join(', ') + ' ms')
})

test('completion without a dot is fast in one function of 10k lines, without types', () => {
  let body = ''
  for (let i = 0; i < 10_000; i++) body += `  let v${i} = v${Math.max(0, i - 1)}.next()\n`
  const times: number[] = []
  for (const typed of ['v', 'va', 'val', 'valu']) {
    const text = `fn main() {\n${body}  ${typed}\n}\n`
    const at = text.lastIndexOf('\n}\n')
    const w: types.World = { file: '/x/main.fg', text, info: { types: [], modules: [] }, standard: {}, read: () => undefined }
    const start = cpu()
    const locals = types.localsAt(w, at)
    types.typeAt(w, locals[0]!.name, at)
    times.push(cpu() - start)
    // the closest, up to the limit
    assert.equal(locals[0]!.name, 'v9999')
    assert.equal(locals.length, 500)
  }
  assert.ok(Math.max(...times) < 100, times.map((t) => t.toFixed(1)).join(', ') + ' ms')
})
