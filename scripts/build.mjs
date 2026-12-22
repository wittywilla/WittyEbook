// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Builds WittyEbook's one view (views.read in witty.json) into the folder its `root` names:
// web/dist/read/ with an index.html, one script and one stylesheet. A view runs under strict content
// rules, so the page has no inline script or style and loads nothing from outside.
//
//   npm run build
import { mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { build } from 'esbuild'

const root = resolve(fileURLToPath(new URL('..', import.meta.url)))

export const views = {
  read: { title: 'Books', entry: 'web/read/reader.tsx' },
}

const page = (title) => `<!doctype html>
<html lang="en" data-mode="dark">
  <head>
    <meta charset="utf-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1" />
    <title>${title}</title>
    <link rel="icon" href="data:," />
    <link rel="stylesheet" href="./app.css" />
    <script type="module" src="./app.js"></script>
  </head>
  <body>
    <div id="root"></div>
  </body>
</html>
`

/** Builds every view into `<out>/<view>/`. */
export async function buildViews(out = join(root, 'web/dist')) {
  rmSync(out, { recursive: true, force: true })
  for (const [name, v] of Object.entries(views)) {
    const dir = join(out, name)
    mkdirSync(dir, { recursive: true })
    await build({
      entryPoints: { app: join(root, v.entry) },
      outdir: dir,
      bundle: true,
      format: 'esm',
      platform: 'browser',
      target: ['es2022'],
      jsx: 'automatic',
      minify: true,
      sourcemap: false,
      legalComments: 'none',
      define: { 'process.env.NODE_ENV': '"production"' },
      logLevel: 'warning',
    })
    writeFileSync(join(dir, 'index.html'), page(v.title))
  }
  return out
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  await buildViews()
  console.log('Built web/dist/read')
}
