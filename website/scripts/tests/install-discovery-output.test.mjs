import test from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const dist = fileURLToPath(new URL('../../docs/.vitepress/dist/', import.meta.url))
const read = (file) => fs.readFileSync(path.join(dist, file), 'utf8')
const unixHuman = `sh -c 'script=$(curl -fsSL https://meshlang.dev/install.sh) && test -n "$script" && sh -c "$script" mesh-install "$@"' --`
const windowsHuman = '& ([scriptblock]::Create((irm -UseBasicParsing -ErrorAction Stop https://meshlang.dev/install.ps1)))'
const unixAgent = `sh -c 'script=$(curl -fsSL https://meshlang.dev/install.sh) && test -n "$script" && sh -c "$script" mesh-install --agent "$@"' --`
const windowsAgent = '& ([scriptblock]::Create((irm -UseBasicParsing -ErrorAction Stop https://meshlang.dev/install.ps1))) -Agent'
const setup = 'meshc skills setup --yes --target codex'
const guide = 'meshc guide syntax'
const unixPath = 'export PATH="$HOME/.mesh/bin:$PATH"'
const windowsPath = '$env:Path = "$env:USERPROFILE\\.mesh\\bin;$env:Path"'

function codeLines(html) {
  return [...html.matchAll(/<code\b[^>]*>([\s\S]*?)<\/code>/g)]
    .flatMap(([, code]) => code.replace(/<[^>]+>/g, '')
      .replaceAll('&amp;', '&').replaceAll('&quot;', '"').replaceAll('&#39;', "'")
      .split('\n').map((line) => line.trim()))
}

test('landing page exposes both unattended commands without client-side interaction', () => {
  const home = read('index.html')
  const code = codeLines(home)
  assert.ok(code.includes(unixHuman), 'default guided command')
  assert.ok(code.includes(unixAgent), 'Unix agent command')
  assert.ok(code.includes(windowsAgent), 'Windows agent command')
  assert.match(home, /<a\b[^>]*href="\/docs\/getting-started\/#install-for-agents-and-ci"/)
  assert.match(home, /<a\b[^>]*href="\/llms\.txt"/)
  assert.match(home, /<link\b[^>]*rel="alternate"[^>]*href="\/llms\.txt"/)
})

for (const file of ['docs/getting-started/index.html', 'docs/tooling/index.html']) {
  test(`${file} publishes copy-ready guided and agent installation instructions`, () => {
    const html = read(file)
    const code = codeLines(html)
    for (const command of [unixHuman, windowsHuman, unixAgent, windowsAgent, setup, unixPath, windowsPath,
      '"$HOME/.mesh/bin/meshc" --version', '"$HOME/.mesh/bin/meshpkg" --version',
      '& "$env:USERPROFILE\\.mesh\\bin\\meshc.exe" --version',
      '& "$env:USERPROFILE\\.mesh\\bin\\meshpkg.exe" --version']) {
      assert.ok(code.includes(command), command)
    }
    assert.match(html, /id="install-for-agents-and-ci"/)
    assert.match(html, /no arrow keys/i)
  })
}

test('llms.txt is published with exact commands and links to built docs', () => {
  const index = read('llms.txt')
  const lines = index.split('\n')
  assert.equal(lines[0], '# Mesh')
  for (const command of [unixAgent, windowsAgent, setup, guide, unixPath, windowsPath,
    '"$HOME/.mesh/bin/meshc" --version', '"$HOME/.mesh/bin/meshpkg" --version',
    '& "$env:USERPROFILE\\.mesh\\bin\\meshc.exe" --version',
    '& "$env:USERPROFILE\\.mesh\\bin\\meshpkg.exe" --version']) {
    assert.ok(lines.includes(command), command)
  }
  const links = [...index.matchAll(/\]\(https:\/\/meshlang\.dev(\/docs\/[\w/-]+)\)/g)].map(([, url]) => url)
  assert.ok(links.includes('/docs/getting-started/'))
  assert.ok(links.includes('/docs/tooling/'))
  for (const link of links) {
    assert.ok(fs.existsSync(path.join(dist, link, 'index.html')), link)
  }
})
