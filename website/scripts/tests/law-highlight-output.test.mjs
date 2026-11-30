import test from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'

test('the built laws and proofs guide renders sidecar laws and embedded proofs in both themes', () => {
  const guide = fs.readFileSync(new URL('../../docs/docs/laws-and-proofs/index.md', import.meta.url), 'utf8')
  const html = fs.readFileSync(new URL('../../docs/.vitepress/dist/docs/laws-and-proofs/index.html', import.meta.url), 'utf8')
  const lawBlocks = [...html.matchAll(/<div class="language-law [^"]*">[\s\S]*?<\/pre>/g)].map(([block]) => block)
  const meshBlocks = [...html.matchAll(/<div class="language-mesh [^"]*">[\s\S]*?<\/pre>/g)].map(([block]) => block)
  assert.equal(lawBlocks.length, [...guide.matchAll(/^```law$/gm)].length)
  assert.ok(lawBlocks.length >= 7, 'all standalone law examples must be highlighted')
  for (const block of lawBlocks) {
    assert.match(block, /<span style="--shiki-light:[^;]+;--shiki-dark:[^;]+;/, 'law code must have both theme colors')
  }

  // Look for a highlighted keyword span, using the exact light and dark keyword
  // colors defined by the existing Mesh themes rather than merely checking for
  // the presence of a colored punctuation mark or number.
  const keyword = (token) => new RegExp(`<span style="--shiki-light:#B93C0D;--shiki-dark:#FF8F61;[^\"]*">[^<]*\\b${token}\\b`, 'i')
  for (const token of ['law', 'logic', 'theorem', 'proof', 'inductive', 'exists', 'induction', 'cases', 'refl', 'exact', 'witness', 'rewrite', 'change']) {
    assert.ok(lawBlocks.some((block) => keyword(token).test(block)), `missing law highlighting for ${token}`)
  }
  for (const token of ['logic', 'theorem', 'proof', 'induction', 'refl', 'exact']) {
    assert.ok(meshBlocks.some((block) => keyword(token).test(block)), `missing embedded proof highlighting for ${token}`)
  }
})
