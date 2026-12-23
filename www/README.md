# Kagi's landing page

TanStack Start (React) with Tailwind CSS, prerendered to static HTML.

```sh
npm install
npm run dev        # http://localhost:3000
npm run build      # static site in dist/client
npm run typecheck
```

The link preview, icon and engine logos in `public/assets` come from the app: run `make www` at the repository root. The clips in `public/assets/clips` are the app filmed on sample data and are kept as they are; `TABS` in `src/content.ts` names the one each tab plays.

The colours and type are the tokens at the top of `src/styles.css`. The home page's sections are in `src/components/home`, in the order `src/routes/index.tsx` lists them. The site is dark only.

The docs at `/docs` are the Markdown in `../docs/guide`, which GitHub shows too. `docs-plugin.ts` turns it into pages at build time, and fails the build on a link or heading that isn't there. A new page is a file there, with a `# title` and a first paragraph that says what it is for, and a line in `DOCS_GROUPS` in `src/lib/docs.ts`.

What the page says lives in `src/content.ts`. Download links point at the release the page was built with (`KNOWN_RELEASE` in `src/lib/release.ts`) and follow the latest release of `apitamr/kagi` once GitHub answers.

It is served by Vercel at https://kagidb.com (`SITE_URL` in `src/lib/site.ts`): `make www-deploy` builds it here and publishes the output, after `npx vercel login` once. `vercel.json` holds the build (`npm run build`, served from `dist/client`, the clips cached for good as their URLs carry their fingerprint); a project deploying from Git instead needs its Root Directory set to `www`, with files outside it included, as the build reads `../Cargo.toml` for the version, `../CHANGELOG.md` and `../docs/guide`.
