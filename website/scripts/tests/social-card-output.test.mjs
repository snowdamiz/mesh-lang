import test from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const website = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..')
const read = (file) => fs.readFileSync(path.join(website, file), 'utf8')
const config = read('docs/.vitepress/config.mts')
const guide = read('docs/docs/laws-and-proofs/index.md')
const [, defaultImage] = config.match(/const SOCIAL_IMAGE_PATH = '(\/[^']+\.png)'/)
const [, guideImage] = guide.match(/^socialImage: (\/\S+\.png)$/m)
const [, site] = config.match(/const SITE_URL = '([^']+)'/)

function attributes(tag) {
  return Object.fromEntries([...tag.matchAll(/\s([\w:-]+)=(?:"([^"]*)"|'([^']*)'|([^\s>]+))/g)]
    .map(([, key, double, single, bare]) => [key, double ?? single ?? bare]))
}

for (const [page, imagePath, alt] of [
  ['index.html', defaultImage, /Typed actors/],
  ['docs/tooling/index.html', defaultImage, /Typed actors/],
  ['docs/laws-and-proofs/index.html', guideImage, /Laws and proofs/],
]) {
  test(`${page} advertises its own social card exactly once`, () => {
    const html = read(`docs/.vitepress/dist/${page}`)
    const metas = [...html.matchAll(/<meta\b[^>]*>/g)].map(([tag]) => attributes(tag))
    const links = [...html.matchAll(/<link\b[^>]*>/g)].map(([tag]) => attributes(tag))
    const imageUrl = `${site}${imagePath}`
    const values = (key) => metas.filter((meta) => (meta.property ?? meta.name) === key).map((meta) => meta.content)

    for (const key of ['og:image', 'og:image:url', 'og:image:secure_url', 'twitter:image', 'twitter:image:src']) {
      assert.deepEqual(values(key), [imageUrl], key)
    }
    assert.deepEqual(values('og:image:type'), ['image/png'])
    assert.deepEqual(values('og:image:width'), ['1200'])
    assert.deepEqual(values('og:image:height'), ['630'])
    assert.deepEqual(values('twitter:card'), ['summary_large_image'])
    for (const key of ['og:image:alt', 'twitter:image:alt']) {
      assert.equal(values(key).length, 1, key)
      assert.match(values(key)[0], alt)
    }
    assert.deepEqual(links.filter((link) => link.rel === 'image_src').map((link) => link.href), [imageUrl])

    const jsonLd = [...html.matchAll(/<script\b([^>]*)>([\s\S]*?)<\/script>/g)]
      .find(([, attrs]) => attributes(attrs).type === 'application/ld+json')
    assert.ok(jsonLd, 'missing structured data')
    const graph = JSON.parse(jsonLd[2])['@graph']
    const pageNode = graph.find((node) => node['@id'].endsWith('#page'))
    assert.equal(pageNode.primaryImageOfPage['@id'], `${imageUrl}#image`)
    assert.equal(graph.find((node) => node['@id'] === `${imageUrl}#image`).url, imageUrl)
    assert.equal(graph.find((node) => node['@type'] === 'WebSite').image['@id'], `${site}${defaultImage}#image`)
    assert.ok(fs.existsSync(path.join(website, 'docs/.vitepress/dist', imagePath)), 'social image must be published')
  })
}
